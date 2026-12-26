//! 업데이트 조회에는 엔진의 상태를 변경할 필요가 없다.
use super::platform::start;
use anyhow::{Context, Result, ensure};
use tailsync::{Action, Home};
use tauri_plugin_updater::UpdaterExt;

#[tauri::command]
pub(super) async fn update(app: tauri::AppHandle, install: bool) -> Result<Option<String>, String> {
    check(app, install).await.map_err(|e| format!("{e:#}"))
}

async fn check(app: tauri::AppHandle, install: bool) -> Result<Option<String>> {
    let url = option_env!("TAILSYNC_UPDATE_URL").context("No release channel configured")?;
    let key = option_env!("TAILSYNC_UPDATE_KEY").context("No update verification key")?;
    ensure!(url.starts_with("https://"), "HTTPS required");
    let updater = app
        .updater_builder()
        .endpoints(vec![url.parse()?])?
        .pubkey(key)
        .build()?;
    let Some(update) = updater.check().await? else {
        return Ok(None);
    };
    if !install {
        return Ok(Some(update.version));
    }
    let bytes = update.download(|_, _| {}, || {}).await?;
    tauri::async_runtime::spawn_blocking(move || -> Result<()> {
        let home = Home::open(None)?;
        home.command(Action::Stop)?;
        install_or_restart(|| Ok(update.install(bytes)?), || start(&home))
    })
    .await??;
    app.restart()
}

fn install_or_restart(
    install: impl FnOnce() -> Result<()>,
    restart: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if let Err(error) = install() {
        if let Err(recovery) = restart() {
            return Err(error.context(format!(
                "Could not restart the previous engine ({recovery:#})"
            )));
        }
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_failed_install_restarts_the_previous_engine() -> Result<()> {
        install_or_restart(|| Ok(()), || panic!("설치 후 이전 엔진을 실행했습니다"))?;
        let mut starts = 0;
        let failed = install_or_restart(
            || anyhow::bail!("시험 설치 실패"),
            || {
                starts += 1;
                Ok(())
            },
        );
        assert_eq!(starts, 1);
        assert_eq!(failed.unwrap_err().to_string(), "시험 설치 실패");
        let both = install_or_restart(
            || anyhow::bail!("시험 설치 실패"),
            || anyhow::bail!("시험 복구 실패"),
        )
        .unwrap_err();
        let message = format!("{both:#}");
        assert!(message.contains("시험 설치 실패") && message.contains("시험 복구 실패"));
        Ok(())
    }
}
