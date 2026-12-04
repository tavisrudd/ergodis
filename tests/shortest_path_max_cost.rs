use ergodis::frozen_shortest_path::{
    FrozenShortestPathError, FrozenShortestPathPlan, FrozenShortestPathWorkspace,
};
use ergodis::observational::{compile_layered_frozen_dag_audited, LayeredGeneratorSpec};
use ergodis::ordered_resource::FrozenParetoPlan;

#[test]
fn finite_path_cost_equal_to_sentinel_is_refused_as_overflow() {
    let mut audit = Vec::new();
    let (frozen, _) = compile_layered_frozen_dag_audited(
        &[1, 1],
        &[LayeredGeneratorSpec {
            source_sort: 0,
            target_sort: 1,
        }],
        &[0, 1],
        |sort, _| sort,
        |_, _| 0,
        &mut audit,
    )
    .unwrap();
    let pareto = FrozenParetoPlan::new(&frozen).unwrap();
    let plan = FrozenShortestPathPlan::new(&pareto).unwrap();
    let mut workspace = FrozenShortestPathWorkspace::new(plan.class_count()).unwrap();
    let entry = frozen.entry_class(0, 0).unwrap();
    let outputs = [u64::MAX, 1];
    let transitions = [u64::MAX - 1];
    assert_eq!(
        plan.solve(entry, &outputs, &transitions, &mut workspace),
        Err(FrozenShortestPathError::Overflow)
    );

    // Reuse the workspace across a finite boundary, overflow, and an ordinary query.
    for (edge, terminal, expected) in [
        (u64::MAX - 2, 1, Ok(u64::MAX - 1)),
        (u64::MAX - 1, 0, Ok(u64::MAX - 1)),
        (0, u64::MAX - 1, Ok(u64::MAX - 1)),
        (0, 0, Ok(0)),
        (u64::MAX - 1, 2, Err(FrozenShortestPathError::Overflow)),
        (5, 7, Ok(12)),
    ] {
        let answer = plan.solve(entry, &[u64::MAX, terminal], &[edge], &mut workspace);
        if let Ok(ref result) = answer {
            let outputs = [u64::MAX, terminal];
            let transitions = [edge];
            let objective = plan.validate_objective(&outputs, &transitions).unwrap();
            plan.verify_result(entry, &objective, result).unwrap();
        }
        assert_eq!(answer.map(|answer| answer.cost), expected);
    }
    assert_eq!(
        plan.solve(entry, &[u64::MAX, u64::MAX], &[1], &mut workspace),
        Err(FrozenShortestPathError::Unreachable)
    );
    let tied = plan.solve(entry, &[5, 3], &[2], &mut workspace).unwrap();
    assert_eq!(tied.cost, 5);
    assert_eq!(tied.terminal_class, entry);
    assert!(tied.generators.is_empty());
    let maximum_tied = plan
        .solve(entry, &[u64::MAX - 1, u64::MAX - 3], &[2], &mut workspace)
        .unwrap();
    assert_eq!(maximum_tied.cost, u64::MAX - 1);
    assert_eq!(maximum_tied.terminal_class, entry);
    assert!(maximum_tied.generators.is_empty());
}
