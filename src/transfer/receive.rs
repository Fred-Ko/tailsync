//! 수신 요청과 체크포인트를 준비하고 검증한 본문만 저장 단계로 넘긴다.
use super::{
    BLOCK, GROUP_SYNC_MAX, INLINE_MAX, MAX_BLOCKS, Need, Plan, Progress, Resume, SMALL, Session,
    Source, Stage, Stats,
    chunk::{Body, Header},
    commit::apply,
    plan::prepare,
};
use crate::{
    index::{Shared, access},
    paths::{exclusive_stage, inspect, stamp},
    replica::Entry,
    wire::{disk_work, read_json, send_json},
};
use anyhow::{Context, Result, bail, ensure};
use cap_std::fs::{Dir, OpenOptions};
use fastcdc::v2020::StreamCDC;
use std::{
    borrow::Cow,
    io::{Read, Seek, SeekFrom, Write},
    sync::atomic::Ordering,
};

impl Session<'_> {
    fn request(
        &mut self,
        stages: &Dir,
        p: &mut Plan,
        block_budget: &mut usize,
    ) -> Result<Option<Need>> {
        let Some(stage) = &p.stage else {
            return Ok(None);
        };
        let e = &p.remote;
        let Source::Peer { checkpoint } = stage.source else {
            self.stats.reused += e.size;
            return Ok(None);
        };
        let stage = &stage.name;
        let mut need = Need::default();
        if checkpoint && let Some(m) = inspect(stages, stage)? {
            ensure!(m.is_file(), "invalid stage");
            if m.len() > 0 && m.len() <= e.size && e.size > SMALL {
                p.offset = m.len();
                need.offset = p.offset;
                let mut file =
                    stages.open_with(stage, OpenOptions::new().read(true).append(true))?;
                exclusive_stage(&file)?;
                let modified = stamp(&file.metadata()?)?;
                let mut hasher = blake3::Hasher::new();
                let mut buf = vec![0; BLOCK];
                while hasher.count() < p.offset {
                    self.check()?;
                    let n = file.read(&mut buf)?;
                    ensure!(n > 0, "checkpoint truncated");
                    hasher.update(&buf[..n]);
                }
                ensure!(hasher.count() == p.offset, "checkpoint changed");
                p.resume = Some(Box::new(Resume {
                    file,
                    hasher,
                    modified,
                }));
            } else {
                stages.remove_file(stage)?;
            }
        }
        if e.size >= 4 << 20 && p.offset == 0 && p.old.as_ref().is_some_and(Entry::file) {
            let file = self.dir.open(&e.path)?;
            for chunk in StreamCDC::new(file, 64 << 10, 256 << 10, BLOCK).take(*block_budget) {
                self.check()?;
                let c = chunk?;
                p.basis.push((c.offset, c.length));
                *block_budget -= 1;
                need.blocks
                    .push_str(blake3::hash(&c.data).to_hex().as_str());
            }
        }
        Ok(Some(need))
    }

    fn read_payload<'a>(
        &mut self,
        reader: &mut impl Read,
        buffer: &'a mut [u8],
        size: usize,
    ) -> Result<Cow<'a, [u8]>> {
        let mut received = 0;
        while received < buffer.len() {
            self.check()?;
            let bytes = match reader.read(&mut buffer[received..]) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                other => other?,
            };
            ensure!(bytes > 0, "incomplete payload");
            self.progress
                .received
                .fetch_add(bytes as u64, Ordering::Relaxed);
            self.advance_slice(received, bytes, size, buffer.len());
            received += bytes;
        }
        self.stats.payload += buffer.len() as u64;
        if buffer.len() == size {
            return Ok(Cow::Borrowed(buffer));
        }
        let data = zstd::bulk::decompress(buffer, size)?;
        ensure!(data.len() == size, "invalid decompressed length");
        Ok(Cow::Owned(data))
    }

    fn receive_file(
        &mut self,
        stages: &Dir,
        r: &mut impl Read,
        p: &mut Plan,
        buffer: &mut [u8],
    ) -> Result<()> {
        let target = p.stage.as_mut().context("no stage")?;
        let stage = &target.name;
        let mut inline = Vec::new();
        self.track(&p.remote, p.offset, false);
        let (mut hasher, mut f) = if let Some(resume) = p.resume.take() {
            let metadata = resume.file.metadata()?;
            ensure!(
                metadata.len() == p.offset && stamp(&metadata)? == resume.modified,
                "checkpoint changed before data"
            );
            exclusive_stage(&resume.file)?;
            (resume.hasher, Some(resume.file))
        } else if p.remote.size <= INLINE_MAX {
            inline.reserve_exact(p.remote.size as usize);
            (blake3::Hasher::new(), None)
        } else {
            (
                blake3::Hasher::new(),
                Some(stages.open_with(stage, OpenOptions::new().create_new(true).write(true))?),
            )
        };
        self.stats.resumed += p.offset;
        let mut basis = if !p.basis.is_empty() {
            Some(self.dir.open(&p.remote.path)?)
        } else {
            None
        };
        let mut left = p.remote.size - p.offset;
        while left > 0 {
            self.check()?;
            let Header { size, body, digest } = Header::read(r, left)?;
            let data = match body {
                Body::Basis(index) => {
                    let &(offset, length) =
                        p.basis.get(index).context("invalid chunk reference")?;
                    ensure!(length == size, "basis size mismatch");
                    let source = basis.as_mut().context("missing basis")?;
                    source.seek(SeekFrom::Start(offset))?;
                    source.read_exact(&mut buffer[..size])?;
                    Cow::Borrowed(&buffer[..size])
                }
                Body::Payload(n) => self.read_payload(r, &mut buffer[..n], size)?,
            };
            ensure!(
                blake3::hash(&data).as_bytes() == &digest,
                "chunk verification failed"
            );
            hasher.update(&data);
            match &mut f {
                Some(file) => file.write_all(&data)?,
                None => inline.extend_from_slice(&data),
            }
            if matches!(body, Body::Basis(_)) {
                self.stats.reused += size as u64;
                self.advance(size);
            }
            left -= size as u64;
        }
        if hasher.finalize().to_hex().as_str() != p.remote.hash {
            if let Some(file) = f {
                drop(file);
                stages.remove_file(stage)?;
            }
            bail!("file verification failed")
        }
        match f {
            Some(file) if p.remote.size > GROUP_SYNC_MAX => file.sync_all()?,
            Some(_) => {}
            None => target.source = Source::Buffered(inline),
        }
        self.stats.files += 1;
        self.stats.logical += p.remote.size;
        Ok(())
    }
}

