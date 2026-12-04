//! Cold construction of an ordinary run bundle from captured host data.
//!
//! This records supplied bytes and declared semantics. It neither executes a
//! provider nor verifies a mathematical claim. Native and WASM use this factory.
use ergodis_contract::SearchMode;
use serde::{Deserialize, Serialize};

use crate::run_bundle::{Bundle, BundleEntry, BundleLimits};
use crate::run_record::{ContentRef, ReferenceKind, RunId, RunRecord, RunSpec};

pub const MAX_METADATA_BYTES: usize = 65536;
pub const CAPTURE_SCHEMA: u32 = 1;

/// A segment in the concatenated payload. The order is model, query,
/// representation, semantics, source state, optional snapshot, packages, evidence.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    pub format: String,
    pub length: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub schema: u32,
    pub run_id: String,
    pub mode: SearchMode,
    pub model: Segment,
    pub query: Segment,
    pub representation: Segment,
    pub semantics: Segment,
    pub source_state: Segment,
    pub snapshot: Option<Segment>,
    pub packages: Vec<Segment>,
    pub evidence: Vec<Segment>,
}

/// Validate bounded metadata and borrow exact payload slices. The encoded output
/// is the existing RunSpec/RunRecord/RunBundle format, not another record codec.
pub fn capture_json(metadata: &[u8], payload: &[u8]) -> Result<Vec<u8>, String> {
    if metadata.len() > MAX_METADATA_BYTES {
        return Err("Capture metadata exceeds 64 KiB".into());
    }
    let capture: Capture = serde_json::from_slice(metadata).map_err(|e| e.to_string())?;
    capture_bundle(&capture, payload)
}

pub fn capture_bundle(capture: &Capture, payload: &[u8]) -> Result<Vec<u8>, String> {
    let prepared = prepare_capture(capture, payload)?;
    let record = RunRecord::start(
        prepared.run_id,
        &prepared.spec,
        prepared.source_state.clone(),
        prepared.snapshot.clone(),
        prepared.evidence.clone(),
    )
    .map_err(|e| e.to_string())?;
    let mut entries = vec![
        BundleEntry::Spec(&prepared.spec),
        BundleEntry::Record(&record),
    ];
    entries.extend(
        prepared
            .contents
            .iter()
            .map(|(reference, bytes)| BundleEntry::Blob(reference, bytes)),
    );
    Bundle::encode(&entries, BundleLimits::default()).map_err(|e| e.to_string())
}

/// Append supplied capture bytes to an explicitly selected included boundary.
/// This records the data; it neither executes a provider nor verifies a claim.
/// Existing entries are retained and shared content is included only once.
pub fn capture_child_json(
    parent_bytes: &[u8],
    parent_id: crate::run_record::ContentId,
    metadata: &[u8],
    payload: &[u8],
) -> Result<Vec<u8>, String> {
    if metadata.len() > MAX_METADATA_BYTES {
        return Err("Capture metadata exceeds 64 KiB".into());
    }
    let capture: Capture = serde_json::from_slice(metadata).map_err(|e| e.to_string())?;
    let parent_bundle =
        Bundle::parse(parent_bytes, BundleLimits::default()).map_err(|e| e.to_string())?;
    let prepared = prepare_capture(&capture, payload)?;
    if parent_bundle
        .records()
        .any(|(_, record)| record.run_id() == prepared.run_id)
    {
        return Err("Child capture requires a fresh run ID absent from the bundle".into());
    }
    let parent = parent_bundle
        .record(parent_id)
        .ok_or("Selected parent boundary is not included")?;
    let record = RunRecord::fork(
        prepared.run_id,
        parent,
        &prepared.spec,
        prepared.source_state.clone(),
        prepared.snapshot.clone(),
        prepared.evidence.clone(),
    )
    .map_err(|e| e.to_string())?;

    let mut entries: Vec<_> = parent_bundle.entries().collect();
    if parent_bundle.spec(prepared.spec.id()).is_none() {
        entries.push(BundleEntry::Spec(&prepared.spec));
    }
    entries.push(BundleEntry::Record(&record));
    for (reference, bytes) in &prepared.contents {
        if let Some(existing) = parent_bundle.content(reference) {
            if existing != *bytes {
                return Err("Included content does not match the captured reference".into());
            }
        } else {
            entries.push(BundleEntry::Blob(reference, bytes));
        }
    }
    Bundle::encode(&entries, BundleLimits::default())
        .map_err(|e| format!("Cannot export captured child bundle: {e}"))
}

