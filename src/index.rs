use crate::{Folder, Home, Mode, digest, now, paths::*};
use anyhow::{Context, Result, bail, ensure};
use cap_std::{ambient_authority, fs::Dir};
use globset::GlobSet;
use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;
use walkdir::WalkDir;

const SCHEMA: &str = include_str!("schema.sql");
const SELECT: &str = "SELECT rev,path,size,mtime,hash,clock,source FROM files";
pub(crate) type Clock = BTreeMap<String, u64>;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Entry {
    pub rev: i64,
    pub path: String,
    pub size: u64,
    #[serde(skip)]
    pub mtime: i64,
    /// Empty hashes are tombstones. Directories are explicit, including empty ones.
    pub hash: String,
    pub clock: Clock,
    #[serde(skip)]
    pub source: String,
}
impl Entry {
    pub fn live(&self) -> bool {
        !self.hash.is_empty()
    }
    pub fn dir(&self) -> bool {
        self.hash == "dir"
    }
    pub fn file(&self) -> bool {
        self.live() && !self.dir()
    }
    pub fn valid(&self) -> Result<()> {
        validate(&self.path)?;
        ensure!(
            self.rev > 0
                && self.size <= i64::MAX as u64
                && if self.file() {
                    is_digest(&self.hash)
                } else {
                    self.size == 0
                },
            "invalid entry"
        );
        ensure!(
            !self.clock.is_empty()
                && self.clock.len() <= 128
                && self
                    .clock
                    .iter()
                    .all(|(id, &v)| is_digest(id) && v > 0 && v < i64::MAX as u64),
            "invalid version vector"
        );
        Ok(())
    }
    fn row(r: &rusqlite::Row) -> rusqlite::Result<Self> {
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
fn is_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
}
pub(crate) fn dominates(a: &Clock, b: &Clock) -> bool {
    b.iter().all(|(id, n)| a.get(id).is_some_and(|v| v >= n))
}
pub(crate) fn merge(a: &mut Clock, b: &Clock) {
    for (k, &n) in b {
        let v = a.entry(k.clone()).or_default();
        *v = (*v).max(n);
    }
}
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
    pub sample: Vec<String>,
}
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

