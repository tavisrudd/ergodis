//! The plans of the sparse frontier when it keeps states that others dominate.

use super::super::plan_tree::tests::with_first_drop;
use super::super::room::tests::with_growths;
use super::super::tests::{brute_force_repairs, split_mix};
use super::super::*;
use super::*;
use crate::scheduler_dominance::tests::{with_comparison_budget, with_record_limit, with_refusals};

/// Small random problems, some of whose options load only some resources.
pub(in crate::scheduler) fn problems() -> impl Iterator<Item = (Vec<u32>, Vec<Vec<Vec<u32>>>)> {
    (0..400_u64).map(|seed| {
        let mut state = seed;
        let mut below = |limit: u64| (split_mix(&mut state) % limit) as u32;
        let width = 1 + below(3) as usize;
        let capacities = (0..width).map(|_| 4 + below(8)).collect();
        let families = (0..4 + below(4))
            .map(|_| {
                let options = 0..1 + below(3);
                options
                    .map(|_| (0..width).map(|_| below(5)).collect())
                    .collect()
            })
            .collect();
        (capacities, families)
    })
}

/// What is wrong with `answer`: a load above its capacity, or a plan whose
/// size is not `optimum`.
fn fault(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    answer: &WeightedParallelRepairResult,
    optimum: usize,
) -> Option<String> {
    let mut totals = vec![0_u64; capacities.len()];
    for choice in &answer.assignment {
        assert!(families[choice.demand as usize].contains(&choice.loads.to_vec()));
        for (total, &load) in totals.iter_mut().zip(&choice.loads) {
            *total += u64::from(load);
        }
    }
    let fits = (totals.iter().zip(capacities)).all(|(&total, &most)| total <= u64::from(most));
    let size = answer.assignment.len();
    (!fits || size != optimum)
        .then(|| format!("{size} of {optimum} jobs, loads {totals:?} within {capacities:?}"))
}

/// Whether each state of a layer is one that no other dominates, by comparing
/// every two states.
fn undominated(states: &[ScheduleState], loads: &[u32], width: usize) -> Vec<bool> {
    let row = |state: &ScheduleState| &loads[state.load_start as usize..][..width];
    let dominates = |left: &ScheduleState, right: &ScheduleState| {
        left.repairs >= right.repairs && row(left).iter().zip(row(right)).all(|(l, r)| l <= r)
    };
    let alone = |(index, state)| {
        let mut others = states
            .iter()
            .enumerate()
            .filter(|&(other, _)| other != index);
        !others.any(|(_, other)| dominates(other, state))
    };
    states.iter().enumerate().map(alone).collect()
}

/// The states with these loads and repairs, and their rows of loads.
fn layer(rows: impl IntoIterator<Item = (Vec<u32>, u32)>) -> (Vec<ScheduleState>, Vec<u32>) {
    let mut loads = Vec::new();
    let states = (0..).zip(rows).map(|(witness, (row, repairs))| {
        let load_start = loads.len() as u32;
        loads.extend(row);
        ScheduleState {
            load_start,
            witness,
            repairs,
            aux: NONE,
        }
    });
    (states.collect(), loads)
}

/// `count` or fewer states with different loads below `most`, and fewer than
/// `repairs` repairs.
fn random_layer(
    seed: u64,
    count: usize,
    width: usize,
    most: u64,
    repairs: u64,
) -> (Vec<ScheduleState>, Vec<u32>) {
    let mut state = seed;
    let mut below = |limit: u64| (split_mix(&mut state) % limit) as u32;
    let mut seen = std::collections::HashSet::new();
    let rows = (0..count).map(|_| ((0..width).map(|_| below(most)).collect(), below(repairs)));
    let rows: Vec<(Vec<u32>, u32)> = rows.collect();
    layer(rows.into_iter().filter(|(row, _)| seen.insert(row.clone())))
}

