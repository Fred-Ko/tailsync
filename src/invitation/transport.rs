//! 초대 메시지에는 파일 전송과 별도의 연결과 크기 제한을 적용한다.
use super::{Offer, ShareDecision, ShareRequest};
use crate::{
    Peer,
    network::{self, Identity},
    wire::send_json,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

pub(crate) const PREFACE: &[u8; 5] = b"TS02+";
const MAX_WIRE: usize = 2048;

impl ShareRequest {
    pub(crate) fn verify(&self, identity: &Identity, addr: SocketAddr) -> Result<()> {
        let offer = Offer {
            share: self.share.clone(),
            mode: self.mode,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invitation_frames_reject_invalid_lengths_before_reading_the_body() {
        for length in [0, MAX_WIRE as u32 + 1, u32::MAX] {
            let header = length.to_be_bytes();
            let result = read_control::<Control>(&mut &header[..]);
            assert!(result.is_err_and(|e| !e.is::<std::io::Error>()));
        }
        let mut truncated = &b"\x00\x00\x00\x03{"[..];
        assert!(read_control::<Control>(&mut truncated).is_err_and(|e| e.is::<std::io::Error>()));
    }
}
