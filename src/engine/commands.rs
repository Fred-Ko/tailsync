use super::{Action, Runtime, Snapshot, Status};
use crate::index::access;
use anyhow::{Context, Result, ensure};
use std::{net::SocketAddr, sync::atomic::Ordering};

impl Runtime {
    pub(super) fn snapshot(&self) -> Snapshot {
        let state = self.state.read();
        let states = state
            .settings
            .folders
            .iter()
            .map(|f| {
                state.nodes.get(&f.name).map_or_else(
                    || Status {
                        name: f.name.clone(),
                        error: state.errors.get(&f.name).cloned(),
                        ..Default::default()
                    },
                    |n| n.status(),
                )
            })
            .collect();
        Snapshot {
            identity: self.identity.id(),
            settings: state.settings.clone(),
            network: state.network.clone(),
            error: state.network_error.clone(),
            states,
        }
    }

    pub(super) fn action(&self, action: Action) -> Result<serde_json::Value> {
        let node = |name: &str| {
            self.state
                .read()
                .nodes
                .get(name)
                .cloned()
                .context("share unavailable or paused")
        };
        match action {
            Action::Status => return Ok(serde_json::to_value(self.snapshot())?),
            Action::Requests => return Ok(serde_json::to_value(self.home.settings()?.inbox)?),
            Action::AcceptShare {
                id,
                fingerprint,
                path,
                existing,
                mode,
            } => {
                let req = self.home.settings()?.request(&id)?.clone();
                ensure!(
                    req.fingerprint == fingerprint && req.device.fingerprint()? == fingerprint,
                    "fingerprint mismatch"
                );
                let address = self.state.read().network.peer(&req.device.id)?.ip()?;
                req.verify(&self.identity, SocketAddr::new(address, req.device.port))?;
                self.home
                    .accept_request(&req, path.as_deref(), existing.as_deref(), mode)?;
                self.reload.wake()?;
            }
            Action::DeclineShare { id } => {
                self.home.decline(&id)?;
                self.reload.wake()?;
            }
            Action::ResendShare { name, device } => {
                self.home.resend(&name, &device)?;
                self.reload.wake()?;
            }
            Action::Stop => {
                self.shutdown.store(true, Ordering::Relaxed);
                self.reload.wake()?;
            }
            Action::Reload => {
                self.reload.wake()?;
            }
            Action::Scan { name, verify } => {
                node(&name)?.rescan.try_send(verify)?;
            }
            Action::FileHistory { name, path, offset } => {
                return Ok(serde_json::to_value(
                    access(&node(&name)?.index)?.file_history(&path, offset)?,
                )?);
            }
            Action::Compare { name, id } => {
                return Ok(serde_json::to_value(
                    access(&node(&name)?.index)?.compare(&id)?,
                )?);
            }
            Action::History {
                name,
                conflicts,
                offset,
            } => {
                return Ok(serde_json::to_value(
                    access(&node(&name)?.index)?.history(conflicts, offset)?,
                )?);
            }
            Action::Approve { name, token } => {
                let n = node(&name)?;
                access(&n.index)?.approve(&token)?;
                self.home
                    .record("approved", Some(&n.folder.anchor), None, None);
                n.update()?;
                n.wake();
            }
            Action::Restore { name, id, keep } => {
                let n = node(&name)?;
                access(&n.index)?.restore(&id, keep)?;
                self.home.record(
                    if keep { "keep-current" } else { "restored" },
                    Some(&n.folder.anchor),
                    None,
                    None,
                );
                n.update()?;
                n.wake();
            }
        }
        Ok(serde_json::Value::Null)
    }
}
