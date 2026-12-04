use ergodis_contract::weighted::{
    admit_weighted_prepared, PreparedWeightedFacts, PreparedWeightedSource, RelationKind,
    TypedValue, WeightedRelation,
};
use ergodis_rules::WeightedPlan;

#[test]
fn mutated_admitted_geometry_cannot_reuse_a_narrow_workspace() {
    let relations = [WeightedRelation {
        name: "rows",
        key_arity: 1,
        kind: RelationKind::Weighted,
        input: true,
    }];
    let values = [TypedValue::Other; 4];
    let tuples = [0, 1, 2, 3];
    let costs = [1, 2, 3, 4];
    let facts = [PreparedWeightedFacts {
        tuples: &tuples,
        costs: Some(&costs),
    }];
    let source = admit_weighted_prepared(&PreparedWeightedSource {
        domain: 4,
        values: &values,
        relations: &relations,
        rules: &[],
        facts: &facts,
    })
    .unwrap();
    let original = WeightedPlan::new(source.clone(), 4, 100).unwrap();
    let mut workspace = original.workspace().unwrap();
    let mut changed = source;
    changed.relations[0].key_arity = 2;
    changed.tuples[0] = vec![0, 0, 1, 1, 2, 2, 3, 3];
    let attempt =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            match WeightedPlan::new(changed, 4, 100) {
                Err(_) => true,
                Ok(plan) => plan.evaluate(&mut workspace).is_err(),
            }
        }));
    assert!(
        attempt.is_ok(),
        "changed geometry must not panic through a stale workspace binding"
    );
    assert!(
        attempt.unwrap(),
        "constructor or workspace check must reject changed geometry"
    );
}
