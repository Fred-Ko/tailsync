//! SQLite 행 변환과 기기별 전송 위치 조회.
use super::{Index, Summary, ignored};
use crate::{Mode, paths::key, replica::Entry};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use std::sync::atomic::Ordering;
use unicode_normalization::UnicodeNormalization;

pub(super) const SELECT: &str = "SELECT rev,path,size,mtime,hash,clock,source FROM files";
impl Entry {
    pub(super) fn row(r: &rusqlite::Row) -> rusqlite::Result<Self> {
        let bytes: Vec<u8> = r.get(5)?;
        Ok(Self {
            rev: r.get(0)?,
            path: r.get(1)?,
            size: r.get(2)?,
            mtime: r.get(3)?,
            hash: r.get(4)?,
            clock: serde_json::from_slice(&bytes).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    5,
                    rusqlite::types::Type::Blob,
                    Box::new(e),
                )
            })?,
            source: r.get(6)?,
        })
    }
}

pub(crate) fn get(db: &Connection, path: &str) -> Result<Option<Entry>> {
    let row = db
        .prepare_cached(&format!("{SELECT} WHERE k=?"))?
        .query_row([key(path)], Entry::row)
        .optional()?;
    if let Some(e) = row.as_ref().filter(|e| e.live()) {
        check_spelling(&e.path, path)?;
    }
    Ok(row)
}

pub(super) fn check_spelling(indexed: &str, path: &str) -> Result<()> {
    ensure!(
        indexed == path || indexed.nfc().eq(path.nfc()),
        "case collision: {indexed} and {path}"
    );
    Ok(())
}

pub(crate) fn put(db: &Connection, e: &Entry) -> Result<()> {
    db.prepare_cached(
        "INSERT OR REPLACE INTO files(k,path,size,mtime,hash,clock,source) VALUES(?,?,?,?,?,?,?)",
    )?
    .execute(params![
        key(&e.path),
        e.path,
        e.size,
        e.mtime,
        e.hash,
        serde_json::to_vec(&e.clock)?,
        e.source
    ])?;
    Ok(())
}

pub(crate) fn local(db: &Connection, id: &str, mut e: Entry) -> Result<()> {
    *e.clock.entry(id.into()).or_default() += 1;
    e.source.clear();
    put(db, &e)
}

pub(crate) fn ack(db: &Connection, peer: &str, rev: i64) -> Result<()> {
    db.prepare_cached(
        "INSERT INTO cursors VALUES(?,?) ON CONFLICT(peer) DO UPDATE SET rev=max(rev,excluded.rev)",
    )?
    .execute(params![peer, rev])?;
    Ok(())
}

pub(crate) fn journal(db: &Connection, e: &Entry) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO journal VALUES(?,?)")?
        .execute(params![e.path, serde_json::to_vec(e)?])?;
    Ok(())
}

impl Index {
    pub fn revision(&self) -> Result<i64> {
        Ok(self
            .db
            .query_row("SELECT IFNULL(max(rev),0) FROM files", [], |r| r.get(0))?)
    }

    pub fn cursor(&self, peer: &str) -> Result<i64> {
        Ok(self
            .db
            .query_row("SELECT rev FROM cursors WHERE peer=?", [peer], |r| r.get(0))
            .optional()?
            .unwrap_or(0))
    }

    pub fn page(
        &self,
        peer: &str,
        after: i64,
        previous_hash: Option<&str>,
    ) -> Result<(Vec<Entry>, i64)> {
        ensure!(self.review.is_none(), "review required");
        let mut stmt = self
            .db
            .prepare_cached(&format!("{SELECT} WHERE rev>? ORDER BY rev LIMIT 256"))?;
        let mut entries = Vec::new();
        let mut end = after;
        // Only enlarge consecutive runs already acknowledged by this peer.
        // The first page and unrelated payloads retain the normal wire budget.
        let mut size = 0;
        let mut budget = 8 << 20;
        for row in stmt.query_map([after], Entry::row)? {
            let e = row?;
            let rev = e.rev;
            if e.source != peer && !ignored(&self.filter, &e.path) {
                let repeat = e.file() && Some(e.hash.as_str()) == previous_hash;
                if entries.is_empty() && repeat {
                    budget = 256 << 20;
                }
                if budget > 8 << 20 && !repeat {
                    break;
                }
                size += e.size.min(budget);
                entries.push(e);
            }
            end = rev;
            if size >= budget {
                break;
            }
        }
        Ok((entries, end))
    }

    /// A bounded look at arrivals during a transfer. Only new local files
    /// whose parents are already known may overtake a backlog. This query
    /// never moves the durable cursor or bypasses review.
    pub fn arrivals(&self, after: i64, since: i64, limit: usize) -> Result<Vec<Entry>> {
        ensure!(self.review.is_none(), "review required");
        let mut stmt = self.db.prepare_cached(&format!(
            "{SELECT} WHERE rev > ? AND size <= 65536 AND source = ''
             AND hash NOT IN ('', 'dir') ORDER BY rev DESC LIMIT 16"
        ))?;
        let mut fresh = Vec::new();
        'entries: for row in stmt.query_map([since], Entry::row)? {
            let e = row?;
            if e.clock.len() != 1
                || e.clock.get(&self.id) != Some(&1)
                || ignored(&self.filter, &e.path)
            {
                continue;
            }
            for (at, _) in e.path.match_indices('/') {
                if !get(&self.db, &e.path[..at])?
                    .is_some_and(|parent| parent.dir() && parent.rev <= after)
                {
                    continue 'entries;
                }
            }
            fresh.push(e);
            if fresh.len() == limit {
                break;
            }
        }
        fresh.reverse();
        Ok(fresh)
    }

    pub fn summary(&self) -> Result<Summary> {
        let (files, bytes, tombstones) =
            self.db
                .query_row("SELECT files,bytes,deleted FROM counts", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
        let revision = self.revision()?;
        let mut minimum = revision;
        if self.folder.policy.mode != Mode::ReceiveOnly {
            for p in &self.folder.peers {
                minimum = minimum.min(self.cursor(&p.fingerprint()?)?);
            }
        }
        let pending =
            self.db
                .query_row("SELECT count(*) FROM files WHERE rev>?", [minimum], |r| {
                    r.get(0)
                })?;
        let conflicts = self.db.query_row(
            "SELECT count(*) FROM history WHERE kind LIKE 'conflict%' AND resolved=0",
            [],
            |r| r.get(0),
        )?;
        Ok(Summary {
            files,
            bytes,
            tombstones,
            pending,
            conflicts,
            revision,
            scanned: self.scanned.load(Ordering::Relaxed),
            hashed: self.hashed,
            review: self.review.clone(),
        })
    }
}
