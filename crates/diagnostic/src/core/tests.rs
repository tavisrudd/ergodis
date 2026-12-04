use super::*;
#[test]
fn unknown_limit_and_record_distinction() {
    let r = BudgetRefusal {
        bound: BudgetBound::Reservation,
        object: BudgetObject::Workspace,
        limit: None,
        observed: u64::MAX,
        unit: BudgetUnit::Bytes,
        round: Some(3),
        knob: None,
    };
    let d = budget(&r, "evaluate");
    assert_eq!(d.budget.as_ref().unwrap().limit, None);
    assert_eq!(d.budget.as_ref().unwrap().observed, Decimal(u64::MAX));
    assert_eq!(
        Diagnostic::decode(&d.encode().unwrap()).unwrap().budget,
        d.budget
    );
    let refused = replay(
        &ReplayError::Rejected(Error::Ranked(
            ergodis_contract::ranked::Rejection::Coverage(4),
        )),
        "replay",
    );
    let stale = replay(&ReplayError::Record(RecordField::Checker), "replay");
    assert_eq!(refused.trust.unwrap().kind, TrustKind::CertificateRejected);
    assert_eq!(
        stale.trust.unwrap().first_failed_field.as_deref(),
        Some("checker")
    );
    assert!(stale.cause.is_none());
    let source_refusal = replay(
        &ReplayError::Rejected(Error::DatalogSource(
            ergodis_contract::datalog::SourceRefusal {
                object: SourceObject::Program,
                requirement: ergodis_contract::datalog::SourceRequirement::NonemptyRelations,
            },
        )),
        "replay",
    );
    assert_eq!(
        source_refusal.trust.unwrap().kind,
        TrustKind::CheckerRejected
    );
    assert_eq!(source_refusal.subject.kind, K::Source);
}
#[test]
fn source_coordinates() {
    let d = source(
        &ergodis_contract::datalog::SourceRefusal {
            object: SourceObject::PreparedFact {
                relation_index: 8,
                row_index: 13,
            },
            requirement: ergodis_contract::datalog::SourceRequirement::FactValuesInDomain,
        },
        "admit",
    );
    assert_eq!(d.subject.parent_index, Some(8));
    assert_eq!(d.subject.index, Some(13));
    assert_eq!(d.context[0].value, "fact_values_in_domain");
}
