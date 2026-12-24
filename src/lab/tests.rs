use super::*;
use crate::index::{get, hash_file, journal, stage_path, version_path};

fn pair() -> Result<(tempfile::TempDir, Machine, Machine)> {
    let t = tempfile::tempdir()?;
    let a = Machine::create(t.path(), "a")?;
    let b = Machine::create(t.path(), "b")?;
    Ok((t, a, b))
}

fn write(m: &Machine, path: &str, data: &str) -> Result<()> {
    fs::write(m.root.join(path), data)?;
    m.scan(None)?;
    Ok(())
}

fn text(m: &Machine, path: &str) -> String {
    fs::read_to_string(m.root.join(path)).unwrap()
}

#[test]
fn empty_files_are_valid_benchmark_inputs() -> Result<()> {
    let bench = benchmark(None, 16, 0, 1, 0, false)?;
    assert_eq!(bench.initial.payload, 0);
    assert_eq!(bench.hashed, 1);
    assert_eq!(bench.delta.payload, 8);
    Ok(())
}

fn duplicate_burst(count: usize, size: usize) -> Result<Stats> {
    let (_t, a, b) = pair()?;
    let data = vec![42; size];
    fs::write(a.root.join("seed"), &data)?;
    a.scan(None)?;
    a.send(&b)?;
    let create = Instant::now();
    for i in 0..count {
        fs::copy(a.root.join("seed"), a.root.join(i.to_string()))?;
    }
    let create_ms = ms(create);
    let scan = Instant::now();
    let summary = a.scan(None)?;
    let scan_ms = ms(scan);
    assert_eq!(summary.files, count as u64 + 1);
    let start = Instant::now();
    let stats = a.send(&b)?;
    let sync_ms = ms(start);
    assert_eq!(stats.payload, 0);
    assert_eq!(stats.reused, (count * data.len()) as u64);
    let verify = Instant::now();
    for i in 0..count {
        assert_eq!(fs::read(b.root.join(i.to_string()))?, data);
    }
    let verify_ms = ms(verify);
    eprintln!(
        "count={count} size={size} create_ms={create_ms:.3} scan_ms={scan_ms:.3} sync_ms={sync_ms:.3} verify_ms={verify_ms:.3} {stats:?}"
    );
    Ok(stats)
}

#[test]
fn duplicate_burst_reuses_content_in_larger_batches() -> Result<()> {
    let stats = duplicate_burst(22, 1_987_387)?;
    assert_eq!(stats.batches, 2);
    Ok(())
}

#[test]
#[ignore = "requires over 10 GB of temporary disk space"]
fn duplicate_burst_5gb() -> Result<()> {
    duplicate_burst(2556, 1_987_387)?;
    Ok(())
}

#[test]
#[ignore = "임시 폴더에 2MB 파일 2,500개를 복사하고 양쪽 내용을 검증"]
fn b05_duplicate_burst() -> Result<()> {
    ensure!(
        fs2::available_space(std::env::temp_dir())? > 11_000_000_000,
        "insufficient space for B05"
    );
    duplicate_burst(2500, 2_000_000)?;
    Ok(())
}

#[test]
fn duplicates_in_one_page_request_only_one_body() -> Result<()> {
    let (_t, a, b) = pair()?;
    generate(&a.root.join("a"), 781, 256 << 10)?;
    for name in ["b", "c", "d"] {
        fs::copy(a.root.join("a"), a.root.join(name))?;
    }
    a.scan(None)?;
    let stats = a.send(&b)?;
    assert_eq!(stats.files, 1);
    assert_eq!(stats.reused, 3 * (256 << 10));
    fs::write(b.root.join("a"), "changed independently")?;
    for name in ["b", "c", "d"] {
        assert_eq!(fs::read(a.root.join("a"))?, fs::read(b.root.join(name))?);
    }
    Ok(())
}

