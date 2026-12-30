use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Component, Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(super) const MANIFEST: &str = ".marshal-install/manifest.json";

pub(super) fn safe_path(root: &Path, rel: &str) -> Result<PathBuf> {
    ensure!(
        !rel.is_empty()
            && !rel.contains(['\\', ':'])
            && Path::new(rel)
                .components()
                .all(|p| matches!(p, Component::Normal(_) | Component::CurDir))
            && rel != ".",
        "Invalid destination: {rel}"
    );
    let mut path = root.to_owned();
    for part in Path::new(rel).components() {
        path.push(part);
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err.into()),
        };
        let linked = meta.is_symlink();
        #[cfg(windows)]
        let linked =
            linked || std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0;
        ensure!(
            !linked,
            "Linked destination requires manual review: {}",
            path.display()
        );
        if meta.is_file() {
            #[cfg(unix)]
            let links = std::os::unix::fs::MetadataExt::nlink(&meta);
            #[cfg(windows)]
            let links = fs::File::open(&path)?
                .metadata()?
                .number_of_links()
                .unwrap_or(1);
            #[cfg(any(unix, windows))]
            ensure!(
                links == 1,
                "Hard-linked destination requires manual review: {}",
                path.display()
            );
        }
    }
    Ok(path)
}

pub(super) fn read(path: &Path) -> Result<Option<Vec<u8>>> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "Invalid file: {}", path.display());
    ensure!(
        meta.len() <= 4 * 1024 * 1024,
        "File exceeds 4 MiB limit: {}",
        path.display()
    );
    use std::io::Read;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

const LOCK: &str = ".marshal-install/lock";
const JOURNAL: &str = ".marshal-install/journal.json";

/// An operating-system lock, so that a crashed run never leaves the installer blocked.
pub(super) struct Lock {
    path: PathBuf,
    _file: File,
}

impl Lock {
    pub(super) fn acquire(root: &Path, apply: bool) -> Result<Option<Self>> {
        let path = safe_path(root, LOCK)?;
        let busy = || {
            anyhow::anyhow!(
                "Another Marshal installer run is active in {}; retry when it finishes",
                root.display()
            )
        };
        if !apply {
            // A preview must not read files that another run is changing.
            if let Ok(file) = File::open(&path) {
                match file.try_lock_shared() {
                    Ok(()) => {}
                    Err(fs::TryLockError::WouldBlock) => return Err(busy()),
                    Err(fs::TryLockError::Error(error)) => return Err(error.into()),
                }
            }
            ensure!(
                !safe_path(root, JOURNAL)?.try_exists()?,
                "An interrupted run needs recovery; repeat the command with its apply option to restore the files"
            );
            return Ok(None);
        }
        fs::create_dir_all(root.join(".marshal-install"))?;
        loop {
            let mut options = OpenOptions::new();
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let file = options
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)?;
            match file.try_lock() {
                Ok(()) => {}
                Err(fs::TryLockError::WouldBlock) => return Err(busy()),
                Err(fs::TryLockError::Error(error)) => return Err(error.into()),
            }
            // The previous holder removes the file on exit. Lock the file that the path names now.
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let current = fs::metadata(&path)
                    .map(|meta| (meta.dev(), meta.ino()))
                    .ok();
                let held = file.metadata().map(|meta| (meta.dev(), meta.ino())).ok();
                if current.is_none() || current != held {
                    continue;
                }
            }
            recover(root)?;
            return Ok(Some(Self { path, _file: file }));
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Remove the file while the lock is still held, then leave no empty directory.
        let _ = fs::remove_file(&self.path);
        if let Some(parent) = self.path.parent() {
            let _ = fs::remove_dir(parent);
        }
    }
}

#[derive(Debug)]
pub(super) struct Change {
    pub path: String,
    pub before: Option<Vec<u8>>,
    pub after: Option<Vec<u8>>,
}

/// File content in the journal: text where possible, to keep the journal small and readable.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Blob {
    Text(String),
    Bytes(Vec<u8>),
}

