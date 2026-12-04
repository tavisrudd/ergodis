//! Portable, immutable run boundaries and their bounded binary codec.
//!
//! This is history data only: it neither stores records nor replays execution.
//! A content ID detects changed bytes, not a publisher or mathematical proof.
//! Evidence references are claims; current verification is a separate action.

use std::{fmt, str::FromStr};

use ergodis_contract::SearchMode;
use sha2::{Digest as _, Sha256};
use thiserror::Error;
use uuid::{Uuid, Variant, Version};

const MAGIC: &[u8; 8] = b"ERGRUN01";
const SPEC_MAGIC: &[u8; 8] = b"ERGSPEC1";
const VERSION: u32 = 1;
const MAX_RECORD_BYTES: usize = 1 << 20;
const MAX_FORMAT_BYTES: usize = 96;
const MAX_PACKAGES: usize = 64;
const MAX_EVIDENCE: usize = 64;

/// A host-issued UUIDv7 identity for a durable run.
///
/// This portable layer validates IDs but never creates them, so it makes no
/// clock, RNG, uniqueness, or chronology claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct RunId(Uuid);

const _: () = assert!(std::mem::size_of::<RunId>() == 16 && std::mem::align_of::<RunId>() == 1);

impl RunId {
    pub fn new(value: Uuid) -> Result<Self, Error> {
        if value.get_variant() != Variant::RFC4122 || value.get_version() != Some(Version::SortRand)
        {
            return Err(Error::RunId);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 16] {
        self.0.as_bytes()
    }
}

impl fmt::Display for RunId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl FromStr for RunId {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::new(Uuid::parse_str(value).map_err(|_| Error::RunId)?)
    }
}

/// SHA-256 content identity. It is integrity-only, never a publisher identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct ContentId([u8; 32]);

const _: () =
    assert!(std::mem::size_of::<ContentId>() == 32 && std::mem::align_of::<ContentId>() == 1);

impl ContentId {
    /// Import an expected digest from an index or containing protocol.
    /// This constructs a claimed identity, not a checked record or authority.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn domain(domain: &[u8], bytes: &[u8]) -> Self {
        let mut hash = Sha256::new();
        hash.update(domain);
        hash.update([0]);
        hash.update(bytes);
        Self(hash.finalize().into())
    }
}

/// Meaning of exact referenced bytes. The kind is part of the content hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum ReferenceKind {
    Model = 1,
    Query = 2,
    Representation = 3,
    Semantics = 4,
    Package = 5,
    SourceState = 6,
    Event = 7,
    Snapshot = 8,
    Evidence = 9,
}

impl ReferenceKind {
    pub(crate) fn decode(value: u8) -> Result<Self, Error> {
        match value {
            1 => Ok(Self::Model),
            2 => Ok(Self::Query),
            3 => Ok(Self::Representation),
            4 => Ok(Self::Semantics),
            5 => Ok(Self::Package),
            6 => Ok(Self::SourceState),
            7 => Ok(Self::Event),
            8 => Ok(Self::Snapshot),
            9 => Ok(Self::Evidence),
            _ => Err(Error::Codec),
        }
    }
}

/// An exact content reference with semantic kind and adapter-defined format.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentRef {
    kind: ReferenceKind,
    format: String,
    id: ContentId,
}

impl ContentRef {
    pub fn new(
        kind: ReferenceKind,
        format: impl Into<String>,
        bytes: &[u8],
    ) -> Result<Self, Error> {
        let format = format.into();
        validate_format(&format)?;
        let id = content_id(kind, &format, bytes);
        Ok(Self { kind, format, id })
    }

    #[must_use]
    pub const fn kind(&self) -> ReferenceKind {
        self.kind
    }
    #[must_use]
    pub fn format(&self) -> &str {
        &self.format
    }
    #[must_use]
    pub const fn id(&self) -> ContentId {
        self.id
    }