#[test]
fn bidirectional_unicode_empty_and_rename() -> Result<()> {
    let (_t, a, b) = pair()?;
    fs::create_dir_all(a.root.join("사진/비어 있음"))?;
    write(&a, "사진/하나", "hello")?;
    write(&b, "zero", "")?;
    a.send(&b)?;
    b.send(&a)?;
    assert_eq!(text(&b, "사진/하나"), "hello");
    assert!(b.root.join("사진/비어 있음").is_dir());
    assert_eq!(text(&a, "zero"), "");
    assert_eq!(a.send(&b)?.payload, 0);
    fs::rename(a.root.join("사진/하나"), a.root.join("renamed"))?;
    a.scan(None)?;
    let stats = a.send(&b)?;
    assert_eq!(stats.payload, 0);
    assert_eq!(text(&b, "renamed"), "hello");
    assert!(!b.root.join("사진/하나").exists());
    Ok(())
}

#[test]
fn received_page_advances_only_its_origin_without_skipping_local_work() -> Result<()> {
    let (tmp, a, b) = pair()?;
    let c = Machine::create(tmp.path(), "c")?;
    write(&a, "from-a", "a")?;
    a.send(&b)?;
    {
        let index = access(&b.db)?;
        assert_eq!(index.cursor(&a.identity.id())?, index.revision()?);
        assert_eq!(index.cursor(&c.identity.id())?, 0);
    }
    b.send(&c)?;
    assert_eq!(text(&c, "from-a"), "a");
    write(&b, "from-b", "b")?;
    write(&a, "next", "another")?;
    a.send(&b)?;
    b.send(&a)?;
    assert_eq!(text(&a, "from-b"), "b");
    Ok(())
}

#[test]
fn partial_seed_must_verify_before_publishing_any_duplicates() -> Result<()> {
    let (_t, a, b) = pair()?;
    generate(&a.root.join("seed"), 9, 512 << 10)?;
    for name in ["x", "y", "z"] {
        fs::copy(a.root.join("seed"), a.root.join(name))?;
    }
    a.scan(None)?;
    let e = get(&access(&a.db)?.db, "seed")?.unwrap();
    fs::write(b.root.join(stage_path(&e)), b"corrupt partial")?;
    assert!(a.send(&b).is_err());
    for name in ["seed", "x", "y", "z"] {
        assert!(!b.root.join(name).exists());
    }
    assert_eq!(access(&a.db)?.cursor(&b.identity.id())?, 0);
    a.send(&b)?;
    for name in ["seed", "x", "y", "z"] {
        assert_eq!(fs::read(b.root.join(name))?, fs::read(a.root.join(name))?);
    }
    Ok(())
}

#[test]
fn repeated_run_does_not_skip_the_first_different_file() -> Result<()> {
    let (_t, a, b) = pair()?;
    fs::write(a.root.join("origin"), vec![77; 1 << 20])?;
    for i in 0..12 {
        fs::copy(a.root.join("origin"), a.root.join(i.to_string()))?;
    }
    a.scan(None)?;
    write(&a, "end", "different")?;
    let stats = a.send(&b)?;
    assert_eq!(stats.files, 2);
    assert_eq!(stats.reused, 12 << 20);
    assert_eq!(text(&b, "end"), "different");
    assert_eq!(access(&b.db)?.summary()?.files, 14);
    assert_eq!(a.send(&b)?.batches, 0);
    Ok(())
}

#[test]
fn consecutive_empty_sessions_finish_on_both_ends() -> Result<()> {
    let (_temp, sender, receiver) = pair()?;
    sender.scan(None)?;
    receiver.scan(None)?;
    for _ in 0..32 {
        let stats = sender.send(&receiver)?;
        assert_eq!((stats.batches, stats.files, stats.payload), (0, 0, 0));
    }
    write(&sender, "after", "ready")?;
    sender.send(&receiver)?;
    assert_eq!(text(&receiver, "after"), "ready");
    Ok(())
}

