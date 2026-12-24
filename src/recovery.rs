//! Backup and repair are intentionally separate. A suspect index cannot
//! manufacture tombstones by being automatically replaced with an empty one.
use crate::{Folder, Home, config::lock};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, backup::Backup};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

fn check(db: &Connection, id: &str, anchor: &str) -> Result<()> {
    let status: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    ensure!(status == "ok", "database integrity check: {status}");
    for (key, expected) in [("owner", id), ("anchor", anchor)] {
        let actual: String =
            db.query_row("SELECT value FROM meta WHERE key=?", [key], |r| r.get(0))?;
        ensure!(actual == expected, "wrong backup {key}");
    }
    Ok(())
}

fn snapshot(src: &Connection, target: &Path, id: &str, anchor: &str) -> Result<()> {
    let file = tempfile::NamedTempFile::new_in(target.parent().context("database directory")?)?;
    {
        let mut dst = Connection::open(file.path())?;
        let backup = Backup::new(src, &mut dst)?;
        backup.run_to_completion(256, Duration::from_millis(2), None)?;
        drop(backup);
        check(&dst, id, anchor)?;
        dst.execute_batch("PRAGMA journal_mode=DELETE;")?;
    }
    file.as_file().sync_all()?;
    file.persist(target)?;
    Ok(())
}

impl Home {
    fn backup_path(&self, f: &Folder) -> PathBuf {
        self.db(f).with_extension("backup")
    }

    pub(crate) fn checkpoint(&self, f: &Folder, id: &str) -> Result<()> {
        let path = self.db(f);
        ensure!(
            fs2::available_space(&self.0)?
                > path
                    .metadata()?
                    .len()
                    .saturating_add(f.policy.reserve_mib << 20),
            "not enough space for backup"
        );
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        snapshot(&db, &self.backup_path(f), id, &f.anchor)
    }

    pub fn backup(&self, name: &str) -> Result<PathBuf> {
        let s = self.settings()?;
        let f = s.folder(name)?;
        let _guard = crate::config::serial(&self.0.join("backup.lock"))?;
        self.checkpoint(f, &self.fingerprint()?)?;
        Ok(self.backup_path(f))
    }

    pub fn repair(&self, name: &str) -> Result<PathBuf> {
        let _guard = lock(&self.0.join("engine.lock"))?;
        let _copy = crate::config::serial(&self.0.join("backup.lock"))?;
        let s = self.settings()?;
        let f = s.folder(name)?;
        let path = self.db(f);
        let id = self.fingerprint()?;
        let src =
            Connection::open_with_flags(self.backup_path(f), OpenFlags::SQLITE_OPEN_READ_ONLY)
                .context("no usable backup")?;
        check(&src, &id, &f.anchor)?;
        let saved = self.0.join(format!("quarantine-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&saved)?;
        let staged = saved.join("recovered");
        snapshot(&src, &staged, &id, &f.anchor)?;
        {
            let db = Connection::open(&staged)?;
            db.execute_batch(
                "BEGIN;
                 DELETE FROM cursors;
                 DELETE FROM meta WHERE key = 'checkpoint';
                 INSERT OR REPLACE INTO meta VALUES('recovered', '1');
                 COMMIT;",
            )?;
        }
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut old = path.clone().into_os_string();
            old.push(suffix);
            let old = PathBuf::from(old);
            if old.try_exists()? {
                fs::rename(
                    &old,
                    saved.join(old.file_name().context("missing index filename")?),
                )?;
            }
        }
        fs::rename(staged, &path)?;
        Ok(saved)
    }
}
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::{
        Policy,
        index::{Index, pool},
    };
    use std::sync::{Arc, atomic::AtomicBool};
    #[test]
    fn corrupt_index_quarantined_and_reviewed() -> Result<()> {
        let t = tempfile::tempdir()?;
        let root = t.path().join("root");
        fs::create_dir(&root)?;
        let home = Home::open(Some(t.path().join("state")))?;
        let folder = home.add("test", &root, Policy::default())?;
        let id = home.fingerprint()?;
        let open = || {
            Index::open(
                &home,
                folder.clone(),
                id.clone(),
                pool(1)?,
                Arc::new(AtomicBool::new(false)),
            )
        };
        let mut before = open()?;
        fs::write(root.join("a"), b"hello")?;
        before.scan(None, false)?;
        home.backup("test")?;
        drop(before);
        fs::write(home.db(&folder), b"invalid SQLite database")?;
        assert!(open().is_err());
        let saved = home.repair("test")?;
        assert_eq!(
            fs::read(saved.join(home.db(&folder).file_name().unwrap()))?,
            b"invalid SQLite database"
        );
        let mut after = open()?;
        after.scan(None, false)?;
        assert_eq!(after.summary()?.files, 1);
        assert!(after.page("peer", 0, None).is_err());
        let review = after.review.clone().unwrap();
        assert_eq!(review.reason, "recovery");
        after.approve(&review.token)?;
        assert_eq!(after.page("peer", 0, None)?.0.len(), 1);
        Ok(())
    }
}
