//! One reader handles cheap snapshots while an ordered, bounded queue owns
//! commands which may wait on the index, a peer or a filesystem barrier.
use super::{Action, Home, Snapshot};
use crate::wire::{read_json, send_json};
use anyhow::{Context, Result};
use crossbeam_channel::bounded;
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, Listener, ListenerOptions, Name, Stream, prelude::*,
};
use serde::de::DeserializeOwned;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

type Reply<T = serde_json::Value> = std::result::Result<T, String>;
const IO_TIMEOUT: Duration = Duration::from_secs(3);
const QUEUE_CAPACITY: usize = 16;

fn endpoint(token: &str) -> Result<Name<'static>> {
    let name = format!("tailsync-{token}");
    Ok(if GenericNamespaced::is_supported() {
        name.to_ns_name::<GenericNamespaced>()?
    } else {
        format!("/tmp/{name}.sock").to_fs_name::<GenericFilePath>()?
    })
}

impl Home {
    pub fn command(&self, action: Action) -> Result<serde_json::Value> {
        self.request(action)
    }

    /// 네이티브 화면에서 JSON 중간 객체를 다시 만들지 않고 상태를 읽는다.
    pub fn snapshot(&self) -> Result<Snapshot> {
        self.request(Action::Status)
    }

    fn request<T: DeserializeOwned>(&self, action: Action) -> Result<T> {
        let token: String = crate::config::read_json(&self.0.join("engine.json"))
            .context("start the TailSync engine first")?;
        let mut stream = Stream::connect(endpoint(&token)?).context("engine offline")?;
        if matches!(action, Action::Status) {
            // 상태 조회는 다음 갱신에서 다시 시도할 수 있다. 변경 명령은 완료까지 기다린다.
            let _ = stream.set_recv_timeout(Some(IO_TIMEOUT));
            let _ = stream.set_send_timeout(Some(IO_TIMEOUT));
        }
        send_json(&mut stream, &action)?;
        let response: Reply<T> = read_json(&mut stream)?;
        response.map_err(anyhow::Error::msg)
    }
}

pub(super) fn bind(token: &str) -> Result<Listener> {
    Ok(ListenerOptions::new()
        .name(endpoint(token)?)
        .create_sync()?)
}

// 설정을 다시 읽지 않고 이 프로세스가 연 리스너의 accept만 깨운다.
pub(super) fn wake(token: &str) -> Result<()> {
    drop(Stream::connect(endpoint(token)?)?);
    Ok(())
}

/// 종료 요청의 응답은 엔진이 작업과 상태 파일을 정리한 뒤에만 보낸다.
pub(super) struct StopReply {
    stream: Stream,
    requested: Result<serde_json::Value>,
}

impl StopReply {
    pub(super) fn complete(mut self, shutdown: &Result<()>) {
        let reply: Reply = match shutdown {
            Ok(()) => self.requested.map_err(|e| format!("{e:#}")),
            Err(e) => Err(format!("{e:#}")),
        };
        let _ = send_json(&mut self.stream, &reply);
    }
}

pub(super) fn serve(
    listener: Listener,
    shutdown: &AtomicBool,
    snapshot: impl Fn() -> Snapshot,
    execute: impl Fn(Action) -> Result<serde_json::Value> + Sync,
) -> Option<StopReply> {
    let mut stop = None;
    let (tx, rx) = bounded::<(Action, Stream)>(QUEUE_CAPACITY);
    thread::scope(|scope| {
        let handle = &execute;
        scope.spawn(move || {
            for (action, mut stream) in rx {
                let reply: Reply = handle(action).map_err(|e| format!("{e:#}"));
                let _ = send_json(&mut stream, &reply);
            }
        });
        for mut stream in listener.incoming().flatten() {
            if shutdown.load(Ordering::Acquire) {
                break;
            }

            // Best effort on platforms without local socket timeouts.
            let _ = stream.set_recv_timeout(Some(IO_TIMEOUT));
            let _ = stream.set_send_timeout(Some(IO_TIMEOUT));
            let error = match read_json(&mut stream) {
                Ok(Action::Status) => {
                    let _ = send_json(&mut stream, &Ok::<_, String>(snapshot()));
                    continue;
                }
                Ok(Action::Stop) => {
                    stop = Some(stream);
                    break;
                }
                Ok(action) => match tx.try_send((action, stream)) {
                    Ok(()) => continue,
                    Err(e) => {
                        (_, stream) = e.into_inner();
                        "Too many pending requests. Try again in a moment.".to_owned()
                    }
                },
                Err(e) => format!("{e:#}"),
            };
            let reply: Reply = Err(error);
            let _ = send_json(&mut stream, &reply);
        }

        // 앞서 접수한 명령을 모두 처리한 후 종료를 요청한다.
        drop(tx);
    });
    stop.map(|stream| StopReply {
        stream,
        requested: execute(Action::Stop),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_does_not_queue_behind_a_blocked_command() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let home = Home::open(Some(tmp.path().join("test")))?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let listener = bind(&token)?;
        crate::config::write_json(&home.0.join("engine.json"), &token)?;
        let (started, waiting) = bounded(1);
        let (release, blocked) = bounded(1);
        let timeout = Duration::from_secs(5);
        let worker = thread::spawn(move || {
            serve(
                listener,
                &AtomicBool::new(false),
                Snapshot::default,
                move |action| {
                    if matches!(action, Action::Requests) {
                        started.send(())?;
                        blocked.recv_timeout(timeout)?;
                    }
                    Ok(serde_json::Value::Null)
                },
            )
            .expect("종료 요청")
            .complete(&Ok(()))
        });
        let h = home.clone();
        let request = thread::spawn(move || h.command(Action::Requests));
        waiting.recv_timeout(timeout)?;
        let reply = home.command(Action::Status)?;
        assert!(reply["states"].is_array());
        assert_eq!(serde_json::to_value(home.snapshot()?)?, reply);
        release.send(())?;
        request.join().unwrap()?;
        home.command(Action::Stop)?;
        worker.join().unwrap();
        Ok(())
    }

    #[test]
    fn stop_cannot_report_success_before_the_final_write_result() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let home = Home::open(Some(tmp.path().join("test")))?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let listener = bind(&token)?;
        crate::config::write_json(&home.0.join("engine.json"), &token)?;
        let (ready, pending) = bounded(1);
        let server = thread::spawn(move || {
            let reply = serve(
                listener,
                &AtomicBool::new(false),
                Snapshot::default,
                |action| {
                    assert!(matches!(action, Action::Stop));
                    Ok(serde_json::Value::Null)
                },
            );
            ready.send(reply).unwrap();
        });
        let request = thread::spawn(move || home.command(Action::Stop));
        let reply = pending
            .recv_timeout(Duration::from_secs(5))?
            .context("missing stop reply")?;
        assert!(!request.is_finished());
        reply.complete(&Err(anyhow::anyhow!("시험 저장 실패")));
        let failure = request.join().unwrap().unwrap_err();
        assert_eq!(failure.to_string(), "시험 저장 실패");
        server.join().unwrap();
        Ok(())
    }
}