    /// Check exact bytes against this claimed reference. A match establishes
    /// only content integrity; it does not verify an evidence claim.
    pub fn verify_bytes(&self, bytes: &[u8]) -> Result<(), Error> {
        if content_id(self.kind, &self.format, bytes) == self.id {
            Ok(())
        } else {
            Err(Error::Reference)
        }
    }

    pub(crate) fn from_parts(
        kind: ReferenceKind,
        format: String,
        id: ContentId,
    ) -> Result<Self, Error> {
        validate_format(&format)?;
        Ok(Self { kind, format, id })
    }
}

/// Immutable logical specification. Provenance labels and evidence are absent
/// by design: they are mutable claims, not specification semantics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunSpec {
    mode: SearchMode,
    model: ContentRef,
    query: ContentRef,
    representation: ContentRef,
    semantics: ContentRef,
    packages: Vec<ContentRef>,
    id: ContentId,
}

impl RunSpec {
    pub fn new(
        mode: SearchMode,
        model: ContentRef,
        query: ContentRef,
        representation: ContentRef,
        semantics: ContentRef,
        packages: Vec<ContentRef>,
    ) -> Result<Self, Error> {
        if model.kind != ReferenceKind::Model
            || query.kind != ReferenceKind::Query
            || representation.kind != ReferenceKind::Representation
            || semantics.kind != ReferenceKind::Semantics
            || packages.len() > MAX_PACKAGES
            || packages
                .iter()
                .any(|reference| reference.kind != ReferenceKind::Package)
            || !strictly_ordered(&packages)
        {
            return Err(Error::Spec);
        }
        let mut out = Self {
            mode,
            model,
            query,
            representation,
            semantics,
            packages,
            id: ContentId([0; 32]),
        };
        out.id = ContentId::domain(b"ergodis.run-spec.v1", &out.material());
        Ok(out)
    }

    #[must_use]
    pub const fn id(&self) -> ContentId {
        self.id
    }

    #[must_use]
    pub const fn mode(&self) -> SearchMode {
        self.mode
    }
    #[must_use]
    pub fn model(&self) -> &ContentRef {
        &self.model
    }
    #[must_use]
    pub fn query(&self) -> &ContentRef {
        &self.query
    }
    #[must_use]
    pub fn representation(&self) -> &ContentRef {
        &self.representation
    }
    #[must_use]
    pub fn semantics(&self) -> &ContentRef {
        &self.semantics
    }
    #[must_use]
    pub fn packages(&self) -> &[ContentRef] {
        &self.packages
    }

    /// Canonical bounded codec for persistence or transport of the immutable
    /// specification. Decoding revalidates its semantic reference roles.
    pub fn encode(&self) -> Vec<u8> {
        let material = self.material();
        let mut out = Vec::with_capacity(SPEC_MAGIC.len() + 4 + material.len());
        out.extend_from_slice(SPEC_MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&material);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_RECORD_BYTES
            || bytes.len() < SPEC_MAGIC.len() + 4
            || &bytes[..8] != SPEC_MAGIC
            || read_u32(bytes, 8)? != VERSION
        {
            return Err(Error::Codec);
        }
        let mut reader = Reader::new(&bytes[12..]);
        let mode = match reader.u8()? {
            1 => SearchMode::ProofGenerating,
            2 => SearchMode::Heuristic,
            _ => return Err(Error::Codec),
        };
        let model = decode_reference(&mut reader)?;
        let query = decode_reference(&mut reader)?;
        let representation = decode_reference(&mut reader)?;
        let semantics = decode_reference(&mut reader)?;
        let count = usize::from(reader.u16()?);
        if count > MAX_PACKAGES {
            return Err(Error::Codec);
        }
        let mut packages = Vec::with_capacity(count);
        for _ in 0..count {
            packages.push(decode_reference(&mut reader)?);
        }
        if !reader.done() {
            return Err(Error::Codec);
        }
        Self::new(mode, model, query, representation, semantics, packages)
    }

