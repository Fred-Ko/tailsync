use crate::{ActiveFile, Change, Mode, Settings, ShareDecision, Stats, Summary, Tailnet};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct PeerStatus {
    #[serde(default)]
    pub share: Option<ShareDecision>,
    pub last_sync: i64,
    pub error: Option<String>,
    pub connected: bool,
    pub stats: Stats,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Status {
    pub name: String,
    pub summary: Summary,
    pub error: Option<String>,
    pub watching: bool,
    pub scanning: bool,
    pub replayed: bool,
    pub sent: u64,
    pub received: u64,
    #[serde(default)]
    pub completed: u64,
    #[serde(default)]
    pub reused: u64,
    pub active: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queued: Vec<ActiveFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub current_transfers: Vec<crate::TransferReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_transfer: Option<crate::TransferReport>,
    pub transfers: Vec<ActiveFile>,
    pub recent: Vec<Change>,
    pub peers: HashMap<String, PeerStatus>,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Snapshot {
    pub identity: String,
    pub settings: Settings,
    pub network: Tailnet,
    pub error: Option<String>,
    pub states: Vec<Status>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Action {
    Status,
    Stop,
    Reload,
    Requests,
    AcceptShare {
        id: String,
        fingerprint: String,
        path: Option<std::path::PathBuf>,
        existing: Option<String>,
        mode: Mode,
    },
    DeclineShare {
        id: String,
    },
    ResendShare {
        name: String,
        device: String,
    },
    Scan {
        name: String,
        verify: bool,
    },
    Approve {
        name: String,
        token: String,
    },
    History {
        name: String,
        conflicts: bool,
        offset: u32,
    },
    FileHistory {
        name: String,
        path: String,
        offset: u32,
    },
    Compare {
        name: String,
        id: String,
    },
    Restore {
        name: String,
        id: String,
        keep: bool,
    },
}
