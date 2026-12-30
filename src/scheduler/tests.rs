use super::reference_tests::reference;
use super::*;
use proptest::prelude::*;

#[test]
fn weighted_loads_distinguish_supports() {
    let problem = WeightedRepairProblem::from_families(
        &[2, 1],
        &[
            vec![vec![2, 0], vec![1, 1]],
            vec![vec![1, 0]],
            vec![vec![0, 1]],
        ],
    )
    .unwrap();
    let answer = problem.solve().unwrap();
    assert_eq!(answer.repaired_count(), 2);
    assert!(answer.total_loads.iter().zip([2, 1]).all(|(x, y)| *x <= y));
}

#[test]
fn iterator_constructor_streams_to_the_canonical_antichain() {
    let families = [
        [[2, 2], [1, 2], [1, 1], [0, 2], [0, 2], [3, 0]],
        [[2, 0], [1, 1], [0, 2], [2, 0], [2, 2], [3, 3]],
    ];
    let problem = WeightedRepairProblem::from_family_iterators(
        &[2, 2],
        families.into_iter().map(IntoIterator::into_iter),
    )
    .unwrap();
    assert_eq!(problem.families.len(), 2);
    assert_eq!(problem.families[0].option_len, 2);
    assert_eq!(problem.families[1].option_len, 3);
    let problem_ref = &problem;
    let stored = (0..problem.option_count)
        .flat_map(|option| {
            (0..2).map(move |coordinate| problem_ref.option_load_coordinate(option, coordinate))
        })
        .collect::<Vec<_>>();
    assert_eq!(stored, [0, 2, 1, 1, 0, 2, 1, 1, 2, 0]);
    assert_eq!(problem.solve_adaptive().unwrap().repaired_count(), 2);
}

#[test]
fn unit_scheduler_returns_cut() {
    let answer =
        maximum_parallel_repairs(&[vec![vec![0]], vec![vec![0]], vec![vec![1]]], &[1, 1]).unwrap();
    assert_eq!(answer.assignment.len(), 2);
    assert_eq!(answer.capacity_cut.repair_upper_bound, 2);
}

#[test]
fn uniform_positive_load_mass_certifies_antichain_frontier() {
    let problem = WeightedRepairProblem::from_families(
        &[2, 2],
        &[vec![vec![1, 0], vec![0, 1]], vec![vec![1, 0], vec![0, 1]]],
    )
    .unwrap();
    assert_eq!(problem.positive_grading().unwrap().option_mass, 1);
    assert_eq!(problem.solve_adaptive().unwrap().repaired_count(), 2);
}

#[test]
fn caller_supplied_positive_grading_certifies_nonuniform_loads() {
    let families = [
        vec![vec![2, 0], vec![0, 1]],
        vec![vec![2, 0], vec![0, 1]],
        vec![vec![2, 0], vec![0, 1]],
    ];
    let ungraded = WeightedRepairProblem::from_families(&[4, 4], &families).unwrap();
    assert!(ungraded.positive_grading().is_none());
    let graded =
        WeightedRepairProblem::from_families_with_positive_grading(&[4, 4], &families, &[1, 2])
            .unwrap();
    assert_eq!(graded.positive_grading().unwrap().option_mass, 2);
    assert_eq!(
        graded.solve().unwrap().assignment,
        ungraded.solve().unwrap().assignment
    );
    assert_eq!(
        graded.solve_dense_lattice().unwrap().assignment,
        ungraded.solve().unwrap().assignment
    );
    assert!(matches!(
        WeightedRepairProblem::from_families_with_positive_grading(&[4, 4], &families, &[1, 1],),
        Err(SchedulerError::InvalidGrading)
    ));
    assert!(matches!(
        WeightedRepairProblem::from_families_with_positive_grading(&[4, 4], &families, &[1, 0]),
        Err(SchedulerError::InvalidGrading)
    ));
    assert!(matches!(
        WeightedRepairProblem::from_families_with_positive_grading(&[4, 4], &families, &[1]),
        Err(SchedulerError::InvalidGrading)
    ));
    assert!(matches!(
        WeightedRepairProblem::from_families_with_positive_grading(
            &[4, 4],
            &[vec![vec![0, 0]]],
            &[1, 2],
        ),
        Err(SchedulerError::InvalidGrading)
    ));
}

