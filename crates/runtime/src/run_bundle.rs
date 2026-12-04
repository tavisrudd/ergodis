//! Bounded offline transport for immutable run specifications, records, and
//! exact content blobs.
//!
//! A bundle is a read-only view and may have unresolved dependencies.
//! It has no filesystem, execution, repository, or evidence
//! authority. Parsing checks identities of included material only.

use std::collections::{BTreeMap, BTreeSet};

use thiserror::Error;

use crate::run_record::{ContentId, ContentRef, RecordPayload, ReferenceKind, RunRecord, RunSpec};

const MAGIC: &[u8; 8] = b"ERGBND01";
const VERSION: u32 = 1;
const HARD_MAX_BYTES: usize = 16 << 20;
const HARD_MAX_ITEM_BYTES: usize = 4 << 20;
const HARD_MAX_ENTRIES: usize = 512;
const MAX_FORMAT_BYTES: usize = 96;

/// Caller-selected resource bounds, rejected when they exceed portable caps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BundleLimits {
    pub max_total_bytes: usize,
    pub max_item_bytes: usize,
    pub max_entries: usize,
}

impl Default for BundleLimits {
    fn default() -> Self {
        Self {
            max_total_bytes: HARD_MAX_BYTES,
            max_item_bytes: HARD_MAX_ITEM_BYTES,
            max_entries: HARD_MAX_ENTRIES,
        }
    }
}

/// Borrowed entry accepted by the canonical encoder.
pub enum BundleEntry<'a> {
    Spec(&'a RunSpec),
    Record(&'a RunRecord),
    Blob(&'a ContentRef, &'a [u8]),
}

/// Plain count summary; it makes no completeness or verification claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BundleManifest {
    pub specs: usize,
    pub records: usize,
    pub blobs: usize,
}

/// Explicit unresolved links in an otherwise structurally valid partial view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingDependencies {
    pub specs: Vec<ContentId>,
    pub parents: Vec<ContentId>,
    pub content: Vec<ContentRef>,
}

/// Parsed metadata plus zero-copy blob slices borrowed from the input frame.
pub struct Bundle<'a> {
    specs: BTreeMap<ContentId, RunSpec>,
    records: BTreeMap<ContentId, RunRecord>,
    blobs: BTreeMap<ContentRef, &'a [u8]>,
}

impl<'a> Bundle<'a> {
    /// Parse all included entries, checking framing, bounds, and identities.
    pub fn parse(bytes: &'a [u8], limits: BundleLimits) -> Result<Self, Error> {
        validate_limits(limits)?;
        if bytes.len() > limits.max_total_bytes || bytes.len() < 16 || &bytes[..8] != MAGIC {
            return Err(Error::Frame);
        }
        let mut reader = Reader::new(&bytes[8..]);
        if reader.u32()? != VERSION {
            return Err(Error::Frame);
        }
        let count = usize::try_from(reader.u32()?).map_err(|_| Error::Bounds)?;
        if count > limits.max_entries {
            return Err(Error::Bounds);
        }
        let mut specs = BTreeMap::new();
        let mut records = BTreeMap::new();
        let mut blobs = BTreeMap::new();
        let mut ids = BTreeSet::new();
        let mut run_sequences = BTreeMap::new();
        for _ in 0..count {
            let tag = reader.u8()?;
            let id = ContentId::from_bytes(reader.array()?);
            let payload = reader.item(limits.max_item_bytes)?;
            if !ids.insert(id) {
                return Err(Error::Duplicate);
            }
            match tag {
                1 => {
                    let spec =
                        RunSpec::decode_expected(payload, id).map_err(|_| Error::Identity)?;
                    specs.insert(id, spec);
                }
                2 => {
                    let record =
                        RunRecord::decode_expected(payload, id).map_err(|_| Error::Identity)?;
                    let key = (record.run_id(), record.sequence());
                    if run_sequences.insert(key, id).is_some() {
                        return Err(Error::Duplicate);
                    }
                    records.insert(id, record);
                }
                3 => {
                    let reference = decode_reference(&mut reader)?;
                    reference
                        .verify_bytes(payload)
                        .map_err(|_| Error::Identity)?;
                    if reference.id() != id || blobs.insert(reference, payload).is_some() {
                        return Err(Error::Duplicate);
                    }
                }
                _ => return Err(Error::Frame),
            }
        }
        if !reader.done() {
            return Err(Error::Frame);
        }
        let bundle = Self {
            specs,
            records,
            blobs,
        };
        bundle.check_included_parents()?;
        Ok(bundle)
    }

