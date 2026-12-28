//! install.sh로 설치한 RPM·DEB는 시스템 패키지 DB에 등록되지 않는다.
//! 서명이 확인된 패키지에서 설치기가 쓰는 세 파일만 같은 파일시스템에 준비한다.
use anyhow::{Result, ensure};
use std::{
    fs::{self, File},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};
use tauri::utils::{config::BundleType, platform::bundle_type};
use tempfile::TempDir;

// 마지막 실행 파일 교체가 성공해야 새 버전으로 전환된다.
const FILES: [(&str, &str); 3] = [
    (
        "icon.png",
        "share/icons/hicolor/128x128/apps/tailsync-desktop.png",
    ),
    (
        "gstreamer-1.0/libgsttauriasset.so",
        "lib/TailSync/gstreamer-1.0/libgsttauriasset.so",
    ),
    ("tailsync-desktop", "bin/tailsync-desktop"),
];

pub(super) struct Staged {
    root: PathBuf,
    temp: TempDir,
}

pub(super) fn prepare(bytes: &[u8]) -> Result<Option<Staged>> {
    let Some(kind @ (BundleType::Deb | BundleType::Rpm)) = bundle_type() else {
        return Ok(None);
    };
    let exe = std::env::current_exe()?;
    if exe == Path::new("/usr/bin/tailsync-desktop") {
        // 시스템 설치는 패키지 관리자에 맡긴다.
        return Ok(None);
    }
    ensure!(
        exe.ends_with("lib/TailSync/tailsync-desktop"),
        "unknown install location"
    );
    let root = exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("no install directory"))?;
    Staged::extract(root, kind, bytes).map(Some)
}

fn extract(command: &mut Command, output: &Path) -> Result<()> {
    let file = File::create_new(output)?;
    let result = command
        .env_remove("TAR_OPTIONS")
        .stdout(file.try_clone()?)
        .status()?;
    ensure!(
        result.success() && file.metadata()?.len() > 0,
        "invalid package contents"
    );
    file.sync_all()?;
    Ok(())
}

impl Staged {
    fn extract(root: &Path, kind: BundleType, bytes: &[u8]) -> Result<Self> {
        ensure!(root.join("gstreamer-1.0").symlink_metadata()?.is_dir());
        let temp = tempfile::Builder::new()
            .prefix(".update-")
            .tempdir_in(root)?;
        let package = temp.path().join("package");
        let archive = temp.path().join("data.tar");
        fs::write(&package, bytes)?;
        let prefix = match kind {
            BundleType::Deb => {
                extract(
                    Command::new("/usr/bin/ar")
                        .arg("p")
                        .arg(&package)
                        .arg("data.tar.gz"),
                    &archive,
                )?;
                "usr"
            }
            BundleType::Rpm => {
                extract(
                    Command::new("/usr/bin/rpm2archive")
                        .args(["-n", "-"])
                        .stdin(File::open(package)?),
                    &archive,
                )?;
                "./usr"
            }
            _ => anyhow::bail!("unsupported package"),
        };
        for (index, (name, entry)) in FILES.iter().enumerate() {
            let target = root.join(name);
            let metadata = target.symlink_metadata()?;
            ensure!(metadata.is_file(), "not a regular installation file");
            let staged = temp.path().join(format!("new-{index}"));
            extract(
                Command::new("/usr/bin/tar")
                    .arg("-xOf")
                    .arg(&archive)
                    .arg(format!("{prefix}/{entry}")),
                &staged,
            )?;
            fs::set_permissions(
                &staged,
                fs::Permissions::from_mode(metadata.permissions().mode() & 0o777),
            )?;
            if index + 1 < FILES.len() {
                fs::hard_link(target, temp.path().join(format!("old-{index}")))?;
            }
        }
        Ok(Self {
            root: root.to_owned(),
            temp,
        })
    }

    pub fn commit(self) -> Result<()> {
        for (index, (name, _)) in FILES.iter().enumerate() {
            let stage = self.temp.path().join(format!("new-{index}"));
            if let Err(error) = fs::rename(stage, self.root.join(name)) {
                let mut restored = true;
                for (previous, (file, _)) in FILES[..index].iter().enumerate().rev() {
                    let backup = self.temp.path().join(format!("old-{previous}"));
                    restored &= fs::rename(backup, self.root.join(file)).is_ok();
                }
                if !restored {
                    // 이전 부속 파일을 복구하지 못했을 때는 복구본을 보존한다.
                    let _ = self.temp.keep();
                }
                return Err(error.into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Result<(TempDir, Staged)> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("lib/TailSync");
        fs::create_dir_all(root.join("gstreamer-1.0"))?;
        let temp = tempfile::tempdir_in(&root)?;
        for (i, (name, _)) in FILES.iter().enumerate() {
            fs::write(root.join(name), b"previous")?;
            fs::write(temp.path().join(format!("new-{i}")), b"next")?;
            if i + 1 != FILES.len() {
                fs::hard_link(root.join(name), temp.path().join(format!("old-{i}")))?;
            }
        }
        Ok((dir, Staged { root, temp }))
    }

    #[test]
    fn failed_binary_replacement_restores_sidecars() -> Result<()> {
        let (_dir, stage) = setup()?;
        let root = stage.root.clone();
        fs::remove_file(stage.temp.path().join("new-2"))?;
        assert!(stage.commit().is_err());
        for (name, _) in FILES {
            assert_eq!(fs::read(root.join(name))?, b"previous");
        }
        Ok(())
    }

    #[test]
    fn updates_only_the_files_owned_by_the_user_installer() -> Result<()> {
        let (_dir, stage) = setup()?;
        let root = stage.root.clone();
        fs::write(root.join("other"), b"keep")?;
        stage.commit()?;
        assert_eq!(fs::read(root.join("other"))?, b"keep");
        for (name, _) in FILES {
            assert_eq!(fs::read(root.join(name))?, b"next");
        }
        Ok(())
    }
}