#[test]
fn scan_retries_changed_length_but_strict_verification_rejects_it() -> Result<()> {
    let (_tmp, a, _b) = pair()?;
    write(&a, "doc", "old")?;
    let idx = access(&a.db)?;
    let mut entry = get(&idx.db, "doc")?.unwrap();
    fs::write(a.root.join("doc"), "new content")?;
    assert!(hash_file(&idx.dir, &entry.path, entry.size, entry.mtime, None).is_err());
    crate::index::hash_pending(&idx.dir, &mut entry, &idx.stop)?;
    assert_eq!(entry.size, 11);
    assert_eq!(entry.hash, digest("new content"));
    Ok(())
}

#[test]
fn cancelled_disk_work_preserves_original_and_removes_partial_copy() -> Result<()> {
    let (_tmp, a, _b) = pair()?;
    write(&a, "original", "preserve")?;
    let idx = access(&a.db)?;
    let e = get(&idx.db, "original")?.unwrap();
    let stopped = AtomicBool::new(true);
    assert!(hash_file(&idx.dir, &e.path, e.size, e.mtime, Some(&stopped)).is_err());
    assert!(
        crate::index::write_verified(&idx.dir, &e.path, &idx.dir, "tmp", &e.hash, Some(&stopped))
            .is_err()
    );
    assert!(!idx.dir.exists("tmp"));
    assert_eq!(text(&a, "original"), "preserve");
    Ok(())
}

#[test]
fn new_small_arrivals_require_known_parents_and_preserve_cursor() -> Result<()> {
    let (_tmp, a, b) = pair()?;
    fs::create_dir(a.root.join("known"))?;
    write(&a, "older", "first")?;
    a.send(&b)?;
    let id = b.identity.id();
    let cursor = access(&a.db)?.cursor(&id)?;
    write(&a, "older", "edit")?;
    fs::create_dir(a.root.join("new"))?;
    fs::write(a.root.join("new/child"), "parent pending")?;
    fs::write(a.root.join("known/child"), "small")?;
    a.scan(None)?;
    for i in 0..40 {
        fs::write(a.root.join(format!("large-{i}")), vec![1; 65537])?;
    }
    a.scan(None)?;
    let index = access(&a.db)?;
    let fresh = index.arrivals(cursor, cursor, 8)?;
    assert_eq!(fresh.len(), 1);
    assert_eq!(fresh[0].path, "known/child");
    assert_eq!(index.cursor(&id)?, cursor);
    Ok(())
}

#[test]
fn offline_conflict_converges_three_peers() -> Result<()> {
    let (t, a, b) = pair()?;
    let c = Machine::create(t.path(), "c")?;
    write(&a, "p", "base")?;
    a.send(&b)?;
    b.send(&c)?;
    write(&a, "p", "alice")?;
    write(&c, "p", "charlie")?;
    a.send(&b)?;
    c.send(&b)?;
    b.send(&a)?;
    b.send(&c)?;
    assert_eq!(text(&a, "p"), text(&c, "p"));
    assert_eq!(text(&a, "p"), text(&b, "p"));
    let mut idx = access(&b.db)?;
    let h = idx.history(true, 0)?.pop().context("conflict missing")?;
    let saved = text(&b, &version_path(&h.id)?);
    assert_ne!(saved, text(&a, "p"));
    assert!(saved == "alice" || saved == "charlie");
    idx.restore(&h.id, false)?;
    assert_eq!(text(&b, "p"), saved);
    assert!(idx.history(true, 0)?.is_empty());
    drop(idx);
    b.send(&c)?;
    c.send(&a)?;
    assert_eq!(text(&a, "p"), saved);
    Ok(())
}

