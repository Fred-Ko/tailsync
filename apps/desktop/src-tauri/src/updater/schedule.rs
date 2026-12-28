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

#[derive(PartialEq)]
pub(super) struct FolderActivity {
    revision: i64,
    pending: u64,
    sent: u64,
    received: u64,
    reused: u64,
}

pub(super) type Sample = Vec<FolderActivity>;

pub(super) fn idle_sample(snapshot: &Snapshot) -> Option<Sample> {
    snapshot
        .states
        .iter()
        .map(|folder| {
            // pending은 연결이 끊긴 기기의 미수신 기록도 포함한다. 개수가 달라지면
            // 대기를 다시 시작하고 실제 전송·스캔·전송 큐가 남아 있으면 설치하지 않는다.
            (!folder.scanning
                && folder.active == 0
                && folder.transfers.is_empty()
                && folder.current_transfers.is_empty()
                && folder.queued.is_empty())
            .then_some(FolderActivity {
                revision: folder.summary.revision,
                pending: folder.summary.pending,
                sent: folder.sent,
                received: folder.received,
                reused: folder.reused,
            })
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
    fn an_offline_backlog_allows_updates_only_after_it_stabilizes() {
        let mut snapshot = Snapshot::default();
        let mut folder = Status::default();
        folder.summary.pending = 2770;
        folder.peers.insert("offline".into(), Default::default());
        snapshot.states.push(folder);
        let mut schedule = Schedule::default();
        let start = Instant::now();
        schedule.configure(Mode::Install, start);
        assert_eq!(schedule.next(None, start).unwrap().1, Task::Check);
        schedule.observe(idle_sample(&snapshot), start);
        snapshot.states[0].summary.pending -= 1;
        schedule.observe(idle_sample(&snapshot), start + QUIET);
        assert!(schedule.next(Some("v2"), start + QUIET).is_none());
        schedule.observe(idle_sample(&snapshot), start + QUIET * 2);
        let (revision, task) = schedule.next(Some("v2"), start + QUIET * 2).unwrap();
        assert_eq!(task, Task::Install("v2".into()));
        snapshot.states[0].summary.pending -= 1;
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
        snapshot.states[1].queued.push(tailsync::ActiveFile {
            peer: None,
            path: "example.txt".into(),
            send: true,
            total: 120,
            done: 0,
        });
        assert!(idle_sample(&snapshot).is_none());
        snapshot.states[1].queued.clear();
        assert!(idle_sample(&snapshot).is_some());
    }
}
