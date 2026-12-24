use super::{Node, Runtime, node::Handshake};
use crate::{
    Link, Mode, Peer, ShareDecision, Stats,
    invitation::{self, Control, Offer},
    network,
    transfer::push,
    wire::send_json,
};
use anyhow::{Result, ensure};
use crossbeam_channel::Receiver;
use std::{
    io::Write,
    net::SocketAddr,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

const RETRY: Duration = Duration::from_secs(2);
const IDLE: Duration = Duration::from_secs(30);
const KEEP_WARM: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Admission {
    Unknown,
    Waiting(Instant),
    Ready,
    Legacy,
}

impl Admission {
    fn from_reply(reply: ShareDecision, now: Instant) -> Self {
        match reply {
            ShareDecision::Ready => Self::Ready,
            ShareDecision::Upgrade => Self::Legacy,
            ShareDecision::Declined | ShareDecision::KeyChanged => {
                Self::Waiting(now + Duration::from_secs(300))
            }
            ShareDecision::Pending => Self::Waiting(now + Duration::from_secs(3)),
            _ => Self::Waiting(now + Duration::from_secs(10)),
        }
    }

    fn delay(self, retry: bool) -> Duration {
        match self {
            Self::Waiting(deadline) => deadline.saturating_duration_since(Instant::now()),
            _ if retry => RETRY,
            _ => IDLE,
        }
    }
}

impl Runtime {
    pub(super) fn sender(&self, node: Arc<Node>, peer: Peer, signal: Receiver<()>) {
        let id = match peer.fingerprint() {
            Ok(id) => id,
            Err(error) => return node.record(&peer.id, Err(error)),
        };
        let mut admission = Admission::Unknown;
        let mut offered = false;
        let mut retry = false;
        while !node.stop.load(Ordering::Relaxed) {
            let waiting = matches!(admission, Admission::Waiting(until) if Instant::now() < until)
                && !node.connected(&peer.id);
            if !waiting {
                let result = self.try_push(
                    &node,
                    &peer,
                    &id,
                    &signal,
                    &mut admission,
                    offered && !retry,
                );
                retry = result.is_err();
                match result {
                    Ok(sent) => offered |= sent,
                    Err(error) => {
                        if admission == Admission::Legacy {
                            node.waiting(&peer.id, ShareDecision::Upgrade);
                        } else {
                            node.record(&peer.id, Err(error));
                        }
                        admission = Admission::Unknown;
                    }
                }
            }
            if !node.stop.load(Ordering::Relaxed) {
                let _ = signal.recv_timeout(admission.delay(retry));
            }
        }
    }

    fn introduce(&self, node: &Node, peer: &Peer) -> Result<ShareDecision> {
        let (ip, port) = {
            let state = self.state.read();
            (state.network.peer(&peer.id)?.ip()?, state.settings.port)
        };
        let offer = Offer::new(&node.folder, peer, port)?;
        let message = if matches!(peer.link, Some(Link::Accepted(_))) {
            Control::Lookup(offer)
        } else {
            Control::Invite(offer)
        };
        invitation::exchange(
            &self.identity,
            SocketAddr::new(ip, peer.port),
            peer,
            message,
        )
    }

    fn try_push(
        &self,
        node: &Node,
        peer: &Peer,
        id: &str,
        signal: &Receiver<()>,
        admission: &mut Admission,
        skip_if_current: bool,
    ) -> Result<bool> {
        if matches!(*admission, Admission::Unknown | Admission::Waiting(_)) {
            let reply = self.introduce(node, peer)?;
            *admission = Admission::from_reply(reply, Instant::now());
            if matches!(admission, Admission::Waiting(_)) {
                node.waiting(&peer.id, reply);
                return Ok(false);
            }
        }
        if !node.ready()
            || (skip_if_current
                && (node.folder.policy.mode == Mode::ReceiveOnly || !node.pending_for(id)?))
        {
            return Ok(false);
        }
        self.replicate(node, peer, id, signal)?;
        Ok(true)
    }

    fn replicate(&self, node: &Node, peer: &Peer, id: &str, signal: &Receiver<()>) -> Result<()> {
        let addr = self.state.read().network.peer(&peer.id)?.ip()?;
        let mut socket = network::connect(SocketAddr::new(addr, peer.port))?;
        let _socket = node.track(&socket)?;
        socket.write_all(network::SYNC)?;
        socket.write_all(blake3::hash(node.folder.name.as_bytes()).as_bytes())?;
        let mut tls = self.identity.client(socket, &hex::decode(&peer.cert)?)?;
        let local = Handshake::for_folder(&node.folder)?;
        send_json(&mut tls, &local)?;
        let remote: Handshake = crate::wire::read_json(&mut tls)?;
        node.negotiate(id, &remote)?;
        if local.mode != Mode::ReceiveOnly {
            ensure!(remote.mode != Mode::SendOnly, "peer is send only");
            loop {
                let stats = push(
                    &mut tls,
                    &node.index,
                    id,
                    &node.progress,
                    node.publish_counts(),
                )?;
                node.update()?;
                node.record(&peer.id, Ok(stats));
                if !local.reuse_stream || !remote.reuse_stream {
                    break;
                }

                // Keep only the pinned socket warm, without holding the
                // index, a progress slot or the receiver's writer lock.
                let more = signal.recv_timeout(KEEP_WARM).is_ok()
                    && node.ready()
                    && node.pending_for(id)?;
                if !more {
                    let _ = send_json(&mut tls, &false);
                    break;
                }
                send_json(&mut tls, &true)?;
            }
        } else {
            node.update()?;
            node.record(&peer.id, Ok(Stats::default()));
        }

        tls.conn.send_close_notify();
        let _ = tls.flush();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_deadlines_and_legacy_negotiation_remain_distinct() {
        let now = Instant::now();
        for (reply, seconds) in [
            (ShareDecision::Pending, 3),
            (ShareDecision::Unavailable, 10),
            (ShareDecision::Declined, 300),
            (ShareDecision::KeyChanged, 300),
        ] {
            assert_eq!(
                Admission::from_reply(reply, now),
                Admission::Waiting(now + Duration::from_secs(seconds))
            );
        }
        assert_eq!(
            Admission::from_reply(ShareDecision::Upgrade, now),
            Admission::Legacy
        );
        assert_eq!(
            Admission::from_reply(ShareDecision::Ready, now),
            Admission::Ready
        );
    }
}
