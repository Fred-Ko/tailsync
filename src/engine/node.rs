use super::{Runtime, Status, watch::watch};
use crate::{
    Folder, Home, Mode, Profile, ShareDecision, Stats, digest,
    index::{Index, Shared, access},
    now,
    transfer::Progress,
};
use anyhow::{Result, ensure};
use crossbeam_channel::{Sender, bounded};
use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    net::TcpStream,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize)]
pub(super) struct Handshake {
    share: String,
    epoch: String,
    pub(super) mode: Mode,
    // Old peers end the stream after the first empty page.
    #[serde(default)]
    pub(super) reuse_stream: bool,
}

impl Handshake {
    pub(super) fn for_folder(f: &Folder) -> Result<Self> {
        Ok(Self {
            share: digest(&f.name),
            epoch: digest(serde_json::to_vec(&(
                &f.anchor,
                &f.policy.mode,
                &f.policy.ignore,
            ))?),
            mode: f.policy.mode,
            reuse_stream: f.policy.effective() == Profile::Performance,
        })
    }
}

pub(super) struct SocketGuard<'a> {
    node: &'a Node,
    key: usize,
}

impl Drop for SocketGuard<'_> {
    fn drop(&mut self) {
        self.node.sockets.lock().remove(&self.key);
    }
}

pub(super) struct Node {
    home: Home,
    sockets: Mutex<HashMap<usize, TcpStream>>,
    next_socket: AtomicUsize,
    pub(super) index: Shared,
    pub(super) inbound: std::sync::Mutex<()>,
    pub(super) progress: Progress,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) state: Mutex<Status>,
    scanned: Arc<AtomicU64>,
    pub(super) scan_idle: Condvar,
    pub(super) folder: Folder,
    wake: Vec<Sender<()>>,
    pub(super) rescan: Sender<bool>,
}