    /// Decode then bind the specification to an expected immutable identity.
    pub fn decode_expected(bytes: &[u8], expected: ContentId) -> Result<Self, Error> {
        let spec = Self::decode(bytes)?;
        if spec.id() == expected {
            Ok(spec)
        } else {
            Err(Error::Spec)
        }
    }

    fn material(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.push(mode_tag(self.mode));
        encode_reference(&self.model, &mut out);
        encode_reference(&self.query, &mut out);
        encode_reference(&self.representation, &mut out);
        encode_reference(&self.semantics, &mut out);
        out.extend_from_slice(&(self.packages.len() as u16).to_le_bytes());
        for package in &self.packages {
            encode_reference(package, &mut out);
        }
        out
    }
}

/// Immutable payload at one committed boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordPayload {
    Start {
        source_state: ContentRef,
        snapshot: Option<ContentRef>,
        evidence: Vec<ContentRef>,
    },
    Update {
        source_state: ContentRef,
        event: ContentRef,
        snapshot: Option<ContentRef>,
        evidence: Vec<ContentRef>,
    },
    Fork {
        parent_run: RunId,
        parent_boundary: ContentId,
        parent_sequence: u64,
        source_state: ContentRef,
        snapshot: Option<ContentRef>,
        evidence: Vec<ContentRef>,
    },
}

/// A record boundary. Decoding is structural only; `check_parent` verifies an
/// in-memory predecessor supplied by the host before ancestry is trusted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRecord {
    run_id: RunId,
    spec: ContentId,
    sequence: u64,
    predecessor: Option<ContentId>,
    payload: RecordPayload,
}

impl RunRecord {
    pub fn start(
        run_id: RunId,
        spec: &RunSpec,
        source_state: ContentRef,
        snapshot: Option<ContentRef>,
        evidence: Vec<ContentRef>,
    ) -> Result<Self, Error> {
        Self::new(
            run_id,
            spec.id,
            0,
            None,
            RecordPayload::Start {
                source_state,
                snapshot,
                evidence,
            },
        )
    }

    pub fn update(
        parent: &Self,
        source_state: ContentRef,
        event: ContentRef,
        snapshot: Option<ContentRef>,
        evidence: Vec<ContentRef>,
    ) -> Result<Self, Error> {
        let sequence = parent.sequence.checked_add(1).ok_or(Error::Sequence)?;
        Self::new(
            parent.run_id,
            parent.spec,
            sequence,
            Some(parent.id()),
            RecordPayload::Update {
                source_state,
                event,
                snapshot,
                evidence,
            },
        )
    }

    pub fn fork(
        run_id: RunId,
        parent: &Self,
        spec: &RunSpec,
        source_state: ContentRef,
        snapshot: Option<ContentRef>,
        evidence: Vec<ContentRef>,
    ) -> Result<Self, Error> {
        if run_id == parent.run_id {
            return Err(Error::Fork);
        }
        Self::new(
            run_id,
            spec.id,
            0,
            None,
            RecordPayload::Fork {
                parent_run: parent.run_id,
                parent_boundary: parent.id(),
                parent_sequence: parent.sequence,
                source_state,
                snapshot,
                evidence,
            },
        )
    }

    fn new(
        run_id: RunId,
        spec: ContentId,
        sequence: u64,
        predecessor: Option<ContentId>,
        payload: RecordPayload,
    ) -> Result<Self, Error> {
        validate_payload(&payload)?;
        if matches!(&payload, RecordPayload::Fork { parent_run, .. } if *parent_run == run_id) {
            return Err(Error::Fork);
        }
        let record = Self {
            run_id,
            spec,
            sequence,
            predecessor,
            payload,
        };
        match (&record.payload, record.sequence, record.predecessor) {
            (RecordPayload::Start { .. } | RecordPayload::Fork { .. }, 0, None)
            | (RecordPayload::Update { .. }, 1.., Some(_)) => Ok(record),
            _ => Err(Error::Record),
        }
    }