/// Checks the scan of one layer, and returns how many states it kept.
fn check_scan(name: &str, (states, loads): &(Vec<ScheduleState>, Vec<u32>), width: usize) -> usize {
    let kept = states.iter().zip(undominated(states, loads, width));
    let expected: Vec<u32> = kept
        .filter_map(|(state, keep)| keep.then_some(state.witness))
        .collect();
    // At most every two kept states, and each dropped one with every kept one.
    let (kept, dropped) = (expected.len(), states.len() - expected.len());
    let most = (kept * kept.saturating_sub(1) / 2 + dropped * kept) as u64;
    // With the rows of a large layer copied, and with the memory for it refused.
    let counts = [u32::MAX, 0].map(|growths| {
        let governor = &mut Governor::new(ScheduleLimits::UNLIMITED);
        let mut found = states.clone();
        let ((comparisons, events), _) = with_growths(growths, || {
            ergodis_test_alloc::measure_allocations(|| {
                keep_undominated_by_load(
                    &mut found,
                    loads,
                    width,
                    &mut Held::new(u64::MAX),
                    &mut Vec::new(),
                    governor,
                )
                .unwrap()
            })
        });
        assert_eq!(events, Default::default(), "{name}");
        let found: Vec<u32> = found.iter().map(|state| state.witness).collect();
        assert_eq!(found, expected, "{name}, {growths} growths");
        assert_eq!(comparisons, governor.used);
        comparisons
    });
    assert!(counts[0] == counts[1] && counts[0] <= most, "{name}");
    kept
}

#[test]
fn the_scan_keeps_what_no_other_state_dominates() {
    let (mut kept, mut all) = (0, 0);
    for seed in 0..2_000_u64 {
        let width = 1 + seed as usize % 6;
        let most = [3, 8, 100, 1 << 32][seed as usize / 6 % 4];
        let mut layer = random_layer(seed, 1 + seed as usize % 120, width, most, 4);
        if seed % 5 == 0 {
            // Places in the rows of states that were ruled out before.
            let mut place = 0;
            layer.0.retain(|_| {
                place += 1;
                place % 7 != 0
            });
        }
        kept += check_scan(&format!("seed {seed}"), &layer, width);
        all += layer.0.len();
    }
    assert!(kept > 10_000 && all - kept > 10_000, "{kept} of {all}");
}

#[test]
fn the_scan_keeps_the_same_states_at_the_edges() {
    const MAX: u32 = u32::MAX;
    // The first dominates no other. The sums of the rest are, in order, 2^32 + 1,
    // 2^32, 2^32 - 1, 2^32 - 1 and 2^32 - 2, and only the last is not dominated.
    let largest = [
        [0, MAX],
        [MAX, 2],
        [MAX, 1],
        [MAX, 0],
        [MAX - 1, 1],
        [MAX - 1, 0],
    ];
    let largest = layer(largest.map(|row| (row.to_vec(), 1)));
    assert_eq!(check_scan("sums at the largest value", &largest, 2), 2);
    // Every sum is above 2^32 - 1, and each state dominates those before it.
    let above = (0..40).rev().map(|load| (vec![MAX, load, MAX], 1));
    assert_eq!(check_scan("sums above it", &layer(above), 3), 1);
    assert_eq!(check_scan("no resource", &layer([(vec![], 0)]), 0), 1);
    assert_eq!(check_scan("no state", &layer([]), 2), 0);
    assert_eq!(check_scan("one state", &layer([(vec![3, 4], 1)]), 2), 1);
    let falling = (0..50).rev().map(|load| (vec![load], 2));
    assert_eq!(check_scan("one resource", &layer(falling), 1), 1);
    // More load and more repairs: no state dominates another.
    let rising = (0..50).map(|load| (vec![load], load));
    assert_eq!(
        check_scan("one resource, more repairs", &layer(rising), 1),
        50
    );
    check_scan("equal repairs", &random_layer(1, 200, 3, 9, 1), 3);
    let (states, mut loads) = random_layer(2, 300, 3, 90, 3);
    loads.chunks_mut(3).for_each(|row| row[1] = 0);
    let mut seen = std::collections::HashSet::new();
    let rows = states.iter().zip(loads.chunks(3));
    let rows = rows.filter(|(_, row)| seen.insert(row.to_vec()));
    let idle = layer(rows.map(|(state, row)| (row.to_vec(), state.repairs)));
    check_scan("a resource without load", &idle, 3);
    // 3,000 states that add up to 3,000, and 1,500 with one unit more than one
    // of them, all in mixed order.
    let mixed = (0..4_500_u32).map(|place| place * 1_009 % 4_500);
    let large = mixed.map(|place| match place.checked_sub(3_000) {
        None => (vec![place, 3_000 - place], 1),
        Some(above) => (vec![2 * above + 1, 3_000 - 2 * above], 1),
    });
    assert_eq!(check_scan("thousands of states", &layer(large), 2), 3_000);
}

