use super::{Runtime, node::Handshake};
use crate::{
    Device, Mode, ShareDecision, ShareRequest, Stats,
    invitation::{self, Control},
    network,
    transfer::pull,
    wire::send_json,
};
use anyhow::{Context, Result, ensure};
use std::{
    io::{Read, Write},
    net::{IpAddr, TcpStream},
    sync::atomic::Ordering,
    time::Duration,
};

impl Runtime {
    fn control(&self, source: &Device, command: Control, cert: &[u8]) -> Result<ShareDecision> {
        let mut changed = false;
        let reply = match command {
            Control::Lookup(offer) => {
                let request = ShareRequest::new(offer, source, cert)?;
                self.state
                    .read()
                    .settings
                    .decision(&request)
                    .unwrap_or(ShareDecision::Stale)
            }
            Control::Invite(offer) => {
                let request = ShareRequest::new(offer, source, cert)?;
                if let Some(decision) = self.state.read().settings.decision(&request) {
                    return Ok(decision);
                }
                let result = self.home.enqueue(request)?;
                changed = result == ShareDecision::Pending;
                result
            }
            Control::Verify(offer) => self.home.settings()?.confirm(&source.id, cert, &offer)?,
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
            self.reload.wake()?;
        }
        Ok(reply)
    }

    pub(super) fn accept(&self, mut socket: TcpStream, addr: IpAddr) -> Result<()> {
        network::configure(&socket)?;
        socket.set_read_timeout(Some(Duration::from_secs(4)))?;
        let remote = {
            let state = self.state.read();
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
        ensure!(node.accept_ready(), "folder unavailable");
        let _socket = node.track(&socket)?;
        let mut tls = self.identity.server(socket, &hex::decode(&peer.cert)?)?;
        network::configure(&tls.sock)?;
        let h: Handshake = crate::wire::read_json(&mut tls)?;
        let id = peer.fingerprint()?;
        node.negotiate(&id, &h)?;
        let mut local = Handshake::for_folder(&node.folder)?;
        local.reuse_stream &= h.reuse_stream && self.pending.load(Ordering::Relaxed) < 16;
        send_json(&mut tls, &local)?;
        if h.mode == Mode::ReceiveOnly {
            node.record(&remote, Ok(Stats::default()));
            node.wake();
            return Ok(());
        }
        ensure!(node.folder.policy.mode != Mode::SendOnly, "send only");
        loop {
            let result = {
                let _guard = node
                    .inbound
                    .try_lock()
                    .map_err(|_| anyhow::anyhow!("folder busy"))?;
                pull(
                    &mut tls,
                    &node.index,
                    &id,
                    &node.progress,
                    node.publish_counts(),
                )
            };
            let success = result.is_ok();
            node.record(&remote, result);
            node.update()?;
            node.wake();
            if !success || !local.reuse_stream {
                break;
            }
            tls.sock.set_read_timeout(Some(Duration::from_secs(3)))?;
            if !crate::wire::read_json::<_, bool>(&mut tls)? {
                break;
            }
            ensure!(node.accept_ready(), "folder unavailable");
            network::configure(&tls.sock)?;
        }
        Ok(())
    }
}
