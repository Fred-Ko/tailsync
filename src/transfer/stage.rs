//! Fan out only from a fresh, verified file in our private staging directory.
//! Cloning an arbitrary user file could import unrelated metadata such as xattrs.
//! Every destination is independent and verified before the journal is committed.
use crate::{
    index::{hash_contents, write_verified},
    paths::inspect,
};
use anyhow::{Context, Result, ensure};
use cap_std::fs::{Dir, File, OpenOptions};
use std::{
    io::{Read, Write},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

/// Each file reaches the device before publication. On macOS fcntl(2)
/// guarantees F_FULLFSYNC also persists preceding fsyncs on that device.
/// Hold one descriptor through the join, never one per file.
#[derive(Default)]
pub(super) struct PageWrites<'a> {
    stop: Option<&'a AtomicBool>,
    #[cfg(target_os = "macos")]
    first: OnceLock<(u64, File)>,
    clone_unavailable: AtomicBool,
    cached: OnceLock<Result<(String, Vec<u8>)>>,
}

impl<'a> PageWrites<'a> {
    pub(super) fn new(stop: &'a AtomicBool) -> Self {
        Self {
            stop: Some(stop),
            ..Self::default()
        }
    }

    pub(super) fn sync(&self, file: File) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            use cap_std::fs::MetadataExt;
            let dev = file.metadata()?.dev();
            rustix::fs::fsync(&file)?;
            if let Err((_, other)) = self.first.set((dev, file))
                && self.first.get().is_none_or(|(first, _)| *first != dev)
            {
                other.sync_all()?;
            }
        }
        #[cfg(not(target_os = "macos"))]
        file.sync_all()?;
        Ok(())
    }

    pub(super) fn finish(self) -> Result<()> {
        #[cfg(target_os = "macos")]
        if let Some((_, file)) = self.first.into_inner() {
            file.sync_all()?;
        }
        Ok(())
    }

    pub(super) fn duplicate(
        &self,
        stage: &Dir,
        from: &str,
        to: &str,
        hash: &str,
        size: u64,
    ) -> Result<()> {
        ensure!(
            inspect(stage, from)?.is_some_and(|m| m.is_file() && m.len() == size),
            "invalid stage source"
        );
        if !self.clone_unavailable.load(Ordering::Relaxed) {
            if let Some(mut file) = clone_file(stage, from, to)? {
                let digest = hash_contents(&mut file, size, self.stop)?;
                if digest.is_none_or(|h| h.to_hex().as_str() != hash) {
                    drop(file);
                    stage.remove_file(to)?;
                    anyhow::bail!("staged copy verification failed");
                }
                return self.sync(file);
            }
            self.clone_unavailable.store(true, Ordering::Relaxed);
        }

        // One immutable, verified buffer per page on ext4 and other volumes
        // without reflinks. Never allocate a peer-controlled file's full size.
        if size <= 4 << 20 {
            let (digest, bytes) = self
                .cached
                .get_or_init(|| {
                    let mut bytes = Vec::with_capacity(size as usize);
                    stage.open(from)?.take(size + 1).read_to_end(&mut bytes)?;
                    ensure!(
                        bytes.len() as u64 == size
                            && blake3::hash(&bytes).to_hex().as_str() == hash,
                        "invalid staged source"
                    );
                    Ok((hash.to_owned(), bytes))
                })
                .as_ref()
                .map_err(|e| anyhow::anyhow!("cannot cache staged data: {e:#}"))?;
            if digest == hash && bytes.len() as u64 == size {
                let mut file =
                    stage.open_with(to, OpenOptions::new().write(true).create_new(true))?;
                file.write_all(bytes)?;
                return self.sync(file);
            }
        }
        self.sync(write_verified(stage, from, stage, to, hash, self.stop)?)
    }
}

#[cfg(target_os = "macos")]
fn clone_file(dir: &Dir, from: &str, to: &str) -> Result<Option<cap_std::fs::File>> {
    use rustix::fs::{CloneFlags, fclonefileat};
    let source = dir.open(from)?;
    // The target is a single generated basename relative to the pinned directory.
    // fclonefileat never overwrites an existing destination.
    match fclonefileat(&source, dir, to, CloneFlags::NOOWNERCOPY) {
        Ok(()) => {
            ensure!(
                inspect(dir, to)?.is_some_and(|m| m.is_file()),
                "invalid clone"
            );
            Ok(Some(dir.open_with(
                to,
                OpenOptions::new().read(true).write(true),
            )?))
        }
        Err(
            rustix::io::Errno::NOTSUP
            | rustix::io::Errno::XDEV
            | rustix::io::Errno::INVAL
            | rustix::io::Errno::NOSYS,
        ) => Ok(None),
        Err(e) => Err(std::io::Error::from(e).into()),
    }
}

