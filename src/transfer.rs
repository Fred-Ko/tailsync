//! One-way, paginated replication. Both devices independently push revisions.
//! No SQLite mutex is held while waiting for the remote endpoint.
use crate::{Folder, Mode, Profile, index::*, paths::*};
use anyhow::{Context, Result, bail, ensure};
use cap_std::fs::{Dir, OpenOptions};
use fastcdc::v2020::StreamCDC;
use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{HashMap, HashSet},
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub(crate) type Shared = Arc<Mutex<Index>>;
pub(crate) fn access(db: &Shared) -> Result<MutexGuard<'_, Index>> {
    db.lock()
        .map_err(|_| anyhow::anyhow!("engine lock poisoned"))
}
const BLOCK: usize = 1 << 20;
const SMALL: u64 = 64 << 10;
const MAX_CONTROL: usize = 8 << 20;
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
    pub path: String,
    pub send: bool,
    pub total: u64,
    pub done: u64,
}
#[derive(Default)]
pub(crate) struct Progress {
    next: AtomicU64,
    files: Mutex<HashMap<u64, ActiveFile>>,
    pub sent: AtomicU64,
    pub received: AtomicU64,
    pub active: AtomicU64,
    throttle: Mutex<Option<Instant>>,
}
impl Progress {
    pub fn files(&self) -> Vec<ActiveFile> {
        self.files.lock().unwrap().values().cloned().collect()
    }
    fn pace(&self, n: usize, limit: u64, stop: &AtomicBool) -> Result<()> {
        if limit == 0 {
            return Ok(());
        }
        let duration = Duration::from_secs_f64(n as f64 / (limit as f64 * 1024.0));
        let end = {
            let mut slot = self.throttle.lock().unwrap();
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
pub(crate) fn send_json<W: Write, T: Serialize + ?Sized>(io: &mut W, v: &T) -> Result<()> {
    let bytes = serde_json::to_vec(v)?;
    ensure!(bytes.len() <= MAX_CONTROL, "control limit exceeded");
    io.write_all(&(bytes.len() as u32).to_be_bytes())?;
    io.write_all(&bytes)?;
    io.flush()?;
    Ok(())
}
fn number<R: Read>(io: &mut R) -> Result<u32> {
    let mut b = [0; 4];
    io.read_exact(&mut b)?;
    Ok(u32::from_be_bytes(b))
}
pub(crate) fn read_json<R: Read, T: DeserializeOwned>(io: &mut R) -> Result<T> {
    let len = number(io)? as usize;
    read_frame(io, len)
}
fn read_frame<R: Read, T: DeserializeOwned>(io: &mut R, len: usize) -> Result<T> {
    ensure!(len <= MAX_CONTROL, "invalid control size");
    let mut bytes = vec![0; len];
    io.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}
// Heartbeats are valid only where a peer is expected to be doing local
// disk work. They never acknowledge a revision or extend a data frame.
fn response<T: DeserializeOwned>(io: &mut impl Read) -> Result<T> {
    for _ in 0..3600 {
        let len = number(io)? as usize;
        if len != 0 {
            return read_frame(io, len);
        }
    }
    bail!("peer disk operation stalled")
}
fn disk_work<T: Send>(
    io: &mut impl Write,
    slow: bool,
    work: impl FnOnce() -> Result<T> + Send,
) -> Result<T> {
    if !slow {
        return work();
    }
    std::thread::scope(|scope| {
        let (tx, rx) = crossbeam_channel::bounded(1);
        scope.spawn(move || {
            let _ = tx.send(work());
        });
        loop {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(result) => return result,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    bail!("disk worker ended")
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    io.write_all(&0u32.to_be_bytes())?;
                    io.flush()?;
                }
            }
        }
    })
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
    tracking: bool,
    dir: Dir,
    folder: Folder,
    stop: Arc<AtomicBool>,
    progress: &'a Progress,
    stats: Stats,
}
impl<'a> Session<'a> {
    fn new(db: &Shared, progress: &'a Progress) -> Result<Self> {
        let g = access(db)?;
        g.check()?;
        let dir = g.dir.try_clone()?;
        progress.active.fetch_add(1, Ordering::Relaxed);
        Ok(Self {
            slot: progress.next.fetch_add(1, Ordering::Relaxed),
            tracking: false,
            dir,
            folder: g.folder.clone(),
            stop: g.stop.clone(),
            progress,
            stats: Stats::default(),
        })
    }
    fn track(&mut self, e: &Entry, offset: u64, send: bool) {
        if e.size > SMALL {
            self.tracking = true;
            self.progress.files.lock().unwrap().insert(
                self.slot,
                ActiveFile {
                    path: e.path.clone(),
                    send,
                    total: e.size,
                    done: offset,
                },
            );
        } else if self.tracking {
            self.progress.files.lock().unwrap().remove(&self.slot);
            self.tracking = false;
        }
    }
    fn advance(&self, bytes: usize) {
        if self.tracking
            && let Some(file) = self.progress.files.lock().unwrap().get_mut(&self.slot)
        {
            file.done += bytes as u64;
        }
    }
    fn check(&self) -> Result<()> {
        ensure!(!self.stop.load(Ordering::Relaxed), "session stopped");
        Ok(())
    }
    fn send_chunk(
        &mut self,
        w: &mut impl Write,
        raw: &[u8],
        map: &HashMap<[u8; 32], u32>,
        compress: &mut bool,
    ) -> Result<()> {
        self.check()?;
        let hash = blake3::hash(raw);
        let mut packed = None;
        let tag = if let Some(index) = map.get(hash.as_bytes()) {
            self.stats.reused += raw.len() as u64;
            0x80000000 | *index
        } else {
            if *compress && raw.len() >= 4096 {
                let sample = &raw[..raw.len().min(8192)];
                if zstd::bulk::compress(sample, 1)?.len() * 10 < sample.len() * 9 {
                    let data = zstd::bulk::compress(raw, 1)?;
                    if data.len() * 10 < raw.len() * 9 {
                        packed = Some(data);
                    }
                } else {
                    *compress = false;
                }
            }
            let bytes = packed.as_deref().unwrap_or(raw);
            self.stats.payload += bytes.len() as u64;
            self.progress
                .sent
                .fetch_add(bytes.len() as u64, Ordering::Relaxed);
            bytes.len() as u32
        };
        w.write_all(&(raw.len() as u32).to_be_bytes())?;
        w.write_all(&tag.to_be_bytes())?;
        w.write_all(hash.as_bytes())?;
        if tag & 0x80000000 == 0 {
            let bytes = packed.as_deref().unwrap_or(raw);
            let limit = self.folder.policy.bandwidth_kib;
            if limit == 0 {
                w.write_all(bytes)?;
            } else {
                for slice in bytes.chunks((limit * 1024).min(64 * 1024) as usize) {
                    w.write_all(slice)?;
                    w.flush()?;
                    self.progress.pace(slice.len(), limit, &self.stop)?;
                }
            }
        }
        self.advance(raw.len());
        Ok(())
    }
    fn send_file(
        &mut self,
        w: &mut impl Write,
        e: &Entry,
        need: Need,
        buffer: &mut [u8],
    ) -> Result<()> {
        ensure!(
            e.file()
                && need.offset <= e.size
                && need.blocks.len().is_multiple_of(64)
                && need.blocks.len() <= MAX_BLOCKS * 64,
            "invalid request"
        );
        ensure!(
            matches_disk(&self.dir, &e.path, Some(e), false)?,
            "source changed: {}",
            e.path
        );
        self.track(e, need.offset, true);
        let mut f = self.dir.open(&e.path)?;
        f.seek(SeekFrom::Start(need.offset))?;
        self.stats.resumed += need.offset;
        self.stats.logical += e.size;
        self.stats.files += 1;
        let mut compress = self.folder.policy.effective() != Profile::Eco && e.size > SMALL;
        let mut left = e.size - need.offset;
        let blocks = hex::decode(need.blocks)?;
        let map: HashMap<[u8; 32], u32> = blocks
            .as_chunks::<32>()
            .0
            .iter()
            .enumerate()
            .map(|(i, b)| (*b, i as u32))
            .collect();
        if map.is_empty() {
            while left > 0 {
                let n = left.min(BLOCK as u64) as usize;
                f.read_exact(&mut buffer[..n])?;
                self.send_chunk(w, &buffer[..n], &map, &mut compress)?;
                left -= n as u64;
            }
        } else {
            for chunk in StreamCDC::new((&mut f).take(left), 64 << 10, 256 << 10, BLOCK) {
                let chunk = chunk?;
                self.send_chunk(w, &chunk.data, &map, &mut compress)?;
                left -= chunk.length as u64;
            }
        }
        ensure!(
            left == 0 && stamp(&f.metadata()?)? == e.mtime,
            "source changed during transfer"
        );
        Ok(())
    }
}
impl Drop for Session<'_> {
    fn drop(&mut self) {
        self.progress.files.lock().unwrap().remove(&self.slot);
        self.progress.active.fetch_sub(1, Ordering::Relaxed);
    }
}
pub(crate) fn push(
    io: &mut (impl Read + Write),
    db: &Shared,
    peer: &str,
    progress: &Progress,
) -> Result<Stats> {
    let mut s = Session::new(db, progress)?;
    ensure!(s.folder.policy.mode != Mode::ReceiveOnly, "receive only");
    let mut after = access(db)?.cursor(peer)?;
    let mut buffer = vec![0; BLOCK];
    loop {
        s.check()?;
        verify_anchor(&s.dir, &s.folder)?;
        let (entries, end) = access(db)?.page(peer, after)?;
        if end == after {
            send_json(io, &Vec::<Entry>::new())?;
            break;
        }
        if !entries.is_empty() {
            send_json(io, &entries)?;
            let needs: Vec<Option<Need>> = response(io)?;
            ensure!(needs.len() == entries.len(), "invalid request count");
            let mut w = BufWriter::with_capacity(256 << 10, &mut *io);
            for (e, n) in entries.iter().zip(needs) {
                if let Some(need) = n {
                    s.send_file(&mut w, e, need, &mut buffer)?;
                }
            }
            w.flush()?;
            drop(w);
            let ack: bool = response(io)?;
            ensure!(ack, "batch rejected");
            s.stats.batches += 1;
        }
        access(db)?.ack(peer, end)?;
        after = end;
    }
    Ok(s.stats.clone())
}

