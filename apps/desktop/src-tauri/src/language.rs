use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, SyncSender, sync_channel},
};
use tailsync::FolderError;

/// 설정은 웹뷰가 소유한다. 트레이에는 항상 마지막 선택만 전달한다.
pub(super) struct Language {
    korean: AtomicBool,
    changed: SyncSender<()>,
}

impl Language {
    pub fn new() -> (Self, Receiver<()>) {
        let (changed, receiver) = sync_channel(1);
        (
            Self {
                korean: AtomicBool::new(false),
                changed,
            },
            receiver,
        )
    }

    pub fn set(&self, korean: bool) {
        self.korean.store(korean, Ordering::Release);
        // 대기 중인 알림이 있으면 다음 갱신에서 최신 값을 읽는다.
        let _ = self.changed.try_send(());
    }

    pub fn korean(&self) -> bool {
        self.korean.load(Ordering::Acquire)
    }

    pub fn error(&self, error: &anyhow::Error) -> String {
        if self.korean()
            && let Some(kind) = error.downcast_ref::<FolderError>()
        {
            return match kind {
                FolderError::MissingDirectory => "하위 폴더를 찾을 수 없습니다.",
                FolderError::OutsideShare => "공유 범위를 벗어난 경로입니다.",
                FolderError::IndexPending => "인덱스를 준비하고 있습니다.",
                FolderError::InvalidQuery => "잘못된 검색 조건입니다.",
                FolderError::RegistrationChanged => {
                    "폴더 등록 정보가 변경되었습니다. 다시 확인하세요."
                }
                FolderError::NotRegistered => "등록한 공유 폴더만 탐색할 수 있습니다.",
            }
            .to_owned();
        }
        format!("{error:#}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_reads_latest_language_even_when_updates_coalesce() {
        let (language, events) = Language::new();
        assert!(!language.korean());
        language.set(true);
        language.set(false);
        assert!(events.try_recv().is_ok());
        assert!(events.try_recv().is_err());
        assert!(!language.korean());
        language.set(true);
        assert!(events.try_recv().is_ok());
        assert!(language.korean());
    }

    #[test]
    fn folder_messages_follow_the_ui_language_and_preserve_other_errors() {
        let (language, _) = Language::new();
        let err = anyhow::Error::new(FolderError::IndexPending);
        assert_eq!(language.error(&err), "The folder index is not ready yet.");
        language.set(true);
        assert_eq!(language.error(&err), "인덱스를 준비하고 있습니다.");
        assert_eq!(language.error(&anyhow::anyhow!("disk full")), "disk full");
    }
}
