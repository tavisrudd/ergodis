//! Explicit offline actions. These do not activate a run or execute a solver.
use ergodis_contract::SearchMode;
use ergodis_verify::min_plus_transition::verify_snapshot;
use serde::Serialize;

use crate::run_bundle::{Bundle, BundleEntry, BundleLimits};
use crate::run_record::{ContentId, ContentRef, RecordPayload, RunId, RunRecord, RunSpec};

pub const SNAPSHOT_FORMAT: &str = "min-plus-matrix.snapshot.v1.sha256";
pub const MAX_VERIFICATION_LEAVES: u32 = 4096;
pub const SNAPSHOT_COVERAGE: &str = "Composition of supplied 4x4 min-plus leaf summaries and their SHA-256 root only. No source interpretation, domain optimality, run history or publisher authentication.";

/// Persisting this report does not preserve current verification authority.
#[derive(Debug, Serialize)]
#[serde(tag = "status")]
pub enum VerificationReport {
    Verified {
        coverage: &'static str,
        leaves: u32,
        sequence: String,
    },
    Unsupported {
        reason: &'static str,
    },
    Missing {
        reason: &'static str,
    },
    Rejected {
        reason: String,
    },
}

pub fn evidence_refs(record: &RunRecord) -> impl Iterator<Item = &ContentRef> {
    let (snapshot, evidence) = match record.payload() {
        RecordPayload::Start {
            snapshot, evidence, ..
        }
        | RecordPayload::Update {
            snapshot, evidence, ..
        }
        | RecordPayload::Fork {
            snapshot, evidence, ..
        } => (snapshot, evidence),
    };
    snapshot.iter().chain(evidence.iter())
}

/// Check only a reference explicitly attached to the selected record. Dispatch
/// is closed over formats compiled into this host; bundle bytes never load code.
pub fn verify(
    bytes: &[u8],
    record_id: ContentId,
    evidence_id: ContentId,
) -> Result<VerificationReport, String> {
    let bundle = Bundle::parse(bytes, BundleLimits::default()).map_err(|e| e.to_string())?;
    let record = bundle
        .record(record_id)
        .ok_or("Selected record is not included")?;
    let reference = evidence_refs(record)
        .find(|r| r.id() == evidence_id)
        .ok_or("Selected evidence is not attached to this record")?;
    if reference.format() != SNAPSHOT_FORMAT {
        return Ok(VerificationReport::Unsupported {
            reason: "No compiled checker for this evidence format",
        });
    }
    let Some(payload) = bundle.content(reference) else {
        return Ok(VerificationReport::Missing {
            reason: "Include the selected snapshot bytes before checking",
        });
    };
    Ok(match verify_snapshot(payload, MAX_VERIFICATION_LEAVES) {
        Ok(snapshot) => VerificationReport::Verified {
            coverage: SNAPSHOT_COVERAGE,
            leaves: snapshot.leaves(),
            sequence: snapshot.sequence().to_string(),
        },
        Err(error) => VerificationReport::Rejected {
            reason: error.to_string(),
        },
    })
}

/// Create an immutable child with caller-issued UUIDv7. Preserve all original
/// entries; carry the parent's source reference but no snapshot or evidence.
/// The selected included specification may change mode. This does not establish
/// source/spec compatibility or execution readiness; missing material stays visible.
pub fn fork(
    bytes: &[u8],
    parent_id: ContentId,
    run_id: RunId,
    spec_id: ContentId,
    mode: SearchMode,
) -> Result<Vec<u8>, String> {
    let bundle = Bundle::parse(bytes, BundleLimits::default()).map_err(|e| e.to_string())?;
    if bundle
        .records()
        .any(|(_, record)| record.run_id() == run_id)
    {
        return Err("Fork requires a fresh run ID absent from the bundle".into());
    }
    let parent = bundle
        .record(parent_id)
        .ok_or("Selected parent boundary is not included")?;
    let chosen = bundle
        .spec(spec_id)
        .ok_or("Include the chosen specification before forking")?;
    let spec = RunSpec::new(
        mode,
        chosen.model().clone(),
        chosen.query().clone(),
        chosen.representation().clone(),
        chosen.semantics().clone(),
        chosen.packages().to_vec(),
    )
    .map_err(|e| e.to_string())?;
    let source = match parent.payload() {
        RecordPayload::Start { source_state, .. }
        | RecordPayload::Update { source_state, .. }
        | RecordPayload::Fork { source_state, .. } => source_state.clone(),
    };
    let child =
        RunRecord::fork(run_id, parent, &spec, source, None, vec![]).map_err(|e| e.to_string())?;
    let mut entries: Vec<_> = bundle.entries().collect();
    if bundle.spec(spec.id()).is_none() {
        entries.push(BundleEntry::Spec(&spec));
    }
    entries.push(BundleEntry::Record(&child));
    Bundle::encode(&entries, BundleLimits::default())
        .map_err(|e| format!("Cannot export child bundle: {e}"))
}