pub(crate) fn pull(
    io: &mut (impl Read + Write),
    db: &Shared,
    peer: &str,
    progress: &Progress,
    mut on_commit: impl FnMut() -> Result<()>,
) -> Result<Stats> {
    let mut s = Session::new(db, progress, peer, false)?;
    ensure!(
        inspect(&s.dir, ".tailsync/stage")?.is_some_and(|m| m.is_dir()),
        "invalid stage directory"
    );
    let stages = s.dir.open_dir(".tailsync/stage")?;
    let hashers = access(db)?.pool.clone();
    let mut buffer = vec![0; BLOCK];
    loop {
        s.check()?;
        let entries: Vec<Entry> = read_json(io)?;
        ensure!(entries.len() <= 256, "page too large");
        if entries.is_empty() {
            break;
        }
        let count = entries.len();
        let prepared = prepare(db, &stages, entries, peer)?;
        let slow = prepared.iter().flatten().fold(0u64, |size, p| {
            size.saturating_add(p.remote.size)
                .saturating_add(p.old.as_ref().map_or(0, |e| e.size))
        }) >= 64 << 20;
        let (mut plans, needs) = disk_work(io, slow, || {
            let mut block_budget = MAX_BLOCKS;
            let mut plans = vec![];
            let mut needs = vec![];
            for item in prepared {
                if let Some(mut p) = item {
                    let n = s.request(&stages, &mut p, &mut block_budget)?;
                    if p.replace && p.old.as_ref().is_some_and(Entry::file) {
                        p.backup = Some(uuid::Uuid::new_v4().to_string());
                    }
                    if p.conflict {
                        s.stats.conflicts += 1;
                    }
                    plans.push(p);
                    needs.push(n);
                } else {
                    needs.push(None);
                }
            }
            Ok((plans, needs))
        })?;
        s.queue(
            plans
                .iter()
                .filter(|p| {
                    matches!(
                        p.stage.as_ref().map(|s| &s.source),
                        Some(Source::Peer { .. })
                    )
                })
                .map(|p| &p.remote),
        );
        send_json(io, &needs)?;
        for p in &mut plans {
            if matches!(
                &p.stage,
                Some(Stage {
                    source: Source::Peer { .. },
                    ..
                })
            ) {
                s.receive_file(&stages, io, p, &mut buffer)?;
            }
        }
        disk_work(io, slow, || {
            if !plans.is_empty() {
                s.flush(&stages, &plans, &hashers)?;
                let mut index = access(db)?;
                if let Err(e) = apply(&mut index, &stages, peer, &mut plans) {
                    index.recover()?;
                    return Err(e);
                }
            }
            Ok(())
        })?;
        if !plans.is_empty() {
            *progress.last_write.lock() = Some(std::time::Instant::now());
        }
        send_json(io, &true)?;
        s.finish_batch(count);
        on_commit()?;
    }
    Ok(s.finish())
}