#[test]
fn a_plan_fits_when_memory_for_records_is_refused() {
    // The sixth job loads only the second resource. The least loads of the
    // others on the first are 5, 4, 1, 2 and 2. Any five of the six jobs need
    // at least 4 + 1 + 2 + 2 = 9 of its 6 units, so four is the most. The last
    // four fit, at loads of 5 and 13.
    let capacities = [6, 16];
    let families = vec![
        vec![vec![5, 4]],
        vec![vec![4, 3]],
        vec![vec![1, 1]],
        vec![vec![2, 5], vec![3, 5], vec![4, 2]],
        vec![vec![2, 2], vec![3, 0], vec![2, 5]],
        vec![vec![0, 5]],
    ];
    let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
    let (refused, refusals) = with_refusals(u64::MAX, || problem.solve().unwrap());
    assert!(refusals > 0);
    let full = with_record_limit(0, || problem.solve().unwrap());
    assert!(full.dominance.witness_capacity_exhausted > 0);
    for answer in [refused, full] {
        assert_eq!(fault(&capacities, &families, &answer, 4), None);
    }
}

#[test]
fn a_spent_comparison_budget_changes_no_plan() {
    a_spent_comparison_budget_changes_no_plan_here();
    // The same with dead plan nodes dropped as soon as there are a few.
    let (_, drops) = with_first_drop(4, a_spent_comparison_budget_changes_no_plan_here);
    assert!(drops > 300, "{drops}");
}

fn a_spent_comparison_budget_changes_no_plan_here() {
    let mut spent = 0;
    let mut faults = Vec::new();
    for (seed, (capacities, families)) in problems().enumerate() {
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let optimum = brute_force_repairs(&capacities, &families);
        for budget in [0, 1, 2, 5] {
            let answer = with_comparison_budget(budget, || problem.solve().unwrap());
            spent += answer.dominance.budget_exhausted;
            assert_eq!(answer.dominance.witness_capacity_exhausted, 0);
            if let Some(fault) = fault(&capacities, &families, &answer, optimum) {
                faults.push(format!("budget {budget}, seed {seed}: {fault}"));
            }
        }
    }
    assert!(spent > 1_000, "{spent}");
    let first = &faults[..faults.len().min(8)];
    assert!(faults.is_empty(), "{} faults: {first:#?}", faults.len());
}

/// Stages that leave the solve to the frontier.
pub(in crate::scheduler) const SHORT: Stages = Stages {
    first: 1,
    target: 1,
    share: u64::MAX,
    rest: 1,
};

#[test]
fn a_full_pool_of_deletion_records_changes_no_plan() {
    a_full_pool_of_deletion_records_changes_no_plan_here();
    // The same with dead plan nodes dropped as soon as there are a few.
    let (_, drops) = with_first_drop(4, a_full_pool_of_deletion_records_changes_no_plan_here);
    assert!(drops > 300, "{drops}");
}

fn a_full_pool_of_deletion_records_changes_no_plan_here() {
    let mut full = 0;
    let mut faults = Vec::new();
    for (seed, (capacities, families)) in problems().enumerate() {
        let plain = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let clamped = (plain.clone()).with_dominance_mode(DominanceMode::ClampedSuffix);
        let bounded = plain.clone().with_count_bound();
        // The plan made before the search is seldom improved on, and then
        // hides what the frontier finds.
        let mut bare = bounded.clone();
        bare.count_bound.as_mut().unwrap().plan = Box::default();
        let optimum = brute_force_repairs(&capacities, &families);
        for (name, problem) in [
            ("plain", &plain),
            ("clamped", &clamped),
            ("bounded", &bounded),
            ("bounded without a plan", &bare),
        ] {
            let mut check = |room: String, answer: WeightedParallelRepairResult| {
                full += answer.dominance.witness_capacity_exhausted;
                if let Some(fault) = fault(&capacities, &families, &answer, optimum) {
                    faults.push(format!("{name}, {room}, seed {seed}: {fault}"));
                }
            };
            for limit in [0, 1, 3, 10, usize::MAX] {
                let answer = with_record_limit(limit, || problem.solve().unwrap());
                check(format!("room for {limit}"), answer);
            }
            // Memory refused to every buffer that can do without it, and to
            // every other one.
            for refusals in [u64::MAX, u64::MAX / 3] {
                let (answer, _) = with_refusals(refusals, || problem.solve().unwrap());
                check(format!("refusals {refusals:x}"), answer);
            }
        }
    }
    assert!(full > 1_000, "{full}");
    let first = &faults[..faults.len().min(8)];
    assert!(faults.is_empty(), "{} faults: {first:#?}", faults.len());
}

