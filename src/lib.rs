#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
//! TailSync engine. The CLI and desktop share the same on-disk format and protocol.
mod activity;
mod browser;
mod config;
mod engine;
mod folder_error;
mod history;
mod index;
mod invitation;
mod journal;
mod lab;
mod network;
mod paths;
mod power;
mod recovery;
mod replica;
mod transfer;
mod wire;

pub use activity::Activity;
pub use browser::{BrowseCursor, BrowserEntry, DirectoryPage};
pub use config::{Folder, Home, Mode, PORT, Peer, Policy, Profile, Settings};
pub use engine::{Action, PeerStatus, Snapshot, Status};
pub use folder_error::FolderError;
pub use history::{Change, Comparison};
pub use index::{History, Summary};
pub use invitation::{Link, ShareDecision, ShareRequest};
pub use lab::{Bench, benchmark};
pub use network::{Device, Tailnet, discover, ping, probe};
pub use transfer::{ActiveFile, Stats, TransferReport};

use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn digest(data: impl AsRef<[u8]>) -> String {
    blake3::hash(data.as_ref()).to_hex().to_string()
}
