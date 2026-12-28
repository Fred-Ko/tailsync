//! 해싱과 복사 시점에 파일이 바뀌거나 작업이 취소되면 결과를 버린다.
use crate::{
    digest,
    paths::{CheckedReader, inspect, key, stamp},
    replica::Entry,
};
use anyhow::{Context, Result, ensure};
use cap_std::fs::Dir;
use std::{
    io::{ErrorKind, Read},
    sync::atomic::{AtomicBool, Ordering},
};

// 복사 중인 파일이 계속 커지더라도 처음 관측한 크기에서 한 바이트까지만 읽는다.
// 길이가 달라진 파일은 최신 메타데이터로 다시 검사해야 한다.
pub(crate) fn hash_contents(
    reader: impl Read,
    size: u64,
    stop: Option<&AtomicBool>,
) -> Result<Option<blake3::Hash>> {
    const LARGE_READ: usize = 1 << 20;
    let mut input = CheckedReader(reader, stop).take(size.saturating_add(1));
    let mut hash = blake3::Hasher::new();
    if cfg!(target_os = "macos") && size >= LARGE_READ as u64 {
        // APFS 복사본을 읽는 비용을 줄인다. 작업당 버퍼 크기는 파일 크기와 무관하다.
        let mut buffer = vec![0; LARGE_READ];
        loop {
            match input.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    hash.update(&buffer[..n]);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
        }
    } else {
        hash.update_reader(input)?;
    }
    Ok((hash.count() == size).then(|| hash.finalize()))
}

pub(crate) fn hash_file(
    dir: &Dir,
    path: &str,
    size: u64,
    mtime: i64,
    stop: Option<&AtomicBool>,
) -> Result<String> {
    hash_snapshot(dir, path, size, mtime, stop)?
        .with_context(|| format!("file changed while reading: {path}"))
}

fn hash_snapshot(
    dir: &Dir,
    path: &str,
    size: u64,
    mtime: i64,
    stop: Option<&AtomicBool>,
) -> Result<Option<String>> {
    let mut file = dir.open(path)?;
    let Some(hash) = hash_contents(&mut file, size, stop)? else {
        return Ok(None);
    };
    let m = file.metadata()?;
    if stamp(&m)? != mtime || m.len() != size {
        return Ok(None);
    }
    Ok(Some(hash.to_hex().to_string()))
}

// File creation can finish between the metadata walk and its hash worker.
// Retry only a stale scan snapshot. Recovery and restore always require the
// exact requested version and must never adopt a different one.
pub(crate) fn hash_pending(dir: &Dir, e: &mut Entry, stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Ordering::Relaxed), "stopped");
    if let Some(digest) = hash_snapshot(dir, &e.path, e.size, e.mtime, Some(stop))? {
        e.hash = digest;
    } else {
        let m = inspect(dir, &e.path)?
            .filter(|m| m.is_file())
            .context("file disappeared during scan")?;
        let time = stamp(&m)?;
        let digest = hash_file(dir, &e.path, m.len(), time, Some(stop))?;
        e.size = m.len();
        e.mtime = time;
        e.hash = digest;
    }
    Ok(())
}

pub(crate) fn stage_name(e: &Entry) -> String {
    format!("{}-{}", digest(key(&e.path)), e.hash)
}

#[cfg(test)]
pub(crate) fn stage_path(e: &Entry) -> String {
    format!(".tailsync/stage/{}", stage_name(e))
}

pub(crate) fn matches_disk(dir: &Dir, path: &str, e: Option<&Entry>, strong: bool) -> Result<bool> {
    let m = inspect(dir, path)?;
    Ok(match (m, e.filter(|v| v.live())) {
        (None, None) => true,
        (Some(m), Some(v)) if v.dir() => m.is_dir(),
        (Some(m), Some(v)) if m.is_file() && v.size == m.len() && v.mtime == stamp(&m)? => {
            !strong || hash_file(dir, path, v.size, v.mtime, None)? == v.hash
        }
        _ => false,
    })
}

pub(super) fn copy_verified(dir: &Dir, from: &str, to: &str, hash: &str) -> Result<()> {
    write_verified(dir, from, dir, to, hash, None)?.sync_all()?;
    Ok(())
}

/// The caller must flush the returned descriptor before journaling or publication.
/// Always use a new file. Hard links let a later edit mutate the history.
pub(crate) fn write_verified(
    dir: &Dir,
    from: &str,
    dest: &Dir,
    to: &str,
    hash: &str,
    stop: Option<&AtomicBool>,
) -> Result<cap_std::fs::File> {
    use std::io::Write;
    ensure!(
        inspect(dir, from)?.is_some_and(|m| m.is_file()) && inspect(dest, to)?.is_none(),
        "unsafe copy"
    );
    let src = dir.open(from)?;
    let mut buf = vec![0; src.metadata()?.len().clamp(1, 256 * 1024) as usize];
    let mut src = CheckedReader(src, stop);
    let mut out = dest.open_with(
        to,
        cap_std::fs::OpenOptions::new().write(true).create_new(true),
    )?;
    let copy = (|| -> Result<()> {
        let mut h = blake3::Hasher::new();
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            out.write_all(&buf[..n])?;
        }
        ensure!(
            h.finalize().to_hex().as_str() == hash,
            "source changed during copy"
        );
        Ok(())
    })();
    if let Err(e) = copy {
        drop(out);
        dest.remove_file(to)?;
        return Err(e);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Cursor};

    #[test]
    fn hashing_retries_interrupted_reads_and_rejects_changed_lengths() -> Result<()> {
        struct InterruptedOnce<R>(bool, R);
        impl<R: Read> Read for InterruptedOnce<R> {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                if std::mem::take(&mut self.0) {
                    return Err(ErrorKind::Interrupted.into());
                }
                self.1.read(buffer)
            }
        }
        let data = vec![0x53; (1 << 20) + 19];
        for size in [0, 3, (1 << 20) - 1, 1 << 20, data.len()] {
            let bytes = &data[..size];
            let digest = hash_contents(InterruptedOnce(true, bytes), size as u64, None)?;
            assert_eq!(digest, Some(blake3::hash(bytes)));
            assert!(hash_contents(bytes, size as u64 + 1, None)?.is_none());
            assert!(hash_contents(bytes, size as u64, Some(&AtomicBool::new(true))).is_err());
        }
        let mut reader = Cursor::new(data);
        assert!(hash_contents(&mut reader, 1 << 20, None)?.is_none());
        assert_eq!(reader.position(), (1 << 20) + 1);
        Ok(())
    }
}
