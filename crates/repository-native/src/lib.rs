#![forbid(unsafe_code)]

//! Local Unix filesystem host for the portable repository image. All operations
//! are cold. Use a private directory on a local filesystem; no network-filesystem,
//! Windows, power-loss, multi-user authorization or executable recovery claim.
#![cfg(unix)]

use ergodis_runtime::{
    repository::{Persistence, ProjectionOptions, Receipt, RepositorySnapshot},
    repository_journal::{Journal, MAX_JOURNAL_BYTES},
    run_record::RunId,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("repository I/O failed before publication: {0}")]
    Io(#[from] io::Error),
    #[error(
        "repository publication outcome is uncertain: {0}; reopen and retry the exact request ID"
    )]
    Uncertain(io::Error),
    #[error(transparent)]
    Image(#[from] ergodis_runtime::repository_journal::Error),
    #[error("repository is missing, was replaced, or has unsafe paths/permissions")]
    Identity,
}

/// A repository handle carries no writer authority. Every mutation obtains the
/// filesystem lock, rereads current state and validates the caller's command.
pub struct FilesystemRepository {
    root: PathBuf,
    id: RunId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Candidate,
    Written,
    Synced,
    Replaced,
    Durable,
}

impl FilesystemRepository {
    /// Create a new private directory; an existing path is never overwritten.
    /// Parent directory must exist and be trusted by the caller.
    pub fn create(path: impl AsRef<Path>, id: RunId) -> Result<Self, Error> {
        let path = path.as_ref();
        fs::DirBuilder::new().mode(0o700).create(path)?;
        let root = Self::directory(path)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(root.join("writer.lock"))?;
        fs2::FileExt::lock_exclusive(&lock)?;
        lock.sync_all()?;
        Self::persist(&root, Journal::new(id).as_bytes(), |_| Ok(()))?;
        // Acknowledgement covers the new directory entry as well as its contents.
        File::open(root.parent().ok_or(Error::Identity)?)
            .map_err(Error::Uncertain)?
            .sync_all()
            .map_err(Error::Uncertain)?;
        Ok(Self { root, id })
    }

    /// Open only committed state. Orphan candidate files never become authority.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        let root = Self::directory(path.as_ref())?;
        let _lock = Self::lock(&root)?;
        let image = Self::load(&root)?;
        let id = image.snapshot(ProjectionOptions::default()).repository;
        Ok(Self { root, id })
    }

    fn directory(path: &Path) -> Result<PathBuf, Error> {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_dir() || meta.mode() & 0o077 != 0 {
            return Err(Error::Identity);
        }
        Ok(fs::canonicalize(path)?)
    }
    fn file(path: &Path, writable: bool) -> Result<File, Error> {
        let file = OpenOptions::new()
            .read(true)
            .write(writable)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 || meta.mode() & 0o077 != 0 {
            return Err(Error::Identity);
        }
        Ok(file)
    }
    fn lock(root: &Path) -> Result<File, Error> {
        Self::directory(root)?;
        let file = Self::file(&root.join("writer.lock"), true)?;
        // A fresh file description per operation also excludes independent
        // handles/threads in this process. No duplicated/shared lock handle.
        fs2::FileExt::lock_exclusive(&file)?;
        Ok(file) // Closing releases the advisory lock, including after a crash.
    }
    fn load(root: &Path) -> Result<Journal, Error> {
        let file = Self::file(&root.join("state.ergrep"), false)?;
        if file.metadata()?.len() > MAX_JOURNAL_BYTES as u64 {
            return Err(Error::Identity);
        }
        let mut bytes = Vec::new();
        file.take(MAX_JOURNAL_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        Ok(Journal::from_bytes(&bytes)?)
    }
    fn current(&self) -> Result<Journal, Error> {
        let journal = Self::load(&self.root)?;
        if journal.snapshot(ProjectionOptions::default()).repository != self.id {
            return Err(Error::Identity);
        }
        Ok(journal)
    }
    fn persist(
        root: &Path,
        bytes: &[u8],
        mut at: impl FnMut(Stage) -> io::Result<()>,
    ) -> Result<(), Error> {
        let mut replaced = false;
        let result = (|| -> io::Result<()> {
            let mut candidate = tempfile::Builder::new()
                .prefix("candidate-")
                .tempfile_in(root)?;
            at(Stage::Candidate)?;
            candidate.write_all(bytes)?;
            at(Stage::Written)?;
            candidate.as_file().sync_all()?;
            at(Stage::Synced)?;
            candidate
                .persist(root.join("state.ergrep"))
                .map_err(|e| e.error)?;
            replaced = true;
            at(Stage::Replaced)?;
            File::open(root)?.sync_all()?;
            at(Stage::Durable)?;
            Ok(())
        })();
        result.map_err(|e| {
            if replaced {
                Error::Uncertain(e)
            } else {
                Error::Io(e)
            }
        })
    }
    pub fn publish(&self, bytes: &[u8]) -> Result<Persistence, Error> {
        let _lock = Self::lock(&self.root)?;
        let mut journal = self.current()?;
        journal.publish_bundle(bytes)?;
        Self::persist(&self.root, journal.as_bytes(), |_| Ok(()))?;
        Ok(Persistence::RestartPersistent)
    }
    pub fn apply_json(&self, request: &str) -> Result<Receipt, Error> {
        self.apply_with(request, |_| Ok(()))
    }
    fn apply_with(
        &self,
        request: &str,
        at: impl FnMut(Stage) -> io::Result<()>,
    ) -> Result<Receipt, Error> {
        let _lock = Self::lock(&self.root)?;
        let mut journal = self.current()?;
        let mut receipt = journal.apply_json(request)?;
        // Even historical retries re-sync the image: an earlier caller may
        // have lost its reply after rename but before directory synchronization.
        Self::persist(&self.root, journal.as_bytes(), at)?;
        receipt.persistence = Persistence::RestartPersistent;
        Ok(receipt)
    }
    pub fn snapshot(&self, options: ProjectionOptions) -> Result<RepositorySnapshot, Error> {
        let _lock = Self::lock(&self.root)?;
        let journal = self.current()?;
        // Confirm the visible image and directory before promising restart retention,
        // including after another process died between rename and directory sync.
        Self::file(&self.root.join("state.ergrep"), false)?.sync_all()?;
        File::open(&self.root)?.sync_all()?;
        let mut snapshot = journal.snapshot(options);
        snapshot.persistence = Persistence::RestartPersistent;
        Ok(snapshot)
    }
    pub fn export_bundle(&self) -> Result<Vec<u8>, Error> {
        let _lock = Self::lock(&self.root)?;
        Ok(self.current()?.export_bundle()?)
    }
}

#[cfg(test)]
mod tests;
