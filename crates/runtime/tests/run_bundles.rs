use ergodis_contract::SearchMode;
use ergodis_runtime::run_bundle::{Bundle, BundleEntry, BundleLimits};
use ergodis_runtime::run_record::{
    ContentRef, RecordPayload, ReferenceKind, RunId, RunRecord, RunSpec,
};
use uuid::Uuid;

fn reference(kind: ReferenceKind, format: &str, bytes: &[u8]) -> ContentRef {
    ContentRef::new(kind, format, bytes).unwrap()
}

fn id(seed: u8) -> RunId {
    let mut bytes = [seed; 16];
    bytes[0] = 1;
    bytes[6] = 0x70 | seed;
    bytes[8] = 0x80 | seed;
    RunId::new(Uuid::from_bytes(bytes)).unwrap()
}

fn refs() -> (
    RunSpec,
    ContentRef,
    ContentRef,
    ContentRef,
    ContentRef,
    ContentRef,
) {
    let model = reference(ReferenceKind::Model, "json", b"model");
    let query = reference(ReferenceKind::Query, "json", b"query");
    let representation = reference(ReferenceKind::Representation, "json", b"repr");
    let semantics = reference(ReferenceKind::Semantics, "v1", b"semantics");
    let package = reference(ReferenceKind::Package, "opaque", b"package-bytes");
    let spec = RunSpec::new(
        SearchMode::ProofGenerating,
        model.clone(),
        query.clone(),
        representation.clone(),
        semantics.clone(),
        vec![package.clone()],
    )
    .unwrap();
    (spec, model, query, representation, semantics, package)
}

fn records() -> (RunSpec, RunRecord, RunRecord, Vec<ContentRef>) {
    let (spec, model, query, representation, semantics, package) = refs();
    let source = reference(ReferenceKind::SourceState, "json", b"source0");
    let event = reference(ReferenceKind::Event, "json", b"event1");
    let snapshot = reference(ReferenceKind::Snapshot, "json", b"snapshot1");
    let evidence = reference(ReferenceKind::Evidence, "receipt", b"claim");
    let start = RunRecord::start(id(1), &spec, source.clone(), None, vec![]).unwrap();
    let update = RunRecord::update(
        &start,
        source.clone(),
        event.clone(),
        Some(snapshot.clone()),
        vec![evidence.clone()],
    )
    .unwrap();
    (
        spec,
        start,
        update,
        vec![
            model,
            query,
            representation,
            semantics,
            package,
            source,
            event,
            snapshot,
            evidence,
        ],
    )
}

fn entries<'a>(
    spec: &'a RunSpec,
    start: &'a RunRecord,
    update: &'a RunRecord,
    refs: &'a [ContentRef],
) -> Vec<BundleEntry<'a>> {
    let mut out = vec![
        BundleEntry::Spec(spec),
        BundleEntry::Record(start),
        BundleEntry::Record(update),
    ];
    for reference in refs {
        out.push(BundleEntry::Blob(
            reference,
            match reference.kind() {
                ReferenceKind::Model => b"model",
                ReferenceKind::Query => b"query",
                ReferenceKind::Representation => b"repr",
                ReferenceKind::Semantics => b"semantics",
                ReferenceKind::Package => b"package-bytes",
                ReferenceKind::SourceState => b"source0",
                ReferenceKind::Event => b"event1",
                ReferenceKind::Snapshot => b"snapshot1",
                ReferenceKind::Evidence => b"claim",
            },
        ));
    }
    out
}

#[test]
fn complete_bundle_round_trips_and_exposes_opaque_content() {
    let (spec, start, update, refs) = records();
    let bytes = Bundle::encode(
        &entries(&spec, &start, &update, &refs),
        BundleLimits::default(),
    )
    .unwrap();
    let bundle = Bundle::parse(&bytes, BundleLimits::default()).unwrap();
    assert_eq!(bundle.manifest().specs, 1);
    assert_eq!(bundle.manifest().records, 2);
    assert_eq!(bundle.manifest().blobs, refs.len());
    assert!(bundle.missing_dependencies().specs.is_empty());
    assert!(bundle.missing_dependencies().parents.is_empty());
    assert!(bundle.missing_dependencies().content.is_empty());
    assert_eq!(bundle.spec(spec.id()), Some(&spec));
    assert_eq!(bundle.record(start.id()), Some(&start));
    assert_eq!(bundle.record(update.id()), Some(&update));
    let package = &refs[4];
    assert_eq!(bundle.content(package), Some(&b"package-bytes"[..]));
}