    /// Deterministically frame bounded borrowed entries in caller order without
    /// copying blob inputs before the final caller-owned frame allocation.
    pub fn encode(entries: &[BundleEntry<'_>], limits: BundleLimits) -> Result<Vec<u8>, Error> {
        validate_limits(limits)?;
        if entries.len() > limits.max_entries || 16 > limits.max_total_bytes {
            return Err(Error::Bounds);
        }
        // Admit aggregate sizes before hashing even the first borrowed blob.
        // Small spec/record encodings are independently bounded metadata.
        let mut total = 16usize;
        for entry in entries {
            let (payload, trailing) = match entry {
                BundleEntry::Spec(spec) => (spec.encode().len(), 0),
                BundleEntry::Record(record) => (record.encode().len(), 0),
                BundleEntry::Blob(reference, bytes) => {
                    (bytes.len(), encoded_reference_len(reference)?)
                }
            };
            if payload > limits.max_item_bytes {
                return Err(Error::Bounds);
            }
            total = total
                .checked_add(37)
                .and_then(|n| n.checked_add(payload))
                .and_then(|n| n.checked_add(trailing))
                .ok_or(Error::Bounds)?;
            if total > limits.max_total_bytes {
                return Err(Error::Bounds);
            }
        }
        validate_entries(entries)?;
        let mut out = Vec::new();
        out.try_reserve_exact(total).map_err(|_| Error::Bounds)?;
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for entry in entries {
            match entry {
                BundleEntry::Spec(spec) => {
                    let payload = spec.encode();
                    encode_item(&mut out, 1, spec.id(), &payload, 0, limits)?;
                }
                BundleEntry::Record(record) => {
                    let payload = record.encode();
                    encode_item(&mut out, 2, record.id(), &payload, 0, limits)?;
                }
                BundleEntry::Blob(reference, bytes) => {
                    let metadata = encoded_reference_len(reference)?;
                    encode_item(&mut out, 3, reference.id(), bytes, metadata, limits)?;
                    encode_reference(reference, &mut out);
                }
            }
        }
        Ok(out)
    }

    #[must_use]
    pub fn spec(&self, id: ContentId) -> Option<&RunSpec> {
        self.specs.get(&id)
    }
    #[must_use]
    pub fn record(&self, id: ContentId) -> Option<&RunRecord> {
        self.records.get(&id)
    }
    #[must_use]
    pub fn content(&self, reference: &ContentRef) -> Option<&'a [u8]> {
        self.blobs.get(reference).copied()
    }
    pub fn records(&self) -> impl Iterator<Item = (&ContentId, &RunRecord)> {
        self.records.iter()
    }

