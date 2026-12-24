//! 화면과 트레이가 사용하는 데스크톱 명령의 공통 진입점.
use super::platform::{open, start, tree};
use anyhow::Result;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};
use tailsync::{Action, Home, Policy};
use tauri_plugin_autostart::ManagerExt;

static KOREAN: AtomicBool = AtomicBool::new(true);

pub(super) fn korean() -> bool {
    KOREAN.load(Ordering::Relaxed)
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
pub(super) struct Pairing {
    id: String,
    port: u16,
    fingerprint: String,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum Request {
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
    DeletionReview {
        name: String,
        anchor: String,
        enabled: bool,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        policy: Option<Policy>,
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
    Browse {
        name: String,
        under: String,
        query: String,
        after: Option<tailsync::BrowseCursor>,
        #[serde(default)]
        descending: bool,
    },
    ShowDirectory {
        name: String,
        under: String,
    },
    HistoryBytes {
        name: String,
    },
    Tree {
        root: PathBuf,
        under: String,
    },
    Remove {
        name: String,
        anchor: String,
    },
    Autostart {
        enable: Option<bool>,
    },
}

pub(super) fn execute(app: tauri::AppHandle, request: Request) -> Result<Value> {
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
            policy,
        } => home.pair_with_policy(&name, &id, port, &fingerprint, policy)?,
        Request::Revoke { name, id } => home.revoke(&name, &id)?,
        Request::Pause { paused } => home.update(|s| {
            s.paused = paused;
            Ok(())
        })?,
        Request::DeletionReview {
            name,
            anchor,
            enabled,
        } => home.update(|s| {
            let folder = s.folder_mut(&name)?;
            anyhow::ensure!(
                folder.anchor == anchor,
                "폴더 등록 정보가 변경되었습니다. 다시 확인하세요."
            );
            folder.policy.review_deletions = enabled;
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
        Request::Remove { name, anchor } => home.detach_if_current(&name, Some(&anchor))?,
        Request::Open { name } => {
            open(&home.settings()?.folder(&name)?.root)?;
            return Ok(Value::Null);
        }
        Request::Browse {
            name,
            under,
            query,
            after,
            descending,
        } => {
            return Ok(serde_json::to_value(
                home.browse(&name, &under, &query, after, descending)?,
            )?);
        }
        Request::HistoryBytes { name } => return Ok(json!(home.history_bytes(&name)?)),
        Request::ShowDirectory { name, under } => {
            open(&home.folder_location(&name, &under)?)?;
            return Ok(Value::Null);
        }
        Request::Tree { root, under } => {
            let settings = home.settings()?;
            let folder = settings
                .folders
                .iter()
                .find(|folder| folder.root == root)
                .ok_or_else(|| anyhow::anyhow!("등록한 공유 폴더만 탐색할 수 있습니다"))?;
            let directory = home.folder_location(&folder.name, &under)?;
            return tree(directory);
        }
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
pub(super) async fn call(app: tauri::AppHandle, request: Request) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || execute(app, request))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tailsync::{ActiveFile, Snapshot, Status};

    #[test]
    fn desktop_and_engine_commands_match_the_webview() -> Result<()> {
        let fixture: Value = serde_json::from_str(include_str!("../../src/ipc.fixture.json"))?;
        let cases = fixture["requests"].as_object().expect("request fixtures");
        assert!(!cases.is_empty());
        for (command, raw) in cases {
            let request: Request = serde_json::from_value(raw.clone())?;
            assert_eq!(serde_json::to_value(request)?, *raw, "{command}");
        }
        let mut with_policy = fixture["requests"]["pair"].clone();
        with_policy["policy"] = fixture["requests"]["policy"]["policy"].clone();
        let pair: Request = serde_json::from_value(with_policy.clone())?;
        assert_eq!(serde_json::to_value(pair)?, with_policy);

        let snapshot = Snapshot {
            identity: "demo".into(),
            states: vec![Status {
                name: "자료".into(),
                completed: 12,
                reused: 34,
                active: 1,
                transfers: vec![ActiveFile {
                    peer: None,
                    path: "item".into(),
                    send: false,
                    total: 100,
                    done: 60,
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(serde_json::to_value(snapshot)?, fixture["snapshot"]);
        Ok(())
    }
}