#[test]
fn a_stop_out_of_records_leaves_a_plan_that_fits() {
    a_stop_out_of_records_leaves_a_plan_that_fits_here();
    // The same with dead plan nodes dropped as soon as there are a few.
    let (_, drops) = with_first_drop(4, a_stop_out_of_records_leaves_a_plan_that_fits_here);
    assert!(drops > 300, "{drops}");
}

fn a_stop_out_of_records_leaves_a_plan_that_fits_here() {
    let (mut stops, mut faults) = (0, 0);
    for (capacities, families) in problems() {
        let plain = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let mut bounded = plain.clone().with_count_bound();
        bounded.count_bound.as_mut().unwrap().plan = Box::default();
        let optimum = brute_force_repairs(&capacities, &families);
        for problem in [&plain, &bounded] {
            for max_work in [10, 30, 60, 100, 200, 400] {
                let mut governor = Governor::new(ScheduleLimits {
                    max_work,
                    timeout: None,
                });
                let storage = &mut SparseRepairStorage::default();
                let answer = with_record_limit(0, || {
                    problem.solve_sparse_in_stages::<true>(storage, &mut governor, SHORT)
                });
                if answer.is_ok() {
                    continue;
                }
                let stop = governor.best.unwrap();
                let mut totals = vec![0_u64; capacities.len()];
                for choice in &stop.assignment {
                    for (total, &load) in totals.iter_mut().zip(&choice.loads) {
                        *total += u64::from(load);
                    }
                }
                let fits = (totals.iter().zip(&capacities))
                    .all(|(&total, &most)| total <= u64::from(most));
                stops += 1;
                faults += u32::from(!fits || stop.assignment.len() > optimum);
            }
        }
    }
    assert!(stops > 500, "{stops}");
    assert_eq!(faults, 0);
}

#[test]
fn a_stop_counts_only_plans_that_it_had_the_memory_to_collect() {
    let (mut stops, mut larger) = (0, 0);
    for (capacities, families) in problems() {
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        for max_work in [10, 30, 60, 100, 200, 400] {
            let limits = ScheduleLimits {
                max_work,
                timeout: None,
            };
            let stop = |refusals| {
                let mut governor = Governor::new(limits);
                // As without a limit on the work, which stops for want of any room.
                governor.repeats = false;
                let storage = &mut SparseRepairStorage::default();
                let (answer, _) = with_refusals(refusals, || {
                    problem.solve_sparse_with_storage::<false>(storage, &mut governor)
                });
                let size = governor.best.map_or(0, |best| best.assignment.len());
                answer.is_err().then_some((governor.counted, size))
            };
            for (counted, size) in [0, u64::MAX].into_iter().filter_map(stop) {
                stops += 1;
                larger += u32::from(counted.is_some_and(|counted| counted as usize > size));
            }
        }
    }
    assert!(stops > 1_000, "{stops}");
    assert_eq!(larger, 0);
}

/// The first of the longest plans that end in each layer, with its length, by
/// going through all nodes.
fn longest_by_layer(problem: &WeightedRepairProblem, nodes: &[PlanNode]) -> Vec<LayerPlan> {
    let mut longest: Vec<(u32, LayerPlan)> = Vec::new();
    for (index, node) in (0..).zip(nodes) {
        let demand = problem.demand_of(node.option);
        let plan = LayerPlan {
            node: index,
            counted: chain(nodes, index).count() as u32,
        };
        match longest.last_mut() {
            Some((last, longest)) if *last == demand => {
                if plan.counted > longest.counted {
                    *longest = plan;
                }
            }
            _ => longest.push((demand, plan)),
        }
    }
    longest.into_iter().map(|(_, plan)| plan).collect()
}

