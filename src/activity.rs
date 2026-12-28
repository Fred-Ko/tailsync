//! A small diagnostics log separate from the transfer journal. Deliberately
//! omit file paths, remote addresses, credentials and unfiltered error strings.
use crate::{Home, Stats, digest, now};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs,
    io::{BufRead, BufReader, Write},
    sync::Mutex,
};

const LIMIT: u64 = 2 << 20;
static LOG: Mutex<()> = Mutex::new(());
#[derive(Serialize, Deserialize, Debug)]
pub struct Activity {
    pub at: i64,
    pub event: String,
    pub folder: Option<String>,
    pub peer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stats: Option<Stats>,
}
impl Home {
    pub(crate) fn record(
        &self,
        event: &str,
        folder: Option<&str>,
        peer: Option<&str>,
        stats: Option<&Stats>,
    ) {
        let entry = Activity {
            at: now(),
            event: event.to_owned(),
            folder: folder.map(str::to_owned),
            peer: peer.map(|v| digest(v)[..12].to_owned()),
            stats: stats.cloned(),
        };
        if let Err(e) = self.append(&entry) {
            eprintln!("TailSync activity: {e}")
        }
    }
    fn append(&self, entry: &Activity) -> Result<()> {
        let mut bytes = serde_json::to_vec(entry)?;
        bytes.push(b'\n');
        let _guard = LOG.lock().unwrap_or_else(|e| e.into_inner());
        let path = self.0.join("activity.jsonl");
        if path
            .metadata()
            .is_ok_and(|m| m.len() + bytes.len() as u64 > LIMIT)
        {
            fs::rename(&path, self.0.join("activity.previous.jsonl"))?;
        }
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        file.write_all(&bytes)?;
        Ok(())
    }
    pub fn activity(&self, limit: usize) -> Result<Vec<Activity>> {
        let mut recent = VecDeque::new();
        let limit = limit.clamp(1, 1000);
        for name in ["activity.previous.jsonl", "activity.jsonl"] {
            let file = match fs::File::open(self.0.join(name)) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            for line in BufReader::new(file).lines() {
                if let Ok(item) = serde_json::from_str(&line?) {
                    if recent.len() == limit {
                        recent.pop_back();
                    }
                    recent.push_front(item);
                }
            }
        }
        Ok(recent.into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_redacted_history() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = Home::open(Some(temp.path().join("state")))?;
        for name in ["start", "failed", "ok"] {
            home.record(name, None, Some("private peer"), None);
        }
        let events = home.activity(2)?;
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event, "ok");
        assert!(!fs::read_to_string(home.0.join("activity.jsonl"))?.contains("private peer"));
        Ok(())
    }
}
