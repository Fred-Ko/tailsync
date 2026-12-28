//! 삭제·대량 덮어쓰기 검토와 승인 토큰 관리.
use super::{Index, Review};
use crate::replica::Entry;
use anyhow::{Result, bail, ensure};
use cap_std::fs::Dir;
use rusqlite::{OptionalExtension, params};

const SAMPLE_SIZE: usize = 12;

// 로컬 검사에서는 현재 남은 파일 수, 수신 검사에서는 적용 후 남을 파일 수를 사용한다.
// 삭제 전 파일의 10% 이상인지 비교할 때 전체 파일 수를 더하지 않아도 된다.
fn needs_deletion_review(count: u64, remaining: u64, recent: u64) -> bool {
    let total = count.saturating_add(recent);
    count > 0 && (remaining == 0 || total >= 100 || (total >= 10 && total * 9 >= remaining))
}

impl Index {
    pub(crate) fn review_incoming(
        &mut self,
        peer: &str,
        deletions: &[(&Entry, &Entry)],
    ) -> Result<()> {
        if deletions.is_empty() || !self.folder.policy.review_deletions {
            return Ok(());
        }
        let live: u64 = self
            .db
            .query_row("SELECT files FROM counts", [], |r| r.get(0))?;
        let recent: u64 = self.db.query_row(
            "SELECT count(*) FROM history
             WHERE time >= ? AND kind = 'delete'
               AND rowid > coalesce(
                   (SELECT CAST(value AS INTEGER) FROM meta WHERE key = 'delete_floor'), 0
               )",
            [crate::now() - 60],
            |r| r.get(0),
        )?;
        let count = deletions.len() as u64;
        if !needs_deletion_review(count, live.saturating_sub(count), recent) {
            return Ok(());
        }

        // 승인은 같은 기기, 루트, 이전 버전과 수신한 삭제 목록에 한 번만 적용한다.
        let mut hash = blake3::Hasher::new();
        hash.update(peer.as_bytes())
            .update(self.folder.anchor.as_bytes());
        for pair in deletions {
            hash.update(&serde_json::to_vec(pair)?);
        }
        let token = hash.finalize().to_hex().to_string();
        let approved: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key = 'accepted' AND value = ?)",
            [&token],
            |r| r.get(0),
        )?;
        if approved {
            return Ok(());
        }
        let review = Review {
            token,
            count,
            device: self
                .folder
                .peers
                .iter()
                .find(|p| p.fingerprint().as_deref().ok() == Some(peer))
                .map(|p| p.name.clone()),
            sizes: deletions
                .iter()
                .take(SAMPLE_SIZE)
                .map(|(old, _)| old.size)
                .collect(),
            reason: "incoming-delete".into(),
            sample: deletions
                .iter()
                .take(SAMPLE_SIZE)
                .map(|(_, deleted)| deleted.path.clone())
                .collect(),
        };
        self.db.execute(
            "INSERT OR REPLACE INTO meta VALUES('incoming', ?)",
            [serde_json::to_string(&review)?],
        )?;
        self.review = Some(review);
        bail!("incoming deletion requires approval")
    }

    pub fn refresh_review(&mut self) -> Result<()> {
        let pending = self.review.as_ref().is_some_and(|r| r.reason == "deletion");
        self.evaluate_review(self.folder.policy.review_deletions || pending)
    }

    pub(super) fn evaluate_review(&mut self, review_deletions: bool) -> Result<()> {
        let (live, approved): (u64, i64) =
            self.db
                .query_row("SELECT files,approved FROM counts", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
        let mut floor = self.revision()?;
        if self.folder.peers.is_empty() {
            floor = 0;
        }
        for peer in &self.folder.peers {
            floor = floor.min(self.cursor(&peer.fingerprint()?)?);
        }
        let approved = approved.max(floor);
        let count: u64 = self.db.query_row(
            "SELECT count(*) FROM files WHERE rev>? AND hash='' AND source=''",
            [approved],
            |r| r.get(0),
        )?;
        let risk: u64 = self
            .db
            .query_row("SELECT count(*) FROM risk", [], |r| r.get(0))?;
        let recovered: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE key='recovered')",
            [],
            |r| r.get(0),
        )?;
        let suspicious = risk >= 100 || risk >= 25 && risk * 5 >= live;
        self.review = self
            .db
            .query_row("SELECT value FROM meta WHERE key='incoming'", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .map(|value| serde_json::from_str(&value))
            .transpose()?;
        if recovered || suspicious || (review_deletions && needs_deletion_review(count, live, 0)) {
            if suspicious {
                self.db
                    .execute("INSERT OR REPLACE INTO meta VALUES('risk_hold','1')", [])?;
            }
            let mut stmt = self.db.prepare(
                "SELECT path, rev FROM files
                 WHERE (rev > ? AND hash = '' AND source = '')
                    OR (? AND k IN (SELECT k FROM risk))
                 ORDER BY rev",
            )?;
            let mut hash = blake3::Hasher::new();
            let mut sample = vec![];
            hash.update(self.folder.anchor.as_bytes());
            if recovered {
                hash.update(&self.revision()?.to_le_bytes());
            }
            let mut count = 0;
            for row in stmt.query_map(params![approved, suspicious], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })? {
                let (path, rev) = row?;
                count += 1;
                hash.update(&rev.to_le_bytes()).update(path.as_bytes());
                if sample.len() < SAMPLE_SIZE {
                    sample.push(path);
                }
            }
            self.review = Some(Review {
                token: hash.finalize().to_hex().to_string(),
                count,
                device: None,
                sizes: Vec::new(),
                reason: if recovered {
                    "recovery"
                } else if suspicious {
                    "mass-overwrite"
                } else {
                    "deletion"
                }
                .into(),
                sample,
            });
        } else if !review_deletions && count > 0 && self.review.is_none() {
            // 자동 처리된 삭제가 재시작이나 검토 재활성화 후 다시 검토 대상이 되지 않게 한다.
            self.db
                .execute("UPDATE counts SET approved=?", [self.revision()?])?;
        }
        Ok(())
    }

    pub fn approve(&mut self, token: &str) -> Result<()> {
        self.refresh_review()?;
        ensure!(
            self.review.as_ref().is_some_and(|r| r.token == token),
            "review changed; check current list"
        );
        if self
            .review
            .as_ref()
            .is_some_and(|r| r.reason == "incoming-delete")
        {
            let tx = self.db.transaction()?;
            tx.execute("DELETE FROM meta WHERE key='incoming'", [])?;
            tx.execute("INSERT OR REPLACE INTO meta VALUES('accepted',?)", [token])?;
            tx.commit()?;
            return self.refresh_review();
        }
        let rev = self.revision()?;
        let tx = self.db.transaction()?;
        tx.execute("UPDATE counts SET approved=?", [rev])?;
        tx.execute_batch(
            "DELETE FROM risk; DELETE FROM meta WHERE key IN ('recovered','risk_hold');",
        )?;
        tx.commit()?;
        self.refresh_review()
    }
}

