//! 디스크 쓰기와 검증은 인덱스 잠금을 얻기 전에 끝낸다.
use super::{GROUP_SYNC_MAX, Plan, Session, Source, Stage, stage};
use crate::{
    Profile,
    index::{version_path, write_verified},
};
use anyhow::{Context, Result};
use cap_std::fs::{Dir, OpenOptions};
use rayon::prelude::*;
use std::io::Write;

/// Blocking filesystem barriers have their own bounded pool. Eco stays serial.
fn flush_pool() -> Option<&'static rayon::ThreadPool> {
    static IO: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    IO.get_or_init(|| {
        let workers = std::thread::available_parallelism()
            .map_or(8, |n| n.get() * 2)
            .min(64);
        rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .thread_name(|n| format!("flush-{n}"))
            .stack_size(512 << 10)
            .build()
            .ok()
    })
    .as_ref()
}

impl Session<'_> {
    pub(super) fn flush(
        &self,
        stages: &Dir,
        plans: &[Plan],
        hashers: &rayon::ThreadPool,
    ) -> Result<()> {
        let writes = stage::PageWrites::new(&self.stop);
        let profile = self.folder.policy.effective();
        let pool = if profile == Profile::Performance {
            flush_pool().unwrap_or(hashers)
        } else {
            hashers
        };
        let prepare = |p: &Plan| -> Result<()> {
            self.check()?;
            if let Some(Stage { name, source }) = &p.stage {
                match source {
                    Source::Buffered(bytes) => {
                        let mut file = stages
                            .open_with(name, OpenOptions::new().write(true).create_new(true))?;
                        file.write_all(bytes)?;
                        writes.sync(file)?;
                    }
                    Source::Local(src) => {
                        let file = write_verified(
                            &self.dir,
                            src,
                            stages,
                            name,
                            &p.remote.hash,
                            Some(&self.stop),
                        )?;
                        writes.sync(file)?;
                    }
                    Source::Peer { .. } if p.remote.size <= GROUP_SYNC_MAX => {
                        let file = stages.open_with(name, OpenOptions::new().write(true))?;
                        writes.sync(file)?;
                    }
                    _ => {}
                }
            }
            if let Some(id) = &p.backup {
                let old = p.old.as_ref().context("no previous file")?;
                let file = write_verified(
                    &self.dir,
                    &old.path,
                    &self.dir,
                    &version_path(id)?,
                    &old.hash,
                    Some(&self.stop),
                )?;
                writes.sync(file)?;
            }
            Ok(())
        };
        let duplicate = |p: &Plan| -> Result<()> {
            if let Some(Stage {
                name,
                source: Source::Staged(from),
            }) = &p.stage
            {
                self.check()?;
                writes.duplicate(stages, from, name, &p.remote.hash, p.remote.size)?;
            }
            Ok(())
        };
        let has_duplicates = plans
            .iter()
            .any(|p| matches!(p.stage.as_ref().map(|s| &s.source), Some(Source::Staged(_))));
        if plans.len() == 1 || profile == Profile::Eco {
            plans.iter().try_for_each(prepare)?;
            if has_duplicates {
                plans.iter().try_for_each(duplicate)?;
            }
        } else {
            pool.install(|| plans.par_iter().try_for_each(prepare))?;
            if has_duplicates {
                // macOS 복제본 검증은 각 작업자가 별도의 읽기 버퍼를 쓴다.
                // 파일 해싱과 같은 작업자 수 제한을 적용한다.
                let verifiers = if cfg!(target_os = "macos") {
                    hashers
                } else {
                    pool
                };
                verifiers.install(|| plans.par_iter().try_for_each(duplicate))?;
            }
        }
        writes.finish()
    }
}
