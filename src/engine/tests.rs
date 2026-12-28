use super::*;
use std::{collections::BTreeMap, fs};
#[track_caller]
fn wait_until(condition: impl Fn() -> bool) -> Result<Duration> {
    let caller = std::panic::Location::caller();
    let t = Instant::now();
    while !condition() {
        ensure!(
            t.elapsed() < Duration::from_secs(12),
            "timeout waiting for engine at {caller}"
        );
        thread::sleep(Duration::from_millis(10));
    }
    Ok(t.elapsed())
}

fn port() -> Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

fn device(name: &str) -> Device {
    Device {
        id: name.into(),
        host_name: name.into(),
        online: true,
        ips: Some(vec!["127.0.0.1".parse().unwrap()]),
        ..Default::default()
    }
}

fn network(me: &str, peer: &str) -> Tailnet {
    Tailnet {
        backend_state: "Running".into(),
        local: Some(device(me)),
        peers: Some(BTreeMap::from([(peer.into(), device(peer))])),
    }
}

#[test]
fn older_handshake_ends_after_one_transfer() -> Result<()> {
    let remote: Handshake = serde_json::from_value(serde_json::json!({
        "share": "first", "epoch": "one", "mode": "two-way"
    }))?;
    assert!(!remote.reuse_stream);
    Ok(())
}

#[test]
fn one_sided_request_decline_resend_and_accept() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let a = Home::open(Some(temp.path().join("a")))?;
    let b = Home::open(Some(temp.path().join("b")))?;
    let ar = temp.path().join("photos");
    let br = temp.path().join("elsewhere");
    fs::create_dir(&ar)?;
    fs::create_dir(&br)?;
    fs::write(ar.join("before.txt"), "sender")?;
    fs::write(br.join("local.txt"), "local")?;
    #[cfg(any(windows, target_os = "macos"))]
    let _test_keys = (TemporaryIdentity(a.clone()), TemporaryIdentity(b.clone()));
    let ai = Identity::load(&a)?;
    let bi = Identity::load(&b)?;
    let bp = port()?;
    let ap = port()?;
    let peer = Peer {
        id: "B".into(),
        name: "Mac".into(),
        cert: hex::encode(&bi.cert),
        port: bp,
        link: None,
    };
    // An existing RC2 folder (no invitation metadata) is sufficient.
    a.register("test", &ar, Policy::default(), Some(peer.clone()))?;
    a.update(|s| {
        s.port = ap;
        Ok(())
    })?;
    b.update(|s| {
        s.port = bp;
        Ok(())
    })?;
    let start = |home: Home, me: &'static str, other: &'static str| {
        thread::spawn(move || home.serve(|| Ok(network(me, other))))
    };
    let t1 = start(a.clone(), "A", "B");
    let t2 = start(b.clone(), "B", "A");
    wait_until(|| b.settings().is_ok_and(|s| s.inbox.len() == 1))?;
    let first = b.settings()?.inbox.remove(0);
    assert_eq!(first.fingerprint, ai.id());
    assert_eq!(first.share, "test");
    assert_eq!(first.device.port, ap);
    ensure!(
        b.settings()?.folders.is_empty() && !br.join(".tailsync").exists(),
        "premature trust"
    );
    ensure!(
        !br.join("before.txt").exists() && !ar.join("local.txt").exists(),
        "premature transfer"
    );
    let status = || {
        a.command(Action::Status).unwrap_or_default()["states"][0]["peers"]["B"]["share"].clone()
    };
    wait_until(|| status() == "pending")?;
    b.command(Action::Stop)?;
    assert!(!b.0.join("engine.json").try_exists()?);
    drop(crate::config::lock(&b.0.join("engine.lock"))?);
    t2.join().unwrap()?;
    let t2 = start(b.clone(), "B", "A");
    wait_until(|| {
        b.command(Action::Requests)
            .is_ok_and(|v| v[0]["id"] == first.id)
    })?;
    let retry = Offer::new(&a.settings()?.folders[0], &peer, ap)?;
    let addr = SocketAddr::from(([127, 0, 0, 1], bp));
    let send = || invitation::exchange(&ai, addr, &peer, Control::Invite(retry.clone()));
    assert_eq!(send()?, ShareDecision::Pending);
    assert_eq!(b.settings()?.inbox.len(), 1);
    b.command(Action::DeclineShare {
        id: first.id.clone(),
    })?;
    wait_until(|| {
        b.command(Action::Status)
            .is_ok_and(|v| v["settings"]["inbox"] == serde_json::json!([]))
    })?;
    assert_eq!(send()?, ShareDecision::Declined);
    wait_until(|| status() == "declined")?;
    assert!(b.settings()?.inbox.is_empty());
    a.command(Action::ResendShare {
        name: "test".into(),
        device: "B".into(),
    })?;
    wait_until(|| b.settings().is_ok_and(|s| s.inbox.len() == 1))?;
    let second = b.settings()?.inbox.remove(0);
    assert_ne!(first.id, second.id);
    let accept = |id: String, fp: String| {
        b.command(Action::AcceptShare {
            id,
            fingerprint: fp,
            path: Some(br.clone()),
            existing: None,
            mode: Mode::TwoWay,
        })
    };
    assert!(accept(first.id, ai.id()).is_err());
    assert!(accept(second.id.clone(), bi.id()).is_err());
    assert!(!br.join(".tailsync").exists());
    accept(second.id.clone(), ai.id())?;
    assert!(b.settings()?.inbox.is_empty());
    assert!(accept(second.id.clone(), ai.id()).is_err());
    wait_until(|| br.join("before.txt").exists() && ar.join("local.txt").exists())?;
    assert_eq!(fs::read_to_string(br.join("before.txt"))?, "sender");
    assert_eq!(fs::read_to_string(ar.join("local.txt"))?, "local");
    wait_until(|| status().is_null())?;
    b.revoke("test", "A")?;
    b.reload();
    wait_until(|| {
        b.command(Action::Status)
            .is_ok_and(|v| v["settings"]["folders"][0]["peers"] == serde_json::json!([]))
    })?;
    assert!(b.settings()?.dismissed.contains(&second.id));
    assert!(b.settings()?.inbox.is_empty());
    a.command(Action::Stop)?;
    b.command(Action::Stop)?;
    t1.join().unwrap()?;
    t2.join().unwrap()?;
    Ok(())
}

