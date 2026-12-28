//! 송신 페이지의 승인 순서와 전송 재개 위치를 관리한다.
use super::{
    BLOCK, MAX_BLOCKS, Need, Progress, SMALL, Session, Stats,
    chunk::{Body, Header},
};
use crate::{
    Mode, Profile,
    index::{Shared, access, ack, matches_disk, verify_anchor},
    paths::stamp,
    replica::Entry,
    wire::{response, send_json},
};
use anyhow::{Result, ensure};
use fastcdc::v2020::StreamCDC;
use std::{
    collections::{HashMap, HashSet},
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    sync::atomic::Ordering,
};

fn compress_if_useful(raw: &[u8], enabled: &mut bool) -> Result<Option<Vec<u8>>> {
    if !*enabled || raw.len() < 4096 {
        return Ok(None);
    }
    let sample = &raw[..raw.len().min(8192)];
    if zstd::bulk::compress(sample, 1)?.len() * 10 >= sample.len() * 9 {
        *enabled = false;
        return Ok(None);
    }
    let data = zstd::bulk::compress(raw, 1)?;
    Ok((data.len() * 10 < raw.len() * 9).then_some(data))
}

impl Session<'_> {
    fn send_chunk(
        &mut self,
        w: &mut impl Write,
        raw: &[u8],
        map: &HashMap<[u8; 32], u32>,
        compress: &mut bool,
    ) -> Result<()> {
        self.check()?;
        let hash = blake3::hash(raw);
        if let Some(&index) = map.get(hash.as_bytes()) {
            Header {
                size: raw.len(),
                body: Body::Basis(index as usize),
                digest: *hash.as_bytes(),
            }
            .write(w)?;
            self.stats.reused += raw.len() as u64;
            self.advance(raw.len());
            return Ok(());
        }
        let packed = compress_if_useful(raw, compress)?;
        let bytes = packed.as_deref().unwrap_or(raw);
        Header {
            size: raw.len(),
            body: Body::Payload(bytes.len()),
            digest: *hash.as_bytes(),
        }
        .write(w)?;
        let limit = self.folder.policy.bandwidth_kib;
        let step = if limit == 0 {
            bytes.len()
        } else {
            (limit * 1024).min(64 * 1024) as usize
        };
        let mut written = 0;
        for slice in bytes.chunks(step) {
            self.check()?;
            w.write_all(slice)?;
            if limit > 0 {
                w.flush()?;
            }
            self.progress
                .sent
                .fetch_add(slice.len() as u64, Ordering::Relaxed);
            self.stats.payload += slice.len() as u64;
            self.advance_slice(written, slice.len(), raw.len(), bytes.len());
            written += slice.len();
            if limit > 0 {
                self.progress.pace(slice.len(), limit, &self.stop)?;
            }
        }
        Ok(())
    }

    fn send_file(
        &mut self,
        w: &mut impl Write,
        e: &Entry,
        need: Need,
        buffer: &mut [u8],
    ) -> Result<()> {
        ensure!(
            e.file()
                && need.offset <= e.size
                && need.blocks.len().is_multiple_of(64)
                && need.blocks.len() <= MAX_BLOCKS * 64,
            "invalid request"
        );
        ensure!(
            matches_disk(&self.dir, &e.path, Some(e), false)?,
            "source changed: {}",
            e.path
        );
        self.track(e, need.offset, true);
        let mut f = self.dir.open(&e.path)?;
        if need.offset > 0 {
            f.seek(SeekFrom::Start(need.offset))?;
        }
        self.stats.resumed += need.offset;
        self.stats.logical += e.size;
        self.stats.files += 1;
        let mut compress = self.folder.policy.effective() != Profile::Eco && e.size > SMALL;
        let mut left = e.size - need.offset;
        let blocks = hex::decode(need.blocks)?;
        let map: HashMap<[u8; 32], u32> = blocks
            .as_chunks::<32>()
            .0
            .iter()
            .enumerate()
            .map(|(i, b)| (*b, i as u32))
            .collect();
        if map.is_empty() {
            while left > 0 {
                let n = left.min(BLOCK as u64) as usize;
                f.read_exact(&mut buffer[..n])?;
                self.send_chunk(w, &buffer[..n], &map, &mut compress)?;
                left -= n as u64;
            }
        } else {
            for chunk in StreamCDC::new((&mut f).take(left), 64 << 10, 256 << 10, BLOCK) {
                let chunk = chunk?;
                self.send_chunk(w, &chunk.data, &map, &mut compress)?;
                left -= chunk.length as u64;
            }
        }
        ensure!(
            left == 0 && stamp(&f.metadata()?)? == e.mtime,
            "source changed during transfer"
        );
        Ok(())
    }

    fn send_page(
        &mut self,
        io: &mut (impl Read + Write),
        entries: &[Entry],
        buffer: &mut [u8],
    ) -> Result<()> {
        send_json(io, entries)?;
        let needs: Vec<Option<Need>> = response(io)?;
        ensure!(needs.len() == entries.len(), "invalid request count");
        {
            self.queue(
                entries
                    .iter()
                    .zip(&needs)
                    .filter_map(|(entry, n)| n.as_ref().map(|_| entry)),
            );
            let mut w = BufWriter::with_capacity(256 << 10, &mut *io);
            for (e, n) in entries.iter().zip(needs) {
                if let Some(need) = n {
                    self.send_file(&mut w, e, need, buffer)?;
                }
            }
            w.flush()?;
        }
        ensure!(response::<bool>(io)?, "batch rejected");
        self.finish_batch(entries.len());
        Ok(())
    }
}

