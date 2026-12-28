//! 수동 설치와 자동 설치 모두 확인한 버전을 서명 검증한 뒤에만 엔진을 중지한다.
mod automatic;
#[cfg(target_os = "linux")]
mod linux;
mod release;
mod schedule;

use self::release::Target;
use super::platform::start;
use serde::Serialize;
use std::{
    env::consts::{ARCH, OS},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tailsync::{Action, Home};
use tauri::{Manager, State, ipc::Channel};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

pub(super) fn release_build() -> Option<u64> {
    option_env!("TAILSYNC_BUILD_NUMBER")?
        .parse()
        .ok()
        .filter(|n| *n > 0)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Failure {
    Disabled,
    Busy,
    Check,
    Stale,
    Download,
    Verification,
    Stop,
    Install,
    Recovery,
}

#[derive(Clone, Serialize)]
#[serde(tag = "stage", rename_all = "snake_case")]
pub(super) enum Progress {
    Checking,
    Current,
    Available { version: String },
    Failed { reason: Failure },
    Downloading { percent: u8 },
    Installing,
}

#[derive(Default)]
pub(super) struct Updates {
    busy: AtomicBool,
    offered: Mutex<Option<Update>>,
    automatic: Mutex<automatic::Automatic>,
    installing: AtomicBool,
}

struct Guard<'a>(&'a AtomicBool);
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Updates {
    fn begin(&self) -> Result<Guard<'_>, Failure> {
        self.busy
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .map_err(|_| Failure::Busy)?;
        Ok(Guard(&self.busy))
    }

    pub fn installing(&self) -> bool {
        self.installing.load(Ordering::Acquire)
    }

    fn selected(&self, version: &str) -> Result<Update, Failure> {
        self.offered
            .lock()
            .map_err(|_| Failure::Check)?
            .take_if(|offer| offer.version == version)
            .ok_or(Failure::Stale)
    }
}

#[tauri::command]
pub(super) fn configure_updates(
    app: tauri::AppHandle,
    state: State<'_, Updates>,
    mode: schedule::Mode,
    progress: Channel<Progress>,
) -> Result<(), Failure> {
    release_build().ok_or(Failure::Disabled)?;
    state
        .automatic
        .lock()
        .map_err(|_| Failure::Check)?
        .configure(mode, progress);
    state.observe(&app, None);
    Ok(())
}

#[tauri::command]
pub(super) async fn check_update(
    app: tauri::AppHandle,
    state: State<'_, Updates>,
) -> Result<Option<String>, Failure> {
    let _operation = state.begin()?;
    check(&app, &state).await
}

async fn check(app: &tauri::AppHandle, state: &Updates) -> Result<Option<String>, Failure> {
    *state.offered.lock().map_err(|_| Failure::Check)? = None;
    let build = release_build().ok_or(Failure::Disabled)?;
    let target = Target::resolve(OS, ARCH, tauri::utils::platform::bundle_type())
        .ok_or(Failure::Disabled)?;
    let updater = app
        .updater_builder()
        .target(target.name)
        .version_comparator(move |local, remote| release::newer(&local, build, &remote.version))
        .timeout(Duration::from_secs(20))
        .configure_client(|client| {
            client
                .https_only(true)
                .connect_timeout(Duration::from_secs(12))
        })
        .build()
        .map_err(|_| Failure::Disabled)?;
    let mut pending = updater.check().await.map_err(|_| Failure::Check)?;
    if let Some(update) = &mut pending {
        if !target.matches(&update.version, update.download_url.as_str()) {
            return Err(Failure::Verification);
        }
        update.timeout = Some(Duration::from_secs(300));
    }
    let version = pending.as_ref().map(|candidate| candidate.version.clone());
    *state.offered.lock().map_err(|_| Failure::Check)? = pending;
    Ok(version)
}

fn download_failure(error: Error) -> Failure {
    match error {
        Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::MissingSignedVersion
        | Error::SignedVersionMismatch { .. } => Failure::Verification,
        _ => Failure::Download,
    }
}