// A burst of known encrypted extensions or high-entropy overwrites needs
// review. Ordinary edits and initial indexing do not reread the corpus.
pub(super) fn looks_encrypted(dir: &Dir, e: &Entry, overwrite: bool) -> Result<bool> {
    use std::io::Read;
    let ext = e
        .path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(
        ext.as_str(),
        "locked" | "encrypted" | "crypt" | "enc" | "ryk" | "ransom"
    ) {
        return Ok(true);
    }
    if !overwrite
        || e.size < 4096
        || matches!(
            ext.as_str(),
            "zip"
                | "jpg"
                | "jpeg"
                | "mp4"
                | "mkv"
                | "gz"
                | "zst"
                | "png"
                | "webp"
                | "mov"
                | "7z"
                | "pdf"
        )
    {
        return Ok(false);
    }
    let mut bytes = [0u8; 4096];
    dir.open(&e.path)?.read_exact(&mut bytes)?;
    let mut freq = [0u16; 256];
    for b in bytes {
        freq[b as usize] += 1;
    }
    let entropy = freq
        .into_iter()
        .filter(|n| *n > 0)
        .map(|n| {
            let p = n as f32 / 4096.;
            -p * p.log2()
        })
        .sum::<f32>();
    Ok(entropy > 7.85)
}

#[cfg(test)]
mod tests {
    use super::needs_deletion_review;

    #[test]
    fn deletion_thresholds_include_recent_batches_but_require_a_new_deletion() {
        for (count, remaining, recent, expected) in [
            (0, 0, 0, false),
            (0, 5, 100, false),
            (1, 0, 0, true),
            (9, 1, 0, false),
            (10, 90, 0, true),
            (10, 91, 0, false),
            (1, 90, 9, true),
            (1, 91, 9, false),
            (1, 1000, 98, false),
            (1, 1000, 99, true),
            (100, 10000, 0, true),
            (u64::MAX, u64::MAX, 1, true),
        ] {
            assert_eq!(
                needs_deletion_review(count, remaining, recent),
                expected,
                "count={count} remaining={remaining} recent={recent}"
            );
        }
    }
}
