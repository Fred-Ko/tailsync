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