#[cfg(all(
    target_os = "linux",
    not(any(target_arch = "sparc", target_arch = "sparc64"))
))]
fn clone_file(dir: &Dir, from: &str, to: &str) -> Result<Option<cap_std::fs::File>> {
    use rustix::io::Errno;
    let source = dir.open(from)?;
    let target = dir.open_with(
        to,
        OpenOptions::new().read(true).write(true).create_new(true),
    )?;
    match rustix::fs::ioctl_ficlone(&target, &source) {
        Ok(()) => Ok(Some(target)),
        Err(e) => {
            drop(target);
            dir.remove_file(to)?;
            match e {
                Errno::NOTSUP | Errno::XDEV | Errno::INVAL | Errno::NOTTY | Errno::NOSYS => {
                    Ok(None)
                }
                _ => Err(std::io::Error::from(e).into()),
            }
        }
    }
}

#[cfg(not(any(
    target_os = "macos",
    all(
        target_os = "linux",
        not(any(target_arch = "sparc", target_arch = "sparc64"))
    )
)))]
fn clone_file(_: &Dir, _: &str, _: &str) -> Result<Option<cap_std::fs::File>> {
    Ok(None)
}

/// Publish an immutable stage without replacing a concurrent local creation.
/// Both arguments of the native call are single path components. Parents
/// must be opened using the folder capability, never a peer-provided path.
pub(super) fn publish_new(stages: &Dir, name: &str, root: &Dir, path: &str) -> Result<()> {
    let parent;
    let (dst, leaf) = if let Some((folder, leaf)) = path.rsplit_once('/') {
        parent = root.open_dir(folder)?;
        (&parent, leaf)
    } else {
        (root, path)
    };
    ensure!(
        !matches!(leaf, "" | "." | "..") && !name.contains('/') && !matches!(name, "" | "." | ".."),
        "invalid basename"
    );
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        use rustix::{
            fs::{RenameFlags, renameat_with},
            io::Errno,
        };
        match renameat_with(stages, name, dst, leaf, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(()),
            Err(Errno::NOTSUP | Errno::INVAL | Errno::NOSYS) => {}
            Err(e) => return Err(std::io::Error::from(e).into()),
        }
    }
    stages
        .hard_link(name, dst, leaf)
        .context("atomic creation requires exclusive rename or hard link support")?;
    stages.remove_file(name)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verified_fallback_is_bounded_to_one_content_and_never_overwrites() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = Dir::open_ambient_dir(tmp.path(), cap_std::ambient_authority())?;
        let writes = PageWrites::default();
        writes.clone_unavailable.store(true, Ordering::Relaxed);
        dir.write("a", "first")?;
        dir.write("b", "other")?;
        writes.duplicate(&dir, "a", "first-copy", &crate::digest("first"), 5)?;
        writes.duplicate(&dir, "b", "other-copy", &crate::digest("other"), 5)?;
        assert_eq!(dir.read_to_string("other-copy")?, "other");
        assert!(
            writes
                .duplicate(&dir, "a", "b", &crate::digest("first"), 5)
                .is_err()
        );
        assert_eq!(dir.read_to_string("b")?, "other");
        assert!(
            writes
                .duplicate(&dir, "b", "invalid", &crate::digest("wrong"), 5)
                .is_err()
        );
        assert!(!dir.exists("invalid"));
        writes.finish()?;
        Ok(())
    }

    #[test]
    fn concurrent_creation_wins() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = Dir::open_ambient_dir(tmp.path(), cap_std::ambient_authority())?;
        dir.create_dir("nested")?;
        dir.write("private", "wire")?;
        dir.write("nested/user", "local")?;
        assert!(publish_new(&dir, "private", &dir, "nested/user").is_err());
        assert_eq!(dir.read_to_string("nested/user")?, "local");
        assert_eq!(dir.read_to_string("private")?, "wire");
        publish_new(&dir, "private", &dir, "nested/other")?;
        assert_eq!(dir.read_to_string("nested/other")?, "wire");
        assert!(!dir.exists("private"));
        Ok(())
    }
}
