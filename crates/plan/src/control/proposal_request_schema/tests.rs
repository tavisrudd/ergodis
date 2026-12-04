use super::*;

#[test]
fn registry_identity_binds_the_complete_descriptor() {
    let base = ProposalRequestSchemaSpec::new(
        "test.request",
        1,
        ProposalRequestEncoding::CanonicalCbor,
        1024,
        ProposalRole::Heuristic.mask(),
        vec![3, 7].into_boxed_slice(),
    )
    .unwrap();
    let changed = ProposalRequestSchemaSpec::new(
        "test.request",
        2,
        ProposalRequestEncoding::CanonicalCbor,
        1024,
        ProposalRole::Heuristic.mask(),
        vec![3, 7].into_boxed_slice(),
    )
    .unwrap();
    assert_ne!(base.id(), changed.id());
    assert_eq!(
        ProposalRequestSchemaId::from_hex(&base.id().to_hex()).unwrap(),
        base.id()
    );
}

#[test]
fn registry_enforces_role_provider_and_payload_bounds() {
    let schema = ProposalRequestSchemaSpec::new(
        "test.request",
        1,
        ProposalRequestEncoding::TypedPlan,
        8,
        ProposalRole::NecessaryReduction.mask(),
        vec![9].into_boxed_slice(),
    )
    .unwrap();
    let id = schema.id();
    let registry = ProposalRequestSchemaRegistry::new([schema]).unwrap();
    assert!(registry
        .validate(id, 9, ProposalRole::NecessaryReduction, 8)
        .is_ok());
    assert_eq!(
        registry.validate(id, 8, ProposalRole::NecessaryReduction, 8),
        Err(ProposalRequestSchemaError::NotAdmitted)
    );
    assert_eq!(
        registry.validate(id, 9, ProposalRole::Heuristic, 8),
        Err(ProposalRequestSchemaError::NotAdmitted)
    );
    assert_eq!(
        registry.validate(id, 9, ProposalRole::NecessaryReduction, 9),
        Err(ProposalRequestSchemaError::NotAdmitted)
    );
}

#[test]
fn malformed_or_duplicate_registries_fail_closed() {
    assert!(ProposalRequestSchemaSpec::new(
        "Bad Name",
        1,
        ProposalRequestEncoding::Utf8,
        1,
        1,
        Box::new([]),
    )
    .is_err());
    assert!(ProposalRequestSchemaSpec::new(
        "test.request",
        1,
        ProposalRequestEncoding::Utf8,
        1,
        1,
        vec![2, 2].into_boxed_slice(),
    )
    .is_err());
    assert!(ProposalRequestSchemaRegistry::new([]).is_err());
    let schema = ProposalRequestSchemaSpec::new(
        "test.request",
        1,
        ProposalRequestEncoding::Utf8,
        1,
        1,
        Box::new([]),
    )
    .unwrap();
    assert!(ProposalRequestSchemaRegistry::new([schema.clone(), schema]).is_err());
    let first = ProposalRequestSchemaSpec::new(
        "test.ambiguous",
        1,
        ProposalRequestEncoding::Utf8,
        1,
        1,
        Box::new([]),
    )
    .unwrap();
    let second = ProposalRequestSchemaSpec::new(
        "test.ambiguous",
        1,
        ProposalRequestEncoding::Utf8,
        2,
        1,
        Box::new([]),
    )
    .unwrap();
    assert!(ProposalRequestSchemaRegistry::new([first, second]).is_err());
}
