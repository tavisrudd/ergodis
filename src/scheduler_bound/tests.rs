use super::*;
use crate::scheduler::tests::{brute_force_repairs, machine_problem, split_mix, Machines};

mod fit_reference;

#[test]
fn prepared_generic_and_six_resource_searches_allocate_nothing() {
    for width in [4, 6] {
        let capacities = vec![7; width];
        let families = vec![vec![vec![1; width], vec![2; width]]; 12];
        let dual = LagrangianDual::fit(&capacities, &families, 100).unwrap();
        let mut workspace = BoundWorkspace::new();
        prepare(&capacities, &families, &dual, &mut workspace);
        let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            for _ in 0..1_000 {
                let nodes = if width == 6 {
                    search::<6, true>(&capacities, &dual, &mut workspace)
                } else {
                    search::<0, true>(&capacities, &dual, &mut workspace)
                };
                std::hint::black_box(nodes);
            }
        });
        assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    }
}

fn tiny() -> (Vec<u32>, Vec<Vec<Vec<u32>>>) {
    (
        vec![5, 5],
        vec![
            vec![vec![2, 1], vec![1, 3]],
            vec![vec![3, 3], vec![1, 1]],
            vec![vec![4, 4]],
        ],
    )
}

#[test]
fn later_dual_fit_closes_without_repeating_the_search() {
    let capacities = vec![7; 4];
    let families = vec![vec![vec![1; 4], vec![2; 4]]; 12];
    let dual = LagrangianDual::fit(&capacities, &families, 2).unwrap();
    assert!(dual.bound(&capacities, 0) > 7);
    let mut workspace = BoundWorkspace::new();
    prepare(&capacities, &families, &dual, &mut workspace);
    let first_nodes = search::<0, false>(&capacities, &dual, &mut workspace);
    let first = finish(&capacities, &families, dual, &workspace, first_nodes);
    assert_eq!(first.repaired_count(), 7);
    assert!(!first.certified);

    let answer = solve_certified(&capacities, &families, 2).unwrap();
    assert!(answer.certified);
    assert_eq!(answer.nodes, first_nodes);
    assert_eq!(answer.assignment, first.assignment);
    assert_eq!(
        verify_certificate(
            &capacities,
            &families,
            &answer.multipliers,
            &answer.assignment
        ),
        Ok(7)
    );
}

#[test]
fn an_integer_gap_retains_the_optimum_and_one_search() {
    // Every pair of demands shares a unit-capacity resource. One demand
    // fits integrally, whereas selecting half of each fits fractionally.
    let capacities = vec![1; 6];
    let families = vec![
        vec![vec![1, 1, 1, 0, 0, 0]],
        vec![vec![1, 0, 0, 1, 1, 0]],
        vec![vec![0, 1, 0, 1, 0, 1]],
        vec![vec![0, 0, 1, 0, 1, 1]],
    ];
    let dual = LagrangianDual::fit(&capacities, &families, 1).unwrap();
    let mut workspace = BoundWorkspace::new();
    prepare(&capacities, &families, &dual, &mut workspace);
    let first_nodes = search::<6, false>(&capacities, &dual, &mut workspace);
    let first = finish(&capacities, &families, dual, &workspace, first_nodes);
    let answer = solve_certified(&capacities, &families, 1).unwrap();
    assert_eq!(answer.repaired_count(), 1);
    assert_eq!(answer.nodes, first_nodes);
    assert_eq!(answer.assignment, first.assignment);
    assert!(answer.root_bound <= first.root_bound);
    assert!(!answer.certified);
    assert!(matches!(
        verify_certificate(
            &capacities,
            &families,
            &answer.multipliers,
            &answer.assignment
        ),
        Err(BoundError::BoundDoesNotClose { .. })
    ));
}

#[test]
fn every_nonnegative_dual_is_a_valid_bound() {
    let (capacities, families) = tiny();
    for scale in [0_i64, 1, 7, 100, DUAL_DENOMINATOR] {
        let dual =
            LagrangianDual::from_multipliers(&vec![scale; capacities.len()], &families).unwrap();
        assert!(dual.bound(&capacities, 0) >= 2, "bound must not undercut");
    }
}

