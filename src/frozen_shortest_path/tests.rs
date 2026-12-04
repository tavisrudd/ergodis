use super::*;
use crate::observational::{compile_layered_frozen_dag_audited, LayeredGeneratorSpec};

fn tiny_fixture() -> (
    crate::observational::FrozenObservation,
    Box<[u64]>,
    Box<[u64]>,
    u32,
) {
    let generators = [
        LayeredGeneratorSpec {
            source_sort: 0,
            target_sort: 1,
        },
        LayeredGeneratorSpec {
            source_sort: 0,
            target_sort: 1,
        },
        LayeredGeneratorSpec {
            source_sort: 1,
            target_sort: 2,
        },
    ];
    let mut audit = Vec::new();
    let (frozen, _) = compile_layered_frozen_dag_audited(
        &[2, 2, 1],
        &generators,
        &[0, 1, 2],
        |sort, state| sort * 2 + state,
        |generator, state| match generator {
            0 => state,
            1 => 1 - state,
            2 => 0,
            _ => unreachable!(),
        },
        &mut audit,
    )
    .unwrap();
    let pareto = FrozenParetoPlan::new(&frozen).unwrap();
    let mut transition_costs = vec![ABSENT_SHORTEST_PATH_COST; pareto.transition_front_count()];
    for state in 0..2_u32 {
        let class = frozen.entry_class(0, state).unwrap();
        transition_costs[pareto.transition_front_index(class, 0).unwrap()] = 4 - state as u64;
        transition_costs[pareto.transition_front_index(class, 1).unwrap()] = 1 + state as u64;
    }
    for state in 0..2_u32 {
        let class = frozen.entry_class(1, state).unwrap();
        transition_costs[pareto.transition_front_index(class, 2).unwrap()] = 2 + state as u64;
    }
    let output_count = (0..frozen.storage().classes as u32)
        .map(|class| frozen.output(class).unwrap())
        .max()
        .unwrap() as usize
        + 1;
    let mut output_costs = vec![ABSENT_SHORTEST_PATH_COST; output_count];
    output_costs[frozen.output(frozen.entry_class(2, 0).unwrap()).unwrap() as usize] = 3;
    let entry = frozen.entry_class(0, 0).unwrap();
    (
        frozen,
        output_costs.into_boxed_slice(),
        transition_costs.into_boxed_slice(),
        entry,
    )
}

#[test]
fn forward_shortest_path_preserves_class_local_costs_and_replay() {
    let (frozen, outputs, transitions, entry) = tiny_fixture();
    let pareto = FrozenParetoPlan::new(&frozen).unwrap();
    let plan = FrozenShortestPathPlan::new(&pareto).unwrap();
    let objective = plan.validate_objective(&outputs, &transitions).unwrap();
    let mut workspace = FrozenShortestPathWorkspace::new(plan.class_count()).unwrap();
    let result = plan
        .solve_validated(entry, &objective, &mut workspace)
        .unwrap();
    assert_eq!(result.cost, 7);
    assert_eq!(&*result.generators, &[1, 2]);
    assert_eq!(result.metrics.settled_classes, 4);
    plan.verify_result(entry, &objective, &result).unwrap();
}

#[test]
fn forward_shortest_path_hot_loop_allocates_nothing() {
    let (frozen, outputs, transitions, entry) = tiny_fixture();
    let pareto = FrozenParetoPlan::new(&frozen).unwrap();
    let plan = FrozenShortestPathPlan::new(&pareto).unwrap();
    let objective = plan.validate_objective(&outputs, &transitions).unwrap();
    let mut workspace = FrozenShortestPathWorkspace::new(plan.class_count()).unwrap();
    let expected = plan
        .solve_validated(entry, &objective, &mut workspace)
        .unwrap();
    let (answer, events) = ergodis_test_alloc::measure_allocations(|| {
        plan.solve_validated(entry, &objective, &mut workspace)
            .unwrap()
    });
    assert_eq!(answer, expected);
    assert_eq!(events, Default::default());
}

#[test]
fn forward_shortest_path_rejects_bad_tables_and_unreachable_entries() {
    let (frozen, outputs, transitions, entry) = tiny_fixture();
    let pareto = FrozenParetoPlan::new(&frozen).unwrap();
    let plan = FrozenShortestPathPlan::new(&pareto).unwrap();
    assert!(matches!(
        plan.validate_objective(&outputs, &transitions[..transitions.len() - 1]),
        Err(FrozenShortestPathError::TransitionCostCount)
    ));
    assert!(matches!(
        plan.validate_objective(&[], &transitions),
        Err(FrozenShortestPathError::OutputCostCount)
    ));
    let no_outputs = vec![ABSENT_SHORTEST_PATH_COST; outputs.len()];
    let objective = plan.validate_objective(&no_outputs, &transitions).unwrap();
    let mut workspace = FrozenShortestPathWorkspace::new(plan.class_count()).unwrap();
    assert_eq!(
        plan.solve_validated(entry, &objective, &mut workspace),
        Err(FrozenShortestPathError::Unreachable)
    );
}
