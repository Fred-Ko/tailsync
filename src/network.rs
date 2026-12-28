//! Tailscale 상태 조회, 기기 주소 확인과 연결 설정.
mod identity;

use crate::Peer;
use anyhow::{Context, Result, ensure};
pub(crate) use identity::Identity;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{IpAddr, SocketAddr, TcpStream},
    process::Command,
    time::Duration,
};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
pub struct Device {
    #[serde(rename = "ID")]
    pub id: String,
    pub host_name: String,
    #[serde(rename = "DNSName")]
    pub dns_name: String,
    #[serde(rename = "TailscaleIPs")]
    pub ips: Option<Vec<IpAddr>>,
    #[serde(rename = "OS")]
    pub os: String,
    pub online: bool,
    pub cur_addr: String,
    pub relay: String,
    pub last_seen: Option<String>,
}

impl Device {
    pub fn ip(&self) -> Result<IpAddr> {
        self.ips
            .iter()
            .flatten()
            .copied()
            .find(|ip| match ip {
                #[cfg(test)]
                ip if ip.is_loopback() => true,
                IpAddr::V4(v) => u32::from(*v) >> 22 == 0x191,
                IpAddr::V6(v) => v.segments()[0..3] == [0xfd7a, 0x115c, 0xa1e0],
            })
            .context("no Tailscale address")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
pub struct Tailnet {
    pub backend_state: String,
    #[serde(rename = "Self")]
    pub local: Option<Device>,
    #[serde(rename = "Peer")]
    pub peers: Option<BTreeMap<String, Device>>,
}

impl Tailnet {
    pub fn local_ip(&self) -> Result<IpAddr> {
        ensure!(
            self.backend_state == "Running",
            "Tailscale: {}",
            self.backend_state
        );
        self.local
            .as_ref()
            .context("Tailscale login required")?
            .ip()
    }

    pub fn peer(&self, id: &str) -> Result<&Device> {
        self.local_ip()?;
        self.peers
            .as_ref()
            .and_then(|p| p.values().find(|d| d.id == id))
            .context("unknown Tailscale peer")
    }
}

fn cli(args: &[&str]) -> Result<Vec<u8>> {
    #[cfg(windows)]
    let exe = std::env::var_os("ProgramFiles")
        .map(std::path::PathBuf::from)
        .context("ProgramFiles")?
        .join("Tailscale/tailscale.exe");
    #[cfg(not(windows))]
    let exe = [
        "/usr/bin/tailscale",
        "/usr/local/bin/tailscale",
        "/opt/homebrew/bin/tailscale",
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        "tailscale",
    ]
    .into_iter()
    .find(|p| std::path::Path::new(p).is_file())
    .unwrap_or("tailscale");
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd
        .args(args)
        .output()
        .context("install and sign in to Tailscale")?;
    ensure!(
        out.status.success(),
        "Tailscale: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(out.stdout)
}

pub fn discover() -> Result<Tailnet> {
    ensure!(
        std::env::var_os("TAILSYNC_OFFLINE").is_none(),
        "Offline mode"
    );
    Ok(serde_json::from_slice(&cli(&["status", "--json"])?)?)
}

pub fn ping(id: &str) -> Result<String> {
    let ip = discover()?.peer(id)?.ip()?;
    Ok(String::from_utf8(cli(&[
        "ping",
        "--c=2",
        "--timeout=3s",
        &ip.to_string(),
    ])?)?)
}
pub(crate) const HELLO: &[u8; 5] = b"TS01?";
pub(crate) const SYNC: &[u8; 5] = b"TS01!";

pub fn probe(id: &str, port: u16) -> Result<Peer> {
    let net = discover()?;
    let d = net.peer(id)?;
    let mut s = connect(SocketAddr::new(d.ip()?, port))?;
    s.write_all(HELLO)?;
    let mut buf = [0; 2];
    s.read_exact(&mut buf)?;
    let size = u16::from_be_bytes(buf) as usize;
    ensure!((64..=4096).contains(&size), "invalid certificate size");
    let mut cert = vec![0; size];
    s.read_exact(&mut cert)?;
    identity::roots(&cert)?;
    Ok(Peer {
        link: Some(crate::Link::new_offer()),
        id: id.into(),
        name: d.host_name.clone(),
        cert: hex::encode(cert),
        port,
    })
}

pub(crate) fn configure(socket: &TcpStream) -> Result<()> {
    // Winsock inherits non-blocking mode from the listening socket. Session
    // workers use bounded blocking reads during the preface and TLS handshake.
    socket.set_nonblocking(false)?;
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(Duration::from_secs(30)))?;
    socket.set_write_timeout(Some(Duration::from_secs(30)))?;
    Ok(())
}

pub(crate) fn connect(addr: SocketAddr) -> Result<TcpStream> {
    let socket = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    configure(&socket)?;
    Ok(socket)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_tailnet_addresses() {
        for (s, ok) in [
            ("100.63.255.255", false),
            ("100.64.0.1", true),
            ("100.127.255.254", true),
            ("100.128.0.0", false),
            ("10.0.0.2", false),
            ("fd7a:115c:a1e0::33", true),
            ("::", false),
        ] {
            let device = Device {
                ips: Some(vec![s.parse().unwrap()]),
                ..Default::default()
            };
            assert_eq!(device.ip().is_ok(), ok, "{s}");
        }
    }

    #[test]
    fn accepted_socket_waits_for_delayed_preface() -> Result<()> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let mut client = connect(listener.local_addr()?)?;
        let (mut server, _) = listener.accept()?;
        // Reproduce Winsock's inherited mode even on Unix test runners.
        server.set_nonblocking(true)?;
        configure(&server)?;
        std::thread::scope(|scope| -> Result<()> {
            let send = scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(40));
                client.write_all(HELLO)
            });
            let mut hello = [0; 5];
            server.read_exact(&mut hello)?;
            send.join().unwrap()?;
            assert_eq!(&hello, HELLO);
            Ok(())
        })
    }

    #[test]
    fn unpaired_tls_client_cannot_send() -> Result<()> {
        let server = Identity::new()?;
        let real = Identity::new()?;
        let wrong = Identity::new()?;
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let conn = connect(listener.local_addr()?)?;
        let (socket, _) = listener.accept()?;
        configure(&socket)?;
        std::thread::scope(|scope| {
            let handle = scope.spawn(|| server.server(socket, &real.cert));
            let _ = wrong.client(conn, &server.cert);
            assert!(handle.join().unwrap().is_err());
        });
        Ok(())
    }
}
