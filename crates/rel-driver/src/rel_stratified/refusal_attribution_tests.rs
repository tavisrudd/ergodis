use super::{
    checker_relation_count_disagreement, layer_refusal, route_budget_failure, MAX_COMPLEMENT,
    MAX_FILTER, MAX_LAYER_TUPLES,
};
use ergodis_contract::datalog::{BudgetBound, BudgetObject, BudgetRefusal, BudgetUnit};
use ergodis_rel_frontend::lower::{Budget, Span};
use ergodis_rel_frontend::{Limits, Workspace};

#[test]
fn route_guards_share_the_numbered_span_failure_shape() {
    let span = Span { start: 17, end: 29 };
    let related = 31;
    let cases = [
        (Budget::Complement, MAX_COMPLEMENT),
        (Budget::Filter, MAX_FILTER),
        (Budget::LayerTuples, MAX_LAYER_TUPLES),
    ];
    for (budget, limit) in cases {
        let found = limit + 1;
        let error = route_budget_failure(3, budget, found, limit, span, related)
            .expect("the projected count is over its route bound");
        let super::Error::RouteBudget {
            layer,
            failure,
            projected,
            limit: exact_limit,
        } = error
        else {
            panic!("expected exact route refusal")
        };
        assert_eq!(layer, 3);
        assert_eq!(projected, found);
        assert_eq!(exact_limit, limit);
        assert_eq!(failure.budget, budget);
        assert_eq!(failure.found, found as u32);
        assert_eq!(failure.limit, limit as u32);
        assert_eq!(
            (failure.start, failure.end, failure.related),
            (17, 29, related)
        );
        assert_eq!(failure.code.id(), "REL0503");
    }
    assert!(
        route_budget_failure(3, Budget::Filter, MAX_FILTER, MAX_FILTER, span, related).is_none()
    );
    let over_u32 = (u64::from(u32::MAX)) + 10;
    let error = route_budget_failure(
        4,
        Budget::Complement,
        over_u32,
        MAX_COMPLEMENT,
        span,
        related,
    )
    .expect("over-u32 route count is retained");
    let super::Error::RouteBudget {
        projected, failure, ..
    } = error
    else {
        panic!("expected exact route refusal")
    };
    assert_eq!(projected, over_u32);
    assert_eq!(failure.found, u32::MAX);
}

#[test]
fn checker_relation_count_disagreement_names_the_missing_slot() {
    let super::Error::CheckersDisagree(disagreement) =
        checker_relation_count_disagreement(2, 4, "<missing relation>")
    else {
        panic!("expected checker relation-count disagreement")
    };
    assert_eq!(disagreement.layer, 2);
    assert_eq!(disagreement.relation_index, 4);
    assert_eq!(disagreement.relation, "<missing relation>");
    assert_eq!(disagreement.row, 0);
    assert!(disagreement.evaluated.is_none());
    assert!(disagreement.checked.is_none());
}

#[test]
fn driver_keeps_workspace_reservation_and_row_records_distinct() {
    let source = b"def seed = {1}\ndef copy(x) = seed(x)\n";
    let mut workspace = Workspace::new(Limits::default()).expect("workspace");
    let mut parsed = workspace.parse(source).expect("parse");
    parsed.admit().expect("admit");
    parsed
        .lower_with(ergodis_rel_frontend::lower::BodyPolicy::Nary)
        .expect("lower");
    let names = vec!["seed".to_owned(), "copy".to_owned()];
    let index_of = vec![0, 1];
    let cases = [
        (
            BudgetRefusal {
                bound: BudgetBound::WorkspaceBytes,
                object: BudgetObject::Workspace,
                limit: Some(1 << 34),
                observed: (1 << 34) + 1,
                unit: BudgetUnit::Bytes,
                round: None,
                knob: Some(ergodis_contract::datalog::BudgetKnob::MaxRows),
            },
            false,
        ),
        (
            BudgetRefusal {
                bound: BudgetBound::Reservation,
                object: BudgetObject::Workspace,
                limit: None,
                observed: 4096,
                unit: BudgetUnit::Bytes,
                round: None,
                knob: Some(ergodis_contract::datalog::BudgetKnob::MaxRows),
            },
            false,
        ),
        (
            BudgetRefusal {
                bound: BudgetBound::MaxRows,
                object: BudgetObject::Relation { index: 1 },
                limit: Some(8),
                observed: 9,
                unit: BudgetUnit::Rows,
                round: Some(2),
                knob: Some(ergodis_contract::datalog::BudgetKnob::MaxRows),
            },
            true,
        ),
    ];
    for (refusal, has_lower_failure) in cases {
        let error = layer_refusal(
            0,
            refusal,
            &names,
            &index_of,
            workspace.rir(),
            Span::default(),
        );
        let super::Error::LayerRefusal {
            relation,
            source_span,
            refusal: kept,
            lower_failure,
            ..
        } = error
        else {
            panic!("core refusal should retain its layer record")
        };
        assert_eq!(kept, refusal);
        assert_eq!(lower_failure.is_some(), has_lower_failure);
        if has_lower_failure {
            assert_eq!(relation.unwrap().name, "copy");
            let span = source_span.unwrap();
            let failure = lower_failure.unwrap();
            assert_eq!(failure.budget, Budget::RowCapacity);
            assert_eq!((failure.found, failure.limit), (9, 8));
            assert_eq!((failure.start, failure.end), (span.start, span.end));
        } else {
            assert!(relation.is_none());
            assert!(source_span.is_none());
        }
    }
}
