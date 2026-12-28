//! 파일 시스템 스냅샷을 하나의 트랜잭션으로 반영한다.
use super::{
    Index,
    files::hash_pending,
    get, ignored,
    records::{SELECT, check_spelling, local},
    review::looks_encrypted,
    verify_anchor,
};
use crate::{
    now,
    paths::{inspect, key, relative, stamp, validate},
    replica::{Clock, Entry},
};
use anyhow::{Context, Result, bail, ensure};
use cap_std::{ambient_authority, fs::Dir};
use globset::GlobSet;
use rayon::prelude::*;
use rusqlite::{Connection, params};
use std::{
    collections::HashSet,
    path::Path,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use walkdir::WalkDir;

impl Index {
    pub fn scan(&mut self, changes: Option<&HashSet<String>>, force: bool) -> Result<()> {
        self.check()?;
        self.scanned.store(0, Ordering::Relaxed);
        self.hashed = 0;
        let full = changes.is_none();
        let tx = self.db.transaction()?;
        tx.execute(
            "DELETE FROM risk WHERE time < ?
             AND NOT EXISTS(SELECT 1 FROM meta WHERE key = 'risk_hold')",
            [now() - 60],
        )?;
        // On an empty index the files table itself detects normalized-name
        // collisions. No previous paths exist to look up or mark missing.
        let initial = full
            && !tx.query_row("SELECT EXISTS(SELECT 1 FROM files)", [], |r| {
                r.get::<_, bool>(0)
            })?;
        let mut scan = Scanner {
            db: &tx,
            initial,
            lookup: tx.prepare_cached(&format!("{SELECT} WHERE k=?"))?,
            seen: tx.prepare_cached("INSERT INTO seen VALUES(?)")?,
            insert: tx.prepare_cached(
                "INSERT INTO files(k,path,size,mtime,hash,clock,source) VALUES(?,?,?,?,?,?,'')",
            )?,
            first_clock: serde_json::to_vec(&Clock::from([(self.id.clone(), 1)]))?,
            dir: &self.dir,
            filter: &self.filter,
            id: &self.id,
            pool: &self.pool,
            eco: self.folder.policy.effective() == crate::Profile::Eco,
            stop: &self.stop,
            full,
            force,
            batch: Vec::with_capacity(512),
            scanned: &self.scanned,
            hashed: 0,
        };
        if let Some(paths) = changes {
            for path in paths {
                if path
                    .match_indices('/')
                    .any(|(at, _)| paths.contains(&path[..at]))
                {
                    continue;
                }
                if ignored(&self.filter, path) {
                    continue;
                }
                validate(path)?;
                let metadata = inspect(&self.dir, path)?;
                if metadata.as_ref().is_some_and(|m| m.is_dir()) {
                    scan.full = true;
                    scan.tree(&self.folder.root, path)?;
                    scan.missing(Some(path))?;
                    tx.execute("DELETE FROM seen", [])?;
                    scan.full = false;
                } else {
                    scan.one(path, metadata)?;
                }
            }
        } else {
            scan.tree(&self.folder.root, "")?;
            if !initial {
                scan.missing(None)?;
                tx.execute("DELETE FROM seen", [])?;
            }
        }
        scan.flush()?;
        self.hashed = scan.hashed;
        drop(scan);
        verify_anchor(&self.dir, &self.folder)?;
        verify_anchor(
            &Dir::open_ambient_dir(&self.folder.root, ambient_authority())?,
            &self.folder,
        )?;
        tx.commit()?;
        self.refresh_review()
    }
}

struct PendingHash {
    entry: Entry,
    prior_hash: Option<String>,
}

struct Scanner<'a> {
    db: &'a Connection,
    initial: bool,
    lookup: rusqlite::CachedStatement<'a>,
    seen: rusqlite::CachedStatement<'a>,
    insert: rusqlite::CachedStatement<'a>,
    first_clock: Vec<u8>,
    dir: &'a Dir,
    filter: &'a GlobSet,
    id: &'a str,
    pool: &'a rayon::ThreadPool,
    eco: bool,
    stop: &'a AtomicBool,
    full: bool,
    force: bool,
    batch: Vec<PendingHash>,
    scanned: &'a AtomicU64,
    hashed: u64,
}