#[test]
fn graded_shell_layout_counts_bounded_compositions_exactly() {
    let families = [vec![vec![1, 0], vec![0, 1]], vec![vec![1, 0], vec![0, 1]]];
    let problem = WeightedRepairProblem::from_families(&[2, 2], &families).unwrap();
    let shell = problem.graded_shell.as_ref().unwrap();
    assert_eq!(shell.depth_offsets.as_ref(), &[0, 1, 3]);
    assert_eq!(shell.state_space, 6);
    assert_eq!(problem.graded_shell_state_space(), Some(6));
    assert_eq!(problem.dense_state_space(), Some(9));
    let mut workspace = WeightedRepairWorkspace::new();
    assert_eq!(
        problem
            .solve_graded_shell_with_workspace(&mut workspace)
            .unwrap(),
        problem.solve_dense_lattice().unwrap()
    );
}

#[test]
fn graded_shell_ranks_are_contiguous_and_injective() {
    let families = (0..3)
        .map(|_| vec![vec![1, 0], vec![0, 2]])
        .collect::<Vec<_>>();
    let problem =
        WeightedRepairProblem::from_families_with_positive_grading(&[2, 3], &families, &[2, 1])
            .unwrap();
    let shell = problem.graded_shell.as_ref().unwrap();
    let grading = problem.positive_grading.as_ref().unwrap();
    let shifts = [0, 3];
    let mut ranks = Vec::new();
    for repairs in 0..=problem.graded_repair_upper_bound().unwrap() {
        for first in 0..=2u64 {
            for second in 0..=3u64 {
                if 2 * first + second != repairs as u64 * grading.option_mass {
                    continue;
                }
                let packed = first | second << shifts[1];
                ranks.push(
                    shell
                        .rank_packed(packed, &shifts, &problem.capacities, grading, repairs)
                        .unwrap(),
                );
            }
        }
    }
    ranks.sort_unstable();
    assert_eq!(ranks, (0..shell.state_space).collect::<Vec<_>>());
}

#[test]
fn graded_shell_extends_dense_solver_beyond_full_box_limit() {
    let families = (0..4)
        .map(|_| vec![vec![1, 0], vec![0, 1]])
        .collect::<Vec<_>>();
    let problem = WeightedRepairProblem::from_families(&[4_096, 4_096], &families).unwrap();
    assert_eq!(problem.dense_state_space(), None);
    assert_eq!(problem.graded_shell.as_ref().unwrap().state_space, 15);
    assert_eq!(
        problem.recommended_backend(),
        WeightedSchedulerBackend::DenseLattice
    );
    assert_eq!(
        problem.solve_dense_lattice().unwrap(),
        problem.solve().unwrap()
    );
    assert_eq!(problem.solve_adaptive().unwrap(), problem.solve().unwrap());
}

#[test]
fn nonuniform_graded_shell_preserves_exact_witness() {
    let families = (0..5)
        .map(|_| vec![vec![2, 0], vec![0, 1]])
        .collect::<Vec<_>>();
    let problem = WeightedRepairProblem::from_families_with_positive_grading(
        &[4_096, 4_096],
        &families,
        &[1, 2],
    )
    .unwrap();
    assert_eq!(problem.dense_state_space(), None);
    assert_eq!(
        problem.solve_dense_lattice().unwrap(),
        problem.solve().unwrap()
    );
}

#[test]
fn graded_dense_witness_code_overflow_uses_exact_fallback() {
    let families = (0..70).map(|_| vec![vec![1]]).collect::<Vec<_>>();
    let problem = WeightedRepairProblem::from_families(&[70], &families).unwrap();
    let sparse = problem.solve().unwrap();
    let dense = problem.solve_dense_lattice().unwrap();
    assert_eq!(dense.assignment, sparse.assignment);
    assert_eq!(dense.total_loads, sparse.total_loads);
    assert_eq!(dense.repaired_count(), 70);
}

#[test]
fn graded_dense_repair_depth_overflow_uses_generic_kernel() {
    let families = (0..256).map(|_| vec![vec![1]]).collect::<Vec<_>>();
    let problem = WeightedRepairProblem::from_families(&[256], &families).unwrap();
    let sparse = problem.solve().unwrap();
    let dense = problem.solve_dense_lattice().unwrap();
    assert_eq!(dense.assignment, sparse.assignment);
    assert_eq!(dense.total_loads, sparse.total_loads);
    assert_eq!(dense.repaired_count(), 256);
}

