//! 트레이와 알림은 창이 숨겨진 동안에도 동작한다.
mod status;

use self::status::{Meter, StatusText};
use super::{
    commands::{Request, execute},
    language::Language,
};
use anyhow::{Context, Result};
use std::{
    collections::HashSet,
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    time::{Duration, Instant},
};
use tailsync::{Action, Home};
use tauri::{
    Emitter, Manager,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};
use tauri_plugin_notification::NotificationExt;

pub(super) fn show(app: &tauri::AppHandle) {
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

enum TrayJob {
    Execute(Request),
    Quit,
}

fn submit(app: &tauri::AppHandle, tx: &SyncSender<TrayJob>, job: TrayJob) {
    if tx.try_send(job).is_err() {
        show(app);
        let _ = app.emit("tray-error", ());
    }
}

// 메뉴 이벤트 스레드는 파일 작업이나 엔진 응답을 기다리지 않는다.
// 하나의 작업자가 일시정지와 재개 요청을 입력 순서대로 처리한다.
fn start_worker(app: tauri::AppHandle) -> Result<SyncSender<TrayJob>> {
    let (tx, rx) = sync_channel(16);
    std::thread::Builder::new()
        .name("tray-commands".into())
        .spawn(move || {
            for job in rx {
                match job {
                    TrayJob::Execute(request) => {
                        if execute(app.clone(), request).is_err() {
                            show(&app);
                            let _ = app.emit("tray-error", ());
                        }
                    }
                    TrayJob::Quit => {
                        if app.state::<super::updater::Updates>().installing() {
                            show(&app);
                            continue;
                        }
                        if let Err(e) = Home::open(None).and_then(|home| home.command(Action::Stop))
                        {
                            eprintln!("Could not stop the sync engine: {e:#}");
                        }
                        app.exit(0);
                        break;
                    }
                }
            }
        })?;
    Ok(tx)
}

pub(super) fn install(app: &mut tauri::App) -> Result<()> {
    let (language, changes) = Language::new();
    app.manage(language);
    let tx = start_worker(app.handle().clone())?;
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
                "pause" | "resume" => submit(
                    app,
                    &tx,
                    TrayJob::Execute(Request::Pause {
                        paused: id == "pause",
                    }),
                ),
                "hide" => {
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.hide();
                    }
                }
                "quit" => submit(app, &tx, TrayJob::Quit),
                _ => {
                    if let Some(name) = id.strip_prefix("folder:") {
                        submit(
                            app,
                            &tx,
                            TrayJob::Execute(Request::Open { name: name.into() }),
                        );
                    }
                }
            }
        })
        .build(app)?;
    let handle = app.handle().clone();
    std::thread::Builder::new()
        .name("tray-status".into())
        .spawn(move || {
            if let Err(e) = observe_tray(handle, menu, changes) {
                eprintln!("tray status: {e:#}");
            }
        })?;

    Ok(())
}

fn notify_requests(app: &tauri::AppHandle, count: usize, ko: bool) {
    let (title, body) = if ko {
        (
            "TailSync · 폴더 공유 요청",
            format!("받은 요청 {count}건 · 저장 위치를 선택하고 승인하세요."),
        )
    } else {
        (
            "TailSync · Folder request",
            format!("Open TailSync to review pending folder requests ({count})."),
        )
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
        let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
    }
    let _ = app.emit("share-arrived", ());
}

#[derive(PartialEq, Eq)]
struct Layout {
    ko: bool,
    count: usize,
    folders: Vec<String>,
}

struct Rows {
    layout: Layout,
    all: Vec<MenuItem<tauri::Wry>>,
    status: MenuItem<tauri::Wry>,
    recent: MenuItem<tauri::Wry>,
    previous: Option<StatusText>,
}

