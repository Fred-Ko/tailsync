//! Pending invitations never grant file access. This control exchange has a
//! distinct preface and never enters the index or file transfer protocol.
use crate::{
    Folder, Home, Mode, Peer, Policy, Settings, digest,
    network::{self, Identity},
    now,
    transfer::send_json,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    time::Duration,
};
use uuid::Uuid;

pub(crate) const PREFACE: &[u8; 5] = b"TS02+";
const MAX_WIRE: usize = 2048;
const MAX_PENDING: usize = 64;
const MAX_FROM_DEVICE: usize = 12;
const MAX_DISMISSED: usize = 512;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    Offered(String),
    Accepted(String),
}
impl Link {
    pub fn new_offer() -> Self {
        Self::Offered(Uuid::new_v4().to_string())
    }
}
#[derive(Serialize, Deserialize, Copy, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ShareDecision {
    Ready,
    Pending,
    Declined,
    Unavailable,
    KeyChanged,
    Stale,
    Full,
    Upgrade,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub(crate) struct Offer {
    pub share: String,
    pub mode: Mode,
    pub port: u16,
    pub ticket: String,
}
impl Offer {
    pub fn new(folder: &Folder, peer: &Peer, port: u16) -> Self {
        // Legacy one-sided RC2 approvals have a stable ticket too. Never send
        // the path or the private volume anchor to another machine.
        let ticket = digest(
            serde_json::to_vec(&(
                &folder.anchor,
                &peer.id,
                &peer.cert,
                &peer.link,
                port,
                &folder.policy.mode,
            ))
            .expect("serializable ticket"),
        );
        Self {
            share: folder.name.clone(),
            mode: folder.policy.mode.clone(),
            port,
            ticket,
        }
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            self.port > 0
                && self.ticket.len() == 64
                && self.ticket.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid request ticket"
        );
        ensure!(
            !self.share.is_empty()
                && self.share.len() <= 128
                && self.share.trim() == self.share
                && !self.share.chars().any(|c| c.is_control()
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
            "invalid share name"
        );
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct ShareRequest {
    pub id: String,
    pub share: String,
    pub mode: Mode,
    pub fingerprint: String,
    pub device: Peer,
    pub received_at: i64,
    ticket: String,
}
impl ShareRequest {
    pub(crate) fn new(offer: Offer, source: &network::Device, cert: &[u8]) -> Result<Self> {
        offer.validate()?;
        let fingerprint = digest(cert);
        let id = digest(serde_json::to_vec(&(&source.id, &fingerprint, &offer))?);
        Ok(Self {
            id,
            share: offer.share,
            mode: offer.mode,
            fingerprint,
            received_at: now(),
            ticket: offer.ticket,
            device: Peer {
                id: source.id.clone(),
                name: source.host_name.clone(),
                port: offer.port,
                cert: hex::encode(cert),
                link: None,
            },
        })
    }
    pub(crate) fn verify(&self, identity: &Identity, addr: SocketAddr) -> Result<()> {
        let offer = Offer {
            share: self.share.clone(),
            mode: self.mode.clone(),
            port: self.device.port,
            ticket: self.ticket.clone(),
        };
        let reply = exchange(identity, addr, &self.device, Control::Verify(offer))?;
        ensure!(
            reply != ShareDecision::Unavailable,
            "sender has paused this share"
        );
        ensure!(
            reply == ShareDecision::Ready,
            "share request is no longer active; ask the sender to resend"
        );
        Ok(())
    }
    pub fn compatible(&self, local: &Mode) -> bool {
        matches!(
            (&self.mode, local),
            (Mode::TwoWay, Mode::TwoWay | Mode::ReceiveOnly)
                | (Mode::SendOnly, Mode::ReceiveOnly)
                | (Mode::ReceiveOnly, Mode::SendOnly | Mode::TwoWay)
        )
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Control {
    Invite(Offer),
    Verify(Offer),
    Withdraw(Offer),
    Lookup(Offer),
}

fn read_control<T: DeserializeOwned>(io: &mut impl Read) -> Result<T> {
    let mut len = [0u8; 4];
    io.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    ensure!((1..=MAX_WIRE).contains(&len), "bad invitation length");
    let mut buf = [0; MAX_WIRE];
    io.read_exact(&mut buf[..len])?;
    Ok(serde_json::from_slice(&buf[..len])?)
}

pub(crate) fn exchange(
    identity: &Identity,
    addr: SocketAddr,
    peer: &Peer,
    msg: Control,
) -> Result<ShareDecision> {
    let mut socket = network::connect(addr)?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    socket.set_write_timeout(Some(Duration::from_secs(5)))?;
    socket.write_all(PREFACE)?;
    let mut ack = [0; 1];
    if let Err(e) = socket.read_exact(&mut ack) {
        if matches!(
            e.kind(),
            std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset
        ) {
            return Ok(ShareDecision::Upgrade);
        }
        return Err(e.into());
    }
    ensure!(ack == *b"+", "unexpected service");
    socket.write_all(&(identity.cert.len() as u16).to_be_bytes())?;
    socket.write_all(&identity.cert)?;
    let mut tls = identity.client(socket, &hex::decode(&peer.cert)?)?;
    send_json(&mut tls, &msg)?;
    read_control(&mut tls)
}

pub(crate) fn receive(
    identity: &Identity,
    mut socket: TcpStream,
    handle: impl FnOnce(Control, &[u8]) -> Result<ShareDecision>,
) -> Result<()> {
    socket.write_all(b"+")?;
    let mut len = [0u8; 2];
    socket.read_exact(&mut len)?;
    let len = u16::from_be_bytes(len) as usize;
    ensure!((64..=4096).contains(&len), "invalid requester certificate");
    let mut cert = vec![0; len];
    socket.read_exact(&mut cert)?;
    ensure!(cert != identity.cert, "self-invitation");
    // The announced key is only a challenge credential, never a file ACL.
    // mTLS must prove possession before we persist or display anything.
    let mut tls = identity.server(socket, &cert)?;
    let control = read_control(&mut tls)?;
    let reply = handle(control, &cert)?;
    send_json(&mut tls, &reply)
}
impl Settings {
    pub(crate) fn decision(&self, req: &ShareRequest) -> Option<ShareDecision> {
        if let Ok(f) = self.folder(&req.share)
            && let Some(p) = f.peers.iter().find(|p| p.id == req.device.id)
        {
            return Some(if p.cert != req.device.cert {
                ShareDecision::KeyChanged
            } else if self.paused || f.policy.paused {
                ShareDecision::Unavailable
            } else {
                ShareDecision::Ready
            });
        }
        if self.dismissed.contains(&req.id) {
            return Some(ShareDecision::Declined);
        }
        if self.inbox.iter().any(|i| i.id == req.id) {
            return Some(ShareDecision::Pending);
        }
        if self
            .folders
            .iter()
            .flat_map(|f| &f.peers)
            .chain(self.inbox.iter().map(|i| &i.device))
            .any(|p| p.id == req.device.id && p.cert != req.device.cert)
        {
            return Some(ShareDecision::KeyChanged);
        }
        None
    }
    pub(crate) fn confirm(&self, remote: &str, cert: &[u8], offer: &Offer) -> ShareDecision {
        if let Ok(folder) = self.folder(&offer.share)
            && let Some(peer) = folder
                .peers
                .iter()
                .find(|p| p.id == remote && p.cert == hex::encode(cert))
            && !matches!(peer.link, Some(Link::Accepted(_)))
            && Offer::new(folder, peer, self.port) == *offer
        {
            if self.paused || folder.policy.paused {
                ShareDecision::Unavailable
            } else {
                ShareDecision::Ready
            }
        } else {
            ShareDecision::Stale
        }
    }
    fn deny(&mut self, id: String) {
        if self.dismissed.contains(&id) {
            return;
        }
        if self.dismissed.len() >= MAX_DISMISSED {
            self.dismissed.remove(0);
        }
        self.dismissed.push(id);
    }
    pub(crate) fn forget(&mut self, p: &Peer) {
        if let Some(Link::Accepted(id)) = &p.link {
            self.deny(id.clone())
        }
    }
    pub(crate) fn request(&self, id: &str) -> Result<&ShareRequest> {
        self.inbox
            .iter()
            .find(|r| r.id == id)
            .context("share request not found")
    }
}
impl Home {
    pub(crate) fn enqueue(&self, req: ShareRequest) -> Result<ShareDecision> {
        let _lock = crate::config::serial(&self.0.join("settings.lock"))?;
        let mut settings = self.settings()?;
        if let Some(decision) = settings.decision(&req) {
            return Ok(decision);
        }
        let same = settings
            .inbox
            .iter()
            .position(|r| r.device.id == req.device.id && r.share == req.share);
        if let Some(index) = same {
            let old = settings.inbox.remove(index);
            settings.deny(old.id);
        } else if settings.inbox.len() >= MAX_PENDING
            || settings
                .inbox
                .iter()
                .filter(|r| r.device.id == req.device.id)
                .count()
                >= MAX_FROM_DEVICE
        {
            return Ok(ShareDecision::Full);
        }
        settings.inbox.push(req);
        crate::config::write_json(&self.0.join("settings.json"), &settings)?;
        self.record("share-request", None, None, None);
        Ok(ShareDecision::Pending)
    }
    pub(crate) fn decline(&self, id: &str) -> Result<()> {
        self.update(|s| {
            s.request(id)?;
            s.inbox.retain(|r| r.id != id);
            s.deny(id.into());
            Ok(())
        })?;
        self.record("share-declined", None, None, None);
        Ok(())
    }
    pub(crate) fn accept_request(
        &self,
        request: &ShareRequest,
        path: Option<&Path>,
        existing: Option<&str>,
        mode: Mode,
    ) -> Result<()> {
        ensure!(request.compatible(&mode), "incompatible folder direction");
        let mut peer = request.device.clone();
        peer.link = Some(Link::Accepted(request.id.clone()));
        self.update(|s| {
            ensure!(s.request(&request.id)? == request, "share request changed");
            ensure!(
                s.decision(request) == Some(ShareDecision::Pending),
                "request no longer pending"
            );
            match (path, existing) {
                (Some(root), None) => self.insert_folder(
                    s,
                    &request.share,
                    root,
                    Policy {
                        mode,
                        ..Policy::default()
                    },
                    Some(peer),
                )?,
                (None, Some(anchor)) => {
                    let f = s.folder_mut(&request.share)?;
                    ensure!(
                        f.anchor == anchor && f.policy.mode == mode,
                        "local folder changed; review again"
                    );
                    crate::index::verify_anchor(
                        &cap_std::fs::Dir::open_ambient_dir(&f.root, cap_std::ambient_authority())?,
                        f,
                    )?;
                    ensure!(!f.peers.iter().any(|p| p.id == peer.id), "already paired");
                    f.peers.push(peer);
                }
                _ => bail!("choose one local destination"),
            }
            s.inbox.retain(|r| r.id != request.id);
            Ok(())
        })?;
        self.record("share-accepted", None, Some(&request.device.id), None);
        Ok(())
    }
}

impl Home {
    pub fn revoke(&self, name: &str, device: &str) -> Result<()> {
        self.update(|s| {
            let peers = &mut s.folder_mut(name)?.peers;
            let index = peers
                .iter()
                .position(|p| p.id == device)
                .context("unknown device")?;
            let p = peers.remove(index);
            s.forget(&p);
            Ok(())
        })
    }
    pub fn resend(&self, name: &str, device: &str) -> Result<()> {
        self.update(|s| {
            let peer = s
                .folder_mut(name)?
                .peers
                .iter_mut()
                .find(|p| p.id == device)
                .context("unknown device")?;
            ensure!(
                !matches!(peer.link, Some(Link::Accepted(_))),
                "receiver cannot resend sender's request"
            );
            peer.link = Some(Link::new_offer());
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Device;
    use std::fs;
    fn sample(name: &str) -> Result<ShareRequest> {
        ShareRequest::new(
            Offer {
                share: name.into(),
                mode: Mode::TwoWay,
                port: 7445,
                ticket: "f".repeat(64),
            },
            &Device {
                id: "nodeA".into(),
                host_name: "fedora".into(),
                ..Default::default()
            },
            b"public test certificate",
        )
    }
    #[test]
    fn existing_folder_requires_matching_anchor_and_direction() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let h = Home::open(Some(tmp.path().join("state")))?;
        let root = tmp.path().join("local");
        fs::create_dir(&root)?;
        let folder = h.add("named share", &root, Policy::default())?;
        let req = sample(&folder.name)?;
        h.enqueue(req.clone())?;
        assert!(
            h.accept_request(&req, None, Some("wrong"), Mode::TwoWay)
                .is_err()
        );
        assert!(
            h.accept_request(&req, Some(&root), None, Mode::TwoWay)
                .is_err()
        );
        assert!(
            h.accept_request(&req, None, Some(&folder.anchor), Mode::ReceiveOnly)
                .is_err()
        );
        assert!(h.settings()?.folders[0].peers.is_empty());
        assert_eq!(h.settings()?.inbox.len(), 1);
        h.accept_request(&req, None, Some(&folder.anchor), Mode::TwoWay)?;
        assert_eq!(h.settings()?.folders[0].peers.len(), 1);
        assert_eq!(h.settings()?.decision(&req), Some(ShareDecision::Ready));
        Ok(())
    }
    #[test]
    fn untrusted_offer_cannot_choose_a_path_or_replace_a_key() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let h = Home::open(Some(tmp.path().join("state")))?;
        for name in ["", " test", "a\nb", "name\u{202e}"] {
            assert!(sample(name).is_err());
        }
        let req = sample("../../outside")?;
        h.enqueue(req.clone())?;
        assert!(!tmp.path().join("outside").exists());
        let mut bad = sample("next")?;
        bad.device.cert = "00".into();
        assert_eq!(h.enqueue(bad)?, ShareDecision::KeyChanged);
        for i in 1..MAX_FROM_DEVICE {
            h.enqueue(sample(&format!("share-{i}"))?)?;
        }
        assert_eq!(h.enqueue(sample("overflow")?)?, ShareDecision::Full);
        assert_eq!(h.settings()?.inbox.len(), MAX_FROM_DEVICE);
        assert!(read_control::<Control>(&mut &u32::MAX.to_be_bytes()[..]).is_err());
        Ok(())
    }
    #[test]
    fn one_way_directions_cannot_be_inverted() -> Result<()> {
        let mut r = sample("test")?;
        r.mode = Mode::SendOnly;
        assert!(r.compatible(&Mode::ReceiveOnly));
        assert!(!r.compatible(&Mode::SendOnly));
        assert!(!r.compatible(&Mode::TwoWay));
        r.mode = Mode::ReceiveOnly;
        assert!(r.compatible(&Mode::SendOnly));
        assert!(!r.compatible(&Mode::ReceiveOnly));
        Ok(())
    }
}
