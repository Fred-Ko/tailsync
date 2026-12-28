//! 폴더의 등록, 공유 권한 변경과 해제.
use super::{Folder, Home, Peer, Policy, Settings};
use crate::paths::{MARKER, PRIVATE};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::Write,
    path::Path,
};
use uuid::Uuid;

impl Home {
    pub fn add(&self, name: &str, root: &Path, policy: Policy) -> Result<Folder> {
        self.register(name, root, policy, None)
    }

    pub fn register(
        &self,
        name: &str,
        root: &Path,
        policy: Policy,
        peer: Option<Peer>,
    ) -> Result<Folder> {
        let mut result = None;
        self.update(|s| {
            self.insert_folder(s, name, root, policy, peer)?;
            result = s.folders.last().cloned();
            Ok(())
        })?;
        result.context("folder registration failed")
    }

    pub(crate) fn insert_folder(
        &self,
        s: &mut Settings,
        name: &str,
        root: &Path,
        policy: Policy,
        peer: Option<Peer>,
    ) -> Result<()> {
        let name = name.trim();
        ensure!(
            !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control),
            "invalid share name"
        );
        policy.filter()?;
        let root = fs::canonicalize(root)?;
        ensure!(
            root.is_dir()
                && root.parent().is_some()
                && !self.0.starts_with(&root)
                && !root.starts_with(&self.0),
            "choose a separate data folder"
        );
        if let Some(p) = &peer {
            s.inbox.retain(|r| r.share != name || r.device.id != p.id);
        }
        let mut folder = Folder {
            name: name.into(),
            root,
            anchor: Uuid::new_v4().to_string(),
            peers: peer.into_iter().collect(),
            policy,
        };

        ensure!(
            !s.folders.iter().any(|f| f.name == name
                || f.root.starts_with(&folder.root)
                || folder.root.starts_with(&f.root)),
            "overlapping folder or duplicate name"
        );
        if let Some(pos) = s
            .detached
            .iter()
            .position(|f| f.root == folder.root && f.name == folder.name)
        {
            let old = s.detached.remove(pos);
            crate::index::verify_anchor(
                &cap_std::fs::Dir::open_ambient_dir(&folder.root, cap_std::ambient_authority())?,
                &old,
            )?;
            folder.anchor = old.anchor;
            s.folders.push(folder);
            return Ok(());
        }
        let private = folder.root.join(PRIVATE);
        #[cfg(not(unix))]
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&private)
            .context("folder already managed or .tailsync exists")?;
        let mut file = File::create_new(folder.root.join(MARKER))?;
        file.write_all(folder.anchor.as_bytes())?;
        file.sync_all()?;
        s.folders.push(folder);
        Ok(())
    }

    pub fn detach(&self, name: &str) -> Result<()> {
        self.detach_if_current(name, None)
    }

    /// 확인창이 열려 있는 동안 같은 이름으로 다시 등록된 다른 폴더를 보호한다.
    pub fn detach_if_current(&self, name: &str, anchor: Option<&str>) -> Result<()> {
        self.update(|s| {
            let i = s
                .folders
                .iter()
                .position(|f| f.name == name)
                .context("unknown share")?;
            if let Some(expected) = anchor {
                ensure!(
                    s.folders[i].anchor == expected,
                    crate::FolderError::RegistrationChanged
                );
            }
            let mut folder = s.folders.remove(i);
            for peer in folder.peers.drain(..) {
                s.forget(&peer);
            }
            s.detached.push(folder);
            Ok(())
        })
    }

    pub fn pair(&self, name: &str, id: &str, port: u16, expected: &str) -> Result<()> {
        self.pair_with_policy(name, id, port, expected, None)
    }

    /// 지문 확인이 끝나면 변경된 정책과 공유 대상을 한 번에 저장한다.
    pub fn pair_with_policy(
        &self,
        name: &str,
        id: &str,
        port: u16,
        expected: &str,
        policy: Option<Policy>,
    ) -> Result<()> {
        let peer = self.verified_peer(id, port, expected)?;
        self.save_pairing(name, peer, policy)
    }

    fn save_pairing(&self, name: &str, peer: Peer, policy: Option<Policy>) -> Result<()> {
        self.update(|s| {
            s.inbox
                .retain(|r| r.share != name || r.device.id != peer.id);
            let folder = s.folder_mut(name)?;
            if let Some(policy) = policy {
                folder.policy = policy;
            }
            folder.peers.retain(|p| p.id != peer.id);
            folder.peers.push(peer);
            Ok(())
        })
    }

    pub fn verified_peer(&self, id: &str, port: u16, expected: &str) -> Result<Peer> {
        let peer = crate::probe(id, port)?;
        ensure!(
            expected == peer.fingerprint()? && expected != self.fingerprint()?,
            "fingerprint mismatch"
        );
        Ok(peer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detach_preserves_files_and_rejects_replaced_folder() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = Home::open(Some(temp.path().join("app")))?;
        let root = temp.path().join("자료");
        fs::create_dir(&root)?;
        let file = root.join("원본.txt");
        fs::write(&file, "유지")?;
        let first = home.add("docs", &root, Policy::default())?;
        home.detach_if_current("docs", Some(&first.anchor))?;
        assert_eq!(fs::read_to_string(&file)?, "유지");
        assert!(home.settings()?.folders.is_empty());
        assert_eq!(
            home.settings()?.detached.as_slice(),
            std::slice::from_ref(&first)
        );
        let other = temp.path().join("other");
        fs::create_dir(&other)?;
        let replacement = home.add("docs", &other, Policy::default())?;
        assert!(home.detach_if_current("docs", Some(&first.anchor)).is_err());
        assert_eq!(home.settings()?.folder("docs")?, &replacement);
        home.detach("docs")?;
        let restored = home.add("docs", &root, Policy::default())?;
        assert_eq!(restored.anchor, first.anchor);
        assert_eq!(fs::read_to_string(&file)?, "유지");
        Ok(())
    }

    #[test]
    fn pairing_and_policy_are_saved_together() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = Home::open(Some(temp.path().join("app")))?;
        let root = temp.path().join("files");
        fs::create_dir(&root)?;
        let original = home.add("docs", &root, Policy::default())?;
        let mut peer = Peer {
            id: "remote".into(),
            name: "device".into(),
            cert: "aa".into(),
            port: crate::PORT,
            link: None,
        };
        let mut policy = Policy {
            paused: true,
            ..Policy::default()
        };
        policy.ignore.push(String::new());
        assert!(
            home.save_pairing("docs", peer.clone(), Some(policy.clone()))
                .is_err()
        );
        assert_eq!(home.settings()?.folder("docs")?, &original);

        policy.ignore.pop();
        home.save_pairing("docs", peer.clone(), Some(policy.clone()))?;
        let paired = home.settings()?;
        assert_eq!(paired.folder("docs")?.policy, policy);
        assert_eq!(paired.folder("docs")?.peers, [peer.clone()]);
        peer.port += 1;
        home.save_pairing("docs", peer.clone(), None)?;
        let replaced = home.settings()?;
        assert_eq!(replaced.folder("docs")?.policy, policy);
        assert_eq!(replaced.folder("docs")?.peers, [peer]);
        Ok(())
    }
}
