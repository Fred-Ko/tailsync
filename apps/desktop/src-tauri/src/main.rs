#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![cfg_attr(windows, windows_subsystem = "windows")]

mod commands;
mod language;
mod platform;
mod tray;
mod updater;

use anyhow::{Context, Result};
use tailsync::Home;
use tauri::Manager;

fn main() -> Result<()> {
    if std::env::args_os().any(|a| a == "--engine") {
        return Home::open(None)?.run();
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            tray::show(app)
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--tray"]),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updater::Updates::default())
        .invoke_handler(tauri::generate_handler![
            commands::call,
            updater::configure_updates,
            updater::check_update,
            updater::install_update
        ])
        .setup(|app| {
            tray::install(app)?;
            if std::env::args_os().any(|a| a == "--tray") {
                app.get_webview_window("main")
                    .context("The main window is unavailable")?
                    .hide()?;
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Focused(true) = event {
                window.state::<updater::Updates>().interrupt_idle();
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())?
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { api, .. } = &event
                && app.state::<updater::Updates>().installing()
            {
                api.prevent_exit();
            }
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen {
                has_visible_windows: false,
                ..
            } = event
            {
                tray::show(app);
            }
        });
    Ok(())
}
