//! TailSync engine. The CLI and desktop share the same on-disk format and protocol.
mod activity;
pub use activity::Activity;
mod config;
mod engine;
mod history;
mod index;
mod invitation;
mod journal;
pub use invitation::{Link, ShareDecision, ShareRequest};
mod network;
mod paths;
mod power;
mod recovery;
mod transfer;
pub use history::{Change, Comparison};
mod lab;
pub use config::*;
pub use engine::*;
pub use index::{History, Summary};
pub use lab::{Bench, benchmark};
pub use network::{Device, Tailnet, discover, ping, probe};
pub use transfer::{ActiveFile, Stats};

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
