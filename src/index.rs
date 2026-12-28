//! 인덱스 연결, 루트 검증과 데이터베이스 초기화.
mod files;
mod history;
mod records;
mod review;
mod scan;

use crate::{
    Folder, Home, digest,
    paths::{MARKER, PRIVATE, inspect},
};
use anyhow::{Result, ensure};
use cap_std::{ambient_authority, fs::Dir};
pub(crate) use files::{hash_contents, matches_disk, stage_name, write_verified};

#[cfg(test)]
pub(crate) use files::{hash_file, hash_pending, stage_path};
use globset::GlobSet;
pub use history::History;
pub(crate) use history::{archive, archive_record, version_path};
pub(crate) use records::{ack, get, journal, put};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use uuid::Uuid;

const SCHEMA: &str = include_str!("schema.sql");

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Summary {
    pub files: u64,
    pub bytes: u64,
    pub tombstones: u64,
    pub pending: u64,
    pub conflicts: u64,
    pub revision: i64,
    pub scanned: u64,
    pub hashed: u64,
    pub review: Option<Review>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Review {
    pub token: String,
    pub count: u64,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<u64>,
    pub sample: Vec<String>,
}

pub(crate) struct Index {
    pub db: Connection,
    pub folder: Folder,
    pub dir: Dir,
    pub id: String,
    pub filter: GlobSet,
    pub pool: Arc<rayon::ThreadPool>,
    pub stop: Arc<AtomicBool>,
    pub scanned: Arc<AtomicU64>,
    pub hashed: u64,
    pub review: Option<Review>,
}

pub(crate) fn pool(workers: usize) -> Result<Arc<rayon::ThreadPool>> {
    Ok(Arc::new(
        rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .thread_name(|n| format!("hasher-{n}"))
            .build()?,
    ))
}

pub(crate) fn ignored(filter: &GlobSet, path: &str) -> bool {
    path.split('/').any(|p| p.eq_ignore_ascii_case(PRIVATE))
        || filter.is_match(path)
        || path
            .match_indices('/')
            .any(|(n, _)| filter.is_match(&path[..n]))
}

pub(crate) fn verify_anchor(dir: &Dir, folder: &Folder) -> Result<()> {
    ensure!(
        inspect(dir, MARKER)?.is_some_and(|m| m.is_file() && m.len() == 36)
            && dir.read_to_string(MARKER)? == folder.anchor,
        "root marker changed or drive disconnected"
    );
    Ok(())
}

// 공유 인덱스는 작업 도중 패닉이 발생하면 잠금 오류를 호출자에게 돌려준다.
pub(crate) type Shared = Arc<std::sync::Mutex<Index>>;

pub(crate) fn access(db: &Shared) -> Result<std::sync::MutexGuard<'_, Index>> {
    db.lock()
        .map_err(|_| anyhow::anyhow!("engine lock poisoned"))
}

impl Index {
    pub(crate) fn register_epoch(&mut self, peer: &str, epoch: &str) -> Result<bool> {
        self.check()?;
        let tx = self.db.transaction()?;
        let changed = tx.execute(
            "INSERT INTO meta VALUES(?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value
             WHERE value <> excluded.value",
            params![format!("remote.{peer}"), epoch],
        )? > 0;
        if changed {
            tx.execute("DELETE FROM cursors WHERE peer=?", [peer])?;
        }
        tx.commit()?;
        Ok(changed)
    }

    pub fn open(
        home: &Home,
        folder: Folder,
        id: String,
        pool: Arc<rayon::ThreadPool>,
        stop: Arc<AtomicBool>,
    ) -> Result<Self> {
        Uuid::parse_str(&folder.anchor)?;
        let dir = Dir::open_ambient_dir(&folder.root, ambient_authority())?;
        verify_anchor(&dir, &folder)?;
        for p in [".tailsync/stage", ".tailsync/versions"] {
            if inspect(&dir, p)?.is_none() {
                dir.create_dir(p)?;
            }
        }
        let path = home.db(&folder);
        ensure!(
            path.try_exists()? || inspect(&dir, ".tailsync/indexed")?.is_none(),
            "missing index, recover from backup"
        );
        let db = Connection::open(&path)?;
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        ensure!(version <= 1, "newer database; upgrade TailSync");
        ensure!(
            version > 0 || inspect(&dir, ".tailsync/indexed")?.is_none(),
            "truncated index; recover from backup"
        );
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA recursive_triggers = ON;
             PRAGMA cache_size = -8192;
             PRAGMA temp_store = FILE;",
        )?;
        if version == 0 {
            db.execute_batch(SCHEMA)?;
        }
        ensure!(
            db.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))? == "ok",
            "corrupt index, sync halted"
        );
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS risk(k TEXT PRIMARY KEY, time INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS riskTime ON risk(time);
             CREATE TEMP TABLE seen(k TEXT PRIMARY KEY) WITHOUT ROWID;",
        )?;
        let filter = folder.policy.filter()?;
        let mut index = Self {
            db,
            dir,
            id,
            filter,
            folder,
            pool,
            stop,
            scanned: Arc::default(),
            hashed: 0,
            review: None,
        };
        index.configure()?;
        // 기존 인덱스에 보류된 삭제를 먼저 복원한 다음 새 검사에만 정책을 적용한다.
        if !index.folder.policy.review_deletions {
            index.evaluate_review(true)?;
        }
        if inspect(&index.dir, ".tailsync/indexed")?.is_none() {
            index
                .dir
                .open_with(
                    ".tailsync/indexed",
                    cap_std::fs::OpenOptions::new().write(true).create_new(true),
                )?
                .sync_all()?;
        }
        Ok(index)
    }

    fn configure(&mut self) -> Result<()> {
        let db = self.db.transaction()?;
        let previous: Option<String> = db
            .query_row("SELECT value FROM meta WHERE key='owner'", [], |r| r.get(0))
            .optional()?;
        ensure!(
            previous.as_ref().is_none_or(|id| id == &self.id),
            "device identity changed"
        );
        db.execute("INSERT OR IGNORE INTO meta VALUES('owner',?)", [&self.id])?;
        db.execute(
            "INSERT OR IGNORE INTO meta VALUES('anchor',?)",
            [&self.folder.anchor],
        )?;
        let anchor: String =
            db.query_row("SELECT value FROM meta WHERE key='anchor'", [], |r| {
                r.get(0)
            })?;
        ensure!(anchor == self.folder.anchor, "wrong folder database");
        let rules = digest(serde_json::to_vec(&(
            &self.folder.policy.ignore,
            &self.folder.policy.mode,
            &self.folder.peers,
        ))?);
        let old: Option<String> = db
            .query_row("SELECT value FROM meta WHERE key='rules'", [], |r| r.get(0))
            .optional()?;
        if old.as_ref() != Some(&rules) {
            db.execute("DELETE FROM cursors", [])?;
            db.execute("DELETE FROM meta WHERE key='checkpoint'", [])?;
            db.execute("INSERT OR REPLACE INTO meta VALUES('rules',?)", [rules])?;
        }
        db.commit()?;
        Ok(())
    }

    pub fn check(&self) -> Result<()> {
        ensure!(!self.stop.load(Ordering::Relaxed), "stopped");
        verify_anchor(&self.dir, &self.folder)?;
        verify_anchor(
            &Dir::open_ambient_dir(&self.folder.root, ambient_authority())?,
            &self.folder,
        )
    }
}