#[test]
fn workspace_reuse_preserves_exact_results_across_problems() {
    let first = WeightedRepairProblem::from_families(
        &[3, 3],
        &[
            vec![vec![1, 0], vec![0, 1]],
            vec![vec![1, 0], vec![0, 1]],
            vec![vec![1, 0], vec![0, 1]],
            vec![vec![1, 0], vec![0, 1]],
        ],
    )
    .unwrap();
    let second = WeightedRepairProblem::from_families(
        &[2, 2, 2],
        &[
            vec![vec![1, 0, 0], vec![0, 1, 0]],
            vec![vec![0, 0, 1], vec![1, 0, 0]],
            vec![vec![0, 1, 0], vec![0, 0, 1]],
        ],
    )
    .unwrap();
    let mut workspace = WeightedRepairWorkspace::new();
    for problem in [&first, &first, &second, &first] {
        assert_eq!(
            problem
                .solve_dense_lattice_with_workspace(&mut workspace)
                .unwrap(),
            problem.solve_dense_lattice().unwrap()
        );
    }
}

#[test]
fn warm_sparse_workspace_allocates_nothing_in_solve_layers() {
    let families = (0..6)
        .map(|_| vec![vec![2, 0], vec![0, 1], vec![1, 2]])
        .collect::<Vec<_>>();
    let problem = WeightedRepairProblem::from_families(&[6, 6], &families).unwrap();
    assert!(problem.positive_grading().is_none());
    let mut workspace = WeightedRepairWorkspace::new();
    let expected = problem.solve_sparse_with_workspace(&mut workspace).unwrap();
    let (answer, events) = ergodis_test_alloc::measure_allocations(|| {
        problem.solve_sparse_with_workspace(&mut workspace).unwrap()
    });
    assert_eq!(answer, expected);
    assert_eq!(events, Default::default());
}

