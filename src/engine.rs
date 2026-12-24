use crate::{
    index::{Index, ignored, pool},
    invitation::{self, Control, Offer},
    network::{self, Identity},
    paths::*,
    transfer::{Progress, Shared, access, pull, push, send_json},
    *,
};
use anyhow::{Context, Result, ensure};
use crossbeam_channel::{Receiver, Sender, bounded};
use interprocess::local_socket::{
    GenericFilePath, GenericNamespaced, ListenerOptions, Name, Stream, prelude::*,
};
use notify::{EventKind, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct PeerStatus {
    #[serde(default)]
    pub share: Option<ShareDecision>,
    pub last_sync: i64,
    pub error: Option<String>,
    pub connected: bool,
    pub stats: Stats,
}
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Status {
    pub name: String,
    pub summary: Summary,
    pub error: Option<String>,
    pub watching: bool,
    pub scanning: bool,
    pub replayed: bool,
    pub sent: u64,
    pub received: u64,
    pub active: u64,
    pub transfers: Vec<ActiveFile>,
    pub recent: Vec<Change>,
    pub peers: HashMap<String, PeerStatus>,
}
#[derive(Serialize, Deserialize, Default)]
pub struct Snapshot {
    pub identity: String,
    pub settings: Settings,
    pub network: Tailnet,
    pub error: Option<String>,
    pub states: Vec<Status>,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Action {
    Status,
    Stop,
    Reload,
    Requests,
    AcceptShare {
        id: String,
        fingerprint: String,
        path: Option<std::path::PathBuf>,
        existing: Option<String>,
        mode: Mode,
    },
    DeclineShare {
        id: String,
    },
    ResendShare {
        name: String,
        device: String,
    },
    Scan {
        name: String,
        verify: bool,
    },
    Approve {
        name: String,
        token: String,
    },
    History {
        name: String,
        conflicts: bool,
        offset: u32,
    },
    Compare {
        name: String,
        id: String,
    },
    Restore {
        name: String,
        id: String,
        keep: bool,
    },
}
#[derive(Serialize, Deserialize)]
struct Handshake {
    share: String,
    epoch: String,
    mode: Mode,
}
impl Handshake {
    fn for_folder(f: &Folder) -> Self {
        Self {
            share: digest(&f.name),
            epoch: digest(
                serde_json::to_vec(&(&f.anchor, &f.policy.mode, &f.policy.ignore)).unwrap(),
            ),
            mode: f.policy.mode.clone(),
        }
    }
}
struct SocketGuard<'a> {
    node: &'a Node,
    key: usize,
}
impl Drop for SocketGuard<'_> {
    fn drop(&mut self) {
        self.node.sockets.lock().unwrap().remove(&self.key);
    }
}
struct Node {
    home: Home,
    sockets: Mutex<HashMap<usize, TcpStream>>,
    next_socket: AtomicUsize,
    index: Shared,
    inbound: Mutex<()>,
    progress: Progress,
    stop: Arc<AtomicBool>,
    state: Mutex<Status>,
    folder: Folder,
    wake: Vec<Sender<()>>,
    rescan: Sender<bool>,
}
impl Node {
    fn track(&self, socket: &TcpStream) -> Result<SocketGuard<'_>> {
        let mut sockets = self.sockets.lock().unwrap();
        ensure!(!self.stop.load(Ordering::Acquire), "folder stopped");
        let key = self.next_socket.fetch_add(1, Ordering::Relaxed);
        sockets.insert(key, socket.try_clone()?);
        Ok(SocketGuard { node: self, key })
    }
    fn halt(&self) {
        self.stop.store(true, Ordering::Release);
        self.wake();
        for socket in self.sockets.lock().unwrap().values() {
            let _ = socket.shutdown(std::net::Shutdown::Both);
        }
    }
    fn negotiate(&self, peer: &str, h: &Handshake) -> Result<()> {
        ensure!(
            h.share == digest(&self.folder.name) && h.epoch.len() == 64,
            "share mismatch"
        );
        let mut idx = access(&self.index)?;
        idx.check()?;
        let key = format!("remote.{peer}");
        let tx = idx.db.transaction()?;
        let changed=tx.execute("INSERT INTO meta VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE value<>excluded.value",rusqlite::params![key,h.epoch])?>0;
        if changed {
            tx.execute("DELETE FROM cursors WHERE peer=?", [peer])?;
        }
        tx.commit()?;
        if changed {
            self.wake();
        }
        Ok(())
    }
    fn wake(&self) {
        for w in &self.wake {
            let _ = w.try_send(());
        }
    }
    fn update(&self) -> Result<()> {
        let idx = access(&self.index)?;
        let summary = idx.summary()?;
        if summary.review.is_some() && self.state.lock().unwrap().summary.review.is_none() {
            self.home
                .record("review", Some(&self.folder.anchor), None, None);
        }
        let recent = idx.recent()?;
        let mut state = self.state.lock().unwrap();
        state.summary = summary;
        state.recent = recent;
        Ok(())
    }
    fn status(&self) -> Status {
        let mut status = self.state.lock().unwrap().clone();
        status.sent = self.progress.sent.load(Ordering::Relaxed);
        status.received = self.progress.received.load(Ordering::Relaxed);
        status.active = self.progress.active.load(Ordering::Relaxed);
        status.transfers = self.progress.files();
        status
    }
    fn waiting(&self, id: &str, reply: ShareDecision) {
        let mut state = self.state.lock().unwrap();
        let peer = state.peers.entry(id.into()).or_default();
        peer.error = None;
        peer.connected = false;
        peer.share = Some(reply);
    }
    fn record(&self, id: &str, result: Result<Stats>) {
        let mut state = self.state.lock().unwrap();
        let peer = state.peers.entry(id.into()).or_default();
        peer.share = None;
        match result {
            Err(e) => {
                if peer.error.is_none() {
                    self.home
                        .record("peer-error", Some(&self.folder.anchor), Some(id), None);
                }
                peer.error = Some(format!("{e:#}"));
                peer.connected = false;
            }
            Ok(stats) => {
                if stats.batches > 0 || !peer.connected {
                    self.home.record(
                        if stats.conflicts > 0 {
                            "conflict"
                        } else {
                            "session"
                        },
                        Some(&self.folder.anchor),
                        Some(id),
                        Some(&stats),
                    );
                }
                peer.error = None;
                peer.connected = true;
                peer.last_sync = now();
                peer.stats.add(&stats);
            }
        }
    }
    fn scan(&self, paths: Option<&HashSet<String>>, force: bool) -> Result<()> {
        self.state.lock().unwrap().scanning = true;
        let result = if paths.is_none() && !force {
            crate::journal::reconcile(&mut *access(&self.index)?, false).map(|_| ())
        } else {
            access(&self.index)?.scan(paths, force)
        };
        {
            let mut status = self.state.lock().unwrap();
            status.scanning = false;
            status.error = result.as_ref().err().map(|e| format!("{e:#}"));
        }
        result?;
        self.update()?;
        self.wake();
        Ok(())
    }
    fn ready(&self) -> bool {
        let s = self.state.lock().unwrap();
        !self.stop.load(Ordering::Relaxed)
            && s.error.is_none()
            && !s.scanning
            && s.summary.review.is_none()
    }
}
type Nodes = HashMap<String, Arc<Node>>;
#[derive(Default)]
struct State {
    nodes: Nodes,
    settings: Settings,
    network: Tailnet,
    network_error: Option<String>,
    errors: HashMap<String, String>,
}
struct Runtime {
    identity: Identity,
    home: Home,
    state: RwLock<State>,
    shutdown: AtomicBool,
    reload: Sender<()>,
    pending: AtomicUsize,
}
impl Runtime {
    fn start(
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
            index: Arc::new(Mutex::new(index)),
            inbound: Mutex::new(()),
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
    fn configure(self: &Arc<Self>) -> Result<()> {
        let settings = self.home.settings()?;
        // A withdrawn grant must also disappear from an online recipient's inbox.
        // Offline recipients revalidate the ticket before any acceptance.
        let (previous, net) = {
            let st = self.state.read().unwrap();
            (st.settings.clone(), st.network.clone())
        };
        for old_group in &previous.folders {
            for peer in &old_group.peers {
                if matches!(peer.link, Some(Link::Accepted(_)))
                    || settings.folders.iter().any(|f| {
                        f.name == old_group.name && f.peers.iter().any(|p| p.id == peer.id)
                    })
                {
                    continue;
                }
                if let Ok(ip) = net.peer(&peer.id).and_then(Device::ip) {
                    let offer = Offer::new(old_group, peer, previous.port);
                    let rt = self.clone();
                    let peer = peer.clone();
                    thread::spawn(move || {
                        let _ = invitation::exchange(
                            &rt.identity,
                            SocketAddr::new(ip, peer.port),
                            &peer,
                            Control::Withdraw(offer),
                        );
                    });
                }
            }
        }
        let old = {
            let mut state = self.state.write().unwrap();
            state.settings = settings.clone();
            state.errors.clear();
            // A policy change on one folder must not interrupt unrelated
            // transfers or force a million-file reindex elsewhere.
            let mut retired = HashMap::new();
            state.nodes.retain(|name, node| {
                let keep = !settings.paused
                    && !node.stop.load(Ordering::Relaxed)
                    && settings
                        .folders
                        .iter()
                        .any(|f| f == &node.folder && !f.policy.paused);
                if !keep {
                    retired.insert(name.clone(), node.clone());
                }
                keep
            });
            retired
        };
        for node in old.values() {
            node.halt();
        }
        for node in old.values() {
            drop(access(&node.index)?);
            drop(node.inbound.lock().unwrap());
        }
        if settings.paused {
            return Ok(());
        }
        let mut pools = HashMap::new();
        for folder in settings.folders.into_iter().filter(|f| !f.policy.paused) {
            let name = folder.name.clone();
            if self.state.read().unwrap().nodes.contains_key(&name) {
                continue;
            }
            let workers = folder.policy.profile.workers();
            if let std::collections::hash_map::Entry::Vacant(e) = pools.entry(workers) {
                e.insert(pool(workers)?);
            }
            match self.start(folder, pools[&workers].clone()) {
                Ok(node) => {
                    self.state.write().unwrap().nodes.insert(name, node);
                }
                Err(e) => {
                    self.state
                        .write()
                        .unwrap()
                        .errors
                        .insert(name, format!("{e:#}"));
                }
            }
        }
        Ok(())
    }
    fn sender(&self, node: Arc<Node>, peer: Peer, signal: Receiver<()>) {
        let Ok(id) = peer.fingerprint() else { return };
        let mut retry = false;
        let mut offered = false;
        let mut introduced = false;
        let mut waiting: Option<Instant> = None;
        let mut first = true;
        let mut legacy = false;
        loop {
            if !first {
                let delay = waiting
                    .map(|t| t.saturating_duration_since(Instant::now()))
                    .unwrap_or(Duration::from_secs(if retry { 2 } else { 30 }));
                let _ = signal.recv_timeout(delay);
            }
            first = false;
            if node.stop.load(Ordering::Relaxed) {
                break;
            }
            if waiting.is_some_and(|deadline| Instant::now() < deadline)
                && !node
                    .state
                    .lock()
                    .unwrap()
                    .peers
                    .get(&peer.id)
                    .is_some_and(|p| p.connected)
            {
                continue;
            }
            waiting = None;
            let result = (|| -> Result<Option<Stats>> {
                if !introduced {
                    let (ip, port) = {
                        let state = self.state.read().unwrap();
                        (state.network.peer(&peer.id)?.ip()?, state.settings.port)
                    };
                    let offer = Offer::new(&node.folder, &peer, port);
                    let outcome = invitation::exchange(
                        &self.identity,
                        SocketAddr::new(ip, peer.port),
                        &peer,
                        if matches!(peer.link, Some(Link::Accepted(_))) {
                            Control::Lookup(offer)
                        } else {
                            Control::Invite(offer)
                        },
                    )?;
                    match outcome {
                        ShareDecision::Ready => {
                            introduced = true;
                            legacy = false;
                        }
                        // RC2 peers still use the original, fully pinned data handshake.
                        ShareDecision::Upgrade => {
                            introduced = true;
                            legacy = true;
                        }
                        other => {
                            node.waiting(&peer.id, other);
                            let seconds = match other {
                                ShareDecision::Declined | ShareDecision::KeyChanged => 300,
                                ShareDecision::Pending => 3,
                                _ => 10,
                            };
                            waiting = Some(Instant::now() + Duration::from_secs(seconds));
                            return Ok(None);
                        }
                    }
                }
                if !node.ready() {
                    return Ok(None);
                }
                let (after, rev) = {
                    let g = access(&node.index)?;
                    (g.cursor(&id)?, g.revision()?)
                };
                if offered
                    && !retry
                    && (after >= rev || node.folder.policy.mode == Mode::ReceiveOnly)
                {
                    return Ok(None);
                }
                let addr = self.state.read().unwrap().network.peer(&peer.id)?.ip()?;
                let mut socket = network::connect(SocketAddr::new(addr, peer.port))?;
                let _socket = node.track(&socket)?;
                socket.write_all(network::SYNC)?;
                socket.write_all(blake3::hash(node.folder.name.as_bytes()).as_bytes())?;
                let mut tls = self.identity.client(socket, &hex::decode(&peer.cert)?)?;
                send_json(&mut tls, &Handshake::for_folder(&node.folder))?;
                let remote: Handshake = transfer::read_json(&mut tls)?;
                node.negotiate(&id, &remote)?;
                let stats = if node.folder.policy.mode != Mode::ReceiveOnly {
                    ensure!(remote.mode != Mode::SendOnly, "peer is send only");
                    push(&mut tls, &node.index, &id, &node.progress)?
                } else {
                    Stats::default()
                };
                offered = true;
                tls.conn.send_close_notify();
                let _ = tls.flush();
                node.update()?;
                Ok(Some(stats))
            })();
            retry = result.is_err();
            match result {
                Ok(None) => {}
                Ok(Some(stats)) => node.record(&peer.id, Ok(stats)),
                Err(e) => {
                    introduced = false;
                    if legacy {
                        node.waiting(&peer.id, ShareDecision::Upgrade);
                        legacy = false;
                    } else {
                        node.record(&peer.id, Err(e))
                    }
                }
            }
        }
    }
    fn control(&self, source: &Device, command: Control, cert: &[u8]) -> Result<ShareDecision> {
        let mut changed = false;
        let reply = match command {
            Control::Lookup(offer) => {
                let request = ShareRequest::new(offer, source, cert)?;
                self.state
                    .read()
                    .unwrap()
                    .settings
                    .decision(&request)
                    .unwrap_or(ShareDecision::Stale)
            }
            Control::Invite(offer) => {
                let request = ShareRequest::new(offer, source, cert)?;
                if let Some(decision) = self.state.read().unwrap().settings.decision(&request) {
                    return Ok(decision);
                }
                let result = self.home.enqueue(request)?;
                changed = result == ShareDecision::Pending;
                result
            }
            Control::Verify(offer) => self.home.settings()?.confirm(&source.id, cert, &offer),
            Control::Withdraw(offer) => {
                let request = ShareRequest::new(offer, source, cert)?;
                if self.home.settings()?.request(&request.id).is_ok() {
                    self.home.decline(&request.id)?;
                    changed = true;
                }
                ShareDecision::Stale
            }
        };
        if changed {
            let _ = self.reload.try_send(());
        }
        Ok(reply)
    }
    fn accept(&self, mut socket: TcpStream, addr: IpAddr) -> Result<()> {
        network::configure(&socket)?;
        socket.set_read_timeout(Some(Duration::from_secs(4)))?;
        let remote = {
            let state = self.state.read().unwrap();
            state.network.local_ip()?;
            state
                .network
                .peers
                .iter()
                .flat_map(|p| p.values())
                .find(|d| d.ips.as_ref().is_some_and(|ips| ips.contains(&addr)))
                .context("unknown device")?
                .clone()
        };
        let mut hello = [0; 5];
        socket.read_exact(&mut hello)?;
        if &hello == network::HELLO {
            socket.write_all(&(self.identity.cert.len() as u16).to_be_bytes())?;
            socket.write_all(&self.identity.cert)?;
            return Ok(());
        }
        if &hello == invitation::PREFACE {
            return invitation::receive(&self.identity, socket, |command, cert| {
                self.control(&remote, command, cert)
            });
        }
        let remote = remote.id;
        ensure!(&hello == network::SYNC, "incompatible protocol");
        let mut share = [0; 32];
        socket.read_exact(&mut share)?;
        let node = self
            .state
            .read()
            .unwrap()
            .nodes
            .values()
            .find(|n| blake3::hash(n.folder.name.as_bytes()).as_bytes() == &share)
            .cloned()
            .context("unshared folder")?;
        let peer = node
            .folder
            .peers
            .iter()
            .find(|p| p.id == remote)
            .context("unapproved device")?;
        ensure!(node.ready(), "folder unavailable");
        let _socket = node.track(&socket)?;
        let mut tls = self.identity.server(socket, &hex::decode(&peer.cert)?)?;
        network::configure(&tls.sock)?;
        let h: Handshake = transfer::read_json(&mut tls)?;
        node.negotiate(&peer.fingerprint()?, &h)?;
        send_json(&mut tls, &Handshake::for_folder(&node.folder))?;
        if h.mode == Mode::ReceiveOnly {
            node.record(&remote, Ok(Stats::default()));
            node.wake();
            return Ok(());
        }
        ensure!(node.folder.policy.mode != Mode::SendOnly, "send only");
        let _guard = node
            .inbound
            .try_lock()
            .map_err(|_| anyhow::anyhow!("folder busy"))?;
        let result = pull(&mut tls, &node.index, &peer.fingerprint()?, &node.progress);
        node.record(&remote, result);
        node.update()?;
        node.wake();
        Ok(())
    }
    fn snapshot(&self) -> Snapshot {
        let state = self.state.read().unwrap();
        let states = state
            .settings
            .folders
            .iter()
            .map(|f| {
                state.nodes.get(&f.name).map_or_else(
                    || Status {
                        name: f.name.clone(),
                        error: state.errors.get(&f.name).cloned(),
                        ..Default::default()
                    },
                    |n| n.status(),
                )
            })
            .collect();
        Snapshot {
            identity: self.identity.id(),
            settings: state.settings.clone(),
            network: state.network.clone(),
            error: state.network_error.clone(),
            states,
        }
    }
    fn action(&self, action: Action) -> Result<serde_json::Value> {
        let node = |name: &str| {
            self.state
                .read()
                .unwrap()
                .nodes
                .get(name)
                .cloned()
                .context("share unavailable or paused")
        };
        match action {
            Action::Status => return Ok(serde_json::to_value(self.snapshot())?),
            Action::Requests => return Ok(serde_json::to_value(self.home.settings()?.inbox)?),
            Action::AcceptShare {
                id,
                fingerprint,
                path,
                existing,
                mode,
            } => {
                let req = self.home.settings()?.request(&id)?.clone();
                ensure!(
                    req.fingerprint == fingerprint && req.device.fingerprint()? == fingerprint,
                    "fingerprint mismatch"
                );
                let address = self
                    .state
                    .read()
                    .unwrap()
                    .network
                    .peer(&req.device.id)?
                    .ip()?;
                req.verify(&self.identity, SocketAddr::new(address, req.device.port))?;
                self.home
                    .accept_request(&req, path.as_deref(), existing.as_deref(), mode)?;
                let _ = self.reload.try_send(());
            }
            Action::DeclineShare { id } => {
                self.home.decline(&id)?;
                let _ = self.reload.try_send(());
            }
            Action::ResendShare { name, device } => {
                self.home.resend(&name, &device)?;
                let _ = self.reload.try_send(());
            }
            Action::Stop => {
                self.shutdown.store(true, Ordering::Relaxed);
                let _ = self.reload.try_send(());
            }
            Action::Reload => {
                let _ = self.reload.try_send(());
            }
            Action::Scan { name, verify } => {
                node(&name)?.rescan.try_send(verify)?;
            }
            Action::Compare { name, id } => {
                return Ok(serde_json::to_value(
                    access(&node(&name)?.index)?.compare(&id)?,
                )?);
            }
            Action::History {
                name,
                conflicts,
                offset,
            } => {
                return Ok(serde_json::to_value(
                    access(&node(&name)?.index)?.history(conflicts, offset)?,
                )?);
            }
            Action::Approve { name, token } => {
                let n = node(&name)?;
                access(&n.index)?.approve(&token)?;
                self.home
                    .record("approved", Some(&n.folder.anchor), None, None);
                n.update()?;
                n.wake();
            }
            Action::Restore { name, id, keep } => {
                let n = node(&name)?;
                access(&n.index)?.restore(&id, keep)?;
                self.home.record(
                    if keep { "keep-current" } else { "restored" },
                    Some(&n.folder.anchor),
                    None,
                    None,
                );
                n.update()?;
                n.wake();
            }
        }
        Ok(serde_json::Value::Null)
    }
}
fn watch(node: Arc<Node>, requests: Receiver<bool>, home: Home) {
    let (events, rx) = bounded::<notify::Event>(8192);
    let overflow = Arc::new(AtomicBool::new(false));
    let lost = overflow.clone();
    let watcher =
        notify::recommended_watcher(move |result: notify::Result<notify::Event>| match result {
            Ok(event) if matches!(event.kind, EventKind::Access(_)) => {}
            Ok(event) => {
                if event.need_rescan() || events.try_send(event).is_err() {
                    lost.store(true, Ordering::Relaxed);
                }
            }
            Err(_) => lost.store(true, Ordering::Relaxed),
        })
        .and_then(|mut w| {
            w.watch(&node.folder.root, RecursiveMode::Recursive)?;
            Ok(w)
        });
    node.state.lock().unwrap().watching = watcher.is_ok();
    let filter = node.folder.policy.filter().unwrap();
    let replay = access(&node.index)
        .and_then(|mut index| crate::journal::reconcile(&mut index, watcher.is_ok()));
    let mut full = replay.is_err();
    if let Ok(replayed) = replay {
        let _ = node.update();
        let mut state = node.state.lock().unwrap();
        state.replayed = replayed;
        state.scanning = false;
        drop(state);
        node.wake();
    }
    let mut force = false;
    let mut last = Instant::now();
    let mut prune = Instant::now();
    let mut checkpoint = None;
    let mut dirty = HashSet::new();
    let mut health = Instant::now();
    let mut deadline = Instant::now();
    let mut batch_start = deadline;
    while !node.stop.load(Ordering::Relaxed) {
        if health.elapsed() >= Duration::from_secs(3) {
            health = Instant::now();
            if access(&node.index).and_then(|idx| idx.check()).is_err() {
                full = true;
                deadline = Instant::now();
            }
        }
        if let Ok(verify) = requests.try_recv() {
            full = true;
            force = verify;
            deadline = Instant::now();
        }
        if overflow.swap(false, Ordering::Relaxed)
            || last.elapsed() > Duration::from_secs(if watcher.is_ok() { 3600 } else { 5 })
        {
            full = true;
        }
        if (full || !dirty.is_empty()) && Instant::now() >= deadline {
            let result = node.scan(if full { None } else { Some(&dirty) }, force);
            if full {
                last = Instant::now();
            }
            dirty.clear();
            full = result.is_err();
            force = false;
            if full {
                deadline = Instant::now() + Duration::from_secs(2);
            }
        }
        if prune.elapsed() > Duration::from_secs(3600)
            && node.ready()
            && dirty.is_empty()
            && node.progress.active.load(Ordering::Relaxed) == 0
        {
            if let Err(e) = access(&node.index).and_then(|mut idx| idx.prune()) {
                eprintln!("history cleanup: {e:#}");
            }
            prune = Instant::now();
        }
        if node.ready()
            && checkpoint.is_none_or(|time: Instant| time.elapsed() >= Duration::from_secs(21600))
        {
            checkpoint = Some(Instant::now());
            let recent = home
                .db(&node.folder)
                .with_extension("backup")
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age < Duration::from_secs(21600));
            if !recent && let Err(e) = home.backup(&node.folder.name) {
                eprintln!("index backup failed: {e:#}");
            }
        }
        let wait = if dirty.is_empty() && !full {
            Duration::from_millis(500)
        } else {
            deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(500))
        };
        match rx.recv_timeout(wait) {
            Ok(event) => {
                for path in event.paths {
                    let Some(p) = path
                        .strip_prefix(&node.folder.root)
                        .ok()
                        .and_then(|p| relative(p).ok())
                    else {
                        full = true;
                        continue;
                    };
                    if p.is_empty() || p == MARKER {
                        full = true;
                        continue;
                    }
                    if ignored(&filter, &p) {
                        continue;
                    }
                    let tick = Instant::now();
                    if dirty.is_empty() {
                        batch_start = tick;
                    }
                    let delay = Duration::from_millis(node.folder.policy.effective().delay());
                    // Quiet period for a single writer. Bound the wait when an
                    // unrelated stream of events would otherwise starve the batch.
                    if dirty.len() < 512 {
                        deadline =
                            (tick + delay).min(batch_start + delay.max(Duration::from_secs(2)));
                    } else if dirty.len() == 512 {
                        deadline = deadline.max(tick + Duration::from_millis(750));
                    }
                    if dirty.len() >= 8192 {
                        full = true;
                    } else {
                        dirty.insert(p);
                    }
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => thread::sleep(wait),
            Err(_) => {}
        }
    }
}

fn endpoint(token: &str) -> Result<Name<'static>> {
    let name = format!("tailsync-{token}");
    Ok(if GenericNamespaced::is_supported() {
        name.to_ns_name::<GenericNamespaced>()?
    } else {
        format!("/tmp/{name}.sock").to_fs_name::<GenericFilePath>()?
    })
}
type Reply = std::result::Result<serde_json::Value, String>;
impl Home {
    pub fn command(&self, action: Action) -> Result<serde_json::Value> {
        let token: String = crate::config::read_json(&self.0.join("engine.json"))
            .context("start the TailSync engine first")?;
        let mut stream = Stream::connect(endpoint(&token)?).context("engine offline")?;
        send_json(&mut stream, &action)?;
        let response: Reply = transfer::read_json(&mut stream)?;
        response.map_err(anyhow::Error::msg)
    }
    pub fn reload(&self) {
        let _ = self.command(Action::Reload);
    }
    pub fn run(&self) -> Result<()> {
        self.serve(discover)
    }
    fn serve(&self, status: impl Fn() -> Result<Tailnet>) -> Result<()> {
        let _lock = crate::config::lock(&self.0.join("engine.lock"))?;
        let (reload, rx) = bounded(1);
        let rt = Arc::new(Runtime {
            home: self.clone(),
            identity: Identity::load(self)?,
            state: RwLock::new(State::default()),
            shutdown: AtomicBool::new(false),
            reload,
            pending: AtomicUsize::new(0),
        });
        let token = uuid::Uuid::new_v4().simple().to_string();
        let listener = ListenerOptions::new()
            .name(endpoint(&token)?)
            .create_sync()?;
        rt.configure()?;
        self.record("started", None, None, None);
        write_json(&self.0.join("engine.json"), &token)?;
        let ipc = rt.clone();
        let server = thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let result: Reply = transfer::read_json(&mut stream)
                    .and_then(|action| ipc.action(action))
                    .map_err(|e| format!("{e:#}"));
                let _ = send_json(&mut stream, &result);
                if ipc.shutdown.load(Ordering::Relaxed) {
                    break;
                }
            }
        });
        let mut socket: Option<TcpListener> = None;
        let mut poll = true;
        let mut last = Instant::now();
        while !rt.shutdown.load(Ordering::Relaxed) {
            if poll || last.elapsed() >= Duration::from_secs(3) {
                poll = false;
                last = Instant::now();
                let result = (|| -> Result<()> {
                    let network = status()?;
                    let address = network.local_ip();
                    let mut state = rt.state.write().unwrap();
                    state.network = network;
                    let address = SocketAddr::new(address?, state.settings.port);
                    if socket.as_ref().and_then(|l| l.local_addr().ok()) != Some(address) {
                        let new = TcpListener::bind(address)
                            .with_context(|| format!("cannot bind {address}"))?;
                        new.set_nonblocking(true)?;
                        socket = Some(new);
                        for n in state.nodes.values() {
                            n.wake();
                        }
                    }
                    Ok(())
                })();
                if result.is_err() {
                    let previously_connected = socket.take().is_some();
                    rt.state.write().unwrap().network = Tailnet::default();
                    if previously_connected {
                        for n in rt.state.read().unwrap().nodes.values() {
                            n.halt();
                        }
                        rt.configure()?;
                    }
                }
                rt.state.write().unwrap().network_error = result.err().map(|e| format!("{e:#}"));
            }
            if let Some(listener) = &socket {
                for _ in 0..16 {
                    let Ok((conn, addr)) = listener.accept() else {
                        break;
                    };
                    if rt.pending.load(Ordering::Relaxed) >= 32 {
                        continue;
                    }
                    let r = rt.clone();
                    r.pending.fetch_add(1, Ordering::Relaxed);
                    thread::spawn(move || {
                        if let Err(_error) = r.accept(conn, addr.ip()) {
                            #[cfg(test)]
                            eprintln!("inbound: {_error:#}");
                        }
                        r.pending.fetch_sub(1, Ordering::Relaxed);
                    });
                }
            }
            if rx.recv_timeout(Duration::from_millis(30)).is_ok()
                && !rt.shutdown.load(Ordering::Relaxed)
            {
                rt.configure()?;
                poll = true;
            }
        }
        for node in rt.state.read().unwrap().nodes.values() {
            node.halt();
        }
        for node in rt.state.read().unwrap().nodes.values() {
            drop(access(&node.index)?);
            drop(node.inbound.lock().unwrap());
        }
        let _ = server.join();
        self.record("stopped", None, None, None);
        let _ = std::fs::remove_file(self.0.join("engine.json"));
        Ok(())
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
struct TemporaryIdentity(Home);
#[cfg(all(test, any(windows, target_os = "macos")))]
impl Drop for TemporaryIdentity {
    fn drop(&mut self) {
        if let Ok(key) = keyring::Entry::new(
            "io.tailsync.device",
            &digest(self.0.0.to_string_lossy().as_bytes()),
        ) {
            let _ = key.delete_credential();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, fs};
    fn wait_until(condition: impl Fn() -> bool) -> Result<Duration> {
        let t = Instant::now();
        while !condition() {
            ensure!(
                t.elapsed() < Duration::from_secs(12),
                "timeout waiting for engine"
            );
            thread::sleep(Duration::from_millis(10));
        }
        Ok(t.elapsed())
    }
    fn port() -> Result<u16> {
        Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
    }
    fn device(name: &str) -> Device {
        Device {
            id: name.into(),
            host_name: name.into(),
            online: true,
            ips: Some(vec!["127.0.0.1".parse().unwrap()]),
            ..Default::default()
        }
    }
    fn network(me: &str, peer: &str) -> Tailnet {
        Tailnet {
            backend_state: "Running".into(),
            local: Some(device(me)),
            peers: Some(BTreeMap::from([(peer.into(), device(peer))])),
        }
    }
    #[test]
    fn one_sided_request_decline_resend_and_accept() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let a = Home::open(Some(temp.path().join("a")))?;
        let b = Home::open(Some(temp.path().join("b")))?;
        let ar = temp.path().join("photos");
        let br = temp.path().join("elsewhere");
        fs::create_dir(&ar)?;
        fs::create_dir(&br)?;
        fs::write(ar.join("before.txt"), "sender")?;
        fs::write(br.join("local.txt"), "local")?;
        #[cfg(any(windows, target_os = "macos"))]
        let _test_keys = (TemporaryIdentity(a.clone()), TemporaryIdentity(b.clone()));
        let ai = Identity::load(&a)?;
        let bi = Identity::load(&b)?;
        let bp = port()?;
        let ap = port()?;
        let peer = Peer {
            id: "B".into(),
            name: "Mac".into(),
            cert: hex::encode(&bi.cert),
            port: bp,
            link: None,
        };
        // An existing RC2 folder (no invitation metadata) is sufficient.
        a.register("test", &ar, Policy::default(), Some(peer.clone()))?;
        a.update(|s| {
            s.port = ap;
            Ok(())
        })?;
        b.update(|s| {
            s.port = bp;
            Ok(())
        })?;
        let start = |home: Home, me: &'static str, other: &'static str| {
            thread::spawn(move || home.serve(|| Ok(network(me, other))))
        };
        let t1 = start(a.clone(), "A", "B");
        let t2 = start(b.clone(), "B", "A");
        wait_until(|| b.settings().is_ok_and(|s| s.inbox.len() == 1))?;
        let first = b.settings()?.inbox.remove(0);
        assert_eq!(first.fingerprint, ai.id());
        assert_eq!(first.share, "test");
        assert_eq!(first.device.port, ap);
        ensure!(
            b.settings()?.folders.is_empty() && !br.join(".tailsync").exists(),
            "premature trust"
        );
        ensure!(
            !br.join("before.txt").exists() && !ar.join("local.txt").exists(),
            "premature transfer"
        );
        let status = || {
            a.command(Action::Status).unwrap_or_default()["states"][0]["peers"]["B"]["share"]
                .clone()
        };
        wait_until(|| status() == "pending")?;
        b.command(Action::Stop)?;
        t2.join().unwrap()?;
        let t2 = start(b.clone(), "B", "A");
        wait_until(|| {
            b.command(Action::Requests)
                .is_ok_and(|v| v[0]["id"] == first.id)
        })?;
        let retry = Offer::new(&a.settings()?.folders[0], &peer, ap);
        let addr = SocketAddr::from(([127, 0, 0, 1], bp));
        let send = || invitation::exchange(&ai, addr, &peer, Control::Invite(retry.clone()));
        assert_eq!(send()?, ShareDecision::Pending);
        assert_eq!(b.settings()?.inbox.len(), 1);
        b.command(Action::DeclineShare {
            id: first.id.clone(),
        })?;
        wait_until(|| {
            b.command(Action::Status)
                .is_ok_and(|v| v["settings"]["inbox"] == serde_json::json!([]))
        })?;
        assert_eq!(send()?, ShareDecision::Declined);
        wait_until(|| status() == "declined")?;
        assert!(b.settings()?.inbox.is_empty());
        a.command(Action::ResendShare {
            name: "test".into(),
            device: "B".into(),
        })?;
        wait_until(|| b.settings().is_ok_and(|s| s.inbox.len() == 1))?;
        let second = b.settings()?.inbox.remove(0);
        assert_ne!(first.id, second.id);
        let accept = |id: String, fp: String| {
            b.command(Action::AcceptShare {
                id,
                fingerprint: fp,
                path: Some(br.clone()),
                existing: None,
                mode: Mode::TwoWay,
            })
        };
        assert!(accept(first.id, ai.id()).is_err());
        assert!(accept(second.id.clone(), bi.id()).is_err());
        assert!(!br.join(".tailsync").exists());
        accept(second.id.clone(), ai.id())?;
        assert!(b.settings()?.inbox.is_empty());
        assert!(accept(second.id.clone(), ai.id()).is_err());
        wait_until(|| br.join("before.txt").exists() && ar.join("local.txt").exists())?;
        assert_eq!(fs::read_to_string(br.join("before.txt"))?, "sender");
        assert_eq!(fs::read_to_string(ar.join("local.txt"))?, "local");
        wait_until(|| status().is_null())?;
        b.revoke("test", "A")?;
        b.reload();
        wait_until(|| {
            b.command(Action::Status)
                .is_ok_and(|v| v["settings"]["folders"][0]["peers"] == serde_json::json!([]))
        })?;
        assert!(b.settings()?.dismissed.contains(&second.id));
        assert!(b.settings()?.inbox.is_empty());
        a.command(Action::Stop)?;
        b.command(Action::Stop)?;
        t1.join().unwrap()?;
        t2.join().unwrap()?;
        Ok(())
    }
    #[test]
    fn watcher_tls_ipc_reload_and_pause() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let a = Home::open(Some(root.join("a")))?;
        let b = Home::open(Some(root.join("b")))?;
        let ar = root.join("left");
        let br = root.join("right");
        fs::create_dir(&ar)?;
        fs::create_dir(&br)?;
        #[cfg(any(windows, target_os = "macos"))]
        let _test_keys = (TemporaryIdentity(a.clone()), TemporaryIdentity(b.clone()));
        let ai = Identity::load(&a)?;
        let bi = Identity::load(&b)?;
        let ap = port()?;
        let bp = port()?;
        a.add("share", &ar, Policy::default())?;
        b.add("share", &br, Policy::default())?;
        a.update(|s| {
            s.port = ap;
            s.folders[0].peers.push(Peer {
                link: None,
                id: "B".into(),
                name: "B".into(),
                cert: hex::encode(bi.cert),
                port: bp,
            });
            Ok(())
        })?;
        b.update(|s| {
            s.port = bp;
            s.folders[0].peers.push(Peer {
                link: None,
                id: "A".into(),
                name: "A".into(),
                cert: hex::encode(ai.cert),
                port: ap,
            });
            Ok(())
        })?;
        let left = a.clone();
        let right = b.clone();
        let t1 = thread::spawn(move || left.serve(|| Ok(network("A", "B"))));
        let t2 = thread::spawn(move || right.serve(|| Ok(network("B", "A"))));
        wait_until(|| a.command(Action::Status).is_ok() && b.command(Action::Status).is_ok())?;
        ensure!(a.run().is_err(), "duplicate daemon allowed");
        fs::write(ar.join("first.txt"), "first")?;
        wait_until(|| br.join("first.txt").is_file())?;
        fs::write(br.join("return.txt"), "reverse")?;
        let latency = wait_until(|| ar.join("return.txt").is_file())?;
        println!("watch + TLS + disk: {latency:?}");
        ensure!(latency < Duration::from_secs(1), "excessive return latency");
        a.update(|s| {
            s.paused = true;
            Ok(())
        })?;
        a.reload();
        wait_until(|| a.command(Action::Status).unwrap_or_default()["settings"]["paused"] == true)?;
        fs::write(ar.join("offline"), "later")?;
        thread::sleep(Duration::from_millis(250));
        ensure!(!br.join("offline").exists(), "paused transfer");
        a.update(|s| {
            s.paused = false;
            Ok(())
        })?;
        a.reload();
        wait_until(|| br.join("offline").is_file())?;
        b.update(|s| {
            s.folders[0].policy.ignore.push("temp.bin".into());
            Ok(())
        })?;
        b.reload();
        wait_until(|| {
            b.command(Action::Status).unwrap_or_default()["settings"]["folders"][0]["policy"]["ignore"].as_array().is_some_and(|v|v.len()==4)
        })?;
        fs::write(ar.join("temp.bin"), "filtered")?;
        wait_until(|| {
            a.command(Action::Status).unwrap_or_default()["states"][0]["summary"]["files"] == 4
        })?;
        thread::sleep(Duration::from_millis(200));
        ensure!(!br.join("temp.bin").exists(), "selection rule ignored");
        b.update(|s| {
            s.folders[0].policy.ignore.pop();
            Ok(())
        })?;
        b.reload();
        wait_until(|| br.join("temp.bin").exists())?;
        a.command(Action::Stop)?;
        b.command(Action::Stop)?;
        t1.join().unwrap()?;
        t2.join().unwrap()?;
        Ok(())
    }
    #[test]
    #[ignore = "writes isolated fixture on disk"]
    fn tail_a() -> Result<()> {
        let tmp = tempfile::tempdir_in("target")?;
        let root = tmp.path();
        let a = Home::open(Some(root.join("a")))?;
        let b = Home::open(Some(root.join("b")))?;
        let ar = root.join("left");
        let br = root.join("right");
        fs::create_dir(&ar)?;
        fs::create_dir(&br)?;
        #[cfg(any(windows, target_os = "macos"))]
        let _test_keys = (TemporaryIdentity(a.clone()), TemporaryIdentity(b.clone()));
        let ai = Identity::load(&a)?;
        let bi = Identity::load(&b)?;
        let ap = port()?;
        let bp = port()?;
        a.add("share", &ar, Policy::default())?;
        b.add("share", &br, Policy::default())?;
        a.update(|s| {
            s.port = ap;
            s.folders[0].peers.push(Peer {
                link: None,
                id: "B".into(),
                name: "B".into(),
                cert: hex::encode(bi.cert),
                port: bp,
            });
            Ok(())
        })?;
        b.update(|s| {
            s.port = bp;
            s.folders[0].peers.push(Peer {
                link: None,
                id: "A".into(),
                name: "A".into(),
                cert: hex::encode(ai.cert),
                port: ap,
            });
            Ok(())
        })?;
        let count = std::env::var("TS_FILES")
            .unwrap_or("100000".into())
            .parse::<usize>()?;
        ensure!((1..=100000).contains(&count), "invalid fixture size");
        let path = |i: usize| format!("{:04}/{i:08}.bin", i / 1000);
        let data = |i: usize| {
            let mut buf = [0; 1024];
            blake3::Hasher::new()
                .update(&i.to_le_bytes())
                .finalize_xof()
                .fill(&mut buf);
            buf
        };
        for i in 0..count {
            let file = ar.join(path(i));
            if i % 1000 == 0 {
                fs::create_dir(file.parent().unwrap())?;
            }
            fs::write(file, data(i))?;
        }
        let left = a.clone();
        let right = b.clone();
        let start = Instant::now();
        let t1 = thread::spawn(move || left.serve(|| Ok(network("A", "B"))));
        let t2 = thread::spawn(move || right.serve(|| Ok(network("B", "A"))));
        loop {
            let state = b.command(Action::Status).unwrap_or_default();
            let src = a.command(Action::Status).unwrap_or_default();
            let st = &state["states"][0];
            if st["summary"]["files"] == count
                && st["active"] == 0
                && st["scanning"] == false
                && src["states"][0]["summary"]["pending"] == 0
            {
                break;
            }
            ensure!(
                start.elapsed() < Duration::from_secs(600),
                "replication timeout {st} {}",
                src["states"][0]
            );
            thread::sleep(Duration::from_millis(100));
        }
        let elapsed = start.elapsed();
        for i in 0..count {
            ensure!(fs::read(br.join(path(i)))? == data(i), "content mismatch");
        }
        fs::write(ar.join(path(0)), b"changed")?;
        let edit = wait_until(|| fs::read(br.join(path(0))).is_ok_and(|v| v == b"changed"))?;
        println!("files={count} initial={elapsed:?} edit={edit:?}");
        a.command(Action::Stop)?;
        b.command(Action::Stop)?;
        t1.join().unwrap()?;
        t2.join().unwrap()?;
        Ok(())
    }
}