#[tauri::command]
pub(super) async fn install_update(
    app: tauri::AppHandle,
    state: State<'_, Updates>,
    version: String,
    progress: Channel<Progress>,
) -> Result<(), Failure> {
    let _operation = state.begin()?;
    let update = state.selected(&version)?;
    install(app, update, progress, None).await
}

async fn install(
    app: tauri::AppHandle,
    update: Update,
    progress: Channel<Progress>,
    automatic: Option<u64>,
) -> Result<(), Failure> {
    let _ = progress.send(Progress::Downloading { percent: 0 });
    let mut received = 0_u64;
    let mut last = 0;
    let bytes = update
        .download(
            |bytes, total| {
                received = received.saturating_add(bytes as u64);
                if let Some(total) = total.filter(|n| *n > 0) {
                    let percent = (received.saturating_mul(100) / total).min(100) as u8;
                    if percent > last {
                        last = percent;
                        let _ = progress.send(Progress::Downloading { percent });
                    }
                }
            },
            || {},
        )
        .await
        .map_err(download_failure)?;

    // download()은 서명과 서명에 포함된 버전까지 검증한 뒤에만 바이트를 돌려준다.
    let handle = app.clone();
    let installed = tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "linux")]
        let local = linux::prepare(&bytes).map_err(|_| Failure::Install)?;
        let home = Home::open(None).map_err(|_| Failure::Stop)?;
        let state = handle.state::<Updates>();
        if let Some(revision) = automatic
            && !state.can_commit(&handle, &home, revision)
        {
            // 다운로드 중 창을 다시 열거나 전송이 시작되면 기존 엔진을 그대로 둔다.
            let version = update.version.clone();
            *state.offered.lock().map_err(|_| Failure::Check)? = Some(update);
            state.interrupt_idle();
            state.publish(Progress::Available { version });
            return Ok(false);
        }
        state.installing.store(true, Ordering::Release);
        let _installing = Guard(&state.installing);
        let _ = progress.send(Progress::Installing);
        home.command(Action::Stop).map_err(|_| Failure::Stop)?;
        install_or_restart(
            || {
                #[cfg(target_os = "linux")]
                if let Some(local) = local {
                    return local.commit();
                }
                Ok(update.install(bytes)?)
            },
            || start(&home),
        )?;
        Ok::<_, Failure>(true)
    })
    .await
    .map_err(|_| Failure::Install)??;
    if !installed {
        return Ok(());
    }
    if automatic.is_some() {
        // 자동 설치 전처럼 트레이에 머물고, 로그인 시 실행 설정은 변경하지 않는다.
        let mut env = app.env();
        if !env.args_os.iter().any(|arg| arg == "--tray") {
            env.args_os.push("--tray".into());
        }
        app.cleanup_before_exit();
        tauri::process::restart(&env);
    }
    app.restart()
}

fn install_or_restart(
    install: impl FnOnce() -> anyhow::Result<()>,
    restart: impl FnOnce() -> anyhow::Result<()>,
) -> Result<(), Failure> {
    if install().is_err() {
        restart().map_err(|_| Failure::Recovery)?;
        return Err(Failure::Install);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_failed_install_restarts_the_previous_engine() {
        assert_eq!(
            install_or_restart(|| Ok(()), || panic!("unexpected restart")),
            Ok(())
        );
        let mut starts = 0;
        let failed = install_or_restart(
            || anyhow::bail!("install failed"),
            || {
                starts += 1;
                Ok(())
            },
        );
        assert_eq!(starts, 1);
        assert_eq!(failed, Err(Failure::Install));
        let both = install_or_restart(
            || anyhow::bail!("install failed"),
            || anyhow::bail!("recovery failed"),
        );
        assert_eq!(both, Err(Failure::Recovery));
    }

    #[test]
    fn operations_are_serialized_and_an_unchecked_version_cannot_install() {
        let updates = Updates::default();
        let token = updates.begin().unwrap();
        assert!(matches!(updates.begin(), Err(Failure::Busy)));
        assert!(matches!(updates.selected("1.2.3"), Err(Failure::Stale)));
        drop(token);
        assert!(updates.begin().is_ok());
    }
}
