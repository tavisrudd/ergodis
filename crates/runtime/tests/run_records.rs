use std::str::FromStr;

use ergodis_contract::SearchMode;
use ergodis_runtime::run_record::{
    ContentId, ContentRef, RecordPayload, ReferenceKind, RunId, RunRecord, RunSpec,
};
use uuid::Uuid;

fn run_id(seed: u8) -> RunId {
    let mut bytes = [seed; 16];
    bytes[0] = 0x01;
    bytes[6] = 0x70 | (seed & 0x0f);
    bytes[8] = 0x80 | (seed & 0x3f);
    RunId::new(Uuid::from_bytes(bytes)).unwrap()
}

fn reference(kind: ReferenceKind, format: &str, payload: &[u8]) -> ContentRef {
    ContentRef::new(kind, format, payload).unwrap()
}

fn spec() -> RunSpec {
    RunSpec::new(
        SearchMode::ProofGenerating,
        reference(ReferenceKind::Model, "json", br#"{"model":1}"#),
        reference(ReferenceKind::Query, "json", br#"{"query":1}"#),
        reference(
            ReferenceKind::Representation,
            "json",
            br#"{"representation":1}"#,
        ),
        reference(ReferenceKind::Semantics, "v1", b"semantics"),
        vec![],
    )
    .unwrap()
}

fn alternate_spec() -> RunSpec {
    RunSpec::new(
        SearchMode::ProofGenerating,
        reference(ReferenceKind::Model, "json", br#"{"model":1}"#),
        reference(ReferenceKind::Query, "json", br#"{"query":1}"#),
        reference(
            ReferenceKind::Representation,
            "json",
            br#"{"representation":1}"#,
        ),
        reference(ReferenceKind::Semantics, "v1", b"other-semantics"),
        vec![],
    )
    .unwrap()
}

fn source(seed: u8) -> ContentRef {
    reference(ReferenceKind::SourceState, "json", &[seed])
}

#[test]
fn uuidv7_round_trip_and_invalid_version_or_variant() {
    let id = run_id(7);
    let text = id.to_string();
    assert_eq!(RunId::from_str(&text).unwrap(), id);
    assert_eq!(text.as_bytes()[14], b'7');

    let mut wrong_version = *id.as_bytes();
    wrong_version[6] = 0x60;
    assert!(RunId::new(Uuid::from_bytes(wrong_version)).is_err());
    let mut wrong_variant = *id.as_bytes();
    wrong_variant[8] = 0x40;
    assert!(RunId::new(Uuid::from_bytes(wrong_variant)).is_err());
    assert!(RunId::from_str("not-a-uuid").is_err());
}

#[test]
fn start_update_fork_and_parent_linkage_are_immutable() {
    let run = run_id(1);
    let plan = spec();
    let start = RunRecord::start(run, &plan, source(1), None, vec![]).unwrap();
    assert_eq!(RunRecord::decode(&start.encode()).unwrap(), start);
    assert_eq!(
        RunRecord::decode_expected(&start.encode(), start.id()).unwrap(),
        start
    );
    assert_eq!(start.sequence(), 0);
    assert!(start.predecessor().is_none());
    let independent = RunRecord::start(run_id(9), &plan, source(1), None, vec![]).unwrap();
    assert_eq!(independent.spec(), start.spec());
    assert_ne!(independent.id(), start.id());

    let update = RunRecord::update(
        &start,
        source(2),
        reference(ReferenceKind::Event, "json", b"event"),
        None,
        vec![reference(ReferenceKind::Evidence, "json", b"claim")],
    )
    .unwrap();
    assert_eq!(update.sequence(), 1);
    update.check_parent(&start).unwrap();
    assert_eq!(RunRecord::decode(&update.encode()).unwrap(), update);
    assert_eq!(start.sequence(), 0);
    assert_ne!(start.id(), update.id());

    let fork = RunRecord::fork(run_id(2), &update, &plan, source(3), None, vec![]).unwrap();
    assert_eq!(fork.sequence(), 0);
    fork.check_parent(&update).unwrap();
    assert!(RunRecord::fork(run, &update, &plan, source(3), None, vec![]).is_err());

    let other = RunRecord::start(run_id(3), &plan, source(9), None, vec![]).unwrap();
    assert!(update.check_parent(&other).is_err());
    assert!(fork.check_parent(&other).is_err());
    let other_spec = alternate_spec();
    let wrong_spec = RunRecord::start(run_id(8), &other_spec, source(8), None, vec![]).unwrap();
    let wrong_update = RunRecord::update(
        &wrong_spec,
        source(9),
        reference(ReferenceKind::Event, "json", b"event"),
        None,
        vec![],
    )
    .unwrap();
    assert!(wrong_update.check_parent(&start).is_err());
}

#[test]
fn codec_rejects_corruption_truncation_trailing_and_wrong_reference_kinds() {
    let plan = spec();
    let start = RunRecord::start(run_id(4), &plan, source(1), None, vec![]).unwrap();
    let encoded = start.encode();
    let external_expected = ContentId::from_bytes(*start.id().as_bytes());
    assert_eq!(
        RunRecord::decode_expected(&encoded, external_expected).unwrap(),
        start
    );
    assert!(RunRecord::decode_expected(&encoded, ContentId::from_bytes([0; 32])).is_err());
    for index in [0, 8, 12, encoded.len() - 1] {
        let mut corrupted = encoded.clone();
        corrupted[index] ^= 1;
        assert!(
            RunRecord::decode_expected(&corrupted, start.id()).is_err(),
            "byte {index}"
        );
    }
    for length in [0, 7, encoded.len() - 1] {
        assert!(RunRecord::decode(&encoded[..length]).is_err());
    }
    let mut trailing = encoded.clone();
    trailing.push(0);
    assert!(RunRecord::decode(&trailing).is_err());
    let mut version = encoded.clone();
    version[8] ^= 1;
    assert!(RunRecord::decode(&version).is_err());

    let wrong_source = reference(ReferenceKind::Evidence, "json", b"claim");
    assert!(RunRecord::start(run_id(5), &plan, wrong_source, None, vec![]).is_err());
    let wrong_event = reference(ReferenceKind::Snapshot, "json", b"snapshot");
    assert!(RunRecord::update(&start, source(2), wrong_event, None, vec![]).is_err());
}

#[test]
fn evidence_references_remain_claims_without_authority() {
    let plan = spec();
    let evidence = reference(ReferenceKind::Evidence, "receipt-v0", b"unverified");
    let record =
        RunRecord::start(run_id(6), &plan, source(1), None, vec![evidence.clone()]).unwrap();
    match record.payload() {
        RecordPayload::Start {
            evidence: claims, ..
        } => assert_eq!(claims, &[evidence]),
        _ => panic!("expected start payload"),
    }
    assert_eq!(
        RunRecord::decode(&record.encode()).unwrap().payload(),
        record.payload()
    );
}

#[test]
fn canonical_spec_and_reference_identity_vectors() {
    // Independently generated with Python hashlib and struct.pack('<H', ...).
    let event = reference(ReferenceKind::Event, "event-v1", &[7, 9, 0, 0, 0]);
    let hex = |bytes: &[u8]| bytes.iter().map(|v| format!("{v:02x}")).collect::<String>();
    assert_eq!(
        hex(event.id().as_bytes()),
        "8e4d1dadf2350e234e25cc6e7e7c3ac2acb86388bf3918916a4fe8961fd3fb44"
    );
    assert_eq!(
        hex(spec().id().as_bytes()),
        "1c72eca7aa5a5c64dae6e1407b3ae0fd56616c04c32ca46e798cfd863562e3aa"
    );
    event.verify_bytes(&[7, 9, 0, 0, 0]).unwrap();
    assert!(event.verify_bytes(&[7, 8, 0, 0, 0]).is_err());
    assert_ne!(
        event.id(),
        reference(ReferenceKind::Evidence, "event-v1", &[7, 9, 0, 0, 0]).id()
    );
    assert_ne!(
        event.id(),
        reference(ReferenceKind::Event, "event-v2", &[7, 9, 0, 0, 0]).id()
    );
    let bytes = spec().encode();
    assert_eq!(RunSpec::decode(&bytes).unwrap(), spec());
    for end in 0..bytes.len() {
        assert!(RunSpec::decode(&bytes[..end]).is_err());
    }
    let mut trailing = bytes;
    trailing.push(0);
    assert!(RunSpec::decode(&trailing).is_err());
    let rfc_vector: RunId = "017f22e2-79b0-7cc3-98c4-dc0c0c07398f".parse().unwrap();
    assert_eq!(
        rfc_vector.to_string(),
        "017f22e2-79b0-7cc3-98c4-dc0c0c07398f"
    );
}

#[test]
fn local_shape_and_collection_limits_are_enforced_on_import() {
    let plan = spec();
    let start = RunRecord::start(run_id(1), &plan, source(1), None, vec![]).unwrap();
    let fork = RunRecord::fork(run_id(2), &start, &plan, source(1), None, vec![]).unwrap();
    let mut bad = fork.encode();
    // Schema v1: header12 + run16 + spec32 + seq8 + predecessor flag1 + payload tag1.
    bad[70..86].copy_from_slice(fork.run_id().as_bytes());
    assert!(RunRecord::decode(&bad).is_err());
    let claim = reference(ReferenceKind::Evidence, "claim-v1", b"claim");
    assert!(RunRecord::start(
        run_id(1),
        &plan,
        source(1),
        None,
        vec![claim.clone(), claim.clone()]
    )
    .is_err());
    assert!(RunRecord::start(run_id(1), &plan, source(1), None, vec![claim; 65]).is_err());
    assert!(ContentRef::new(ReferenceKind::Event, "", b"").is_err());
    assert!(ContentRef::new(ReferenceKind::Event, "a".repeat(97), b"").is_err());
    assert!(RunRecord::decode(&vec![0; (1 << 20) + 1]).is_err());
    let update = RunRecord::update(
        &start,
        source(2),
        reference(ReferenceKind::Event, "v1", b"event"),
        None,
        vec![],
    )
    .unwrap();
    let mut terminal = update.encode();
    terminal[60..68].copy_from_slice(&u64::MAX.to_le_bytes());
    let terminal = RunRecord::decode(&terminal).unwrap();
    assert!(terminal.check_parent(&start).is_err());
    assert!(RunRecord::update(
        &terminal,
        source(3),
        reference(ReferenceKind::Event, "v1", b"event"),
        None,
        vec![]
    )
    .is_err());
}