#[cfg(test)]
mod interop {
    use super::*;
    use std::{env, fs, path::PathBuf};

    fn wait_for(ok: impl Fn() -> bool) -> Result<()> {
        let start = Instant::now();
        while !ok() {
            ensure!(start.elapsed() < Duration::from_secs(40), "partner timeout");
            thread::sleep(Duration::from_millis(25));
        }
        Ok(())
    }

    /// Launch the native test executable for two different platforms with
    /// TS_INTEROP pointing at an empty shared fixture directory. Only test
    /// certificates, chosen loopback ports and barrier files are exchanged here.
    #[test]
    #[ignore = "requires a second platform's test process"]
    fn cross_platform_sessions() -> Result<()> {
        let control = PathBuf::from(env::var_os("TS_INTEROP").context("TS_INTEROP")?);
        let (me, other) = match env::var("TS_SIDE")?.as_str() {
            "left" => ("left", "right"),
            "right" => ("right", "left"),
            _ => anyhow::bail!("TS_SIDE must be left or right"),
        };
        let dir = tempfile::tempdir()?;
        let home = Home::open(Some(dir.path().join("state")))?;
        let root = dir.path().join("docs");
        fs::create_dir(&root)?;
        home.add("Documents", &root, Policy::default())?;
        #[cfg(any(windows, target_os = "macos"))]
        let _test_key = TemporaryIdentity(home.clone());
        let id = Identity::load(&home)?;
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let peer_file = control.join(format!("{other}.json"));
        let local = Peer {
            link: None,
            id: me.into(),
            name: me.into(),
            port,
            cert: hex::encode(id.cert),
        };
        write_json(&control.join(format!("{me}.json")), &local)?;
        wait_for(|| peer_file.is_file())?;
        let peer: Peer = crate::config::read_json(&peer_file)?;
        ensure!(peer.id == other && peer.port != port, "bad partner");
        home.update(|s| {
            s.port = port;
            s.folders[0].peers.push(peer);
            Ok(())
        })?;
        let payload = |name: &str| {
            let mut data = vec![0; 5 << 20];
            blake3::Hasher::new()
                .update(name.as_bytes())
                .finalize_xof()
                .fill(&mut data);
            data
        };
        let mine = root.join(format!("{me}-문서.bin"));
        let theirs = root.join(format!("{other}-문서.bin"));
        fs::write(&mine, payload(me))?;
        let server = home.clone();
        let worker = thread::spawn(move || {
            server.serve(|| {
                let device = |id: &str| Device {
                    id: id.into(),
                    online: true,
                    ips: Some(vec!["127.0.0.1".parse().unwrap()]),
                    ..Default::default()
                };
                Ok(Tailnet {
                    backend_state: "Running".into(),
                    local: Some(device(me)),
                    peers: Some(std::collections::BTreeMap::from([(
                        other.into(),
                        device(other),
                    )])),
                })
            })
        });
        let result = (|| -> Result<()> {
            wait_for(|| theirs.is_file())?;
            ensure!(fs::read(&theirs)? == payload(other), "initial digest");
            fs::write(control.join(format!("{me}.received")), b"")?;
            wait_for(|| control.join(format!("{other}.received")).exists())?;
            let mut edited = payload(me);
            edited.splice(100..200, b"edited".iter().copied());
            fs::write(&mine, edited)?;
            let mut expected = payload(other);
            expected.splice(100..200, b"edited".iter().copied());
            wait_for(|| fs::metadata(&theirs).is_ok_and(|m| m.len() == expected.len() as u64))?;
            ensure!(fs::read(&theirs)? == expected, "delta digest");
            let versions = home.command(Action::History {
                name: "Documents".into(),
                conflicts: false,
                offset: 0,
            })?;
            ensure!(versions[0]["kind"] == "replace", "version missing");
            fs::write(control.join(format!("{me}.done")), b"")?;
            wait_for(|| control.join(format!("{other}.done")).exists())?;
            println!(
                "{me} {} verified transfer, change event, delta and version",
                env::consts::OS
            );
            Ok(())
        })();
        if result.is_err() {
            eprintln!(
                "{:?}",
                home.command(Action::Status).map(|s| s["states"].clone())
            );
        }
        home.command(Action::Stop)?;
        worker.join().unwrap()?;
        result
    }
}

