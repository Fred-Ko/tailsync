use anyhow::{Result, ensure};
use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn dispatcher_contract_and_safe_reregistration() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let state = tmp.path().join("private state");
    let docs = tmp.path().join("한글 docs");
    fs::create_dir(&docs)?;
    fs::write(docs.join("notes.txt"), "original")?;
    let run = |args: &[&str]| -> Result<Value> {
        let out = Command::new(env!("CARGO_BIN_EXE_tailsync"))
            .arg("--home")
            .arg(&state)
            .args(args)
            .env("TAILSYNC_OFFLINE", "1")
            .output()?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    let add = ["add", "Docs", docs.to_str().unwrap()];
    let settings = run(&add)?;
    assert_eq!(settings["folders"][0]["policy"]["profile"], "performance");
    assert!(run(&add).is_err());
    assert!(run(&["add", "state", state.to_str().unwrap()]).is_err());
    assert!(run(&["settings", "--port", "0"]).is_err());
    assert_eq!(run(&["settings"])?["port"], 7445);
    let policy = run(&[
        "policy",
        "Docs",
        r#"{"mode":"send-only","profile":"balanced","ignore":["build/**"]}"#,
    ])?;
    assert_eq!(policy["folders"][0]["policy"]["mode"], "send-only");
    assert!(run(&["policy", "Docs", r#"{"ignore":["["]}"#]).is_err());
    assert_eq!(
        run(&["pause", "Docs"])?["folders"][0]["policy"]["paused"],
        true
    );
    assert_eq!(
        run(&["resume", "Docs"])?["folders"][0]["policy"]["paused"],
        false
    );
    assert_eq!(run(&["remove", "Docs"])?["folders"], serde_json::json!([]));
    let restored = run(&add)?;
    assert_eq!(
        restored["folders"][0]["anchor"],
        settings["folders"][0]["anchor"]
    );
    assert_eq!(fs::read_to_string(docs.join("notes.txt"))?, "original");
    Ok(())
}