struct Resume {
    file: cap_std::fs::File,
    hasher: blake3::Hasher,
    modified: i64,
}
struct Plan {
    resume: Option<Box<Resume>>,
    remote: Entry,
    old: Option<Entry>,
    result: Entry,
    conflict: bool,
    replace: bool,
    stage: Option<String>,
    backup: Option<String>,
    basis: Vec<(u64, usize)>,
    offset: u64,
}
fn plan(
    db: &Connection,
    mut remote: Entry,
    peer: &str,
    id: &str,
    receive_only: bool,
) -> Result<Option<Plan>> {
    let old = get(db, &remote.path)?;
    if let Some(e) = old.as_ref().filter(|v| v.live()) {
        remote.path.clone_from(&e.path);
    }
    let empty = Clock::new();
    let clock = old.as_ref().map_or(&empty, |e| &e.clock);
    ensure!(
        remote.clock.get(id).copied().unwrap_or(0) <= clock.get(id).copied().unwrap_or(0),
        "peer claims unknown local revision"
    );
    if dominates(clock, &remote.clock) && !receive_only {
        if clock == &remote.clock {
            ensure!(
                old.as_ref().is_some_and(|e| e.hash == remote.hash),
                "inconsistent vector"
            );
        }
        return Ok(None);
    }
    let concurrent = !dominates(&remote.clock, clock);
    let different = old.as_ref().is_none_or(|e| e.hash != remote.hash);
    let conflict = concurrent && different;
    // Live data outranks a deletion. Equal vectors never depend on wall clocks.
    let replace = different
        && (receive_only || !concurrent || old.as_ref().is_none_or(|e| remote.hash > e.hash));
    let mut result = if replace {
        remote.clone()
    } else {
        old.clone().context("missing local entry")?
    };
    if !receive_only {
        merge(&mut result.clock, clock);
        merge(&mut result.clock, &remote.clock);
    }
    result.source = if concurrent && !receive_only {
        String::new()
    } else {
        peer.into()
    };
    Ok(Some(Plan {
        resume: None,
        remote,
        old,
        result,
        conflict,
        replace,
        stage: None,
        backup: None,
        basis: vec![],
        offset: 0,
    }))
}
fn reusable(db: &Connection, e: &Entry) -> Result<Option<String>> {
    let live: Option<String> = db
        .query_row(
            "SELECT path FROM files WHERE hash=? AND hash!='' AND hash!='dir' LIMIT 1",
            [&e.hash],
            |r| r.get(0),
        )
        .optional()?;
    if live.is_some() {
        return Ok(live);
    }
    let id: Option<String> = db
        .query_row(
            "SELECT id FROM history WHERE hash=? LIMIT 1",
            [&e.hash],
            |r| r.get(0),
        )
        .optional()?;
    id.map(|v| version_path(&v)).transpose()
}
impl Session<'_> {
    fn request(
        &mut self,
        p: &mut Plan,
        copy: Option<String>,
        block_budget: &mut usize,
    ) -> Result<Option<Need>> {
        let e = &p.remote;
        if !e.file() || (!p.replace && !p.conflict) {
            return Ok(None);
        }
        let stage = stage_path(e);
        p.stage = Some(stage.clone());
        let existing = inspect(&self.dir, &stage)?;
        ensure!(
            existing.as_ref().is_none_or(|m| m.is_file()),
            "invalid stage"
        );
        if existing.is_none()
            && let Some(path) = copy
            && inspect(&self.dir, &path)?.is_some_and(|m| m.is_file())
        {
            copy_verified(&self.dir, &path, &stage, &e.hash)?;
            self.stats.reused += e.size;
            return Ok(None);
        }
        let mut need = Need::default();
        if let Some(m) = existing {
            if m.len() <= e.size && e.size > SMALL {
                p.offset = m.len();
                need.offset = p.offset;
                if p.offset > 0 {
                    let mut file = self
                        .dir
                        .open_with(&stage, OpenOptions::new().read(true).append(true))?;
                    exclusive_stage(&file)?;
                    let modified = stamp(&file.metadata()?)?;
                    let mut hasher = blake3::Hasher::new();
                    let mut buf = vec![0; BLOCK];
                    while hasher.count() < p.offset {
                        self.check()?;
                        let n = file.read(&mut buf)?;
                        ensure!(n > 0, "checkpoint truncated");
                        hasher.update(&buf[..n]);
                    }
                    ensure!(hasher.count() == p.offset, "checkpoint changed");
                    p.resume = Some(Box::new(Resume {
                        file,
                        hasher,
                        modified,
                    }));
                }
            } else {
                self.dir.remove_file(&stage)?;
            }
        }
        if e.size >= 4 << 20 && p.offset == 0 && p.old.as_ref().is_some_and(Entry::file) {
            let file = self.dir.open(&e.path)?;
            for chunk in StreamCDC::new(file, 64 << 10, 256 << 10, BLOCK).take(*block_budget) {
                self.check()?;
                let c = chunk?;
                p.basis.push((c.offset, c.length));
                *block_budget -= 1;
                need.blocks
                    .push_str(blake3::hash(&c.data).to_hex().as_str());
            }
        }
        Ok(Some(need))
    }
    fn receive_file(&mut self, r: &mut impl Read, p: &mut Plan, buffer: &mut [u8]) -> Result<()> {
        let stage = p.stage.as_ref().context("no stage")?;
        self.track(&p.remote, p.offset, false);
        let (mut hasher, mut f) = if let Some(resume) = p.resume.take() {
            let metadata = resume.file.metadata()?;
            ensure!(
                metadata.len() == p.offset && stamp(&metadata)? == resume.modified,
                "checkpoint changed before data"
            );
            exclusive_stage(&resume.file)?;
            (resume.hasher, resume.file)
        } else {
            if inspect(&self.dir, stage)?.is_some() {
                self.dir.remove_file(stage)?;
            }
            (
                blake3::Hasher::new(),
                self.dir
                    .open_with(stage, OpenOptions::new().create_new(true).write(true))?,
            )
        };
        self.stats.resumed += p.offset;
        let mut basis = if !p.basis.is_empty() {
            Some(self.dir.open(&p.remote.path)?)
        } else {
            None
        };
        let mut left = p.remote.size - p.offset;
        while left > 0 {
            self.check()?;
            let raw = number(r)? as usize;
            let tag = number(r)?;
            ensure!(
                raw > 0 && raw <= BLOCK && raw as u64 <= left,
                "bad chunk length"
            );
            let mut expected = [0; 32];
            r.read_exact(&mut expected)?;
            let unpacked;
            let data = if tag & 0x80000000 != 0 {
                let (offset, size) = p
                    .basis
                    .get((tag & 0x7fffffff) as usize)
                    .context("invalid chunk reference")?;
                ensure!(*size == raw, "basis size mismatch");
                let source = basis.as_mut().context("missing basis")?;
                source.seek(SeekFrom::Start(*offset))?;
                source.read_exact(&mut buffer[..raw])?;
                self.stats.reused += raw as u64;
                &buffer[..raw]
            } else {
                let n = tag as usize;
                ensure!(n > 0 && n <= raw, "invalid payload length");
                r.read_exact(&mut buffer[..n])?;
                self.progress
                    .received
                    .fetch_add(n as u64, Ordering::Relaxed);
                self.stats.payload += n as u64;
                if n == raw {
                    &buffer[..n]
                } else {
                    unpacked = zstd::bulk::decompress(&buffer[..n], raw)?;
                    ensure!(unpacked.len() == raw, "invalid decompressed length");
                    &unpacked[..]
                }
            };
            ensure!(
                blake3::hash(data).as_bytes() == &expected,
                "chunk verification failed"
            );
            hasher.update(data);
            f.write_all(data)?;
            self.advance(raw);
            left -= raw as u64;
        }
        if hasher.finalize().to_hex().as_str() != p.remote.hash {
            drop(f);
            self.dir.remove_file(stage)?;
            bail!("file verification failed")
        }
        if p.remote.size > SMALL {
            f.sync_all()?;
        }
        self.stats.files += 1;
        self.stats.logical += p.remote.size;
        Ok(())
    }
}

