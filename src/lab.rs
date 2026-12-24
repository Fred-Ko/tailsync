//! Isolated performance and recovery harness using the production wire protocol.
use crate::{
    index::{Index, pool},
    network::{Identity, configure},
    transfer::{Progress, Shared, access, pull, push},
    *,
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::Instant,
};

struct Machine {
    db: Shared,
    root: PathBuf,
    identity: Identity,
}
impl Machine {
    fn create(base: &Path, name: &str) -> Result<Self> {
        let root = base.join(name);
        fs::create_dir(&root)?;
        let home = Home::open(Some(base.join(format!("{name}-state"))))?;
        let folder = home.add("lab", &root, Policy::default())?;
        let identity = Identity::new()?;
        let index = Index::open(
            &home,
            folder,
            identity.id(),
            pool(8)?,
            Arc::new(AtomicBool::new(false)),
        )?;
        Ok(Self {
            db: Arc::new(Mutex::new(index)),
            root,
            identity,
        })
    }
    fn scan(&self, paths: Option<&HashSet<String>>) -> Result<Summary> {
        let mut index = access(&self.db)?;
        index.scan(paths, false)?;
        index.summary()
    }
    fn send(&self, to: &Self) -> Result<Stats> {
        self.link(to, None)
    }
    fn link(&self, to: &Self, cut: Option<u64>) -> Result<Stats> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let socket = TcpStream::connect(listener.local_addr()?)?;
        let (inbound, _) = listener.accept()?;
        configure(&socket)?;
        configure(&inbound)?;
        std::thread::scope(|scope| -> Result<Stats> {
            let worker = scope.spawn(move || -> Result<Stats> {
                let mut tls = to.identity.server(inbound, &self.identity.cert)?;
                pull(&mut tls, &to.db, &self.identity.id(), &Progress::default())
            });
            let mut tls = self.identity.client(socket, &to.identity.cert)?;
            let mut client = Cut {
                inner: &mut tls,
                remaining: cut.unwrap_or(u64::MAX),
            };
            let sent = push(
                &mut client,
                &self.db,
                &to.identity.id(),
                &Progress::default(),
            );
            drop(tls);
            let received = worker.join().unwrap();
            let mut stats = match (sent, received) {
                (Ok(s), Ok(r)) => {
                    let mut s = s;
                    s.conflicts = r.conflicts;
                    s.reused = r.reused;
                    s
                }
                (s, r) => anyhow::bail!("sender: {s:?}; receiver: {r:?}"),
            };
            if stats.batches == 0 {
                stats.logical = 0;
            }
            Ok(stats)
        })
    }
}
struct Cut<T> {
    inner: T,
    remaining: u64,
}
impl<T: Read> Read for Cut<T> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(b)
    }
}
impl<T: Write> Write for Cut<T> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if self.remaining == 0 {
            return Err(std::io::ErrorKind::ConnectionAborted.into());
        }
        let n = self
            .inner
            .write(&b[..b.len().min(self.remaining as usize)])?;
        self.remaining -= n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}
