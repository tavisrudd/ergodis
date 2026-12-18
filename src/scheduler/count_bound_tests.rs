use super::backend_tests::{adaptive_counts, one_slot_jobs};
use super::tests::{brute_force_repairs, split_mix};
use super::*;

fn random_families(
    state: &mut u64,
    resources: usize,
    demands: usize,
    options: usize,
    maximum_load: u64,
) -> Vec<Vec<Vec<u32>>> {
    (0..demands)
        .map(|_| {
            (0..options)
                .map(|_| {
                    (0..resources)
                        .map(|_| (split_mix(state) % maximum_load) as u32)
                        .collect()
                })
                .collect()
        })
        .collect()
}

/// Small random problems with the count bound on, as (capacities, families,
/// problem).
fn bounded_problems() -> impl Iterator<Item = (Vec<u32>, Vec<Vec<Vec<u32>>>, WeightedRepairProblem)>
{
    (0..240_u64).map(|seed| {
        let mut state = seed;
        let resources = 1 + (seed % 4) as usize;
        let demands = 3 + (seed % 6) as usize;
        let options = 1 + (seed % 3) as usize;
        let capacities = (0..resources)
            .map(|_| 2 + (split_mix(&mut state) % 9) as u32)
            .collect::<Vec<_>>();
        let families = random_families(&mut state, resources, demands, options, 7);
        let problem = WeightedRepairProblem::from_families(&capacities, &families)
            .unwrap()
            .with_count_bound();
        (capacities, families, problem)
    })
}

#[test]
fn count_bound_pruning_keeps_the_brute_force_optimum() {
    let mut pruned = 0;
    for (capacities, families, problem) in bounded_problems() {
        assert!(problem.count_bound_enabled());
        let answer = problem.solve().unwrap();
        assert_eq!(
            answer.repaired_count(),
            brute_force_repairs(&capacities, &families)
        );
        assert!(answer
            .total_loads
            .iter()
            .zip(&capacities)
            .all(|(&load, &capacity)| load <= u64::from(capacity)));
        let records = answer.count_bound.witnesses.len() as u64;
        assert_eq!(problem.replay_count_bounds(&answer), Ok(records));
        pruned += records;
    }
    assert!(pruned > 0);
}

#[test]
fn without_the_count_bound_the_sparse_search_is_unchanged() {
    for (capacities, families, bounded) in bounded_problems().take(60) {
        let plain = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        assert!(!plain.count_bound_enabled());
        let answer = plain.solve().unwrap();
        assert_eq!(answer.count_bound, CountBoundCertificate::default());
        assert_eq!(plain.replay_count_bounds(&answer), Ok(0));
        assert_eq!(
            bounded.solve().unwrap().repaired_count(),
            answer.repaired_count()
        );
    }
}

/// A solve whose records include a deletion with a positive bound.
fn solve_with_a_positive_bound() -> (WeightedRepairProblem, WeightedParallelRepairResult, usize) {
    for (_, _, problem) in bounded_problems() {
        let answer = problem.solve().unwrap();
        let position = answer
            .count_bound
            .witnesses
            .iter()
            .position(|witness| witness.bound > 0);
        if let Some(position) = position {
            return (problem, answer, position);
        }
    }
    panic!("no deletion with a positive bound");
}