pub(crate) fn push(
    io: &mut (impl Read + Write),
    db: &Shared,
    peer: &str,
    progress: &Progress,
    mut on_commit: impl FnMut() -> Result<()>,
) -> Result<Stats> {
    let mut s = Session::new(db, progress, peer, true)?;
    ensure!(s.folder.policy.mode != Mode::ReceiveOnly, "receive only");
    let mut previous_hash = None;
    let mut after = access(db)?.cursor(peer)?;
    let mut high_water = after;
    let mut early = HashSet::new();
    const MAX_EARLY: usize = 64;
    let mut buffer = vec![0; BLOCK];
    loop {
        s.check()?;
        verify_anchor(&s.dir, &s.folder)?;
        let (mut entries, end, fresh) = {
            let index = access(db)?;
            let (entries, end) = index.page(peer, after, previous_hash.as_deref())?;
            let mut fresh = Vec::new();
            if early.len() < MAX_EARLY && entries.iter().any(|e| e.size > SMALL) {
                let latest = index.revision()?;
                // Filtering before LIMIT catches a tiny file in the middle of
                // a hash batch. Bound the scan to one watcher queue of revisions.
                let since = high_water.max(end).max(latest.saturating_sub(8192));
                if latest > since {
                    fresh = index.arrivals(after, since, MAX_EARLY - early.len())?;
                }
                high_water = latest;
            }
            (entries, end, fresh)
        };
        if end == after {
            send_json(io, &Vec::<Entry>::new())?;
            break;
        }

        // Acknowledge ahead only in memory. After interruption the peer can
        // safely recognize a replay from its version vector. Never advance past
        // a gap, and always serve one normal page between priority pages.
        if !fresh.is_empty() {
            s.send_page(io, &fresh, &mut buffer)?;
            early.extend(fresh.iter().map(|e| e.rev));
        }
        entries.retain(|e| !early.remove(&e.rev));
        if !entries.is_empty() {
            s.send_page(io, &entries, &mut buffer)?;
            previous_hash = entries.last().filter(|e| e.file()).map(|e| e.hash.clone());
        }
        ack(&access(db)?.db, peer, end)?;
        after = end;
        on_commit()?;
    }
    Ok(s.finish())
}