#[test]
fn watcher_tls_ipc_reload_and_pause() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let a = Home::open(Some(root.join("a")))?;
    let b = Home::open(Some(root.join("b")))?;
    let ar = root.join("left");
    let br = root.join("right");
    fs::create_dir(&ar)?;
    fs::create_dir(&br)?;
    #[cfg(any(windows, target_os = "macos"))]
    let _test_keys = (TemporaryIdentity(a.clone()), TemporaryIdentity(b.clone()));
    let ai = Identity::load(&a)?;
    let bi = Identity::load(&b)?;
    let ap = port()?;
    let bp = port()?;
    a.add("share", &ar, Policy::default())?;
    b.add("share", &br, Policy::default())?;
    a.update(|s| {
        s.port = ap;
        s.folders[0].peers.push(Peer {
            link: None,
            id: "B".into(),
            name: "B".into(),
            cert: hex::encode(bi.cert),
            port: bp,
        });
        Ok(())
    })?;
    b.update(|s| {
        s.port = bp;
        s.folders[0].peers.push(Peer {
            link: None,
            id: "A".into(),
            name: "A".into(),
            cert: hex::encode(ai.cert),
            port: ap,
        });
        Ok(())
    })?;
    let left = a.clone();
    let right = b.clone();
    let t1 = thread::spawn(move || left.serve(|| Ok(network("A", "B"))));
    let t2 = thread::spawn(move || right.serve(|| Ok(network("B", "A"))));
    wait_until(|| a.command(Action::Status).is_ok() && b.command(Action::Status).is_ok())?;
    ensure!(a.run().is_err(), "duplicate daemon allowed");
    fs::write(ar.join("first.txt"), "first")?;
    wait_until(|| br.join("first.txt").is_file()).with_context(|| {
        let state = |h: &Home| h.command(Action::Status).map(|v| v["states"][0].clone());
        format!("sender {:?}, receiver {:?}", state(&a), state(&b))
    })?;
    fs::write(br.join("return.txt"), "reverse")?;
    let latency = wait_until(|| ar.join("return.txt").is_file())?;
    println!("watch + TLS + disk: {latency:?}");
    ensure!(latency < Duration::from_secs(1), "excessive return latency");
    a.update(|s| {
        s.paused = true;
        Ok(())
    })?;
    a.reload();
    wait_until(|| a.command(Action::Status).unwrap_or_default()["settings"]["paused"] == true)?;
    fs::write(ar.join("offline"), "later")?;
    thread::sleep(Duration::from_millis(250));
    ensure!(!br.join("offline").exists(), "paused transfer");
    a.update(|s| {
        s.paused = false;
        Ok(())
    })?;
    a.reload();
    wait_until(|| br.join("offline").is_file())?;
    b.update(|s| {
        s.folders[0].policy.ignore.push("temp.bin".into());
        Ok(())
    })?;
    b.reload();
    wait_until(|| {
        b.command(Action::Status).unwrap_or_default()["settings"]["folders"][0]["policy"]["ignore"]
            .as_array()
            .is_some_and(|v| v.len() == 4)
    })?;
    fs::write(ar.join("temp.bin"), "filtered")?;
    wait_until(|| {
        a.command(Action::Status).unwrap_or_default()["states"][0]["summary"]["files"] == 4
    })?;
    thread::sleep(Duration::from_millis(200));
    ensure!(!br.join("temp.bin").exists(), "selection rule ignored");
    b.update(|s| {
        s.folders[0].policy.ignore.pop();
        Ok(())
    })?;
    b.reload();
    wait_until(|| br.join("temp.bin").exists())?;
    a.command(Action::Stop)?;
    b.command(Action::Stop)?;
    t1.join().unwrap()?;
    t2.join().unwrap()?;
    Ok(())
}

