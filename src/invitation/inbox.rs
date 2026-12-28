//! 요청함의 수량 제한과 승인, 거절, 취소를 동일한 설정 잠금 아래 처리한다.
use super::{Link, Offer, ShareDecision, ShareRequest};
use crate::{Home, Mode, Peer, Policy, Settings};
use anyhow::{Context, Result, bail, ensure};
use std::path::Path;

const MAX_PENDING: usize = 64;
pub(super) const MAX_FROM_DEVICE: usize = 12;
const MAX_DISMISSED: usize = 512;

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

    pub(crate) fn confirm(
        &self,
        remote: &str,
        cert: &[u8],
        offer: &Offer,
    ) -> Result<ShareDecision> {
        Ok(
            if let Ok(folder) = self.folder(&offer.share)
                && let Some(peer) = folder
                    .peers
                    .iter()
                    .find(|p| p.id == remote && p.cert == hex::encode(cert))
                && !matches!(peer.link, Some(Link::Accepted(_)))
                && Offer::new(folder, peer, self.port)? == *offer
            {
                if self.paused || folder.policy.paused {
                    ShareDecision::Unavailable
                } else {
                    ShareDecision::Ready
                }
            } else {
                ShareDecision::Stale
            },
        )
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
