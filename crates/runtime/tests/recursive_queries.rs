use ergodis_runtime::recursive::{FactReplacement, RecursiveQuery, UpdateKind};

fn query(limit: u32) -> RecursiveQuery {
    RecursiveQuery::from_json(include_bytes!("../../rules/tests/distance.json"), limit).unwrap()
}

fn replacement(query: &RecursiveQuery, value: u32) -> FactReplacement {
    FactReplacement {
        schema: 1,
        expected_sequence: query.sequence(),
        expected_source: query.source_id(),
        relation: "edge".into(),
        tuple: vec![0, 1],
        expected_old: query.input("edge", &[0, 1]).unwrap(),
        value,
    }
}

#[test]
fn updates_retract_and_consume_a_bounded_sequence() {
    let mut query = query(3);
    assert_eq!(&query.values()[16..20], &[0, 3, 2, 6]);
    let initial = query.snapshot();
    // The runtime claims the grounding's universal bound, not the scalar count:
    // four `dist` outputs over 21 scalar slots give `min(21, 4 + 1) = 5`.
    assert_eq!(initial.certificate.rounds, 5);
    assert_eq!(initial.certificate.scalar_count, 21);
    let improved = query.replace(&replacement(&query, 1)).unwrap();
    assert_eq!(improved.sequence, 1);
    assert_eq!(improved.work.kind, UpdateKind::Improvement);
    assert_eq!(&query.values()[16..20], &[0, 1, 2, 4]);
    query.verify(&improved.certificate).unwrap();
    let restored = query.replace(&replacement(&query, 7)).unwrap();
    assert_eq!(restored.work.kind, UpdateKind::Retraction);
    assert_eq!(restored.certificate.values, initial.certificate.values);
    let unchanged = query.replace(&replacement(&query, 7)).unwrap();
    assert_eq!(unchanged.work.kind, UpdateKind::Unchanged);
    assert_eq!(unchanged.remaining_updates, 0);
    assert!(query.replace(&replacement(&query, 1)).is_err());
    assert_eq!(query.snapshot(), unchanged);
}

#[test]
fn failed_admission_preserves_source_certificate_and_sequence() {
    let mut query = query(20);
    let initial = query.snapshot();
    for bad in 0..7 {
        let mut request = replacement(&query, 1);
        match bad {
            0 => request.schema = 2,
            1 => request.expected_sequence = 1,
            2 => request.expected_source[0] ^= 1,
            3 => request.expected_old = 42,
            4 => request.relation = "missing".into(),
            5 => request.tuple = vec![0],
            _ => request.tuple = vec![0, 4],
        }
        assert!(query.replace(&request).is_err());
        assert_eq!(query.snapshot(), initial);
        assert_eq!(query.source_id(), initial.certificate.source_id);
    }
    let mut wire = serde_json::to_value(replacement(&query, 1)).unwrap();
    wire["unexpected"] = true.into();
    assert!(query
        .replace_json(&serde_json::to_vec(&wire).unwrap())
        .is_err());
    assert_eq!(query.snapshot(), initial);
    let old = replacement(&query, 1);
    query.replace(&old).unwrap();
    let held = query.snapshot();
    assert!(query.replace(&old).is_err());
    assert_eq!(query.snapshot(), held);
    let mut forged = held.certificate.clone();
    forged.values[17] = 0;
    assert!(query.verify(&forged).is_err());
    assert!(
        RecursiveQuery::from_json(include_bytes!("../../rules/tests/distance.json"), 0).is_err()
    );
}
