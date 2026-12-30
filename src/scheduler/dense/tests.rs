use super::super::tests::{generic_load_instance, split_mix};
use super::super::*;
use super::*;

#[test]
fn dense_transitions_allocate_nothing() {
    for seed in 0..3 {
        let problem = &generic_load_instance(seed, 2, 14, 3, 9, 40);
        let expected = problem.solve().unwrap().repaired_count();
        for solve in [
            WeightedRepairProblem::solve_dense::<false, false>,
            WeightedRepairProblem::solve_dense::<true, false>,
            WeightedRepairProblem::solve_dense::<true, true>,
        ] {
            let governor = &mut Governor::new(ScheduleLimits::UNLIMITED);
            let (answer, events) =
                ergodis_test_alloc::measure_allocations(|| solve(problem, false, governor));
            assert_eq!(answer.unwrap().repaired_count(), expected);
            assert_eq!(events, Default::default());
        }
    }
}

#[cfg(feature = "parallel")]
#[test]
fn threads_give_the_answer_and_the_pruning_of_one() {
    // Nine jobs of up to three options, each with a unit of one or two of 16 resources
    // that have one unit.
    let mut state = 12;
    let mut resource = || (split_mix(&mut state) % 16) as usize;
    let mut option = || {
        let mut loads = vec![0; 16];
        loads[resource()] = 1;
        loads[resource()] = 1;
        loads
    };
    let mut families: Vec<Vec<Vec<u32>>> =
        (0..9).map(|_| (0..3).map(|_| option()).collect()).collect();
    // The next two can take the first two resources, or those and two more. Only the
    // first places of the table, which one thread gets, show that this is worse. The
    // last job counts the states that are left.
    let load = |resources: &[usize]| (0..16).map(|r| u32::from(resources.contains(&r))).collect();
    families.push(vec![load(&[0]), load(&[1, 2])]);
    families.push(vec![load(&[1]), load(&[0, 14])]);
    families.push(vec![load(&[0])]);
    let problem = WeightedRepairProblem::from_families(&[1; 16], &families).unwrap();
    assert_eq!(problem.dense_route(), Some(DenseRoute::General));
    let solve = |parallel| {
        let governor = &mut Governor::new(ScheduleLimits::UNLIMITED);
        let solve = WeightedRepairProblem::solve_dense::<true, false>;
        solve(&problem, parallel, governor).unwrap()
    };
    let one = solve(false);
    // These come from a model of the search with a set of loads as a number, written
    // apart from this program.
    assert_eq!(one.repaired_count(), 8);
    assert_eq!(one.transitions_examined, 30_469);
    assert_eq!(one.peak_pareto_states, 4_524);
    // The table and the largest layer are both large enough to be divided.
    assert!(problem.dense_state_space().unwrap() >= PARALLEL_PARETO_WORK);
    assert!(one.peak_pareto_states as usize * 16 >= PARALLEL_PARETO_WORK);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(3);
    let many = pool.build().unwrap().install(|| solve(true));
    assert_eq!(many, one);
    assert_eq!(many.pruning_work, one.pruning_work);
}

#[test]
fn the_table_pass_raises_each_place_to_the_most_below_it() {
    let mut state = 7;
    for extents in [
        &[6][..],
        &[1, 5],
        &[4, 1, 3],
        &[2, 3, 4],
        &[3, 2, 1, 2],
        &[5, 7],
    ] {
        let places: usize = extents.iter().product();
        for _ in 0..20 {
            let values: Vec<u32> = (0..places)
                .map(|_| (split_mix(&mut state) % 9) as u32)
                .collect();
            let digits = |mut place: usize| -> Vec<usize> {
                let digit = |&extent: &usize| {
                    let digit = place % extent;
                    place /= extent;
                    digit
                };
                extents.iter().map(digit).collect()
            };
            // The most of all places with no more in any coordinate.
            let expected: Vec<u32> = (0..places)
                .map(|place| {
                    let limit = digits(place);
                    let below = |other: &usize| {
                        let mut pairs = digits(*other).into_iter().zip(&limit);
                        pairs.all(|(digit, &limit)| digit <= limit)
                    };
                    let below = (0..places).filter(below).map(|other| values[other]);
                    below.max().unwrap()
                })
                .collect();
            let mut found = values;
            let mut stride = 1;
            for &extent in extents {
                for block in found.chunks_mut(stride * extent) {
                    prefix_maximum(block, stride);
                }
                stride *= extent;
            }
            assert_eq!(found, expected, "{extents:?}");
        }
    }
}
