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
    ensure!((1..=86400).contains(&seconds), "unsupported interval");
    let stop = std::env::var_os("TS_TEST_STOP").map(std::path::PathBuf::from);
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
        let memory = || -> Result<(i64, i64)> {
            let status = fs::read_to_string(format!("/proc/{pid}/status"))?;
            let kib = |field: &str| -> Result<i64> {
                Ok(status
                    .lines()
                    .find_map(|line| line.strip_prefix(field))
                    .and_then(|s| s.split_whitespace().next())
                    .context("memory field")?
                    .parse()?)
            };
            Ok((kib("VmRSS:")?, kib("VmHWM:")?))
        };
        let rss = memory()?.0;
        let start = Instant::now();
        let base = sample()?;
        for i in 1..=seconds {
            thread::sleep(Duration::from_secs(1));
            ensure!(child.try_wait()?.is_none(), "daemon exited");
            let finish = i == seconds || stop.as_ref().is_some_and(|p| p.exists());
            if i % 30 == 0 || finish {
                let cpu = (sample()? - base) * 100. / hz / start.elapsed().as_secs_f64();
                let (current, peak) = memory()?;
                println!(
                    "elapsed={:?} cpu={cpu:.5}% rss_kib={current} growth_kib={} peak_kib={peak}",
                    start.elapsed(),
                    current - rss
                );
            }
            if finish {
                break;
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