pub(crate) struct Index {
    pub db: Connection,
    pub folder: Folder,
    pub dir: Dir,
    pub id: String,
    pub filter: GlobSet,
    pub pool: Arc<rayon::ThreadPool>,
    pub stop: Arc<AtomicBool>,
    pub scanned: u64,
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
pub(crate) fn hash_file(dir: &Dir, path: &str, size: u64, mtime: i64) -> Result<String> {
    let mut file = dir.open(path)?;
    let mut hash = blake3::Hasher::new();
    hash.update_reader(&mut file)?;
    let m = file.metadata()?;
    ensure!(
        hash.count() == size && stamp(&m)? == mtime && m.len() == size,
        "file changed while reading: {path}"
    );
    Ok(hash.finalize().to_hex().to_string())
}
pub(crate) fn get(db: &Connection, path: &str) -> Result<Option<Entry>> {
    let row = db
        .prepare_cached(&format!("{SELECT} WHERE k=?"))?
        .query_row([key(path)], Entry::row)
        .optional()?;
    if let Some(e) = &row {
        ensure!(
            !e.live() || e.path.nfc().eq(path.nfc()),
            "case collision: {} and {path}",
            e.path
        );
    }
    Ok(row)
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
pub(crate) fn verify_anchor(dir: &Dir, folder: &Folder) -> Result<()> {
    ensure!(
        inspect(dir, MARKER)?.is_some_and(|m| m.is_file() && m.len() == 36)
            && dir.read_to_string(MARKER)? == folder.anchor,
        "root marker changed or drive disconnected"
    );
    Ok(())
}

impl Index {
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
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA recursive_triggers=ON; PRAGMA cache_size=-8192; PRAGMA temp_store=FILE;")?;
        if version == 0 {
            db.execute_batch(SCHEMA)?;
        }
        ensure!(
            db.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))? == "ok",
            "corrupt index, sync halted"
        );
        db.execute_batch("CREATE TABLE IF NOT EXISTS risk(k TEXT PRIMARY KEY,time INTEGER NOT NULL);CREATE INDEX IF NOT EXISTS riskTime ON risk(time);
        CREATE TEMP TABLE seen(k TEXT PRIMARY KEY) WITHOUT ROWID;")?;
        let filter = folder.policy.filter()?;
        let mut index = Self {
            db,
            dir,
            id,
            filter,
            folder,
            pool,
            stop,
            scanned: 0,
            hashed: 0,
            review: None,
        };
        index.configure()?;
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
    pub fn scan(&mut self, changes: Option<&HashSet<String>>, force: bool) -> Result<()> {
        self.check()?;
        self.scanned = 0;
        self.hashed = 0;
        let full = changes.is_none();
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM risk WHERE time<? AND NOT EXISTS(SELECT 1 FROM meta WHERE key='risk_hold')",[now()-60])?;
        let mut scan = Scanner {
            db: &tx,
            dir: &self.dir,
            filter: &self.filter,
            id: &self.id,
            pool: &self.pool,
            eco: self.folder.policy.effective() == crate::Profile::Eco,
            stop: &self.stop,
            full,
            force,
            batch: Vec::with_capacity(512),
            scanned: 0,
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
                if inspect(&self.dir, path)?.is_some_and(|m| m.is_dir()) {
                    scan.full = true;
                    scan.tree(&self.folder.root, path)?;
                    scan.missing(Some(path))?;
                    tx.execute("DELETE FROM seen", [])?;
                    scan.full = false;
                } else {
                    if get(&tx, path)?.is_some_and(|e| e.dir()) {
                        scan.missing(Some(path))?;
                    }
                    scan.one(path)?;
                }
            }
        } else {
            tx.execute("DELETE FROM seen", [])?;
            scan.tree(&self.folder.root, "")?;
            scan.missing(None)?;
            tx.execute("DELETE FROM seen", [])?;
        }
        scan.flush()?;
        self.scanned = scan.scanned;
        self.hashed = scan.hashed;
        verify_anchor(&self.dir, &self.folder)?;
        verify_anchor(
            &Dir::open_ambient_dir(&self.folder.root, ambient_authority())?,
            &self.folder,
        )?;
        tx.commit()?;
        self.refresh_review()
    }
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
    pub fn ack(&self, peer: &str, rev: i64) -> Result<()> {
        self.db.execute("INSERT INTO cursors VALUES(?,?) ON CONFLICT(peer) DO UPDATE SET rev=max(rev,excluded.rev)",params![peer,rev])?;
        Ok(())
    }
    pub fn page(&self, peer: &str, after: i64) -> Result<(Vec<Entry>, i64)> {
        ensure!(self.review.is_none(), "review required");
        let mut stmt = self
            .db
            .prepare_cached(&format!("{SELECT} WHERE rev>? ORDER BY rev LIMIT 256"))?;
        let mut entries = Vec::new();
        let mut end = after;
        let mut size = 0;
        for row in stmt.query_map([after], Entry::row)? {
            let e = row?;
            end = e.rev;
            if e.source != peer && !ignored(&self.filter, &e.path) {
                size += e.size.min(8 << 20);
                entries.push(e);
                if size >= 8 << 20 {
                    break;
                }
            }
        }
        Ok((entries, end))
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
            scanned: self.scanned,
            hashed: self.hashed,
            review: self.review.clone(),
        })
    }
    pub fn refresh_review(&mut self) -> Result<()> {
        let (live, approved): (u64, i64) =
            self.db
                .query_row("SELECT files,approved FROM counts", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
        let mut floor = self.revision()?;
        if self.folder.peers.is_empty() {
            floor = 0;
        }
        for peer in &self.folder.peers {
            floor = floor.min(self.cursor(&peer.fingerprint()?)?);
        }
        let approved = approved.max(floor);
        let count: u64 = self.db.query_row(
            "SELECT count(*) FROM files WHERE rev>? AND hash='' AND source=''",
            [approved],
            |r| r.get(0),
        )?;
        let risk: u64 = self
            .db
            .query_row("SELECT count(*) FROM risk", [], |r| r.get(0))?;
        let recovered: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key='recovered')",
            [],
            |r| r.get(0),
        )?;
        let suspicious = risk >= 100 || risk >= 25 && risk * 5 >= live;
        self.review = self
            .db
            .query_row("SELECT value FROM meta WHERE key='incoming'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .map(|value| serde_json::from_str(&value))
            .transpose()?;
        if recovered
            || suspicious
            || count >= 100
            || (count >= 10 && count * 10 >= live + count)
            || (count > 0 && live == 0)
        {
            if suspicious {
                self.db
                    .execute("INSERT OR REPLACE INTO meta VALUES('risk_hold','1')", [])?;
            }
            let mut stmt=self.db.prepare("SELECT path,rev FROM files WHERE (rev>? AND hash='' AND source='') OR (? AND k IN (SELECT k FROM risk)) ORDER BY rev")?;
            let mut hash = blake3::Hasher::new();
            let mut sample = vec![];
            hash.update(self.folder.anchor.as_bytes());
            if recovered {
                hash.update(&self.revision()?.to_le_bytes());
            }
            let mut count = 0;
            for row in stmt.query_map(params![approved, suspicious], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })? {
                let (path, rev) = row?;
                count += 1;
                hash.update(&rev.to_le_bytes()).update(path.as_bytes());
                if sample.len() < 12 {
                    sample.push(path);
                }
            }
            self.review = Some(Review {
                token: hash.finalize().to_hex().to_string(),
                count,
                reason: if recovered {
                    "recovery"
                } else if suspicious {
                    "mass-overwrite"
                } else {
                    "deletion"
                }
                .into(),
                sample,
            });
        }
        Ok(())
    }
    pub fn approve(&mut self, token: &str) -> Result<()> {
        self.refresh_review()?;
        ensure!(
            self.review.as_ref().is_some_and(|r| r.token == token),
            "review changed; check current list"
        );
        if self
            .review
            .as_ref()
            .is_some_and(|r| r.reason == "incoming-delete")
        {
            let tx = self.db.transaction()?;
            tx.execute("DELETE FROM meta WHERE key='incoming'", [])?;
            tx.execute("INSERT OR REPLACE INTO meta VALUES('accepted',?)", [token])?;
            tx.commit()?;
            return self.refresh_review();
        }
        let rev = self.revision()?;
        let tx = self.db.transaction()?;
        tx.execute("UPDATE counts SET approved=?", [rev])?;
        tx.execute_batch(
            "DELETE FROM risk; DELETE FROM meta WHERE key IN ('recovered','risk_hold');",
        )?;
        tx.commit()?;
        self.refresh_review()
    }
}
// A burst of known encrypted extensions or high-entropy overwrites needs
// review. Ordinary edits and initial indexing do not reread the corpus.
fn looks_encrypted(dir: &Dir, e: &Entry, overwrite: bool) -> Result<bool> {
    use std::io::Read;
    let ext = e
        .path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(
        ext.as_str(),
        "locked" | "encrypted" | "crypt" | "enc" | "ryk" | "ransom"
    ) {
        return Ok(true);
    }
    if !overwrite
        || e.size < 4096
        || matches!(
            ext.as_str(),
            "zip"
                | "jpg"
                | "jpeg"
                | "mp4"
                | "mkv"
                | "gz"
                | "zst"
                | "png"
                | "webp"
                | "mov"
                | "7z"
                | "pdf"
        )
    {
        return Ok(false);
    }
    let mut bytes = [0u8; 4096];
    dir.open(&e.path)?.read_exact(&mut bytes)?;
    let mut freq = [0u16; 256];
    for b in bytes {
        freq[b as usize] += 1;
    }
    let entropy = freq
        .into_iter()
        .filter(|n| *n > 0)
        .map(|n| {
            let p = n as f32 / 4096.;
            -p * p.log2()
        })
        .sum::<f32>();
    Ok(entropy > 7.85)
}

