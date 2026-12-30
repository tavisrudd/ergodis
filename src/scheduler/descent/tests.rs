use super::super::tests::{brute_force_repairs, split_mix};
use super::super::{CountBoundReplay, ScheduleLimits, SuffixBound, WeightedParallelRepairResult};
use super::*;
use crate::scheduler_bound::BoundReplayError;

fn governor(max_work: u64) -> Governor {
    Governor::new(ScheduleLimits {
        max_work,
        timeout: None,
    })
}

/// Small random problems with their brute-force optimum and a count bound
/// that starts from no plan, at fitted prices, prices of zero or equal prices.
fn problems() -> impl Iterator<Item = (WeightedRepairProblem, CountBound, usize)> {
    (0..150_u64).map(|seed| {
        let mut state = seed;
        let mut below = |limit: u64| (split_mix(&mut state) % limit) as u32;
        let width = 1 + below(3) as usize;
        let capacities: Vec<u32> = (0..width).map(|_| 3 + below(10)).collect();
        let families: Vec<Vec<Vec<u32>>> = (0..7)
            .map(|_| {
                let options = 0..below(4);
                options
                    .map(|_| (0..width).map(|_| below(8)).collect())
                    .collect()
            })
            .collect();
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let kept = problem.materialize_families();
        let bound = match seed % 3 {
            0 => SuffixBound::fit_above(&capacities, &kept, 0, 200).unwrap(),
            share => {
                let prices = vec![(share as i64 - 1) * 400; width];
                SuffixBound::from_multipliers(&prices, &capacities, &kept).unwrap()
            }
        };
        let bound = CountBound {
            bound,
            order: Box::default(),
            plan: Box::default(),
        };
        let optimum = brute_force_repairs(&capacities, &families);
        (problem, bound, optimum)
    })
}

/// The answer that a finished `descent` gives.
fn answer(problem: &WeightedRepairProblem, descent: &Descent<'_>) -> WeightedParallelRepairResult {
    let mut answer = problem.plan_result(&descent.plan().unwrap_or_default(), 0, 1);
    answer.count_bound = descent.certificate();
    answer
}

#[test]
fn a_finished_descent_has_the_brute_force_optimum_and_replays() {
    let mut exhausted = 0;
    for (problem, bound, optimum) in problems() {
        let mut descent = Descent::new(&problem, &bound, 0);
        assert!(descent.run(u64::MAX, &mut governor(u64::MAX)).unwrap());
        let found = answer(&problem, &descent);
        assert_eq!(found.repaired_count(), optimum);
        let replay = problem.replay_count_bounds(&found).unwrap();
        assert!(matches!(
            replay,
            CountBoundReplay::ProvedOptimal { checks: 1.. }
        ));
        exhausted += u32::from(found.count_bound.exhausted != 0);
    }
    assert!(exhausted > 20);
}

#[test]
fn a_replay_finds_the_plan_that_a_smaller_one_hides() {
    let mut forged = 0;
    for (problem, bound, optimum) in problems() {
        let mut descent = Descent::new(&problem, &bound, 0);
        descent.run(u64::MAX, &mut governor(u64::MAX)).unwrap();
        let mut found = answer(&problem, &descent);
        if found.count_bound.exhausted == 0 || optimum == 0 {
            continue;
        }
        found.assignment = found.assignment[1..].into();
        let refused = problem.replay_count_bounds(&found);
        let plan = optimum as u32 - 1;
        let larger = optimum as u32;
        assert_eq!(refused, Err(BoundReplayError::LargerPlan { larger, plan }));
        forged += 1;
    }
    assert!(forged > 20);
}

#[test]
fn a_replay_of_the_original_options_agrees_with_brute_force() {
    for (problem, bound, optimum) in problems() {
        // Beside the compiled options, one that never fits and one that needs
        // more than another.
        let mut families = problem.materialize_families();
        for options in families.iter_mut().filter(|options| !options.is_empty()) {
            let more = options[0].iter().map(|load| load + 1).collect();
            options.push(more);
            options.push(vec![u32::MAX; problem.capacities.len()]);
        }
        let replay = |plan| {
            crate::scheduler_bound::replay_exhaustion(
                &problem.capacities,
                &families,
                plan,
                bound.bound.multipliers(),
                bound.bound.denominator(),
            )
        };
        let optimum = optimum as u32;
        assert!(replay(optimum).is_ok());
        for plan in 0..optimum {
            let refused = replay(plan).unwrap_err();
            assert!(
                matches!(refused, BoundReplayError::LargerPlan { larger, .. } if larger > plan)
            );
        }
    }
}

#[test]
fn a_descent_in_parts_ends_like_one_in_a_single_run() {
    for (problem, bound, _) in problems() {
        let mut whole = Descent::new(&problem, &bound, 0);
        let mut used = governor(u64::MAX);
        whole.run(u64::MAX, &mut used).unwrap();
        assert_eq!(used.used, whole.tried);
        let mut parts = Descent::new(&problem, &bound, 0);
        let mut sizes = vec![0];
        while !parts.run(3, &mut governor(u64::MAX)).unwrap() {
            sizes.push(parts.largest);
        }
        assert!(sizes.is_sorted());
        assert_eq!(parts.tried, whole.tried);
        assert_eq!(parts.plan(), whole.plan());
    }
}

#[test]
fn a_descent_stops_one_decision_past_the_work_limit() {
    for (problem, bound, _) in problems().take(40) {
        let mut whole = Descent::new(&problem, &bound, 0);
        whole.run(u64::MAX, &mut governor(u64::MAX)).unwrap();
        assert!(Descent::new(&problem, &bound, 0)
            .run(u64::MAX, &mut governor(whole.tried))
            .unwrap());
        for limit in 0..whole.tried.min(30) {
            let mut used = governor(limit);
            let mut descent = Descent::new(&problem, &bound, 0);
            assert!(descent.run(u64::MAX, &mut used).is_err());
            assert_eq!(used.used, limit + 1);
        }
    }
}

#[test]
fn a_raised_descent_only_looks_for_larger_plans() {
    for (problem, bound, optimum) in problems() {
        for plan in 0..=optimum {
            let mut descent = Descent::new(&problem, &bound, 0);
            descent.run(5, &mut governor(u64::MAX)).unwrap();
            descent.raise(plan);
            assert!(descent.run(u64::MAX, &mut governor(u64::MAX)).unwrap());
            assert_eq!(descent.largest as usize, optimum);
            if let Some(found) = descent.plan() {
                assert_eq!(found.len(), optimum);
            }
        }
    }
}

#[test]
fn a_descent_allocates_nothing_while_it_runs() {
    for (problem, bound, _) in problems().take(30) {
        let mut descent = Descent::new(&problem, &bound, 0);
        let mut governor = governor(u64::MAX);
        let (finished, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            descent.run(u64::MAX, &mut governor).unwrap()
        });
        assert!(finished);
        assert_eq!(events, Default::default());
    }
}
