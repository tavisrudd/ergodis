//! Emit deterministic offline browser fixtures using the portable encoder.
use ergodis::admission::SearchMode;
use ergodis_runtime::run_bundle::{Bundle, BundleEntry, BundleLimits};
use ergodis_runtime::run_record::{ContentRef, ReferenceKind, RunRecord, RunSpec};
use serde_json::json;
#[path = "../../crates/runtime/tests/support/snapshot.rs"]
mod snapshot;

fn main() {
    let kinds = [
        ReferenceKind::Model,
        ReferenceKind::Query,
        ReferenceKind::Representation,
        ReferenceKind::Semantics,
        ReferenceKind::SourceState,
    ];
    let refs: Vec<_> = kinds
        .iter()
        .map(|kind| ContentRef::new(*kind, "opaque", b"example").unwrap())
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
    let start = RunRecord::start(
        "01900000-0000-7000-8000-000000000001".parse().unwrap(),
        &spec,
        refs[4].clone(),
        None,
        vec![],
    )
    .unwrap();
    let fork = RunRecord::fork(
        "01900000-0000-7000-8000-000000000002".parse().unwrap(),
        &start,
        &spec,
        refs[4].clone(),
        None,
        vec![],
    )
    .unwrap();
    let limits = BundleLimits::default();
    let mut entries = vec![
        BundleEntry::Spec(&spec),
        BundleEntry::Record(&start),
        BundleEntry::Record(&fork),
    ];
    for reference in &refs {
        entries.push(BundleEntry::Blob(reference, b"example"));
    }
    let complete = Bundle::encode(&entries, limits).unwrap();
    let partial = Bundle::encode(&[BundleEntry::Record(&fork)], limits).unwrap();
    let mut corrupt = complete.clone();
    corrupt[60] ^= 1;

    let event = ContentRef::new(ReferenceKind::Event, "opaque", b"event").unwrap();
    let update = RunRecord::update(&start, refs[4].clone(), event, None, vec![]).unwrap();
    let mut wrong = update.encode();
    // Schema-1 sequence offset: structurally valid, but skips the included parent.
    wrong[60..68].copy_from_slice(&2_u64.to_le_bytes());
    let wrong = RunRecord::decode(&wrong).unwrap();
    let mut corrupt_parent = Bundle::encode(&[BundleEntry::Record(&wrong)], limits).unwrap();
    let parent = Bundle::encode(&[BundleEntry::Record(&start)], limits).unwrap();
    corrupt_parent[12..16].copy_from_slice(&2_u32.to_le_bytes());
    corrupt_parent.extend_from_slice(&parent[16..]);
    assert!(matches!(
        Bundle::parse(&corrupt_parent, limits),
        Err(ergodis_runtime::run_bundle::Error::Parent)
    ));
    let make_evidence = |format, payload: &[u8], included| {
        let evidence = ContentRef::new(ReferenceKind::Evidence, format, payload).unwrap();
        let record = RunRecord::start(
            "01900000-0000-7000-8000-000000000003".parse().unwrap(),
            &spec,
            refs[4].clone(),
            None,
            vec![evidence.clone()],
        )
        .unwrap();
        let mut items = vec![BundleEntry::Spec(&spec), BundleEntry::Record(&record)];
        for reference in &refs {
            items.push(BundleEntry::Blob(reference, b"example"));
        }
        if included {
            items.push(BundleEntry::Blob(&evidence, payload));
        }
        Bundle::encode(&items, limits).unwrap()
    };
    let snapshot = snapshot::snapshot();
    let format = ergodis_runtime::bundle_workflow::SNAPSHOT_FORMAT;
    let supported = make_evidence(format, &snapshot, true);
    let unsupported = make_evidence("unknown-snapshot", &snapshot, true);
    let missing_evidence = make_evidence(format, &snapshot, false);
    let mut bad_snapshot = snapshot;
    bad_snapshot[64] ^= 1;
    let invalid_evidence = make_evidence(format, &bad_snapshot, true);
    println!(
        "{}",
        json!({"complete": complete, "partial": partial, "corrupt": corrupt, "corrupt_parent": corrupt_parent,
            "supported": supported, "unsupported": unsupported, "missing_evidence": missing_evidence, "invalid_evidence": invalid_evidence})
    );
}
