use anyhow::Result;
use std::{path::Path, thread, time::Duration};

pub(super) struct Watcher {
    handle: fsevent_stream::stream::EventStreamHandler,
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
        }
        self.handle.abort();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub(super) fn subscribe(
    root: &Path,
    notify_path: impl Fn(Option<&Path>) + Send + 'static,
) -> Result<Watcher> {
    use fsevent_stream::{ffi::*, flags::StreamFlags as Flags, stream::create_event_stream};
    use futures_util::{StreamExt, future::select};
    // Batch in Pending, not in both the OS and the engine. Reuse the
    // journal API so stopping one stream never purges device-wide history.
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    let (mut events, handle) = create_event_stream(
        [root],
        kFSEventStreamEventIdSinceNow,
        Duration::ZERO,
        kFSEventStreamCreateFlagFileEvents
            | kFSEventStreamCreateFlagWatchRoot
            | kFSEventStreamCreateFlagNoDefer,
    )?;
    let (cancel, stop) = tokio::sync::oneshot::channel();
    let mut watcher = Watcher {
        handle,
        cancel: Some(cancel),
        worker: None,
    };
    watcher.worker = Some(thread::Builder::new().name("folder-events".into()).spawn(
        move || {
            let consume = async move {
                while let Some(batch) = events.next().await {
                    if batch.is_empty() {
                        notify_path(None);
                    }
                    for event in batch {
                        if event.flags.intersects(
                            Flags::MUST_SCAN_SUBDIRS
                                | Flags::USER_DROPPED
                                | Flags::KERNEL_DROPPED
                                | Flags::IDS_WRAPPED
                                | Flags::ROOT_CHANGED
                                | Flags::MOUNT
                                | Flags::UNMOUNT,
                        ) {
                            notify_path(None);
                        } else {
                            notify_path(Some(&event.path));
                        }
                    }
                }
            };
            drop(runtime.block_on(select(Box::pin(consume), stop)));
        },
    )?);
    Ok(watcher)
}
