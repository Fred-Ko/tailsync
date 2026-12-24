//! Isolated, opt-in measurements. Use only the temporary machine pair
//! created here. No discovery, user engine or real approvals are involved.
use super::*;
use std::{
    io::{Seek, SeekFrom},
    sync::atomic::Ordering,
};

fn pair(required: u64) -> Result<(tempfile::TempDir, Machine, Machine)> {
    let tmp = tempfile::tempdir()?;
    ensure!(
        fs2::available_space(tmp.path())? > required + (1 << 30),
        "benchmark space"
    );
    let a = Machine::create(tmp.path(), "a")?;
    let b = Machine::create(tmp.path(), "b")?;
    Ok((tmp, a, b))
}

#[test]
#[ignore = "1GB 파일 수정과 앞부분 삽입 후 전송량 및 전체 내용 검증"]
fn delta_1gb() -> Result<()> {
    let (_tmp, a, b) = pair(6_000_000_000)?;
    let path = a.root.join("large");
    generate(&path, 9, 1_000_000_000)?;
    a.scan(None)?;
    a.send(&b)?;
    let mut edit = vec![0; 1_000_000];
    for (label, offset) in [("N06", Some(501_000_000)), ("N07", None)] {
        blake3::Hasher::new()
            .update(label.as_bytes())
            .finalize_xof()
            .fill(&mut edit);
        if let Some(at) = offset {
            let mut file = fs::File::options().write(true).open(&path)?;
            file.seek(SeekFrom::Start(at))?;
            file.write_all(&edit)?;
        } else {
            let tmp = a.root.join("next");
            let mut out = fs::File::create(&tmp)?;
            out.write_all(&edit)?;
            std::io::copy(&mut fs::File::open(&path)?, &mut out)?;
            drop(out);
            fs::rename(tmp, &path)?;
        }
        let t = Instant::now();
        a.scan(None)?;
        let stats = a.send(&b)?;
        println!(
            "{label} ms={:.3} payload={} reused={}",
            ms(t),
            stats.payload,
            stats.reused
        );
        ensure!(stats.reused > 990_000_000, "delta reuse regression");
        let hash = |path| -> Result<blake3::Hash> {
            let mut h = blake3::Hasher::new();
            h.update_reader(fs::File::open(path)?)?;
            Ok(h.finalize())
        };
        ensure!(
            hash(path.clone())? == hash(b.root.join("large"))?,
            "delta mismatch"
        );
    }
    Ok(())
}

#[test]
#[ignore = "임시 폴더에서만 1만 파일의 이름 변경, 이동, 승인 후 삭제를 측정"]
fn bulk_metadata() -> Result<()> {
    let (_tmp, a, b) = pair(512 << 20)?;
    let count = 10_000;
    fs::create_dir(a.root.join("items"))?;
    for i in 0..count {
        generate(&a.root.join(format!("items/{i}")), i, 1024)?;
    }
    a.scan(None)?;
    a.send(&b)?;
    for label in ["B07", "B08", "B09"] {
        match label {
            "B07" => {
                for i in 0..count {
                    fs::rename(
                        a.root.join(format!("items/{i}")),
                        a.root.join(format!("items/r{i}")),
                    )?;
                }
            }
            "B08" => fs::rename(a.root.join("items"), a.root.join("moved"))?,
            _ => fs::remove_dir_all(a.root.join("moved"))?,
        }
        let scan = Instant::now();
        let summary = a.scan(None)?;
        let scan_ms = ms(scan);
        let review = summary.review.context("expected local deletion review")?;
        ensure!(review.reason == "deletion", "unexpected review");
        access(&a.db)?.approve(&review.token)?;
        let link = Instant::now();
        let progress = Progress::default();
        let mut reviews = 0;
        while let Err(error) = a.measured_link(&b, None, &progress) {
            let mut idx = access(&b.db)?;
            let Some(review) = idx.review.clone() else {
                return Err(error);
            };
            ensure!(
                review.reason == "incoming-delete" && reviews < 100,
                "review stalled"
            );
            idx.approve(&review.token)?;
            reviews += 1;
        }
        let payload = progress.sent.load(Ordering::Relaxed);
        println!(
            "{label} scan_ms={scan_ms:.3} sync_ms={:.3} reviews={reviews} payload={payload}",
            ms(link)
        );
        ensure!(payload == 0, "redundant transfer");
        let check = access(&b.db)?.summary()?;
        ensure!(
            summary.files == check.files && summary.bytes == check.bytes,
            "wrong counts"
        );
        if label == "B09" {
            ensure!(
                check.files == 0 && !b.root.join("moved").exists(),
                "deletion incomplete"
            );
        } else {
            let folder = if label == "B07" { "items" } else { "moved" };
            for i in 0..count {
                let file = format!("{folder}/r{i}");
                ensure!(
                    fs::read(a.root.join(&file))? == fs::read(b.root.join(&file))?,
                    "mismatch"
                );
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
#[test]
#[ignore = "다른 테스트와 분리해 100회 전송 전후 열린 파일 수를 측정"]
fn session_descriptors() -> Result<()> {
    let (_tmp, a, b) = pair(1 << 20)?;
    let handles = || -> Result<usize> { Ok(fs::read_dir("/dev/fd")?.count()) };
    a.scan(None)?;
    a.send(&b)?;
    let before = handles()?;
    for i in 0..100 {
        fs::write(a.root.join("round"), i.to_string())?;
        a.scan(None)?;
        a.send(&b)?;
        ensure!(
            fs::read_to_string(b.root.join("round"))? == i.to_string(),
            "out of date"
        );
    }
    let after = handles()?;
    println!("S09 before={before} after={after}");
    ensure!(after <= before, "open descriptors increased");
    Ok(())
}

#[test]
#[ignore = "변경 없는 10만 또는 100만 파일의 인덱스를 다시 열고 누락과 불필요한 해싱을 확인"]
fn untouched_restart() -> Result<()> {
    let count = std::env::var("TS_FILES")
        .unwrap_or_else(|_| "100000".into())
        .parse::<usize>()?;
    ensure!(matches!(count, 100_000 | 1_000_000), "TS_FILES");
    let (tmp, a, _) = pair(count as u64 * 6144)?;
    for i in 0..count {
        let dir = a.root.join((i / 1000).to_string());
        if i % 1000 == 0 {
            fs::create_dir(&dir)?;
        }
        generate(&dir.join(i.to_string()), i, 1024)?;
    }
    let home = Home::open(Some(tmp.path().join("a-state")))?;
    let mut idx = access(&a.db)?;
    crate::journal::reconcile(&mut idx, false)?;
    let folder = idx.folder.clone();
    let rev = idx.revision()?;
    let id = a.identity.id();
    drop(idx);
    drop(a);
    for _ in 0..3 {
        let t = Instant::now();
        let mut idx = Index::open(
            &home,
            folder.clone(),
            id.clone(),
            pool(8)?,
            Arc::new(AtomicBool::new(false)),
        )?;
        idx.recover()?;
        let open_ms = ms(t);
        let replay = crate::journal::reconcile(&mut idx, true)?;
        let s = idx.summary()?;
        println!(
            "count={count} open_ms={open_ms:.3} ready_ms={:.3} scanned={} hashed={} replay={replay}",
            ms(t),
            s.scanned,
            s.hashed
        );
        ensure!(
            s.files == count as u64 && s.revision == rev && s.hashed == 0,
            "restart mismatch"
        );
    }
    Ok(())
}
