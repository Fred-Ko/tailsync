use anyhow::{Context, Result, bail, ensure};
use cap_std::fs::{Dir, Metadata};
use std::{
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use unicode_normalization::UnicodeNormalization;

pub const PRIVATE: &str = ".tailsync";
pub const MARKER: &str = ".tailsync/anchor";

pub fn key(path: &str) -> String {
    if path.is_ascii() {
        path.to_ascii_lowercase()
    } else {
        path.nfc().flat_map(char::to_lowercase).collect()
    }
}

pub fn validate(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty() && path.len() <= 4096,
        "invalid path length"
    );
    for part in path.split('/') {
        ensure!(
            !part.is_empty()
                && part.len() <= 255
                && !part.ends_with(['.', ' '])
                && !part
                    .chars()
                    .any(|c| c.is_control() || "\\:*?\"<>|".contains(c))
                && !part.eq_ignore_ascii_case(PRIVATE),
            "unsafe or unsupported name: {part:?}"
        );
        let stem = part
            .split_once('.')
            .map_or(part, |(stem, _)| stem)
            .trim_end()
            .to_ascii_uppercase();
        let port = stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"));
        ensure!(
            !matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            ) && !port.is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n)),
            "reserved Windows device: {part}"
        );
    }
    Ok(())
}

pub fn relative(path: &Path) -> Result<String> {
    let s = path.to_str().context("file name is not UTF-8")?;
    #[cfg(windows)]
    let s = s.replace('\\', "/");
    Ok(s.to_string())
}

pub fn is_link(m: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use cap_std::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    m.is_symlink()
}

/// Poll the existing cancellation flag between disk reads, including while
/// BLAKE3 drives the read loop. Interrupted is retried by read_to_end.
pub(crate) struct CheckedReader<'a, R>(pub R, pub Option<&'a AtomicBool>);
impl<R: Read> Read for CheckedReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.1.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(io::Error::other("File processing was interrupted"));
        }
        self.0.read(buf)
    }
}

/// Check every component, including intermediate symlinks and Windows junctions.
/// All actual opens/renames are also relative to a directory capability.
pub fn inspect(dir: &Dir, path: &str) -> Result<Option<Metadata>> {
    let mut buf = PathBuf::new();
    let mut parts = path.split('/').peekable();
    while let Some(p) = parts.next() {
        buf.push(p);
        match dir.symlink_metadata(&buf) {
            Ok(m) => {
                ensure!(!is_link(&m), "link blocked: {path}");
                if parts.peek().is_none() {
                    return Ok(Some(m));
                }
                ensure!(m.is_dir(), "expected directory: {path}");
            }
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    }
    bail!("invalid empty path")
}

pub fn stamp(m: &Metadata) -> Result<i64> {
    Ok(m.modified()?
        .into_std()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_else(
            |e| -(e.duration().as_nanos() as i64),
            |d| d.as_nanos() as i64,
        ))
}

pub fn ensure_parent(dir: &Dir, path: &str) -> Result<()> {
    if let Some((parent, _)) = path.rsplit_once('/') {
        if inspect(dir, parent)?.is_none() {
            dir.create_dir_all(parent)?;
        }
        ensure!(
            inspect(dir, parent)?.is_some_and(|m| m.is_dir()),
            "invalid parent"
        );
    }
    Ok(())
}

/// Check the handle actually opened for resume, before appending a single byte.
/// A hard link in the staging area must never allow writes to another file.
pub fn exclusive_stage(file: &cap_std::fs::File) -> Result<()> {
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt;
        ensure!(file.metadata()?.nlink() == 1, "linked checkpoint blocked");
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the File owns a valid handle throughout the call, and info
        // points to a writable structure of the size required by Win32.
        let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
        ensure!(
            ok != 0 && info.nNumberOfLinks == 1,
            "linked checkpoint blocked"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cross_platform() {
        for bad in [
            "",
            "../x",
            "a/../b",
            "/foo",
            "a//b",
            "x/./c",
            "C:/a",
            "a\\x",
            "X:alt",
            "NUL.txt",
            "com1",
            "aux .bin",
            "LPT²",
            "foo.",
            "foo ",
            ".TaILsync/keys",
            "a/\0",
        ] {
            assert!(validate(bad).is_err(), "{bad}");
        }
        validate("문서/사진 1.png").unwrap();
        assert_eq!(key("한글/A"), key("한글/a"));
    }
}
