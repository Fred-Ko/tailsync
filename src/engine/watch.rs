//! 운영체제의 감시 콜백은 경로와 신호만 남긴다. 검사와 복구 작업은 폴더별로 직렬화한다.
mod pending;
#[cfg(target_os = "macos")]
#[path = "watch/macos.rs"]
mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "watch/native.rs"]
mod platform;

use super::Node;
use crate::{
    Home, Profile,
    index::{access, ignored},
    paths::{MARKER, relative},
};
use anyhow::Result;
use crossbeam_channel::{Receiver, Sender, bounded};
use parking_lot::Mutex;
use pending::{MAX_PATHS, Pending};
use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant, SystemTime},
};

const HEALTH_INTERVAL: Duration = Duration::from_secs(3);
const RETRY_MIN: Duration = Duration::from_millis(50);
const RETRY_MAX: Duration = Duration::from_secs(2);
const PRUNE_INTERVAL: Duration = Duration::from_secs(3600);
const BACKUP_INTERVAL: Duration = Duration::from_secs(21600);

fn subscribe(
    node: &Node,
    pending: Arc<Mutex<Pending>>,
    signal: Sender<()>,
) -> Result<platform::Watcher> {
    let root = node.folder.root.clone();
    let filter = node.folder.policy.filter()?;
    let rescan = node.rescan.clone();
    platform::subscribe(&node.folder.root, move |path| {
        let path = path
            .and_then(|p| p.strip_prefix(&root).ok())
            .and_then(|p| relative(p).ok());
        let path = match path {
            Some(p) if p == MARKER => {
                let _ = rescan.try_send(false);
                return;
            }
            Some(p) if !p.is_empty() => {
                if ignored(&filter, &p) {
                    return;
                }
                Some(p)
            }
            _ => None,
        };
        let mut batch = pending.lock();
        let wake = batch.is_idle();
        batch.add(path, Instant::now());
        drop(batch);
        if wake {
            let _ = signal.try_send(());
        }
    })
}

fn reconcile(node: &Node, watching: bool) -> Result<()> {
    let replayed = crate::journal::reconcile(&mut *access(&node.index)?, watching)?;
    node.update()?;
    {
        let mut state = node.state.lock();
        state.replayed = replayed;
        state.scanning = false;
    }
    node.scan_idle.notify_all();
    node.wake();
    Ok(())
}

struct ScanSchedule {
    last_full: Instant,
    retry_at: Instant,
    retry_delay: Duration,
    full: bool,
    verify: bool,
}

impl ScanSchedule {
    fn new(now: Instant, full: bool) -> Self {
        Self {
            last_full: now,
            retry_at: now,
            retry_delay: RETRY_MIN,
            full,
            verify: false,
        }
    }

    fn request(&mut self, now: Instant, verify: bool) {
        self.full = true;
        self.verify |= verify;
        self.retry_at = now;
    }

    fn next(
        &mut self,
        now: Instant,
        watching: bool,
        profile: Profile,
        pending: &Mutex<Pending>,
    ) -> Instant {
        let periodic = self.last_full + Duration::from_secs(if watching { 3600 } else { 5 });
        self.full |= now >= periodic;
        if self.full {
            self.retry_at
        } else {
            pending
                .lock()
                .deadline(profile)
                .map_or(periodic, |deadline| deadline.min(periodic))
        }
    }

    fn completed(&mut self, now: Instant, full: bool, failed: bool) {
        if full {
            self.last_full = now;
        }
        self.full = failed;
        self.verify &= failed;
        if failed {
            // 파일 수정과 해싱이 겹치면 빠르게 재시도하고, 드라이브가 빠졌을 때는 간격을 늘린다.
            self.retry_at = now + self.retry_delay;
            self.retry_delay = (self.retry_delay * 4).min(RETRY_MAX);
        } else {
            self.retry_at = now;
            self.retry_delay = RETRY_MIN;
        }
    }
}

fn root_stamp(node: &Node) -> Option<SystemTime> {
    node.folder.root.metadata().and_then(|m| m.modified()).ok()
}

struct RootProbe {
    observed: Option<SystemTime>,
    previous: Option<SystemTime>,
    last_check: Instant,
    recent_scan: Instant,
    health: Instant,
}

impl RootProbe {
    fn new(node: &Node) -> Self {
        let now = Instant::now();
        let observed = root_stamp(node);
        Self {
            observed,
            previous: observed,
            last_check: now,
            recent_scan: now,
            health: now,
        }
    }

