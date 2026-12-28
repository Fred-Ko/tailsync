use super::*;
use std::{env, fs, path::PathBuf};

fn wait_for(ok: impl Fn() -> bool) -> Result<()> {
    let start = Instant::now();
    while !ok() {
        ensure!(start.elapsed() < Duration::from_secs(40), "partner timeout");
        thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

/// Launch the native test executable for two different platforms with
/// TS_INTEROP pointing at an empty shared fixture directory. Only test
/// certificates, chosen loopback ports and barrier files are exchanged here.
#[test]
#[ignore = "requires a second platform's test process"]
fn cross_platform_sessions() -> Result<()> {
    let control = PathBuf::from(env::var_os("TS_INTEROP").context("TS_INTEROP")?);
    let (me, other) = match env::var("TS_SIDE")?.as_str() {
        "left" => ("left", "right"),
        "right" => ("right", "left"),
        _ => anyhow::bail!("TS_SIDE must be left or right"),
    };
    let dir = tempfile::tempdir()?;
    let home = Home::open(Some(dir.path().join("state")))?;
    let root = dir.path().join("docs");
    fs::create_dir(&root)?;
    home.add("Documents", &root, Policy::default())?;
    #[cfg(any(windows, target_os = "macos"))]
    let _test_key = TemporaryIdentity(home.clone());
    let id = Identity::load(&home)?;
    let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let peer_file = control.join(format!("{other}.json"));
    let local = Peer {
        link: None,
        id: me.into(),
        name: me.into(),
        port,
        cert: hex::encode(id.cert),
    };
    write_json(&control.join(format!("{me}.json")), &local)?;
    wait_for(|| peer_file.is_file())?;
    let peer: Peer = crate::config::read_json(&peer_file)?;
    ensure!(peer.id == other && peer.port != port, "bad partner");
    home.update(|s| {
        s.port = port;
        s.folders[0].peers.push(peer);
        Ok(())
    })?;
    let payload = |name: &str| {
        let mut data = vec![0; 5 << 20];
        blake3::Hasher::new()
            .update(name.as_bytes())
            .finalize_xof()
            .fill(&mut data);
        data
    };
    let mine = root.join(format!("{me}-문서.bin"));
    let theirs = root.join(format!("{other}-문서.bin"));
    fs::write(&mine, payload(me))?;
    let server = home.clone();
    let worker = thread::spawn(move || {
        server.serve(|| {
            let device = |id: &str| Device {
                id: id.into(),
                online: true,
                ips: Some(vec!["127.0.0.1".parse().unwrap()]),
                ..Default::default()
            };
            Ok(Tailnet {
                backend_state: "Running".into(),
                local: Some(device(me)),
                peers: Some(std::collections::BTreeMap::from([(
                    other.into(),
                    device(other),
                )])),
            })
        })
    });
    let result = (|| -> Result<()> {
        wait_for(|| theirs.is_file())?;
        ensure!(fs::read(&theirs)? == payload(other), "initial digest");
        fs::write(control.join(format!("{me}.received")), b"")?;
        wait_for(|| control.join(format!("{other}.received")).exists())?;
        let mut edited = payload(me);
        edited.splice(100..200, b"edited".iter().copied());
        fs::write(&mine, edited)?;
        let mut expected = payload(other);
        expected.splice(100..200, b"edited".iter().copied());
        wait_for(|| fs::metadata(&theirs).is_ok_and(|m| m.len() == expected.len() as u64))?;
        ensure!(fs::read(&theirs)? == expected, "delta digest");
        let versions = home.command(Action::History {
            name: "Documents".into(),
            conflicts: false,
            offset: 0,
        })?;
        ensure!(versions[0]["kind"] == "replace", "version missing");
        fs::write(control.join(format!("{me}.done")), b"")?;
        wait_for(|| control.join(format!("{other}.done")).exists())?;
        println!(
            "{me} {} verified transfer, change event, delta and version",
            env::consts::OS
        );
        Ok(())
    })();
    if result.is_err() {
        eprintln!(
            "{:?}",
            home.command(Action::Status).map(|s| s["states"].clone())
        );
    }
    home.command(Action::Stop)?;
    worker.join().unwrap()?;
    result
}