#[test]
fn edit_beats_delete_and_equal_edits_merge() -> Result<()> {
    let (_t, a, b) = pair()?;
    write(&a, "guard", "keep")?;
    write(&a, "f", "base")?;
    a.send(&b)?;
    write(&a, "f", "same edit")?;
    write(&b, "f", "same edit")?;
    assert_eq!(a.send(&b)?.conflicts, 0);
    b.send(&a)?;
    fs::remove_file(a.root.join("f"))?;
    a.scan(None)?;
    write(&b, "f", "offline edit")?;
    a.send(&b)?;
    b.send(&a)?;
    assert_eq!(text(&a, "f"), "offline edit");
    assert_eq!(text(&b, "f"), "offline edit");
    assert_eq!(access(&b.db)?.history(true, 0)?.len(), 1);
    Ok(())
}

#[test]
fn deletions_bound_to_exact_review_and_marker() -> Result<()> {
    let (_t, a, b) = pair()?;
    for i in 0..20 {
        fs::write(a.root.join(i.to_string()), [i])?;
    }
    a.scan(None)?;
    a.send(&b)?;
    for i in 0..10 {
        fs::remove_file(a.root.join(i.to_string()))?;
    }
    let token = a.scan(None)?.review.unwrap().token;
    assert!(a.send(&b).is_err());
    assert!(b.root.join("0").exists());
    fs::remove_file(a.root.join("10"))?;
    let new = a.scan(None)?.review.unwrap().token;
    assert!(access(&a.db)?.approve(&token).is_err());
    access(&a.db)?.approve(&new)?;
    assert!(a.send(&b).is_err());
    let review = access(&b.db)?.review.clone().unwrap();
    assert_eq!(review.reason, "incoming-delete");
    assert!(b.root.join("0").exists());
    access(&b.db)?.approve(&review.token)?;
    a.send(&b)?;
    assert!(!b.root.join("0").exists());
    assert_eq!(access(&b.db)?.history(false, 0)?.len(), 11);
    fs::remove_file(a.root.join(".tailsync/anchor"))?;
    assert!(a.scan(None).is_err());
    assert!(a.send(&b).is_err());
    Ok(())
}

