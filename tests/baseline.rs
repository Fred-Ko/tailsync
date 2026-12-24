//! Opt-in isolated Syncthing baseline. Never touches the user's configuration.
#![cfg(target_os = "linux")]
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};
struct Instance {
    app: PathBuf,
    folder: PathBuf,
    config: String,
    id: String,
    port: u16,
    api: u16,
    key: String,
    child: Option<Child>,
}
fn between<'a>(s: &'a str, start: &str, end: &str) -> Result<&'a str> {
    Ok(s.split_once(start)
        .context("missing XML start")?
        .1
        .split_once(end)
        .context("missing XML end")?
        .0)
}
fn port() -> Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}
impl Instance {
    fn new(base: &Path, name: &str) -> Result<Self> {
        let app = base.join(name);
        let folder = app.join("data");
        fs::create_dir_all(folder.join(".stfolder"))?;
        let status = Command::new("syncthing")
            .args(["generate", "--no-port-probing", "--home"])
            .arg(&app)
            .env("HOME", &app)
            .stdout(Stdio::null())
            .status()?;
        ensure!(status.success(), "syncthing generate failed");
        let config = fs::read_to_string(app.join("config.xml"))?;
        let id = between(&config, "<device id=\"", "\"")?.to_string();
        let key = between(&config, "<apikey>", "</apikey>")?.to_string();
        Ok(Self {
            app,
            folder,
            config,
            id,
            key,
            port: port()?,
            api: port()?,
            child: None,
        })
    }
    fn run(&mut self, peer: &Instance) -> Result<()> {
        let mut config = self.config.clone();
        for (k, v) in [
            ("globalAnnounceEnabled", "false"),
            ("localAnnounceEnabled", "false"),
            ("relaysEnabled", "false"),
            ("natEnabled", "false"),
            ("startBrowser", "false"),
            ("crashReportingEnabled", "false"),
            ("autoUpgradeIntervalH", "0"),
            ("urAccepted", "-1"),
            ("stunKeepaliveStartS", "0"),
        ] {
            let a = format!("<{k}>");
            let b = format!("</{k}>");
            let old = between(&config, &a, &b)?;
            config = config.replace(&format!("{a}{old}{b}"), &format!("{a}{v}{b}"));
        }
        let root = self.folder.to_str().context("temp path")?;
        ensure!(
            !root.contains(['<', '>', '&', '"']),
            "choose a plain temporary path"
        );
        let f = format!(
            r#"<folder id="bench" label="bench" path="{root}" type="sendreceive" rescanIntervalS="3600" fsWatcherEnabled="true" fsWatcherDelayS="10"><device id="{}"/><device id="{}"/></folder>
              <device id="{}" name="other" compression="metadata"><address>tcp://127.0.0.1:{}</address></device>"#,
            self.id, peer.id, peer.id, peer.port
        );
        config = config
            .replacen("<gui ", &format!("{f}<gui "), 1)
            .replace(
                "<listenAddress>default</listenAddress>",
                &format!(
                    "<listenAddress>tcp://127.0.0.1:{}</listenAddress>",
                    self.port
                ),
            )
            .replace("127.0.0.1:8384", &format!("127.0.0.1:{}", self.api));
        ensure!(
            config.contains(&format!("<address>127.0.0.1:{}</address>", self.api))
                && !config.contains("<listenAddress>default"),
            "unsupported config"
        );
        fs::write(self.app.join("config.xml"), config)?;
        let log = fs::File::create(self.app.join("baseline.log"))?;
        self.child = Some(
            Command::new("syncthing")
                .args([
                    "serve",
                    "--no-restart",
                    "--no-browser",
                    "--no-upgrade",
                    "--home",
                ])
                .arg(&self.app)
                .env("HOME", &self.app)
                .env("STMONITORED", "yes")
                .stdout(log.try_clone()?)
                .stderr(log)
                .spawn()?,
        );
        Ok(())
    }
    fn request(&self, method: &str, path: &str) -> Result<String> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.api))?;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        write!(
            stream,
            "{method} /rest/{path} HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nX-API-Key: {}\r\nContent-Length: 0\r\n\r\n",
            self.api, self.key
        )?;
        let mut buf = String::new();
        stream.read_to_string(&mut buf)?;
        Ok(buf
            .split_once("\r\n\r\n")
            .context("HTTP response")?
            .1
            .into())
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        if self.child.is_none() {
            return;
        }
        let _ = self.request("POST", "system/shutdown");
        if let Some(mut child) = self.child.take() {
            for _ in 0..40 {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
fn data(i: usize) -> [u8; 1024] {
    let mut block = [0; 1024];
    blake3::Hasher::new()
        .update(&i.to_le_bytes())
        .finalize_xof()
        .fill(&mut block);
    block
}
#[test]
#[ignore = "requires local Syncthing and writes a temporary corpus"]
fn syncthing_a() -> Result<()> {
    let count = std::env::var("TS_FILES")
        .unwrap_or("100000".into())
        .parse::<usize>()?;
    ensure!((1..=100000).contains(&count), "unsupported count");
    let dir = tempfile::tempdir_in("target")?;
    let mut a = Instance::new(dir.path(), "a")?;
    let mut b = Instance::new(dir.path(), "b")?;
    let name = |i: usize| format!("{:04}/{i:08}.bin", i / 1000);
    for i in 0..count {
        let path = a.folder.join(name(i));
        if i % 1000 == 0 {
            fs::create_dir(path.parent().unwrap())?;
        }
        fs::write(path, data(i))?;
    }
    let start = Instant::now();
    a.run(&b)?;
    b.run(&a)?;
    loop {
        if let Ok(status) = b.request("GET", "db/status?folder=bench")
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&status)
            && v["localFiles"] == count
            && v["state"] == "idle"
        {
            break;
        }
        for instance in [&mut a, &mut b] {
            if instance.child.as_mut().unwrap().try_wait()?.is_some()
                || start.elapsed() > Duration::from_secs(1800)
            {
                anyhow::bail!(
                    "baseline failed: {}",
                    fs::read_to_string(instance.app.join("baseline.log"))?
                )
            }
        }
        sleep(Duration::from_millis(100));
    }
    let elapsed = start.elapsed();
    for i in 0..count {
        ensure!(
            fs::read(b.folder.join(name(i)))? == data(i),
            "wrong contents"
        );
    }
    let change = Instant::now();
    fs::write(a.folder.join(name(0)), b"changed")?;
    while !fs::read(b.folder.join(name(0))).is_ok_and(|v| v == b"changed") {
        ensure!(
            change.elapsed() < Duration::from_secs(60),
            "watcher timeout"
        );
        sleep(Duration::from_millis(10));
    }
    println!(
        "files={count} initial={elapsed:?} edit={:?}",
        change.elapsed()
    );
    Ok(())
}