    /// Validate linkage to a supplied committed predecessor. This does not
    /// fetch records, prove repository uniqueness, or execute a replay.
    pub fn check_parent(&self, parent: &Self) -> Result<(), Error> {
        match &self.payload {
            RecordPayload::Update { .. }
                if self.run_id == parent.run_id
                    && self.spec == parent.spec
                    && self.sequence
                        == parent.sequence.checked_add(1).ok_or(Error::Sequence)?
                    && self.predecessor == Some(parent.id()) =>
            {
                Ok(())
            }
            RecordPayload::Fork {
                parent_run,
                parent_boundary,
                parent_sequence,
                ..
            } if *parent_run == parent.run_id
                && *parent_boundary == parent.id()
                && *parent_sequence == parent.sequence
                && self.run_id != parent.run_id =>
            {
                Ok(())
            }
            _ => Err(Error::Parent),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(self.run_id.as_bytes());
        out.extend_from_slice(self.spec.as_bytes());
        out.extend_from_slice(&self.sequence.to_le_bytes());
        match self.predecessor {
            Some(value) => {
                out.push(1);
                out.extend_from_slice(value.as_bytes());
            }
            None => out.push(0),
        }
        encode_payload(&self.payload, &mut out);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_RECORD_BYTES
            || bytes.len() < MAGIC.len() + 4
            || &bytes[..8] != MAGIC
            || read_u32(bytes, 8)? != VERSION
        {
            return Err(Error::Codec);
        }
        let mut reader = Reader::new(&bytes[12..]);
        let run_id = RunId::new(Uuid::from_bytes(reader.array()?))?;
        let spec = ContentId(reader.array()?);
        let sequence = reader.u64()?;
        let predecessor = match reader.u8()? {
            0 => None,
            1 => Some(ContentId(reader.array()?)),
            _ => return Err(Error::Codec),
        };
        let payload = decode_payload(&mut reader)?;
        if !reader.done() {
            return Err(Error::Codec);
        }
        Self::new(run_id, spec, sequence, predecessor, payload)
    }

    /// Decode then bind the structural record to an expected immutable content
    /// identity. Use this when a containing protocol supplies the record ID.
    pub fn decode_expected(bytes: &[u8], expected: ContentId) -> Result<Self, Error> {
        let record = Self::decode(bytes)?;
        if record.id() == expected {
            Ok(record)
        } else {
            Err(Error::Record)
        }
    }

    /// Check only that this record names the supplied immutable specification.
    /// It does not validate the referenced domain model or any evidence.
    pub fn check_spec(&self, spec: &RunSpec) -> Result<(), Error> {
        if self.spec == spec.id() {
            Ok(())
        } else {
            Err(Error::Spec)
        }
    }

    #[must_use]
    pub const fn run_id(&self) -> RunId {
        self.run_id
    }
    #[must_use]
    pub const fn spec(&self) -> ContentId {
        self.spec
    }
    #[must_use]
    pub const fn sequence(&self) -> u64 {
        self.sequence
    }
    #[must_use]
    pub const fn predecessor(&self) -> Option<ContentId> {
        self.predecessor
    }
    #[must_use]
    pub fn payload(&self) -> &RecordPayload {
        &self.payload
    }
    #[must_use]
    pub fn id(&self) -> ContentId {
        ContentId::domain(b"ergodis.run-record.v1", &self.encode())
    }
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("invalid UUIDv7 run identity")]
    RunId,
    #[error("record exceeds bounded codec limits")]
    Bounds,
    #[error("invalid canonical content reference")]
    Reference,
    #[error("invalid immutable run specification")]
    Spec,
    #[error("invalid immutable run record")]
    Record,
    #[error("sequence overflow")]
    Sequence,
    #[error("invalid fork boundary")]
    Fork,
    #[error("predecessor does not bind this record")]
    Parent,
    #[error("invalid or unsupported record codec")]
    Codec,
}

