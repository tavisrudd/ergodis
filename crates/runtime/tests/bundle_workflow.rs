use ergodis_contract::SearchMode;
use ergodis_runtime::bundle_workflow::{self, VerificationReport, SNAPSHOT_FORMAT};
use ergodis_runtime::run_bundle::{Bundle, BundleEntry, BundleLimits};
use ergodis_runtime::run_record::{
    ContentRef, RecordPayload, ReferenceKind, RunId, RunRecord, RunSpec,
};
#[path = "support/snapshot.rs"]
mod snapshot;

fn id(n: u8) -> RunId {
    format!("01900000-0000-7000-8000-{n:012}").parse().unwrap()
}
fn fixture(
    format: &str,
    payload: &[u8],
    include: bool,
) -> (Vec<u8>, RunRecord, RunSpec, ContentRef) {
    let refs: Vec<_> = [
        ReferenceKind::Model,
        ReferenceKind::Query,
        ReferenceKind::Representation,
        ReferenceKind::Semantics,
        ReferenceKind::SourceState,
    ]
    .iter()
    .map(|kind| ContentRef::new(*kind, "opaque", b"source").unwrap())
    .collect();
    let spec = RunSpec::new(
        SearchMode::ProofGenerating,
        refs[0].clone(),
        refs[1].clone(),
        refs[2].clone(),
        refs[3].clone(),
        vec![],
    )
    .unwrap();
    let evidence = ContentRef::new(ReferenceKind::Evidence, format, payload).unwrap();
    let record =
        RunRecord::start(id(1), &spec, refs[4].clone(), None, vec![evidence.clone()]).unwrap();
    let mut entries = vec![BundleEntry::Spec(&spec), BundleEntry::Record(&record)];
    if include {
        entries.push(BundleEntry::Blob(&evidence, payload));
    }
    let bytes = Bundle::encode(&entries, BundleLimits::default()).unwrap();
    (bytes, record, spec, evidence)
}

#[test]
fn explicit_verification_has_narrow_coverage_and_dispatch() {
    let bytes = snapshot::snapshot();
    let (bundle, record, _, evidence) = fixture(SNAPSHOT_FORMAT, &bytes, true);
    assert!(matches!(
        bundle_workflow::verify(&bundle, record.id(), evidence.id()).unwrap(),
        VerificationReport::Verified { leaves: 1, .. }
    ));
    let (bundle, record, _, evidence) = fixture("unknown", &bytes, true);
    assert!(matches!(
        bundle_workflow::verify(&bundle, record.id(), evidence.id()).unwrap(),
        VerificationReport::Unsupported { .. }
    ));
    let (bundle, record, _, evidence) = fixture(SNAPSHOT_FORMAT, &bytes, false);
    assert!(matches!(
        bundle_workflow::verify(&bundle, record.id(), evidence.id()).unwrap(),
        VerificationReport::Missing { .. }
    ));
    assert!(bundle_workflow::verify(&bundle, record.id(), record.spec()).is_err());
}

#[test]
fn content_integrity_is_not_mathematical_validity() {
    let mut bytes = snapshot::snapshot();
    bytes[64] ^= 1;
    // Bundle content ID is recomputed: inspection succeeds, snapshot checking fails.
    let (bundle, record, _, evidence) = fixture(SNAPSHOT_FORMAT, &bytes, true);
    assert!(Bundle::parse(&bundle, BundleLimits::default()).is_ok());
    assert!(matches!(
        bundle_workflow::verify(&bundle, record.id(), evidence.id()).unwrap(),
        VerificationReport::Rejected { .. }
    ));
}

#[test]
fn fork_preserves_parent_changes_spec_and_drops_evidence() {
    let (bytes, parent, spec, _) = fixture(SNAPSHOT_FORMAT, &snapshot::snapshot(), true);
    let before = bytes.clone();
    let output =
        bundle_workflow::fork(&bytes, parent.id(), id(2), spec.id(), SearchMode::Heuristic)
            .unwrap();
    assert_eq!(bytes, before);
    let bundle = Bundle::parse(&output, BundleLimits::default()).unwrap();
    assert_eq!(
        bundle.record(parent.id()).unwrap().encode(),
        parent.encode()
    );
    let child = bundle
        .records()
        .find(|(_, r)| r.run_id() == id(2))
        .unwrap()
        .1;
    assert_ne!(child.spec(), spec.id());
    assert_eq!(
        bundle.spec(child.spec()).unwrap().mode(),
        SearchMode::Heuristic
    );
    child.check_parent(&parent).unwrap();
    assert!(
        matches!(child.payload(), RecordPayload::Fork { snapshot: None, evidence, .. } if evidence.is_empty())
    );
    assert!(!bundle.missing_dependencies().content.is_empty()); // no fabricated source readiness
    assert!(bundle_workflow::fork(
        &output,
        child.id(),
        id(1),
        spec.id(),
        SearchMode::ProofGenerating
    )
    .is_err());
    let same_spec = bundle_workflow::fork(
        &bytes,
        parent.id(),
        id(3),
        spec.id(),
        SearchMode::ProofGenerating,
    )
    .unwrap();
    assert_eq!(
        Bundle::parse(&same_spec, BundleLimits::default())
            .unwrap()
            .manifest()
            .specs,
        1
    );
}

#[test]
fn missing_chosen_spec_and_corrupt_bundle_reject_actions() {
    let (bytes, parent, spec, evidence) = fixture(SNAPSHOT_FORMAT, &snapshot::snapshot(), true);
    let partial = Bundle::encode(&[BundleEntry::Record(&parent)], BundleLimits::default()).unwrap();
    assert!(bundle_workflow::fork(
        &partial,
        parent.id(),
        id(2),
        spec.id(),
        SearchMode::ProofGenerating
    )
    .unwrap_err()
    .contains("specification"));
    let mut corrupt = bytes;
    corrupt[0] ^= 1;
    assert!(bundle_workflow::verify(&corrupt, parent.id(), evidence.id()).is_err());
    assert!(bundle_workflow::fork(
        &corrupt,
        parent.id(),
        id(2),
        spec.id(),
        SearchMode::ProofGenerating
    )
    .is_err());
}
