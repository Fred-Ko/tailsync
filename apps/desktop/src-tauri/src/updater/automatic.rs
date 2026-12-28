//! 자동 업데이트는 별도 파일 감시나 상태 조회 루프를 만들지 않고 트레이 관측을 이용한다.
use super::{
    Progress, Updates, check, install,
    schedule::{Mode, Schedule, Task, idle_sample},
};
use std::{sync::atomic::Ordering, time::Instant};
use tailsync::{Home, Snapshot};
use tauri::{AppHandle, Manager, ipc::Channel};

#[derive(Default)]
pub(super) struct Automatic {
    schedule: Schedule,
    progress: Option<Channel<Progress>>,
}

impl Automatic {
    pub fn configure(&mut self, mode: Mode, progress: Channel<Progress>) {
        self.schedule.configure(mode, Instant::now());
        self.progress = (mode != Mode::Off).then_some(progress);
    }
}

fn hidden(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .is_some_and(|window| matches!(window.is_visible(), Ok(false)))
}

impl Updates {
    pub(crate) fn interrupt_idle(&self) {
        if let Ok(mut auto) = self.automatic.lock() {
            auto.schedule.observe(None, Instant::now());
        }
    }

    // 탐색 중 설정이 바뀌어 채널이 교체돼도 최종 상태는 현재 화면으로 보낸다.
    pub(super) fn publish(&self, event: Progress) {
        let channel = self
            .automatic
            .lock()
            .ok()
            .and_then(|auto| auto.progress.clone());
        if let Some(channel) = channel {
            let _ = channel.send(event);
        }
    }

    pub(crate) fn observe(&self, app: &AppHandle, snapshot: Option<&Snapshot>) {
        let installing = match self.automatic.lock() {
            Ok(auto) if auto.progress.is_some() => auto.schedule.installing_automatically(),
            _ => return,
        };
        let offer = match self.offered.lock() {
            Ok(update) => update.as_ref().map(|u| u.version.clone()),
            Err(_) => return,
        };
        // Tauri의 창 질의는 메인 스레드를 기다릴 수 있으므로 잠금을 잡고 호출하지 않는다.
        let busy = self.busy.load(Ordering::Acquire);
        let sample = snapshot
            .filter(|_| installing && (offer.is_some() || busy) && hidden(app))
            .and_then(idle_sample);
        let now = Instant::now();
        let Some((revision, task, progress)) = self.automatic.lock().ok().and_then(|mut auto| {
            auto.schedule.observe(sample, now);
            if busy {
                return None;
            }
            let (revision, task) = auto.schedule.next(offer.as_deref(), now)?;
            Some((revision, task, auto.progress.clone()?))
        }) else {
            return;
        };
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let state = app.state::<Updates>();
            let Ok(_operation) = state.begin() else {
                return;
            };
            let result = match task {
                Task::Check => {
                    state.publish(Progress::Checking);
                    check(&app, &state).await.map(|version| {
                        state.publish(match version {
                            Some(version) => Progress::Available { version },
                            None => Progress::Current,
                        });
                    })
                }
                Task::Install(version) => {
                    if !state.permits(revision) || !hidden(&app) {
                        return;
                    }
                    let Ok(update) = state.selected(&version) else {
                        return;
                    };
                    install(app.clone(), update, progress, Some(revision)).await
                }
            };
            if let Err(reason) = result {
                state.publish(Progress::Failed { reason });
            }
        });
    }

    fn permits(&self, revision: u64) -> bool {
        self.automatic
            .lock()
            .is_ok_and(|auto| auto.schedule.permits(revision))
    }

    pub(super) fn can_commit(&self, app: &AppHandle, home: &Home, revision: u64) -> bool {
        let sample = home.snapshot().ok().as_ref().and_then(idle_sample);
        if !hidden(app) {
            return false;
        }
        self.automatic.lock().is_ok_and(|mut auto| {
            auto.schedule.observe(sample, Instant::now());
            auto.schedule.permits(revision)
        })
    }
}
