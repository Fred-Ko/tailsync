//! 파일의 버전과 수렴 규칙. 저장소와 통신 방식에 의존하지 않는다.
use crate::paths::validate;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) type Clock = BTreeMap<String, u64>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Entry {
    pub rev: i64,
    pub path: String,
    pub size: u64,
    #[serde(skip)]
    pub mtime: i64,
    /// Empty hashes are tombstones. Directories are explicit, including empty ones.
    pub hash: String,
    pub clock: Clock,
    #[serde(skip)]
    pub source: String,
}

impl Entry {
    pub fn live(&self) -> bool {
        !self.hash.is_empty()
    }

    pub fn dir(&self) -> bool {
        self.hash == "dir"
    }

    pub fn file(&self) -> bool {
        self.live() && !self.dir()
    }

    pub fn valid(&self) -> Result<()> {
        validate(&self.path)?;
        ensure!(
            self.rev > 0
                && self.size <= i64::MAX as u64
                && if self.file() {
                    is_digest(&self.hash)
                } else {
                    self.size == 0
                },
            "invalid entry"
        );
        ensure!(
            !self.clock.is_empty()
                && self.clock.len() <= 128
                && self
                    .clock
                    .iter()
                    .all(|(id, &v)| is_digest(id) && v > 0 && v < i64::MAX as u64),
            "invalid version vector"
        );
        Ok(())
    }
}

fn is_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
}

pub(crate) fn dominates(a: &Clock, b: &Clock) -> bool {
    b.iter().all(|(id, n)| a.get(id).is_some_and(|v| v >= n))
}

pub(crate) fn merge(a: &mut Clock, b: &Clock) {
    for (k, &n) in b {
        let v = a.entry(k.clone()).or_default();
        *v = (*v).max(n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_edits_converge_independently_of_arrival_order() {
        let left = Clock::from([("first".into(), 3), ("shared".into(), 2)]);
        let right = Clock::from([("second".into(), 4), ("shared".into(), 1)]);
        assert!(!dominates(&left, &right));
        assert!(!dominates(&right, &left));
        let mut a = left.clone();
        let mut b = right.clone();
        merge(&mut a, &right);
        merge(&mut b, &left);
        assert_eq!(a, b);
        assert_eq!(a["shared"], 2);
        assert!(dominates(&a, &left) && dominates(&a, &right));
        merge(&mut a, &right);
        assert_eq!(a, b);
    }
}
