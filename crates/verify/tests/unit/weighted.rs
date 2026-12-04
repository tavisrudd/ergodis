use super::*;
use ergodis_contract::datalog::Slot;
use ergodis_contract::weighted::{
    encode_weighted_envelope, encode_weighted_prepared, encode_weighted_result_for_source, Addend,
    PreparedWeightedAtom as Atom, PreparedWeightedFacts, PreparedWeightedRule as Rule,
    PreparedWeightedSource, TypedValue, WeightedRelation,
};

const X: [Slot; 1] = [Slot::Variable(0)];
const P_HEAD: Atom<'static> = Atom {
    relation: 0,
    slots: &X,
};
const Q_HEAD: Atom<'static> = Atom {
    relation: 1,
    slots: &X,
};
const P_BODY: [Atom<'static>; 1] = [P_HEAD];
const Q_BODY: [Atom<'static>; 1] = [Q_HEAD];
const TWO: [Addend; 1] = [Addend::Literal(2)];
const ONE: [Addend; 1] = [Addend::Literal(1)];
const ZERO: [Addend; 1] = [Addend::Literal(0)];
const RULE_P_TO_Q_2: Rule<'static> = Rule {
    head: Q_HEAD,
    body: &P_BODY,
    variables: 1,
    addends: &TWO,
};
const RULE_P_TO_Q_1: Rule<'static> = Rule {
    head: Q_HEAD,
    body: &P_BODY,
    variables: 1,
    addends: &ONE,
};
const RULE_Q_TO_P_0: Rule<'static> = Rule {
    head: P_HEAD,
    body: &Q_BODY,
    variables: 1,
    addends: &ZERO,
};
const RULE_P_TO_Q_0: Rule<'static> = Rule {
    head: Q_HEAD,
    body: &P_BODY,
    variables: 1,
    addends: &ZERO,
};

type CheckedBundle = (
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Result<VerifiedWeighted, CheckError>,
);

fn check_bundle(
    source: &PreparedWeightedSource<'_>,
    result: weighted::WeightedResult,
) -> CheckedBundle {
    let source_bytes = encode_weighted_prepared(source).unwrap();
    let admitted = weighted::decode_weighted_prepared(&source_bytes).unwrap();
    let result_bytes = encode_weighted_result_for_source(&result, &admitted).unwrap();
    let envelope = encode_weighted_envelope(WeightedEnvelope {
        source_id: weighted::weighted_identity(&source_bytes),
        result_id: weighted::weighted_result_identity(&result_bytes),
    });
    let checked = check(source, &result_bytes);
    assert_eq!(
        checked.as_ref().map(VerifiedWeighted::record),
        verify(&source_bytes, &result_bytes, &envelope).as_ref()
    );
    if let Ok(outcome) = &checked {
        assert_eq!(outcome.result(), &result);
    }
    (source_bytes, result_bytes, envelope, checked)
}

