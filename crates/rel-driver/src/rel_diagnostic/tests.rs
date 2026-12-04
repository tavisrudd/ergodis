use super::*;
use crate::rel_stratified::{CheckerDisagreement, RecordField, RecordKind};
#[test]
fn non_ascii_byte_span_and_arity() {
    let source = "é R(x)".as_bytes();
    let failure = SemanticFailure {
        start: 3,
        end: 4,
        related: 0,
        code: ErrorCode::ArityMismatch,
        found: 2,
        expected: 1,
    };
    let d = semantic(source, failure).unwrap();
    assert_eq!(d.subject.span.unwrap().start, 3);
    assert_eq!(d.context[0].value, "2");
}
#[test]
fn verifier_and_record_are_distinct() {
    let source = b"x";
    let disagreement = Error::CheckersDisagree(CheckerDisagreement {
        layer: 2,
        relation_index: 3,
        relation: "r".into(),
        row: 4,
        evaluated: Some(vec![1]),
        checked: None,
    });
    let record = Error::RecordMismatch {
        kind: RecordKind::Complement,
        index: 5,
        field: RecordField::Digest,
    };
    let a = stratified(source, &disagreement).unwrap();
    let b = stratified(source, &record).unwrap();
    assert_ne!(a.code, b.code);
    assert_eq!(a.trust.unwrap().kind, TrustKind::CheckerDisagreement);
    assert_eq!(b.trust.unwrap().kind, TrustKind::StoredRecordMismatch);
}
#[test]
fn saturated_route_projection_is_explicit() {
    use ergodis_rel_frontend::Budget as RelBudget;
    let source = b"x";
    let failure = LowerFailure {
        start: 0,
        end: 1,
        related: NONE,
        found: u32::MAX,
        limit: 2,
        code: ErrorCode::BackendBudget,
        budget: RelBudget::LayerTuples,
    };
    let error = Error::RouteBudget {
        layer: 1,
        failure,
        projected: u64::MAX,
        limit: u64::MAX - 1,
    };
    let d = stratified(source, &error).unwrap();
    assert_eq!(d.budget.as_ref().unwrap().observed, Decimal(u64::MAX));
    assert!(d.budget.unwrap().observed_at_least);
    let standalone = lowering(
        source,
        LowerFailure {
            limit: u32::MAX,
            ..failure
        },
    )
    .unwrap();
    assert!(standalone.budget.as_ref().unwrap().observed_at_least);
    assert!(standalone.budget.as_ref().unwrap().limit_at_least);
}

#[test]
fn record_index_and_oversized_disagreement_are_not_truncated() {
    let source = b"x";
    let record = Error::RecordMismatch {
        kind: RecordKind::Aggregate,
        index: usize::MAX,
        field: RecordField::Materialization,
    };
    let d = stratified(source, &record).unwrap();
    assert!(d
        .context
        .iter()
        .any(|c| c.name == "record_index" && c.value == usize::MAX.to_string()));
    assert_eq!(
        d.trust.unwrap().first_failed_field.as_deref(),
        Some("materialization")
    );
    let disagreement = Error::CheckersDisagree(CheckerDisagreement {
        layer: 0,
        relation_index: 0,
        relation: "r".into(),
        row: 0,
        evaluated: Some(vec![1; 200]),
        checked: None,
    });
    assert_eq!(
        stratified(source, &disagreement),
        Err(DiagnosticError::Invalid)
    );
}

#[test]
fn inconsistent_route_budget_is_refused() {
    let failure = LowerFailure {
        start: 0,
        end: 1,
        related: NONE,
        found: 0,
        limit: 0,
        code: ErrorCode::OutsideFragment,
        budget: RelBudget::GroundBody,
    };
    let error = Error::RouteBudget {
        layer: 0,
        failure,
        projected: 10,
        limit: 8,
    };
    assert_eq!(stratified(b"x", &error), Err(DiagnosticError::Invalid));
    let failure = LowerFailure {
        code: ErrorCode::BackendBudget,
        budget: RelBudget::None,
        ..failure
    };
    assert_eq!(lowering(b"x", failure), Err(DiagnosticError::Invalid));
}
