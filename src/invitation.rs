//! 초대가 대기 중인 동안에는 파일 접근 권한이 없다.
mod inbox;
mod transport;

use crate::{Folder, Mode, Peer, digest, network, now};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
pub(crate) use transport::{Control, PREFACE, exchange, receive};
use uuid::Uuid;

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
    pub fn new(folder: &Folder, peer: &Peer, port: u16) -> Result<Self> {
        // Legacy one-sided RC2 approvals have a stable ticket too. Never send
        // the path or the private volume anchor to another machine.
        let ticket = digest(serde_json::to_vec(&(
            &folder.anchor,
            &peer.id,
            &peer.cert,
            &peer.link,
            port,
            &folder.policy.mode,
        ))?);
        Ok(Self {
            share: folder.name.clone(),
            mode: folder.policy.mode,
            port,
            ticket,
        })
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

    pub fn compatible(&self, local: &Mode) -> bool {
        matches!(
            (&self.mode, local),
            (Mode::TwoWay, Mode::TwoWay | Mode::ReceiveOnly)
                | (Mode::SendOnly, Mode::ReceiveOnly)
                | (Mode::ReceiveOnly, Mode::SendOnly | Mode::TwoWay)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::inbox::MAX_FROM_DEVICE;
    use super::*;
    use crate::{Device, Home, Policy};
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
