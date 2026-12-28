//! 알림을 경로별로 합치고 누락 가능성이 있으면 작업이 잦아든 뒤 다시 검사한다.
use crate::Profile;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

pub(super) const MAX_PATHS: usize = 8192;
const OVERFLOW_LIMIT: Duration = Duration::from_secs(2);
// 대량 변경이 계속되더라도 최종 대조를 무한정 미루지 않는다.
const AUDIT_LIMIT: Duration = Duration::from_secs(30);
const QUIET: Duration = Duration::from_millis(350);
const AUDIT_AFTER: usize = if cfg!(target_os = "macos") {
    512
} else {
    MAX_PATHS
};

// A single file gets a short quiet period. Coalesce a burst without
// indefinitely postponing an unrelated edit under continuous writes.
fn scan_deadline(profile: Profile, first: Instant, now: Instant, burst: bool) -> Instant {
    let quiet = Duration::from_millis(profile.delay());
    let (quiet, limit) = match profile {
        Profile::Performance if burst => (Duration::from_millis(30), Duration::from_millis(250)),
        Profile::Performance => (quiet, Duration::from_millis(100)),
        _ => (quiet, Duration::from_secs(2)),
    };
    (now + quiet).min(first + limit)
}

#[derive(Default)]
pub(super) struct Pending {
    paths: HashSet<String>,
    first: Option<Instant>,
    last: Option<Instant>,
    last_write: Option<Instant>,
    events: usize,
    audit_by: Option<Instant>,
    overflow: bool,
}

impl Pending {
    pub(super) fn is_idle(&self) -> bool {
        self.first.is_none()
    }

    fn quiet_at(&self, last: Instant) -> Instant {
        self.last_write.map_or(last, |write| write.max(last)) + QUIET
    }

    pub(super) fn note_write(&mut self, write: Option<Instant>) {
        self.last_write = write;
    }

    pub(super) fn add(&mut self, path: Option<String>, now: Instant) {
        if self.audit_by.is_none() && self.last.is_some_and(|last| now >= self.quiet_at(last)) {
            self.events = 0;
        }
        self.events = self.events.saturating_add(1);
        if self.events >= AUDIT_AFTER {
            self.audit_by.get_or_insert(now + AUDIT_LIMIT);
        }
        self.first.get_or_insert(now);
        self.last = Some(now);
        if self.overflow {
            return;
        }
        if let Some(path) = path
            && (self.paths.len() < MAX_PATHS || self.paths.contains(&path))
        {
            self.paths.insert(path);
        } else {
            self.paths.clear();
            self.overflow = true;
        }
    }

    pub(super) fn deadline(&self, profile: Profile) -> Option<Instant> {
        let last = self.last?;
        let quiet = self.quiet_at(last);
        if self.overflow {
            // 경로를 잃은 경우에는 계속 쓰는 중이어도 2초 안에 전체 검사를 시작한다.
            return Some(
                self.first
                    .map_or(quiet, |first| quiet.min(first + OVERFLOW_LIMIT)),
            );
        }
        let Some(first) = self.first else {
            return self.audit_by.map(|limit| quiet.min(limit));
        };
        // 이미 처리한 알림은 대기 중인 경로 수에 포함하지 않는다.
        let due = scan_deadline(profile, first, last, self.paths.len() > 1);
        Some(self.audit_by.map_or(due, |limit| due.min(limit)))
    }