    fn check(
        &mut self,
        node: &Node,
        pending: &Mutex<Pending>,
        schedule: &mut ScanSchedule,
        profile: Profile,
    ) -> Instant {
        if self.health.elapsed() >= HEALTH_INTERVAL {
            self.health = Instant::now();
            schedule.full |= access(&node.index).and_then(|idx| idx.check()).is_err();
        }

        // macOS에서는 다른 폴더의 대량 복사도 알림을 지연시킬 수 있다.
        // 작은 작업 폴더가 바쁠 때만 루트의 수정 시간을 자주 확인한다.
        let active = node.progress.active.load(Ordering::Relaxed) != 0;
        let hot = cfg!(target_os = "macos") && profile == Profile::Performance && {
            let state = node.state.lock();
            (self.recent_scan.elapsed() < HEALTH_INTERVAL && state.summary.files <= 256)
                || (active && state.summary.pending > 0 && state.summary.files <= MAX_PATHS as u64)
        };
        let interval = if hot {
            Duration::from_millis(20)
        } else {
            HEALTH_INTERVAL
        };
        if self.last_check.elapsed() >= interval {
            self.last_check = Instant::now();
            let stamp = root_stamp(node);
            if stamp != self.observed
                && (hot && stamp == self.previous || !hot && !active && pending.lock().is_idle())
            {
                schedule.full = true;
            }
            self.previous = stamp;
        }
        (self.health + HEALTH_INTERVAL).min(self.last_check + interval)
    }

    fn scan(&mut self, node: &Node, pending: &Mutex<Pending>, schedule: &mut ScanSchedule) {
        // 트랜잭션을 열기 전에 대기 목록을 분리해 검사 도중의 변경을 다음 묶음에 보존한다.
        self.recent_scan = Instant::now();
        let paths = pending.lock().take(self.recent_scan, schedule.full);
        self.observed = root_stamp(node);
        let result = node.scan(paths.as_ref(), schedule.verify);
        if paths.is_none() && self.observed != root_stamp(node) {
            pending.lock().add(None, Instant::now());
        }
        schedule.completed(Instant::now(), paths.is_none(), result.is_err());
    }
}

struct Maintenance {
    prune: Instant,
    checkpoint: Option<Instant>,
}

impl Maintenance {
    fn run(&mut self, node: &Node, pending: &Mutex<Pending>, home: &Home) {
        if !node.ready() {
            return;
        }
        if self.prune.elapsed() > PRUNE_INTERVAL
            && pending.lock().is_idle()
            && node.progress.active.load(Ordering::Relaxed) == 0
        {
            if let Err(e) = access(&node.index).and_then(|mut idx| idx.prune()) {
                eprintln!("history cleanup: {e:#}");
            }
            self.prune = Instant::now();
        }
        if self
            .checkpoint
            .is_some_and(|time| time.elapsed() < BACKUP_INTERVAL)
        {
            return;
        }
        self.checkpoint = Some(Instant::now());
        let recent = home
            .db(&node.folder)
            .with_extension("backup")
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < BACKUP_INTERVAL);
        if !recent && let Err(e) = home.backup(&node.folder.name) {
            eprintln!("index backup failed: {e:#}");
        }
    }
}

pub(super) fn watch(node: Arc<Node>, requests: Receiver<bool>, home: Home) {
    let pending = Arc::new(Mutex::new(Pending::default()));
    let (signal, mut changed) = bounded(1);
    let watcher = subscribe(&node, pending.clone(), signal);
    let mut watching = watcher.is_ok();
    node.state.lock().watching = watching;
    let mut probe = RootProbe::new(&node);
    let full = reconcile(&node, watching).is_err();
    let mut schedule = ScanSchedule::new(Instant::now(), full);
    let mut maintenance = Maintenance {
        prune: Instant::now(),
        checkpoint: None,
    };
    while !node.stop.load(Ordering::Relaxed) {
        let profile = node.folder.policy.effective();
        // 수신한 묶음이 저장된 뒤 운영체제 알림이 한꺼번에 도착할 수 있다.
        let last_write = node.progress.last_write();
        pending.lock().note_write(last_write);
        let check = probe.check(&node, &pending, &mut schedule, profile);
        let now = Instant::now();
        let deadline = schedule.next(now, watching, profile, &pending);
        if now >= deadline {
            probe.scan(&node, &pending, &mut schedule);
            continue;
        }
        maintenance.run(&node, &pending, &home);
        let wait = check
            .min(deadline)
            .saturating_duration_since(Instant::now());
        crossbeam_channel::select_biased! {
            recv(requests) -> command => {
                let Ok(verify) = command else { break; };
                schedule.request(Instant::now(), verify);
                for verify in requests.try_iter().take(8) {
                    schedule.verify |= verify;
                }
            }
            recv(changed) -> event => {
                if event.is_err() {
                    watching = false;
                    node.state.lock().watching = false;
                    changed = crossbeam_channel::never();
                }
            }
            default(wait) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verification_survives_retries_and_later_scan_requests() {
        let start = Instant::now();
        let mut schedule = ScanSchedule::new(start, false);
        schedule.request(start, true);
        schedule.request(start, false);
        assert!(schedule.verify);
        let pending = Mutex::new(Pending::default());
        let mut now = start;
        for ms in [50, 200, 800, 2000, 2000] {
            schedule.completed(now, true, true);
            assert!(schedule.verify && schedule.full);
            assert_eq!(
                schedule.next(now, true, Profile::Performance, &pending),
                now + Duration::from_millis(ms)
            );
            now += Duration::from_millis(ms);
        }
        schedule.completed(now, true, false);
        assert!(!schedule.verify && !schedule.full);
        assert_eq!(schedule.retry_delay, RETRY_MIN);
        assert_eq!(
            schedule.next(now, false, Profile::Performance, &pending),
            now + Duration::from_secs(5)
        );
    }
}