#[test]
fn partial_views_distinguish_missing_parent_from_missing_spec_and_content() {
    let (spec, start, update, _refs) = records();
    let partial = Bundle::encode(
        &[BundleEntry::Spec(&spec), BundleEntry::Record(&update)],
        BundleLimits::default(),
    )
    .unwrap();
    let bundle = Bundle::parse(&partial, BundleLimits::default()).unwrap();
    assert_eq!(bundle.missing_dependencies().parents, vec![start.id()]);
    assert!(bundle.missing_dependencies().specs.is_empty());
    assert!(!bundle.missing_dependencies().content.is_empty());

    let only_update =
        Bundle::encode(&[BundleEntry::Record(&update)], BundleLimits::default()).unwrap();
    let missing = Bundle::parse(&only_update, BundleLimits::default())
        .unwrap()
        .missing_dependencies();
    assert_eq!(missing.specs, vec![spec.id()]);
    assert_eq!(missing.parents, vec![start.id()]);
    assert!(!missing.content.is_empty());
}

#[test]
fn duplicate_entries_and_corrupt_blob_or_record_identity_are_rejected() {
    let (spec, start, update, refs) = records();
    assert!(matches!(
        Bundle::encode(
            &[BundleEntry::Spec(&spec), BundleEntry::Spec(&spec)],
            BundleLimits::default()
        ),
        Err(ergodis_runtime::run_bundle::Error::Duplicate)
    ));
    let bad = reference(ReferenceKind::Package, "opaque", b"expected");
    assert!(matches!(
        Bundle::encode(
            &[BundleEntry::Blob(&bad, b"changed")],
            BundleLimits::default()
        ),
        Err(ergodis_runtime::run_bundle::Error::Identity)
    ));
    let mut encoded = Bundle::encode(
        &entries(&spec, &start, &update, &refs),
        BundleLimits::default(),
    )
    .unwrap();
    encoded[16 + 8 + 32 + 4] ^= 1;
    assert!(matches!(
        Bundle::parse(&encoded, BundleLimits::default()),
        Err(ergodis_runtime::run_bundle::Error::Identity)
            | Err(ergodis_runtime::run_bundle::Error::Frame)
    ));
}

#[test]
fn framing_and_limits_fail_closed() {
    let (spec, start, update, _refs) = records();
    let encoded = Bundle::encode(
        &[
            BundleEntry::Spec(&spec),
            BundleEntry::Record(&start),
            BundleEntry::Record(&update),
        ],
        BundleLimits::default(),
    )
    .unwrap();
    for length in 0..encoded.len() {
        assert!(Bundle::parse(
            &encoded[..length.min(encoded.len())],
            BundleLimits::default()
        )
        .is_err());
    }
    let mut trailing = encoded.clone();
    trailing.push(0);
    assert!(Bundle::parse(&trailing, BundleLimits::default()).is_err());
    let mut version = encoded.clone();
    version[8] ^= 1;
    assert!(Bundle::parse(&version, BundleLimits::default()).is_err());
    assert!(Bundle::parse(
        &encoded,
        BundleLimits {
            max_entries: 1,
            ..BundleLimits::default()
        }
    )
    .is_err());
    assert!(Bundle::encode(
        &[
            BundleEntry::Spec(&spec),
            BundleEntry::Record(&start),
            BundleEntry::Record(&update)
        ],
        BundleLimits {
            max_entries: 2,
            ..BundleLimits::default()
        }
    )
    .is_err());
    let _ = refs;
}

// Assemble two individually admitted partial containers to exercise reader
// rejection independently of encoder admission.
fn combine(left: &[u8], right: &[u8]) -> Vec<u8> {
    let count = |b: &[u8]| u32::from_le_bytes(b[12..16].try_into().unwrap());
    let mut bytes = left.to_vec();
    bytes[12..16].copy_from_slice(&(count(left) + count(right)).to_le_bytes());
    bytes.extend_from_slice(&right[16..]);
    bytes
}