    /// Borrow entries for bounded re-encoding without copying blob payloads.
    pub fn entries(&self) -> impl Iterator<Item = BundleEntry<'_>> {
        self.specs
            .values()
            .map(BundleEntry::Spec)
            .chain(self.records.values().map(BundleEntry::Record))
            .chain(
                self.blobs
                    .iter()
                    .map(|(reference, bytes)| BundleEntry::Blob(reference, bytes)),
            )
    }
    #[must_use]
    pub fn manifest(&self) -> BundleManifest {
        BundleManifest {
            specs: self.specs.len(),
            records: self.records.len(),
            blobs: self.blobs.len(),
        }
    }

    /// Return unresolved links; absence is diagnostic, never an implicit error.
    #[must_use]
    pub fn missing_dependencies(&self) -> MissingDependencies {
        let mut specs = BTreeSet::new();
        let mut parents = BTreeSet::new();
        let mut content = BTreeSet::new();
        for record in self.records.values() {
            if !self.specs.contains_key(&record.spec()) {
                specs.insert(record.spec());
            }
            if let Some(parent) = record.predecessor() {
                if !self.records.contains_key(&parent) {
                    parents.insert(parent);
                }
            }
            if let RecordPayload::Fork {
                parent_boundary, ..
            } = record.payload()
            {
                if !self.records.contains_key(parent_boundary) {
                    parents.insert(*parent_boundary);
                }
            }
            collect_payload_refs(record.payload(), &mut content);
        }
        for spec in self.specs.values() {
            for reference in [
                spec.model(),
                spec.query(),
                spec.representation(),
                spec.semantics(),
            ] {
                if !self.blobs.contains_key(reference) {
                    content.insert(reference.clone());
                }
            }
            for reference in spec.packages() {
                if !self.blobs.contains_key(reference) {
                    content.insert(reference.clone());
                }
            }
        }
        content.retain(|reference| !self.blobs.contains_key(reference));
        MissingDependencies {
            specs: specs.into_iter().collect(),
            parents: parents.into_iter().collect(),
            content: content.into_iter().collect(),
        }
    }

    fn check_included_parents(&self) -> Result<(), Error> {
        for record in self.records.values() {
            let parent = match record.predecessor() {
                Some(id) => self.records.get(&id),
                None => match record.payload() {
                    RecordPayload::Fork {
                        parent_boundary, ..
                    } => self.records.get(parent_boundary),
                    _ => None,
                },
            };
            if let Some(parent) = parent {
                record.check_parent(parent).map_err(|_| Error::Parent)?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("invalid bundle framing or unsupported schema")]
    Frame,
    #[error("bundle resource limit exceeded")]
    Bounds,
    #[error("duplicate or conflicting bundle identity")]
    Duplicate,
    #[error("included entry does not match its declared content identity")]
    Identity,
    #[error("included parent record does not bind the child")]
    Parent,
}

fn validate_limits(limits: BundleLimits) -> Result<(), Error> {
    if limits.max_total_bytes == 0
        || limits.max_item_bytes == 0
        || limits.max_entries == 0
        || limits.max_total_bytes > HARD_MAX_BYTES
        || limits.max_item_bytes > HARD_MAX_ITEM_BYTES
        || limits.max_entries > HARD_MAX_ENTRIES
    {
        Err(Error::Bounds)
    } else {
        Ok(())
    }
}
fn encode_item(
    out: &mut Vec<u8>,
    tag: u8,
    id: ContentId,
    payload: &[u8],
    trailing: usize,
    limits: BundleLimits,
) -> Result<(), Error> {
    let total = out
        .len()
        .checked_add(1 + 32 + 4)
        .and_then(|value| value.checked_add(payload.len()))
        .and_then(|value| value.checked_add(trailing))
        .ok_or(Error::Bounds)?;
    if payload.len() > limits.max_item_bytes || total > limits.max_total_bytes {
        return Err(Error::Bounds);
    }
    out.push(tag);
    out.extend_from_slice(id.as_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    if out.len() > limits.max_total_bytes {
        return Err(Error::Bounds);
    }
    Ok(())
}
fn validate_entries(entries: &[BundleEntry<'_>]) -> Result<(), Error> {
    let mut ids = BTreeSet::new();
    let mut records = BTreeMap::new();
    let mut run_sequences = BTreeMap::new();
    for entry in entries {
        let id = match entry {
            BundleEntry::Spec(spec) => spec.id(),
            BundleEntry::Record(record) => {
                let id = record.id();
                let key = (record.run_id(), record.sequence());
                if run_sequences.insert(key, id).is_some() {
                    return Err(Error::Duplicate);
                }
                records.insert(id, record);
                id
            }
            BundleEntry::Blob(reference, bytes) => {
                reference.verify_bytes(bytes).map_err(|_| Error::Identity)?;
                reference.id()
            }
        };
        if !ids.insert(id) {
            return Err(Error::Duplicate);
        }
    }
    for record in records.values() {
        let parent = match record.predecessor() {
            Some(id) => records.get(&id),
            None => match record.payload() {
                RecordPayload::Fork {
                    parent_boundary, ..
                } => records.get(parent_boundary),
                _ => None,
            },
        };
        if let Some(parent) = parent {
            record.check_parent(parent).map_err(|_| Error::Parent)?;
        }
    }
    Ok(())
}
fn encoded_reference_len(reference: &ContentRef) -> Result<usize, Error> {
    (1usize)
        .checked_add(2)
        .and_then(|value| value.checked_add(reference.format().len()))
        .and_then(|value| value.checked_add(32))
        .ok_or(Error::Bounds)
}
fn collect_payload_refs(payload: &RecordPayload, output: &mut BTreeSet<ContentRef>) {
    match payload {
        RecordPayload::Start {
            source_state,
            snapshot,
            evidence,
        }
        | RecordPayload::Fork {
            source_state,
            snapshot,
            evidence,
            ..
        } => {
            output.insert(source_state.clone());
            if let Some(snapshot) = snapshot {
                output.insert(snapshot.clone());
            }
            for value in evidence {
                output.insert(value.clone());
            }
        }
        RecordPayload::Update {
            source_state,
            event,
            snapshot,
            evidence,
        } => {
            output.insert(source_state.clone());
            output.insert(event.clone());
            if let Some(snapshot) = snapshot {
                output.insert(snapshot.clone());
            }
            for value in evidence {
                output.insert(value.clone());
            }
        }
    }
}
fn encode_reference(reference: &ContentRef, out: &mut Vec<u8>) {
    out.push(reference.kind() as u8);
    out.extend_from_slice(&(reference.format().len() as u16).to_le_bytes());
    out.extend_from_slice(reference.format().as_bytes());
    out.extend_from_slice(reference.id().as_bytes());
}
fn decode_reference(reader: &mut Reader<'_>) -> Result<ContentRef, Error> {
    let kind = ReferenceKind::decode(reader.u8()?).map_err(|_| Error::Frame)?;
    let length = usize::from(reader.u16()?);
    if length == 0 || length > MAX_FORMAT_BYTES {
        return Err(Error::Frame);
    }
    let format = std::str::from_utf8(reader.take(length)?)
        .map_err(|_| Error::Frame)?
        .to_owned();
    ContentRef::from_parts(kind, format, ContentId::from_bytes(reader.array()?))
        .map_err(|_| Error::Frame)
}
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
    fn take(&mut self, length: usize) -> Result<&'a [u8], Error> {
        let end = self.at.checked_add(length).ok_or(Error::Frame)?;
        let value = self.bytes.get(self.at..end).ok_or(Error::Frame)?;
        self.at = end;
        Ok(value)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.take(N)?.try_into().map_err(|_| Error::Frame)
    }
    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn item(&mut self, max: usize) -> Result<&'a [u8], Error> {
        let length = usize::try_from(self.u32()?).map_err(|_| Error::Bounds)?;
        if length > max {
            return Err(Error::Bounds);
        }
        self.take(length)
    }
    fn done(&self) -> bool {
        self.at == self.bytes.len()
    }
}
