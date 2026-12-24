#![cfg_attr(windows, windows_subsystem = "windows")]
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use tailsync::{Action, Home, Policy, Snapshot};
static KOREAN: AtomicBool = AtomicBool::new(true);
use tauri::{
    Emitter, Manager,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_updater::UpdaterExt;

#[derive(Deserialize)]
struct Pairing {
    id: String,
    port: u16,
    fingerprint: String,
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request {
    Engine {
        action: Action,
    },
    Start,
    Locale {
        ko: bool,
    },
    Channel,
    Add {
        name: String,
        root: PathBuf,
        policy: Policy,
        pairing: Option<Pairing>,
    },
    Policy {
        name: String,
        policy: Policy,
    },
    Pair {
        name: String,
        id: String,
        port: u16,
        fingerprint: String,
    },
    Revoke {
        name: String,
        id: String,
    },
    Ping {
        id: String,
    },
    Probe {
        id: String,
        port: u16,
    },
    Pause {
        paused: bool,
    },
    Port {
        port: u16,
    },
    Open {
        name: String,
    },
    Tree {
        root: PathBuf,
        under: String,
    },
    Remove {
        name: String,
    },
    Autostart {
        enable: Option<bool>,
    },
}
fn start(home: &Home) -> Result<()> {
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
fn open(root: &Path) -> Result<()> {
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
fn tree(root: PathBuf, under: &str) -> Result<Value> {
    let root = root.canonicalize()?;
    ensure!(
        root.is_dir() && root.parent().is_some(),
        "choose a data directory"
    );
    let dir = root.join(under).canonicalize()?;
    ensure!(dir.starts_with(&root), "path outside root");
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
fn execute(app: tauri::AppHandle, request: Request) -> Result<Value> {
    let home = Home::open(None)?;
    match request {
        Request::Locale { ko } => {
            KOREAN.store(ko, Ordering::Relaxed);
            return Ok(Value::Null);
        }
        Request::Channel => {
            return Ok(json!(
                option_env!("TAILSYNC_UPDATE_URL").is_some()
                    && option_env!("TAILSYNC_UPDATE_KEY").is_some()
            ));
        }
        Request::Engine { action } => return home.command(action),
        Request::Start => {
            start(&home)?;
            return home.command(Action::Status);
        }
        Request::Add {
            name,
            root,
            policy,
            pairing,
        } => {
            let peer = pairing
                .map(|p| home.verified_peer(&p.id, p.port, &p.fingerprint))
                .transpose()?;
            home.register(&name, &root, policy, peer)?;
        }
        Request::Pair {
            name,
            id,
            port,
            fingerprint,
        } => home.pair(&name, &id, port, &fingerprint)?,
        Request::Revoke { name, id } => home.revoke(&name, &id)?,
        Request::Pause { paused } => home.update(|s| {
            s.paused = paused;
            Ok(())
        })?,
        Request::Policy { name, policy } => home.update(|s| {
            s.folder_mut(&name)?.policy = policy;
            Ok(())
        })?,
        Request::Port { port } => home.update(|s| {
            s.port = port;
            Ok(())
        })?,
        Request::Remove { name } => home.detach(&name)?,
        Request::Open { name } => {
            open(&home.settings()?.folder(&name)?.root)?;
            return Ok(Value::Null);
        }
        Request::Tree { root, under } => return tree(root, &under),
        Request::Probe { id, port } => {
            return Ok(json!(tailsync::probe(&id, port)?.fingerprint()?));
        }
        Request::Ping { id } => return Ok(json!(tailsync::ping(&id)?)),
        Request::Autostart { enable } => {
            if let Some(value) = enable {
                if value {
                    app.autolaunch().enable()?;
                } else {
                    app.autolaunch().disable()?;
                }
            }
            return Ok(json!(app.autolaunch().is_enabled()?));
        }
    }
    home.reload();
    Ok(Value::Null)
}
#[tauri::command]
async fn call(app: tauri::AppHandle, request: Request) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || execute(app, request))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}
#[tauri::command]
async fn update(app: tauri::AppHandle, install: bool) -> Result<Option<String>, String> {
    async fn check(app: tauri::AppHandle, install: bool) -> Result<Option<String>> {
        let url = option_env!("TAILSYNC_UPDATE_URL").context("No release channel configured")?;
        let key = option_env!("TAILSYNC_UPDATE_KEY").context("No update verification key")?;
        ensure!(url.starts_with("https://"), "HTTPS required");
        let updater = app
            .updater_builder()
            .endpoints(vec![url.parse()?])?
            .pubkey(key)
            .build()?;
        if let Some(update) = updater.check().await? {
            if install {
                let bytes = update.download(|_, _| {}, || {}).await?;
                let home = Home::open(None)?;
                home.command(Action::Stop)?;
                if let Err(e) = update.install(bytes) {
                    let _ = start(&home);
                    return Err(e.into());
                }
                app.restart();
            }
            return Ok(Some(update.version));
        }
        Ok(None)
    }
    check(app, install).await.map_err(|e| format!("{e:#}"))
}
fn show(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}
fn inbox(app: &tauri::AppHandle) {
    show(app);
    let _ = app.emit("share-inbox", ());
}

fn observe_tray(app: tauri::AppHandle, menu: Menu<tauri::Wry>) -> Result<()> {
    let home = Home::open(None)?;
    let tray = app.tray_by_id("sync").context("tray unavailable")?;
    let mut last = std::time::Instant::now();
    let mut total = 0;
    let mut previous = String::new();
    let mut names = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut badge = 0usize;
    let mut language = None;
    let mut rows: Vec<MenuItem<tauri::Wry>> = Vec::new();
    loop {
        let ko = KOREAN.load(Ordering::Relaxed);
        let text = |k: &'static str, en: &'static str| if ko { k } else { en };
        let result = home
            .command(Action::Status)
            .and_then(|raw| Ok(serde_json::from_value::<Snapshot>(raw)?));
        let current: Vec<String> = result
            .as_ref()
            .map(|s| s.settings.folders.iter().map(|f| f.name.clone()).collect())
            .unwrap_or_default();
        let count = result.as_ref().map_or(badge, |s| s.settings.inbox.len());
        // This runs even when the webview is hidden. One notification per
        // new batch, never per retry, with no file paths on the lock screen.
        if let Ok(snapshot) = &result {
            let incoming = &snapshot.settings.inbox;
            let fresh = incoming.iter().any(|r| !seen.contains(&r.id));
            if fresh {
                let title = text("TailSync · 폴더 공유 요청", "TailSync · Folder request");
                let body = if ko {
                    format!("받은 요청 {count}건 · 저장 위치를 선택하고 승인하세요.")
                } else {
                    format!("Open TailSync to review {count} pending folder request(s).")
                };
                if let Err(e) = app
                    .notification()
                    .builder()
                    .id(7445)
                    .title(title)
                    .body(body)
                    .show()
                {
                    eprintln!("share notification: {e}");
                }
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window
                        .request_user_attention(Some(tauri::UserAttentionType::Informational));
                }
                let _ = app.emit("share-arrived", ());
            }
            seen = incoming.iter().map(|r| r.id.clone()).collect();
        }
        if current != names || language != Some(ko) || count != badge {
            for item in rows.drain(..) {
                menu.remove(&item)?;
            }
            let mut add = |id: &str, label: &str, enabled: bool| -> Result<()> {
                let item = MenuItem::with_id(&app, id, label, enabled, None::<&str>)?;
                menu.append(&item)?;
                rows.push(item);
                Ok(())
            };
            add("show", text("TailSync 열기", "Open TailSync"), true)?;
            add("status", "TailSync", false)?;
            add("recent", "…", false)?;
            let label = if ko {
                format!("받은 공유 요청 ({count})")
            } else {
                format!("Incoming requests ({count})")
            };
            add("inbox", &label, count > 0)?;
            add("pause", text("모두 일시 정지", "Pause all"), true)?;
            add("resume", text("모두 재개", "Resume all"), true)?;
            for name in &current {
                add(&format!("folder:{name}"), &name.replace('&', "&&"), true)?;
            }
            add("hide", text("창 닫기", "Close window"), true)?;
            add("quit", text("엔진과 함께 종료", "Quit and stop sync"), true)?;
            names = current;
            badge = count;
            language = Some(ko);
            previous.clear();
        }
        let (caption, recent) = if let Ok(data) = result {
            let bytes = data.states.iter().map(|s| s.sent + s.received).sum::<u64>();
            let speed = bytes.saturating_sub(total) as f64
                / last.elapsed().as_secs_f64().max(0.1)
                / 1048576.;
            total = bytes;
            last = std::time::Instant::now();
            let conflicts = data.states.iter().map(|s| s.summary.conflicts).sum::<u64>();
            let connected = data
                .network
                .peers
                .iter()
                .flat_map(|p| p.values())
                .filter(|p| p.online)
                .count();
            let label = if count > 0 {
                format!("{} {count}", text("받은 공유 요청", "Requests"))
            } else if data.settings.paused {
                text("일시 정지", "Paused").into()
            } else if data
                .states
                .iter()
                .any(|s| s.summary.review.is_some() || s.error.is_some())
            {
                text("검토 필요", "Review required").into()
            } else if conflicts > 0 {
                format!("{} {conflicts}", text("충돌", "Conflicts"))
            } else if data.error.is_some() {
                text("Tailscale 연결 확인", "Tailscale offline").into()
            } else {
                format!(
                    "{} {connected} · {speed:.1} MiB/s",
                    text("온라인", "Online")
                )
            };
            let file = data
                .states
                .iter()
                .find_map(|s| s.recent.first())
                .map(|c| c.path.chars().take(45).collect::<String>())
                .unwrap_or_default();
            (label, file)
        } else {
            (
                text("엔진 오프라인", "Engine offline").to_string(),
                String::new(),
            )
        };
        let key = format!("{caption} {recent}");
        if previous != key {
            rows[1].set_text(&caption)?;
            rows[2].set_text(format!(
                "{}  {}",
                text("최근", "Recent"),
                recent.replace('&', "&&")
            ))?;
            let _ = tray.set_tooltip(Some(format!("TailSync · {caption}")));
            previous = key;
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}
fn main() -> Result<()> {
    if std::env::args_os().any(|a| a == "--engine") {
        return Home::open(None)?.run();
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--tray"]),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![call, update])
        .setup(|app| {
            let home = Home::open(None)?;
            let handle = app.handle().clone();
            app.notification().on_action(move |a| {
                if a.action_id() == "tap" {
                    inbox(&handle);
                }
            })?;
            let menu = Menu::new(app)?;
            let icon = app
                .default_window_icon()
                .context("missing app icon")?
                .clone();
            TrayIconBuilder::with_id("sync")
                .icon(icon)
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_tray_icon_event(|icon, event| {
                    use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
                    if matches!(
                        event,
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                    ) {
                        show(icon.app_handle());
                    }
                })
                .tooltip("TailSync")
                .on_menu_event(move |app, e| {
                    let id = e.id.as_ref();
                    match id {
                        "show" => show(app),
                        "inbox" => inbox(app),
                        "pause" | "resume" => {
                            let _ = execute(
                                app.clone(),
                                Request::Pause {
                                    paused: id == "pause",
                                },
                            );
                        }
                        "hide" => {
                            if let Some(w) = app.get_webview_window("main") {
                                let _ = w.hide();
                            }
                        }
                        "quit" => {
                            let _ = home.command(Action::Stop);
                            app.exit(0);
                        }
                        _ => {
                            if let Some(name) = id.strip_prefix("folder:") {
                                let _ = execute(app.clone(), Request::Open { name: name.into() });
                            }
                        }
                    }
                })
                .build(app)?;
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                if let Err(e) = observe_tray(handle, menu) {
                    eprintln!("tray status: {e:#}");
                }
            });
            if std::env::args_os().any(|a| a == "--tray") {
                app.get_webview_window("main").unwrap().hide()?;
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .run(tauri::generate_context!())?;
    Ok(())
}