#[test]
fn a_tampered_count_bound_record_fails_replay() {
    let (problem, answer, index) = solve_with_a_positive_bound();
    let width = problem.capacities.len();
    let demands = problem.families.len() as u32;
    let assigned = answer.repaired_count() as u32;
    let replay = |tamper: &dyn Fn(&mut WeightedParallelRepairResult)| {
        let mut forged = answer.clone();
        tamper(&mut forged);
        problem.replay_count_bounds(&forged).unwrap_err()
    };
    let edit = |change: &dyn Fn(&mut BoundWitness)| {
        replay(&|result| {
            let mut witnesses = result.count_bound.witnesses.to_vec();
            change(&mut witnesses[index]);
            result.count_bound.witnesses = witnesses.into();
        })
    };
    let pool = answer.count_bound.loads.len() as u32;
    assert_eq!(
        edit(&|w| w.load_start = pool),
        BoundReplayError::LoadsOutOfRange { index }
    );
    let start = answer.count_bound.witnesses[index].load_start as usize;
    let capacity = problem.capacities[0];
    assert_eq!(
        replay(&|result| {
            let mut loads = result.count_bound.loads.to_vec();
            loads[start] = capacity + 1;
            result.count_bound.loads = loads.into();
        }),
        BoundReplayError::OverCapacity {
            index,
            coordinate: 0
        }
    );
    assert_eq!(
        edit(&|w| w.next_demand = demands + 1),
        BoundReplayError::DemandOutOfRange {
            index,
            next_demand: demands + 1
        }
    );
    let bound = answer.count_bound.witnesses[index].bound;
    assert_eq!(
        edit(&|w| w.bound -= 1),
        BoundReplayError::BoundUnderstated {
            index,
            claimed: bound - 1,
            replayed: bound
        }
    );
    assert_eq!(
        edit(&|w| w.repairs = assigned),
        BoundReplayError::CanBeatPlan {
            index,
            reach: u64::from(assigned + bound),
            plan: assigned
        }
    );
    assert_eq!(
        replay(&|result| {
            let mut multipliers = result.count_bound.multipliers.to_vec();
            multipliers[width - 1] = -1;
            result.count_bound.multipliers = multipliers.into();
        }),
        BoundReplayError::Dual(BoundError::NegativeMultiplier)
    );
    assert_eq!(
        replay(&|result| {
            let mut order = result.count_bound.order.to_vec();
            order[0] = order[1];
            result.count_bound.order = order.into();
        }),
        BoundReplayError::OrderNotPermutation
    );
    assert_eq!(
        replay(&|result| {
            let mut assignment = result.assignment.to_vec();
            assignment.push(assignment[0].clone());
            result.assignment = assignment.into();
        }),
        BoundReplayError::Plan(BoundError::DemandReused)
    );
}

#[test]
fn warm_count_bound_frontier_allocates_nothing_in_solve_layers() {
    let (problem, _, _) = solve_with_a_positive_bound();
    let mut workspace = WeightedRepairWorkspace::new();
    let expected = problem.solve_sparse_with_workspace(&mut workspace).unwrap();
    let (answer, events) = ergodis_test_alloc::measure_allocations(|| {
        problem.solve_sparse_with_workspace(&mut workspace).unwrap()
    });
    assert_eq!(answer, expected);
    assert_eq!(answer.count_bound, expected.count_bound);
    assert_eq!(events, Default::default());
}

#[test]
fn count_bound_solves_honour_the_work_limit_and_stop_with_a_fitting_plan() {
    let mut searched = 0;
    for (capacities, _, problem) in bounded_problems().step_by(7) {
        let mut workspace = WeightedRepairWorkspace::new();
        let unlimited = ScheduleLimits {
            max_work: u64::MAX,
            timeout: None,
        };
        let expected = problem
            .solve_adaptive_limited_with_workspace(&mut workspace, unlimited)
            .unwrap();
        let work = expected.work();
        let exact = ScheduleLimits {
            max_work: work,
            timeout: None,
        };
        let answer = problem
            .solve_adaptive_limited_with_workspace(&mut workspace, exact)
            .unwrap();
        assert_eq!((answer.work(), &answer), (work, &expected));
        if problem.first_fit_is_optimal() {
            assert_eq!(solve_within(&problem, 0), Ok(expected));
            continue;
        }
        searched += 1;
        let short = ScheduleLimits {
            max_work: work - 1,
            timeout: None,
        };
        assert_eq!(
            problem.solve_adaptive_limited_with_workspace(&mut workspace, short),
            Err(SchedulerError::Refused(Refusal::capacity(
                Resource::Work,
                work - 1
            )))
        );
        let plan = workspace.plan_before_stop().unwrap();
        assert!(plan.assignment.len() <= expected.repaired_count());
        let mut totals = vec![0_u64; capacities.len()];
        for choice in plan.assignment.iter() {
            for (total, &load) in totals.iter_mut().zip(choice.loads.iter()) {
                *total += u64::from(load);
            }
        }
        assert!(totals
            .iter()
            .zip(&capacities)
            .all(|(&total, &capacity)| total <= u64::from(capacity)));
    }
    assert!(searched > 0);
}

#[test]
fn a_result_without_records_checks_beyond_the_bound_limits() {
    // Sixty-five resources are more than a bound can be fitted for, so the
    // search runs without one, and its result has no records to rebuild a
    // bound for.
    let families = vec![vec![vec![1_u32; 65]], vec![vec![2_u32; 65]]];
    let problem = WeightedRepairProblem::from_families(&[2; 65], &families)
        .unwrap()
        .with_count_bound();
    assert!(!problem.count_bound_enabled());
    let answer = problem.solve().unwrap();
    assert_eq!(answer.repaired_count(), 1);
    assert_eq!(problem.replay_count_bounds(&answer), Ok(0));
}