#[test]
fn a_negative_multiplier_is_refused() {
    let (_, families) = tiny();
    assert!(matches!(
        LagrangianDual::from_multipliers(&[-1, 0], &families),
        Err(BoundError::NegativeMultiplier)
    ));
}

#[test]
fn branch_and_bound_matches_brute_force_on_small_instances() {
    let (capacities, families) = tiny();
    let answer = solve_certified(&capacities, &families, 400).unwrap();
    // Brute force over every choice, skip included.
    let mut best = 0_u32;
    let mut index = vec![0_usize; families.len()];
    loop {
        let mut totals = vec![0_u64; capacities.len()];
        let mut count = 0_u32;
        for (demand, &slot) in index.iter().enumerate() {
            if slot < families[demand].len() {
                count += 1;
                for (total, &load) in totals.iter_mut().zip(families[demand][slot].iter()) {
                    *total += u64::from(load);
                }
            }
        }
        if totals
            .iter()
            .zip(capacities.iter())
            .all(|(&total, &capacity)| total <= u64::from(capacity))
        {
            best = best.max(count);
        }
        let mut position = 0;
        while position < index.len() {
            index[position] += 1;
            if index[position] <= families[position].len() {
                break;
            }
            index[position] = 0;
            position += 1;
        }
        if position == index.len() {
            break;
        }
    }
    assert_eq!(answer.repaired_count(), best);
}

#[test]
fn a_certificate_verifies_and_a_forged_one_does_not() {
    let (capacities, families) = tiny();
    let answer = solve_certified(&capacities, &families, 2_000).unwrap();
    if !answer.certified {
        return;
    }
    assert_eq!(
        verify_certificate(
            &capacities,
            &families,
            &answer.multipliers,
            &answer.assignment
        ),
        Ok(answer.repaired_count())
    );

    // Forgery 1: claim one more repaired demand than the assignment holds.
    let mut padded = answer.assignment.clone();
    padded.push(BoundChoice {
        demand: families.len() as u32,
        option: 0,
    });
    assert!(
        verify_certificate(&capacities, &families, &answer.multipliers, &padded).is_err(),
        "a demand outside the instance must be refused"
    );

    // Forgery 2: keep the count but swap in a load vector that is not an
    // option of its demand.
    let mut swapped = answer.assignment.clone();
    swapped[0].option = 99;
    assert_eq!(
        verify_certificate(&capacities, &families, &answer.multipliers, &swapped),
        Err(BoundError::NotAnOption)
    );

    // Forgery 3: inflate the multipliers so the dual no longer meets the
    // primal value. The checker must reject the pair, not the instance.
    let inflated: Vec<i64> = answer
        .multipliers
        .iter()
        .map(|&value| value + DUAL_DENOMINATOR)
        .collect();
    assert!(matches!(
        verify_certificate(&capacities, &families, &inflated, &answer.assignment),
        Err(BoundError::BoundDoesNotClose { .. })
    ));
}

#[test]
fn a_reused_demand_is_refused() {
    let (capacities, families) = tiny();
    let answer = solve_certified(&capacities, &families, 400).unwrap();
    let repeated = vec![
        BoundChoice {
            demand: 0,
            option: 0
        };
        2
    ];
    assert_eq!(
        verify_certificate(&capacities, &families, &answer.multipliers, &repeated),
        Err(BoundError::DemandReused)
    );
    let _ = answer;
}

#[test]
fn a_capacity_violation_is_refused() {
    let capacities = vec![3_u32];
    let families = vec![vec![vec![2_u32]], vec![vec![2_u32]]];
    assert_eq!(
        verify_certificate(
            &capacities,
            &families,
            &[0],
            &[
                BoundChoice {
                    demand: 0,
                    option: 0
                },
                BoundChoice {
                    demand: 1,
                    option: 0
                },
            ]
        ),
        Err(BoundError::CapacityExceeded)
    );
}

