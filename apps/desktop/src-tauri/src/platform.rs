//! 프로세스 시작과 파일 관리자는 운영체제 경계에서 처리한다.
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use tailsync::{Action, Home};

pub(super) fn start(home: &Home) -> Result<()> {
    if home.command(Action::Status).is_ok() {
        return Ok(());
    }
    let mut child = Command::new(std::env::current_exe()?);
    child
        .arg("--engine")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        child.creation_flags(0x08000000);
    }
    let mut child = child.spawn()?;
    // Reap the child even when an independent CLI stops the daemon while the
    // tray stays open. Dropping the UI still leaves the engine running.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait());
    });
    for _ in 0..100 {
        if home.command(Action::Status).is_ok() {
            return Ok(());
        }
        if let Ok(status) = rx.recv_timeout(Duration::from_millis(100)) {
            if home.command(Action::Status).is_ok() {
                return Ok(());
            }
            anyhow::bail!("Engine stopped ({})", status?)
        }
    }
    anyhow::bail!("Engine startup timeout")
}

pub(super) fn open(root: &Path) -> Result<()> {
    let cmd = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer.exe"
    } else {
        "xdg-open"
    };
    let mut opener = Command::new(cmd).arg(root).spawn()?;
    std::thread::spawn(move || {
        let _ = opener.wait();
    });
    Ok(())
}

pub(super) fn tree(dir: PathBuf) -> Result<Value> {
    let mut children = vec![];
    let mut files = 0;
    for item in dir.read_dir()? {
        let item = item?;
        if item
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(".tailsync")
        {
            continue;
        }
        if item.file_type()?.is_dir() {
            if children.len() < 1000 {
                children.push(item.file_name().to_string_lossy().to_string());
            }
        } else {
            files += 1;
        }
    }
    children.sort();
    Ok(json!({"children":children,"files":files}))
}