impl Scanner<'_> {
    fn tree(&mut self, root: &Path, path: &str) -> Result<()> {
        let mut iter = WalkDir::new(root.join(path))
            .follow_links(false)
            .follow_root_links(false)
            .into_iter();
        while let Some(item) = iter.next() {
            let item = item?;
            let rel = relative(item.path().strip_prefix(root)?)?;
            if rel.is_empty() {
                continue;
            }
            if ignored(self.filter, &rel) {
                if item.file_type().is_dir() {
                    iter.skip_current_dir();
                }
                continue;
            }
            validate(&rel)?;
            ensure!(!item.file_type().is_symlink(), "link blocked: {rel}");
            self.one(&rel, inspect(self.dir, &rel)?)?;
        }
        Ok(())
    }

    fn one(&mut self, path: &str, m: Option<cap_std::fs::Metadata>) -> Result<()> {
        ensure!(!self.stop.load(Ordering::Relaxed), "stopped");
        if self.full {
            ensure!(m.is_some(), "path changed while scanning: {path}");
        }
        self.scanned.fetch_add(1, Ordering::Relaxed);
        let (size, mtime) = match &m {
            Some(m) if m.is_file() => (m.len(), stamp(m)?),
            Some(m) if !m.is_dir() => bail!("unsupported special file: {path}"),
            _ => (0, 0),
        };
        let is_dir = m.as_ref().is_some_and(|m| m.is_dir());
        let old = if self.initial {
            None
        } else {
            let k = key(path);
            if self.full {
                self.seen
                    .execute([&k])
                    .with_context(|| format!("case or Unicode collision: {path}"))?;
            }
            let mut rows = self.lookup.query([&k])?;
            if let Some(row) = rows.next()? {
                // Avoid allocating entries and decoding clocks for unchanged files.
                let hash = row.get_ref(4)?.as_str()?;
                if !hash.is_empty() {
                    check_spelling(row.get_ref(1)?.as_str()?, path)?;
                    if is_dir && hash == "dir"
                        || !self.force
                            && m.is_some()
                            && !is_dir
                            && hash != "dir"
                            && row.get::<_, u64>(2)? == size
                            && row.get::<_, i64>(3)? == mtime
                    {
                        return Ok(());
                    }
                }
                Some(Entry::row(row)?)
            } else {
                None
            }
        };
        if m.is_none() && !old.as_ref().is_some_and(Entry::live) {
            return Ok(());
        }
        if !self.full && old.as_ref().is_some_and(Entry::dir) {
            self.missing(Some(path))?;
        }
        let (clock, prior_hash) = old
            .map(|o| {
                let hash = o.file().then_some(o.hash);
                (o.clock, hash)
            })
            .unwrap_or_default();
        let e = Entry {
            rev: 0,
            path: path.into(),
            size,
            mtime,
            hash: if is_dir { "dir".into() } else { String::new() },
            clock,
            source: String::new(),
        };
        if m.is_some_and(|m| m.is_file()) {
            self.batch.push(PendingHash {
                entry: e,
                prior_hash,
            });
            if self.batch.len() >= 512 {
                self.flush()?;
            }
            return Ok(());
        }
        self.record(e)
    }

    fn record(&mut self, e: Entry) -> Result<()> {
        if !e.clock.is_empty() {
            return local(self.db, self.id, e);
        }

        // Use a plain INSERT so two previously unseen aliases in the same
        // hash batch cannot silently replace each other.
        self.insert
            .execute(params![
                key(&e.path),
                e.path,
                e.size,
                e.mtime,
                e.hash,
                self.first_clock
            ])
            .with_context(|| {
                format!(
                    "cannot insert new path (possible case or Unicode collision): {}",
                    e.path
                )
            })?;
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        if self.batch.is_empty() {
            return Ok(());
        }
        let dir = self.dir;
        let stop = self.stop;
        let calculate = |job: &mut PendingHash| hash_pending(dir, &mut job.entry, stop);
        if self.eco || self.batch.len() == 1 || self.pool.current_num_threads() == 1 {
            self.batch.iter_mut().try_for_each(calculate)?;
        } else {
            self.pool
                .install(|| self.batch.par_iter_mut().try_for_each(calculate))?;
        }
        self.hashed += self.batch.len() as u64;
        let mut batch = std::mem::take(&mut self.batch);
        for PendingHash {
            entry: e,
            prior_hash,
        } in batch.drain(..)
        {
            if prior_hash.as_ref() == Some(&e.hash) {
                self.db
                    .prepare_cached("UPDATE files SET mtime=? WHERE k=?")?
                    .execute(params![e.mtime, key(&e.path)])?;
            } else {
                if looks_encrypted(dir, &e, prior_hash.is_some())? {
                    self.db
                        .prepare_cached("INSERT OR REPLACE INTO risk VALUES(?,?)")?
                        .execute(params![key(&e.path), now()])?;
                }
                self.record(e)?;
            }
        }
        self.batch = batch;
        Ok(())
    }

    fn missing(&mut self, parent: Option<&str>) -> Result<()> {
        let (min, max) = parent
            .map(|p| (format!("{}/", key(p)), format!("{}0", key(p))))
            .unwrap_or_else(|| (String::new(), "\u{10ffff}\u{10ffff}".into()));
        // Children must be removed before their parent, even across pages.
        let mut after = max;
        loop {
            let mut stmt = self.db.prepare_cached(
                "SELECT k, path FROM files
                 WHERE k > ? AND k < ? AND hash != ''
                   AND NOT EXISTS(SELECT 1 FROM seen WHERE seen.k = files.k)
                 ORDER BY k DESC LIMIT 512",
            )?;
            let paths = stmt
                .query_map(params![min, after], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if paths.is_empty() {
                break;
            }
            for (k, p) in paths {
                after = k;
                if !ignored(self.filter, &p) {
                    ensure!(inspect(self.dir, &p)?.is_none(), "unstable scan: {p}");
                    let mut e = get(self.db, &p)?.context("missing index record")?;
                    e.hash.clear();
                    e.size = 0;
                    e.mtime = 0;
                    local(self.db, self.id, e)?;
                }
            }
        }
        Ok(())
    }
}