#[test]
fn normalized_fit_preserves_scaled_optima_and_integer_price_progress() {
    let families = vec![vec![vec![20, 0], vec![0, 20]]; 8];
    let capacities = vec![80, 80];
    let answer = solve_certified(&capacities, &families, 500).unwrap();
    assert_eq!(answer.repaired_count(), 8);
    assert_eq!(
        verify_certificate(
            &capacities,
            &families,
            &answer.multipliers,
            &answer.assignment
        ),
        Ok(8)
    );
    let mut previous = i64::MAX;
    for iterations in [0, 1, 50, 500, 2000] {
        let dual = fit_normalized(
            &capacities,
            &families,
            iterations,
            &mut BoundWorkspace::new(),
        )
        .unwrap();
        let numerator = dual.bound_numerator(&capacities, 0);
        assert!(numerator <= previous);
        previous = numerator;
        assert!(dual.bound(&capacities, 0) >= answer.repaired_count());
    }
}

#[test]
fn a_warm_workspace_allocates_nothing_in_the_search_loop() {
    let (capacities, families) = tiny();
    let mut workspace = BoundWorkspace::new();
    // The dual fit and the answer assembly are cold; only the traversal is
    // required to be allocation-free, so the guard wraps exactly that.
    let dual = LagrangianDual::fit(&capacities, &families, 200).unwrap();
    prepare(&capacities, &families, &dual, &mut workspace);
    let first = search::<0, false>(&capacities, &dual, &mut workspace);
    let guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    let second = search::<0, false>(&capacities, &dual, &mut workspace);
    drop(guard);
    assert_eq!(first, second, "the search must be deterministic");
    assert_eq!(
        finish(&capacities, &families, dual, &workspace, second).repaired_count(),
        solve_certified(&capacities, &families, 200)
            .unwrap()
            .repaired_count()
    );
}

#[test]
fn fixed_width_bounds_match_the_generic_integer_bound() {
    let families = vec![vec![vec![1; 6], vec![2; 6]]; 12];
    for scale in [0, 1, 19, 100, DUAL_DENOMINATOR] {
        let dual = LagrangianDual::from_multipliers(&[scale; 6], &families).unwrap();
        for seed in 0..32 {
            let residual: Vec<u32> = (0..6).map(|i| (seed + i * 3) % 7).collect();
            for depth in 0..=families.len() {
                assert_eq!(
                    dual.search_bound::<6>(&residual, depth),
                    dual.bound(&residual, depth)
                );
            }
        }
    }
}

fn fano_families() -> Vec<Vec<Vec<u32>>> {
    let mut lines = Vec::new();
    for a in 1..8 {
        for b in a + 1..8 {
            let c = a ^ b;
            if b < c {
                lines.push(
                    (1..8)
                        .map(|point| u32::from([a, b, c].contains(&point)))
                        .collect(),
                );
            }
        }
    }
    vec![lines; 32]
}

