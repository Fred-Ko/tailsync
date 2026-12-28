//! 트레이가 이미 읽은 스냅샷과 단조 시계로 다음 작업을 고른다.
//! 창이 숨겨져 웹뷰의 타이머가 멈춰도 업데이트 확인은 계속된다.
use serde::Deserialize;
use std::time::{Duration, Instant};
use tailsync::Snapshot;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const QUIET: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    #[default]
    Off,
    Check,
    Install,
}

#[derive(Debug, PartialEq)]
pub(super) enum Task {
    Check,
    Install(String),
}

#[derive(Default)]
pub(super) struct Schedule {
    mode: Mode,
    next_check: Option<Instant>,
    quiet: Option<(Instant, Sample)>,
    revision: u64,
}

// 두 번의 상태 조회 사이에 완료된 짧은 전송도 유휴 시간을 다시 세야 한다.
pub(super) type Sample = Vec<(i64, u64, u64, u64)>;

pub(super) fn idle_sample(snapshot: &Snapshot) -> Option<Sample> {
    snapshot
        .states
        .iter()
        .map(|folder| {
            (!folder.scanning
                && folder.active == 0
                && folder.summary.pending == 0
                && folder.transfers.is_empty()
                && folder.current_transfers.is_empty()
                && folder.queued.is_empty())
            .then_some((
                folder.summary.revision,
                folder.sent,
                folder.received,
                folder.reused,
            ))
        })
        .collect()
}

impl Schedule {
    pub fn configure(&mut self, mode: Mode, now: Instant) {
        // 처음 켜면 즉시 확인하고, 화면 이동이나 설치 동의 변경 시 기존 주기를 유지한다.
        if mode == Mode::Off {
            self.next_check = None;
        } else {
            self.next_check.get_or_insert(now);
        }
        self.mode = mode;
        self.reset_idle();
    }

    fn reset_idle(&mut self) {
        self.quiet = None;
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn permits(&self, revision: u64) -> bool {
        self.mode == Mode::Install && self.revision == revision && self.quiet.is_some()
    }

    pub fn installing_automatically(&self) -> bool {
        self.mode == Mode::Install
    }

    pub fn observe(&mut self, sample: Option<Sample>, now: Instant) {
        if self.mode != Mode::Install {
            return;
        }
        if self.quiet.as_ref().map(|(_, last)| last) != sample.as_ref() {
            self.reset_idle();
            self.quiet = sample.map(|counters| (now, counters));
        }
    }

    pub fn next(&mut self, offer: Option<&str>, now: Instant) -> Option<(u64, Task)> {
        if now >= self.next_check? {
            self.next_check = Some(now + DAY);
            return Some((self.revision, Task::Check));
        }
        let version = offer?;
        let (since, _) = self.quiet.as_ref()?;
        if now.saturating_duration_since(*since) < QUIET {
            return None;
        }
        Some((self.revision, Task::Install(version.to_owned())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tailsync::Status;

    #[test]
    fn automatic_checks_follow_the_clock_until_disabled() {
        let start = Instant::now();
        let mut schedule = Schedule::default();
        assert!(schedule.next(None, start + DAY).is_none());
        schedule.configure(Mode::Check, start);
        assert_eq!(schedule.next(None, start).unwrap().1, Task::Check);
        assert!(schedule.next(None, start).is_none());
        schedule.observe(Some(vec![]), start);
        assert!(schedule.next(Some("v2"), start + QUIET).is_none());
        assert_eq!(schedule.next(None, start + DAY).unwrap().1, Task::Check);
        assert!(schedule.next(None, start + DAY).is_none());
        schedule.configure(Mode::Off, start + DAY);
        assert!(schedule.next(Some("v2"), start + DAY * 2).is_none());
    }

    #[test]
    fn foreground_or_activity_restarts_the_wait_and_invalidates_a_download() {
        let mut schedule = Schedule::default();
        let start = Instant::now();
        schedule.configure(Mode::Install, start);
        assert_eq!(schedule.next(None, start).unwrap().1, Task::Check);
        schedule.observe(Some(vec![]), start);
        assert!(schedule.next(None, start + QUIET).is_none());
        assert!(schedule.next(Some("v2"), start).is_none());
        let (rev, task) = schedule.next(Some("v2"), start + QUIET).unwrap();
        assert_eq!(task, Task::Install("v2".into()));
        assert!(schedule.permits(rev));
        schedule.observe(None, start + QUIET);
        schedule.observe(Some(vec![]), start + QUIET);
        assert!(!schedule.permits(rev));
        assert!(schedule.next(Some("v2"), start + QUIET).is_none());
        let (next, _) = schedule.next(Some("v2"), start + QUIET * 2).unwrap();
        assert!(schedule.permits(next));
        schedule.configure(Mode::Check, start + QUIET * 2);
        assert!(!schedule.permits(next));
        assert!(schedule.next(Some("v2"), start + QUIET * 3).is_none());
    }

    #[test]
    fn short_transfers_between_samples_invalidate_installation() {
        let mut snapshot = Snapshot::default();
        snapshot.states.push(Status::default());
        let mut schedule = Schedule::default();
        let start = Instant::now();
        schedule.configure(Mode::Install, start);
        assert_eq!(schedule.next(None, start).unwrap().1, Task::Check);
        schedule.observe(idle_sample(&snapshot), start);
        snapshot.states[0].received += 512;
        schedule.observe(idle_sample(&snapshot), start + QUIET);
        assert!(schedule.next(Some("v2"), start + QUIET).is_none());
        schedule.observe(idle_sample(&snapshot), start + QUIET * 2);
        let (revision, _) = schedule.next(Some("v2"), start + QUIET * 2).unwrap();
        assert!(schedule.permits(revision));
        snapshot.states[0].summary.revision += 1;
        schedule.observe(idle_sample(&snapshot), start + QUIET * 2);
        assert!(!schedule.permits(revision));
    }

    #[test]
    fn every_folder_must_be_idle() {
        let mut snapshot = Snapshot::default();
        assert!(idle_sample(&snapshot).is_some());
        snapshot.states = vec![Status::default(), Status::default()];
        snapshot.states[1].active = 1;
        assert!(idle_sample(&snapshot).is_none());
        snapshot.states[1].active = 0;
        snapshot.states[0].scanning = true;
        assert!(idle_sample(&snapshot).is_none());
        snapshot.states[0].scanning = false;
        snapshot.states[1].summary.pending = 1;
        assert!(idle_sample(&snapshot).is_none());
        snapshot.states[1].summary.pending = 0;
        assert!(idle_sample(&snapshot).is_some());
    }
}
