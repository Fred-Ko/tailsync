//! Opt-in two-machine measurements. Only exchange the two public *.json
//! descriptors through a trusted channel. Both devices have fresh roots,
//! identities and ports. A single clock measures local write to remote ACK.
use super::*;
use std::io::{Read, Write};
use std::{env, fs, path::Path};

const SHARE: &str = "TailSync measurement";
const PROBES: usize = 10;

fn wait_until(mut ready: impl FnMut() -> Result<bool>, limit: Duration) -> Result<()> {
    let start = Instant::now();
    while !ready()? {
        ensure!(start.elapsed() < limit, "measurement timeout");
        thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

#[derive(Default)]
struct Samples {
    ipc: Vec<Duration>,
    working: Vec<Duration>,
    last_pending: Option<(u64, Instant)>,
    queue_delays: Vec<Duration>,
}

impl Samples {
    fn status(&mut self, home: &Home) -> Result<Status> {
        let t = Instant::now();
        let mut reply = home.command(Action::Status)?;
        let elapsed = t.elapsed();
        self.ipc.push(elapsed);
        let s: Status = serde_json::from_value(reply["states"][0].take())?;
        ensure!(
            s.error.is_none() && s.summary.review.is_none(),
            "folder unavailable: {:?}",
            s.error
        );
        if s.active != 0 || s.scanning {
            self.working.push(elapsed);
        }
        if s.active > 0 && s.summary.pending > 0 {
            if let Some((pending, time)) = self.last_pending
                && s.summary.pending < pending
            {
                self.queue_delays.push(time.elapsed());
            }
            if self
                .last_pending
                .is_none_or(|(previous, _)| previous != s.summary.pending)
            {
                self.last_pending = Some((s.summary.pending, Instant::now()));
            }
        } else {
            self.last_pending = None;
        }
        Ok(s)
    }

    fn wait(&mut self, home: &Home, files: u64, interval: Duration) -> Result<Status> {
        let start = Instant::now();
        loop {
            let s = self.status(home)?;
            if s.peers.values().any(|p| {
                p.error
                    .as_deref()
                    .is_some_and(|e| e.contains("insufficient free space"))
            }) {
                anyhow::bail!("benchmark disk reserve reached")
            }
            if s.summary.files == files
                && !s.scanning
                && s.active == 0
                && s.summary.pending == 0
                && s.peers.values().any(|p| p.connected)
            {
                return Ok(s);
            }
            ensure!(
                start.elapsed() < Duration::from_secs(1200),
                "timeout, expected {files} files, got {}, pending {}, error {:?}",
                s.summary.files,
                s.summary.pending,
                s.peers.values().find_map(|p| p.error.as_deref())
            );
            thread::sleep(interval);
        }
    }

    fn burst(
        &mut self,
        home: &Home,
        root: &Path,
        sender: bool,
        count: usize,
        probe: bool,
    ) -> Result<()> {
        let tick = Duration::from_millis(1);

        let seed = root.join("seed.bin");
        let mut data = vec![0; 2_000_000];
        blake3::Hasher::new()
            .update(b"TailSync B05")
            .finalize_xof()
            .fill(&mut data);
        let before = if sender {
            self.wait(home, 0, tick)?;
            let mut idle = Vec::new();
            for _ in 0..100 {
                let start = Instant::now();
                let _ = home.command(Action::Status)?;
                idle.push(start.elapsed());
            }
            idle.sort_unstable();
            println!(
                "U01 median_us={} p95_us={} max_us={}",
                idle[50].as_micros(),
                idle[95].as_micros(),
                idle[99].as_micros()
            );
            for n in 1..=PROBES {
                let t = Instant::now();
                fs::write(root.join(format!("probe-{n}")), &data[n..n + 1024])?;
                self.wait(home, n as u64, tick)?;
                println!("R01 ack_us={}", t.elapsed().as_micros());
            }
            fs::write(&seed, &data)?;
            self.wait(home, PROBES as u64 + 1, tick)?.sent
        } else {
            0
        };
        let t = Instant::now();
        if sender {
            for i in 0..count {
                if i % 128 == 0 {
                    ensure!(fs2::available_space(root)? > 5 << 30, "benchmark reserve");
                }
                fs::copy(&seed, root.join(format!("{i}.bin")))?;
            }
        }
        let created = t.elapsed();
        if probe {
            let small = root.join("small");
            let echo = root.join("echo");
            if sender {
                wait_until(
                    || Ok(self.status(home)?.active > 0),
                    Duration::from_secs(30),
                )?;
                let started = Instant::now();
                fs::write(&small, &data[100..1124])?;
                wait_until(
                    || Ok(fs::read(&echo).is_ok_and(|v| v == b"ok")),
                    Duration::from_secs(120),
                )?;
                println!("B10 round_trip_us={}", started.elapsed().as_micros());
            } else {
                wait_until(
                    || Ok(fs::read(&small).is_ok_and(|v| v == data[100..1124])),
                    Duration::from_secs(120),
                )?;
                fs::write(echo, b"ok")?;
            }
        }
        let total = PROBES + 1 + count + if probe { 2 } else { 0 };
        let after = self.wait(home, total as u64, Duration::from_millis(10))?;
        let ack = t.elapsed();
        if sender {
            println!(
                "count={count} create_ms={} ack_ms={} after_last_ms={} extra_payload={}",
                created.as_millis(),
                ack.as_millis(),
                (ack - created).as_millis(),
                after.sent - before
            );
            ensure!(
                after.sent - before == if probe { 1024 } else { 0 },
                "duplicate payload"
            );
        } else {
            let start = Instant::now();
            for n in 1..=PROBES {
                ensure!(
                    fs::read(root.join(format!("probe-{n}")))? == data[n..n + 1024],
                    "probe mismatch"
                );
            }
            ensure!(fs::read(seed)? == data, "seed mismatch");
            for i in 0..count {
                ensure!(
                    fs::read(root.join(format!("{i}.bin")))? == data,
                    "duplicate mismatch"
                );
            }
            println!(
                "count={count} verify_ms={} reused={}",
                start.elapsed().as_millis(),
                after.reused
            );
            ensure!(
                after.reused == data.len() as u64 * count as u64,
                "unexpected reuse"
            );
        }
        Ok(())
    }

    fn report(&mut self) {
        if !self.queue_delays.is_empty() {
            self.queue_delays.sort_unstable();
            let n = self.queue_delays.len();
            println!(
                "U04 changes={n} median_ms={} max_ms={}",
                self.queue_delays[n / 2].as_millis(),
                self.queue_delays[n - 1].as_millis()
            );
        }
        self.working.sort_unstable();
        let n = self.working.len();
        if n > 0 {
            println!(
                "U02 n={n} median_us={} p95_us={} max_us={}",
                self.working[n / 2].as_micros(),
                self.working[n * 95 / 100].as_micros(),
                self.working[n - 1].as_micros()
            );
        }
        self.ipc.sort_unstable();
        let n = self.ipc.len();
        println!(
            "ipc={n} median_us={} p95_us={} max_us={}",
            self.ipc[n / 2].as_micros(),
            self.ipc[n * 95 / 100].as_micros(),
            self.ipc[n - 1].as_micros()
        );
    }

    fn edits(&mut self, home: &Home, root: &Path, sender: bool) -> Result<()> {
        let tick = Duration::from_millis(1);
        let contents = |seed| {
            let mut data = vec![0; 1_000_000];
            blake3::Hasher::new()
                .update(&[seed])
                .finalize_xof()
                .fill(&mut data);
            data
        };
        let doc = root.join("document");
        let dir = root.join("folder");
        let moved = root.join("moved");
        if sender {
            self.wait(home, 0, tick)?;
            fs::create_dir(&dir)?;
            fs::write(dir.join("keep"), b"preserve")?;
            fs::write(&doc, contents(1))?;
            let mut prior = self.wait(home, 2, tick)?;
            let update = contents(2);
            for label in ["R02", "R04", "R05", "R03", "R06"] {
                let mut t = Instant::now();
                match label {
                    "R02" => fs::write(&doc, &update)?,
                    "R04" => fs::rename(&doc, root.join("renamed"))?,
                    "R05" => fs::rename(&dir, &moved)?,
                    "R03" => fs::remove_file(root.join("renamed"))?,
                    _ => {
                        let file = moved.join("keep");
                        for i in 1..=100 {
                            t = Instant::now();
                            fs::write(&file, vec![i; i as usize])?;
                        }
                    }
                }
                let files = if matches!(label, "R03" | "R06") { 1 } else { 2 };
                // A rename changes the revision but not the file count. Avoid
                // mistaking the last idle snapshot for confirmation.
                wait_until(
                    || {
                        let s = self.status(home)?;
                        Ok(s.summary.revision > prior.summary.revision
                            && (label != "R06" || s.summary.bytes == 100))
                    },
                    Duration::from_secs(60),
                )?;
                let next = self.wait(home, files, tick)?;
                let payload = next.sent - prior.sent;
                println!(
                    "{label} ack_us={} payload={payload}",
                    t.elapsed().as_micros()
                );
                if matches!(label, "R04" | "R05" | "R03") {
                    ensure!(payload == 0, "unexpected payload on metadata change");
                }
                prior = next;
            }
        } else {
            wait_until(
                || Ok(fs::read(moved.join("keep")).is_ok_and(|data| data == [100; 100])),
                Duration::from_secs(90),
            )?;
            self.wait(home, 1, tick)?;
            ensure!(
                !doc.exists() && !dir.exists() && !root.join("renamed").exists(),
                "stale paths"
            );
            let versions = home.command(Action::History {
                name: SHARE.into(),
                conflicts: false,
                offset: 0,
            })?;
            let entries: Vec<History> = serde_json::from_value(versions)?;
            ensure!(
                entries
                    .iter()
                    .any(|v| v.kind == "replace" && v.hash == digest(contents(1))),
                "missing prior version"
            );
            ensure!(
                entries
                    .iter()
                    .any(|v| v.path == "renamed" && v.hash == digest(contents(2))),
                "missing renamed file"
            );
        }
        Ok(())
    }

    fn stream(
        &mut self,
        home: &Home,
        root: &Path,
        sender: bool,
        files: usize,
        size: u64,
    ) -> Result<()> {
        let staging = root.parent().context("sandbox")?;
        if sender {
            self.wait(home, 0, Duration::from_millis(10))?;
            for i in 0..files {
                crate::lab::generate(&staging.join(format!("{i}.tmp")), i, size)?;
            }
        }
        let start = Instant::now();
        if sender {
            for i in 0..files {
                fs::rename(
                    staging.join(format!("{i}.tmp")),
                    root.join(format!("{i}.bin")),
                )?;
            }
        }
        let status = self.wait(home, files as u64, Duration::from_millis(50))?;
        let elapsed = start.elapsed();
        ensure!(
            status.summary.bytes == files as u64 * size,
            "invalid byte count"
        );
        if sender {
            println!(
                "bytes={} ack_ms={} MBps={:.2}",
                status.summary.bytes,
                elapsed.as_millis(),
                status.summary.bytes as f64 / elapsed.as_secs_f64() / 1e6
            );
        } else {
            let mut expected = vec![0; 1 << 20];
            let mut actual = vec![0; 1 << 20];
            let verify = Instant::now();
            for i in 0..files {
                let mut reader = blake3::Hasher::new()
                    .update(&i.to_le_bytes())
                    .finalize_xof();
                let mut file = fs::File::open(root.join(format!("{i}.bin")))?;
                ensure!(file.metadata()?.len() == size, "file length");
                let mut left = size;
                while left > 0 {
                    let n = left.min(expected.len() as u64) as usize;
                    reader.fill(&mut expected[..n]);
                    file.read_exact(&mut actual[..n])?;
                    ensure!(actual[..n] == expected[..n], "content mismatch");
                    left -= n as u64;
                }
            }
            println!(
                "stream_verified={} verify_ms={}",
                status.summary.bytes,
                verify.elapsed().as_millis()
            );
        }
        Ok(())
    }
}

// Measure a pinned TLS stream over the same Tailscale route, with memory
// buffers at both ends. This excludes disk, discovery and handshake latency.
fn link_rate(
    identity: &Identity,
    listener: TcpListener,
    peer: &Peer,
    ip: IpAddr,
    sender: bool,
) -> Result<()> {
    const MIB: usize = 256;
    let mut block = vec![0; 1 << 20];
    let cert = hex::decode(&peer.cert)?;
    if sender {
        let socket = network::connect(SocketAddr::new(ip, peer.port))?;
        let mut tls = identity.client(socket, &cert)?;
        blake3::Hasher::new().finalize_xof().fill(&mut block);
        let t = Instant::now();
        for _ in 0..MIB {
            tls.write_all(&block)?;
        }
        tls.flush()?;
        ensure!(crate::wire::read_json::<_, bool>(&mut tls)?, "missing ACK");
        println!(
            "link_MBps={:.2}",
            (MIB * block.len()) as f64 / t.elapsed().as_secs_f64() / 1e6
        );
    } else {
        listener.set_nonblocking(true)?;
        let start = Instant::now();
        let stream = loop {
            ensure!(start.elapsed() < Duration::from_secs(60), "link timeout");
            match listener.accept() {
                Ok((stream, from)) if from.ip() == ip => break stream,
                Ok(_) => continue,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(2))
                }
                Err(e) => return Err(e.into()),
            }
        };
        network::configure(&stream)?;
        let mut tls = identity.server(stream, &cert)?;
        for _ in 0..MIB {
            tls.read_exact(&mut block)?;
        }
        send_json(&mut tls, &true)?;
    }
    Ok(())
}