fn compare_dominance_searches(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    slots: Option<usize>,
) -> (u64, u64) {
    let dual = LagrangianDual::fit(capacities, families, 1).unwrap();
    let mut workspace = BoundWorkspace::new();
    prepare(capacities, families, &dual, &mut workspace);
    let control_nodes = search::<0, false>(capacities, &dual, &mut workspace);
    let control = finish(
        capacities,
        families,
        dual.clone(),
        &workspace,
        control_nodes,
    );
    if let Some(slots) = slots {
        workspace.dominance.truncate(slots);
        workspace.dominance_keys.truncate(slots * capacities.len());
    }
    let (nodes, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        let first = search::<0, true>(capacities, &dual, &mut workspace);
        assert_eq!(first, search::<0, true>(capacities, &dual, &mut workspace));
        first
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    let mut candidate = finish(capacities, families, dual, &workspace, nodes);
    assert!(candidate.nodes <= control.nodes);
    candidate.nodes = control.nodes;
    assert_eq!(candidate, control);
    // Later certificate fits depend on the exact assignment, not node counts.
    let candidate = refine_certificate(capacities, families, 1, candidate, &mut workspace).unwrap();
    let control = refine_certificate(capacities, families, 1, control, &mut workspace).unwrap();
    assert_eq!(candidate, control);
    assert_eq!(
        verify_certificate(
            capacities,
            families,
            &candidate.multipliers,
            &candidate.assignment
        ),
        verify_certificate(
            capacities,
            families,
            &control.multipliers,
            &control.assignment
        ),
    );
    if slots == Some(2) {
        assert!(
            workspace
                .dominance
                .iter()
                .filter(|entry| entry.repairs != u16::MAX)
                .count()
                <= 1
        );
    }
    (control_nodes, nodes)
}

#[test]
fn repeated_residual_suffixes_preserve_the_first_optimal_witness() {
    let families = fano_families();
    assert_eq!(families[0].len(), 7);
    let (control, candidate) = compare_dominance_searches(&[1; 7], &families, None);
    assert_eq!(control, 3_504);
    assert_eq!(candidate, 459);
    let answer = solve_certified(&[1; 7], &families, 1).unwrap();
    assert_eq!(answer.nodes, candidate);
    assert_eq!(
        answer.assignment,
        [BoundChoice {
            demand: 0,
            option: 1
        }]
    );
    assert_eq!(answer.repaired_count(), 1);
}

#[test]
fn a_full_residual_table_adds_work_without_changing_the_answer() {
    let families = fano_families();
    let (control, candidate) = compare_dominance_searches(&[1; 7], &families, Some(2));
    assert_eq!(control, 3_504);
    assert_eq!(candidate, control);
}

#[test]
fn residual_dominance_keeps_larger_repair_counts_and_compares_full_keys() {
    let mut workspace = BoundWorkspace::new();
    workspace.reserve(3, 2, 3);
    workspace.dominance.truncate(2);
    workspace.dominance_keys.truncate(4);
    let mut admitted = 0;
    workspace.repairs[2] = 1;
    workspace.residual[4..6].copy_from_slice(&[1, 2]);
    assert!(!workspace.dominated(2, 2, &mut admitted));
    assert!(workspace.dominated(2, 2, &mut admitted));
    workspace.repairs[2] = 2;
    assert!(!workspace.dominated(2, 2, &mut admitted));
    workspace.repairs[2] = 1;
    assert!(workspace.dominated(2, 2, &mut admitted));
    // Force a matching hash and depth with an unequal full key.
    let slot = workspace
        .dominance
        .iter()
        .position(|entry| entry.repairs != u16::MAX)
        .unwrap();
    workspace.dominance_keys[slot * 2] = 9;
    assert!(!workspace.dominated(2, 2, &mut admitted));
    workspace.residual[2..4].copy_from_slice(&[1, 2]);
    workspace.repairs[1] = 1;
    assert!(!workspace.dominated(1, 2, &mut admitted));
    assert_eq!(admitted, 1, "full tables stop admitting keys");
}

#[test]
fn seeded_residual_dominance_matches_unmodified_search_and_certificates() {
    use proptest::{
        collection::vec,
        strategy::{Strategy, ValueTree},
        test_runner::TestRunner,
    };
    let mut runner = TestRunner::deterministic();
    for width in [0, 1, 2, 4, 6, 7, 64] {
        let instance = (
            vec(0_u32..5, width),
            vec(vec(vec(0_u32..4, width), 1..4), 0..9),
        );
        for _ in 0..64 {
            let (capacities, families) = instance.new_tree(&mut runner).unwrap().current();
            compare_dominance_searches(&capacities, &families, None);
            compare_dominance_searches(&capacities, &families, Some(2));
        }
    }
}

#[test]
#[ignore = "kernel-only profile probe; repeat and arm selected before search"]
fn residual_search_profile() {
    let repetitions = std::env::var("ERGODIS_PROFILE_REPETITIONS")
        .unwrap()
        .parse::<u32>()
        .unwrap();
    let dominance = std::env::var("ERGODIS_PROFILE_DOMINANCE").unwrap() == "1";
    let families = fano_families();
    let capacities = [1; 7];
    let dual = LagrangianDual::fit(&capacities, &families, 1).unwrap();
    let mut workspace = BoundWorkspace::new();
    prepare(&capacities, &families, &dual, &mut workspace);
    let mut nodes = 0;
    if dominance {
        for _ in 0..repetitions {
            nodes += std::hint::black_box(search::<0, true>(&capacities, &dual, &mut workspace));
        }
    } else {
        for _ in 0..repetitions {
            nodes += std::hint::black_box(search::<0, false>(&capacities, &dual, &mut workspace));
        }
    }
    println!("nodes={nodes}");
}

#[test]
fn sorted_seed_checks_each_option_once_and_preserves_the_picks() {
    let capacities = [2_560];
    let families = vec![vec![vec![20]]; 128];
    let scales = [2_560.0];
    let (expected, sequence, original_checks) =
        fit_reference::greedy_seed(&capacities, &families, &scales);
    let mut workspace = BoundWorkspace::new();
    workspace.reserve(128, 1, 128);
    let ((lower, checks), events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        greedy_seed::<true>(&capacities, &families, &scales, &mut workspace)
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    assert_eq!(lower, expected);
    assert_eq!(original_checks, 8_256);
    assert_eq!(checks, 128);
    assert_eq!(
        sequence,
        (0..128).map(|demand| (demand, 0)).collect::<Vec<_>>()
    );
    for (rank, &(demand, option)) in sequence.iter().enumerate() {
        let entry = workspace.seed_order[workspace.order_base[rank]];
        assert_eq!((entry.demand as usize, entry.option), (demand, option));
    }
}

#[test]
fn combined_objective_preserves_float_bits_and_strict_active_ties() {
    let capacities = [7, 8];
    let families = vec![
        vec![vec![1, 0], vec![0, 1]],
        vec![vec![0, 0]],
        vec![vec![4, 3]],
    ];
    let mut gradient = [0.0; 2];
    for point in [[0.0, 0.0], [0.5, 0.5], [1.0, 1.0], [0.1, 0.3]] {
        let mut expected = [7.0, 8.0];
        fit_reference::subgradient_at(&capacities, &families, &point, &mut expected);
        let (value, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            objective_subgradient(&capacities, &families, &point, &mut gradient)
        });
        assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
        assert_eq!(
            value.to_bits(),
            fit_reference::lagrangian(&capacities, &families, &point).to_bits()
        );
        assert_eq!(gradient.map(f64::to_bits), expected.map(f64::to_bits));
    }
}

#[test]
fn seeded_fits_preserve_float_points_seed_order_and_certified_results() {
    use proptest::{
        collection::vec,
        strategy::{Strategy, ValueTree},
        test_runner::TestRunner,
    };
    let mut runner = TestRunner::deterministic();
    let mut workspace = BoundWorkspace::new();
    for width in [0, 1, 2, 4, 6, 7] {
        let instance = (
            vec(0_u32..8, width),
            vec(vec(vec(0_u32..7, width), 1..4), 0..9),
        );
        for case in 0..32 {
            let (base, families) = instance.new_tree(&mut runner).unwrap().current();
            for normalized in [false, true] {
                let capacities: Vec<_> = base
                    .iter()
                    .map(|&value| if normalized { 160 + value * 40 } else { value })
                    .collect();
                let scales: Vec<_> = capacities
                    .iter()
                    .map(|&capacity| f64::from(capacity.max(1)))
                    .collect();
                let (lower, sequence, _) =
                    fit_reference::greedy_seed(&capacities, &families, &scales);
                workspace.reserve(families.len(), width, families.iter().map(Vec::len).sum());
                let (actual_lower, _) =
                    greedy_seed::<true>(&capacities, &families, &scales, &mut workspace);
                assert_eq!(actual_lower, lower);
                for (rank, &(demand, option)) in sequence.iter().enumerate() {
                    let entry = workspace.seed_order[workspace.order_base[rank]];
                    assert_eq!((entry.demand as usize, entry.option), (demand, option));
                }
                for iterations in [0, 1, 49, 50, 51, 100] {
                    let (expected, bits) =
                        fit_reference::fit(&capacities, &families, iterations).unwrap();
                    let actual = LagrangianDual::fit_with_workspace(
                        &capacities,
                        &families,
                        iterations,
                        &mut workspace,
                    )
                    .unwrap();
                    assert_eq!(
                        workspace.fit_point_bits, bits,
                        "width={width}, case={case}, normalized={normalized}, budget={iterations}"
                    );
                    assert_eq!(actual.multipliers, expected.multipliers);
                    assert_eq!(actual.suffix_slack, expected.suffix_slack);
                    prepare(&capacities, &families, &expected, &mut workspace);
                    let nodes = search::<0, false>(&capacities, &expected, &mut workspace);
                    let before = finish(&capacities, &families, expected, &workspace, nodes);
                    prepare(&capacities, &families, &actual, &mut workspace);
                    let nodes = search::<0, false>(&capacities, &actual, &mut workspace);
                    let after = finish(&capacities, &families, actual, &workspace, nodes);
                    assert_eq!(before, after);
                }
                let mut budget = 1;
                let (dual, _) = fit_reference::fit(&capacities, &families, budget).unwrap();
                prepare(&capacities, &families, &dual, &mut workspace);
                let nodes = search::<0, false>(&capacities, &dual, &mut workspace);
                let mut expected = finish(&capacities, &families, dual, &workspace, nodes);
                for _ in 1..MAX_DUAL_FIT_ROUNDS {
                    if expected.certified {
                        break;
                    }
                    budget *= 2;
                    let (dual, _) = fit_reference::fit(&capacities, &families, budget).unwrap();
                    let bound = dual.bound(&capacities, 0);
                    if bound < expected.root_bound {
                        expected.root_bound = bound;
                        expected.multipliers = dual.multipliers;
                        expected.certified = bound == expected.repaired_count();
                    }
                }
                let mut actual =
                    solve_certified_with_workspace(&capacities, &families, 1, &mut workspace)
                        .unwrap();
                // Production may use residual dominance; its work count is allowed to fall.
                assert!(actual.nodes <= expected.nodes);
                actual.nodes = expected.nodes;
                assert_eq!(actual, expected);
            }
        }
    }
}

/// The whole-problem bound of `families` fitted above a plan of `plan`
/// demands.
fn fitted_bound(capacities: &[u32], families: &[Vec<Vec<u32>>], plan: u32) -> u32 {
    let bound = SuffixBound::fit_above(capacities, families, plan, 1024).unwrap();
    let again = SuffixBound::over(
        bound.multipliers(),
        bound.denominator(),
        capacities,
        families,
    )
    .unwrap();
    let most = again.bound_over(bound.denominator(), capacities, 0);
    assert_eq!(bound.bound(capacities, 0), most);
    most
}

#[test]
fn a_fit_reaches_prices_far_from_its_start() {
    // Thirty jobs for 24 people who each take one: the price of a person must
    // pass 5/6 before the bound falls to 24.
    let person = |index| (0..24).map(|other| u32::from(other == index)).collect();
    let options: Vec<Vec<u32>> = (0..24).map(person).collect();
    for plan in [20, 23, 24] {
        assert_eq!(fitted_bound(&[1; 24], &vec![options.clone(); 30], plan), 24);
    }
}

#[test]
fn a_fitted_bound_does_not_depend_on_the_unit_of_a_resource() {
    // Eleven jobs of 2 and 3 units on two machines of 10 and 15: ten units
    // of either resource pay for five jobs, so ten fit.
    for unit in [1, 1_000, 1 << 20, 200_000_000] {
        let job = vec![vec![2 * unit, 3, 0, 0], vec![0, 0, 2 * unit, 3]];
        let capacities = [10 * unit, 15, 10 * unit, 15];
        assert_eq!(fitted_bound(&capacities, &vec![job; 11], 9), 10, "{unit}");
    }
    // Capacities of 2^32 - 1, which hold three jobs of a third each.
    let third = u32::MAX / 3;
    let job = vec![vec![third, 0], vec![0, third]];
    assert_eq!(fitted_bound(&[u32::MAX; 2], &vec![job; 8], 5), 6);
}

#[test]
fn a_fit_without_demands_or_resources_bounds_the_demands() {
    assert_eq!(fitted_bound(&[], &[], 0), 0);
    assert_eq!(fitted_bound(&[], &[vec![vec![]], vec![vec![]]], 1), 2);
    assert_eq!(fitted_bound(&[4], &[vec![], vec![vec![1]]], 0), 1);
    // A resource without capacity has no option that loads it.
    assert_eq!(fitted_bound(&[0, 3], &vec![vec![vec![0, 1]]; 5], 2), 3);
    let wide = vec![1; MAX_BOUND_RESOURCES + 1];
    assert!(matches!(
        SuffixBound::fit_above(&wide, &[], 0, 1),
        Err(BoundError::TooLarge)
    ));
}

/// The whole-problem bound of a grouped fit above a plan of `plan` demands.
fn grouped_bound(capacities: &[u32], families: &[Vec<Vec<u32>>], plan: u32) -> Option<u32> {
    let bound = SuffixBound::fit_grouped(capacities, families, plan, 1 << 20)?;
    Some(bound.bound(capacities, 0))
}

#[test]
fn a_grouped_fit_prices_equal_machines_alike() {
    // Four machines of 10 and 21 hold 40 and 84 units. At 4 units a job, the
    // first resource pays for ten of the fifteen jobs.
    let on = |machine: usize| {
        let mut option = vec![0; 8];
        option[2 * machine..][..2].copy_from_slice(&[4, 7]);
        option
    };
    let families = vec![(0..4).map(on).collect::<Vec<_>>(); 15];
    let capacities = [10, 21].repeat(4);
    assert_eq!(grouped_bound(&capacities, &families, 8), Some(10));
    let bound = SuffixBound::fit_grouped(&capacities, &families, 8, 1 << 20).unwrap();
    for machine in bound.multipliers().chunks(2) {
        assert_eq!(machine, &bound.multipliers()[..2]);
    }
}

#[test]
fn resources_look_equal_only_when_every_job_loads_them_alike() {
    let group = |capacities: &[u32], families: &[Vec<Vec<u32>>]| {
        resources_that_look_equal(capacities, families).0
    };
    let equal = vec![vec![vec![2, 0], vec![0, 2]], vec![vec![1, 0], vec![0, 1]]];
    assert_eq!(group(&[5, 5], &equal), [0, 0]);
    assert_eq!(group(&[5, 6], &equal), [0, 1]);
    let mut other_load = equal.clone();
    other_load[1][1][1] = 2;
    assert_eq!(group(&[5, 5], &other_load), [0, 1]);
    let mut barred = equal.clone();
    barred[1].pop();
    assert_eq!(group(&[5, 5], &barred), [0, 1]);
    // Equal sums of other loads.
    let other_split = vec![vec![vec![1, 2], vec![3, 2]]];
    assert_eq!(group(&[5, 5], &other_split), [0, 1]);
    // Two machines of two resources, whose capacities are all equal.
    let pairs = vec![vec![vec![2, 1, 0, 0], vec![0, 0, 2, 1]]];
    assert_eq!(group(&[5; 4], &pairs), [0, 1, 0, 1]);
    assert_eq!(grouped_bound(&[5, 6], &equal, 0), None);
    assert_eq!(grouped_bound(&[], &[], 0), None);
}

#[test]
fn resources_grouped_wrongly_still_give_a_valid_bound() {
    for seed in 0..90 {
        let kind = [Machines::Equal, Machines::NearlyEqual, Machines::Unequal][seed as usize % 3];
        let (capacities, families) = machine_problem(seed, kind);
        let optimum = brute_force_repairs(&capacities, &families) as u32;
        let mut state = seed;
        for _ in 0..4 {
            let count = 1 + split_mix(&mut state) as usize % capacities.len();
            let groups: Vec<usize> = (capacities.iter())
                .map(|_| split_mix(&mut state) as usize % count)
                .collect();
            for work in [1, 10_000] {
                let bound = SuffixBound::fit_in_groups(
                    &capacities,
                    &families,
                    &groups,
                    count,
                    optimum.saturating_sub(1),
                    work,
                )
                .unwrap();
                assert!(bound.bound(&capacities, 0) >= optimum, "{seed} {groups:?}");
                let replay = |plan| {
                    let (prices, denominator) = (bound.multipliers(), bound.denominator());
                    replay_exhaustion(&capacities, &families, plan, prices, denominator)
                };
                assert!(replay(optimum).is_ok());
                assert!(optimum == 0 || replay(optimum - 1).is_err());
            }
        }
    }
}

#[test]
fn a_grouped_fit_gives_up_when_capacities_together_pass_32_bits() {
    // Each machine holds three jobs of a third of it.
    for (capacity, bound) in [
        (u32::MAX / 2, Some(6)),
        (u32::MAX / 2 + 1, None),
        (u32::MAX, None),
    ] {
        let third = capacity / 3;
        let families = vec![vec![vec![third, 0], vec![0, third]]; 8];
        assert_eq!(grouped_bound(&[capacity; 2], &families, 5), bound);
    }
    // So do the loads of an option that does not fit.
    let families = vec![vec![vec![u32::MAX, u32::MAX]]; 2];
    assert_eq!(grouped_bound(&[1, 1], &families, 0), None);
}

#[test]
fn bounds_over_different_denominators_are_compared_exactly() {
    let families = vec![vec![vec![1]]; 4];
    let bound =
        |price, denominator| SuffixBound::over(&[price], denominator, &[3], &families).unwrap();
    // Prices of 1, 1/2 and 3/4 allow 3, 3 1/2 and 3 1/4 jobs.
    let (whole, half, more) = (bound(2, 2), bound(1, 2), bound(3, 4));
    assert!(whole.is_lower_than(&half, &[3]) && !half.is_lower_than(&whole, &[3]));
    assert!(more.is_lower_than(&half, &[3]) && whole.is_lower_than(&more, &[3]));
    assert!(!bound(1, 2).is_lower_than(&bound(2, 4), &[3]));
}

#[test]
fn a_search_counts_right_when_the_bound_passes_32_bits() {
    // Every demand is free, so all three fit. The price of the capacity alone
    // allows twice 2^32 demands.
    let families = vec![vec![vec![0_u32]]; 3];
    let capacities = [u32::MAX];
    let dual = LagrangianDual::from_multipliers(&[2 * DUAL_DENOMINATOR], &families).unwrap();
    assert_eq!(dual.bound(&capacities, 0), u32::MAX);
    let mut workspace = BoundWorkspace::new();
    prepare(&capacities, &families, &dual, &mut workspace);
    let nodes = search::<0, false>(&capacities, &dual, &mut workspace);
    let answer = finish(&capacities, &families, dual, &workspace, nodes);
    assert_eq!(answer.repaired_count(), 3);
}

#[test]
fn no_price_makes_a_replay_accept_a_plan_that_is_too_small() {
    // Three demands without a load all fit, whatever the prices.
    let families = vec![vec![vec![0_u32]]; 3];
    let prices = [
        (0, 1),
        (1, 1),
        (2, 1),
        (1 << 30, 1),
        (1024, 1024),
        (i64::MAX, 1),
        (i64::MAX, i64::MAX),
        (1, i64::MAX),
    ];
    for (price, denominator) in prices {
        let replay = |plan| replay_exhaustion(&[u32::MAX], &families, plan, &[price], denominator);
        for plan in 0..3 {
            let larger = plan + 1;
            let refused = Err(BoundReplayError::LargerPlan { larger, plan });
            assert_eq!(replay(plan), refused, "{price} / {denominator}");
        }
        assert!(replay(3).is_ok(), "{price} / {denominator}");
    }
}

#[test]
fn a_replay_refuses_prices_and_loads_that_state_no_bound() {
    let families = [vec![vec![1_u32]]];
    let refusal = |multipliers: &[i64], denominator, families: &[Vec<Vec<u32>>]| {
        replay_exhaustion(&[1], families, 1, multipliers, denominator).unwrap_err()
    };
    let dual = BoundReplayError::Dual;
    let wide = [vec![vec![1, 1]]];
    assert_eq!(
        refusal(&[1, 1], 1, &families),
        dual(BoundError::MultiplierWidth)
    );
    assert_eq!(
        refusal(&[-1], 1, &families),
        dual(BoundError::NegativeMultiplier)
    );
    assert_eq!(
        refusal(&[1], 0, &families),
        dual(BoundError::ArithmeticRange)
    );
    assert_eq!(refusal(&[1], 1, &wide), dual(BoundError::Malformed));
}

#[test]
fn a_replay_allocates_nothing_while_it_tries_plans() {
    let families = vec![vec![vec![3, 1], vec![1, 3]]; 8];
    let (tried, events) = ergodis_test_alloc::measure_allocations(|| {
        replay_exhaustion(&[10, 10], &families, 5, &[1, 1], 8).unwrap()
    });
    assert!(tried > 100);
    assert_eq!(events, Default::default());
}
