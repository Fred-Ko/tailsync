use crate::{digest, network::Identity, paths::*};
use anyhow::{Context, Result, ensure};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub const PORT: u16 = 7445;
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    #[default]
    TwoWay,
    SendOnly,
    ReceiveOnly,
}
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    Eco,
    Balanced,
    #[default]
    Performance,
}
impl Profile {
    pub fn workers(&self) -> usize {
        let cores = std::thread::available_parallelism().map_or(2, usize::from);
        cores.min(match self {
            Self::Eco => 1,
            Self::Balanced => 4,
            Self::Performance => 8,
        })
    }
    pub fn delay(&self) -> u64 {
        match self {
            Self::Eco => 2000,
            Self::Balanced => 300,
            Self::Performance => 100,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub cert: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<crate::Link>,
}
impl Peer {
    pub fn fingerprint(&self) -> Result<String> {
        Ok(digest(hex::decode(&self.cert)?))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Policy {
    pub mode: Mode,
    pub profile: Profile,
    pub ignore: Vec<String>,
    pub paused: bool,
    pub auto_eco: bool,
    pub bandwidth_kib: u64,
    pub history_mib: u64,
    pub reserve_mib: u64,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            mode: Mode::TwoWay,
            profile: Profile::Performance,
            ignore: vec![".DS_Store".into(), "Thumbs.db".into(), "desktop.ini".into()],
            paused: false,
            auto_eco: false,
            bandwidth_kib: 0,
            history_mib: 10240,
            reserve_mib: 256,
        }
    }
}
impl Policy {
    pub fn effective(&self) -> Profile {
        if self.auto_eco && crate::power::battery() {
            Profile::Eco
        } else {
            self.profile.clone()
        }
    }
    pub(crate) fn filter(&self) -> Result<GlobSet> {
        let mut b = GlobSetBuilder::new();
        ensure!(
            self.ignore.len() <= 4096
                && self.history_mib <= 1 << 36
                && self.reserve_mib <= 1 << 36
                && self.bandwidth_kib <= 1 << 32,
            "invalid policy"
        );
        for p in &self.ignore {
            ensure!(!p.is_empty() && p.len() <= 4096, "invalid ignore pattern");
            b.add(
                GlobBuilder::new(p)
                    .literal_separator(true)
                    .case_insensitive(true)
                    .build()?,
            );
            if !p.contains('/') {
                b.add(
                    GlobBuilder::new(&format!("**/{p}"))
                        .literal_separator(true)
                        .case_insensitive(true)
                        .build()?,
                );
            }
        }
        Ok(b.build()?)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    pub root: PathBuf,
    pub anchor: String,
    pub peers: Vec<Peer>,
    pub policy: Policy,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Settings {
    pub port: u16,
    pub paused: bool,
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub detached: Vec<Folder>,
    #[serde(default)]
    pub inbox: Vec<crate::ShareRequest>,
    #[serde(default)]
    pub(crate) dismissed: Vec<String>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            port: PORT,
            paused: false,
            folders: vec![],
            detached: vec![],
            inbox: vec![],
            dismissed: vec![],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Home(pub PathBuf);
pub(crate) fn write_json<T: Serialize>(path: &Path, obj: &T) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("missing parent")?)?;
    serde_json::to_writer(&mut tmp, obj)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    #[cfg(unix)]
    File::open(path.parent().unwrap())?.sync_all()?;
    Ok(())
}
pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_reader(std::io::BufReader::new(
        File::open(path)?,
    ))?)
}
pub(crate) fn serial(p: &Path) -> Result<File> {
    let f = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .read(true)
        .open(p)?;
    f.lock()?;
    Ok(f)
}
pub(crate) fn lock(p: &Path) -> Result<File> {
    let f = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .read(true)
        .open(p)?;
    f.try_lock()
        .context("TailSync is already running or state is busy")?;
    Ok(f)
}
impl Home {
    pub fn open(path: Option<PathBuf>) -> Result<Self> {
        let path = path
            .or_else(|| std::env::var_os("TAILSYNC_HOME").map(PathBuf::from))
            .or_else(|| dirs::data_local_dir().map(|p| p.join("TailSync")))
            .context("no application directory")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&path)?;
        }
        #[cfg(not(unix))]
        fs::create_dir_all(&path)?;
        Ok(Self(fs::canonicalize(path)?))
    }
    pub fn fingerprint(&self) -> Result<String> {
        Ok(Identity::load(self)?.id())
    }
    pub fn settings(&self) -> Result<Settings> {
        let file = self.0.join("settings.json");
        if !file.try_exists()? {
            return Ok(Settings::default());
        }
        read_json(&file)
    }
    pub fn update(&self, edit: impl FnOnce(&mut Settings) -> Result<()>) -> Result<()> {
        let _guard = serial(&self.0.join("settings.lock"))?;
        let mut s = self.settings()?;
        edit(&mut s)?;
        ensure!(s.port > 0, "invalid port");
        for folder in &s.folders {
            folder.policy.filter()?;
            Uuid::parse_str(&folder.anchor)?;
        }
        write_json(&self.0.join("settings.json"), &s)
    }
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
        self.update(|s| {
            let i = s
                .folders
                .iter()
                .position(|f| f.name == name)
                .context("unknown share")?;
            let mut folder = s.folders.remove(i);
            for peer in folder.peers.drain(..) {
                s.forget(&peer);
            }
            s.detached.push(folder);
            Ok(())
        })
    }
    pub fn pair(&self, name: &str, id: &str, port: u16, expected: &str) -> Result<()> {
        let peer = self.verified_peer(id, port, expected)?;
        self.update(|s| {
            s.inbox.retain(|r| r.share != name || r.device.id != id);
            let f = s.folder_mut(name)?;
            f.peers.retain(|p| p.id != id);
            f.peers.push(peer);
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
    pub(crate) fn db(&self, folder: &Folder) -> PathBuf {
        self.0.join(format!("{}.sqlite3", folder.anchor))
    }
}
impl Settings {
    pub fn folder_mut(&mut self, name: &str) -> Result<&mut Folder> {
        self.folders
            .iter_mut()
            .find(|f| f.name == name)
            .context("unknown share")
    }
    pub fn folder(&self, name: &str) -> Result<&Folder> {
        self.folders
            .iter()
            .find(|f| f.name == name)
            .context("unknown share")
    }
}
