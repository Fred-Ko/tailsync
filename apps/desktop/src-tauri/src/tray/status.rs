//! 영구적으로 증가하는 전송량을 두 번 관측한 뒤에만 전송률을 표시한다.
use std::time::Instant;
use tailsync::Snapshot;

#[derive(Default)]
pub(super) struct Meter {
    last: Option<(Instant, u64)>,
}

impl Meter {
    pub(super) fn sample(&mut self, snapshot: Option<&Snapshot>, now: Instant) -> f64 {
        let Some(data) = snapshot else {
            self.last = None;
            return 0.0;
        };
        let bytes = data.states.iter().fold(0u64, |total, s| {
            total.saturating_add(s.sent).saturating_add(s.received)
        });
        let Some((then, previous)) = self.last.replace((now, bytes)) else {
            return 0.0;
        };
        bytes.saturating_sub(previous) as f64
            / now.saturating_duration_since(then).as_secs_f64().max(0.1)
            / 1048576.0
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct StatusText {
    pub(super) caption: String,
    pub(super) recent: String,
}

impl StatusText {
    pub(super) fn new(snapshot: Option<&Snapshot>, speed: f64, ko: bool) -> Self {
        let text = |k: &'static str, en: &'static str| if ko { k } else { en };
        let Some(data) = snapshot else {
            return Self {
                caption: text("엔진 오프라인", "Engine offline").into(),
                recent: String::new(),
            };
        };
        let count = data.settings.inbox.len();
        let conflicts = data.states.iter().map(|s| s.summary.conflicts).sum::<u64>();
        let caption = if count > 0 {
            format!("{} {count}", text("받은 공유 요청", "Requests"))
        } else if data.settings.paused {
            text("일시 정지", "Paused").into()
        } else if data
            .states
            .iter()
            .any(|s| s.summary.review.is_some() || s.error.is_some())
        {
            text("검토 필요", "Review required").into()
        } else if conflicts > 0 {
            format!("{} {conflicts}", text("충돌", "Conflicts"))
        } else if data.error.is_some() {
            text("Tailscale 연결 확인", "Tailscale offline").into()
        } else {
            let online = data
                .network
                .peers
                .iter()
                .flat_map(|p| p.values())
                .filter(|p| p.online)
                .count();
            format!("{} {online} · {speed:.1} MiB/s", text("온라인", "Online"))
        };
        let recent = data
            .states
            .iter()
            .find_map(|s| s.recent.first())
            .map(|c| c.path.chars().take(45).collect())
            .unwrap_or_default();
        Self { caption, recent }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tailsync::{Change, Status};

    #[test]
    fn speed_excludes_traffic_before_start_and_disconnection() {
        let mut meter = Meter::default();
        let mut snapshot = Snapshot::default();
        snapshot.states.push(Status {
            sent: 10 << 20,
            ..Status::default()
        });
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        assert_eq!(meter.sample(Some(&snapshot), at(0)), 0.0);
        snapshot.states[0].received = 6 << 20;
        assert_eq!(meter.sample(Some(&snapshot), at(3)), 2.0);
        snapshot.states[0].sent = 0;
        assert_eq!(meter.sample(Some(&snapshot), at(6)), 0.0);
        assert_eq!(meter.sample(None, at(9)), 0.0);
        snapshot.states[0].sent = 12 << 20;
        assert_eq!(meter.sample(Some(&snapshot), at(12)), 0.0);
    }

    #[test]
    fn caption_prioritizes_review_and_preserves_unicode_boundaries() {
        let mut snapshot = Snapshot::default();
        let mut status = Status {
            recent: vec![Change {
                path: "가".repeat(50),
                ..Change::default()
            }],
            ..Status::default()
        };
        status.summary.conflicts = 2;
        snapshot.states.push(status);
        let label = StatusText::new(Some(&snapshot), 0.0, true);
        assert_eq!(label.caption, "충돌 2");
        assert_eq!(label.recent, "가".repeat(45));
        snapshot.states[0].error = Some("읽기 실패".into());
        assert_eq!(
            StatusText::new(Some(&snapshot), 0.0, true).caption,
            "검토 필요"
        );
        snapshot.settings.paused = true;
        assert_eq!(
            StatusText::new(Some(&snapshot), 0.0, true).caption,
            "일시 정지"
        );
        assert_eq!(StatusText::new(None, 0.0, true).caption, "엔진 오프라인");
    }
}
