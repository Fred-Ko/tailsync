//! 기기 키 저장과 승인된 상대의 TLS 연결을 담당한다.
use crate::{
    Home,
    config::{read_json, serial, write_json},
    digest,
};
use anyhow::{Result, bail, ensure};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    server::WebPkiClientVerifier,
};
use serde::{Deserialize, Serialize};
use std::{net::TcpStream, sync::Arc};

#[derive(Serialize, Deserialize)]
pub(crate) struct Identity {
    pub cert: Vec<u8>,
    #[cfg_attr(any(windows, target_os = "macos"), serde(skip))]
    key: Vec<u8>,
}

// ring keeps the binary deployable on all supported cross targets.
#[allow(deprecated)]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

impl Identity {
    pub fn new() -> Result<Self> {
        let pair = rcgen::generate_simple_self_signed(vec!["tailsync.local".to_string()])?;
        Ok(Self {
            cert: pair.cert.der().to_vec(),
            key: pair.signing_key.serialize_der(),
        })
    }

    pub fn load(home: &Home) -> Result<Self> {
        let _guard = serial(&home.0.join("identity.lock"))?;
        let file = home.0.join("identity.json");
        #[cfg(any(windows, target_os = "macos"))]
        let entry = keyring::Entry::new(
            "io.tailsync.device",
            &digest(home.0.to_string_lossy().as_bytes()),
        )?;
        if !file.try_exists()? {
            ensure!(
                home.settings()?.folders.iter().all(|f| f.peers.is_empty()),
                "missing paired device key"
            );
            let identity = Self::new()?;
            #[cfg(any(windows, target_os = "macos"))]
            entry.set_secret(&identity.key)?;
            write_json(&file, &identity)?;
            return Ok(identity);
        }
        #[allow(unused_mut)]
        let mut identity: Self = read_json(&file)?;
        #[cfg(any(windows, target_os = "macos"))]
        {
            identity.key = entry.get_secret()?;
        }
        Ok(identity)
    }

    pub fn id(&self) -> String {
        digest(&self.cert)
    }

    fn chain(&self) -> Vec<CertificateDer<'static>> {
        vec![self.cert.clone().into()]
    }

    fn private(&self) -> PrivateKeyDer<'static> {
        PrivatePkcs8KeyDer::from(self.key.clone()).into()
    }

    pub fn client(
        &self,
        mut socket: TcpStream,
        peer: &[u8],
    ) -> Result<StreamOwned<ClientConnection, TcpStream>> {
        let config = ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots(peer)?)
            .with_client_auth_cert(self.chain(), self.private())?;
        let mut conn = ClientConnection::new(Arc::new(config), "tailsync.local".try_into()?)?;
        while conn.is_handshaking() {
            conn.complete_io(&mut socket)?;
        }
        pin(conn.peer_certificates(), peer)?;
        Ok(StreamOwned::new(conn, socket))
    }

    pub fn server(
        &self,
        mut socket: TcpStream,
        peer: &[u8],
    ) -> Result<StreamOwned<ServerConnection, TcpStream>> {
        let verifier =
            WebPkiClientVerifier::builder_with_provider(Arc::new(roots(peer)?), provider())
                .build()?;
        let config = ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()?
            .with_client_cert_verifier(verifier)
            .with_single_cert(self.chain(), self.private())?;
        let mut conn = ServerConnection::new(Arc::new(config))?;
        while conn.is_handshaking() {
            conn.complete_io(&mut socket)?;
        }
        pin(conn.peer_certificates(), peer)?;
        Ok(StreamOwned::new(conn, socket))
    }
}

pub(super) fn roots(cert: &[u8]) -> Result<RootCertStore> {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(cert))?;
    Ok(roots)
}

fn pin(chain: Option<&[CertificateDer<'_>]>, peer: &[u8]) -> Result<()> {
    match chain {
        Some([leaf]) if leaf.as_ref() == peer => Ok(()),
        _ => bail!("unapproved certificate"),
    }
}