fn validate_format(value: &str) -> Result<(), Error> {
    if value.is_empty() || value.len() > MAX_FORMAT_BYTES {
        Err(Error::Reference)
    } else {
        Ok(())
    }
}
fn content_id(kind: ReferenceKind, format: &str, bytes: &[u8]) -> ContentId {
    let mut hash = Sha256::new();
    hash.update(b"ergodis.content-ref.v1");
    hash.update([0, kind as u8]);
    hash.update((format.len() as u16).to_le_bytes());
    hash.update(format.as_bytes());
    hash.update(bytes);
    ContentId(hash.finalize().into())
}
fn mode_tag(mode: SearchMode) -> u8 {
    match mode {
        SearchMode::ProofGenerating => 1,
        SearchMode::Heuristic => 2,
    }
}
fn strictly_ordered(items: &[ContentRef]) -> bool {
    items.windows(2).all(|pair| pair[0] < pair[1])
}
fn validate_payload(payload: &RecordPayload) -> Result<(), Error> {
    let (source, event, snapshot, evidence) = match payload {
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
        } => (source_state, None, snapshot, evidence),
        RecordPayload::Update {
            source_state,
            event,
            snapshot,
            evidence,
        } => (source_state, Some(event), snapshot, evidence),
    };
    if source.kind != ReferenceKind::SourceState
        || event.is_some_and(|value| value.kind != ReferenceKind::Event)
        || snapshot
            .as_ref()
            .is_some_and(|value| value.kind != ReferenceKind::Snapshot)
        || evidence.len() > MAX_EVIDENCE
        || evidence
            .iter()
            .any(|value| value.kind != ReferenceKind::Evidence)
        || !strictly_ordered(evidence)
    {
        Err(Error::Reference)
    } else {
        Ok(())
    }
}
fn encode_reference(value: &ContentRef, out: &mut Vec<u8>) {
    out.push(value.kind as u8);
    out.extend_from_slice(&(value.format.len() as u16).to_le_bytes());
    out.extend_from_slice(value.format.as_bytes());
    out.extend_from_slice(value.id.as_bytes());
}
fn decode_reference(reader: &mut Reader<'_>) -> Result<ContentRef, Error> {
    let kind = ReferenceKind::decode(reader.u8()?)?;
    let length = usize::from(reader.u16()?);
    if length == 0 || length > MAX_FORMAT_BYTES {
        return Err(Error::Codec);
    }
    let format = std::str::from_utf8(reader.take(length)?)
        .map_err(|_| Error::Codec)?
        .to_owned();
    validate_format(&format)?;
    Ok(ContentRef {
        kind,
        format,
        id: ContentId(reader.array()?),
    })
}
fn encode_payload(payload: &RecordPayload, out: &mut Vec<u8>) {
    match payload {
        RecordPayload::Start {
            source_state,
            snapshot,
            evidence,
        } => {
            out.push(1);
            encode_boundary(source_state, None, snapshot.as_ref(), evidence, out);
        }
        RecordPayload::Update {
            source_state,
            event,
            snapshot,
            evidence,
        } => {
            out.push(2);
            encode_boundary(source_state, Some(event), snapshot.as_ref(), evidence, out);
        }
        RecordPayload::Fork {
            parent_run,
            parent_boundary,
            parent_sequence,
            source_state,
            snapshot,
            evidence,
        } => {
            out.push(3);
            out.extend_from_slice(parent_run.as_bytes());
            out.extend_from_slice(parent_boundary.as_bytes());
            out.extend_from_slice(&parent_sequence.to_le_bytes());
            encode_boundary(source_state, None, snapshot.as_ref(), evidence, out);
        }
    }
}
fn encode_boundary(
    source: &ContentRef,
    event: Option<&ContentRef>,
    snapshot: Option<&ContentRef>,
    evidence: &[ContentRef],
    out: &mut Vec<u8>,
) {
    encode_reference(source, out);
    if let Some(event) = event {
        encode_reference(event, out);
    }
    match snapshot {
        Some(value) => {
            out.push(1);
            encode_reference(value, out);
        }
        None => out.push(0),
    }
    out.extend_from_slice(&(evidence.len() as u16).to_le_bytes());
    for value in evidence {
        encode_reference(value, out);
    }
}
fn decode_payload(reader: &mut Reader<'_>) -> Result<RecordPayload, Error> {
    match reader.u8()? {
        1 => {
            let boundary = decode_boundary(reader, false)?;
            Ok(RecordPayload::Start {
                source_state: boundary.source_state,
                snapshot: boundary.snapshot,
                evidence: boundary.evidence,
            })
        }
        2 => {
            let boundary = decode_boundary(reader, true)?;
            Ok(RecordPayload::Update {
                source_state: boundary.source_state,
                event: boundary.event.ok_or(Error::Codec)?,
                snapshot: boundary.snapshot,
                evidence: boundary.evidence,
            })
        }
        3 => {
            let parent_run = RunId::new(Uuid::from_bytes(reader.array()?))?;
            let parent_boundary = ContentId(reader.array()?);
            let parent_sequence = reader.u64()?;
            let boundary = decode_boundary(reader, false)?;
            Ok(RecordPayload::Fork {
                parent_run,
                parent_boundary,
                parent_sequence,
                source_state: boundary.source_state,
                snapshot: boundary.snapshot,
                evidence: boundary.evidence,
            })
        }
        _ => Err(Error::Codec),
    }
}
struct Boundary {
    source_state: ContentRef,
    event: Option<ContentRef>,
    snapshot: Option<ContentRef>,
    evidence: Vec<ContentRef>,
}

