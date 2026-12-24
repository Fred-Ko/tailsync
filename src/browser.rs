//! 파일 탐색은 엔진의 쓰기 잠금을 점유하지 않는다. 등록된 루트만 읽고
//! 결과는 디렉터리 우선, 이름 순으로 한 페이지씩 전달한다.
use crate::{
    Folder, Home, Mode,
    index::{ignored, verify_anchor},
    paths::{PRIVATE, inspect, is_link, key, stamp, validate},
};
use anyhow::{Context, Result, ensure};
use cap_std::{ambient_authority, fs::Dir};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashSet},
    path::PathBuf,
};

const PAGE: usize = 80;

#[derive(Clone, Debug, Deserialize, Serialize, Eq, Ord, PartialEq, PartialOrd)]
pub struct BrowseCursor {
    file: bool,
    name: String,
}

#[derive(Serialize)]
pub struct BrowserEntry {
    pub name: String,
    pub directory: bool,
    pub modified: i64,
    pub size: Option<u64>,
    pub excluded: bool,
    pub indexed: bool,
    pub conflict: bool,
    pub pending: Vec<String>,
}

#[derive(Serialize)]
pub struct DirectoryPage {
    pub items: Vec<BrowserEntry>,
    pub next: Option<BrowseCursor>,
    pub folders: usize,
    pub files: usize,
}

fn directory(folder: &Folder, under: &str) -> Result<Dir> {
    let dir = Dir::open_ambient_dir(&folder.root, ambient_authority())?;
    verify_anchor(&dir, folder)?;
    if under.is_empty() {
        return Ok(dir);
    }
    validate(under)?;
    ensure!(
        inspect(&dir, under)?.is_some_and(|m| m.is_dir()),
        "하위 폴더를 찾을 수 없습니다"
    );
    Ok(dir.open_dir(under)?)
}

struct Names {
    folders: usize,
    files: usize,
    items: Vec<BrowseCursor>,
    next: Option<BrowseCursor>,
}

impl Names {
    fn read(
        dir: &Dir,
        needle: &str,
        after: Option<BrowseCursor>,
        descending: bool,
    ) -> Result<Self> {
        let mut names = BTreeSet::new();
        let (mut folders, mut files) = (0, 0);
        for entry in dir.entries()? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.eq_ignore_ascii_case(PRIVATE)
                || validate(&name).is_err()
                || !key(&name).contains(needle)
            {
                continue;
            }
            let kind = entry.file_type()?;
            if !(kind.is_file() || kind.is_dir()) || kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                folders += 1
            } else {
                files += 1
            }
            let cursor = BrowseCursor {
                file: kind.is_file(),
                name,
            };
            if after.as_ref().is_some_and(|last| {
                if descending {
                    &cursor >= last
                } else {
                    &cursor <= last
                }
            }) {
                continue;
            }
            names.insert(cursor);
            if names.len() > PAGE + 1 {
                if descending {
                    names.pop_first();
                } else {
                    names.pop_last();
                }
            }
        }
        let mut items = names.into_iter().collect::<Vec<_>>();
        if descending {
            items.reverse();
        }
        let next = if items.len() > PAGE {
            items.pop();
            items.last().cloned()
        } else {
            None
        };
        Ok(Self {
            folders,
            files,
            items,
            next,
        })
    }
}

impl Home {
    pub fn folder_location(&self, name: &str, under: &str) -> Result<PathBuf> {
        let settings = self.settings()?;
        let folder = settings.folder(name)?;
        directory(folder, under)?;
        let path = folder.root.join(under).canonicalize()?;
        ensure!(
            path.starts_with(&folder.root),
            "공유 범위를 벗어난 경로입니다"
        );
        Ok(path)
    }

    fn read_index(&self, folder: &Folder) -> Result<Option<Connection>> {
        let path = self.db(folder);
        if !path.try_exists()? {
            return Ok(None);
        }
        Ok(Some(Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?))
    }

    pub fn history_bytes(&self, name: &str) -> Result<u64> {
        let settings = self.settings()?;
        let folder = settings.folder(name)?;
        let db = self
            .read_index(folder)?
            .context("인덱스를 준비하고 있습니다")?;
        Ok(
            db.query_row("SELECT coalesce(sum(size), 0) FROM history", [], |row| {
                row.get(0)
            })?,
        )
    }

    pub fn browse(
        &self,
        name: &str,
        under: &str,
        query: &str,
        after: Option<BrowseCursor>,
        descending: bool,
    ) -> Result<DirectoryPage> {
        ensure!(
            query.len() <= 1024 && after.as_ref().is_none_or(|a| a.name.len() <= 255),
            "잘못된 검색 조건입니다"
        );
        let settings = self.settings()?;
        let folder = settings.folder(name)?;
        let dir = directory(folder, under)?;
        let filter = folder.policy.filter()?;
        let needle = key(query);
        let Names {
            items: names,
            next,
            folders,
            files,
        } = Names::read(&dir, &needle, after, descending)?;
        let db = self.read_index(folder)?;
        let snapshot = db
            .as_ref()
            .map(|db| BrowseIndex::open(db, folder, under, &names))
            .transpose()?;
        let mut items = Vec::with_capacity(names.len());
        for cursor in names {
            let Some(meta) = inspect(&dir, &cursor.name)? else {
                continue;
            };
            if is_link(&meta) || !(meta.is_dir() || meta.is_file()) {
                continue;
            }
            let path = if under.is_empty() {
                cursor.name.clone()
            } else {
                format!("{under}/{}", cursor.name)
            };
            let mut item = BrowserEntry {
                name: cursor.name,
                directory: meta.is_dir(),
                modified: stamp(&meta)? / 1_000_000_000,
                size: meta.is_file().then(|| meta.len()),
                excluded: ignored(&filter, &path),
                indexed: false,
                conflict: false,
                pending: vec![],
            };
            if !item.excluded
                && let Some(index) = &snapshot
            {
                index.annotate(&path, stamp(&meta)?, &mut item)?;
            }
            items.push(item);
        }
        Ok(DirectoryPage {
            items,
            next,
            folders,
            files,
        })
    }
}