#[derive(Serialize)]
pub struct Bench {
    pub count: usize,
    pub size: u64,
    pub index_ms: f64,
    pub sync_ms: f64,
    pub verify_ms: f64,
    pub change_ms: f64,
    pub changed: usize,
    pub hashed: u64,
    pub delta_ms: f64,
    pub initial: Stats,
    pub delta: Stats,
    pub interrupted_at: u64,
    pub files_per_second: f64,
    pub mib_per_second: f64,
}
fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}
fn generate(path: &Path, i: usize, size: u64) -> Result<()> {
    let mut reader = blake3::Hasher::new()
        .update(&i.to_le_bytes())
        .finalize_xof();
    let mut f = fs::File::create(path)?;
    let mut left = size;
    let mut buf = vec![0; size.min(1 << 20) as usize];
    while left > 0 {
        let n = left.min(buf.len() as u64) as usize;
        reader.fill(&mut buf[..n]);
        f.write_all(&buf[..n])?;
        left -= n as u64;
    }
    Ok(())
}
pub fn benchmark(
    path: Option<PathBuf>,
    count: usize,
    size: u64,
    changed: usize,
    cut: u64,
    index_only: bool,
) -> Result<Bench> {
    ensure!(
        count > 0 && count <= 10_000_000 && size > 0 && changed <= count,
        "invalid benchmark parameters"
    );
    let tmp = if let Some(path) = path {
        tempfile::tempdir_in(path)?
    } else {
        tempfile::tempdir()?
    };
    let need = (count as u64)
        .saturating_mul(size.max(4096))
        .saturating_mul(if index_only { 1 } else { 3 });
    ensure!(
        fs2::available_space(tmp.path())?.saturating_sub(512 << 20) > need,
        "insufficient benchmark space"
    );
    let a = Machine::create(tmp.path(), "A")?;
    let b = Machine::create(tmp.path(), "B")?;
    let filename = |i: usize| format!("{:04}/{i:08}.bin", i / 1000);
    for i in 0..count {
        let file = a.root.join(filename(i));
        if i % 1000 == 0 {
            fs::create_dir(file.parent().unwrap())?;
        }
        generate(&file, i, size)?;
    }
    let t = Instant::now();
    let summary = a.scan(None)?;
    let index_ms = ms(t);
    ensure!(summary.files == count as u64, "incomplete index");
    let t = Instant::now();
    let initial = if index_only {
        Stats::default()
    } else {
        if cut > 0 {
            ensure!(a.link(&b, Some(cut)).is_err(), "cut point exceeds transfer");
        }
        a.send(&b)?
    };
    let sync_ms = ms(t);
    let t = Instant::now();
    if !index_only {
        let mut idx = access(&b.db)?;
        let rev = idx.revision()?;
        idx.scan(None, true)?;
        ensure!(
            idx.revision()? == rev && idx.summary()?.files == count as u64,
            "invalid destination"
        );
    }
    let verify_ms = ms(t);
    let mut paths = HashSet::new();
    for i in 0..changed {
        let p = filename(i * count / changed);
        fs::File::options()
            .append(true)
            .open(a.root.join(&p))?
            .write_all(b"modified")?;
        paths.insert(p);
    }
    let t = Instant::now();
    let summary = a.scan(Some(&paths))?;
    let change_ms = ms(t);
    ensure!(summary.hashed == changed as u64, "missed local change");
    let t = Instant::now();
    let delta = if index_only {
        Stats::default()
    } else {
        a.send(&b)?
    };
    let delta_ms = ms(t);
    if !index_only {
        for path in paths {
            let mut hash = blake3::Hasher::new();
            hash.update_reader(fs::File::open(b.root.join(&path))?)?;
            ensure!(
                hash.finalize().to_hex().as_str()
                    == crate::index::get(&access(&a.db)?.db, &path)?
                        .context("missing source")?
                        .hash,
                "verification failed"
            );
        }
    }
    Ok(Bench {
        count,
        size,
        index_ms,
        sync_ms,
        verify_ms,
        change_ms,
        changed,
        hashed: summary.hashed,
        delta_ms,
        initial,
        delta,
        interrupted_at: cut,
        files_per_second: if index_only {
            0.
        } else {
            count as f64 * 1000. / sync_ms
        },
        mib_per_second: if index_only {
            0.
        } else {
            count as f64 * size as f64 / 1048576. * 1000. / sync_ms
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{get, hash_file, journal, stage_path, version_path};
    fn pair() -> Result<(tempfile::TempDir, Machine, Machine)> {
        let t = tempfile::tempdir()?;
        let a = Machine::create(t.path(), "a")?;
        let b = Machine::create(t.path(), "b")?;
        Ok((t, a, b))
    }
    fn write(m: &Machine, path: &str, data: &str) -> Result<()> {
        fs::write(m.root.join(path), data)?;
        m.scan(None)?;
        Ok(())
    }
    fn text(m: &Machine, path: &str) -> String {
        fs::read_to_string(m.root.join(path)).unwrap()
    }
    #[test]
    fn bidirectional_unicode_empty_and_rename() -> Result<()> {
        let (_t, a, b) = pair()?;
        fs::create_dir_all(a.root.join("사진/비어 있음"))?;
        write(&a, "사진/하나", "hello")?;
        write(&b, "zero", "")?;
        a.send(&b)?;
        b.send(&a)?;
        assert_eq!(text(&b, "사진/하나"), "hello");
        assert!(b.root.join("사진/비어 있음").is_dir());
        assert_eq!(text(&a, "zero"), "");
        assert_eq!(a.send(&b)?.payload, 0);
        fs::rename(a.root.join("사진/하나"), a.root.join("renamed"))?;
        a.scan(None)?;
        let stats = a.send(&b)?;
        assert_eq!(stats.payload, 0);
        assert_eq!(text(&b, "renamed"), "hello");
        assert!(!b.root.join("사진/하나").exists());
        Ok(())
    }
    #[test]
    fn offline_conflict_converges_three_peers() -> Result<()> {
        let (t, a, b) = pair()?;
        let c = Machine::create(t.path(), "c")?;
        write(&a, "p", "base")?;
        a.send(&b)?;
        b.send(&c)?;
        write(&a, "p", "alice")?;
        write(&c, "p", "charlie")?;
        a.send(&b)?;
        c.send(&b)?;
        b.send(&a)?;
        b.send(&c)?;
        assert_eq!(text(&a, "p"), text(&c, "p"));
        assert_eq!(text(&a, "p"), text(&b, "p"));
        let mut idx = access(&b.db)?;
        let h = idx.history(true, 0)?.pop().context("conflict missing")?;
        let saved = text(&b, &version_path(&h.id)?);
        assert_ne!(saved, text(&a, "p"));
        assert!(saved == "alice" || saved == "charlie");
        idx.restore(&h.id, false)?;
        assert_eq!(text(&b, "p"), saved);
        assert!(idx.history(true, 0)?.is_empty());
        drop(idx);
        b.send(&c)?;
        c.send(&a)?;
        assert_eq!(text(&a, "p"), saved);
        Ok(())
    }
    #[test]
    fn edit_beats_delete_and_equal_edits_merge() -> Result<()> {
        let (_t, a, b) = pair()?;
        write(&a, "guard", "keep")?;
        write(&a, "f", "base")?;
        a.send(&b)?;
        write(&a, "f", "same edit")?;
        write(&b, "f", "same edit")?;
        assert_eq!(a.send(&b)?.conflicts, 0);
        b.send(&a)?;
        fs::remove_file(a.root.join("f"))?;
        a.scan(None)?;
        write(&b, "f", "offline edit")?;
        a.send(&b)?;
        b.send(&a)?;
        assert_eq!(text(&a, "f"), "offline edit");
        assert_eq!(text(&b, "f"), "offline edit");
        assert_eq!(access(&b.db)?.history(true, 0)?.len(), 1);
        Ok(())
    }
    #[test]
    fn deletions_bound_to_exact_review_and_marker() -> Result<()> {
        let (_t, a, b) = pair()?;
        for i in 0..20 {
            fs::write(a.root.join(i.to_string()), [i])?;
        }
        a.scan(None)?;
        a.send(&b)?;
        for i in 0..10 {
            fs::remove_file(a.root.join(i.to_string()))?;
        }
        let token = a.scan(None)?.review.unwrap().token;
        assert!(a.send(&b).is_err());
        assert!(b.root.join("0").exists());
        fs::remove_file(a.root.join("10"))?;
        let new = a.scan(None)?.review.unwrap().token;
        assert!(access(&a.db)?.approve(&token).is_err());
        access(&a.db)?.approve(&new)?;
        assert!(a.send(&b).is_err());
        let review = access(&b.db)?.review.clone().unwrap();
        assert_eq!(review.reason, "incoming-delete");
        assert!(b.root.join("0").exists());
        access(&b.db)?.approve(&review.token)?;
        a.send(&b)?;
        assert!(!b.root.join("0").exists());
        assert_eq!(access(&b.db)?.history(false, 0)?.len(), 11);
        fs::remove_file(a.root.join(".tailsync/anchor"))?;
        assert!(a.scan(None).is_err());
        assert!(a.send(&b).is_err());
        Ok(())
    }
    #[test]
    fn interruption_tamper_retry_and_disk_guard() -> Result<()> {
        let (_t, a, b) = pair()?;
        write(&a, "f", "prior")?;
        a.send(&b)?;
        generate(&a.root.join("f"), 42, 8 << 20)?;
        a.scan(None)?;
        assert!(a.link(&b, Some(3 << 20)).is_err());
        assert_eq!(text(&b, "f"), "prior");
        let entry = get(&access(&a.db)?.db, "f")?.unwrap();
        let staged = b.root.join(stage_path(&entry));
        assert!(fs::metadata(&staged)?.len() >= 1 << 20);
        fs::write(&staged, b"tampered")?;
        assert!(a.send(&b).is_err());
        assert_eq!(text(&b, "f"), "prior");
        access(&b.db)?.folder.policy.reserve_mib = 1 << 34;
        assert!(a.send(&b).is_err());
        assert_eq!(text(&b, "f"), "prior");
        access(&b.db)?.folder.policy.reserve_mib = 0;
        assert!(a.link(&b, Some(4 << 20)).is_err());
        assert!(a.send(&b)?.resumed >= 1 << 20);
        assert_eq!(fs::read(b.root.join("f"))?, fs::read(a.root.join("f"))?);
        Ok(())
    }
    #[test]
    fn receiver_changes_before_scan_are_safe() -> Result<()> {
        let (_t, a, b) = pair()?;
        write(&a, "p", "first")?;
        a.send(&b)?;
        write(&a, "p", "next")?;
        fs::write(b.root.join("p"), "not indexed yet")?;
        assert!(a.send(&b).is_err());
        assert_eq!(text(&b, "p"), "not indexed yet");
        b.scan(None)?;
        assert_eq!(a.send(&b)?.conflicts, 1);
        Ok(())
    }
    #[test]
    fn changed_source_not_installed_and_journal_replay() -> Result<()> {
        let (_t, a, b) = pair()?;
        write(&a, "p", "before")?;
        fs::write(a.root.join("p"), "after")?;
        assert!(a.send(&b).is_err());
        assert!(!b.root.join("p").exists());
        a.scan(None)?;
        let e = get(&access(&a.db)?.db, "p")?.unwrap();
        let mut idx = access(&b.db)?;
        journal(&idx.db, &e)?;
        fs::copy(a.root.join("p"), b.root.join("p"))?;
        idx.recover()?;
        let applied = get(&idx.db, "p")?.unwrap();
        assert_eq!(applied.clock, e.clock);
        assert_eq!(hash_file(&idx.dir, "p", e.size, applied.mtime)?, e.hash);
        Ok(())
    }
    #[test]
    fn modes_and_ignore() -> Result<()> {
        let (_t, a, b) = pair()?;
        write(&a, "thumbs.db", "private")?;
        write(&a, "normal", "ok")?;
        access(&b.db)?.folder.policy.mode = Mode::SendOnly;
        assert!(a.send(&b).is_err());
        access(&b.db)?.folder.policy.mode = Mode::ReceiveOnly;
        a.send(&b)?;
        assert!(b.send(&a).is_err());
        assert!(!b.root.join("thumbs.db").exists());
        assert_eq!(text(&b, "normal"), "ok");
        Ok(())
    }
    #[cfg(unix)]
    #[test]
    fn links_are_not_traversed() -> Result<()> {
        let (t, a, b) = pair()?;
        let outside = t.path().join("outside");
        fs::create_dir(&outside)?;
        std::os::unix::fs::symlink(&outside, b.root.join("link"))?;
        fs::create_dir(a.root.join("link"))?;
        write(&a, "link/p", "private")?;
        assert!(a.send(&b).is_err());
        assert!(!outside.join("p").exists());
        assert!(b.scan(None).is_err());
        Ok(())
    }
    #[test]
    fn mass_overwrites_need_a_fresh_review() -> Result<()> {
        let (_t, a, b) = pair()?;
        for i in 0..32 {
            fs::write(a.root.join(i.to_string()), b"text")?;
        }
        a.scan(None)?;
        a.send(&b)?;
        for i in 0..32 {
            generate(&a.root.join(i.to_string()), i, 16384)?;
        }
        let first = a.scan(None)?.review.unwrap();
        assert_eq!(first.reason, "mass-overwrite");
        assert!(a.send(&b).is_err());
        assert_eq!(text(&b, "1"), "text");
        generate(&a.root.join("1"), 55, 32768)?;
        let changed = a.scan(None)?.review.unwrap();
        assert_ne!(first.token, changed.token);
        assert!(access(&a.db)?.approve(&first.token).is_err());
        access(&a.db)?.approve(&changed.token)?;
        a.send(&b)?;
        assert_eq!(fs::metadata(b.root.join("1"))?.len(), 32768);
        Ok(())
    }
    #[test]
    fn directory_events_and_ignored_children() -> Result<()> {
        let (_t, a, b) = pair()?;
        write(&a, "keep", "control")?;
        fs::create_dir_all(a.root.join("nested/sub"))?;
        write(&a, "nested/sub/one", "here")?;
        a.send(&b)?;
        fs::remove_file(a.root.join("nested/sub/one"))?;
        a.scan(Some(&HashSet::from(["nested".into()])))?;
        a.send(&b)?;
        assert!(!b.root.join("nested/sub/one").exists());
        fs::remove_dir_all(a.root.join("nested"))?;
        a.scan(Some(&HashSet::from(["nested".into()])))?;
        a.send(&b)?;
        assert!(!b.root.join("nested").exists());
        Ok(())
    }
    #[test]
    fn retention_keeps_unresolved_edits() -> Result<()> {
        let (_t, a, b) = pair()?;
        write(&a, "f", "start")?;
        a.send(&b)?;
        write(&a, "f", "update")?;
        a.send(&b)?;
        write(&a, "f", "third")?;
        write(&b, "f", "fourth")?;
        a.send(&b)?;
        let mut idx = access(&b.db)?;
        idx.folder.policy.history_mib = 0;
        idx.prune()?;
        let versions = idx.history(false, 0)?;
        assert_eq!(versions.len(), 1);
        let comparison = idx.compare(&versions[0].id)?;
        assert_ne!(comparison.current_text, comparison.archived_text);
        idx.restore(&versions[0].id, true)?;
        idx.prune()?;
        assert!(idx.history(false, 0)?.is_empty());
        Ok(())
    }
    #[test]
    #[cfg(target_os = "linux")]
    fn aliases_never_overwrite() -> Result<()> {
        let (_t, a, _b) = pair()?;
        fs::write(a.root.join("Docs"), "first")?;
        fs::write(a.root.join("docs"), "second")?;
        assert!(a.scan(None).is_err());
        assert_eq!(access(&a.db)?.revision()?, 0);
        assert_eq!(text(&a, "Docs"), "first");
        assert_eq!(text(&a, "docs"), "second");
        Ok(())
    }
    #[test]
    #[cfg(unix)]
    fn staging_hardlink_cannot_modify_external_file() -> Result<()> {
        let (tmp, a, b) = pair()?;
        let outside = tmp.path().join("private");
        fs::write(&outside, b"original")?;
        generate(&a.root.join("large"), 2, 1 << 20)?;
        a.scan(None)?;
        let e = get(&access(&a.db)?.db, "large")?.unwrap();
        fs::hard_link(&outside, b.root.join(stage_path(&e)))?;
        assert!(a.send(&b).is_err());
        assert_eq!(fs::read(&outside)?, b"original");
        assert!(!b.root.join("large").exists());
        Ok(())
    }
    #[test]
    fn delta_with_insert() -> Result<()> {
        let (_t, a, b) = pair()?;
        let path = a.root.join("big");
        generate(&path, 99, 12 << 20)?;
        a.scan(None)?;
        a.send(&b)?;
        let mut data = vec![5; 128 << 10];
        data.extend(fs::read(&path)?);
        fs::write(path, &data)?;
        a.scan(None)?;
        let stats = a.send(&b)?;
        assert!(stats.reused > 10 << 20);
        assert_eq!(fs::read(b.root.join("big"))?, data);
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod crash {
    use super::*;
    use std::{process::Command, time::Duration};
    fn reopen(home: Home) -> Result<Machine> {
        let identity = Identity::load(&home)?;
        let folder = home.settings()?.folder("crash")?.clone();
        let root = folder.root.clone();
        let mut index = Index::open(
            &home,
            folder,
            identity.id(),
            pool(4)?,
            Arc::new(AtomicBool::new(false)),
        )?;
        index.recover()?;
        Ok(Machine {
            db: Arc::new(Mutex::new(index)),
            root,
            identity,
        })
    }
    #[test]
    fn process_kill_resume() -> Result<()> {
        if let Some(workspace) = std::env::var_os("TS_CRASH_CHILD") {
            let base = PathBuf::from(workspace);
            let a = reopen(Home::open(Some(base.join("a")))?)?;
            let b = reopen(Home::open(Some(base.join("b")))?)?;
            a.send(&b)?;
            return Ok(());
        }
        let mib: u64 = std::env::var("TS_CRASH_MIB")
            .unwrap_or("64".into())
            .parse()?;
        ensure!((32..=10240).contains(&mib), "unsupported size");
        let size = mib << 20;
        let tmp = tempfile::tempdir_in("target")?;
        ensure!(
            fs2::available_space(tmp.path())? > size * 2 + (512 << 20),
            "test disk full"
        );
        let init = |name: &str| -> Result<Home> {
            let home = Home::open(Some(tmp.path().join(name)))?;
            let root = tmp.path().join(format!("{name}-data"));
            fs::create_dir(&root)?;
            home.add("crash", &root, Policy::default())?;
            Ok(home)
        };
        let left = init("a")?;
        let right = init("b")?;
        let (stage, final_path, expected) = {
            let a = reopen(left.clone())?;
            let b = reopen(right.clone())?;
            fs::write(a.root.join("file"), "good")?;
            a.scan(None)?;
            a.send(&b)?;
            generate(&a.root.join("file"), 39, size)?;
            a.scan(None)?;
            let e = crate::index::get(&access(&a.db)?.db, "file")?.unwrap();
            (
                b.root.join(crate::index::stage_path(&e)),
                b.root.join("file"),
                e.hash,
            )
        };
        let mut child = Command::new(std::env::current_exe()?)
            .args(["--exact", "lab::crash::process_kill_resume", "--nocapture"])
            .env("TS_CRASH_CHILD", tmp.path().canonicalize()?)
            .spawn()?;
        let start = Instant::now();
        loop {
            if fs::metadata(&stage).is_ok_and(|m| m.len() >= size / 2) {
                break;
            }
            ensure!(
                child.try_wait()?.is_none(),
                "worker ended before interruption"
            );
            if start.elapsed() > Duration::from_secs(240) {
                child.kill()?;
                child.wait()?;
                anyhow::bail!("stalled transfer")
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        child.kill()?;
        child.wait()?;
        ensure!(
            fs::read(&final_path)? == b"good",
            "original overwritten before verification"
        );
        let durable = fs::metadata(&stage)?.len();
        let a = reopen(left)?;
        let b = reopen(right)?;
        let stats = a.send(&b)?;
        ensure!(
            stats.resumed == durable && stats.payload + durable == size,
            "incorrect resume position"
        );
        let mut hash = blake3::Hasher::new();
        hash.update_reader(fs::File::open(final_path)?)?;
        ensure!(
            hash.finalize().to_hex().as_str() == expected,
            "wrong digest"
        );
        println!(
            "killed after {durable} bytes, received {} remaining, verified {size}",
            stats.payload
        );
        Ok(())
    }
}