fn decode_boundary(reader: &mut Reader<'_>, has_event: bool) -> Result<Boundary, Error> {
    let source_state = decode_reference(reader)?;
    let event = if has_event {
        Some(decode_reference(reader)?)
    } else {
        None
    };
    let snapshot = match reader.u8()? {
        0 => None,
        1 => Some(decode_reference(reader)?),
        _ => return Err(Error::Codec),
    };
    let count = usize::from(reader.u16()?);
    if count > MAX_EVIDENCE {
        return Err(Error::Codec);
    }
    let mut evidence = Vec::with_capacity(count);
    for _ in 0..count {
        evidence.push(decode_reference(reader)?);
    }
    Ok(Boundary {
        source_state,
        event,
        snapshot,
        evidence,
    })
}
fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, Error> {
    bytes
        .get(offset..offset + 4)
        .and_then(|value| value.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or(Error::Codec)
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
        let end = self.at.checked_add(length).ok_or(Error::Codec)?;
        let value = self.bytes.get(self.at..end).ok_or(Error::Codec)?;
        self.at = end;
        Ok(value)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.take(N)?.try_into().map_err(|_| Error::Codec)
    }
    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    fn done(&self) -> bool {
        self.at == self.bytes.len()
    }
}

// Cold repository JSON identities use validated UUIDv7 strings and hex digests.
impl serde::Serialize for RunId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}
impl<'de> serde::Deserialize<'de> for RunId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = <String as serde::Deserialize>::deserialize(deserializer)?;
        value.parse().map_err(serde::de::Error::custom)
    }
}
impl serde::Serialize for ContentId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value: String = self.0.iter().map(|byte| format!("{byte:02x}")).collect();
        serializer.serialize_str(&value)
    }
}
impl<'de> serde::Deserialize<'de> for ContentId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = <String as serde::Deserialize>::deserialize(deserializer)?;
        if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(serde::de::Error::custom("expected 64 hexadecimal digits"));
        }
        let mut bytes = [0; 32];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&value[i * 2..i * 2 + 2], 16)
                .map_err(serde::de::Error::custom)?;
        }
        Ok(Self(bytes))
    }
}