impl Rows {
    fn create(app: &tauri::AppHandle, menu: &Menu<tauri::Wry>, layout: Layout) -> Result<Self> {
        let mut all = Vec::new();
        let mut add = |id: &str, label: &str, enabled: bool| -> Result<MenuItem<tauri::Wry>> {
            let item = MenuItem::with_id(app, id, label, enabled, None::<&str>)?;
            menu.append(&item)?;
            all.push(item.clone());
            Ok(item)
        };
        let text = |k: &'static str, en: &'static str| if layout.ko { k } else { en };
        add("show", text("TailSync 열기", "Open TailSync"), true)?;
        let status = add("status", "TailSync", false)?;
        let recent = add("recent", "…", false)?;
        let label = format!(
            "{} ({})",
            text("받은 공유 요청", "Incoming requests"),
            layout.count
        );
        add("inbox", &label, layout.count > 0)?;
        add("pause", text("모두 일시 정지", "Pause all"), true)?;
        add("resume", text("모두 재개", "Resume all"), true)?;
        for name in &layout.folders {
            add(&format!("folder:{name}"), &name.replace('&', "&&"), true)?;
        }
        add("hide", text("창 닫기", "Close window"), true)?;
        add("quit", text("엔진과 함께 종료", "Quit and stop sync"), true)?;
        Ok(Self {
            layout,
            all,
            status,
            recent,
            previous: None,
        })
    }

    fn render(&mut self, status: StatusText) -> Result<bool> {
        if self.previous.as_ref() == Some(&status) {
            return Ok(false);
        }
        self.status.set_text(&status.caption)?;
        let prefix = if self.layout.ko { "최근" } else { "Recent" };
        self.recent
            .set_text(format!("{prefix}  {}", status.recent.replace('&', "&&")))?;
        self.previous = Some(status);
        Ok(true)
    }
}

fn observe_tray(
    app: tauri::AppHandle,
    menu: Menu<tauri::Wry>,
    changes: Receiver<()>,
) -> Result<()> {
    const POLL_INTERVAL: Duration = Duration::from_secs(3);
    let home = Home::open(None)?;
    let tray = app.tray_by_id("sync").context("tray unavailable")?;
    let mut meter = Meter::default();
    let mut seen = HashSet::new();
    let mut rows: Option<Rows> = None;
    let language = app.state::<Language>();
    let updates = app.state::<super::updater::Updates>();
    // 첫 알림은 웹뷰의 언어 설정을 기다리되 웹뷰 시작 실패 시에도 메뉴는 표시한다.
    let _ = changes.recv_timeout(POLL_INTERVAL);
    loop {
        let ko = language.korean();
        let snapshot = home.snapshot().ok();
        updates.observe(&app, snapshot.as_ref());
        // 엔진이 응답하지 않을 때도 이미 알린 요청을 기억한다.
        if let Some(data) = &snapshot {
            let incoming = &data.settings.inbox;
            if incoming.iter().any(|request| !seen.contains(&request.id)) {
                notify_requests(&app, incoming.len(), ko);
            }
            seen = incoming.iter().map(|request| request.id.clone()).collect();
        }
        let layout = Layout {
            ko,
            count: seen.len(),
            folders: snapshot
                .iter()
                .flat_map(|s| &s.settings.folders)
                .map(|f| f.name.clone())
                .collect(),
        };
        if rows.as_ref().is_none_or(|old| old.layout != layout) {
            if let Some(old) = rows.take() {
                for item in old.all {
                    menu.remove(&item)?;
                }
            }
            rows = Some(Rows::create(&app, &menu, layout)?);
        }
        let speed = meter.sample(snapshot.as_ref(), Instant::now());
        let status = StatusText::new(snapshot.as_ref(), speed, ko);
        if let Some(items) = &mut rows {
            let tooltip = format!("TailSync · {}", status.caption);
            if items.render(status)? {
                let _ = tray.set_tooltip(Some(tooltip));
            }
        }
        let _ = changes.recv_timeout(POLL_INTERVAL);
    }
}
