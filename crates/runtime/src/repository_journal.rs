//! Bounded cold replay image shared by persistent hosts. Replay validates every
//! command with the reference repository; it is not solver execution. The image
//! alone grants neither persistence nor authentication. Hosts commit it atomically.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::repository::{
    Command, MemoryRepository, ProjectionOptions, Receipt, RepositorySnapshot, RequestId,
    RunRepository,
};
use crate::run_record::RunId;

const MAGIC: &[u8; 8] = b"ERGREP01";
pub const MAX_JOURNAL_BYTES: usize = 16 << 20;
pub const MAX_COMMAND_BYTES: usize = 16 << 10;
const MAX_EVENTS: u32 = 1024;
const HEADER: usize = 28;
const HASH: usize = 32;

#[derive(Debug, Error)]
pub enum Error {
    #[error("invalid repository image framing or checksum")]
    Frame,
    #[error("repository replay limit exceeded (16 MiB / 1024 events / 16 KiB command)")]
    Bounds,
    #[error("invalid repository command: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Repository(#[from] crate::repository::Error),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub request: RequestId,
    pub command: Command,
}

pub struct Journal {
    bytes: Vec<u8>,
    events: u32,
    model: MemoryRepository,
}

impl Journal {
    pub fn new(id: RunId) -> Self {
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(id.as_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        let hash = Sha256::digest(&bytes);
        bytes.extend_from_slice(&hash);
        Self {
            bytes,
            events: 0,
            model: MemoryRepository::new(id),
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_JOURNAL_BYTES {
            return Err(Error::Bounds);
        }
        if bytes.len() < HEADER + HASH || &bytes[..8] != MAGIC {
            return Err(Error::Frame);
        }
        let end = bytes.len() - HASH;
        if Sha256::digest(&bytes[..end])[..] != bytes[end..] {
            return Err(Error::Frame);
        }
        let id = RunId::new(uuid::Uuid::from_slice(&bytes[8..24]).map_err(|_| Error::Frame)?)
            .map_err(|_| Error::Frame)?;
        let events = u32::from_le_bytes(bytes[24..28].try_into().map_err(|_| Error::Frame)?);
        if events > MAX_EVENTS {
            return Err(Error::Bounds);
        }
        let mut model = MemoryRepository::new(id);
        let mut pos = HEADER;
        for _ in 0..events {
            if end - pos < 5 {
                return Err(Error::Frame);
            }
            let kind = bytes[pos];
            let len = u32::from_le_bytes(
                bytes[pos + 1..pos + 5]
                    .try_into()
                    .map_err(|_| Error::Frame)?,
            ) as usize;
            pos += 5;
            if len > end - pos {
                return Err(Error::Frame);
            }
            let entry = &bytes[pos..pos + len];
            match kind {
                0 => {
                    model.publish_bundle(entry)?;
                }
                1 => {
                    let request = Self::request(entry)?;
                    // Images contain successful, non-replayed commands only.
                    if model.apply(request.request, request.command)?.replayed {
                        return Err(Error::Frame);
                    }
                }
                _ => return Err(Error::Frame),
            }
            pos += len;
        }
        if pos != end {
            return Err(Error::Frame);
        }
        Ok(Self {
            bytes: bytes.to_vec(),
            events,
            model,
        })
    }

    fn request(bytes: &[u8]) -> Result<Request, Error> {
        if bytes.len() > MAX_COMMAND_BYTES {
            return Err(Error::Bounds);
        }
        Ok(serde_json::from_slice(bytes)?)
    }

    fn admit(&self, len: usize) -> Result<(), Error> {
        if self.events >= MAX_EVENTS
            || self
                .bytes
                .len()
                .checked_add(5)
                .and_then(|n| n.checked_add(len))
                .is_none_or(|n| n > MAX_JOURNAL_BYTES)
        {
            return Err(Error::Bounds);
        }
        Ok(())
    }

    fn append(&mut self, kind: u8, bytes: &[u8]) {
        self.bytes.truncate(self.bytes.len() - HASH);
        self.bytes.push(kind);
        self.bytes
            .extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        self.bytes.extend_from_slice(bytes);
        self.events += 1;
        self.bytes[24..28].copy_from_slice(&self.events.to_le_bytes());
        let hash = Sha256::digest(&self.bytes);
        self.bytes.extend_from_slice(&hash);
    }

    pub fn publish_bundle(&mut self, bytes: &[u8]) -> Result<(), Error> {
        // Exact upload retries do not consume replay capacity.
        let mut pos = HEADER;
        for _ in 0..self.events {
            let kind = self.bytes[pos];
            let len = u32::from_le_bytes(
                self.bytes[pos + 1..pos + 5]
                    .try_into()
                    .expect("validated image"),
            ) as usize;
            pos += 5;
            if kind == 0 && &self.bytes[pos..pos + len] == bytes {
                return Ok(());
            }
            pos += len;
        }
        self.admit(bytes.len())?;
        self.model.publish_bundle(bytes)?;
        self.append(0, bytes);
        Ok(())
    }

    pub fn apply_json(&mut self, json: &str) -> Result<Receipt, Error> {
        let request = Self::request(json.as_bytes())?;
        let canonical = serde_json::to_vec(&request)?;
        // Query historical receipt first so retry works even at the storage cap.
        if let Some(receipt) = self.model.receipt(request.request, &request.command)? {
            return Ok(receipt);
        }
        if canonical.len() > MAX_COMMAND_BYTES {
            return Err(Error::Bounds);
        }
        self.admit(canonical.len())?;
        let receipt = self.model.apply(request.request, request.command)?;
        self.append(1, &canonical);
        Ok(receipt)
    }

    pub fn snapshot(&self, options: ProjectionOptions) -> RepositorySnapshot {
        self.model.snapshot(options)
    }
    pub fn export_bundle(&self) -> Result<Vec<u8>, Error> {
        Ok(self.model.export_bundle()?)
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Exact JSON counters, including values beyond JavaScript's integer range.
pub(crate) mod decimal {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(value: &u64, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&value.to_string())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
        let s = String::deserialize(d)?;
        let n: u64 = s.parse().map_err(serde::de::Error::custom)?;
        if n.to_string() != s {
            return Err(serde::de::Error::custom(
                "expected canonical decimal string",
            ));
        }
        Ok(n)
    }
}
pub(crate) mod optional_decimal {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(value: &Option<u64>, s: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(n) => s.serialize_some(&n.to_string()),
            None => s.serialize_none(),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|s| {
                let n: u64 = s.parse().map_err(serde::de::Error::custom)?;
                if n.to_string() != s {
                    return Err(serde::de::Error::custom(
                        "expected canonical decimal string",
                    ));
                }
                Ok(n)
            })
            .transpose()
    }
}