struct BrowseIndex<'a> {
    db: &'a Connection,
    cursors: Vec<(String, String, i64)>,
    conflicts: HashSet<String>,
}

impl<'a> BrowseIndex<'a> {
    fn open(
        db: &'a Connection,
        folder: &Folder,
        under: &str,
        names: &[BrowseCursor],
    ) -> Result<Self> {
        let mut cursors = Vec::new();
        if folder.policy.mode != Mode::ReceiveOnly {
            for peer in &folder.peers {
                let fingerprint = peer.fingerprint()?;
                let rev = db
                    .query_row(
                        "SELECT rev FROM cursors WHERE peer=?",
                        [&fingerprint],
                        |r| r.get(0),
                    )
                    .optional()?
                    .unwrap_or(0);
                cursors.push((peer.id.clone(), fingerprint, rev));
            }
        }
        // 경로가 긴 충돌 기록이 많아도 현재 페이지 밖의 이름은 보관하지 않는다.
        let prefix = if under.is_empty() {
            String::new()
        } else {
            format!("{under}/")
        };
        let visible: HashSet<_> = names.iter().map(|entry| entry.name.as_str()).collect();
        let mut conflicts = HashSet::new();
        let mut query =
            db.prepare("SELECT path FROM history WHERE kind LIKE 'conflict%' AND resolved=0")?;
        for row in query.query_map([], |r| r.get::<_, String>(0))? {
            let path = row?;
            if path
                .strip_prefix(&prefix)
                .is_some_and(|leaf| visible.contains(leaf))
            {
                conflicts.insert(path);
            }
        }
        Ok(Self {
            db,
            cursors,
            conflicts,
        })
    }

    fn annotate(&self, path: &str, mtime: i64, item: &mut BrowserEntry) -> Result<()> {
        item.conflict = self.conflicts.contains(path);
        let k = key(path);
        let row = self
            .db
            .prepare_cached(
                "SELECT rev,source,size,mtime,hash FROM files WHERE k=? AND hash != ''",
            )?
            .query_row([&k], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, u64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .optional()?;
        let Some((rev, source, size, modified, hash)) = row else {
            return Ok(());
        };
        if item.directory && hash == "dir" {
            item.size = self
                .db
                .prepare_cached("SELECT sum(size) FROM files WHERE k>=? AND k<? AND hash!=''")?
                .query_row(params![format!("{k}/"), format!("{k}0")], |r| r.get(0))?;
            item.indexed = true;
        } else if !item.directory && hash != "dir" {
            item.indexed = Some(size) == item.size && modified == mtime;
        }
        for (id, peer, cursor) in &self.cursors {
            if rev > *cursor && &source != peer {
                item.pending.push(id.clone());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Policy;
    use std::fs;

    #[test]
    fn browsing_is_scoped_paginated_and_includes_excluded_names() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = Home::open(Some(temp.path().join("state")))?;
        let root = temp.path().join("docs");
        fs::create_dir_all(root.join("자료"))?;
        fs::write(root.join("자료/sample.txt"), "saved")?;
        home.add(
            "docs",
            &root,
            Policy {
                ignore: vec!["*.txt".into()],
                ..Default::default()
            },
        )?;
        for i in 0..PAGE {
            fs::write(root.join(format!("file-{i:03}")), [])?;
        }
        let page = home.browse("docs", "", "", None, false)?;
        assert_eq!(
            (page.folders, page.files, page.items.len()),
            (1, PAGE, PAGE)
        );
        assert_eq!(page.items[0].name, "자료");
        let descending = home.browse("docs", "", "", None, true)?;
        assert_eq!(descending.items[0].name, "file-079");
        assert_eq!(
            home.browse("docs", "", "", descending.next, true)?.items[0].name,
            "자료"
        );
        let more = home.browse("docs", "", "", page.next, false)?;
        assert_eq!(more.items.len(), 1);
        assert!(more.next.is_none());
        let files = home.browse("docs", "자료", "SAMPLE", None, false)?;
        assert!(files.items[0].excluded);
        assert_eq!(files.items[0].size, Some(5));
        for bad in ["../state", "/", "자료/..", ".tailsync", "자료/sample.txt"] {
            assert!(home.browse("docs", bad, "", None, false).is_err());
            assert!(home.folder_location("docs", bad).is_err());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(temp.path(), root.join("outside"))?;
            assert!(home.browse("docs", "outside", "", None, false).is_err());
        }
        Ok(())
    }
}
