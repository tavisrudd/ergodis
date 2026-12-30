use super::tests::{brute_force_repairs, split_mix};
use super::*;

/// `jobs` jobs that each need one unit of one of `people` resources of
/// capacity one, so the optimum is the smaller of the two numbers.
pub(super) fn one_slot_jobs(people: usize, jobs: usize) -> (Vec<u32>, Vec<Vec<Vec<u32>>>) {
    let options = (0..people)
        .map(|person| {
            (0..people)
                .map(|resource| u32::from(resource == person))
                .collect()
        })
        .collect::<Vec<_>>();
    (vec![1; people], vec![options; jobs])
}

/// Every adaptive solve of the problem, with the count bound off, on, and on
/// as the commands turn it on.
pub(super) fn adaptive_counts(problem: &WeightedRepairProblem) -> Vec<usize> {
    let bounded = problem.clone().with_count_bound();
    let adaptive = problem.clone().with_adaptive_count_bound();
    let mut counts = Vec::new();
    for problem in [problem, &bounded, &adaptive] {
        let answers = [
            problem.solve_adaptive(),
            #[cfg(feature = "parallel")]
            problem.solve_adaptive_parallel(),
        ];
        for answer in answers {
            let answer = answer.unwrap();
            for (&total, &capacity) in answer.total_loads.iter().zip(&problem.capacities) {
                assert!(total <= u64::from(capacity));
            }
            problem.replay_count_bounds(&answer).unwrap();
            counts.push(answer.repaired_count());
        }
    }
    counts
}

#[test]
fn a_graded_problem_too_wide_for_the_dense_kernels_is_searched() {
    // Two bits for each person pass 64 bits from 33 people on, and 2^33 loads
    // are more than the general dense kernel addresses.
    let (capacities, families) = one_slot_jobs(33, 3);
    let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
    assert!(problem.graded_shell.is_some());
    assert_eq!(
        problem.recommended_backend(),
        WeightedSchedulerBackend::SparsePareto
    );
    assert!(adaptive_counts(&problem).iter().all(|&count| count == 3));
}

#[test]
fn the_graded_shell_does_not_need_an_addressable_capacity_box() {
    // The box has 10^4 * 2^32 loads. The third job of each half fits beside
    // neither of the other two, so four is the most. Fractions of jobs reach
    // 5.6, so the count bound does not close and the shell kernel answers.
    let capacities = [9, 9, 9, 9, u32::MAX];
    let families = [
        [5, 0, 0, 0, 5],
        [0, 5, 0, 0, 5],
        [5, 5, 0, 0, 0],
        [0, 0, 5, 0, 5],
        [0, 0, 0, 5, 5],
        [0, 0, 5, 5, 0],
    ]
    .map(|loads| vec![loads.to_vec()]);
    let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
    assert_eq!(problem.dense_route(), Some(DenseRoute::Shell));
    assert_eq!(
        problem.recommended_backend(),
        WeightedSchedulerBackend::DenseLattice
    );
    assert!(adaptive_counts(&problem).iter().all(|&count| count == 4));
}

/// A graded problem of `jobs` jobs on `capacities`: every option loads `unit`
/// in all, split between two resources.
fn graded_families(
    state: &mut u64,
    capacities: &[u32],
    jobs: usize,
    options: usize,
    unit: u32,
) -> Vec<Vec<Vec<u32>>> {
    // A resource of no capacity fits no load, so it is never loaded.
    let usable = capacities.iter().filter(|&&capacity| capacity != 0).count() as u64;
    let mut below = |limit: u64| split_mix(state) % limit;
    (0..jobs)
        .map(|_| {
            (0..options)
                .map(|_| {
                    let mut loads = vec![0; capacities.len()];
                    let part = below(u64::from(unit) + 1) as u32;
                    loads[below(usable) as usize] += part;
                    loads[below(usable) as usize] += unit - part;
                    loads
                })
                .collect()
        })
        .collect()
}

#[test]
fn graded_problems_at_the_backend_boundaries_match_brute_force() {
    // (capacities, jobs, options, total load of an option). In order: 64 bits
    // passed by many small resources; 64 bits passed by few large ones;
    // capacity products on both sides of 2^24, with enough plans for a dense
    // kernel; products on both sides of 2^32; and a small product with and
    // without resources of no capacity that pass 64 bits.
    let full = |width, zeros| [vec![1; width], vec![0; zeros]].concat();
    let shapes: [(Vec<u32>, usize, usize, u32); 16] = [
        (vec![1; 31], 3, 5, 2),
        (vec![1; 32], 3, 5, 2),
        (vec![1; 33], 3, 5, 2),
        (vec![2; 21], 3, 5, 3),
        (vec![2; 22], 3, 5, 3),
        (vec![u32::MAX, (1 << 30) - 1, 0], 3, 4, 900),
        (vec![u32::MAX, (1 << 30) - 1], 3, 4, 900),
        (vec![u32::MAX, 1 << 30], 3, 4, 900),
        (vec![255, 255, 255], 4, 9, 250),
        (vec![255, 255, 256], 4, 9, 250),
        (full(8, 0), 4, 4, 2),
        (full(8, 50), 4, 4, 2),
        (vec![65_535, 65_534], 4, 3, 50_000),
        (vec![65_535, 65_535], 4, 3, 50_000),
        (vec![65_535, 65_536], 4, 3, 50_000),
        (vec![3, 3, u32::MAX], 4, 3, 2),
    ];
    let mut routes = Vec::new();
    for (shape, (capacities, jobs, options, unit)) in shapes.into_iter().enumerate() {
        for seed in 0..3 {
            let mut state = (shape as u64) << 8 | seed;
            let families = graded_families(&mut state, &capacities, jobs, options, unit);
            let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
            let expected = brute_force_repairs(&capacities, &families);
            for count in adaptive_counts(&problem) {
                assert_eq!(count, expected, "{capacities:?} {families:?}");
            }
            routes.push(
                (problem.recommended_backend() == WeightedSchedulerBackend::DenseLattice)
                    .then(|| problem.dense_route().unwrap()),
            );
        }
    }
    for route in [
        None,
        Some(DenseRoute::Narrow),
        Some(DenseRoute::Shell),
        Some(DenseRoute::Wide),
    ] {
        assert!(routes.contains(&route), "{route:?}");
    }
}
