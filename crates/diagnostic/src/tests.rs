use super::*;
#[test]
fn decimal_and_identity_are_exact() {
    let mut value = Diagnostic::new(
        "ERG.DATALOG.BUDGET",
        Class::Budget,
        "admit",
        Subject::new(SubjectKind::Program),
    );
    value.budget = Some(Budget {
        bound: "rows".into(),
        object: SubjectKind::Program,
        observed: Decimal(u64::MAX),
        limit: None,
        unit: "rows".into(),
        round: None,
        knob: None,
        limit_source: "unknown".into(),
        retry: "none".into(),
        observed_at_least: true,
        limit_at_least: false,
    });
    let bytes = value.encode().unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("\"18446744073709551615\""));
    assert_eq!(
        Diagnostic::decode(&bytes).unwrap().budget.unwrap().observed,
        Decimal(u64::MAX)
    );
    let mut parsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    parsed["budget"]["limit"] = serde_json::json!(0);
    assert!(Diagnostic::decode(&serde_json::to_vec(&parsed).unwrap()).is_err());
}

#[test]
fn bounds_and_spans() {
    assert!(ByteSpan::from_source("éx".as_bytes(), 0, 2, Some(2)).is_some());
    assert!(ByteSpan::from_source("éx".as_bytes(), 0, 4, None).is_none());
    let mut value = Diagnostic::new(
        "ERG.CORE.SOURCE",
        Class::Source,
        "admit",
        Subject::new(SubjectKind::Program),
    );
    value.context = (0..17).map(|i| Context::new("i", i)).collect();
    assert_eq!(value.encode(), Err(DiagnosticError::Invalid));
}

#[test]
fn bounded_decode_rejects_forged_trust_and_deep_causes() {
    let mut value = Diagnostic::new(
        "ERG.RECORD.MISMATCH",
        Class::Record,
        "replay",
        Subject::new(SubjectKind::VerificationRecord),
    );
    value.trust = Some(Trust {
        kind: TrustKind::StoredRecordMismatch,
        scope: "record".into(),
        first_failed_field: Some("checker".into()),
    });
    let bytes = value.encode().unwrap();
    let mut parsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    parsed["trust"]["kind"] = serde_json::json!("certificate_rejected");
    assert_eq!(
        Diagnostic::decode(&serde_json::to_vec(&parsed).unwrap()),
        Err(DiagnosticError::Invalid)
    );
    let mut parsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    parsed["operation"] = serde_json::json!("forged");
    assert_eq!(
        Diagnostic::decode(&serde_json::to_vec(&parsed).unwrap()),
        Err(DiagnosticError::Invalid)
    );
    let mut parsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    parsed["subject"]["kind"] = serde_json::json!("invented_subject");
    assert_eq!(
        Diagnostic::decode(&serde_json::to_vec(&parsed).unwrap()),
        Err(DiagnosticError::Malformed)
    );

    let leaf = Diagnostic::new(
        "ERG.CORE.SOURCE",
        Class::Source,
        "admit",
        Subject::new(SubjectKind::Program),
    );
    let mut middle = leaf.clone();
    middle.cause = Some(Box::new(leaf.clone()));
    let mut root = leaf.clone();
    root.cause = Some(Box::new(middle.clone()));
    assert!(root.encode().is_ok());
    middle.cause = Some(Box::new(root));
    assert_eq!(middle.encode(), Err(DiagnosticError::Invalid));
    assert_eq!(
        Diagnostic::decode(&vec![b' '; MAX_BYTES + 1]),
        Err(DiagnosticError::TooLarge)
    );
}

#[test]
fn decode_rejects_wrong_content_identifiers_at_every_cause_depth() {
    let leaf = Diagnostic::new(
        "ERG.CORE.SOURCE",
        Class::Source,
        "admit",
        Subject::new(SubjectKind::Program),
    );
    let mut middle = leaf.clone();
    middle.cause = Some(Box::new(leaf.clone()));
    let mut root = leaf;
    root.cause = Some(Box::new(middle));
    let bytes = root.encode().unwrap();
    assert!(Diagnostic::decode(&bytes).is_ok());

    for depth in 0..=MAX_CAUSE_DEPTH {
        let mut parsed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let mut node = &mut parsed;
        for _ in 0..depth {
            node = &mut node["cause"];
        }
        node["diagnostic_id"] = serde_json::json!("0".repeat(64));
        assert_eq!(
            Diagnostic::decode(&serde_json::to_vec(&parsed).unwrap()),
            Err(DiagnosticError::Invalid),
            "wrong identifier at depth {depth}"
        );
    }

    let mut edited = Diagnostic::decode(&bytes).unwrap();
    let mut node = Some(&mut edited);
    while let Some(diagnostic) = node {
        diagnostic.diagnostic_id = "0".repeat(64);
        node = diagnostic.cause.as_deref_mut();
    }
    assert_eq!(edited.encode().unwrap(), bytes);
}

#[test]
fn a_cost_limit_names_the_fact() {
    let error = ergodis_contract::rule_contract::Error::CostLimit {
        relation: "pair".into(),
        tuple: vec![3, 2],
    };
    let diagnostic = core::contract(&error, "evaluate");
    assert_eq!(diagnostic.code, "ERG.CORE.COST_LIMIT");
    assert_eq!(
        diagnostic.context,
        [
            Context::new("relation", "pair"),
            Context::new("tuple", "3,2")
        ]
    );
    diagnostic.encode().unwrap();
}

#[test]
fn code_registry_is_unique_and_rejects_unknown_codes() {
    let mut codes = std::collections::BTreeSet::new();
    for code in CODES.iter().chain(REL_CODES) {
        assert!(codes.insert(*code), "duplicate code: {code}");
        assert!(known_code(code));
    }
    assert!(!known_code("REL9999"));
    assert!(!known_code("ERG.RECORD.MISMATC"));
}