#[test]
fn a_plan_naming_a_job_outside_the_problem_fails_replay() {
    let (problem, answer, _) = solve_with_a_positive_bound();
    let jobs = problem.families.len();
    let mut forged = answer.clone();
    let mut assignment = forged.assignment.to_vec();
    assignment[0].demand = jobs as u32;
    forged.assignment = assignment.into();
    assert_eq!(
        problem.replay_count_bounds(&forged),
        Err(BoundReplayError::UnknownJob {
            demand: jobs as u32,
            jobs
        })
    );
}

/// 120 jobs of two options on six capacities of 150, loads from 1 to 20: the
/// bound cannot close the gap between the first plans and the optimum soon,
/// so the search runs for many seconds.
fn slow_bounded_problem() -> (Vec<u32>, WeightedRepairProblem) {
    let mut state = 0x5eed_u64;
    let families = (0..120)
        .map(|_| {
            (0..2)
                .map(|_| {
                    (0..6)
                        .map(|_| (split_mix(&mut state) % 20) as u32 + 1)
                        .collect()
                })
                .collect()
        })
        .collect::<Vec<Vec<Vec<u32>>>>();
    let capacities = vec![150; 6];
    let problem = WeightedRepairProblem::from_families(&capacities, &families)
        .unwrap()
        .with_count_bound();
    (capacities, problem)
}

#[test]
fn a_long_count_bound_solve_stops_at_its_timeout_with_a_fitting_plan() {
    let (capacities, problem) = slow_bounded_problem();
    assert!(problem.count_bound_enabled());
    let timeout = Duration::from_millis(200);
    let limits = ScheduleLimits {
        max_work: u64::MAX,
        timeout: Some(timeout),
    };
    let mut workspace = WeightedRepairWorkspace::new();
    let started = Instant::now();
    let answer = problem.solve_adaptive_limited_with_workspace(&mut workspace, limits);
    let elapsed = started.elapsed();
    assert!(
        matches!(
            answer,
            Err(SchedulerError::Refused(Refusal::Capacity {
                resource: Resource::WallTime,
                ..
            }))
        ),
        "{answer:?}"
    );
    // A stop comes within one charged block of the limit; allow for a slow,
    // shared test machine.
    assert!(elapsed < timeout * 10, "{elapsed:?}");
    let plan = workspace.plan_before_stop().unwrap();
    assert!(!plan.assignment.is_empty());
    let mut totals = vec![0_u64; capacities.len()];
    for choice in plan.assignment.iter() {
        for (total, &load) in totals.iter_mut().zip(choice.loads.iter()) {
            *total += u64::from(load);
        }
    }
    assert!(totals
        .iter()
        .zip(&capacities)
        .all(|(&total, &capacity)| total <= u64::from(capacity)));
}

/// The adaptive solve of `problem` within `max_work`.
fn solve_within(
    problem: &WeightedRepairProblem,
    max_work: u64,
) -> Result<WeightedParallelRepairResult, SchedulerError> {
    let limits = ScheduleLimits {
        max_work,
        timeout: None,
    };
    problem.solve_adaptive_limited_with_workspace(&mut WeightedRepairWorkspace::new(), limits)
}

#[test]
fn a_first_fit_plan_of_every_job_is_the_answer_without_a_search() {
    // As many people as jobs or more, so every job gets one. The search
    // spaces are 2^24 and 2^100 loads.
    for (people, jobs) in [(24, 24), (60, 3), (100, 5)] {
        let (capacities, families) = one_slot_jobs(people, jobs);
        let problem = WeightedRepairProblem::from_families(&capacities, &families)
            .unwrap()
            .with_count_bound();
        // Up to 64 resources can have a bound, and a record.
        let fitted = people <= 64;
        assert_eq!(problem.count_bound_enabled(), fitted);
        // Each job passes the people that earlier jobs took.
        let work = (jobs * (jobs + 1) / 2) as u64 + u64::from(fitted);
        // A plan known to be optimal is the answer under any limit.
        let answer = solve_within(&problem, 0).unwrap();
        assert!(answer.complete());
        assert_eq!((answer.repaired_count(), answer.work()), (jobs, work));
        assert_eq!(
            problem.replay_count_bounds(&answer),
            Ok(u64::from(fitted)),
            "{people} {jobs}"
        );
    }
}

