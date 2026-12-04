use ergodis_contract::SearchMode;
use ergodis_runtime::run_bundle::{Bundle, BundleLimits};
use ergodis_runtime::run_capture::{
    capture_bundle, capture_child_json, capture_json, Capture, Segment,
};
use ergodis_runtime::run_record::{RecordPayload, RunRecord};
use sha2::{Digest, Sha256};

fn fixture() -> (Capture, Vec<u8>) {
    let segment = |format: &str, bytes: &[u8]| Segment {
        format: format.into(),
        length: bytes.len() as u32,
    };
    let capture = Capture {
        schema: 1,
        run_id: "019925d0-0000-7001-8000-000000000001".into(),
        mode: SearchMode::Heuristic,
        model: segment("test.model", b"model"),
        query: segment("test.query", b"query"),
        representation: segment("test.representation", b"representation"),
        semantics: segment("test.semantics", b"semantics"),
        source_state: segment("test.state", b"state"),
        snapshot: Some(segment("test.answer", b"answer")),
        packages: vec![segment("test.package", b"package")],
        evidence: vec![segment("test.claim", b"evidence")],
    };
    (
        capture,
        b"modelqueryrepresentationsemanticsstateanswerpackageevidence".to_vec(),
    )
}

fn content_id_hex(id: ergodis_runtime::run_record::ContentId) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in id.as_bytes() {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    out
}

#[test]
fn capture_uses_existing_codec_and_resolves_all_dependencies() {
    let (capture, payload) = fixture();
    let bytes = capture_bundle(&capture, &payload).unwrap();
    let digest: [u8; 32] = Sha256::digest(&bytes).into();
    assert_eq!(
        digest,
        [
            0xe0, 0x23, 0xd9, 0xf7, 0x80, 0xc9, 0xed, 0x87, 0x2d, 0x7f, 0xa0, 0x7c, 0x18, 0xe9,
            0x7f, 0x06, 0x57, 0xcb, 0x2c, 0x6e, 0x14, 0x54, 0x68, 0x64, 0x0c, 0x00, 0x60, 0xa7,
            0x17, 0x05, 0xd0, 0x7b,
        ]
    );
    assert_eq!(
        bytes,
        capture_json(&serde_json::to_vec(&capture).unwrap(), &payload).unwrap()
    );
    let bundle = Bundle::parse(&bytes, BundleLimits::default()).unwrap();
    let missing = bundle.missing_dependencies();
    assert!(missing.specs.is_empty() && missing.parents.is_empty() && missing.content.is_empty());
    assert_eq!(bundle.manifest().records, 1);
    assert_eq!(bundle.manifest().specs, 1);
    let (_, record) = bundle.records().next().unwrap();
    assert_eq!(record.run_id().to_string(), capture.run_id);
    assert_eq!(
        bundle.spec(record.spec()).unwrap().mode(),
        SearchMode::Heuristic
    );
    let RecordPayload::Start {
        snapshot: Some(snapshot),
        evidence,
        ..
    } = record.payload()
    else {
        panic!("expected recorded start")
    };
    assert_eq!(bundle.content(snapshot), Some(b"answer".as_slice()));
    assert_eq!(bundle.content(&evidence[0]), Some(b"evidence".as_slice()));
    // Recording a claim does not manufacture checker support or authority.
    let report = ergodis_runtime::bundle_workflow::verify(
        &bytes,
        *bundle.records().next().unwrap().0,
        evidence[0].id(),
    )
    .unwrap();
    assert!(matches!(
        report,
        ergodis_runtime::bundle_workflow::VerificationReport::Unsupported { .. }
    ));
}

#[test]
fn capture_rejects_bad_identity_unknown_fields_and_unbound_bytes() {
    let (mut capture, payload) = fixture();
    assert!(capture_bundle(&capture, &payload[..payload.len() - 1]).is_err());
    let mut extra = payload.clone();
    extra.push(0);
    assert!(capture_bundle(&capture, &extra).is_err());
    capture.run_id = "019925d0-0000-4001-8000-000000000001".into();
    assert!(capture_bundle(&capture, &payload).is_err());
    let (capture, _) = fixture();
    let mut value = serde_json::to_value(capture).unwrap();
    value["verified"] = true.into();
    assert!(capture_json(&serde_json::to_vec(&value).unwrap(), &payload).is_err());
    assert!(capture_json(&vec![b' '; 65537], &payload).is_err());
}

#[test]
fn capture_preflights_segments_and_duplicate_references() {
    let (mut capture, payload) = fixture();
    capture.model.length = u32::MAX;
    assert!(capture_bundle(&capture, &payload).is_err());
    let (mut capture, payload) = fixture();
    capture.query.format = "".into();
    assert!(capture_bundle(&capture, &payload).is_err());
    let (mut capture, _) = fixture();
    capture.packages = vec![
        Segment {
            format: "p".into(),
            length: 0
        };
        65
    ];
    assert!(capture_bundle(&capture, &[]).is_err());
    let (mut capture, payload) = fixture();
    capture.evidence = vec![
        Segment {
            format: "same".into(),
            length: 4
        };
        2
    ];
    let mut duplicate = payload[..payload.len() - 8].to_vec();
    duplicate.extend_from_slice(b"same");
    duplicate.extend_from_slice(b"same");
    assert!(capture_bundle(&capture, &duplicate).is_err());
}