    pub(super) fn take(&mut self, now: Instant, full: bool) -> Option<HashSet<String>> {
        let quiet = self.last.is_some_and(|last| now >= self.quiet_at(last));
        let audit = self.overflow || self.audit_by.is_some_and(|limit| quiet || now >= limit);
        let paths = std::mem::take(&mut self.paths);
        self.overflow = false;
        self.first = None;
        if audit && !quiet {
            self.events = 0;
            self.audit_by = Some(now + AUDIT_LIMIT);
        } else if quiet {
            self.events = 0;
            self.audit_by = None;
            self.last = None;
        }
        if full || audit { None } else { Some(paths) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processed_batches_do_not_count_towards_the_backlog() {
        let start = Instant::now();
        let mut pending = Pending::default();
        let mut last = start;
        for batch in 0..=MAX_PATHS / 128 {
            last = start + Duration::from_millis(batch as u64 * 100);
            for n in 0..128 {
                pending.add(Some(format!("{batch}-{n}")), last);
            }
            let due = last + Duration::from_millis(30);
            assert_eq!(pending.deadline(Profile::Performance), Some(due));
            assert_eq!(pending.take(due, false).unwrap().len(), 128);
        }
        assert_eq!(pending.deadline(Profile::Performance), Some(last + QUIET));
        assert!(pending.take(last + QUIET, false).is_none());
        assert!(pending.deadline(Profile::Performance).is_none());
    }

    #[test]
    fn incoming_writes_defer_only_the_trailing_audit_and_never_forever() {
        let start = Instant::now();
        let mut pending = Pending::default();
        for n in 0..AUDIT_AFTER {
            pending.add(Some(n.to_string()), start);
        }
        let due = start + Duration::from_millis(30);
        assert!(pending.take(due, false).is_some());
        pending.note_write(Some(start + QUIET));
        assert_eq!(
            pending.deadline(Profile::Performance),
            Some(start + 2 * QUIET)
        );

        let edit = start + QUIET;
        pending.add(Some("local".into()), edit);
        let due = edit + Duration::from_millis(Profile::Performance.delay());
        assert_eq!(pending.deadline(Profile::Performance), Some(due));
        assert_eq!(
            pending.take(due, false),
            Some(HashSet::from(["local".into()]))
        );
        let limit = start + AUDIT_LIMIT;
        pending.note_write(Some(limit));
        assert_eq!(pending.deadline(Profile::Performance), Some(limit));
        assert!(pending.take(limit, false).is_none());
        assert_eq!(pending.deadline(Profile::Performance), Some(limit + QUIET));
        assert!(pending.take(limit + QUIET, false).is_none());
        assert!(pending.deadline(Profile::Performance).is_none());
    }

    #[test]
    fn a_lost_path_still_forces_an_early_scan_during_receipt() {
        let start = Instant::now();
        let mut pending = Pending::default();
        pending.add(None, start);
        let limit = start + Duration::from_secs(2);
        pending.note_write(Some(limit));
        assert_eq!(pending.deadline(Profile::Performance), Some(limit));
        assert!(pending.take(limit, false).is_none());
        assert_eq!(pending.deadline(Profile::Performance), Some(limit + QUIET));
    }

    #[test]
    fn performance_coalesces_bursts_without_starving_other_files() {
        let start = Instant::now();
        let single = scan_deadline(Profile::Performance, start, start, false);
        let burst = scan_deadline(Profile::Performance, start, start, true);
        assert!(single < burst);
        let later = start + Duration::from_millis(240);
        assert_eq!(
            scan_deadline(Profile::Performance, start, later, true),
            start + Duration::from_millis(250)
        );
        assert_eq!(
            scan_deadline(Profile::Balanced, start, start, false),
            start + Duration::from_millis(300)
        );
        assert_eq!(
            scan_deadline(Profile::Eco, start, start, true),
            start + Duration::from_secs(2)
        );
    }

    #[test]
    fn overflow_during_a_scan_forces_a_quiet_reconciliation() {
        let mut pending = Pending::default();
        let start = Instant::now();
        for i in 0..=MAX_PATHS {
            pending.add(Some(i.to_string()), start);
        }
        assert!(pending.paths.is_empty());
        let busy = start + Duration::from_secs(2);
        pending.add(Some("still writing".into()), busy);
        assert_eq!(pending.deadline(Profile::Performance), Some(busy));
        assert!(pending.take(busy, false).is_none());
        // Even if the last file notification disappears, the tail must be checked.
        assert_eq!(pending.deadline(Profile::Performance), Some(busy + QUIET));
        assert!(pending.take(busy + QUIET, false).is_none());
        assert_eq!(pending.deadline(Profile::Performance), None);
        pending.add(Some("next".into()), busy + QUIET);
        assert_eq!(
            pending.take(busy + QUIET, false),
            Some(HashSet::from(["next".to_owned()]))
        );
    }

    #[test]
    fn overflow_signal_does_not_hide_later_events() {
        let mut pending = Pending::default();
        let start = Instant::now();
        pending.add(None, start);
        assert!(pending.take(start + QUIET, false).is_none());
        pending.add(Some("latest".into()), start + QUIET);
        assert!(
            pending
                .take(start + QUIET, false)
                .unwrap()
                .contains("latest")
        );
    }
}