#[test]
#[ignore = "writes isolated fixture on disk"]
fn tail_a() -> Result<()> {
    let tmp = tempfile::tempdir_in("target")?;
    let root = tmp.path();
    let a = Home::open(Some(root.join("a")))?;
    let b = Home::open(Some(root.join("b")))?;
    let ar = root.join("left");
    let br = root.join("right");
    fs::create_dir(&ar)?;
    fs::create_dir(&br)?;
    #[cfg(any(windows, target_os = "macos"))]
    let _test_keys = (TemporaryIdentity(a.clone()), TemporaryIdentity(b.clone()));
    let ai = Identity::load(&a)?;
    let bi = Identity::load(&b)?;
    let ap = port()?;
    let bp = port()?;
    a.add("share", &ar, Policy::default())?;
    b.add("share", &br, Policy::default())?;
    a.update(|s| {
        s.port = ap;
        s.folders[0].peers.push(Peer {
            link: None,
            id: "B".into(),
            name: "B".into(),
            cert: hex::encode(bi.cert),
            port: bp,
        });
        Ok(())
    })?;
    b.update(|s| {
        s.port = bp;
        s.folders[0].peers.push(Peer {
            link: None,
            id: "A".into(),
            name: "A".into(),
            cert: hex::encode(ai.cert),
            port: ap,
        });
        Ok(())
    })?;
    let count = std::env::var("TS_FILES")
        .unwrap_or("100000".into())
        .parse::<usize>()?;
    ensure!((1..=100000).contains(&count), "invalid fixture size");
    let path = |i: usize| format!("{:04}/{i:08}.bin", i / 1000);
    let data = |i: usize| {
        let mut buf = [0; 1024];
        blake3::Hasher::new()
            .update(&i.to_le_bytes())
            .finalize_xof()
            .fill(&mut buf);
        buf
    };
    for i in 0..count {
        let file = ar.join(path(i));
        if i % 1000 == 0 {
            fs::create_dir(file.parent().unwrap())?;
        }
        fs::write(file, data(i))?;
    }
    let left = a.clone();
    let right = b.clone();
    let start = Instant::now();
    let online = Arc::new(AtomicBool::new(true));
    let connected = online.clone();
    let t1 = thread::spawn(move || {
        left.serve(|| {
            ensure!(
                connected.load(Ordering::Relaxed),
                "simulated link interruption"
            );
            Ok(network("A", "B"))
        })
    });
    let t2 = thread::spawn(move || right.serve(|| Ok(network("B", "A"))));
    loop {
        let state = b.command(Action::Status).unwrap_or_default();
        let src = a.command(Action::Status).unwrap_or_default();
        let st = &state["states"][0];
        if st["summary"]["files"] == count
            && st["active"] == 0
            && st["scanning"] == false
            && src["states"][0]["summary"]["pending"] == 0
        {
            break;
        }
        ensure!(
            start.elapsed() < Duration::from_secs(600),
            "replication timeout {st} {}",
            src["states"][0]
        );
        thread::sleep(Duration::from_millis(100));
    }
    let elapsed = start.elapsed();
    for i in 0..count {
        ensure!(fs::read(br.join(path(i)))? == data(i), "content mismatch");
    }
    fs::write(ar.join(path(0)), b"changed")?;
    let edit = wait_until(|| fs::read(br.join(path(0))).is_ok_and(|v| v == b"changed"))?;
    println!("files={count} initial={elapsed:?} edit={edit:?}");
    if std::env::var_os("TS_STRESS").is_some() {
        let state = || a.command(Action::Status).unwrap_or_default();
        a.update(|settings| {
            settings.folders[0].policy.bandwidth_kib = 32;
            Ok(())
        })?;
        a.reload();
        wait_until(|| state()["settings"]["folders"][0]["policy"]["bandwidth_kib"] == 32)?;
        let slow = "pause.bin";
        crate::lab::generate(&ar.join(slow), 42, 2 << 20)?;
        wait_until(|| {
            let v = state();
            let file = &v["states"][0]["transfers"][0];
            file["path"] == slow
                && file["done"]
                    .as_u64()
                    .is_some_and(|n| n > 0 && n < (1 << 20))
        })?;
        let start = Instant::now();
        a.update(|settings| {
            settings.paused = true;
            Ok(())
        })?;
        a.reload();
        wait_until(|| state()["settings"]["paused"] == true)?;
        let pause = start.elapsed();
        ensure!(!br.join(slow).exists(), "incomplete download was published");
        let start = Instant::now();
        a.update(|settings| {
            settings.paused = false;
            settings.folders[0].policy.bandwidth_kib = 0;
            Ok(())
        })?;
        a.reload();
        wait_until(|| br.join(slow).is_file())?;
        let resume = start.elapsed();
        ensure!(
            fs::read(ar.join(slow))? == fs::read(br.join(slow))?,
            "resume mismatch"
        );
        println!(
            "U05 pause_us={} U06 resume_us={}",
            pause.as_micros(),
            resume.as_micros()
        );
        let volatile = ar.join("volatile");
        for i in 0..1000 {
            fs::write(&volatile, format!("round-{i}"))?;
            fs::write(&volatile, "edited")?;
            fs::remove_file(&volatile)?;
        }
        fs::write(&volatile, "settled")?;
        let final_delay =
            wait_until(|| fs::read(br.join("volatile")).is_ok_and(|b| b == b"settled"))?;
        println!("A05 final_ms={}", final_delay.as_millis());
        online.store(false, Ordering::Relaxed);
        a.reload();
        wait_until(|| {
            state()["error"]
                .as_str()
                .is_some_and(|v| v.contains("simulated link"))
        })?;
        fs::write(ar.join("after-link"), "queued")?;
        ensure!(!br.join("after-link").exists(), "offline transfer");
        let started = Instant::now();
        online.store(true, Ordering::Relaxed);
        wait_until(|| fs::read(br.join("after-link")).is_ok_and(|bytes| bytes == b"queued"))?;
        println!("N08 restored_ms={}", started.elapsed().as_millis());
    }
    if let Ok(seconds) = std::env::var("TS_STABILITY_SECONDS") {
        let seconds = seconds.parse::<u64>()?;
        ensure!((1..=86400).contains(&seconds), "unsupported interval");
        let stop = std::env::var_os("TS_TEST_STOP").map(std::path::PathBuf::from);
        let start = Instant::now();
        let mut rounds = 0u64;
        let mut worst = Duration::ZERO;
        let mut next = Duration::ZERO;
        while start.elapsed() < Duration::from_secs(seconds)
            && !stop.as_ref().is_some_and(|p| p.exists())
        {
            if start.elapsed() >= next {
                let (source, destination) = if rounds.is_multiple_of(2) {
                    (&ar, &br)
                } else {
                    (&br, &ar)
                };
                let name = format!("round-{rounds}");
                let bytes = data(rounds as usize);
                fs::write(source.join(&name), bytes)?;
                let delay =
                    wait_until(|| fs::read(destination.join(&name)).is_ok_and(|v| v == bytes))?;
                worst = worst.max(delay);
                rounds += 1;
                println!(
                    "elapsed={} rounds={rounds} delay_ms={} worst_ms={}",
                    start.elapsed().as_secs(),
                    delay.as_millis(),
                    worst.as_millis()
                );
                next += Duration::from_secs(60);
            }
            thread::sleep(Duration::from_secs(1));
        }
        println!(
            "A09 elapsed={} rounds={rounds} worst_ms={}",
            start.elapsed().as_secs(),
            worst.as_millis()
        );
    }
    a.command(Action::Stop)?;
    b.command(Action::Stop)?;
    t1.join().unwrap()?;
    t2.join().unwrap()?;
    Ok(())
}

#[test]
fn reload_failure_without_endpoint_file_still_stops_ipc() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let home = Home::open(Some(temp.path().join("home")))?;
    #[cfg(any(windows, target_os = "macos"))]
    let _key = TemporaryIdentity(home.clone());
    home.update(|settings| {
        settings.port = port()?;
        Ok(())
    })?;

    // 네트워크 점검 안에서 재시작 요청을 넣어 다음 이벤트 처리 전 파일을 없앤다.
    let (tx, rx) = crossbeam_channel::bounded(1);
    let worker = home.clone();
    let server = thread::spawn(move || {
        let result = worker.serve(|| {
            worker.command(Action::Reload)?;
            fs::remove_file(worker.0.join("engine.json"))?;
            fs::write(worker.0.join("settings.json"), "{")?;
            Ok(network("A", "B"))
        });
        let _ = tx.send(result);
    });
    let result = rx.recv_timeout(Duration::from_secs(8))?;
    server.join().unwrap();
    assert!(result.unwrap_err().is::<serde_json::Error>());
    assert_eq!(fs::read_to_string(home.0.join("settings.json"))?, "{");
    crate::config::lock(&home.0.join("engine.lock"))?;
    Ok(())
}