struct PreparedCapture<'a> {
    run_id: RunId,
    spec: RunSpec,
    source_state: ContentRef,
    snapshot: Option<ContentRef>,
    evidence: Vec<ContentRef>,
    contents: Vec<(ContentRef, &'a [u8])>,
}

fn prepare_capture<'a>(
    capture: &Capture,
    payload: &'a [u8],
) -> Result<PreparedCapture<'a>, String> {
    let limits = BundleLimits::default();
    if capture.schema != CAPTURE_SCHEMA
        || capture.packages.len() > 64
        || capture.evidence.len() > 64
    {
        return Err("Unsupported capture schema or reference count".into());
    }
    if payload.len() > limits.max_total_bytes {
        return Err("Capture payload exceeds bundle capacity".into());
    }
    let run_id: RunId = capture
        .run_id
        .parse()
        .map_err(|e: crate::run_record::Error| e.to_string())?;
    let mut segments = vec![
        (ReferenceKind::Model, &capture.model),
        (ReferenceKind::Query, &capture.query),
        (ReferenceKind::Representation, &capture.representation),
        (ReferenceKind::Semantics, &capture.semantics),
        (ReferenceKind::SourceState, &capture.source_state),
    ];
    if let Some(snapshot) = &capture.snapshot {
        segments.push((ReferenceKind::Snapshot, snapshot));
    }
    segments.extend(capture.packages.iter().map(|p| (ReferenceKind::Package, p)));
    segments.extend(
        capture
            .evidence
            .iter()
            .map(|e| (ReferenceKind::Evidence, e)),
    );
    // Bound the entire capture before hashing or constructing references.
    let mut size = 0usize;
    for (_, segment) in &segments {
        if segment.length as usize > limits.max_item_bytes
            || segment.format.is_empty()
            || segment.format.len() > 96
        {
            return Err("Capture segment exceeds format or item capacity".into());
        }
        size = size
            .checked_add(segment.length as usize)
            .ok_or("Capture size overflow")?;
    }
    if size != payload.len() {
        return Err("Capture payload lengths do not match exactly".into());
    }
    let mut offset = 0usize;
    let mut contents = Vec::with_capacity(segments.len());
    for (kind, segment) in segments {
        let end = offset + segment.length as usize;
        let bytes = &payload[offset..end];
        let reference = ContentRef::new(kind, &segment.format, bytes).map_err(|e| e.to_string())?;
        contents.push((reference, bytes));
        offset = end;
    }
    let refs = |kind| {
        let mut out: Vec<_> = contents
            .iter()
            .filter(|(r, _)| r.kind() == kind)
            .map(|(r, _)| r.clone())
            .collect();
        out.sort();
        out
    };
    let spec = RunSpec::new(
        capture.mode,
        contents[0].0.clone(),
        contents[1].0.clone(),
        contents[2].0.clone(),
        contents[3].0.clone(),
        refs(ReferenceKind::Package),
    )
    .map_err(|e| e.to_string())?;
    let snapshot = capture.snapshot.as_ref().map(|_| contents[5].0.clone());
    Ok(PreparedCapture {
        run_id,
        spec,
        source_state: contents[4].0.clone(),
        snapshot,
        evidence: refs(ReferenceKind::Evidence),
        contents,
    })
}