impl Blob {
    fn new(data: &[u8]) -> Self {
        match std::str::from_utf8(data) {
            Ok(text) => Self::Text(text.to_owned()),
            Err(_) => Self::Bytes(data.to_vec()),
        }
    }
    fn bytes(self) -> Vec<u8> {
        match self {
            Self::Text(text) => text.into_bytes(),
            Self::Bytes(bytes) => bytes,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Entry {
    path: String,
    before: Option<Blob>,
    after: Option<Blob>,
}

fn write(root: &Path, rel: &str, content: Option<&[u8]>, existed: bool) -> Result<()> {
    let path = safe_path(root, rel)?;
    let Some(content) = content else {
        fs::remove_file(&path)?;
        // Leave no empty directory behind. A directory with other content stays.
        let mut parent = path.parent();
        while let Some(dir) = parent.filter(|dir| *dir != root && dir.starts_with(root)) {
            if fs::remove_dir(dir).is_err() {
                break;
            }
            parent = dir.parent();
        }
        return Ok(());
    };
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Invalid destination: {rel}"))?;
    fs::create_dir_all(parent)?;
    let mut temporary = NamedTempFile::new_in(parent)?;
    temporary.write_all(content)?;
    if existed {
        temporary
            .as_file()
            .set_permissions(fs::metadata(&path)?.permissions())?;
    } else {
        // Instructions are not secrets. Other accounts and containers must be able to read them.
        #[cfg(unix)]
        if !rel.starts_with(".marshal-install/") {
            use std::os::unix::fs::PermissionsExt;
            temporary
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o644))?;
        }
    }
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

impl Change {
    pub(super) fn verb(&self) -> &'static str {
        match (&self.before, &self.after) {
            (_, None) => "remove",
            (None, Some(_)) => "create",
            _ => "update",
        }
    }
    fn apply(&self, root: &Path, undo: bool) -> Result<()> {
        let path = safe_path(root, &self.path)?;
        let (before, after) = if undo {
            (&self.after, &self.before)
        } else {
            (&self.before, &self.after)
        };
        if &read(&path)? != before {
            if undo {
                bail!("Concurrent edit prevents rollback");
            }
            bail!("File changed since preview: {}", self.path);
        }
        if before == after {
            return Ok(());
        }
        write(root, &self.path, after.as_deref(), before.is_some())
    }
}

/// Restore the files of a run that stopped between its first write and its last.
fn recover(root: &Path) -> Result<()> {
    let journal = safe_path(root, JOURNAL)?;
    let Some(bytes) = read(&journal)? else {
        return Ok(());
    };
    // A journal that was cut off while it was written precedes every change.
    let entries: Vec<Entry> = serde_json::from_slice(&bytes).unwrap_or_default();
    let mut restored = 0;
    for entry in entries.into_iter().rev() {
        let before = entry.before.map(Blob::bytes);
        let after = entry.after.map(Blob::bytes);
        let current = read(&safe_path(root, &entry.path)?)?;
        if current == before {
            continue;
        }
        ensure!(
            current == after,
            "An interrupted run left {} in an unexpected state; reconcile it, then remove {}",
            entry.path,
            journal.display()
        );
        write(root, &entry.path, before.as_deref(), after.is_some())?;
        restored += 1;
    }
    fs::remove_file(&journal)?;
    eprintln!("Recovered an interrupted installer run; restored {restored} file(s).");
    Ok(())
}

/// Apply every change or none. The journal covers a process that dies in between.
pub(super) fn commit(root: &Path, changes: &[Change]) -> Result<()> {
    let entries: Vec<Entry> = changes
        .iter()
        .map(|change| Entry {
            path: change.path.clone(),
            before: change.before.as_deref().map(Blob::new),
            after: change.after.as_deref().map(Blob::new),
        })
        .collect();
    let journal = safe_path(root, JOURNAL)?;
    let directory = journal.parent().expect("journal inside its directory");
    // The state path may be occupied by a file. Then the first change fails and nothing is written.
    let journaled = fs::create_dir_all(directory).is_ok();
    if journaled {
        let mut temporary = NamedTempFile::new_in(directory)?;
        serde_json::to_writer(&mut temporary, &entries)?;
        temporary.as_file().sync_all()?;
        temporary.persist(&journal)?;
    }
    let finish = || {
        if journaled {
            let _ = fs::remove_file(&journal);
            let _ = fs::remove_dir(directory);
        }
    };
    for (i, change) in changes.iter().enumerate() {
        if let Err(error) = change.apply(root, false) {
            let mut failures = vec![];
            for done in changes[..i].iter().rev() {
                if done.before != done.after
                    && let Err(rollback) = done.apply(root, true)
                {
                    failures.push(format!("{}: {rollback}", done.path));
                }
            }
            // An incomplete rollback keeps its journal for the next run.
            ensure!(
                failures.is_empty(),
                "Rollback incomplete; manual recovery required: {}",
                failures.join("; ")
            );
            finish();
            return Err(error);
        }
    }
    finish();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_paths_reject_traversal() {
        let dir = tempfile::tempdir().unwrap();
        for path in [
            "../elsewhere",
            "/absolute",
            "C:/outside",
            ".agents/../outside",
            "back\\slash",
        ] {
            assert!(safe_path(dir.path(), path).is_err(), "{path}");
        }
    }

    fn create(path: &str) -> Change {
        Change {
            path: path.into(),
            before: None,
            after: Some(vec![1]),
        }
    }

    #[test]
    fn concurrent_edit_after_plan_is_preserved() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("AGENTS.md"), "later").unwrap();
        assert!(commit(dir.path(), &[create("AGENTS.md")]).is_err());
        assert_eq!(fs::read(dir.path().join("AGENTS.md")).unwrap(), b"later");
    }

    #[test]
    fn ordinary_write_failure_rolls_back_all_agent_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("file"), "existing").unwrap();
        assert!(commit(dir.path(), &[create("first"), create("file/second")]).is_err());
        assert!(!dir.path().join("first").exists());
    }

    #[test]
    fn manifest_failure_rolls_back_content() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".marshal-install"), "existing").unwrap();
        assert!(commit(dir.path(), &[create("AGENTS.md"), create(MANIFEST)]).is_err());
        assert!(!dir.path().join("AGENTS.md").exists());
    }
}
