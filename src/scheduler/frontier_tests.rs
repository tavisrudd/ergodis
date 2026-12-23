//! The plans of the sparse frontier when it keeps states that others dominate.

use super::tests::{brute_force_repairs, split_mix};
use super::*;
use crate::scheduler_dominance::tests::with_record_limit;

/// Small random problems, some of whose options load only some resources.
fn problems() -> impl Iterator<Item = (Vec<u32>, Vec<Vec<Vec<u32>>>)> {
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

#[test]
fn a_plan_fits_without_room_for_records() {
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
    let full = with_record_limit(0, || problem.solve().unwrap());
    assert!(full.dominance.witness_capacity_exhausted > 0);
    assert_eq!(fault(&capacities, &families, &full, 4), None);
}

#[test]
fn a_full_pool_of_deletion_records_changes_no_plan() {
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
        }
    }
    assert!(full > 1_000, "{full}");
    let first = &faults[..faults.len().min(8)];
    assert!(faults.is_empty(), "{} faults: {first:#?}", faults.len());
}
