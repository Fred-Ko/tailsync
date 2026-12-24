//! 버전 비교, 콘텐츠 선택, 여유 공간과 삭제 승인 검사를 전송 요청 전에 끝낸다.
use super::{Plan, SMALL, Source, Stage};
use crate::{
    Mode,
    index::{Index, Shared, access, get, ignored, matches_disk, stage_name, version_path},
    paths::{inspect, key},
    replica::{Clock, Entry, dominates, merge},
};
use anyhow::{Context, Result, ensure};
use cap_std::fs::Dir;
use rusqlite::{Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};

fn plan(
    old: Option<Entry>,
    mut remote: Entry,
    peer: &str,
    id: &str,
    receive_only: bool,
) -> Result<Option<Plan>> {
    if let Some(e) = old.as_ref().filter(|v| v.live()) {
        remote.path.clone_from(&e.path);
    }
    let empty = Clock::new();
    let clock = old.as_ref().map_or(&empty, |e| &e.clock);
    ensure!(
        remote.clock.get(id).copied().unwrap_or(0) <= clock.get(id).copied().unwrap_or(0),
        "peer claims unknown local revision"
    );
    if dominates(clock, &remote.clock) && !receive_only {
        if clock == &remote.clock {
            ensure!(
                old.as_ref().is_some_and(|e| e.hash == remote.hash),
                "inconsistent vector"
            );
        }
        return Ok(None);
    }
    let concurrent = !dominates(&remote.clock, clock);
    let different = old.as_ref().is_none_or(|e| e.hash != remote.hash);
    let conflict = concurrent && different;
    // Live data outranks a deletion. Equal vectors never depend on wall clocks.
    let replace = different
        && (receive_only || !concurrent || old.as_ref().is_none_or(|e| remote.hash > e.hash));
    let mut result = if replace {
        remote.clone()
    } else {
        old.clone().context("missing local entry")?
    };
    if !receive_only {
        merge(&mut result.clock, clock);
        merge(&mut result.clock, &remote.clock);
    }
    result.source = if concurrent && !receive_only {
        String::new()
    } else {
        peer.into()
    };
    Ok(Some(Plan {
        resume: None,
        remote,
        old,
        result,
        conflict,
        replace,
        stage: None,
        backup: None,
        basis: vec![],
        offset: 0,
    }))
}

fn reusable(db: &Connection, e: &Entry) -> Result<Option<String>> {
    let live: Option<String> = db
        .prepare_cached("SELECT path FROM files WHERE hash=? AND hash!='' AND hash!='dir' LIMIT 1")?
        .query_row([&e.hash], |r| r.get(0))
        .optional()?;
    if live.is_some() {
        return Ok(live);
    }
    let id: Option<String> = db
        .prepare_cached("SELECT id FROM history WHERE hash=? LIMIT 1")?
        .query_row([&e.hash], |r| r.get(0))
        .optional()?;
    id.map(|v| version_path(&v)).transpose()
}

fn choose_source(
    index: &Index,
    stages: &Dir,
    e: &Entry,
    seeds: &mut HashMap<(String, u64), String>,
) -> Result<(Stage, u64)> {
    let name = stage_name(e);
    let checkpoint = inspect(stages, &name)?;
    ensure!(
        checkpoint.as_ref().is_none_or(|m| m.is_file()),
        "invalid stage"
    );
    let offset = checkpoint
        .as_ref()
        .filter(|m| e.size > SMALL && m.len() <= e.size)
        .map_or(0, |m| m.len());
    let additional = e.size - offset;
    let source = if checkpoint.is_some() {
        Source::Peer { checkpoint: true }
    } else if e.size == 0 {
        ensure!(e.hash == crate::digest([]), "invalid empty file digest");
        Source::Buffered(Vec::new())
    } else if let Some(seed) = seeds.get(&(e.hash.clone(), e.size)) {
        Source::Staged(seed.clone())
    } else {
        seeds.insert((e.hash.clone(), e.size), name.clone());
        if let Some(local) = reusable(&index.db, e)?
            && inspect(&index.dir, &local)?.is_some_and(|m| m.is_file() && m.len() == e.size)
        {
            Source::Local(local)
        } else {
            Source::Peer { checkpoint: false }
        }
    };
    Ok((Stage { name, source }, additional))
}

pub(super) fn prepare(
    db: &Shared,
    stages: &Dir,
    entries: Vec<Entry>,
    peer: &str,
) -> Result<Vec<Option<Plan>>> {
    let mut index = access(db)?;
    index.check()?;
    ensure!(index.folder.policy.mode != Mode::SendOnly, "send only");
    ensure!(index.review.is_none(), "pending deletion review");
    let mut paths = HashSet::new();
    let mut plans = Vec::with_capacity(entries.len());
    let mut required = 0u64;
    // Only point to the first fresh file. This bounds the dependency depth to
    // one and prevents a partial checkpoint becoming a source for other files.
    let mut seeds = HashMap::<(String, u64), String>::new();
    for e in entries {
        e.valid()?;
        ensure!(paths.insert(key(&e.path)), "duplicate path");
        if ignored(&index.filter, &e.path) {
            plans.push(None);
            continue;
        }
        let p = plan(
            get(&index.db, &e.path)?,
            e,
            peer,
            &index.id,
            index.folder.policy.mode == Mode::ReceiveOnly,
        )?;
        let Some(mut p) = p else {
            plans.push(None);
            continue;
        };
        if p.remote.file() && (p.replace || p.conflict) {
            let (stage, additional) = choose_source(&index, stages, &p.remote, &mut seeds)?;
            required = required.saturating_add(additional);
            p.stage = Some(stage);
        }
        if p.replace
            && let Some(e) = &p.old
        {
            required = required.saturating_add(e.size);
        }
        if p.conflict {
            required = required.saturating_add(p.remote.size);
        }
        ensure!(
            matches_disk(&index.dir, &p.remote.path, p.old.as_ref(), false)?,
            "local change awaiting scan: {}",
            p.remote.path
        );
        plans.push(Some(p));
    }
    ensure!(
        fs2::available_space(&index.folder.root)?
            .saturating_sub(index.folder.policy.reserve_mib << 20)
            >= required,
        "insufficient free space"
    );
    let deletions: Vec<_> = plans
        .iter()
        .flatten()
        .filter(|plan| plan.replace && !plan.result.live())
        .filter_map(|plan| {
            let previous = plan.old.as_ref().filter(|entry| entry.file())?;
            Some((previous, &plan.remote))
        })
        .collect();
    index.review_incoming(peer, &deletions)?;
    Ok(plans)
}