#[cfg(feature = "parallel")]
#[test]
fn warm_parallel_sparse_workspace_allocates_nothing_in_solve_layers() {
    let families = (0..8)
        .map(|demand| {
            (0..6)
                .map(|resource| {
                    let mut loads = vec![0_u32; 6];
                    loads[resource] = 1 + u32::from((demand + resource) % 3 == 0);
                    loads
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let problem = WeightedRepairProblem::from_families(&[5; 6], &families).unwrap();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(3)
        .build()
        .unwrap();
    let mut workspace = WeightedRepairWorkspace::new();
    let expected = pool.install(|| {
        problem
            .solve_sparse_parallel_with_workspace(&mut workspace)
            .unwrap()
    });
    let (answer, events) = ergodis_test_alloc::measure_allocations(|| {
        let measurement = ergodis_test_alloc::current_measurement();
        pool.install(|| {
            measurement.scope(|| {
                problem
                    .solve_sparse_parallel_with_workspace(&mut workspace)
                    .unwrap()
            })
        })
    });
    assert_eq!(answer, expected);
    assert_eq!(events, Default::default());
}

#[test]
fn integer_ceil_sqrt_handles_square_boundaries() {
    assert_eq!(ceil_sqrt(0), 0);
    assert_eq!(ceil_sqrt(1), 1);
    assert_eq!(ceil_sqrt(15), 4);
    assert_eq!(ceil_sqrt(16), 4);
    assert_eq!(ceil_sqrt(17), 5);
}

/// The counted-type reduction must never change an answer: whenever it
/// certifies, its optimum equals the general backend's and its assignment is
/// feasible and drawn from each demand's own options.
#[test]
fn counted_type_reduction_agrees_with_the_general_backends() {
    let templates: [&[&[u32]]; 4] = [
        &[&[1, 0], &[0, 2], &[2, 1]],
        &[&[2, 0], &[0, 1], &[1, 1]],
        &[&[0, 3], &[3, 0], &[1, 2]],
        &[&[3, 1], &[1, 0], &[0, 2]],
    ];
    let mut certified = 0;
    for kinds in 1..=4usize {
        for copies in [1usize, 3, 7, 40, 200] {
            for &capacity in &[4u32, 17, 60] {
                let families: Vec<Vec<Vec<u32>>> = (0..kinds * copies)
                    .map(|demand| {
                        templates[demand % kinds]
                            .iter()
                            .map(|load| load.to_vec())
                            .collect()
                    })
                    .collect();
                let problem =
                    WeightedRepairProblem::from_families(&[capacity, capacity], &families).unwrap();
                let reference = problem.solve_dense_lattice().unwrap();
                let Some(counted) = problem.solve_counted_types().unwrap() else {
                    continue;
                };
                certified += 1;
                assert_eq!(
                    counted.repaired_count(),
                    reference.repaired_count(),
                    "counted optimum differs at kinds={kinds} copies={copies} capacity={capacity}"
                );
                let mut totals = vec![0u64; 2];
                let mut seen = std::collections::BTreeSet::new();
                for choice in counted.assignment.iter() {
                    assert!(seen.insert(choice.demand), "a demand was repaired twice");
                    assert!(
                        families[choice.demand as usize]
                            .iter()
                            .any(|option| option[..] == choice.loads[..]),
                        "a choice is not an option of its demand"
                    );
                    for (total, &load) in totals.iter_mut().zip(choice.loads.iter()) {
                        *total += u64::from(load);
                    }
                }
                for &total in &totals {
                    assert!(
                        total <= u64::from(capacity),
                        "counted witness exceeds capacity"
                    );
                }
                assert_eq!(
                    counted.assignment.len() + counted.unmatched_demands.len(),
                    families.len(),
                    "counted result does not account for every demand"
                );
                assert_eq!(totals, counted.total_loads.to_vec());
            }
        }
    }
    assert!(
        certified > 0,
        "the counted reduction never certified on this corpus"
    );
}

/// The counted-type dynamic-programming scan must allocate nothing once its
/// workspace is warm.
#[test]
fn warm_counted_type_workspace_allocates_nothing_in_the_scan() {
    let families = (0..64)
        .map(|demand| match demand % 3 {
            0 => vec![vec![1, 0], vec![0, 2]],
            1 => vec![vec![2, 0], vec![1, 1]],
            _ => vec![vec![0, 3], vec![1, 2]],
        })
        .collect::<Vec<_>>();
    let problem = WeightedRepairProblem::from_families(&[12, 12], &families).unwrap();
    let mut workspace = WeightedRepairWorkspace::new();
    let expected = problem
        .solve_counted_types_with_workspace(&mut workspace)
        .unwrap()
        .expect("the counted reduction certifies on this instance");
    // Re-enter the real scan many times after warm-up: a single measured
    // call could hide an allocation that only recurs on a later entry, and
    // a warm workspace must stay warm across repeated solves.
    let (repairs, events) = ergodis_test_alloc::measure_allocations(|| {
        let mut repairs = 0;
        for _ in 0..64 {
            let answer = problem
                .solve_counted_types_with_workspace(&mut workspace)
                .unwrap()
                .expect("the counted reduction certifies on this instance");
            repairs = answer.repaired_count();
        }
        repairs
    });
    assert_eq!(repairs, expected.repaired_count());
    assert_eq!(events, Default::default());

    // The same workspace must also stay allocation-free when it is reused
    // across a different problem of the same shape.
    let other = WeightedRepairProblem::from_families(&[12, 12], &families[..32]).unwrap();
    let (_, events) = ergodis_test_alloc::measure_allocations(|| {
        for _ in 0..16 {
            let _ = other
                .solve_counted_types_with_workspace(&mut workspace)
                .unwrap();
        }
    });
    assert_eq!(events, Default::default());
}

/// Instances whose families are mostly distinct must keep the general
/// backends, so their recorded work counts are unaffected.
#[test]
fn counted_type_reduction_declines_instances_without_repetition() {
    let families: Vec<Vec<Vec<u32>>> = (0..12u32)
        .map(|demand| {
            vec![
                vec![demand % 5 + 1, demand % 3],
                vec![demand % 2, demand % 7 + 1],
            ]
        })
        .collect();
    let problem = WeightedRepairProblem::from_families(&[9, 9], &families).unwrap();
    assert!(problem.solve_counted_types().unwrap().is_none());
}

#[cfg(feature = "parallel")]
#[test]
fn parallel_sparse_solver_matches_the_canonical_result() {
    let families = (0..10)
        .map(|demand| {
            (0..6)
                .map(|resource| {
                    let mut loads = vec![0u32; 6];
                    loads[resource] = 1 + u32::from((demand + resource) % 3 == 0);
                    loads
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let problem = WeightedRepairProblem::from_families(&[5; 6], &families).unwrap();
    let sequential = problem.solve().unwrap();
    let adaptive = problem.solve_adaptive().unwrap();
    assert_eq!(
        problem.recommended_backend(),
        WeightedSchedulerBackend::DenseLattice
    );
    for threads in [1, 2, 12] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let mut workspace = WeightedRepairWorkspace::new();
        assert_eq!(
            pool.install(|| problem.solve_parallel().unwrap()),
            sequential
        );
        assert_eq!(
            pool.install(|| problem.solve_adaptive_parallel().unwrap()),
            adaptive
        );
        assert_eq!(
            pool.install(|| {
                problem
                    .solve_adaptive_parallel_with_workspace(&mut workspace)
                    .unwrap()
            }),
            adaptive
        );
    }
}

#[test]
fn mixed_radix_repairs_every_demand_without_resources() {
    let problem = WeightedRepairProblem::from_families(&[], &[vec![vec![]], vec![vec![]]]).unwrap();
    let answer = problem.solve_mixed_radix().unwrap();
    assert_eq!(answer.repaired_count(), 2);
    assert_eq!(answer.peak_pareto_states, 1);
}

proptest! {
    #[test]
    fn weighted_repaired_count_matches_brute_force(
        capacities in prop::array::uniform3(0u32..4),
        raw in prop::collection::vec(prop::array::uniform3(0u32..4), 8..=8),
    ) {
        let families: Vec<Vec<Vec<u32>>> = raw
            .chunks_exact(2)
            .map(|family| family.iter().map(|loads| loads.to_vec()).collect())
            .collect();
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let expected = reference(&capacities, &families).answer;
        let answer = problem.solve().unwrap();
        let dense = WeightedRepairProblem::from_families(&capacities, &families)
            .unwrap()
            .solve_dense_lattice()
            .unwrap();
        let adaptive = WeightedRepairProblem::from_families(&capacities, &families)
            .unwrap()
            .solve_adaptive()
            .unwrap();
        let mixed = WeightedRepairProblem::from_families(&capacities, &families)
            .unwrap()
            .solve_mixed_radix()
            .unwrap();
        let brute = brute_force_repairs(&capacities, &families);
        prop_assert_eq!(answer.repaired_count(), brute);
        prop_assert_eq!(&answer, &expected);
        prop_assert_eq!(dense.repaired_count(), brute);
        prop_assert_eq!(&dense.assignment, &answer.assignment);
        prop_assert_eq!(&adaptive.assignment, &answer.assignment);
        prop_assert_eq!(mixed.repaired_count(), brute);
        prop_assert_eq!(&mixed.assignment, &answer.assignment);
        prop_assert_eq!(mixed.transitions_examined, expected.transitions_examined);
        prop_assert_eq!(mixed.peak_pareto_states, expected.peak_pareto_states);
        prop_assert!(answer
            .total_loads
            .iter()
            .zip(capacities)
            .all(|(load, capacity)| *load <= u64::from(capacity)));
    }
}

/// The most families that can each take one option, or none, within the
/// capacities, by trying every choice.
pub(crate) fn brute_force_repairs(capacities: &[u32], families: &[Vec<Vec<u32>>]) -> usize {
    let combinations: usize = families.iter().map(|family| family.len() + 1).product();
    let mut best = 0;
    for mut code in 0..combinations {
        let mut used = vec![0_u64; capacities.len()];
        let mut count = 0;
        for family in families {
            let choice = code % (family.len() + 1);
            code /= family.len() + 1;
            if choice == 0 {
                continue;
            }
            count += 1;
            for (total, &load) in used.iter_mut().zip(&family[choice - 1]) {
                *total += u64::from(load);
            }
        }
        if used
            .iter()
            .zip(capacities)
            .all(|(&total, &capacity)| total <= u64::from(capacity))
        {
            best = best.max(count);
        }
    }
    best
}

/// Checks that `plan` names distinct demands, each with an option of its own,
/// and fits.
pub(super) fn assert_fits(problem: &WeightedRepairProblem, plan: &[(u32, u32)]) {
    let mut totals = vec![0_u64; problem.capacities.len()];
    for (index, &(demand, option)) in plan.iter().enumerate() {
        assert!(index == 0 || plan[index - 1].0 < demand);
        assert_eq!(problem.demand_of(option), demand);
        for (total, load) in totals.iter_mut().zip(problem.option_load_box(option)) {
            *total += u64::from(load);
        }
    }
    let within = |(&total, &capacity): (&u64, &u32)| total <= u64::from(capacity);
    assert!(totals.iter().zip(&problem.capacities).all(within));
}

/// How alike the machines of [`machine_problem`] are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Machines {
    Equal,
    /// Equal but for one capacity, one load or one option less.
    NearlyEqual,
    Unequal,
}

/// A small random problem of jobs that each run on one of a few machines,
/// with one or two resources each.
pub(crate) fn machine_problem(seed: u64, kind: Machines) -> (Vec<u32>, Vec<Vec<Vec<u32>>>) {
    let mut state = seed;
    let mut below = |limit: usize| (split_mix(&mut state) % limit as u64) as usize;
    let (machines, each) = (2 + below(2), 1 + below(2));
    let width = machines * each;
    let mut capacities: Vec<u32> = (0..each).map(|_| 6 + below(7) as u32).collect();
    capacities = capacities.repeat(machines);
    let mut families: Vec<Vec<Vec<u32>>> = (0..6 + below(2))
        .map(|_| {
            let loads: Vec<u32> = (0..each).map(|_| 1 + below(7) as u32).collect();
            let on = |machine: usize| {
                let mut option = vec![0; width];
                option[machine * each..][..each].copy_from_slice(&loads);
                option
            };
            (0..machines).map(on).collect()
        })
        .collect();
    let (family, option, resource) = (below(families.len()), below(machines), below(each));
    match kind {
        Machines::Equal => {}
        Machines::NearlyEqual => match below(3) {
            0 => capacities[option * each + resource] += 1,
            1 => families[family][option][option * each + resource] += 1,
            _ => drop(families[family].remove(option)),
        },
        Machines::Unequal => {
            for capacity in &mut capacities {
                *capacity += below(5) as u32;
            }
            for load in families.iter_mut().flatten().flatten() {
                *load += u32::from(*load != 0) * below(3) as u32;
            }
        }
    }
    (capacities, families)
}

// ---- certified dominance pruning ----

/// Deterministic SplitMix64, matching the negative-control tier's generator.
pub(crate) fn split_mix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut value = *state;
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

/// Builds an L2-shaped instance: independent generic loads, no grading.
pub(super) fn generic_load_instance(
    seed: u64,
    resources: usize,
    demands: usize,
    options: usize,
    maximum_load: u32,
    capacity: u32,
) -> WeightedRepairProblem {
    let mut state = seed;
    let families = (0..demands)
        .map(|_| {
            (0..options)
                .map(|_| {
                    (0..resources)
                        .map(|_| (split_mix(&mut state) % u64::from(maximum_load)) as u32 + 1)
                        .collect::<Vec<u32>>()
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    WeightedRepairProblem::from_families(&vec![capacity; resources], &families).unwrap()
}

#[test]
fn certified_dominance_matches_the_legacy_scan_on_generic_load_instances() {
    for seed in 0..16u64 {
        // `solve` takes the sparse frontier regardless of the recommended
        // backend, which is the path the certified scan hooks into.
        let mut problem = generic_load_instance(seed, 4, 8, 3, 6, 12);
        assert!(problem.positive_grading().is_none());

        problem.set_dominance_mode(DominanceMode::Legacy);
        let legacy = problem.solve().unwrap();
        problem.set_dominance_mode(DominanceMode::Exact);
        let certified = problem.solve().unwrap();

        // Exact optimum, witness assignment, and repair count all match.
        assert_eq!(
            certified.repaired_count(),
            legacy.repaired_count(),
            "seed {seed}"
        );
        assert_eq!(certified.assignment, legacy.assignment, "seed {seed}");
        assert_eq!(certified.total_loads, legacy.total_loads, "seed {seed}");
        assert_eq!(certified.unmatched_demands, legacy.unmatched_demands);
        assert_eq!(certified.peak_pareto_states, legacy.peak_pareto_states);
        assert_eq!(certified.transitions_examined, legacy.transitions_examined);

        // The legacy scan certifies nothing; the certified scan replays.
        assert!(legacy.dominance_witnesses.is_empty());
        assert_eq!(
            certified.replay_dominance().unwrap(),
            certified.dominance.pruned_states
        );
        assert_eq!(certified.dominance.budget_exhausted, 0);
        assert_eq!(certified.dominance.witness_capacity_exhausted, 0);
    }
}

#[test]
fn certified_dominance_prunes_and_replays_on_an_l2_shaped_instance() {
    // The negative-control tier's L2 shape at a size a unit test can afford: six resources,
    // four options per demand, independent loads in 1..9, capacity 40.
    let mut problem = generic_load_instance(0x5eed, 6, 9, 4, 9, 40);
    problem.set_dominance_mode(DominanceMode::Legacy);
    let legacy = problem.solve().unwrap();
    problem.set_dominance_mode(DominanceMode::Exact);
    let certified = problem.solve().unwrap();
    assert_eq!(certified.assignment, legacy.assignment);
    assert_eq!(certified.repaired_count(), legacy.repaired_count());
    assert!(
        certified.dominance.pruned_states > 0,
        "the L2 shape should still prune some states"
    );
    assert_eq!(
        certified.replay_dominance().unwrap(),
        certified.dominance.pruned_states
    );
    assert!(certified.dominance_witness_bytes() > 0);
}

#[test]
fn clamped_dominance_preserves_the_optimal_repair_count() {
    for seed in 0..12u64 {
        let mut problem = generic_load_instance(seed, 4, 8, 3, 6, 12);
        problem.set_dominance_mode(DominanceMode::Legacy);
        let legacy = problem.solve().unwrap();
        problem.set_dominance_mode(DominanceMode::ClampedSuffix);
        let clamped = problem.solve().unwrap();
        // The clamped relation may return a different optimal assignment,
        // so only the optimum itself is required to agree.
        assert_eq!(
            clamped.repaired_count(),
            legacy.repaired_count(),
            "seed {seed}"
        );
        assert!(clamped.dominance.pruned_states >= 1);
        assert_eq!(
            clamped.replay_dominance().unwrap(),
            clamped.dominance.pruned_states
        );
    }
}

#[test]
fn a_forged_scheduler_witness_is_rejected_by_the_replay_checker() {
    let mut problem = generic_load_instance(0x5eed, 6, 9, 4, 9, 40);
    problem.set_dominance_mode(DominanceMode::Exact);
    let answer = problem.solve().unwrap();
    assert!(answer.dominance.pruned_states > 0);
    answer.replay_dominance().unwrap();

    let layout = answer.dominance_layout.clone().unwrap();
    let mut forged = answer.dominance_witnesses.to_vec();
    // Swap the roles of the two states: the survivor now claims to dominate
    // a state whose residual is strictly larger somewhere.
    let record = &mut forged[0];
    std::mem::swap(&mut record.packed_dominator, &mut record.packed_pruned);
    std::mem::swap(&mut record.dominator_repairs, &mut record.pruned_repairs);
    assert!(replay_dominance_witnesses(&layout, &forged, &answer.dominance_layer_starts).is_err());

    let mut forged = answer.dominance_witnesses.to_vec();
    forged[0].dominator = forged[0].pruned;
    assert_eq!(
        replay_dominance_witnesses(&layout, &forged, &answer.dominance_layer_starts),
        Err(DominanceReplayError::SelfDominating { index: 0 })
    );
}

#[test]
fn warm_dominance_scan_allocates_nothing_after_warm_up() {
    for mode in [DominanceMode::Exact, DominanceMode::ClampedSuffix] {
        let mut problem = generic_load_instance(0x5eed, 6, 8, 4, 9, 40);
        problem.set_dominance_mode(mode);
        let mut workspace = WeightedRepairWorkspace::new();
        // Warm up: the first solves grow every workspace buffer to its size.
        let expected = problem.solve_sparse_with_workspace(&mut workspace).unwrap();
        for _ in 0..3 {
            problem.solve_sparse_with_workspace(&mut workspace).unwrap();
        }
        assert!(expected.dominance.pruned_states > 0);
        // Re-enter the pruned scan repeatedly inside the measured region.
        let (answer, events) = ergodis_test_alloc::measure_allocations(|| {
            let mut last = None;
            for _ in 0..4 {
                last = Some(problem.solve_sparse_with_workspace(&mut workspace).unwrap());
            }
            last.unwrap()
        });
        assert_eq!(answer, expected);
        assert_eq!(answer.dominance, expected.dominance);
        assert_eq!(events, Default::default(), "{mode:?}");
    }
}

#[test]
#[ignore = "retained counter and profile probe"]
fn dominance_solve_counter_probe() {
    let repeats = std::env::var("ERGODIS_DOMINANCE_REPEATS")
        .map(|value| value.parse::<usize>().unwrap())
        .unwrap_or(100);
    let mode = match std::env::var("ERGODIS_DOMINANCE_MODE").as_deref() {
        Ok("clamped") => DominanceMode::ClampedSuffix,
        Ok("exact") | Err(_) => DominanceMode::Exact,
        _ => panic!("unknown dominance mode"),
    };
    let parallel = std::env::var("ERGODIS_DOMINANCE_PARALLEL").as_deref() == Ok("1");
    let mut problem = generic_load_instance(0x5eed, 4, 8, 3, 6, 12);
    problem.set_dominance_mode(mode);
    let mut answer = problem.solve().unwrap();
    assert!(answer.dominance.pruned_states > 0);
    if parallel {
        #[cfg(feature = "parallel")]
        for _ in 0..repeats {
            answer = std::hint::black_box(problem.solve_parallel().unwrap());
        }
        #[cfg(not(feature = "parallel"))]
        panic!("parallel feature required");
    } else {
        for _ in 0..repeats {
            answer = std::hint::black_box(problem.solve().unwrap());
        }
    }
    assert_eq!(
        answer.replay_dominance().unwrap(),
        answer.dominance.pruned_states
    );
    println!("READOUT mode={mode:?} parallel={parallel} result={answer:?}");
}

#[test]
fn first_dominance_passes_allocate_nothing_after_solve_preparation() {
    for mode in [DominanceMode::Exact, DominanceMode::ClampedSuffix] {
        let mut problem = generic_load_instance(0x5eed, 4, 8, 3, 6, 12);
        problem.set_dominance_mode(mode);
        let expected = problem.solve().unwrap();
        assert!(expected.dominance.pruned_states > 0);
        // The pass guard captures dominance; other frontier growth is separate.
        let (_, events) = ergodis_test_alloc::measure_allocations(|| {
            for _ in 0..3 {
                let answer = problem.solve().unwrap();
                assert_eq!(answer, expected);
                assert_eq!(answer.dominance, expected.dominance);
                assert_eq!(answer.dominance_witnesses, expected.dominance_witnesses);
                assert_eq!(
                    answer.dominance_layer_starts,
                    expected.dominance_layer_starts
                );
            }
        });
        assert_eq!(events, Default::default(), "{mode:?}");
    }
}

#[cfg(feature = "parallel")]
fn assert_same_dominance_result(
    actual: &WeightedParallelRepairResult,
    expected: &WeightedParallelRepairResult,
) {
    assert_eq!(actual, expected);
    assert_eq!(actual.dominance, expected.dominance);
    assert_eq!(actual.dominance_layout, expected.dominance_layout);
    assert_eq!(actual.dominance_witnesses, expected.dominance_witnesses);
    assert_eq!(
        actual.dominance_layer_starts,
        expected.dominance_layer_starts
    );
    assert_eq!(
        actual.replay_dominance().unwrap(),
        expected.dominance.pruned_states
    );
}

#[cfg(feature = "parallel")]
#[test]
fn concurrent_sparse_entries_preserve_dominance_results_and_witnesses() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    for mode in [DominanceMode::Exact, DominanceMode::ClampedSuffix] {
        let mut problem = generic_load_instance(0x5eed, 4, 8, 3, 6, 12);
        problem.set_dominance_mode(mode);
        let expected = problem.solve().unwrap();
        let (serial, parallel) = pool.install(|| {
            rayon::join(
                || {
                    problem
                        .solve_sparse_with_workspace(&mut WeightedRepairWorkspace::new())
                        .unwrap()
                },
                || {
                    problem
                        .solve_sparse_parallel_with_workspace(&mut WeightedRepairWorkspace::new())
                        .unwrap()
                },
            )
        });
        assert_same_dominance_result(&serial, &expected);
        assert_same_dominance_result(&parallel, &expected);
    }
}

/// `jobs` jobs of three options, each with loads of 1 to `most` on three
/// resources, whose frontier needs dominance pruning.
fn frontier_problem(jobs: u64, capacity: u32, most: u64) -> WeightedRepairProblem {
    let mut state = 1;
    let mut load = || 1 + (split_mix(&mut state) % most) as u32;
    let families = (0..jobs)
        .map(|_| (0..3).map(|_| (0..3).map(|_| load()).collect()).collect())
        .collect::<Vec<Vec<Vec<u32>>>>();
    WeightedRepairProblem::from_families(&[capacity; 3], &families).unwrap()
}

#[test]
fn a_sparse_solve_reserves_memory_for_the_frontiers_it_meets() {
    let problem = frontier_problem(20, 110, 40);
    let (answer, peak) = ergodis_test_alloc::peak_bytes(|| problem.solve().unwrap());
    assert!(answer.dominance.pruned_states > 0);
    // The options and the capacities allow 2^20 states, which need over 60 MiB.
    // A layer has at most four times the states before it, and a state takes
    // under 200 bytes in all the buffers together.
    let states = answer.peak_pareto_states as usize * 4;
    assert!(states < 1 << 14, "the frontier has {states} states");
    assert!(peak < 8 << 20, "{peak} bytes");
}

#[test]
fn a_reused_workspace_gives_the_answer_records_and_work_of_a_new_one() {
    let large = frontier_problem(24, 20, 9);
    let small = frontier_problem(9, 12, 9);
    let bounded = frontier_problem(12, 20, 9).with_count_bound();
    let problems = [&large, &small, &bounded, &small, &large, &bounded];
    let mut workspace = WeightedRepairWorkspace::new();
    for problem in problems {
        let fresh = problem.solve().unwrap();
        let reused = problem.solve_sparse_with_workspace(&mut workspace).unwrap();
        assert_eq!(reused, fresh);
        assert_eq!(reused.dominance_witnesses, fresh.dominance_witnesses);
        assert_eq!(reused.dominance_layer_starts, fresh.dominance_layer_starts);
        assert_eq!(reused.count_bound, fresh.count_bound);
        assert_eq!(
            (reused.transitions_examined, reused.pruning_work),
            (fresh.transitions_examined, fresh.pruning_work)
        );
        let (again, events) = ergodis_test_alloc::measure_allocations(|| {
            problem.solve_sparse_with_workspace(&mut workspace).unwrap()
        });
        assert_eq!(again, fresh);
        assert_eq!(events, Default::default());
    }
}
