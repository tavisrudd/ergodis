use ergodis_contract::rule_contract::Error;
use ergodis_contract::weighted::{
    self, AdmittedWeighted, PreparedWeightedFacts, PreparedWeightedSource, RelationKind,
    TypedValue, WeightedRelation,
};

fn admitted_rows() -> AdmittedWeighted {
    let relations = [WeightedRelation {
        name: "rows",
        key_arity: 1,
        kind: RelationKind::Weighted,
        input: true,
    }];
    let facts = [PreparedWeightedFacts {
        tuples: &[],
        costs: Some(&[]),
    }];
    weighted::admit_weighted_prepared(&PreparedWeightedSource {
        domain: 1,
        values: &[TypedValue::Other],
        relations: &relations,
        rules: &[],
        facts: &facts,
    })
    .unwrap()
}

#[test]
fn mutated_admitted_arity_is_refused_without_panicking() {
    let mut admitted = admitted_rows();
    admitted.relations[0].key_arity = 0;
    let result = std::panic::catch_unwind(|| weighted::encode_weighted_admitted(&admitted));
    assert!(
        result.is_ok(),
        "mutated admitted metadata must be refused, not panic"
    );
    assert_eq!(result.unwrap(), Err(Error::Source));
}

#[test]
fn mutated_admitted_shapes_are_refused_before_encoding() {
    let mutations: &[fn(&mut AdmittedWeighted)] = &[
        |a| a.relations.clear(),
        |a| a.tuples.clear(),
        |a| a.costs.clear(),
        |a| a.relations.push(a.relations[0].clone()),
        |a| a.tuples.push(Vec::new()),
        |a| a.costs.push(Some(Vec::new())),
        |a| {
            a.relations[0].key_arity = 2;
            a.tuples[0].push(0);
        },
        |a| a.tuples[0].push(0),
        |a| a.costs[0].as_mut().unwrap().push(7),
        |a| a.costs[0] = None,
        |a| a.relations[0].kind = RelationKind::Structural,
    ];
    for (index, mutate) in mutations.iter().enumerate() {
        let mut admitted = admitted_rows();
        mutate(&mut admitted);
        let result = std::panic::catch_unwind(|| weighted::encode_weighted_admitted(&admitted));
        assert!(result.is_ok(), "mutation {index} must not panic");
        assert_eq!(result.unwrap(), Err(Error::Source), "mutation {index}");
    }
}
