use super::*;
use crate::{rel_evidence_verify, rel_stratified};
use ergodis_rel_frontend::{Limits, Workspace};

fn artifact() -> EvidenceArtifact {
    let source = b"def base = {1; 2; 3}\ndef filtered(x,y) = base(x) and base(y) and x < y\n";
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    let mut parsed = workspace.parse(source).unwrap();
    parsed.admit().unwrap();
    parsed.lower().unwrap();
    rel_stratified::evaluate_with_evidence(workspace.rir(), source, &[], Default::default())
        .unwrap()
        .1
}

#[test]
fn both_formats_retain_exact_artifacts_and_independent_checks() {
    let artifact = artifact();
    let json = serde_json::to_vec(&artifact).unwrap();
    let dense = encode(artifact.clone(), json.len()).unwrap();
    assert!(dense.len() < json.len());
    for bytes in [&json, &dense] {
        let decoded = decode(bytes, json.len()).unwrap();
        assert_eq!(decoded, artifact);
        rel_evidence_verify::verify_artifact_with_budget(
            &decoded,
            rel_evidence_verify::DEFAULT_WORKSPACE_BUDGET_BYTES,
        )
        .unwrap();
    }
}

#[test]
fn reserved_payload_fill_allocates_nothing() {
    let metadata = b"{}";
    let payloads = vec![vec![7; 1 << 19], vec![9; 1 << 18]];
    let total = HEADER_BYTES
        + metadata.len()
        + 8 * payloads.len()
        + payloads.iter().map(Vec::len).sum::<usize>();
    let mut bytes = Vec::with_capacity(total);
    let (_, allocations) = ergodis_test_alloc::counted(|| {
        fill(&mut bytes, metadata, &payloads, total);
    });
    assert_eq!(allocations, 0);
}

#[test]
fn envelope_refuses_lengths_versions_limits_and_payload_corruption() {
    let bytes = encode(artifact(), 1 << 20).unwrap();
    assert!(encode(artifact(), 8).is_err());
    assert!(decode(&bytes, bytes.len() - 1).is_err());
    for end in [0, 7, 15, bytes.len() - 1] {
        assert!(decode(&bytes[..end], bytes.len()).is_err());
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(decode(&trailing, trailing.len()).is_err());
    for position in [7, 8, HEADER_BYTES + length(&bytes, 8).unwrap()] {
        let mut damaged = bytes.clone();
        damaged[position] ^= 0xff;
        assert!(decode(&damaged, damaged.len()).is_err());
    }
    let mut damaged = bytes.clone();
    *damaged.last_mut().unwrap() ^= 1;
    let decoded = decode(&damaged, damaged.len()).unwrap();
    assert!(rel_evidence_verify::verify_artifact_with_budget(
        &decoded,
        rel_evidence_verify::DEFAULT_WORKSPACE_BUDGET_BYTES
    )
    .is_err());
}