#[test]
fn capture_without_claims_is_valid_but_not_verified() {
    let (mut capture, _) = fixture();
    capture.snapshot = None;
    capture.packages.clear();
    capture.evidence.clear();
    let bytes = capture_bundle(&capture, b"modelqueryrepresentationsemanticsstate").unwrap();
    let bundle = Bundle::parse(&bytes, BundleLimits::default()).unwrap();
    assert_eq!(
        ergodis_runtime::bundle_workflow::evidence_refs(bundle.records().next().unwrap().1).count(),
        0
    );
}

#[test]
fn child_capture_preserves_parent_and_adds_an_explicit_fork_with_fresh_state() {
    let (parent_capture, parent_payload) = fixture();
    let parent_bytes = capture_bundle(&parent_capture, &parent_payload).unwrap();
    let parent_bundle = Bundle::parse(&parent_bytes, BundleLimits::default()).unwrap();
    let (parent_id, parent_record) = parent_bundle.records().next().unwrap();
    let parent_id = *parent_id;
    let parent_record_bytes = parent_record.encode();

    let mut child_capture = parent_capture.clone();
    child_capture.run_id = "019925d0-0000-7001-8000-000000000002".into();
    child_capture.model = Segment {
        format: "test.model.v2".into(),
        length: 5,
    };
    child_capture.source_state = Segment {
        format: "test.state".into(),
        length: 6,
    };
    child_capture.snapshot = Some(Segment {
        format: "test.answer".into(),
        length: 7,
    });
    let child_payload = b"modulqueryrepresentationsemanticsstate2answer2packageevidence";
    let child_metadata = serde_json::to_vec(&child_capture).unwrap();
    let child_bytes =
        capture_child_json(&parent_bytes, parent_id, &child_metadata, child_payload).unwrap();
    let child_bundle = Bundle::parse(&child_bytes, BundleLimits::default()).unwrap();

    assert_eq!(
        child_bundle.record(parent_id).unwrap().encode(),
        parent_record_bytes
    );
    assert_eq!(child_bundle.manifest().records, 2);
    assert_eq!(child_bundle.manifest().specs, 2);
    assert!(child_bundle.missing_dependencies().specs.is_empty());
    assert!(child_bundle.missing_dependencies().parents.is_empty());
    assert!(child_bundle.missing_dependencies().content.is_empty());
    let (child_id, child) = child_bundle
        .records()
        .find(|(_, record)| record.run_id().to_string() == child_capture.run_id)
        .unwrap();
    assert_ne!(*child_id, parent_id);
    let RecordPayload::Fork {
        parent_boundary,
        source_state,
        snapshot: Some(snapshot),
        ..
    } = child.payload()
    else {
        panic!("expected child fork with fresh source and snapshot")
    };
    assert_eq!(*parent_boundary, parent_id);
    assert_eq!(
        child_bundle.content(source_state),
        Some(b"state2".as_slice())
    );
    assert_eq!(child_bundle.content(snapshot), Some(b"answer2".as_slice()));
    // Existing query bytes are shared rather than duplicated in the child.
    assert_eq!(
        child_bundle.manifest().blobs,
        parent_bundle.manifest().blobs + 3
    );
}

#[test]
fn child_capture_allows_partial_parent_views_but_requires_explicit_included_boundary_and_fresh_id()
{
    let (capture, payload) = fixture();
    let complete = capture_bundle(&capture, &payload).unwrap();
    let parsed = Bundle::parse(&complete, BundleLimits::default()).unwrap();
    let (ancestor_id, ancestor) = parsed.records().next().unwrap();
    let ancestor_id = *ancestor_id;
    let spec = parsed.spec(ancestor.spec()).unwrap();
    let source = match ancestor.payload() {
        RecordPayload::Start { source_state, .. }
        | RecordPayload::Update { source_state, .. }
        | RecordPayload::Fork { source_state, .. } => source_state.clone(),
    };
    let intermediate = RunRecord::fork(
        "019925d0-0000-7001-8000-000000000002".parse().unwrap(),
        ancestor,
        spec,
        source,
        None,
        vec![],
    )
    .unwrap();
    let intermediate_id = intermediate.id();
    let partial = Bundle::encode(
        &[ergodis_runtime::run_bundle::BundleEntry::Record(
            &intermediate,
        )],
        BundleLimits::default(),
    )
    .unwrap();
    let mut child = capture.clone();
    child.run_id = "019925d0-0000-7001-8000-000000000003".into();
    child.model = Segment {
        format: "test.model.child".into(),
        length: 5,
    };
    let child_payload = b"childqueryrepresentationsemanticsstateanswerpackageevidence";
    let child_metadata = serde_json::to_vec(&child).unwrap();
    let child_bytes =
        capture_child_json(&partial, intermediate_id, &child_metadata, child_payload).unwrap();
    let child_bundle = Bundle::parse(&child_bytes, BundleLimits::default()).unwrap();
    assert_eq!(child_bundle.manifest().records, 2);
    assert!(child_bundle.record(intermediate_id).is_some());
    assert!(child_bundle
        .missing_dependencies()
        .parents
        .contains(&ancestor_id));
    assert!(child_bundle
        .missing_dependencies()
        .specs
        .contains(&spec.id()));

    let mut duplicate_id = child.clone();
    duplicate_id.run_id = intermediate.run_id().to_string();
    assert!(capture_child_json(
        &partial,
        intermediate_id,
        &serde_json::to_vec(&duplicate_id).unwrap(),
        child_payload
    )
    .is_err());
    assert!(capture_child_json(
        &partial,
        ergodis_runtime::run_record::ContentId::from_bytes([0; 32]),
        &child_metadata,
        child_payload
    )
    .is_err());
}