#[test]
fn a_stopped_search_lists_the_longest_plan_of_each_layer() {
    let (mut layers, mut refused) = (0, 0);
    for (capacities, families) in problems() {
        let plain = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let bounded = plain.clone().with_count_bound();
        for problem in [&plain, &bounded] {
            for (max_work, records) in [(30, usize::MAX), (100, 0), (300, 0), (400, 3)] {
                // The first growth of a search is that of the list.
                let [listed, unlisted] = [0, 1].map(|refusals| {
                    let mut governor = Governor::new(ScheduleLimits {
                        max_work,
                        timeout: None,
                    });
                    // As without a limit on the work, which stops for want of the list.
                    governor.repeats = false;
                    let mut storage = SparseRepairStorage::default();
                    let answer = with_refusals(refusals, || {
                        with_record_limit(records, || {
                            problem.solve_sparse_with_storage::<false>(&mut storage, &mut governor)
                        })
                    });
                    (answer.0.is_err(), governor, storage)
                });
                assert_eq!(listed.0, unlisted.0);
                if !listed.0 {
                    continue;
                }
                let FinishedPlans {
                    nodes,
                    layers: list,
                } = listed.2.plans.finished();
                // The nodes of the layer that was stopped are not listed.
                let expected = longest_by_layer(problem, nodes);
                assert_eq!(list, &expected[..list.len()]);
                assert!(expected.len() <= list.len() + 1);
                layers += list.len();
                // Without room for the list, the largest plan is still there.
                let alone = unlisted.2.plans.finished().layers;
                assert!(alone.len() == usize::from(!list.is_empty()));
                assert_eq!(unlisted.1.counted, listed.1.counted);
                let size = |governor: &Governor| governor.best.as_ref().unwrap().assignment.len();
                let largest = list.iter().map(|plan| plan.counted as usize).max();
                assert!(size(&unlisted.1) >= largest.unwrap_or(0));
                refused += u32::from(largest.is_some());
            }
        }
    }
    assert!(layers > 1_000 && refused > 300, "{layers} {refused}");
}

#[test]
fn moving_the_nodes_in_place_keeps_what_each_state_holds() {
    // Nodes 2 to 6 are the layer. By place: an old state improved last, one
    // that was not, a new state improved once, a deleted one, and a new one.
    let node = |option| PlanNode { parent: 1, option };
    let state = |witness| ScheduleState {
        load_start: 0,
        witness,
        repairs: 2,
        aux: 0,
    };
    for (held, dominated, order) in [
        (vec![6, 0, 5, 4], true, vec![4, 0, 3, 2]),
        (vec![0, 4, 5], false, vec![0, 2, 3]),
        (vec![5, 3, 6], true, vec![3, 2, 4]),
        (vec![5, 3, 6], false, vec![2, 3, 4]),
        (vec![6], true, vec![2]),
        (vec![1, 0], true, vec![1, 0]),
    ] {
        let mut states: Vec<_> = held.iter().map(|&witness| state(witness)).collect();
        let mut plans = PlanTree::default();
        plans.begin(1, false).unwrap();
        plans.nodes.extend((0..7).map(node));
        plans.finish_layer(&mut states, 2, dominated.then_some(&mut Vec::new()));
        let witnesses = &plans.nodes;
        let now: Vec<u32> = states.iter().map(|state| state.witness).collect();
        assert_eq!(now, order);
        let options = now
            .iter()
            .map(|&witness| witnesses[witness as usize].option);
        assert_eq!(options.collect::<Vec<_>>(), held);
        let kept = held.iter().filter(|&&witness| witness >= 2).count();
        assert_eq!(witnesses.len(), 2 + kept);
    }
}

#[test]
fn additive_load_fingerprint_matches_materialized_transition() {
    let left = [3_u32, 1, 4, 1, 5, 9, 2, 6];
    let right = [5_u32, 3, 5, 8, 9, 7, 9, 3];
    let sum = std::array::from_fn::<_, 8, _>(|index| left[index] + right[index]);
    let weights = (0..left.len()).map(load_hash_weight).collect::<Vec<_>>();
    assert_eq!(
        fingerprint_load(&sum, 0, &weights),
        fingerprint_load(&left, 0, &weights).wrapping_add(fingerprint_load(&right, 0, &weights))
    );
}