#[test]
fn delete_after_interrupted_burst_keeps_approved_history() -> Result<()> {
    let (_tmp, a, b) = pair()?;
    for i in 0..400 {
        generate(&a.root.join(format!("file-{i}")), i, 1024)?;
    }
    a.scan(None)?;
    // Cut the next page after one complete 256-file acknowledgement.
    assert!(a.link(&b, Some(400_000)).is_err());
    let transferred = access(&b.db)?.summary()?.files;
    assert_eq!(transferred, 256);
    for i in 0..400 {
        fs::remove_file(a.root.join(format!("file-{i}")))?;
    }
    let review = a.scan(None)?.review.context("expected sender review")?;
    assert!(a.send(&b).is_err());
    access(&a.db)?.approve(&review.token)?;
    // Only these synthetic roots are eligible for test approval.
    let mut reviews = 0;
    while let Err(error) = a.send(&b) {
        let mut idx = access(&b.db)?;
        let Some(approval) = idx.review.clone() else {
            return Err(error);
        };
        assert_eq!(approval.reason, "incoming-delete");
        assert!(reviews < 2);
        idx.approve(&approval.token)?;
        reviews += 1;
    }
    assert!(reviews > 0);
    let idx = access(&b.db)?;
    assert_eq!(idx.summary()?.files, 0);
    let kept: u64 = idx.db.query_row(
        "SELECT count(*) FROM history WHERE kind='delete'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(kept, transferred);
    for i in 0..400 {
        assert!(!b.root.join(format!("file-{i}")).exists());
    }
    Ok(())
}

#[test]
fn interruption_tamper_retry_and_disk_guard() -> Result<()> {
    let (_t, a, b) = pair()?;
    write(&a, "f", "prior")?;
    a.send(&b)?;
    generate(&a.root.join("f"), 42, 8 << 20)?;
    a.scan(None)?;
    assert!(a.link(&b, Some(3 << 20)).is_err());
    assert_eq!(text(&b, "f"), "prior");
    let entry = get(&access(&a.db)?.db, "f")?.unwrap();
    let staged = b.root.join(stage_path(&entry));
    assert!(fs::metadata(&staged)?.len() >= 1 << 20);
    fs::write(&staged, b"tampered")?;
    assert!(a.send(&b).is_err());
    assert_eq!(text(&b, "f"), "prior");
    access(&b.db)?.folder.policy.reserve_mib = 1 << 34;
    assert!(a.send(&b).is_err());
    assert_eq!(text(&b, "f"), "prior");
    access(&b.db)?.folder.policy.reserve_mib = 0;
    assert!(a.link(&b, Some(4 << 20)).is_err());
    assert!(a.send(&b)?.resumed >= 1 << 20);
    assert_eq!(fs::read(b.root.join("f"))?, fs::read(a.root.join("f"))?);
    Ok(())
}

#[test]
fn receiver_changes_before_scan_are_safe() -> Result<()> {
    let (_t, a, b) = pair()?;
    write(&a, "p", "first")?;
    a.send(&b)?;
    write(&a, "p", "next")?;
    fs::write(b.root.join("p"), "not indexed yet")?;
    assert!(a.send(&b).is_err());
    assert_eq!(text(&b, "p"), "not indexed yet");
    b.scan(None)?;
    assert_eq!(a.send(&b)?.conflicts, 1);
    Ok(())
}

#[test]
fn changed_source_not_installed_and_journal_replay() -> Result<()> {
    let (_t, a, b) = pair()?;
    write(&a, "p", "before")?;
    fs::write(a.root.join("p"), "after")?;
    assert!(a.send(&b).is_err());
    assert!(!b.root.join("p").exists());
    a.scan(None)?;
    let e = get(&access(&a.db)?.db, "p")?.unwrap();
    let mut idx = access(&b.db)?;
    journal(&idx.db, &e)?;
    fs::copy(a.root.join("p"), b.root.join("p"))?;
    idx.recover()?;
    let applied = get(&idx.db, "p")?.unwrap();
    assert_eq!(applied.clock, e.clock);
    assert_eq!(
        hash_file(&idx.dir, "p", e.size, applied.mtime, None)?,
        e.hash
    );
    Ok(())
}

#[test]
fn modes_and_ignore() -> Result<()> {
    let (_t, a, b) = pair()?;
    write(&a, "thumbs.db", "private")?;
    write(&a, "normal", "ok")?;
    access(&b.db)?.folder.policy.mode = Mode::SendOnly;
    assert!(a.send(&b).is_err());
    access(&b.db)?.folder.policy.mode = Mode::ReceiveOnly;
    a.send(&b)?;
    assert!(b.send(&a).is_err());
    assert!(!b.root.join("thumbs.db").exists());
    assert_eq!(text(&b, "normal"), "ok");
    Ok(())
}
#[cfg(unix)]
#[test]
fn links_are_not_traversed() -> Result<()> {
    let (t, a, b) = pair()?;
    let outside = t.path().join("outside");
    fs::create_dir(&outside)?;
    std::os::unix::fs::symlink(&outside, b.root.join("link"))?;
    fs::create_dir(a.root.join("link"))?;
    write(&a, "link/p", "private")?;
    assert!(a.send(&b).is_err());
    assert!(!outside.join("p").exists());
    assert!(b.scan(None).is_err());
    Ok(())
}

#[test]
fn mass_overwrites_need_a_fresh_review() -> Result<()> {
    let (_t, a, b) = pair()?;
    for i in 0..32 {
        fs::write(a.root.join(i.to_string()), b"text")?;
    }
    a.scan(None)?;
    a.send(&b)?;
    for i in 0..32 {
        generate(&a.root.join(i.to_string()), i, 16384)?;
    }
    access(&a.db)?.folder.policy.review_deletions = false;
    let first = a.scan(None)?.review.unwrap();
    assert_eq!(first.reason, "mass-overwrite");
    assert!(a.send(&b).is_err());
    assert_eq!(text(&b, "1"), "text");
    generate(&a.root.join("1"), 55, 32768)?;
    let changed = a.scan(None)?.review.unwrap();
    assert_ne!(first.token, changed.token);
    assert!(access(&a.db)?.approve(&first.token).is_err());
    access(&a.db)?.approve(&changed.token)?;
    a.send(&b)?;
    assert_eq!(fs::metadata(b.root.join("1"))?.len(), 32768);
    Ok(())
}

#[test]
fn directory_events_and_ignored_children() -> Result<()> {
    let (_t, a, b) = pair()?;
    write(&a, "keep", "control")?;
    fs::create_dir_all(a.root.join("nested/sub"))?;
    write(&a, "nested/sub/one", "here")?;
    a.send(&b)?;
    fs::remove_file(a.root.join("nested/sub/one"))?;
    a.scan(Some(&HashSet::from(["nested".into()])))?;
    a.send(&b)?;
    assert!(!b.root.join("nested/sub/one").exists());
    fs::remove_dir_all(a.root.join("nested"))?;
    a.scan(Some(&HashSet::from(["nested".into()])))?;
    a.send(&b)?;
    assert!(!b.root.join("nested").exists());
    Ok(())
}

#[test]
fn retention_keeps_unresolved_edits() -> Result<()> {
    let (_t, a, b) = pair()?;
    write(&a, "f", "start")?;
    a.send(&b)?;
    write(&a, "f", "update")?;
    a.send(&b)?;
    write(&a, "f", "third")?;
    write(&b, "f", "fourth")?;
    a.send(&b)?;
    let mut idx = access(&b.db)?;
    idx.folder.policy.history_mib = 0;
    idx.prune()?;
    let versions = idx.history(false, 0)?;
    assert_eq!(versions.len(), 1);
    let comparison = idx.compare(&versions[0].id)?;
    assert_ne!(comparison.current_text, comparison.archived_text);
    idx.restore(&versions[0].id, true)?;
    idx.prune()?;
    assert!(idx.history(false, 0)?.is_empty());
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
fn aliases_never_overwrite() -> Result<()> {
    let (_t, a, _b) = pair()?;
    fs::write(a.root.join("Docs"), "first")?;
    fs::write(a.root.join("docs"), "second")?;
    assert!(a.scan(None).is_err());
    assert_eq!(access(&a.db)?.revision()?, 0);
    let paths = HashSet::from(["Docs".into(), "docs".into()]);
    assert!(a.scan(Some(&paths)).is_err());
    assert_eq!(access(&a.db)?.revision()?, 0);
    assert_eq!(text(&a, "Docs"), "first");
    assert_eq!(text(&a, "docs"), "second");
    Ok(())
}

#[test]
#[cfg(unix)]
fn staging_hardlink_cannot_modify_external_file() -> Result<()> {
    let (tmp, a, b) = pair()?;
    let outside = tmp.path().join("private");
    fs::write(&outside, b"original")?;
    generate(&a.root.join("large"), 2, 1 << 20)?;
    a.scan(None)?;
    let e = get(&access(&a.db)?.db, "large")?.unwrap();
    fs::hard_link(&outside, b.root.join(stage_path(&e)))?;
    assert!(a.send(&b).is_err());
    assert_eq!(fs::read(&outside)?, b"original");
    assert!(!b.root.join("large").exists());
    Ok(())
}

#[test]
fn delta_with_insert() -> Result<()> {
    let (_t, a, b) = pair()?;
    let path = a.root.join("big");
    generate(&path, 99, 12 << 20)?;
    a.scan(None)?;
    a.send(&b)?;
    let mut data = vec![5; 128 << 10];
    data.extend(fs::read(&path)?);
    fs::write(path, &data)?;
    a.scan(None)?;
    let stats = a.send(&b)?;
    assert!(stats.reused > 10 << 20);
    assert_eq!(fs::read(b.root.join("big"))?, data);
    Ok(())
}

#[test]
fn completed_reports_require_ack_and_do_not_include_earlier_payload() -> Result<()> {
    let (_temp, source, target) = pair()?;
    let progress = Progress::default();
    write(&source, "first", "same content")?;
    source.measured_link(&target, None, &progress)?;
    let first = progress.last_transfer().context("missing first report")?;
    assert!(first.send);
    assert_eq!(first.payload, 12);
    assert!(progress.current().is_empty());
    for i in 0..18 {
        fs::copy(
            source.root.join("first"),
            source.root.join(format!("copy-{i}")),
        )?;
    }
    source.scan(None)?;
    assert!(source.measured_link(&target, Some(1), &progress).is_err());
    assert_eq!(progress.last_transfer().unwrap().completed, 1);
    assert!(progress.queued().is_empty());
    source.measured_link(&target, None, &progress)?;
    let last = progress
        .last_transfer()
        .context("missing duplicate report")?;
    assert_eq!(last.completed, 18);
    assert_eq!(last.payload, 0);
    assert!(progress.current().is_empty());
    assert!(progress.queued().is_empty());
    Ok(())
}

#[test]
fn deletion_review_is_opt_in_to_automatic_on_each_side() -> Result<()> {
    let legacy: Policy = serde_json::from_str("{}")?;
    assert!(legacy.review_deletions);
    let (_t, a, b) = pair()?;
    for i in 0..20 {
        fs::write(a.root.join(i.to_string()), [i])?;
    }
    a.scan(None)?;
    a.send(&b)?;
    access(&a.db)?.folder.policy.review_deletions = false;
    for i in 0..10 {
        fs::remove_file(a.root.join(i.to_string()))?;
    }
    assert!(a.scan(None)?.review.is_none());
    assert!(a.send(&b).is_err());
    assert!(b.root.join("1").exists());
    let token = access(&b.db)?
        .review
        .clone()
        .context("incoming hold")?
        .token;
    access(&b.db)?.folder.policy.review_deletions = false;
    assert_eq!(b.scan(None)?.review.context("pending review")?.token, token);
    access(&b.db)?.approve(&token)?;
    a.send(&b)?;
    for i in 10..20 {
        fs::remove_file(a.root.join(i.to_string()))?;
    }
    assert!(a.scan(None)?.review.is_none());
    a.send(&b)?;
    assert!(!b.root.join("19").exists());
    assert_eq!(access(&b.db)?.history(false, 0)?.len(), 20);
    access(&a.db)?.folder.policy.review_deletions = true;
    assert!(a.scan(None)?.review.is_none());
    write(&a, "new", "ok")?;
    fs::remove_file(a.root.join("new"))?;
    assert_eq!(
        a.scan(None)?.review.context("review enabled")?.reason,
        "deletion"
    );
    Ok(())
}

#[test]
fn deletion_review_survives_disabling_and_reopening() -> Result<()> {
    let (tmp, a, _b) = pair()?;
    write(&a, "pending", "before")?;
    fs::remove_file(a.root.join("pending"))?;
    let review = a.scan(None)?.review.context("pending deletion")?;
    let home = Home::open(Some(tmp.path().join("a-state")))?;
    let mut folder = access(&a.db)?.folder.clone();
    folder.policy.review_deletions = false;
    let id = a.identity.id();
    drop(a);
    let mut index = Index::open(&home, folder, id, pool(2)?, Arc::default())?;
    index.scan(None, false)?;
    assert_eq!(
        index.review.as_ref().context("preserved review")?.token,
        review.token
    );
    index.approve(&review.token)?;
    assert!(index.review.is_none());
    index
        .db
        .execute("INSERT OR REPLACE INTO meta VALUES('recovered','1')", [])?;
    index.refresh_review()?;
    assert_eq!(index.review.context("recovery review")?.reason, "recovery");
    Ok(())
}