#[test]
#[ignore = "격리한 두 기기에서 TailSync 변경 감지, TLS, 디스크 기록과 상태 조회 측정"]
fn two_host_burst() -> Result<()> {
    let control = std::path::PathBuf::from(env::var_os("TS_CONTROL").context("TS_CONTROL")?)
        .canonicalize()?;
    let (me, other) = match env::var("TS_SIDE")?.as_str() {
        "sender" => ("sender", "receiver"),
        "receiver" => ("receiver", "sender"),
        _ => anyhow::bail!("invalid TS_SIDE"),
    };
    let count: usize = env::var("TS_COUNT").unwrap_or("2500".into()).parse()?;
    ensure!((1..=10_000).contains(&count), "out of range");
    let job = env::var("TS_JOB").unwrap_or_else(|_| "burst".to_owned());
    let (files, size) = match job.as_str() {
        "burst" | "B10" => (count, 2_000_000),
        "link" | "edits" => (0, 0),
        "N01" => (1, 1_000_000_000),
        "N02" => (1, 10_000_000_000),
        "N03" => (5, 1_000_000_000),
        "B01" => (100_000, 0),
        "B02" => (10_000, 1024),
        "B03" => (100_000, 1024),
        "B04" => (10_000, 100_000),
        _ => anyhow::bail!("invalid TS_JOB"),
    };
    let free = fs2::available_space(&control)?;
    let need = files as u64 * size.max(4096) + (1 << 30);
    let mut policy = Policy::default();
    // Repeated synthetic files can be larger than the space taken by their
    // APFS clones. Keep a 4 GiB reserve and stop if cloning stops working.
    if cfg!(target_os = "macos") && job == "burst" && free <= need {
        ensure!(free > 6 << 30, "insufficient clone workspace");
        policy.reserve_mib = 4096;
    } else {
        ensure!(free > need, "insufficient space");
    }
    let ip: IpAddr = env::var("TS_PEER_IP")?.parse()?;
    let mut net = discover()?;
    let own = net.local.as_ref().context("login required")?.id.clone();
    let peers = net.peers.as_mut().context("no peers")?;
    peers.retain(|_, p| p.ip().ok() == Some(ip));
    ensure!(peers.len() == 1, "expected a single matching peer");
    let remote = peers.values().next().context("missing peer")?.id.clone();
    let sandbox = tempfile::tempdir_in(&control)?;
    let home = Home::open(Some(sandbox.path().join("home")))?;
    let root = sandbox.path().join("files");
    fs::create_dir(&root)?;
    #[cfg(any(windows, target_os = "macos"))]
    let _key = TemporaryIdentity(home.clone());
    let identity = Identity::load(&home)?;
    let listener = TcpListener::bind(SocketAddr::new(net.local_ip()?, 0))?;
    let port = listener.local_addr()?.port();
    let local = control.join(format!("{me}.json"));
    let partner = control.join(format!("{other}.json"));
    ensure!(
        !local.try_exists()? && !control.join("finish").try_exists()?,
        "use a new control directory"
    );
    write_json(
        &local,
        &Peer {
            id: own,
            cert: hex::encode(&identity.cert),
            port,
            name: me.into(),
            link: None,
        },
    )?;
    wait_until(|| Ok(partner.try_exists()?), Duration::from_secs(90))?;
    let peer: Peer = crate::config::read_json(&partner)?;
    ensure!(
        peer.id == remote && peer.port > 1024 && peer.name == other && peer.link.is_none(),
        "invalid partner"
    );
    if job == "link" {
        link_rate(&identity, listener, &peer, ip, me == "sender")?;
        fs::write(control.join("verified"), b"ok")?;
        return wait_until(
            || Ok(control.join("finish").try_exists()?),
            Duration::from_secs(90),
        );
    }
    drop(listener);
    home.add(SHARE, &root, policy)?;
    home.update(|s| {
        s.port = port;
        s.folders[0].peers.push(peer);
        Ok(())
    })?;
    let server = home.clone();
    let worker = thread::spawn(move || server.serve(|| Ok(net.clone())));
    let result = (|| -> Result<()> {
        wait_until(
            || Ok(worker.is_finished() || home.command(Action::Status).is_ok()),
            Duration::from_secs(12),
        )?;
        let mut samples = Samples::default();
        match job.as_str() {
            "burst" | "B10" => samples.burst(&home, &root, me == "sender", count, job == "B10")?,
            "edits" => samples.edits(&home, &root, me == "sender")?,
            _ => samples.stream(&home, &root, me == "sender", files, size)?,
        }
        samples.report();
        fs::write(control.join("verified"), b"ok")?;
        wait_until(
            || Ok(control.join("finish").try_exists()?),
            Duration::from_secs(90),
        )
    })();
    if !worker.is_finished() {
        home.command(Action::Stop)?;
    }
    worker
        .join()
        .map_err(|_| anyhow::anyhow!("engine panicked"))??;
    result
}