#[test]
fn conflicting_boundaries_and_wrong_included_parents_reject_on_both_paths() {
    let (_spec, start, update, refs) = records();
    let limits = BundleLimits::default();
    let alternative = RunRecord::update(
        &start,
        refs[5].clone(),
        reference(ReferenceKind::Event, "json", b"other-event"),
        None,
        vec![],
    )
    .unwrap();
    assert_ne!(alternative.id(), update.id());
    assert!(Bundle::encode(
        &[
            BundleEntry::Record(&update),
            BundleEntry::Record(&alternative)
        ],
        limits
    )
    .is_err());
    let one = Bundle::encode(&[BundleEntry::Record(&update)], limits).unwrap();
    let other = Bundle::encode(&[BundleEntry::Record(&alternative)], limits).unwrap();
    assert!(Bundle::parse(&combine(&one, &other), limits).is_err());
    let mut bad_record = update.encode();
    bad_record[60..68].copy_from_slice(&2_u64.to_le_bytes());
    let bad_record = RunRecord::decode(&bad_record).unwrap();
    assert!(Bundle::encode(
        &[
            BundleEntry::Record(&start),
            BundleEntry::Record(&bad_record)
        ],
        limits
    )
    .is_err());
    let bad_partial = Bundle::encode(&[BundleEntry::Record(&bad_record)], limits).unwrap();
    let parent = Bundle::encode(&[BundleEntry::Record(&start)], limits).unwrap();
    assert!(Bundle::parse(&combine(&bad_partial, &parent), limits).is_err());
}

#[test]
fn fork_links_are_checked_and_missing_is_distinct_from_empty() {
    let (spec, start, update, refs) = records();
    let limits = BundleLimits::default();
    let fork = RunRecord::fork(id(2), &update, &spec, refs[5].clone(), None, vec![]).unwrap();
    let bytes = Bundle::encode(
        &[
            BundleEntry::Record(&fork),
            BundleEntry::Record(&update),
            BundleEntry::Record(&start),
        ],
        limits,
    )
    .unwrap();
    let bundle = Bundle::parse(&bytes, limits).unwrap();
    assert!(bundle.missing_dependencies().parents.is_empty());
    match bundle.record(fork.id()).unwrap().payload() {
        RecordPayload::Fork {
            parent_run,
            parent_boundary,
            ..
        } => {
            assert_eq!(*parent_run, update.run_id());
            assert_eq!(*parent_boundary, update.id());
        }
        _ => panic!("expected fork"),
    }
    let empty = reference(ReferenceKind::Package, "opaque", b"");
    let spec = RunSpec::new(
        spec.mode(),
        spec.model().clone(),
        spec.query().clone(),
        spec.representation().clone(),
        spec.semantics().clone(),
        vec![empty.clone()],
    )
    .unwrap();
    let partial = Bundle::encode(&[BundleEntry::Spec(&spec)], limits).unwrap();
    let partial = Bundle::parse(&partial, limits).unwrap();
    assert_eq!(partial.content(&empty), None);
    assert!(partial.missing_dependencies().content.contains(&empty));
    let present = Bundle::encode(
        &[BundleEntry::Spec(&spec), BundleEntry::Blob(&empty, b"")],
        limits,
    )
    .unwrap();
    let present = Bundle::parse(&present, limits).unwrap();
    assert_eq!(present.content(&empty), Some(&b""[..]));
    assert!(!present.missing_dependencies().content.contains(&empty));
}

#[test]
fn borrowed_payload_and_all_byte_mutations_and_tight_budgets() {
    let payload = [23; 1024];
    let reference = reference(ReferenceKind::Evidence, "opaque", &payload);
    let entries = [BundleEntry::Blob(&reference, &payload)];
    let limits = BundleLimits::default();
    let bytes = Bundle::encode(&entries, limits).unwrap();
    let bundle = Bundle::parse(&bytes, limits).unwrap();
    let borrowed = bundle.content(&reference).unwrap();
    assert_eq!(borrowed, payload);
    assert!(borrowed.as_ptr() >= bytes.as_ptr());
    assert!(
        (borrowed.as_ptr() as usize) + borrowed.len() <= (bytes.as_ptr() as usize) + bytes.len()
    );
    for at in 0..bytes.len() {
        let mut bad = bytes.clone();
        bad[at] ^= 1;
        assert!(Bundle::parse(&bad, limits).is_err(), "byte {at}");
    }
    for tight in [
        BundleLimits {
            max_total_bytes: bytes.len() - 1,
            ..limits
        },
        BundleLimits {
            max_item_bytes: payload.len() - 1,
            ..limits
        },
    ] {
        assert!(Bundle::parse(&bytes, tight).is_err());
        assert!(Bundle::encode(&entries, tight).is_err());
    }
    assert!(Bundle::encode(
        &[],
        BundleLimits {
            max_total_bytes: 15,
            ..limits
        }
    )
    .is_err());
    let wrong_id = ContentRef::new(ReferenceKind::Evidence, "opaque", b"different").unwrap();
    assert!(matches!(
        Bundle::encode(
            &[BundleEntry::Blob(&wrong_id, &payload)],
            BundleLimits {
                max_item_bytes: 1,
                ..limits
            }
        ),
        Err(ergodis_runtime::run_bundle::Error::Bounds)
    ));
}
