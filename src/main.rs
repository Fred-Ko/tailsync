use anyhow::Result;
use serde_json::{Value, json};
use std::path::PathBuf;
use tailsync::*;
use usage_rs::{Args, Cli, Subcommands};

/// TailSync · private peer-to-peer folder replication over Tailscale
#[derive(Cli)]
#[usage(bin = "tailsync", version = "1.0.0-rc.3")]
struct App {
    /// Persistent state directory (defaults to the current user's app data)
    #[usage(long, env = "TAILSYNC_HOME")]
    home: Option<PathBuf>,
    #[usage(subcommand)]
    command: Command,
}
#[derive(Subcommands)]
enum Command {
    Run(Run),
    Status(Status),
    Requests(Requests),
    Accept(Accept),
    Decline(Decline),
    Resend(Resend),
    Logs(Logs),
    Stop(Stop),
    Devices(Devices),
    Identity(Identity),
    Probe(Probe),
    Ping(Ping),
    Add(Add),
    Remove(Remove),
    Pair(Pair),
    Revoke(Revoke),
    Settings(SettingsArgs),
    Policy(PolicyArgs),
    Pause(Pause),
    Resume(Resume),
    Scan(Scan),
    Approve(Approve),
    History(HistoryArgs),
    Compare(Compare),
    Restore(Restore),
    Bench(BenchArgs),
    Backup(Backup),
    Repair(Repair),
}
/// Make a consistent SQLite snapshot, including outstanding WAL changes
#[derive(Args)]
struct Backup {
    name: String,
}
/// Restore a checked index backup while the engine is stopped; quarantine current state
#[derive(Args)]
struct Repair {
    name: String,
}
/// Start the background engine in the foreground
#[derive(Args)]
struct Run;
/// Read engine, watcher, transfer and review state
#[derive(Args)]
struct Status;
/// Show pending incoming folder invitations
#[derive(Args)]
struct Requests;
/// Accept a verified invitation into a local folder (or explicitly link a registered folder)
#[derive(Args)]
struct Accept {
    id: String,
    fingerprint: String,
    #[usage(long)]
    path: Option<PathBuf>,
    #[usage(long)]
    existing: Option<String>,
    #[usage(long)]
    mode: String,
}
/// Decline one invitation and suppress duplicate requests
#[derive(Args)]
struct Decline {
    id: String,
}
/// Issue a fresh invitation to an already selected device
#[derive(Args)]
struct Resend {
    name: String,
    device: String,
}
/// Read the most recent activity records, newest first
#[derive(Args)]
struct Logs {
    #[usage(long, default = "50")]
    limit: usize,
}
/// Shut down the background engine
#[derive(Args)]
struct Stop;
/// List visible Tailscale devices
#[derive(Args)]
struct Devices;
/// Print this device's certificate fingerprint
#[derive(Args)]
struct Identity;
/// Read a peer fingerprint without granting access
#[derive(Args)]
struct Probe {
    device: String,
    #[usage(long, default = "7445")]
    port: u16,
}
/// Diagnose the Tailscale route to a device
#[derive(Args)]
struct Ping {
    device: String,
}
/// Register an existing, non-overlapping local folder
#[derive(Args)]
struct Add {
    name: String,
    path: PathBuf,
}
/// Stop sharing, keeping files, database and versions for later re-registration
#[derive(Args)]
struct Remove {
    name: String,
}
/// Approve a Tailscale device for one folder after comparing fingerprints
#[derive(Args)]
struct Pair {
    name: String,
    device: String,
    fingerprint: String,
    #[usage(long, default = "7445")]
    port: u16,
}
/// Remove one peer from a folder
#[derive(Args)]
struct Revoke {
    name: String,
    device: String,
}
/// Show config or set the local listener port
#[derive(Args)]
struct SettingsArgs {
    #[usage(long)]
    port: Option<u16>,
}
/// Replace a folder policy with a JSON object (omitted fields reset to defaults)
#[derive(Args)]
struct PolicyArgs {
    name: String,
    json: String,
}
/// Pause all folders or a named folder
#[derive(Args)]
struct Pause {
    name: Option<String>,
}
/// Resume all folders or a named folder
#[derive(Args)]
struct Resume {
    name: Option<String>,
}
/// Request reconciliation, optionally rehash unchanged files
#[derive(Args)]
struct Scan {
    name: String,
    #[usage(long)]
    verify: bool,
}
/// Approve the exact pending deletion set shown in status
#[derive(Args)]
struct Approve {
    name: String,
    token: String,
}
/// Show archived files or unresolved conflicts
#[derive(Args)]
struct HistoryArgs {
    name: String,
    #[usage(long)]
    conflicts: bool,
    #[usage(long, default = "0")]
    offset: u32,
}
/// Inspect a version and current file with text previews up to 32 KiB
#[derive(Args)]
struct Compare {
    name: String,
    id: String,
}
/// Restore an archived file or resolve a conflict keeping current content
#[derive(Args)]
struct Restore {
    name: String,
    id: String,
    #[usage(long)]
    keep: bool,
}
/// Benchmark isolated temporary folders over mutually authenticated loopback TLS
#[derive(Args)]
struct BenchArgs {
    #[usage(long, default = "1000")]
    count: usize,
    #[usage(long, default = "1024")]
    size: u64,
    #[usage(long, default = "1")]
    changed: usize,
    /// Disconnect after this many bytes, then retry
    #[usage(long, default = "0")]
    cut: u64,
    #[usage(long)]
    index_only: bool,
    #[usage(long)]
    directory: Option<PathBuf>,
}
fn main() -> Result<()> {
    let a = App::parse();
    let value = match a.command {
        Command::Bench(b) => json!(benchmark(
            b.directory,
            b.count,
            b.size,
            b.changed,
            b.cut,
            b.index_only
        )?),
        Command::Devices(_) => json!(discover()?),
        Command::Ping(p) => json!(ping(&p.device)?),
        Command::Probe(p) => {
            let peer = probe(&p.device, p.port)?;
            json!({"name":peer.name,"fingerprint":peer.fingerprint()?})
        }
        command => execute(Home::open(a.home)?, command)?,
    };
    if !value.is_null() {
        println!("{}", serde_json::to_string_pretty(&value)?);
    }
    Ok(())
}
fn execute(home: Home, command: Command) -> Result<Value> {
    let action = match command {
        Command::Backup(a) => return Ok(json!(home.backup(&a.name)?)),
        Command::Repair(a) => return Ok(json!(home.repair(&a.name)?)),
        Command::Run(_) => {
            home.run()?;
            return Ok(Value::Null);
        }
        Command::Identity(_) => return Ok(json!(home.fingerprint()?)),
        Command::Logs(a) => return Ok(json!(home.activity(a.limit)?)),
        Command::Status(_) => Action::Status,
        Command::Requests(_) => Action::Requests,
        Command::Accept(a) => Action::AcceptShare {
            id: a.id,
            fingerprint: a.fingerprint,
            path: a.path,
            existing: a.existing,
            mode: serde_json::from_value(json!(a.mode))?,
        },
        Command::Decline(a) => Action::DeclineShare { id: a.id },
        Command::Resend(a) => Action::ResendShare {
            name: a.name,
            device: a.device,
        },
        Command::Stop(_) => Action::Stop,
        Command::Scan(a) => Action::Scan {
            name: a.name,
            verify: a.verify,
        },
        Command::Approve(a) => Action::Approve {
            name: a.name,
            token: a.token,
        },
        Command::Compare(a) => Action::Compare {
            name: a.name,
            id: a.id,
        },
        Command::History(a) => Action::History {
            name: a.name,
            conflicts: a.conflicts,
            offset: a.offset,
        },
        Command::Restore(a) => Action::Restore {
            name: a.name,
            id: a.id,
            keep: a.keep,
        },
        other => {
            match other {
                Command::Add(a) => {
                    home.add(&a.name, &a.path, Policy::default())?;
                }
                Command::Remove(a) => home.detach(&a.name)?,
                Command::Pair(a) => home.pair(&a.name, &a.device, a.port, &a.fingerprint)?,
                Command::Revoke(a) => home.revoke(&a.name, &a.device)?,
                Command::Settings(a) => {
                    if let Some(port) = a.port {
                        home.update(|s| {
                            s.port = port;
                            Ok(())
                        })?;
                    } else {
                        return Ok(json!(home.settings()?));
                    }
                }
                Command::Policy(a) => home.update(|s| {
                    s.folder_mut(&a.name)?.policy = serde_json::from_str(&a.json)?;
                    Ok(())
                })?,
                Command::Pause(a) => pause(&home, a.name, true)?,
                Command::Resume(a) => pause(&home, a.name, false)?,
                _ => unreachable!(),
            }
            home.reload();
            return Ok(json!(home.settings()?));
        }
    };
    home.command(action)
}
fn pause(home: &Home, name: Option<String>, paused: bool) -> Result<()> {
    home.update(|s| {
        if let Some(n) = name {
            s.folder_mut(&n)?.policy.paused = paused;
        } else {
            s.paused = paused;
        }
        Ok(())
    })
}