struct Scanner<'a> {
    db: &'a Connection,
    dir: &'a Dir,
    filter: &'a GlobSet,
    id: &'a str,
    pool: &'a rayon::ThreadPool,
    eco: bool,
    stop: &'a AtomicBool,
    full: bool,
    force: bool,
    batch: Vec<Entry>,
    scanned: u64,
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
            self.one(&rel)?;
        }
        Ok(())
    }
    fn one(&mut self, path: &str) -> Result<()> {
        ensure!(!self.stop.load(Ordering::Relaxed), "stopped");
        let m = inspect(self.dir, path)?;
        if self.full {
            ensure!(m.is_some(), "path changed while scanning: {path}");
            self.db
                .prepare_cached("INSERT INTO seen VALUES(?)")?
                .execute([key(path)])
                .with_context(|| format!("case or Unicode collision: {path}"))?;
        }
        let old = get(self.db, path)?;
        self.scanned += 1;
        let mut e = Entry {
            rev: 0,
            path: path.into(),
            size: 0,
            mtime: 0,
            hash: String::new(),
            clock: old.as_ref().map(|o| o.clock.clone()).unwrap_or_default(),
            source: String::new(),
        };
        if let Some(m) = m {
            if m.is_dir() {
                if old.is_some_and(|o| o.dir()) {
                    return Ok(());
                }
                e.hash = "dir".into();
            } else {
                ensure!(m.is_file(), "unsupported special file: {path}");
                e.size = m.len();
                e.mtime = stamp(&m)?;
                if !self.force
                    && old
                        .as_ref()
                        .is_some_and(|o| o.file() && o.size == e.size && o.mtime == e.mtime)
                {
                    return Ok(());
                }
                self.batch.push(e);
                if self.batch.len() >= 512 {
                    self.flush()?;
                }
                return Ok(());
            }
        } else if !old.is_some_and(|o| o.live()) {
            return Ok(());
        }
        local(self.db, self.id, e)
    }
    fn flush(&mut self) -> Result<()> {
        let dir = self.dir;
        let calculate = |e: &mut Entry| -> Result<()> {
            e.hash = hash_file(dir, &e.path, e.size, e.mtime)?;
            Ok(())
        };
        if self.eco || self.batch.len() == 1 || self.pool.current_num_threads() == 1 {
            self.batch.iter_mut().try_for_each(calculate)?;
        } else {
            self.pool
                .install(|| self.batch.par_iter_mut().try_for_each(calculate))?;
        }
        self.hashed += self.batch.len() as u64;
        for e in self.batch.drain(..) {
            let prior = if e.clock.is_empty() {
                None
            } else {
                get(self.db, &e.path)?
            };
            if prior.as_ref().is_some_and(|o| o.hash == e.hash) {
                self.db
                    .prepare_cached("UPDATE files SET mtime=? WHERE k=?")?
                    .execute(params![e.mtime, key(&e.path)])?;
            } else {
                if looks_encrypted(dir, &e, prior.as_ref().is_some_and(Entry::file))? {
                    self.db
                        .prepare_cached("INSERT OR REPLACE INTO risk VALUES(?,?)")?
                        .execute(params![key(&e.path), now()])?;
                }
                local(self.db, self.id, e)?;
            }
        }
        Ok(())
    }
    fn missing(&mut self, parent: Option<&str>) -> Result<()> {
        let (min, max) = parent
            .map(|p| (format!("{}/", key(p)), format!("{}0", key(p))))
            .unwrap_or_else(|| (String::new(), "\u{10ffff}\u{10ffff}".into()));
        // Children must be removed before their parent, even across pages.
        let mut after = max;
        loop {
            let mut stmt=self.db.prepare_cached("SELECT k,path FROM files WHERE k>? AND k<? AND hash!='' AND NOT EXISTS(SELECT 1 FROM seen WHERE seen.k=files.k) ORDER BY k DESC LIMIT 512")?;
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

pub(crate) fn version_path(id: &str) -> Result<String> {
    Ok(format!(".tailsync/versions/{}", Uuid::parse_str(id)?))
}
pub(crate) fn stage_path(e: &Entry) -> String {
    format!(".tailsync/stage/{}-{}", digest(key(&e.path)), e.hash)
}
pub(crate) fn matches_disk(dir: &Dir, path: &str, e: Option<&Entry>, strong: bool) -> Result<bool> {
    let m = inspect(dir, path)?;
    Ok(match (m, e.filter(|v| v.live())) {
        (None, None) => true,
        (Some(m), Some(v)) if v.dir() => m.is_dir(),
        (Some(m), Some(v)) if m.is_file() && v.size == m.len() && v.mtime == stamp(&m)? => {
            !strong || hash_file(dir, path, v.size, v.mtime)? == v.hash
        }
        _ => false,
    })
}
/// Copy via new files only. Hard links would allow later writes to mutate history.
pub(crate) fn copy_verified(dir: &Dir, from: &str, to: &str, hash: &str) -> Result<()> {
    ensure!(
        inspect(dir, from)?.is_some_and(|m| m.is_file()) && inspect(dir, to)?.is_none(),
        "unsafe copy"
    );
    let mut src = dir.open(from)?;
    let mut out = dir.open_with(
        to,
        cap_std::fs::OpenOptions::new().write(true).create_new(true),
    )?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0; src.metadata()?.len().clamp(1, 256 * 1024) as usize];
    use std::io::{Read, Write};
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    if h.finalize().to_hex().as_str() != hash {
        drop(out);
        dir.remove_file(to)?;
        bail!("source changed during copy")
    }
    out.sync_all()?;
    Ok(())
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
        let mut q=self.db.prepare("SELECT * FROM history WHERE ?=0 OR (kind LIKE 'conflict%' AND resolved=0) ORDER BY time DESC,rowid DESC LIMIT 100 OFFSET ?")?;
        Ok(q.query_map(params![conflicts, offset], history_row)?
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
        self.db.execute_batch(include_str!("prune.sql"))?;
        self.db.execute(
            include_str!("retention.sql"),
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
pub(crate) fn journal(db: &Connection, e: &Entry) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO journal VALUES(?,?)")?
        .execute(params![e.path, serde_json::to_vec(e)?])?;
    Ok(())
}
