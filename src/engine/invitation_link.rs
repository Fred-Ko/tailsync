use super::*;
use std::{env, fs, path::PathBuf};

fn accept_one(runtime: &Runtime, listener: &TcpListener, expected: IpAddr) -> Result<()> {
    let start = Instant::now();
    loop {
        ensure!(
            start.elapsed() < Duration::from_secs(75),
            "test connection timeout"
        );
        match listener.accept() {
            Ok((socket, addr)) if addr.ip() == expected => {
                return runtime.accept(socket, expected);
            }
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(15))
            }
            Err(e) => return Err(e.into()),
        }
    }
}

#[test]
#[ignore = "two explicitly selected Tailscale hosts and a temporary control directory"]
fn verify_invite_on_tailnet() -> Result<()> {
    let dir = PathBuf::from(
        env::var_os("TS_INVITE_CONTROL").context("temporary test control directory")?,
    )
    .canonicalize()?;
    let remote = env::var("TS_INVITE_PEER")?;
    let (me, other) = match env::var("TS_INVITE_SIDE")?.as_str() {
        "sender" => ("sender", "receiver"),
        "receiver" => ("receiver", "sender"),
        _ => anyhow::bail!("expected sender or receiver"),
    };
    let local_path = dir.join(format!("{me}.json"));
    let other_path = dir.join(format!("{other}.json"));
    ensure!(!local_path.try_exists()?, "use an unused test directory");
    let mut net = discover()?;
    let own = net
        .local
        .as_ref()
        .context("Tailscale login required")?
        .id
        .clone();
    let ip = net.peer(&remote)?.ip()?;
    net.peers
        .as_mut()
        .unwrap()
        .retain(|_, peer| peer.id == remote);
    let listener = TcpListener::bind(SocketAddr::new(net.local_ip()?, 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let identity = Identity::new()?;
    write_json(
        &local_path,
        &Peer {
            id: own,
            name: me.into(),
            port,
            cert: hex::encode(&identity.cert),
            link: None,
        },
    )?;
    let start = Instant::now();
    while !other_path.is_file() {
        ensure!(
            start.elapsed() < Duration::from_secs(120),
            "test setup timeout"
        );
        thread::sleep(Duration::from_millis(80));
    }
    let peer: Peer = crate::config::read_json(&other_path)?;
    ensure!(
        peer.id == remote && peer.port > 1024,
        "unexpected test peer"
    );
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("Empty");
    fs::create_dir(&root)?;
    let home = Home::open(Some(tmp.path().join("state")))?;
    let name = "TailSync isolated check";
    home.update(|s| {
        s.port = port;
        Ok(())
    })?;
    if me == "sender" {
        home.register(name, &root, Policy::default(), Some(peer.clone()))?;
    }
    let poller = mio::Poll::new()?;
    let rt = Runtime {
        identity,
        state: RwLock::new(State {
            network: net,
            settings: home.settings()?,
            ..Default::default()
        }),
        home,
        shutdown: AtomicBool::new(false),
        pending: AtomicUsize::new(0),
        reload: mio::Waker::new(poller.registry(), mio::Token(0))?,
    };
    if me == "sender" {
        let offer = Offer::new(rt.home.settings()?.folder(name)?, &peer, port)?;
        let send = || {
            invitation::exchange(
                &rt.identity,
                SocketAddr::new(ip, peer.port),
                &peer,
                Control::Invite(offer.clone()),
            )
        };
        ensure!(send()? == ShareDecision::Pending, "expected Pending");
        accept_one(&rt, &listener, ip)?;
        let deadline = Instant::now();
        loop {
            if send()? == ShareDecision::Ready {
                break;
            }
            ensure!(
                deadline.elapsed() < Duration::from_secs(4),
                "receiver failed to acknowledge"
            );
            thread::sleep(Duration::from_millis(100));
        }
    } else {
        accept_one(&rt, &listener, ip)?;
        let settings = rt.home.settings()?;
        ensure!(
            settings.folders.is_empty()
                && settings.inbox.len() == 1
                && fs::read_dir(&root)?.next().is_none(),
            "unexpected changes before confirmation"
        );
        let req = &settings.inbox[0];
        ensure!(
            req.share == name
                && req.device.id == peer.id
                && req.fingerprint == peer.fingerprint()?
                && req.device.port == peer.port,
            "unexpected sender"
        );
        rt.action(Action::AcceptShare {
            id: req.id.clone(),
            fingerprint: peer.fingerprint()?,
            path: Some(root.clone()),
            existing: None,
            mode: Mode::TwoWay,
        })?;
        let settings = rt.home.settings()?;
        ensure!(
            settings.inbox.is_empty() && settings.folder(name)?.peers[0].cert == peer.cert,
            "permissions mismatch"
        );
        rt.state.write().settings = settings;
        accept_one(&rt, &listener, ip)?;
    }

    // Exercise normal watcher + send/receive workers on the granted folder.
    // Pre-create a valid ephemeral checkpoint without entering the OS keychain.
    let rt = Arc::new(rt);
    let f = rt.home.settings()?.folder(name)?.clone();
    let index = Index::open(
        &rt.home,
        f.clone(),
        rt.identity.id(),
        pool(1)?,
        Arc::new(AtomicBool::new(false)),
    )?;
    rt.home.checkpoint(&f, &rt.identity.id())?;
    drop(index);
    rt.configure()?;
    let node = rt.state.read().nodes[name].clone();
    let data = |side: &str| {
        let mut bytes = vec![0; 1024 * 1024 + 123];
        blake3::Hasher::new()
            .update(side.as_bytes())
            .finalize_xof()
            .fill(&mut bytes);
        bytes
    };
    let started = Instant::now();
    while !node.ready() {
        ensure!(
            started.elapsed() < Duration::from_secs(12),
            "watcher startup timeout"
        );
        thread::sleep(Duration::from_millis(10));
    }
    fs::write(root.join(format!("{me}-검증.bin")), data(me))?;
    let incoming = root.join(format!("{other}-검증.bin"));
    let mut workers = vec![];
    // Keep serving cursors until both test hosts have verified their copy.
    // The coordinator touches "finish" after seeing "verified" on each side.
    let mut verified = false;
    loop {
        if let Ok((stream, source)) = listener.accept()
            && source.ip() == ip
        {
            let app = rt.clone();
            workers.push(thread::spawn(move || app.accept(stream, ip)));
        }
        let s = node.status();
        if incoming.is_file()
            && s.summary.pending == 0
            && s.summary.files == 2
            && s.active == 0
            && s.sent > 0
            && s.received > 0
            && !verified
        {
            ensure!(fs::read(&incoming)? == data(other), "content mismatch");
            fs::write(dir.join("verified"), b"ok")?;
            verified = true;
        }
        if verified && dir.join("finish").exists() {
            break;
        }
        ensure!(
            started.elapsed() < Duration::from_secs(45),
            "transfer stalled {:?}",
            s.peers
        );
        thread::sleep(Duration::from_millis(10));
    }
    ensure!(fs::read(incoming)? == data(other), "content mismatch");
    node.halt();
    for worker in workers {
        worker.join().unwrap()?;
    }
    println!(
        "{} {me}: 1048699 synthetic bytes sent and received, exact match",
        env::consts::OS
    );
    println!(
        "{} {me}: authenticated request, Pending, reverse verification, Ready",
        env::consts::OS
    );
    Ok(())
}
