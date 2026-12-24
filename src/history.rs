use crate::{
    index::{Index, get, version_path},
    paths::{inspect, validate},
};
use anyhow::{Result, ensure};
use serde::Serialize;
use std::io::Read;

#[derive(Serialize, serde::Deserialize, Default, Debug, Clone)]
pub struct Change {
    pub path: String,
    pub size: u64,
    pub deleted: bool,
    pub local: bool,
}
#[derive(Serialize)]
pub struct Comparison {
    pub current_hash: Option<String>,
    pub current_size: Option<u64>,
    pub current_text: Option<String>,
    pub archived_text: Option<String>,
}
impl Index {
    pub fn recent(&self) -> Result<Vec<Change>> {
        let mut stmt = self.db.prepare_cached(
            "SELECT path,size,hash='',source='' FROM files ORDER BY rev DESC LIMIT 8",
        )?;
        Ok(stmt
            .query_map([], |r| {
                Ok(Change {
                    path: r.get(0)?,
                    size: r.get(1)?,
                    deleted: r.get(2)?,
                    local: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
    fn preview(&self, path: &str) -> Result<Option<String>> {
        let Some(m) = inspect(&self.dir, path)? else {
            return Ok(None);
        };
        if !m.is_file() {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        self.dir
            .open(path)?
            .take(32 * 1024)
            .read_to_end(&mut bytes)?;
        if bytes.contains(&0) {
            return Ok(None);
        }
        Ok(String::from_utf8(bytes).ok().map(|mut s| {
            if m.len() > 32 * 1024 {
                s.push_str("\n…");
            }
            s
        }))
    }
    pub fn compare(&self, id: &str) -> Result<Comparison> {
        self.check()?;
        let path: String = self
            .db
            .query_row("SELECT path FROM history WHERE id=?", [id], |r| r.get(0))?;
        validate(&path)?;
        ensure!(!crate::index::ignored(&self.filter, &path), "excluded path");
        let cur = get(&self.db, &path)?.filter(|e| e.file());
        Ok(Comparison {
            current_hash: cur.as_ref().map(|e| e.hash.clone()),
            current_size: cur.map(|e| e.size),
            current_text: self.preview(&path)?,
            archived_text: self.preview(&version_path(id)?)?,
        })
    }
}
