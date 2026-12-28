//! Isolated performance and recovery harness using the production wire protocol.
use crate::{
    index::{Index, Shared, access, pool},
    network::{Identity, configure},
    transfer::{Progress, pull, push},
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
        self.measured_link(to, cut, &Progress::default())
    }

    fn measured_link(&self, to: &Self, cut: Option<u64>, progress: &Progress) -> Result<Stats> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let socket = TcpStream::connect(listener.local_addr()?)?;
        let (inbound, _) = listener.accept()?;
        configure(&socket)?;
        configure(&inbound)?;
        std::thread::scope(|scope| -> Result<Stats> {
            let worker = scope.spawn(move || -> Result<Stats> {
                let mut tls = to.identity.server(inbound, &self.identity.cert)?;
                pull(
                    &mut tls,
                    &to.db,
                    &self.identity.id(),
                    &Progress::default(),
                    || Ok(()),
                )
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
                progress,
                || Ok(()),
            );
            // 빈 마지막 페이지에는 별도의 수신 확인이 없다. Windows에서 수신자가
            // 그 페이지를 읽기 전에 소켓을 닫으면 정상 전송도 중단될 수 있다.
            // 실패한 전송만 즉시 닫아 본문을 기다리는 수신자를 깨운다.
            if sent.is_err() {
                drop(tls);
            }
            let received = worker
                .join()
                .map_err(|_| anyhow::anyhow!("The benchmark receiver stopped unexpectedly"))?;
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

pub(crate) fn generate(path: &Path, i: usize, size: u64) -> Result<()> {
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
        count > 0 && count <= 10_000_000 && changed <= count,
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
            fs::create_dir(file.parent().context("missing benchmark parent")?)?;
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
mod throughput;

#[cfg(all(test, target_os = "linux"))]
mod crash;

#[cfg(test)]
mod tests;