#[test]
fn a_first_fit_plan_leaves_out_only_jobs_without_a_fitting_option() {
    let families = vec![vec![vec![2]], vec![vec![1]], vec![]];
    let problem = WeightedRepairProblem::from_families(&[1], &families)
        .unwrap()
        .with_count_bound();
    let answer = solve_within(&problem, u64::MAX).unwrap();
    assert_eq!(*answer.unmatched_demands, [0, 2]);
    assert_eq!(answer.count_bound.witnesses.len(), 1);
    assert_eq!(problem.replay_count_bounds(&answer), Ok(1));
}

#[test]
fn the_record_of_a_first_fit_answer_rejects_a_smaller_plan() {
    // Two units of capacity for three jobs of one unit each.
    let problem = WeightedRepairProblem::from_families(&[2], &vec![vec![vec![1]]; 3])
        .unwrap()
        .with_count_bound();
    let answer = solve_within(&problem, u64::MAX).unwrap();
    assert_eq!(answer.repaired_count(), 2);
    assert_eq!(answer.count_bound.witnesses.len(), 1);
    assert_eq!(problem.replay_count_bounds(&answer), Ok(1));
    let mut forged = answer.clone();
    forged.assignment = forged.assignment[..1].into();
    assert_eq!(
        problem.replay_count_bounds(&forged),
        Err(BoundReplayError::CanBeatPlan {
            index: 0,
            reach: 2,
            plan: 1
        })
    );
}

#[test]
fn adaptive_solves_with_the_count_bound_match_brute_force() {
    let (mut first_fit, mut searched) = (0, 0);
    for (capacities, families, problem) in bounded_problems().step_by(7) {
        let expected = brute_force_repairs(&capacities, &families);
        assert!(adaptive_counts(&problem)
            .iter()
            .all(|&count| count == expected));
        match problem.first_fit_answer() {
            Some(answer) => {
                assert_eq!(answer.repaired_count(), expected);
                first_fit += 1;
            }
            None => searched += 1,
        }
    }
    assert!(first_fit > 0 && searched > 0);
}

#[test]
fn a_problem_without_capacities_or_jobs_is_answered_under_any_limit() {
    let empty: (&[u32], Vec<Vec<Vec<u32>>>) = (&[], vec![]);
    for (capacities, families, assigned) in [
        (empty.0, empty.1, 0),
        (&[2, 1], vec![], 0),
        (&[2, 1], vec![vec![]], 0),
        // An option without loads needs no capacity.
        (&[], vec![vec![vec![]], vec![vec![]]], 2),
    ] {
        let problem = WeightedRepairProblem::from_families(capacities, &families)
            .unwrap()
            .with_adaptive_count_bound();
        let answer = solve_within(&problem, 0).unwrap();
        assert_eq!(answer.repaired_count(), assigned);
        assert_eq!(problem.replay_count_bounds(&answer), Ok(1));
    }
}

#[test]
fn a_bound_is_fitted_for_the_dense_backend_only_beside_a_large_search() {
    // Each person has room for one job of two units and one unit to spare, so
    // first fit leaves jobs out, and the units in all have room for more.
    let fitted = |people: usize, jobs: usize| {
        let (mut capacities, mut families) = one_slot_jobs(people, jobs);
        capacities.fill(3);
        families
            .iter_mut()
            .flatten()
            .flatten()
            .for_each(|load| *load *= 2);
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        assert_eq!(
            problem.recommended_backend(),
            WeightedSchedulerBackend::DenseLattice
        );
        assert!(problem.clone().with_count_bound().count_bound_enabled());
        problem.with_adaptive_count_bound().count_bound_enabled()
    };
    // 4^3 loads pay for no round of fitting 6 * 3 * 3 products.
    assert!(!fitted(3, 6));
    // The graded shell of the largest problem has enough loads to pay, at one
    // eighth, for 16 rounds of 12 * 11 * 11 products.
    assert!(fitted(11, 12));
}

/// Checks that the problem is answered without a search, with `assigned` jobs
/// and a record that replays.
fn assert_first_fit(capacities: &[u32], families: &[Vec<Vec<u32>>], assigned: usize) {
    let problem = WeightedRepairProblem::from_families(capacities, families).unwrap();
    for problem in [
        problem.clone().with_count_bound(),
        problem.with_adaptive_count_bound(),
    ] {
        let answer = solve_within(&problem, 0).unwrap();
        assert_eq!(answer.repaired_count(), assigned);
        assert_eq!(answer.count_bound.witnesses.len(), 1);
        assert_eq!(problem.replay_count_bounds(&answer), Ok(1));
    }
}