fn bundle(
    fact_cost: Option<u32>,
    rules: &[Rule<'_>],
    values_for_result: &[(u32, u32)],
) -> CheckedBundle {
    let relations = [
        WeightedRelation {
            name: "p",
            key_arity: 1,
            kind: RelationKind::Weighted,
            input: fact_cost.is_some(),
        },
        WeightedRelation {
            name: "q",
            key_arity: 1,
            kind: RelationKind::Weighted,
            input: false,
        },
    ];
    let values = [TypedValue::Other, TypedValue::Other];
    let tuple = [0u32];
    let costs = fact_cost.into_iter().collect::<Vec<_>>();
    let facts = [
        PreparedWeightedFacts {
            tuples: if fact_cost.is_some() { &tuple } else { &[] },
            costs: Some(costs.as_slice()),
        },
        PreparedWeightedFacts {
            tuples: &[],
            costs: Some(&[]),
        },
    ];
    let source = PreparedWeightedSource {
        domain: 2,
        values: &values,
        relations: &relations,
        rules,
        facts: &facts,
    };
    let mut result = weighted::WeightedResult {
        relation_counts: vec![1, 0],
        tuples: vec![0],
        costs: vec![fact_cost.unwrap_or(0)],
    };
    if !values_for_result.is_empty() {
        result.relation_counts[1] = values_for_result.len() as u32;
        for &(key, cost) in values_for_result {
            result.tuples.push(key);
            result.costs.push(cost);
        }
    }
    check_bundle(&source, result)
}

fn field_bundle(value: TypedValue, result_cost: u32) -> CheckedBundle {
    let relations = [
        WeightedRelation {
            name: "p",
            key_arity: 1,
            kind: RelationKind::Weighted,
            input: true,
        },
        WeightedRelation {
            name: "edge",
            key_arity: 2,
            kind: RelationKind::Structural,
            input: true,
        },
        WeightedRelation {
            name: "q",
            key_arity: 1,
            kind: RelationKind::Weighted,
            input: false,
        },
    ];
    let values = [TypedValue::Other, value];
    let p_tuple = [0u32];
    let edge_tuple = [0u32, 1];
    let p_cost = [3u32];
    let facts = [
        PreparedWeightedFacts {
            tuples: &p_tuple,
            costs: Some(&p_cost),
        },
        PreparedWeightedFacts {
            tuples: &edge_tuple,
            costs: None,
        },
        PreparedWeightedFacts {
            tuples: &[],
            costs: Some(&[]),
        },
    ];
    let p_slots = [Slot::Variable(0)];
    let edge_slots = [Slot::Variable(0), Slot::Variable(1)];
    let q_slots = [Slot::Variable(0)];
    let body = [
        Atom {
            relation: 0,
            slots: &p_slots,
        },
        Atom {
            relation: 1,
            slots: &edge_slots,
        },
    ];
    let rule = [Rule {
        head: Atom {
            relation: 2,
            slots: &q_slots,
        },
        body: &body,
        variables: 2,
        addends: &[Addend::BodyField {
            body_atom: 1,
            column: 1,
        }],
    }];
    let source = PreparedWeightedSource {
        domain: 2,
        values: &values,
        relations: &relations,
        rules: &rule,
        facts: &facts,
    };
    let result = weighted::WeightedResult {
        relation_counts: vec![1, 0, 1],
        tuples: vec![0, 0],
        costs: vec![3, result_cost],
    };
    check_bundle(&source, result)
}

#[test]
fn accepts_rooted_claim_and_rejects_false_cheap_claim() {
    let (s, r, e, _) = bundle(Some(3), &[RULE_P_TO_Q_2], &[(0, 5)]);
    assert!(verify(&s, &r, &e).is_ok());
    let (s, r, e, _) = bundle(Some(3), &[RULE_P_TO_Q_2], &[(0, 4)]);
    assert_eq!(verify(&s, &r, &e), Err(CheckError::Unsupported));
}

#[test]
fn rejects_unsupported_zero_cycle_and_omitted_cheaper_rule() {
    let (s, r, e, _) = bundle(None, &[RULE_P_TO_Q_0, RULE_Q_TO_P_0], &[(0, 0)]);
    assert_eq!(verify(&s, &r, &e), Err(CheckError::Unsupported));
    let (s, r, e, _) = bundle(Some(3), &[RULE_P_TO_Q_2, RULE_P_TO_Q_1], &[(0, 5)]);
    assert_eq!(verify(&s, &r, &e), Err(CheckError::NotClosed));
}

#[test]
fn rejects_source_and_result_digest_flips() {
    let (s, r, mut e, _) = bundle(Some(3), &[RULE_P_TO_Q_2], &[(0, 5)]);
    e[40] ^= 1;
    assert_eq!(verify(&s, &r, &e), Err(CheckError::Binding));
    let (s, mut r, e, _) = bundle(Some(3), &[RULE_P_TO_Q_2], &[(0, 5)]);
    let last = r.len() - 1;
    r[last] ^= 1;
    assert_eq!(verify(&s, &r, &e), Err(CheckError::Binding));
}

#[test]
fn refuses_overflowing_candidate_even_when_head_is_absent() {
    let (s, r, e, _) = bundle(Some(u32::MAX - 1), &[RULE_P_TO_Q_1], &[]);
    assert_eq!(verify(&s, &r, &e), Err(CheckError::Overflow));
}

#[test]
fn recomputes_typed_body_field_offsets_strictly() {
    let (s, r, e, _) = field_bundle(TypedValue::Integer(2), 5);
    assert!(verify(&s, &r, &e).is_ok());
    for value in [
        TypedValue::Other,
        TypedValue::Integer(-1),
        TypedValue::Integer(i64::from(u32::MAX)),
    ] {
        let (s, r, e, _) = field_bundle(value, 5);
        assert_eq!(
            verify(&s, &r, &e),
            Err(CheckError::Contract(ContractError::Source))
        );
    }
}

#[test]
fn seeds_rules_with_only_frozen_structural_inputs() {
    let relations = [
        WeightedRelation {
            name: "edge",
            key_arity: 2,
            kind: RelationKind::Structural,
            input: true,
        },
        WeightedRelation {
            name: "label",
            key_arity: 1,
            kind: RelationKind::Weighted,
            input: false,
        },
    ];
    let values = [TypedValue::Other, TypedValue::Integer(2)];
    let edge_tuple = [0u32, 1];
    let facts = [
        PreparedWeightedFacts {
            tuples: &edge_tuple,
            costs: None,
        },
        PreparedWeightedFacts {
            tuples: &[],
            costs: Some(&[]),
        },
    ];
    let edge_slots = [Slot::Variable(0), Slot::Variable(1)];
    let label_slot = [Slot::Variable(1)];
    let body = [Atom {
        relation: 0,
        slots: &edge_slots,
    }];
    let rules = [Rule {
        head: Atom {
            relation: 1,
            slots: &label_slot,
        },
        body: &body,
        variables: 2,
        addends: &[Addend::BodyField {
            body_atom: 0,
            column: 1,
        }],
    }];
    let source = PreparedWeightedSource {
        domain: 2,
        values: &values,
        relations: &relations,
        rules: &rules,
        facts: &facts,
    };
    let source_bytes = encode_weighted_prepared(&source).unwrap();
    let admitted = weighted::decode_weighted_prepared(&source_bytes).unwrap();
    let result = weighted::WeightedResult {
        relation_counts: vec![0, 1],
        tuples: vec![1],
        costs: vec![2],
    };
    let result_bytes = encode_weighted_result_for_source(&result, &admitted).unwrap();
    let envelope = encode_weighted_envelope(WeightedEnvelope {
        source_id: weighted::weighted_identity(&source_bytes),
        result_id: weighted::weighted_result_identity(&result_bytes),
    });
    assert!(verify(&source_bytes, &result_bytes, &envelope).is_ok());
}

#[test]
fn supports_long_recursive_edge_chain_with_indexed_events() {
    let edges = 8_000u32;
    let domain = edges + 1;
    let weight_id = edges;
    let mut values = vec![TypedValue::Other; domain as usize];
    values[weight_id as usize] = TypedValue::Integer(1);
    let relations = [
        WeightedRelation {
            name: "dist",
            key_arity: 1,
            kind: RelationKind::Weighted,
            input: false,
        },
        WeightedRelation {
            name: "edge",
            key_arity: 3,
            kind: RelationKind::Structural,
            input: true,
        },
    ];
    let mut edge_tuples = Vec::with_capacity(edges as usize * 3);
    for from in 0..edges {
        edge_tuples.extend([from, from + 1, weight_id]);
    }
    let root_tuple = [0u32];
    let root_cost = [0u32];
    let facts = [
        PreparedWeightedFacts {
            tuples: &root_tuple,
            costs: Some(&root_cost),
        },
        PreparedWeightedFacts {
            tuples: &edge_tuples,
            costs: None,
        },
    ];
    let from = [Slot::Variable(0)];
    let edge = [
        Slot::Variable(0),
        Slot::Variable(1),
        Slot::Constant(weight_id),
    ];
    let head = [Slot::Variable(1)];
    let body = [
        Atom {
            relation: 0,
            slots: &from,
        },
        Atom {
            relation: 1,
            slots: &edge,
        },
    ];
    let rules = [Rule {
        head: Atom {
            relation: 0,
            slots: &head,
        },
        body: &body,
        variables: 2,
        addends: &[Addend::BodyField {
            body_atom: 1,
            column: 2,
        }],
    }];
    let source = PreparedWeightedSource {
        domain,
        values: &values,
        relations: &relations,
        rules: &rules,
        facts: &facts,
    };
    let source_bytes = encode_weighted_prepared(&source).unwrap();
    let admitted = weighted::decode_weighted_prepared(&source_bytes).unwrap();
    let mut result = weighted::WeightedResult {
        relation_counts: vec![edges + 1, 0],
        tuples: Vec::with_capacity(edges as usize + 1),
        costs: Vec::with_capacity(edges as usize + 1),
    };
    for row in 0..=edges {
        result.tuples.push(row);
        result.costs.push(row);
    }
    let result_bytes = encode_weighted_result_for_source(&result, &admitted).unwrap();
    let envelope = encode_weighted_envelope(WeightedEnvelope {
        source_id: weighted::weighted_identity(&source_bytes),
        result_id: weighted::weighted_result_identity(&result_bytes),
    });
    assert!(verify(&source_bytes, &result_bytes, &envelope).is_ok());
}

#[test]
fn repeated_support_and_closure_scans_allocate_nothing() {
    let (source_bytes, result_bytes, _, _) = bundle(Some(3), &[RULE_P_TO_Q_2], &[(0, 5)]);
    let source = weighted::decode_weighted_prepared(&source_bytes).unwrap();
    let result = weighted::decode_weighted_result_for_source(&result_bytes, &source).unwrap();
    let mut claim = Claim::new(&source, &result).unwrap();
    claim.marked[claim.row_offsets[0]] = true;
    let indexes = JoinIndexes::build(&source, &claim).unwrap();
    let mut work = 0u64;
    let rule = &source.rules[0];
    let (_, allocations) = ergodis_test_alloc::counted(|| {
        for _ in 0..32 {
            enumerate_matches(
                &source,
                &claim,
                &indexes,
                rule,
                ScanSpec {
                    rule_index: 0,
                    config: 0,
                    fixed_row: None,
                    supported: true,
                },
                &mut work,
                |tuples, costs| {
                    std::hint::black_box(candidate(&source, rule, tuples, costs)?);
                    Ok(())
                },
            )
            .unwrap();
            enumerate_matches(
                &source,
                &claim,
                &indexes,
                rule,
                ScanSpec {
                    rule_index: 0,
                    config: 0,
                    fixed_row: None,
                    supported: false,
                },
                &mut work,
                |tuples, costs| {
                    std::hint::black_box(candidate(&source, rule, tuples, costs)?);
                    Ok(())
                },
            )
            .unwrap();
        }
    });
    assert_eq!(allocations, 0);
}

#[test]
fn checked_outcome_binds_and_owns_its_result() {
    let (mut source_bytes, mut result_bytes, envelope, checked) =
        bundle(Some(3), &[RULE_P_TO_Q_2], &[(0, 5)]);
    let checked = checked.unwrap();
    let record = verify(&source_bytes, &result_bytes, &envelope).unwrap();
    assert_eq!(checked.record(), &record);
    assert_eq!(record.source_id, weighted::weighted_identity(&source_bytes));
    assert_eq!(
        record.result_id,
        weighted::weighted_result_identity(&result_bytes)
    );
    assert_eq!(record.checker_id, crate::implementation_identity());
    let expected = checked.result().clone();
    source_bytes.fill(0);
    result_bytes.fill(0);
    assert_eq!(checked.result(), &expected);
    assert_eq!(checked.record(), &record);
}

#[test]
fn detached_envelope_refusal_precedes_unsupported_claim() {
    let (source_bytes, result_bytes, _, checked) =
        bundle(None, &[RULE_P_TO_Q_0, RULE_Q_TO_P_0], &[(0, 0)]);
    assert_eq!(checked, Err(CheckError::Unsupported));
    assert_eq!(
        verify(&source_bytes, &result_bytes, &[]),
        Err(CheckError::Contract(ContractError::Encoding))
    );
}