type Prepared = Option<(Plan, Option<String>)>;
fn prepare(db: &Shared, entries: Vec<Entry>, peer: &str) -> Result<Vec<Prepared>> {
    let mut index = access(db)?;
    index.check()?;
    ensure!(index.folder.policy.mode != Mode::SendOnly, "send only");
    ensure!(index.review.is_none(), "pending deletion review");
    let mut paths = HashSet::new();
    let mut plans = Vec::with_capacity(entries.len());
    let mut required = 0u64;
    for e in entries {
        e.valid()?;
        ensure!(paths.insert(key(&e.path)), "duplicate path");
        if ignored(&index.filter, &e.path) {
            plans.push(None);
            continue;
        }
        let p = plan(
            &index.db,
            e,
            peer,
            &index.id,
            index.folder.policy.mode == Mode::ReceiveOnly,
        )?;
        if let Some(p) = p {
            let copy = if p.remote.file() && (p.replace || p.conflict) {
                let offset = inspect(&index.dir, &stage_path(&p.remote))?.map_or(0, |m| m.len());
                required = required.saturating_add(p.remote.size.saturating_sub(offset));
                reusable(&index.db, &p.remote)?
            } else {
                None
            };
            if p.replace
                && let Some(e) = &p.old
            {
                required = required.saturating_add(e.size);
            }
            if p.conflict {
                required = required.saturating_add(p.remote.size);
            }
            ensure!(
                matches_disk(&index.dir, &p.remote.path, p.old.as_ref(), false)?,
                "local change awaiting scan: {}",
                p.remote.path
            );
            plans.push(Some((p, copy)));
        } else {
            plans.push(None);
        }
    }
    ensure!(
        fs2::available_space(&index.folder.root)?
            .saturating_sub(index.folder.policy.reserve_mib << 20)
            >= required,
        "insufficient free space"
    );
    // Never trust the sender's review UI. The receiver grants a one-time
    // permit bound to the peer, local versions and exact incoming tombstones.
    let deletes: Vec<_> = plans
        .iter()
        .flatten()
        .map(|(p, _)| p)
        .filter(|p| p.replace && !p.result.live() && p.old.as_ref().is_some_and(Entry::file))
        .collect();
    if !deletes.is_empty() {
        let live: u64 = index
            .db
            .query_row("SELECT files FROM counts", [], |r| r.get(0))?;
        let recent:u64=index.db.query_row("SELECT count(*) FROM history WHERE time>=? AND kind='delete' AND rowid>coalesce((SELECT CAST(value AS INTEGER) FROM meta WHERE key='delete_floor'),0)",[crate::now()-60],|r|r.get(0))?;
        let count = deletes.len() as u64;
        if count >= live
            || count + recent >= 100
            || (count + recent >= 10 && (count + recent) * 10 >= live + recent)
        {
            let mut h = blake3::Hasher::new();
            h.update(peer.as_bytes())
                .update(index.folder.anchor.as_bytes());
            for p in &deletes {
                h.update(&serde_json::to_vec(&(&p.old, &p.remote))?);
            }
            let token = h.finalize().to_hex().to_string();
            let allow: bool = index.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM meta WHERE key='accepted' AND value=?)",
                [&token],
                |r| r.get(0),
            )?;
            if !allow {
                let review = Review {
                    token,
                    count,
                    reason: "incoming-delete".into(),
                    sample: deletes
                        .iter()
                        .take(12)
                        .map(|p| p.result.path.clone())
                        .collect(),
                };
                index.db.execute(
                    "INSERT OR REPLACE INTO meta VALUES('incoming',?)",
                    [serde_json::to_string(&review)?],
                )?;
                index.review = Some(review);
                bail!("incoming deletion requires approval")
            }
        }
    }
    Ok(plans)
}
fn apply(index: &mut Index, plans: &mut [Plan]) -> Result<()> {
    index.check()?;
    let dir = &index.dir;
    let tx = index.db.transaction()?;
    for p in plans.iter() {
        let path = &p.remote.path;
        let current = get(&tx, path)?;
        ensure!(
            current == p.old && matches_disk(dir, path, current.as_ref(), false)?,
            "destination changed: {path}"
        );
        if p.replace
            && let Some(old) = p.old.as_ref().filter(|e| e.file())
        {
            archive_record(
                &tx,
                old,
                p.backup.as_deref().context("missing rollback version")?,
                if p.conflict {
                    "conflict-edit"
                } else if p.result.live() {
                    "replace"
                } else {
                    "delete"
                },
            )?;
        }
        if p.conflict {
            if !p.replace && p.remote.file() {
                archive(
                    &tx,
                    dir,
                    &p.remote,
                    p.stage.as_ref().context("missing conflict")?,
                    "conflict-edit",
                )?;
            } else if p.result.file()
                && (!p.remote.live() || p.old.as_ref().is_some_and(|e| !e.live()))
            {
                archive(
                    &tx,
                    dir,
                    &p.result,
                    p.stage.as_deref().unwrap_or(path),
                    "conflict-delete",
                )?;
            }
        }
        if p.replace {
            journal(&tx, &p.result)?;
        }
    }
    #[cfg(unix)]
    if plans.iter().any(|p| p.backup.is_some() || p.conflict) {
        dir.open(".tailsync/versions")?.sync_all()?;
    }
    tx.commit()?;
    // Directory removals run last and never remove children recursively.
    plans.sort_by_key(|p| {
        if !p.result.live() && p.old.as_ref().is_some_and(Entry::dir) {
            usize::MAX - p.result.path.len()
        } else {
            0
        }
    });
    for p in plans.iter_mut() {
        let e = &mut p.result;
        if p.replace {
            let path = &e.path;
            ensure!(
                matches_disk(dir, path, p.old.as_ref(), false)?,
                "destination changed before commit: {path}"
            );
            if e.live() {
                ensure_parent(dir, path)?;
                if e.dir() {
                    if p.old.as_ref().is_some_and(Entry::file) {
                        dir.remove_file(path)?;
                    }
                    if inspect(dir, path)?.is_none() {
                        dir.create_dir(path)?;
                    }
                } else {
                    let stage = p.stage.as_ref().context("missing staged file")?;
                    ensure!(
                        inspect(dir, stage)?.is_some_and(|m| m.is_file() && m.len() == e.size),
                        "staging changed"
                    );
                    if p.old.as_ref().is_some_and(Entry::dir) {
                        dir.remove_dir(path)?;
                    }
                    if p.old.as_ref().is_none_or(|v| !v.live()) {
                        // A concurrently created file must win this race.
                        dir.hard_link(stage, dir, path)
                            .context("atomic creation requires hard link support")?;
                        dir.remove_file(stage)?;
                    } else {
                        dir.rename(stage, dir, path)?;
                    }
                    e.mtime = stamp(&dir.metadata(path)?)?;
                }
            } else if let Some(old) = &p.old {
                if old.dir() {
                    match dir.remove_dir(path) {
                        Ok(()) => {}
                        Err(err) if err.kind() == std::io::ErrorKind::DirectoryNotEmpty => {}
                        Err(err) => return Err(err.into()),
                    }
                } else if old.file() {
                    dir.remove_file(path)?;
                }
            }
        } else if let Some(tmp) = &p.stage {
            dir.remove_file(tmp)?;
        }
    }
    #[cfg(unix)]
    {
        let mut parents = HashSet::new();
        for p in plans.iter().filter(|p| p.replace) {
            let parent = p.result.path.rsplit_once('/').map_or(".", |(dir, _)| dir);
            if parents.insert(parent) && inspect(dir, parent)?.is_some_and(|m| m.is_dir()) {
                dir.open(parent)?.sync_all()?;
            }
        }
    }
    let tx = index.db.transaction()?;
    for p in plans.iter() {
        put(&tx, &p.result)?;
        if p.replace {
            tx.prepare_cached("DELETE FROM journal WHERE path=?")?
                .execute([&p.result.path])?;
        }
    }
    if plans.iter().any(|p| p.replace && !p.result.live())
        && tx.execute("DELETE FROM meta WHERE key='accepted'", [])? != 0
    {
        tx.execute(
            "INSERT OR REPLACE INTO meta SELECT 'delete_floor',coalesce(max(rowid),0) FROM history",
            [],
        )?;
    }
    tx.commit()?;
    Ok(())
}
pub(crate) fn pull(
    io: &mut (impl Read + Write),
    db: &Shared,
    peer: &str,
    progress: &Progress,
) -> Result<Stats> {
    let mut s = Session::new(db, progress)?;
    let mut buffer = vec![0; BLOCK];
    loop {
        s.check()?;
        let entries: Vec<Entry> = read_json(io)?;
        ensure!(entries.len() <= 256, "page too large");
        if entries.is_empty() {
            break;
        }
        let prepared = prepare(db, entries, peer)?;
        let slow = prepared.iter().flatten().any(|(p, _)| {
            p.remote.size >= 64 << 20 || p.old.as_ref().is_some_and(|e| e.size >= 64 << 20)
        });
        let (mut plans, needs) = disk_work(io, slow, || {
            let mut block_budget = MAX_BLOCKS;
            let mut plans = vec![];
            let mut needs = vec![];
            for item in prepared {
                if let Some((mut p, copy)) = item {
                    let n = s.request(&mut p, copy, &mut block_budget)?;
                    if p.replace && p.old.as_ref().is_some_and(Entry::file) {
                        p.backup = Some(uuid::Uuid::new_v4().to_string());
                    }
                    if p.conflict {
                        s.stats.conflicts += 1;
                    }
                    plans.push((p, n.is_some()));
                    needs.push(n);
                } else {
                    needs.push(None);
                }
            }
            Ok((plans, needs))
        })?;
        send_json(io, &needs)?;
        for (p, need) in &mut plans {
            if *need {
                s.receive_file(io, p, &mut buffer)?;
            }
        }
        disk_work(io, slow, || {
            if !plans.is_empty() {
                // Issue all small writes before the durability barrier so the
                // filesystem can coalesce them into a single journal transaction.
                static IO: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
                let sync = |(p, received): &(Plan, bool)| -> Result<()> {
                    if *received && p.remote.size <= SMALL {
                        let file = s.dir.open_with(
                            p.stage.as_ref().context("stage")?,
                            OpenOptions::new().write(true),
                        )?;
                        file.sync_data()?;
                    }
                    if let Some(id) = &p.backup {
                        let old = p.old.as_ref().context("no previous file")?;
                        copy_verified(&s.dir, &old.path, &version_path(id)?, &old.hash)?;
                    }
                    Ok(())
                };
                if plans.len() < 2 || s.folder.policy.effective() == Profile::Eco {
                    plans.iter().try_for_each(sync)?;
                } else {
                    let hashers = access(db)?.pool.clone();
                    if s.folder.policy.effective() == Profile::Performance && IO.get().is_none() {
                        // Bound blocking disk waits separately from CPU work. Use the
                        // existing pool on machines where extra threads cannot start.
                        let workers = std::thread::available_parallelism()
                            .map_or(8, |n| n.get() * 2)
                            .min(64);
                        if let Ok(io) = rayon::ThreadPoolBuilder::new()
                            .num_threads(workers)
                            .thread_name(|n| format!("flush-{n}"))
                            .stack_size(512 << 10)
                            .build()
                        {
                            let _ = IO.set(io);
                        }
                    }
                    let pool = if s.folder.policy.effective() == Profile::Performance {
                        IO.get().unwrap_or(&hashers)
                    } else {
                        &hashers
                    };
                    pool.install(|| plans.par_iter().try_for_each(sync))?;
                }
                let mut index = access(db)?;
                if let Err(e) = apply(
                    &mut index,
                    &mut plans.into_iter().map(|(p, _)| p).collect::<Vec<_>>(),
                ) {
                    index.recover()?;
                    return Err(e);
                }
            }
            Ok(())
        })?;
        send_json(io, &true)?;
        s.stats.batches += 1;
    }
    Ok(s.stats.clone())
}
#[cfg(test)]
mod tests {
    use super::*;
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
