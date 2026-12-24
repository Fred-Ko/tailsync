//! 폴더별 작업자의 구성과 교체. 연결, 파일 감시, IPC는 독립적인 수명으로 관리한다.
mod commands;
mod contract;
mod incoming;
mod ipc;
mod node;
mod outgoing;
mod server;
mod watch;

use crate::{
    Device, Home, Link, Settings, Tailnet,
    index::pool,
    invitation::{self, Control, Offer},
    network::Identity,
};
use anyhow::Result;
pub use contract::{Action, PeerStatus, Snapshot, Status};
use node::Node;
use parking_lot::RwLock;
use std::{
    collections::{HashMap, hash_map::Entry},
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
};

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
    reload: mio::Waker,
    pending: AtomicUsize,
}

impl Runtime {
    fn nodes(&self) -> Vec<Arc<Node>> {
        self.state.read().nodes.values().cloned().collect()
    }

    fn stop_nodes(&self) -> Result<()> {
        // 공유 상태 잠금을 놓은 뒤 모든 작업자에게 먼저 종료를 알린다.
        let nodes = self.nodes();
        for node in &nodes {
            node.halt();
        }
        let mut result = Ok(());
        for node in nodes {
            result = result.and(node.wait_for_writes());
        }
        result
    }

    fn configure(self: &Arc<Self>) -> Result<()> {
        let settings = self.home.settings()?;
        self.withdraw_revoked(&settings)?;
        let retired = self.retire_changed(&settings);
        for node in &retired {
            node.halt();
        }
        for node in retired {
            node.wait_for_writes()?;
        }
        if !settings.paused {
            self.start_enabled(settings)?;
        }
        Ok(())
    }

    fn withdraw_revoked(self: &Arc<Self>, settings: &Settings) -> Result<()> {
        // A withdrawn grant must also disappear from an online recipient's inbox.
        // Offline recipients revalidate the ticket before any acceptance.
        let (previous, net) = {
            let st = self.state.read();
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
                    let offer = Offer::new(old_group, peer, previous.port)?;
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
        Ok(())
    }

    fn retire_changed(&self, settings: &Settings) -> Vec<Arc<Node>> {
        let mut state = self.state.write();
        state.settings = settings.clone();
        state.errors.clear();
        // A policy change on one folder must not interrupt unrelated
        // transfers or force a million-file reindex elsewhere.
        let mut retired = Vec::new();
        state.nodes.retain(|_, node| {
            let keep = !settings.paused
                && !node.stop.load(Ordering::Relaxed)
                && settings
                    .folders
                    .iter()
                    .any(|f| f == &node.folder && !f.policy.paused);
            if !keep {
                retired.push(node.clone());
            }
            keep
        });
        retired
    }

    fn start_enabled(self: &Arc<Self>, settings: Settings) -> Result<()> {
        let mut pools = HashMap::new();
        for folder in settings.folders.into_iter().filter(|f| !f.policy.paused) {
            let name = folder.name.clone();
            if self.state.read().nodes.contains_key(&name) {
                continue;
            }
            let workers = folder.policy.profile.workers();
            let pool = match pools.entry(workers) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(pool(workers)?),
            };
            match self.start(folder, pool.clone()) {
                Ok(node) => {
                    self.state.write().nodes.insert(name, node);
                }
                Err(e) => {
                    self.state.write().errors.insert(name, format!("{e:#}"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
use crate::{config::write_json, index::Index, network, wire::send_json, *};

#[cfg(test)]
use anyhow::{Context, ensure};

#[cfg(test)]
use node::Handshake;

#[cfg(test)]
use std::{
    net::{IpAddr, TcpListener},
    time::{Duration, Instant},
};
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
mod interop;

#[cfg(test)]
mod invitation_link;

#[cfg(test)]
mod measurements;

#[cfg(test)]
mod tests;
