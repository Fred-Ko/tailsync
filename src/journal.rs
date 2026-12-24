//! Incremental replay on startup. The live watcher starts before the upper
//! bound is sampled. An old cursor is harmless; a cursor ahead of disk is not.
use crate::index::Index;
use anyhow::Result;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};

#[derive(Serialize, Deserialize, Copy, Clone)]
struct Cursor {
    volume: u64,
    next: u64,
    #[cfg(target_os = "macos")]
    #[serde(default)]
    root_mtime: Option<(i64, i64)>,
}

pub(crate) fn reconcile(index: &mut Index, allow_replay: bool) -> Result<bool> {
    let prev: Option<String> = index
        .db
        .query_row("SELECT value FROM meta WHERE key='checkpoint'", [], |r| {
            r.get(0)
        })
        .optional()?;
    let root = &index.folder.root;
    let next = snapshot(root).ok();
    let replay = if allow_replay {
        prev.and_then(|s| serde_json::from_str::<Cursor>(&s).ok())
            .zip(next)
            .filter(|(p, n)| p.volume == n.volume && p.next <= n.next)
            .and_then(|(p, n)| changes(root, p, n).ok())
    } else {
        None
    };
    index.scan(replay.as_ref(), false)?;
    if let Some(cursor) = next {
        index.db.execute(
            "INSERT OR REPLACE INTO meta VALUES('checkpoint',?)",
            [serde_json::to_string(&cursor)?],
        )?;
    } else {
        index
            .db
            .execute("DELETE FROM meta WHERE key='checkpoint'", [])?;
    }
    Ok(replay.is_some())
}
#[cfg(not(any(windows, target_os = "macos")))]
fn snapshot(_: &Path) -> Result<Cursor> {
    anyhow::bail!("no persistent journal")
}
#[cfg(not(any(windows, target_os = "macos")))]
fn changes(_: &Path, _: Cursor, _: Cursor) -> Result<HashSet<String>> {
    anyhow::bail!("no persistent journal")
}

#[cfg(windows)]
fn volume(root: &Path) -> Result<(usn_journal_rs::volume::Volume, std::path::PathBuf)> {
    use anyhow::{Context, ensure};
    let s = root.to_str().context("non-UTF8 root")?;
    let s = s.strip_prefix(r"\\?\").unwrap_or(s);
    ensure!(s.as_bytes().get(1) == Some(&b':'), "not a local drive");
    Ok((
        usn_journal_rs::volume::Volume::from_drive_letter(
            s.chars().next().context("empty drive path")?,
        )?,
        s.into(),
    ))
}
#[cfg(windows)]
fn snapshot(root: &Path) -> Result<Cursor> {
    let (vol, _) = volume(root)?;
    let data = vol.journal().query()?;
    Ok(Cursor {
        volume: data.journal_id,
        next: data.next_usn.0.try_into()?,
    })
}
#[cfg(windows)]
fn changes(root: &Path, prev: Cursor, end: Cursor) -> Result<HashSet<String>> {
    use anyhow::ensure;
    use usn_journal_rs::{Usn, UsnReason, journal::JournalIterOptions};
    let (vol, path) = volume(root)?;
    let j = vol.journal();
    let data = j.query()?;
    let start = Usn(prev.next.try_into()?);
    ensure!(
        data.journal_id == prev.volume && start.0 >= data.first_usn.0.max(data.lowest_valid_usn.0),
        "journal reset"
    );
    let options = JournalIterOptions::builder()
        .start_usn(start)
        .wait_for_more(false)
        .build()?;
    let resolver = vol.path_resolver_with_cache();
    let mut dirty = HashSet::new();
    for (i, item) in j.try_iter_with_options(options)?.enumerate() {
        ensure!(i < 65536, "journal backlog");
        let entry = item?;
        if entry.usn.0 as u64 >= end.next {
            break;
        }
        ensure!(
            !entry.reason.contains(UsnReason::HARD_LINK_CHANGE),
            "ambiguous hard link"
        );
        let file = resolver.try_resolve_path(&entry)?;
        ensure!(
            file.file_name() == Some(&entry.file_name),
            "unresolved parent"
        );
        if let Ok(rel) = file.strip_prefix(&path) {
            ensure!(
                !rel.as_os_str().is_empty() && dirty.len() < 8192,
                "subtree changed"
            );
            dirty.insert(crate::paths::relative(rel)?);
        }
    }
    ensure!(j.query()?.journal_id == prev.volume, "journal reset");
    Ok(dirty)
}
#[cfg(target_os = "macos")]
fn snapshot(root: &Path) -> Result<Cursor> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: a parameterless system call with no ownership or thread requirements.
    let next = unsafe { fsevent_stream::ffi::FSEventsGetCurrentEventId() };
    let metadata = root.metadata()?;
    Ok(Cursor {
        volume: metadata.dev(),
        next,
        root_mtime: Some((metadata.mtime(), metadata.mtime_nsec())),
    })
}
#[cfg(target_os = "macos")]
fn changes(root: &Path, prev: Cursor, end: Cursor) -> Result<HashSet<String>> {
    use anyhow::{Context, ensure};
    use fsevent_stream::{ffi::*, flags::StreamFlags as Flags, stream::create_event_stream};
    use futures_util::StreamExt;
    use std::time::Duration;
    // A recently paused root can change before its FSEvents records are
    // visible. An empty or stale replay must not hide those additions.
    ensure!(
        prev.root_mtime.is_some() && prev.root_mtime == end.root_mtime,
        "root changed since checkpoint"
    );
    if prev.next == end.next {
        return Ok(HashSet::new());
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    rt.block_on(async {
        let (events, mut handle) = create_event_stream(
            [root],
            prev.next,
            Duration::from_millis(20),
            kFSEventStreamCreateFlagFileEvents
                | kFSEventStreamCreateFlagWatchRoot
                | kFSEventStreamCreateFlagNoDefer,
        )?;
        let result = tokio::time::timeout(Duration::from_secs(3), async {
            let mut events = events.into_flatten();
            let mut dirty = HashSet::new();
            while let Some(event) = events.next().await {
                ensure!(
                    !event.flags.intersects(
                        Flags::MUST_SCAN_SUBDIRS
                            | Flags::USER_DROPPED
                            | Flags::KERNEL_DROPPED
                            | Flags::IDS_WRAPPED
                            | Flags::ROOT_CHANGED
                            | Flags::UNMOUNT
                            | Flags::MOUNT
                    ),
                    "event history lost"
                );
                if event.flags.contains(Flags::HISTORY_DONE) {
                    return Ok(dirty);
                }
                let rel = event.path.strip_prefix(root)?;
                ensure!(
                    !rel.as_os_str().is_empty() && dirty.len() < 8192,
                    "subtree changed"
                );
                dirty.insert(crate::paths::relative(rel)?);
            }
            anyhow::bail!("incomplete history")
        })
        .await;
        handle.abort();
        result.context("event replay timed out")?
    })
}