#[test]
fn child_capture_enforces_the_combined_bundle_capacity() {
    let large = vec![b'x'; 4 * 1024 * 1024 - 256];
    let mut parent = fixture().0;
    parent.model = Segment {
        format: "large.model".into(),
        length: large.len() as u32,
    };
    parent.query = Segment {
        format: "large.query".into(),
        length: large.len() as u32,
    };
    parent.representation = Segment {
        format: "large.representation".into(),
        length: large.len() as u32,
    };
    let mut parent_payload = Vec::with_capacity(3 * large.len() + 35);
    for bytes in [
        &large[..],
        &large[..],
        &large[..],
        b"semantics",
        b"state",
        b"answer",
        b"package",
        b"evidence",
    ] {
        parent_payload.extend_from_slice(bytes);
    }
    let parent_bytes = capture_bundle(&parent, &parent_payload).unwrap();
    let parent_bundle = Bundle::parse(&parent_bytes, BundleLimits::default()).unwrap();
    let parent_id = *parent_bundle.records().next().unwrap().0;

    let mut child = parent.clone();
    child.run_id = "019925d0-0000-7001-8000-000000000002".into();
    child.model.format = "large.model.child".into();
    child.query.format = "large.query.child".into();
    let mut child_payload = Vec::with_capacity(parent_payload.len());
    child_payload.extend(std::iter::repeat_n(b'y', large.len()));
    child_payload.extend(std::iter::repeat_n(b'z', large.len()));
    child_payload.extend_from_slice(&parent_payload[2 * large.len()..]);
    let metadata = serde_json::to_vec(&child).unwrap();
    assert!(capture_bundle(&parent, &parent_payload).is_ok());
    assert!(capture_bundle(&child, &child_payload).is_ok());
    assert!(capture_child_json(&parent_bytes, parent_id, &metadata, &child_payload).is_err());
}

/// Native-produced exchange artifact for the separately run actual-browser gate.
#[test]
#[ignore = "writes a fixture to an explicitly supplied external exchange directory"]
fn write_browser_exchange_fixture() {
    let directory = std::path::PathBuf::from(
        std::env::var_os("ERGODIS_CAPTURE_EXCHANGE").expect("ERGODIS_CAPTURE_EXCHANGE"),
    );
    std::fs::create_dir_all(&directory).unwrap();
    let (capture, payload) = fixture();
    let metadata = serde_json::to_vec(&capture).unwrap();
    let bundle = capture_json(&metadata, &payload).unwrap();
    std::fs::write(directory.join("capture.json"), metadata).unwrap();
    std::fs::write(directory.join("capture.bin"), payload).unwrap();
    std::fs::write(directory.join("capture.bundle"), &bundle).unwrap();

    let parent_bundle = Bundle::parse(&bundle, BundleLimits::default()).unwrap();
    let parent_id = *parent_bundle.records().next().unwrap().0;
    let segment = |format: &str, bytes: &[u8]| Segment {
        format: format.into(),
        length: bytes.len() as u32,
    };
    let child_capture = Capture {
        schema: 1,
        run_id: "019925d0-0000-7001-8000-000000000002".into(),
        mode: SearchMode::Heuristic,
        model: segment("test.model.child", b"child-model"),
        query: segment("test.query", b"query"),
        representation: segment("test.representation", b"representation"),
        semantics: segment("test.semantics", b"semantics"),
        source_state: segment("test.state", b"child-state"),
        snapshot: Some(segment("test.answer", b"child-answer")),
        packages: vec![segment("test.package", b"package")],
        evidence: vec![segment("test.claim", b"evidence")],
    };
    let child_payload =
        b"child-modelqueryrepresentationsemanticschild-statechild-answerpackageevidence";
    let child_metadata = serde_json::to_vec(&child_capture).unwrap();
    let child_bundle =
        capture_child_json(&bundle, parent_id, &child_metadata, child_payload).unwrap();
    std::fs::write(directory.join("child.json"), child_metadata).unwrap();
    std::fs::write(directory.join("child.bin"), child_payload).unwrap();
    std::fs::write(
        directory.join("child.parent-record"),
        content_id_hex(parent_id),
    )
    .unwrap();
    std::fs::write(directory.join("child.bundle"), child_bundle).unwrap();
}
