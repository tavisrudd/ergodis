use ergodis::scheduler::{SchedulerError, WeightedRepairProblem};

/// Constructor and forced-dense admission must agree on native and WASM.
pub fn run() -> u32 {
    for capacities in [vec![u32::MAX], vec![65_535, 65_535]] {
        let families = vec![vec![capacities.clone()]];
        let materialized = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let iterators = WeightedRepairProblem::from_family_iterators(
            &capacities,
            families.iter().map(|family| family.iter()),
        )
        .unwrap();
        assert_eq!(materialized.materialize_families(), families);
        assert_eq!(iterators.materialize_families(), families);
        for problem in [&materialized, &iterators] {
            assert!(matches!(
                problem.solve_dense_lattice_unpacked(),
                Err(SchedulerError::TooLarge)
            ));
            assert!(matches!(
                problem.solve_dense_lattice_wide(),
                Err(SchedulerError::TooLarge)
            ));
        }
    }
    1
}
