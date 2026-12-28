//! One-way, paginated replication. Both devices independently push revisions.
//! No SQLite mutex is held while waiting for the remote endpoint.
mod chunk;
mod commit;
mod flush;
mod plan;
mod receive;
mod send;
mod stage;
pub(crate) use receive::pull;
pub(crate) use send::push;

use crate::{
    Folder,
    index::{Shared, access},
    replica::Entry,
};
use anyhow::{Result, ensure};
use cap_std::fs::Dir;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const BLOCK: usize = 1 << 20;
const SMALL: u64 = 64 << 10;

// 256 entries per page bound buffered data to 4 MiB, even for a hostile peer.
const INLINE_MAX: u64 = 16 << 10;

// Keep resumability and compression independent of disk flush granularity.
// Larger streams still sync their open descriptor immediately after hashing.
const GROUP_SYNC_MAX: u64 = BLOCK as u64;
const MAX_BLOCKS: usize = 65_536;

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Stats {
    pub files: u64,
    pub logical: u64,
    pub payload: u64,
    pub reused: u64,
    pub resumed: u64,
    pub conflicts: u64,
    pub batches: u64,
}

impl Stats {
    pub fn add(&mut self, other: &Stats) {
        self.files += other.files;
        self.logical += other.logical;
        self.payload += other.payload;
        self.reused += other.reused;
        self.resumed += other.resumed;
        self.conflicts += other.conflicts;
        self.batches += other.batches;
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActiveFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    pub path: String,
    pub send: bool,
    pub total: u64,
    pub done: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TransferReport {
    pub peer: Option<String>,
    pub send: bool,
    pub completed: u64,
    pub payload: u64,
    pub reused: u64,
    pub resumed: u64,
    pub time: i64,
}

#[derive(Default)]
pub(crate) struct Progress {
    next: AtomicU64,
    files: Mutex<HashMap<u64, ActiveFile>>,
    queued: Mutex<HashMap<u64, Vec<ActiveFile>>>,
    last_transfer: Mutex<Option<TransferReport>>,
    reports: Mutex<HashMap<u64, TransferReport>>,
    pub reused: AtomicU64,
    pub sent: AtomicU64,
    pub received: AtomicU64,
    pub active: AtomicU64,
    throttle: Mutex<Option<Instant>>,
    last_write: Mutex<Option<Instant>>,
}

impl Progress {
    pub(crate) fn last_write(&self) -> Option<Instant> {
        *self.last_write.lock()
    }

    pub fn queued(&self) -> Vec<ActiveFile> {
        self.queued
            .lock()
            .values()
            .flatten()
            .take(12)
            .cloned()
            .collect()
    }
    pub fn last_transfer(&self) -> Option<TransferReport> {
        self.last_transfer.lock().clone()
    }

    pub fn current(&self) -> Vec<TransferReport> {
        self.reports.lock().values().cloned().collect()
    }

    pub fn files(&self) -> Vec<ActiveFile> {
        self.files.lock().values().cloned().collect()
    }

    fn pace(&self, n: usize, limit: u64, stop: &AtomicBool) -> Result<()> {
        if limit == 0 {
            return Ok(());
        }
        let duration = Duration::from_secs_f64(n as f64 / (limit as f64 * 1024.0));
        let end = {
            let mut slot = self.throttle.lock();
            let now = Instant::now();
            let end = slot.unwrap_or(now).max(now) + duration;
            *slot = Some(end);
            end
        };
        while Instant::now() < end {
            ensure!(!stop.load(Ordering::Relaxed), "paused");
            std::thread::sleep(
                end.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(100)),
            );
        }
        Ok(())
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Need {
    offset: u64,
    // Concatenated BLAKE3 values, in FastCDC order. The peer can only refer
    // to chunks in this file. No cross-folder content oracle.
    blocks: String,
}

struct Session<'a> {
    slot: u64,
    peer: Option<String>,
    send: bool,
    done: u64,
    tracking: bool,
    reported_reuse: u64,
    dir: Dir,
    folder: Folder,
    stop: Arc<AtomicBool>,
    progress: &'a Progress,
    stats: Stats,
}

impl<'a> Session<'a> {
    fn new(db: &Shared, progress: &'a Progress, peer: &str, send: bool) -> Result<Self> {
        let g = access(db)?;
        g.check()?;
        let dir = g.dir.try_clone()?;
        progress.active.fetch_add(1, Ordering::Relaxed);
        Ok(Self {
            slot: progress.next.fetch_add(1, Ordering::Relaxed),
            peer: g
                .folder
                .peers
                .iter()
                .find(|p| p.fingerprint().as_deref().ok() == Some(peer))
                .map(|p| p.id.clone()),
            send,
            done: 0,
            tracking: false,
            reported_reuse: 0,
            dir,
            folder: g.folder.clone(),
            stop: g.stop.clone(),
            progress,
            stats: Stats::default(),
        })
    }

    // 진행률 조회가 대용량 전송 목록을 복제하지 않도록 앞부분만 표시한다.
    fn queue<'b>(&self, entries: impl Iterator<Item = &'b Entry>) {
        let first: Vec<_> = entries
            .take(12)
            .map(|entry| ActiveFile {
                path: entry.path.clone(),
                send: self.send,
                peer: self.peer.clone(),
                total: entry.size,
                done: 0,
            })
            .collect();
        if !first.is_empty() {
            self.progress.queued.lock().insert(self.slot, first);
        }
    }

    fn report(&self) -> TransferReport {
        TransferReport {
            peer: self.peer.clone(),
            send: self.send,
            completed: self.done,
            payload: self.stats.payload,
            reused: self.stats.reused,
            resumed: self.stats.resumed,
            time: crate::now(),
        }
    }

    fn finish(&self) -> Stats {
        if self.done > 0 {
            *self.progress.last_transfer.lock() = Some(self.report());
        }
        self.stats.clone()
    }

    fn finish_batch(&mut self, count: usize) {
        self.done += count as u64;
        self.progress.queued.lock().remove(&self.slot);
        self.stats.batches += 1;
        self.progress
            .reused
            .fetch_add(self.stats.reused - self.reported_reuse, Ordering::Relaxed);
        self.reported_reuse = self.stats.reused;
        self.progress
            .reports
            .lock()
            .insert(self.slot, self.report());
        self.progress.files.lock().remove(&self.slot);
        self.tracking = false;
    }

    fn track(&mut self, e: &Entry, offset: u64, send: bool) {
        if let Some(queue) = self.progress.queued.lock().get_mut(&self.slot)
            && let Some(index) = queue.iter().position(|x| x.path == e.path)
        {
            queue.drain(..=index);
        }
        if e.size > SMALL {
            self.tracking = true;
            self.progress.files.lock().insert(
                self.slot,
                ActiveFile {
                    peer: self.peer.clone(),
                    path: e.path.clone(),
                    send,
                    total: e.size,
                    done: offset,
                },
            );
        } else if self.tracking {
            self.progress.files.lock().remove(&self.slot);
            self.tracking = false;
        }
    }

    fn advance(&self, bytes: usize) {
        if self.tracking
            && let Some(file) = self.progress.files.lock().get_mut(&self.slot)
        {
            file.done += bytes as u64;
        }
    }

    fn advance_slice(&self, offset: usize, len: usize, raw: usize, wire: usize) {
        if self.tracking {
            let scaled = |n: usize| n as u64 * raw as u64 / wire as u64;
            self.advance((scaled(offset + len) - scaled(offset)) as usize);
        }
    }

    fn check(&self) -> Result<()> {
        ensure!(!self.stop.load(Ordering::Relaxed), "session stopped");
        Ok(())
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        self.progress.files.lock().remove(&self.slot);
        self.progress.queued.lock().remove(&self.slot);
        self.progress.reports.lock().remove(&self.slot);
        self.progress.active.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Resume {
    file: cap_std::fs::File,
    hasher: blake3::Hasher,
    modified: i64,
}

enum Source {
    Peer { checkpoint: bool },
    Buffered(Vec<u8>),
    Local(String),
    Staged(String),
}

struct Stage {
    name: String,
    source: Source,
}

impl Stage {
    fn path(&self) -> String {
        format!(".tailsync/stage/{}", self.name)
    }
}

struct Plan {
    resume: Option<Box<Resume>>,
    remote: Entry,
    old: Option<Entry>,
    result: Entry,
    conflict: bool,
    replace: bool,
    stage: Option<Stage>,
    backup: Option<String>,
    basis: Vec<(u64, usize)>,
    offset: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        replica::Clock,
        wire::{read_json, response, send_json},
    };
    #[test]
    fn heartbeat_is_not_an_acknowledgement() {
        let mut data = vec![0; 12];
        send_json(&mut data, &false).unwrap();
        assert!(!response::<bool>(&mut &data[..]).unwrap());
        assert!(response::<bool>(&mut &[0u8; 8][..]).is_err());
        assert!(read_json::<_, bool>(&mut &data[..]).is_err());
    }

    #[test]
    fn untrusted_lengths_and_paths_rejected() {
        assert!(read_json::<_, Vec<Entry>>(&mut &u32::MAX.to_be_bytes()[..]).is_err());
        let mut entry = Entry {
            path: "../outside".into(),
            hash: "a".repeat(64),
            size: 0,
            clock: Clock::from([("a".repeat(64), 1)]),
            rev: 1,
            mtime: 0,
            source: String::new(),
        };
        assert!(entry.valid().is_err());
        entry.path = "ok".into();
        assert!(entry.valid().is_ok());
        entry.clock.insert("b".repeat(64), u64::MAX);
        assert!(entry.valid().is_err());
    }
}
