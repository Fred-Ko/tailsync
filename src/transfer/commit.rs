//! 복구 저널을 먼저 기록하고 파일을 게시한 뒤 인덱스를 확정한다.
use super::{Plan, Stage, stage};
use crate::{
    index::{Index, ack, archive, archive_record, get, journal, matches_disk, put},
    paths::{ensure_parent, inspect, stamp},
    replica::Entry,
};
use anyhow::{Context, Result, ensure};
use cap_std::fs::Dir;
#[cfg(unix)]
use std::collections::HashSet;

pub(super) fn apply(index: &mut Index, stages: &Dir, peer: &str, plans: &mut [Plan]) -> Result<()> {
    index.check()?;
    // A peer already knows the revisions it just sent. Advance its cursor in
    // the same transaction only when there are no older unsent revisions and
    // no local conflict merges. Other peers still need the new revisions.
    let no_echo =
        plans.iter().all(|p| p.result.source == peer) && index.cursor(peer)? == index.revision()?;

    record_intent(index, plans)?;
    publish(&index.dir, stages, plans)?;
    finish(index, plans, peer, no_echo)
}

fn record_intent(index: &mut Index, plans: &[Plan]) -> Result<()> {
    let dir = &index.dir;
    let tx = index.db.transaction()?;
    for p in plans.iter() {
        let path = &p.remote.path;
        let current = get(&tx, path)?;
        ensure!(
            current == p.old && matches_disk(dir, path, current.as_ref(), false)?,
            "destination changed: {path}"
        );
        if p.replace
            && let Some(old) = p.old.as_ref().filter(|e| e.file())
        {
            archive_record(
                &tx,
                old,
                p.backup.as_deref().context("missing rollback version")?,
                if p.conflict {
                    "conflict-edit"
                } else if p.result.live() {
                    "replace"
                } else {
                    "delete"
                },
            )?;
        }
        if p.conflict {
            if !p.replace && p.remote.file() {
                archive(
                    &tx,
                    dir,
                    &p.remote,
                    &p.stage.as_ref().context("missing conflict")?.path(),
                    "conflict-edit",
                )?;
            } else if p.result.file()
                && (!p.remote.live() || p.old.as_ref().is_some_and(|e| !e.live()))
            {
                archive(
                    &tx,
                    dir,
                    &p.result,
                    p.stage.as_ref().map(Stage::path).as_deref().unwrap_or(path),
                    "conflict-delete",
                )?;
            }
        }
        if p.replace {
            journal(&tx, &p.result)?;
        }
    }
    #[cfg(unix)]
    if plans.iter().any(|p| p.backup.is_some() || p.conflict) {
        dir.open(".tailsync/versions")?.sync_all()?;
    }
    tx.commit()?;
    Ok(())
}

fn publish(dir: &Dir, stages: &Dir, plans: &mut [Plan]) -> Result<()> {
    // Directory removals run last and never remove children recursively.
    plans.sort_by_key(|p| {
        if !p.result.live() && p.old.as_ref().is_some_and(Entry::dir) {
            usize::MAX - p.result.path.len()
        } else {
            0
        }
    });
    for p in plans.iter_mut() {
        publish_one(dir, stages, p)?;
    }
    #[cfg(unix)]
    {
        let mut parents = HashSet::new();
        for p in plans.iter().filter(|p| p.replace) {
            let parent = p.result.path.rsplit_once('/').map_or(".", |(dir, _)| dir);
            if parents.insert(parent) && inspect(dir, parent)?.is_some_and(|m| m.is_dir()) {
                dir.open(parent)?.sync_all()?;
            }
        }
    }
    Ok(())
}

fn publish_one(dir: &Dir, stages: &Dir, p: &mut Plan) -> Result<()> {
    let e = &mut p.result;
    if p.replace {
        let path = &e.path;
        ensure!(
            matches_disk(dir, path, p.old.as_ref(), false)?,
            "destination changed before commit: {path}"
        );
        if e.live() {
            ensure_parent(dir, path)?;
            if e.dir() {
                if p.old.as_ref().is_some_and(Entry::file) {
                    dir.remove_file(path)?;
                }
                if inspect(dir, path)?.is_none() {
                    dir.create_dir(path)?;
                }
            } else {
                let stage = &p.stage.as_ref().context("missing staged file")?.name;
                ensure!(
                    inspect(stages, stage)?.is_some_and(|m| m.is_file() && m.len() == e.size),
                    "staging changed"
                );
                if p.old.as_ref().is_some_and(Entry::dir) {
                    dir.remove_dir(path)?;
                }
                if p.old.as_ref().is_none_or(|v| !v.live()) {
                    stage::publish_new(stages, stage, dir, path)?;
                } else {
                    stages.rename(stage, dir, path)?;
                }
                e.mtime = stamp(&dir.metadata(path)?)?;
            }
        } else if let Some(old) = &p.old {
            if old.dir() {
                match dir.remove_dir(path) {
                    Ok(()) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::DirectoryNotEmpty => {}
                    Err(err) => return Err(err.into()),
                }
            } else if old.file() {
                dir.remove_file(path)?;
            }
        }
    } else if let Some(tmp) = &p.stage {
        stages.remove_file(&tmp.name)?;
    }
    Ok(())
}

fn finish(index: &mut Index, plans: &[Plan], peer: &str, no_echo: bool) -> Result<()> {
    let tx = index.db.transaction()?;
    for p in plans.iter() {
        put(&tx, &p.result)?;
        if p.replace {
            tx.prepare_cached("DELETE FROM journal WHERE path=?")?
                .execute([&p.result.path])?;
        }
    }
    if no_echo {
        let end = tx.query_row("SELECT max(rev) FROM files", [], |r| r.get(0))?;
        ack(&tx, peer, end)?;
    }
    if plans.iter().any(|p| p.replace && !p.result.live())
        && (tx.execute("DELETE FROM meta WHERE key='accepted'", [])? != 0
            || !index.folder.policy.review_deletions)
    {
        tx.execute(
            "INSERT OR REPLACE INTO meta SELECT 'delete_floor',coalesce(max(rowid),0) FROM history",
            [],
        )?;
    }
    tx.commit()?;
    Ok(())
}
