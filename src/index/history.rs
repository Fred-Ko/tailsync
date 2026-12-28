//! 보관본 작성, 복구 저널 재생과 보관 한도 적용.
use super::{Index, files::copy_verified, get, ignored, journal, matches_disk, put};
use crate::{
    now,
    paths::{ensure_parent, inspect, stamp, validate},
    replica::Entry,
};
use anyhow::{Result, ensure};
use cap_std::fs::Dir;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct History {
    pub id: String,
    pub path: String,
    pub time: i64,
    pub size: u64,
    pub hash: String,
    pub kind: String,
    pub resolved: bool,
}

pub(crate) fn version_path(id: &str) -> Result<String> {
    Ok(format!(".tailsync/versions/{}", Uuid::parse_str(id)?))
}

pub(crate) fn archive_record(db: &Connection, e: &Entry, id: &str, kind: &str) -> Result<()> {
    db.prepare_cached("INSERT INTO history(id,path,time,size,hash,kind) VALUES(?,?,?,?,?,?)")?
        .execute(params![id, e.path, now(), e.size, e.hash, kind])?;
    Ok(())
}

pub(crate) fn archive(db: &Connection, dir: &Dir, e: &Entry, path: &str, kind: &str) -> Result<()> {
    let id = Uuid::new_v4().to_string();
    copy_verified(dir, path, &version_path(&id)?, &e.hash)?;
    archive_record(db, e, &id, kind)
}

fn history_row(r: &rusqlite::Row) -> rusqlite::Result<History> {
    Ok(History {
        id: r.get(0)?,
        path: r.get(1)?,
        time: r.get(2)?,
        size: r.get(3)?,
        hash: r.get(4)?,
        kind: r.get(5)?,
        resolved: r.get(6)?,
    })
}

impl Index {
    pub fn history(&self, conflicts: bool, offset: u32) -> Result<Vec<History>> {
        let mut q = self.db.prepare(
            "SELECT * FROM history
             WHERE ? = 0 OR (kind LIKE 'conflict%' AND resolved = 0)
             ORDER BY time DESC, rowid DESC LIMIT 100 OFFSET ?",
        )?;
        Ok(q.query_map(params![conflicts, offset], history_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn file_history(&self, path: &str, offset: u32) -> Result<Vec<History>> {
        validate(path)?;
        let mut query=self.db.prepare("SELECT * FROM history WHERE path = ? ORDER BY time DESC, rowid DESC LIMIT 100 OFFSET ?")?;
        Ok(query
            .query_map(params![path, offset], history_row)?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn restore(&mut self, id: &str, keep: bool) -> Result<()> {
        self.check()?;
        let h = self
            .db
            .query_row("SELECT * FROM history WHERE id=?", [id], history_row)?;
        validate(&h.path)?;
        ensure!(!ignored(&self.filter, &h.path), "excluded path");
        if !keep {
            let path = h.path.clone();
            let old = get(&self.db, &path)?;
            ensure!(
                matches_disk(&self.dir, &path, old.as_ref(), true)?,
                "file changed; rescan first"
            );
            let mut e = Entry {
                path: path.clone(),
                hash: h.hash,
                size: h.size,
                clock: old.as_ref().map(|e| e.clock.clone()).unwrap_or_default(),
                mtime: 0,
                source: String::new(),
                rev: 0,
            };
            *e.clock.entry(self.id.clone()).or_default() += 1;
            let tmp = format!(".tailsync/stage/restore-{}", Uuid::new_v4());
            copy_verified(&self.dir, &version_path(id)?, &tmp, &e.hash)?;
            if let Some(old) = old.as_ref().filter(|v| v.file()) {
                archive(&self.db, &self.dir, old, &path, "restore")?;
            }
            journal(&self.db, &e)?;
            ensure_parent(&self.dir, &path)?;
            ensure!(
                matches_disk(&self.dir, &path, old.as_ref(), false)?,
                "file changed during restore"
            );
            if old.as_ref().is_none_or(|v| !v.live()) {
                self.dir.hard_link(&tmp, &self.dir, &path)?;
                self.dir.remove_file(tmp)?;
            } else {
                self.dir.rename(tmp, &self.dir, &path)?;
            }
            #[cfg(unix)]
            self.dir
                .open(path.rsplit_once('/').map_or(".", |(dir, _)| dir))?
                .sync_all()?;
            e.mtime = stamp(&self.dir.metadata(&path)?)?;
            let tx = self.db.transaction()?;
            put(&tx, &e)?;
            tx.execute("DELETE FROM journal WHERE path=?", [path])?;
            tx.commit()?;
        }
        self.db
            .execute("UPDATE history SET resolved=1 WHERE id=?", [id])?;
        Ok(())
    }

    pub fn recover(&mut self) -> Result<()> {
        let tx = self.db.transaction()?;
        let rows = tx
            .prepare("SELECT entry FROM journal")?
            .query_map([], |r| r.get::<_, Vec<u8>>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for bytes in rows {
            let mut e: Entry = serde_json::from_slice(&bytes)?;
            e.valid()?;
            if let Some(m) = inspect(&self.dir, &e.path)? {
                e.mtime = stamp(&m)?;
            }
            if matches_disk(&self.dir, &e.path, Some(&e), true)? {
                put(&tx, &e)?;
            }
        }
        tx.execute("DELETE FROM journal", [])?;
        tx.commit()?;
        Ok(())
    }

    pub fn prune(&mut self) -> Result<()> {
        self.check()?;
        self.db.execute_batch(include_str!("../prune.sql"))?;
        self.db.execute(
            include_str!("../retention.sql"),
            params![now(), self.folder.policy.history_mib << 20],
        )?;
        loop {
            let ids = self
                .db
                .prepare_cached("SELECT id FROM expired LIMIT 256")?
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if ids.is_empty() {
                break;
            }
            self.check()?;
            let tx = self.db.transaction()?;
            for id in ids {
                let path = version_path(&id)?;
                if inspect(&self.dir, &path)?.is_some() {
                    self.dir.remove_file(path)?;
                }
                tx.prepare_cached("DELETE FROM history WHERE id=?")?
                    .execute([&id])?;
                tx.prepare_cached("DELETE FROM expired WHERE id=?")?
                    .execute([&id])?;
            }
            tx.commit()?;
        }
        Ok(())
    }
}
