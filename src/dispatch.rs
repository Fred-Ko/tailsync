//! CLI 전용 조회와 설정 변경은 로컬에서, 실행 중인 동기화 작업은 엔진에서 처리한다.
use super::{App, Command};
use anyhow::Result;
use serde_json::{Value, json};
use tailsync::{Action, Home, Policy, benchmark, discover, ping, probe};

pub(super) fn execute(app: App) -> Result<Value> {
    // 네트워크 진단과 벤치마크만 실행할 때는 앱의 상태 디렉터리를 만들지 않는다.
    let home = || Home::open(app.home);
    let action = match app.command {
        Command::Bench(b) => {
            return Ok(json!(benchmark(
                b.directory,
                b.count,
                b.size,
                b.changed,
                b.cut,
                b.index_only
            )?));
        }
        Command::Devices(_) => return Ok(json!(discover()?)),
        Command::Ping(p) => return Ok(json!(ping(&p.device)?)),
        Command::Probe(p) => {
            let peer = probe(&p.device, p.port)?;
            return Ok(json!({"name": peer.name, "fingerprint": peer.fingerprint()?}));
        }
        Command::Backup(a) => return Ok(json!(home()?.backup(&a.name)?)),
        Command::Repair(a) => return Ok(json!(home()?.repair(&a.name)?)),
        Command::Run(_) => {
            home()?.run()?;
            return Ok(Value::Null);
        }
        Command::Identity(_) => return Ok(json!(home()?.fingerprint()?)),
        Command::Logs(a) => return Ok(json!(home()?.activity(a.limit)?)),
        Command::Add(a) => {
            return edit(home()?, |h| {
                h.add(&a.name, &a.path, Policy::default())?;
                Ok(())
            });
        }
        Command::Remove(a) => return edit(home()?, |h| h.detach(&a.name)),
        Command::Pair(a) => {
            return edit(home()?, |h| {
                h.pair(&a.name, &a.device, a.port, &a.fingerprint)
            });
        }
        Command::Revoke(a) => return edit(home()?, |h| h.revoke(&a.name, &a.device)),
        Command::Settings(a) => {
            let home = home()?;
            let Some(port) = a.port else {
                return Ok(json!(home.settings()?));
            };
            return edit(home, |h| {
                h.update(|s| {
                    s.port = port;
                    Ok(())
                })
            });
        }
        Command::Policy(a) => {
            let policy = serde_json::from_str(&a.json)?;
            return edit(home()?, |h| {
                h.update(|s| {
                    s.folder_mut(&a.name)?.policy = policy;
                    Ok(())
                })
            });
        }
        Command::Pause(a) => return pause(home()?, a.name, true),
        Command::Resume(a) => return pause(home()?, a.name, false),
        Command::Status(_) => Action::Status,
        Command::Requests(_) => Action::Requests,
        Command::Accept(a) => Action::AcceptShare {
            id: a.id,
            fingerprint: a.fingerprint,
            path: a.path,
            existing: a.existing,
            mode: serde_json::from_value(json!(a.mode))?,
        },
        Command::Decline(a) => Action::DeclineShare { id: a.id },
        Command::Resend(a) => Action::ResendShare {
            name: a.name,
            device: a.device,
        },
        Command::Stop(_) => Action::Stop,
        Command::Scan(a) => Action::Scan {
            name: a.name,
            verify: a.verify,
        },
        Command::Approve(a) => Action::Approve {
            name: a.name,
            token: a.token,
        },
        Command::Compare(a) => Action::Compare {
            name: a.name,
            id: a.id,
        },
        Command::History(a) => Action::History {
            name: a.name,
            conflicts: a.conflicts,
            offset: a.offset,
        },
        Command::Restore(a) => Action::Restore {
            name: a.name,
            id: a.id,
            keep: a.keep,
        },
    };
    home()?.command(action)
}

fn edit(home: Home, change: impl FnOnce(&Home) -> Result<()>) -> Result<Value> {
    change(&home)?;
    home.reload();
    Ok(json!(home.settings()?))
}

fn pause(home: Home, name: Option<String>, paused: bool) -> Result<Value> {
    edit(home, |h| {
        h.update(|s| {
            if let Some(name) = name {
                s.folder_mut(&name)?.policy.paused = paused;
            } else {
                s.paused = paused;
            }
            Ok(())
        })
    })
}