#[test]
fn more_jobs_than_room_are_answered_by_counting_units() {
    // One slot for each person.
    let (capacities, families) = one_slot_jobs(24, 30);
    assert_first_fit(&capacities, &families, 24);
    // Jobs of 3 units fill the capacity; a third is no multiple of 1/4096.
    assert_first_fit(&[9], &vec![vec![vec![3]]; 5], 3);
    assert_first_fit(&[3 * 1_020], &vec![vec![vec![3]]; 1_024], 1_020);
    // Unequal sizes of at least 2 units: at most 4 fit in 8 units, and the
    // four jobs of 2 units do.
    let sizes = [2, 5, 2, 3, 2, 4, 2].map(|size| vec![vec![size]]);
    assert_first_fit(&[8], &sizes, 4);
    // Two machines with 8 units of memory each share 8 processors. Every job
    // takes a processor, so 8 fit; all the units in pairs would allow 12.
    let job = vec![vec![1, 1, 0], vec![1, 0, 1]];
    assert_first_fit(&[8, 8, 8], &vec![job; 10], 8);
    // Capacities whose sum passes 32 bits: 2^32 - 1 is 3 * 1431655765.
    let third = 1_431_655_765;
    let job = vec![vec![third, 0], vec![0, third]];
    assert_first_fit(&[u32::MAX; 2], &vec![job; 8], 6);
    // A resource that no option loads does not count as room.
    assert_first_fit(&[2, u32::MAX], &vec![vec![vec![1, 0]]; 4], 2);
}

#[test]
fn the_lightest_first_plan_meets_a_bound_that_demand_order_misses() {
    // Demand order places the job of 4 units and one of 2; the three of 2
    // fill the 6 units.
    let families = [4, 2, 2, 2].map(|size| vec![vec![size]]);
    assert_first_fit(&[6], &families, 3);
}

#[test]
fn a_tampered_denominator_fails_replay() {
    let problem = WeightedRepairProblem::from_families(&[9], &vec![vec![vec![3]]; 5])
        .unwrap()
        .with_adaptive_count_bound();
    let answer = solve_within(&problem, 0).unwrap();
    let replay = |denominator| {
        let mut forged = answer.clone();
        forged.count_bound.denominator = denominator;
        problem.replay_count_bounds(&forged)
    };
    // At a price of 1/4 a job of 3 units costs less than one, so five jobs
    // leave a quarter each: (9 + 5) / 4 is 3. At 1/2 the units allow 4.
    assert_eq!(replay(4), Ok(1));
    assert_eq!(
        replay(2),
        Err(BoundReplayError::BoundUnderstated {
            index: 0,
            claimed: 3,
            replayed: 4
        })
    );
    for denominator in [0, -3, i64::MAX] {
        assert_eq!(
            replay(denominator),
            Err(BoundReplayError::Dual(BoundError::ArithmeticRange))
        );
    }
}

#[test]
fn problems_with_more_jobs_than_room_match_brute_force() {
    let (mut counted, mut searched) = (0, 0);
    for seed in 0..60_u64 {
        let mut state = 0x700_0000 + seed;
        let mut below = |limit: u64| (split_mix(&mut state) % limit) as u32;
        let width = 1 + below(4) as usize;
        let unit = [1, 2, 3, 7, 1_431_655_765][below(5) as usize];
        let spare = below(2) * (unit - 1).min(2);
        let capacities = (0..width)
            .map(|_| (unit * (1 + below(2))).saturating_add(spare))
            .collect::<Vec<_>>();
        let families = (0..7)
            .map(|_| {
                (0..1 + below(2))
                    .map(|_| {
                        let mut loads = vec![0; width];
                        loads[below(width as u64) as usize] = unit * (1 + below(5) / 4);
                        loads
                    })
                    .collect()
            })
            .collect::<Vec<Vec<Vec<u32>>>>();
        let expected = brute_force_repairs(&capacities, &families);
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        for count in adaptive_counts(&problem) {
            assert_eq!(count, expected, "{capacities:?} {families:?}");
        }
        match problem.with_adaptive_count_bound().first_fit_is_optimal() {
            true => counted += 1,
            false => searched += 1,
        }
    }
    assert!(counted > 0 && searched > 0);
}