/// Opt-in, two-host smoke test for the actual invitation protocol. A fresh
/// identity, private address book of one peer and random port keep this
/// entirely separate from the user's keychain, engine, grants and files.
#[cfg(test)]
mod invitation_link {
    use super::*;
    use std::{env, fs, path::PathBuf};

    fn accept_one(runtime: &Runtime, listener: &TcpListener, expected: IpAddr) -> Result<()> {
        let start = Instant::now();
        loop {
            ensure!(
                start.elapsed() < Duration::from_secs(75),
                "test connection timeout"
            );
            match listener.accept() {
                Ok((socket, addr)) if addr.ip() == expected => {
                    return runtime.accept(socket, expected);
                }
                Ok(_) => continue,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(15))
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    #[test]
    #[ignore = "two explicitly selected Tailscale hosts and a temporary control directory"]
    fn verify_invite_on_tailnet() -> Result<()> {
        let dir = PathBuf::from(
            env::var_os("TS_INVITE_CONTROL").context("temporary test control directory")?,
        )
        .canonicalize()?;
        let remote = env::var("TS_INVITE_PEER")?;
        let (me, other) = match env::var("TS_INVITE_SIDE")?.as_str() {
            "sender" => ("sender", "receiver"),
            "receiver" => ("receiver", "sender"),
            _ => anyhow::bail!("expected sender or receiver"),
        };
        let local_path = dir.join(format!("{me}.json"));
        let other_path = dir.join(format!("{other}.json"));
        ensure!(!local_path.try_exists()?, "use an unused test directory");
        let mut net = discover()?;
        let own = net
            .local
            .as_ref()
            .context("Tailscale login required")?
            .id
            .clone();
        let ip = net.peer(&remote)?.ip()?;
        net.peers
            .as_mut()
            .unwrap()
            .retain(|_, peer| peer.id == remote);
        let listener = TcpListener::bind(SocketAddr::new(net.local_ip()?, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let identity = Identity::new()?;
        write_json(
            &local_path,
            &Peer {
                id: own,
                name: me.into(),
                port,
                cert: hex::encode(&identity.cert),
                link: None,
            },
        )?;
        let start = Instant::now();
        while !other_path.is_file() {
            ensure!(
                start.elapsed() < Duration::from_secs(120),
                "test setup timeout"
            );
            thread::sleep(Duration::from_millis(80));
        }
        let peer: Peer = crate::config::read_json(&other_path)?;
        ensure!(
            peer.id == remote && peer.port > 1024,
            "unexpected test peer"
        );
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("Empty");
        fs::create_dir(&root)?;
        let home = Home::open(Some(tmp.path().join("state")))?;
        let name = "TailSync isolated check";
        home.update(|s| {
            s.port = port;
            Ok(())
        })?;
        if me == "sender" {
            home.register(name, &root, Policy::default(), Some(peer.clone()))?;
        }
        let rt = Runtime {
            identity,
            state: RwLock::new(State {
                network: net,
                settings: home.settings()?,
                ..Default::default()
            }),
            home,
            shutdown: AtomicBool::new(false),
            pending: AtomicUsize::new(0),
            reload: bounded(1).0,
        };
        if me == "sender" {
            let offer = Offer::new(rt.home.settings()?.folder(name)?, &peer, port);
            let send = || {
                invitation::exchange(
                    &rt.identity,
                    SocketAddr::new(ip, peer.port),
                    &peer,
                    Control::Invite(offer.clone()),
                )
            };
            ensure!(send()? == ShareDecision::Pending, "expected Pending");
            accept_one(&rt, &listener, ip)?;
            let deadline = Instant::now();
            loop {
                if send()? == ShareDecision::Ready {
                    break;
                }
                ensure!(
                    deadline.elapsed() < Duration::from_secs(4),
                    "receiver failed to acknowledge"
                );
                thread::sleep(Duration::from_millis(100));
            }
        } else {
            accept_one(&rt, &listener, ip)?;
            let settings = rt.home.settings()?;
            ensure!(
                settings.folders.is_empty()
                    && settings.inbox.len() == 1
                    && fs::read_dir(&root)?.next().is_none(),
                "unexpected changes before confirmation"
            );
            let req = &settings.inbox[0];
            ensure!(
                req.share == name
                    && req.device.id == peer.id
                    && req.fingerprint == peer.fingerprint()?
                    && req.device.port == peer.port,
                "unexpected sender"
            );
            rt.action(Action::AcceptShare {
                id: req.id.clone(),
                fingerprint: peer.fingerprint()?,
                path: Some(root.clone()),
                existing: None,
                mode: Mode::TwoWay,
            })?;
            let settings = rt.home.settings()?;
            ensure!(
                settings.inbox.is_empty() && settings.folder(name)?.peers[0].cert == peer.cert,
                "permissions mismatch"
            );
            rt.state.write().unwrap().settings = settings;
            accept_one(&rt, &listener, ip)?;
        }
        // Exercise normal watcher + send/receive workers on the granted folder.
        // Pre-create a valid ephemeral checkpoint without entering the OS keychain.
        let rt = Arc::new(rt);
        let f = rt.home.settings()?.folder(name)?.clone();
        let index = Index::open(
            &rt.home,
            f.clone(),
            rt.identity.id(),
            pool(1)?,
            Arc::new(AtomicBool::new(false)),
        )?;
        rt.home.checkpoint(&f, &rt.identity.id())?;
        drop(index);
        rt.configure()?;
        let node = rt.state.read().unwrap().nodes[name].clone();
        let data = |side: &str| {
            let mut bytes = vec![0; 1024 * 1024 + 123];
            blake3::Hasher::new()
                .update(side.as_bytes())
                .finalize_xof()
                .fill(&mut bytes);
            bytes
        };
        let started = Instant::now();
        while !node.ready() {
            ensure!(
                started.elapsed() < Duration::from_secs(12),
                "watcher startup timeout"
            );
            thread::sleep(Duration::from_millis(10));
        }
        fs::write(root.join(format!("{me}-검증.bin")), data(me))?;
        let incoming = root.join(format!("{other}-검증.bin"));
        let mut workers = vec![];
        // Keep serving cursors until both test hosts have verified their copy.
        // The coordinator touches "finish" after seeing "verified" on each side.
        let mut verified = false;
        loop {
            if let Ok((stream, source)) = listener.accept()
                && source.ip() == ip
            {
                let app = rt.clone();
                workers.push(thread::spawn(move || app.accept(stream, ip)));
            }
            let s = node.status();
            if incoming.is_file()
                && s.summary.pending == 0
                && s.summary.files == 2
                && s.active == 0
                && s.sent > 0
                && s.received > 0
                && !verified
            {
                ensure!(fs::read(&incoming)? == data(other), "content mismatch");
                fs::write(dir.join("verified"), b"ok")?;
                verified = true;
            }
            if verified && dir.join("finish").exists() {
                break;
            }
            ensure!(
                started.elapsed() < Duration::from_secs(45),
                "transfer stalled {:?}",
                s.peers
            );
            thread::sleep(Duration::from_millis(10));
        }
        ensure!(fs::read(incoming)? == data(other), "content mismatch");
        node.halt();
        for worker in workers {
            worker.join().unwrap()?;
        }
        println!(
            "{} {me}: 1048699 synthetic bytes sent and received, exact match",
            env::consts::OS
        );
        println!(
            "{} {me}: authenticated request, Pending, reverse verification, Ready",
            env::consts::OS
        );
        Ok(())
    }
}
