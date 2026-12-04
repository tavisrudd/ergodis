//! Atomic durable publication for one bounded external-proposer session.

use super::{
    ProposalIdempotencyKey, ProposalRevisionReservation, ProposalRole, ProposalSession,
    ProposalSessionError, ProposalSessionReservation, ProposalTicketSpec,
};
use serde::{de::DeserializeOwned, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

const SNAPSHOT_FILE: &str = "session.json";
const MAX_SNAPSHOT_BYTES: u64 = 4 * 1024 * 1024;
const MAX_STALE_TEMP_FILES: usize = 16;

#[derive(Debug, thiserror::Error)]
pub enum ProposalSessionStoreError {
    #[error("proposal-session store I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("proposal-session store JSON failed: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Session(#[from] ProposalSessionError),
    #[error("proposal-session store is malformed or incompatible")]
    InvalidStore,
    #[error("proposal-session store is poisoned after an ambiguous durable write")]
    Poisoned,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProposalSessionTerminal {
    Settled,
    Cancelled,
}

pub struct ProposalSessionStore {
    root: PathBuf,
    session: ProposalSession,
    temp_sequence: u64,
    poisoned: bool,
}

impl ProposalSessionStore {
    pub fn create(
        root: &Path,
        session: ProposalSession,
    ) -> Result<Self, ProposalSessionStoreError> {
        fs::create_dir(root)?;
        fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
        write_create_atomic(root, 0, &session.snapshot())?;
        sync_directory(root)?;
        if let Some(parent) = root.parent().filter(|path| !path.as_os_str().is_empty()) {
            sync_directory(parent)?;
        }
        Ok(Self {
            root: root.to_path_buf(),
            session,
            temp_sequence: 1,
            poisoned: false,
        })
    }

    pub fn open(
        root: &Path,
        expected_session_binding: [u8; 32],
        expected_source_fingerprint: [u8; 32],
        now_ms: u64,
    ) -> Result<Self, ProposalSessionStoreError> {
        validate_private_directory(root)?;
        let mut stale_temps = 0_usize;
        let own_temp_prefix = format!(".tmp-{}-", std::process::id());
        let mut next_temp_sequence = 1_u64;
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| ProposalSessionStoreError::InvalidStore)?;
            if name.starts_with(".tmp-") {
                stale_temps += 1;
                if stale_temps > MAX_STALE_TEMP_FILES || !entry.file_type()?.is_file() {
                    return Err(ProposalSessionStoreError::InvalidStore);
                }
                if let Some(suffix) = name.strip_prefix(&own_temp_prefix) {
                    let sequence = u64::from_str_radix(suffix, 16)
                        .map_err(|_| ProposalSessionStoreError::InvalidStore)?;
                    next_temp_sequence = next_temp_sequence.max(
                        sequence
                            .checked_add(1)
                            .ok_or(ProposalSessionStoreError::InvalidStore)?,
                    );
                }
            } else if name != SNAPSHOT_FILE || !entry.file_type()?.is_file() {
                return Err(ProposalSessionStoreError::InvalidStore);
            }
        }
        let snapshot = read_bounded_json(&root.join(SNAPSHOT_FILE), MAX_SNAPSHOT_BYTES)?;
        let session = ProposalSession::restore(snapshot, now_ms)?;
        if session.session_binding() != expected_session_binding
            || session.source_fingerprint() != expected_source_fingerprint
        {
            return Err(ProposalSessionStoreError::InvalidStore);
        }
        Ok(Self {
            root: root.to_path_buf(),
            session,
            temp_sequence: next_temp_sequence,
            poisoned: false,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn session(&self) -> Result<&ProposalSession, ProposalSessionStoreError> {
        self.ensure_healthy()?;
        Ok(&self.session)
    }

    pub fn reserve(
        &mut self,
        spec: ProposalTicketSpec,
        now_ms: u64,
    ) -> Result<ProposalSessionReservation, ProposalSessionStoreError> {
        self.ensure_healthy()?;
        let result = self.session.reserve(spec, now_ms)?;
        if result == ProposalSessionReservation::Created {
            self.persist()?;
        }
        Ok(result)
    }

    pub fn reserve_revision(
        &mut self,
        canonical_payload_blake3: [u8; 32],
        role: ProposalRole,
        now_ms: u64,
    ) -> Result<ProposalRevisionReservation, ProposalSessionStoreError> {
        self.ensure_healthy()?;
        let result = self
            .session
            .reserve_revision(canonical_payload_blake3, role, now_ms)?;
        if result == ProposalRevisionReservation::Created {
            self.persist()?;
        }
        Ok(result)
    }

    pub fn settle(
        &mut self,
        key: ProposalIdempotencyKey,
        now_ms: u64,
    ) -> Result<bool, ProposalSessionStoreError> {
        self.transition(key, ProposalSessionTerminal::Settled, now_ms)
    }

    pub fn cancel(
        &mut self,
        key: ProposalIdempotencyKey,
        now_ms: u64,
    ) -> Result<bool, ProposalSessionStoreError> {
        self.transition(key, ProposalSessionTerminal::Cancelled, now_ms)
    }

    fn transition(
        &mut self,
        key: ProposalIdempotencyKey,
        terminal: ProposalSessionTerminal,
        now_ms: u64,
    ) -> Result<bool, ProposalSessionStoreError> {
        self.ensure_healthy()?;
        let changed = match terminal {
            ProposalSessionTerminal::Settled => self.session.settle(key, now_ms)?,
            ProposalSessionTerminal::Cancelled => self.session.cancel(key, now_ms)?,
        };
        if changed {
            self.persist()?;
        }
        Ok(changed)
    }

    fn persist(&mut self) -> Result<(), ProposalSessionStoreError> {
        let sequence = self.next_temp_sequence()?;
        if let Err(error) = write_replace_atomic(&self.root, sequence, &self.session.snapshot()) {
            self.poisoned = true;
            return Err(error);
        }
        Ok(())
    }

    fn next_temp_sequence(&mut self) -> Result<u64, ProposalSessionStoreError> {
        let sequence = self.temp_sequence;
        self.temp_sequence = self
            .temp_sequence
            .checked_add(1)
            .ok_or(ProposalSessionStoreError::InvalidStore)?;
        Ok(sequence)
    }

    fn ensure_healthy(&self) -> Result<(), ProposalSessionStoreError> {
        if self.poisoned {
            Err(ProposalSessionStoreError::Poisoned)
        } else {
            Ok(())
        }
    }
}

fn write_create_atomic(
    root: &Path,
    sequence: u64,
    value: &impl Serialize,
) -> Result<(), ProposalSessionStoreError> {
    let temporary = temporary_path(root, sequence);
    let destination = root.join(SNAPSHOT_FILE);
    write_temporary(&temporary, value)?;
    if let Err(error) = fs::hard_link(&temporary, &destination) {
        let _ = fs::remove_file(&temporary);
        return Err(error.into());
    }
    fs::remove_file(&temporary)?;
    sync_directory(root)?;
    Ok(())
}

fn write_replace_atomic(
    root: &Path,
    sequence: u64,
    value: &impl Serialize,
) -> Result<(), ProposalSessionStoreError> {
    let temporary = temporary_path(root, sequence);
    write_temporary(&temporary, value)?;
    if let Err(error) = fs::rename(&temporary, root.join(SNAPSHOT_FILE)) {
        let _ = fs::remove_file(&temporary);
        return Err(error.into());
    }
    sync_directory(root)?;
    Ok(())
}

fn write_temporary(path: &Path, value: &impl Serialize) -> Result<(), ProposalSessionStoreError> {
    let mut encoded = serde_json::to_vec(value)?;
    encoded.push(b'\n');
    if encoded.len() as u64 > MAX_SNAPSHOT_BYTES {
        return Err(ProposalSessionStoreError::InvalidStore);
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    file.write_all(&encoded)?;
    file.sync_all()?;
    Ok(())
}

fn read_bounded_json<T: DeserializeOwned>(
    path: &Path,
    maximum_bytes: u64,
) -> Result<T, ProposalSessionStoreError> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.len() > maximum_bytes
        || metadata.permissions().mode() & 0o077 != 0
    {
        return Err(ProposalSessionStoreError::InvalidStore);
    }
    let mut encoded = Vec::with_capacity(metadata.len() as usize);
    file.read_to_end(&mut encoded)?;
    if encoded.len() as u64 > maximum_bytes {
        return Err(ProposalSessionStoreError::InvalidStore);
    }
    Ok(serde_json::from_slice(&encoded)?)
}

fn validate_private_directory(path: &Path) -> Result<(), ProposalSessionStoreError> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
        return Err(ProposalSessionStoreError::InvalidStore);
    }
    Ok(())
}

fn sync_directory(path: &Path) -> Result<(), ProposalSessionStoreError> {
    File::open(path)?.sync_all()?;
    Ok(())
}

fn temporary_path(root: &Path, sequence: u64) -> PathBuf {
    root.join(format!(".tmp-{}-{sequence:016x}", std::process::id()))
}

#[cfg(test)]
mod tests;