impl Node {
    pub(super) fn track(&self, socket: &TcpStream) -> Result<SocketGuard<'_>> {
        let mut sockets = self.sockets.lock();
        ensure!(!self.stop.load(Ordering::Acquire), "folder stopped");
        let key = self.next_socket.fetch_add(1, Ordering::Relaxed);
        sockets.insert(key, socket.try_clone()?);
        Ok(SocketGuard { node: self, key })
    }

    pub(super) fn halt(&self) {
        {
            // 조건 검사와 대기 등록 사이에 중지 신호를 놓치지 않는다.
            let _state = self.state.lock();
            self.stop.store(true, Ordering::Release);
        }
        self.scan_idle.notify_all();
        let _ = self.rescan.try_send(false);
        self.wake();
        for socket in self.sockets.lock().values() {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
    }

    pub(super) fn negotiate(&self, peer: &str, h: &Handshake) -> Result<()> {
        ensure!(
            h.share == digest(&self.folder.name) && h.epoch.len() == 64,
            "share mismatch"
        );
        let changed = access(&self.index)?.register_epoch(peer, &h.epoch)?;
        if changed {
            self.wake();
        }
        Ok(())
    }

    pub(super) fn wake(&self) {
        for w in &self.wake {
            let _ = w.try_send(());
        }
    }

    pub(super) fn pending_for(&self, peer: &str) -> Result<bool> {
        let index = access(&self.index)?;
        Ok(index.cursor(peer)? < index.revision()?)
    }

    // Publish committed database counts during long sessions, outside the
    // transfer lock. Never run a query on the UI's status request path.
    pub(super) fn publish_counts(&self) -> impl FnMut() -> Result<()> + '_ {
        let mut last = Instant::now();
        move || {
            if last.elapsed() >= Duration::from_millis(200) {
                self.update()?;
                last = Instant::now();
            }
            Ok(())
        }
    }

    pub(super) fn update(&self) -> Result<()> {
        let review_started = {
            let idx = access(&self.index)?;
            let summary = idx.summary()?;
            let recent = idx.recent()?;
            let mut state = self.state.lock();
            let review_started = summary.review.is_some() && state.summary.review.is_none();
            state.summary = summary;
            state.recent = recent;
            review_started
        };
        if review_started {
            self.home
                .record("review", Some(&self.folder.anchor), None, None);
        }
        Ok(())
    }

    pub(super) fn status(&self) -> Status {
        let mut status = self.state.lock().clone();
        if status.scanning {
            status.summary.scanned = self.scanned.load(Ordering::Relaxed);
        }
        status.sent = self.progress.sent.load(Ordering::Relaxed);
        status.received = self.progress.received.load(Ordering::Relaxed);
        status.current_transfers = self.progress.current();
        status.completed = status
            .current_transfers
            .iter()
            .map(|report| report.completed)
            .sum();
        status.reused = self.progress.reused.load(Ordering::Relaxed);
        status.active = self.progress.active.load(Ordering::Relaxed);
        status.queued = self.progress.queued();
        status.last_transfer = self.progress.last_transfer();
        status.transfers = self.progress.files();
        status
    }

    pub(super) fn connected(&self, id: &str) -> bool {
        self.state.lock().peers.get(id).is_some_and(|p| p.connected)
    }

    pub(super) fn waiting(&self, id: &str, reply: ShareDecision) {
        let mut state = self.state.lock();
        let peer = state.peers.entry(id.into()).or_default();
        peer.error = None;
        peer.connected = false;
        peer.share = Some(reply);
    }

    pub(super) fn record(&self, id: &str, result: Result<Stats>) {
        // Publishing progress must not wait on the activity log's file lock.
        let event = {
            let mut state = self.state.lock();
            let peer = state.peers.entry(id.into()).or_default();
            peer.share = None;
            match &result {
                Err(e) => {
                    let first = peer.error.is_none();
                    peer.error = Some(format!("{e:#}"));
                    peer.connected = false;
                    first.then_some("peer-error")
                }
                Ok(stats) => {
                    let log = stats.batches > 0 || !peer.connected;
                    peer.error = None;
                    peer.connected = true;
                    peer.last_sync = now();
                    peer.stats.add(stats);
                    log.then_some(if stats.conflicts > 0 {
                        "conflict"
                    } else {
                        "session"
                    })
                }
            }
        };
        if let Some(event) = event {
            self.home.record(
                event,
                Some(&self.folder.anchor),
                Some(id),
                result.as_ref().ok(),
            );
        }
    }

    pub(super) fn scan(&self, paths: Option<&HashSet<String>>, force: bool) -> Result<()> {
        self.scanned.store(0, Ordering::Relaxed);
        self.state.lock().scanning = true;
        let result = access(&self.index)
            .and_then(|mut index| {
                if paths.is_none() && !force {
                    crate::journal::reconcile(&mut index, false).map(|_| ())
                } else {
                    index.scan(paths, force)
                }
            })
            .and_then(|()| self.update());
        {
            let mut status = self.state.lock();
            status.scanning = false;
            status.error = result.as_ref().err().map(|e| format!("{e:#}"));
        }
        self.scan_idle.notify_all();
        result?;
        self.wake();
        Ok(())
    }

    // Incoming handshakes often coincide with a short watcher rescan. Wait
    // without holding the status lock instead of resetting the connection.
    pub(super) fn accept_ready(&self) -> bool {
        let mut state = self.state.lock();
        self.scan_idle.wait_while_for(
            &mut state,
            |s| s.scanning && !self.stop.load(Ordering::Relaxed),
            Duration::from_secs(2),
        );
        self.available(&state)
    }

    pub(super) fn ready(&self) -> bool {
        self.available(&self.state.lock())
    }

    pub(super) fn wait_for_writes(&self) -> Result<()> {
        // 인덱스와 수신 작업은 패닉 이후 불완전한 상태로 재사용하지 않는다.
        drop(access(&self.index)?);
        drop(
            self.inbound
                .lock()
                .map_err(|_| anyhow::anyhow!("The receive worker stopped unexpectedly"))?,
        );
        Ok(())
    }

    fn available(&self, s: &Status) -> bool {
        !self.stop.load(Ordering::Relaxed)
            && s.error.is_none()
            && !s.scanning
            && s.summary.review.is_none()
    }
}

impl Runtime {
    pub(super) fn start(
        self: &Arc<Self>,
        folder: Folder,
        workers: Arc<rayon::ThreadPool>,
    ) -> Result<Arc<Node>> {
        let stop = Arc::new(AtomicBool::new(false));
        let mut index = Index::open(
            &self.home,
            folder.clone(),
            self.identity.id(),
            workers,
            stop.clone(),
        )?;
        index.recover()?;
        let (rescan, requests) = bounded(8);
        let (wake, signals): (Vec<_>, Vec<_>) = folder.peers.iter().map(|_| bounded(1)).unzip();
        let node = Arc::new(Node {
            home: self.home.clone(),
            sockets: Mutex::new(HashMap::new()),
            next_socket: AtomicUsize::new(0),
            scanned: index.scanned.clone(),
            scan_idle: Condvar::new(),
            index: Arc::new(std::sync::Mutex::new(index)),
            inbound: std::sync::Mutex::new(()),
            progress: Progress::default(),
            stop,
            state: Mutex::new(Status {
                name: folder.name.clone(),
                scanning: true,
                ..Default::default()
            }),
            folder,
            wake,
            rescan,
        });
        let n = node.clone();
        let home = self.home.clone();
        thread::spawn(move || watch(n, requests, home));
        {
            for (p, signal) in node.folder.peers.iter().cloned().zip(signals) {
                let rt = self.clone();
                let n = node.clone();
                thread::spawn(move || rt.sender(n, p, signal));
            }
        }
        Ok(node)
    }
}
