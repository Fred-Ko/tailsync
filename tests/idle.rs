#![cfg(target_os = "linux")]
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use tailsync::{Action, Home, Policy};

#[test]
#[ignore = "isolated daemon benchmark, defaults to two minutes"]
fn idle() -> Result<()> {
    let seconds = std::env::var("TS_IDLE_SECONDS")
        .unwrap_or("120".into())
        .parse::<u64>()?;
    let tmp = tempfile::tempdir()?;
    let home = Home::open(Some(tmp.path().join("state")))?;
    let folder = tmp.path().join("docs");
    fs::create_dir(&folder)?;
    home.add("docs", &folder, Policy::default())?;
    let mut child = Command::new(env!("CARGO_BIN_EXE_tailsync"))
        .env("TAILSYNC_HOME", &home.0)
        .env("TAILSYNC_OFFLINE", "1")
        .arg("run")
        .spawn()?;
    let pid = child.id();
    let sample = || -> Result<f64> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat"))?;
        let fields: Vec<_> = stat.split_whitespace().collect();
        Ok(fields[13].parse::<f64>()? + fields[14].parse::<f64>()?)
    };
    let result = (|| -> Result<()> {
        let started = Instant::now();
        while !home
            .command(Action::Status)
            .is_ok_and(|v| v["states"][0]["watching"] == true)
        {
            ensure!(
                started.elapsed() < Duration::from_secs(5),
                "daemon not ready"
            );
            thread::sleep(Duration::from_millis(25));
        }
        let hz = String::from_utf8(Command::new("getconf").arg("CLK_TCK").output()?.stdout)?
            .trim()
            .parse::<f64>()?;
        let start = Instant::now();
        let base = sample()?;
        for i in 1..=seconds {
            thread::sleep(Duration::from_secs(1));
            ensure!(child.try_wait()?.is_none(), "daemon exited");
            if i % 30 == 0 || i == seconds {
                let cpu = (sample()? - base) * 100. / hz / start.elapsed().as_secs_f64();
                let status = fs::read_to_string(format!("/proc/{pid}/status"))?;
                let memory = status
                    .lines()
                    .find(|s| s.starts_with("VmHWM:"))
                    .context("VmHWM")?;
                println!("elapsed={:?} cpu={cpu:.3}% {memory}", start.elapsed());
            }
        }
        Ok(())
    })();
    if home.command(Action::Stop).is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    ensure!(status.success(), "unclean shutdown");
    Ok(())
}
