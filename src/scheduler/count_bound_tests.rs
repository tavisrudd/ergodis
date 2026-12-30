use super::backend_tests::{adaptive_counts, one_slot_jobs};
use super::tests::{brute_force_repairs, machine_problem, split_mix, Machines};
use super::*;
use crate::scheduler_dominance::tests::with_refusals;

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

/// The replay of a certificate whose one record is of the empty plan.
const PROVED: Result<CountBoundReplay, BoundReplayError> =
    Ok(CountBoundReplay::ProvedOptimal { checks: 1 });

/// The number that a replay of `answer` counts, whatever it proves.
fn checks(problem: &WeightedRepairProblem, answer: &WeightedParallelRepairResult) -> u64 {
    match problem.replay_count_bounds(answer).unwrap() {
        CountBoundReplay::RecordsChecked { records } => records,
        CountBoundReplay::ProvedOptimal { checks } => checks,
    }
}

#[test]
fn only_a_record_of_the_empty_plan_proves_a_plan_optimal() {
    // Two units for three jobs of one unit each. A price of one a unit allows
    // two jobs, and the plan has two.
    let problem = WeightedRepairProblem::from_families(&[2], &vec![vec![vec![1]]; 3])
        .unwrap()
        .with_count_bound();
    let answer = solve_within(&problem, u64::MAX).unwrap();
    let record = answer.count_bound.witnesses[0];
    assert_eq!(
        (record.next_demand, record.repairs, record.bound),
        (0, 0, 2)
    );
    assert_eq!(*answer.count_bound.loads, [0]);
    assert_eq!(problem.replay_count_bounds(&answer), PROVED);
    let replay = |change: &dyn Fn(&mut BoundWitness, &mut u32, &mut Vec<WeightedRepairChoice>)| {
        let mut forged = answer.clone();
        let (mut record, mut load) = (record, 0);
        let mut plan = forged.assignment.to_vec();
        change(&mut record, &mut load, &mut plan);
        forged.count_bound.witnesses = [record].into();
        forged.count_bound.loads = [load].into();
        forged.assignment = plan.into();
        problem.replay_count_bounds(&forged)
    };
    // Right records, but of other partial plans.
    let checked = Ok(CountBoundReplay::RecordsChecked { records: 1 });
    assert_eq!(replay(&|record, _, _| record.next_demand = 1), checked);
    assert_eq!(replay(&|_, load, _| *load = 1), checked);
    // A partial plan of one job and the bound of two is more than the plan has.
    let larger = |reach, plan| {
        Err(BoundReplayError::CanBeatPlan {
            index: 0,
            reach,
            plan,
        })
    };
    assert_eq!(replay(&|record, _, _| record.repairs = 1), larger(3, 2));
    let low = BoundReplayError::BoundUnderstated {
        index: 0,
        claimed: 1,
        replayed: 2,
    };
    assert_eq!(replay(&|record, _, _| record.bound = 1), Err(low));
    assert_eq!(replay(&|_, _, plan| drop(plan.pop())), larger(2, 1));
}

#[test]
fn a_replay_refuses_loads_and_unmatched_demands_of_another_plan() {
    let problem = WeightedRepairProblem::from_families(&[2], &vec![vec![vec![1]]; 3])
        .unwrap()
        .with_count_bound();
    let answer = solve_within(&problem, u64::MAX).unwrap();
    assert_eq!(
        (&*answer.total_loads, &*answer.unmatched_demands),
        (&[2][..], &[2][..])
    );
    for loads in [&[1][..], &[3], &[], &[2, 0]] {
        let mut forged = answer.clone();
        forged.total_loads = loads.into();
        let refused = problem.replay_count_bounds(&forged);
        assert_eq!(refused, Err(BoundReplayError::TotalLoads));
    }
    for unmatched in [&[][..], &[1], &[2, 2], &[1, 2]] {
        let mut forged = answer.clone();
        forged.unmatched_demands = unmatched.into();
        let refused = problem.replay_count_bounds(&forged);
        assert_eq!(refused, Err(BoundReplayError::UnmatchedDemands));
    }
}

#[test]
fn a_result_without_a_certificate_is_not_proved_optimal() {
    // An empty plan where one job fits.
    let problem = WeightedRepairProblem::from_families(&[1], &[vec![vec![1]]]).unwrap();
    let empty = problem.plan_result(&[], 0, 1);
    let replay = problem.replay_count_bounds(&empty);
    assert_eq!(replay, Ok(CountBoundReplay::RecordsChecked { records: 0 }));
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
        assert_eq!(checks(&problem, &answer), records);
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
        let replay = plain.replay_count_bounds(&answer);
        assert_eq!(replay, Ok(CountBoundReplay::RecordsChecked { records: 0 }));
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
    let replay = problem.replay_count_bounds(&answer);
    assert_eq!(replay, Ok(CountBoundReplay::RecordsChecked { records: 0 }));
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

/// 40 jobs of two options on sixteen capacities of 100, loads from 1 to 20:
/// the best plan has fewer jobs than the bound, which no prices can lower
/// further, so the search runs for many seconds.
fn slow_bounded_problem() -> (Vec<u32>, WeightedRepairProblem) {
    let mut state = 0x5eed_u64;
    let families = (0..40)
        .map(|_| {
            (0..2)
                .map(|_| {
                    (0..16)
                        .map(|_| (split_mix(&mut state) % 20) as u32 + 1)
                        .collect()
                })
                .collect()
        })
        .collect::<Vec<Vec<Vec<u32>>>>();
    let capacities = vec![100; 16];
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
            Ok(match fitted {
                true => CountBoundReplay::ProvedOptimal { checks: 1 },
                false => CountBoundReplay::RecordsChecked { records: 0 },
            }),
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
    assert_eq!(problem.replay_count_bounds(&answer), PROVED);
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
    assert_eq!(problem.replay_count_bounds(&answer), PROVED);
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
        assert_eq!(problem.replay_count_bounds(&answer), PROVED);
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
        assert_eq!(problem.replay_count_bounds(&answer), PROVED);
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
    assert_eq!(replay(4), PROVED);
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

/// Small random problems whose options all have the total load 12 at the
/// weights 1, 2 and 3, with the count bound on.
fn graded_problems() -> impl Iterator<Item = (Vec<u32>, Vec<Vec<Vec<u32>>>, WeightedRepairProblem)>
{
    let loads: Vec<Vec<u32>> = (0..=4_u32)
        .flat_map(|third| (0..=(12 - 3 * third) / 2).map(move |second| (second, third)))
        .map(|(second, third)| vec![12 - 2 * second - 3 * third, second, third])
        .collect();
    (0..120_u64).map(move |seed| {
        let mut state = seed;
        let mut below = |limit: usize| (split_mix(&mut state) % limit as u64) as usize;
        let capacities = vec![
            12 + below(12) as u32,
            6 + below(8) as u32,
            4 + below(5) as u32,
        ];
        let families: Vec<Vec<Vec<u32>>> = (0..7)
            .map(|_| {
                let options = 0..1 + below(3);
                options.map(|_| loads[below(loads.len())].clone()).collect()
            })
            .collect();
        let problem = WeightedRepairProblem::from_families_with_positive_grading(
            &capacities,
            &families,
            &[1, 2, 3],
        );
        (capacities, families, problem.unwrap().with_count_bound())
    })
}

#[test]
fn every_stage_of_a_sparse_solve_answers_or_stops_with_a_growing_plan() {
    // Stages so short that each of them ends some of the solves.
    let stages = Stages {
        first: 12,
        target: 600,
        share: 40,
        rest: 60,
    };
    for graded in [false, true] {
        let problems: Vec<_> = match graded {
            false => bounded_problems().step_by(5).collect(),
            true => graded_problems().collect(),
        };
        let (mut descended, mut searched, mut stops) = (0, 0, 0);
        // The plan made before the search is seldom improved on, so each
        // problem is also solved from no plan.
        for (capacities, families, problem) in &problems {
            let expected = brute_force_repairs(capacities, families);
            let mut bare = problem.clone();
            bare.count_bound.as_mut().unwrap().plan = Box::default();
            for problem in [problem, &bare] {
                let mut least = 0;
                for max_work in (0..200).step_by(28).chain([u64::MAX]) {
                    let mut governor = Governor::new(ScheduleLimits {
                        max_work,
                        timeout: None,
                    });
                    let storage = &mut SparseRepairStorage::default();
                    let answer =
                        problem.solve_sparse_in_stages::<true>(storage, &mut governor, stages);
                    match answer {
                        Ok(answer) => {
                            assert_eq!(answer.repaired_count(), expected);
                            assert_eq!(answer.work(), governor.used);
                            assert!(governor.used <= max_work);
                            problem.replay_count_bounds(&answer).unwrap();
                            match answer.count_bound.exhausted {
                                0 => searched += 1,
                                _ => descended += 1,
                            }
                            break;
                        }
                        Err(error) => {
                            assert!(governor.used > max_work);
                            problem.record_stop(&mut governor, error, &[], FinishedPlans::NONE);
                            let plan = governor.best.unwrap();
                            assert!((least..=expected).contains(&plan.assignment.len()));
                            assert!(expected <= plan.at_most);
                            least = plan.assignment.len();
                            stops += 1;
                        }
                    }
                }
            }
        }
        assert!(
            descended > 0 && searched > 0 && stops > 0,
            "{graded} {descended} {searched} {stops}"
        );
    }
}

#[test]
fn problems_on_machines_match_brute_force_in_short_stages() {
    // The first stage is too short to end most of the solves.
    let stages = Stages {
        first: 1,
        target: 2_000,
        share: 100,
        rest: 60,
    };
    for kind in [Machines::Equal, Machines::NearlyEqual, Machines::Unequal] {
        let (mut tighter, mut larger) = (0, 0);
        for seed in 0..40 {
            let (capacities, families) = machine_problem(seed, kind);
            let expected = brute_force_repairs(&capacities, &families);
            let mut problem = WeightedRepairProblem::from_families(&capacities, &families)
                .unwrap()
                .with_count_bound();
            // From no plan, which leaves the most for the stages to do.
            problem.count_bound.as_mut().unwrap().plan = Box::default();
            for max_work in [20, u64::MAX] {
                let mut governor = Governor::new(ScheduleLimits {
                    max_work,
                    timeout: None,
                });
                let storage = &mut SparseRepairStorage::default();
                let answer = problem.solve_sparse_in_stages::<true>(storage, &mut governor, stages);
                tighter += u32::from(governor.most.is_some());
                let Ok(answer) = answer else {
                    let error = answer.unwrap_err();
                    let stopped_at = governor.pass;
                    problem.record_stop(&mut governor, error, &[], FinishedPlans::NONE);
                    let stop = governor.best.unwrap();
                    assert!(stop.assignment.len() <= expected && expected <= stop.at_most);
                    larger += u32::from(stopped_at == WorkPass::Target);
                    continue;
                };
                assert_eq!(answer.repaired_count(), expected, "{seed} {kind:?}");
                assert_eq!(answer.work(), governor.used);
                problem.replay_count_bounds(&answer).unwrap();
                let certificate = &answer.count_bound;
                let proved = |plan: usize| {
                    replay_exhaustion(
                        &capacities,
                        &families,
                        plan as u32,
                        &certificate.multipliers,
                        certificate.denominator,
                    )
                };
                assert!(proved(expected).is_ok());
                assert!(expected == 0 || proved(expected - 1).is_err());
                break;
            }
        }
        assert!(larger > 0, "{kind:?}");
        assert_eq!(tighter > 0, kind != Machines::Unequal, "{kind:?} {tighter}");
    }
}

#[test]
fn every_search_counts_the_jobs_of_the_plan_that_it_returns() {
    // The commands refuse a plan of another size, so a wrong count would refuse
    // a right plan.
    let plain = |(capacities, families): &(Vec<u32>, Vec<Vec<Vec<u32>>>)| {
        WeightedRepairProblem::from_families(capacities, families).unwrap()
    };
    let machines: Vec<_> = (0..60)
        .flat_map(|seed| [Machines::Equal, Machines::Unequal].map(|kind| (seed, kind)))
        .map(|(seed, kind)| machine_problem(seed, kind))
        .collect();
    let problems = (machines.iter().map(plain))
        .chain(bounded_problems().map(|(capacities, families, _)| plain(&(capacities, families))))
        .chain(graded_problems().map(|(_, _, problem)| problem))
        // Eight kinds of job, six of each, for the search over kinds.
        .chain((0..20_u64).map(|seed| {
            let mut state = seed;
            let kinds = random_families(&mut state, 2, 8, 2, 7);
            plain(&(vec![30, 30], vec![kinds; 6].concat()))
        }));
    let (mut counted, mut uncounted, mut stops) = (0, 0, 0);
    let mut workspace = WeightedRepairWorkspace::new();
    for problem in problems {
        for problem in [problem.clone(), problem.with_adaptive_count_bound()] {
            let answer = problem.solve_adaptive_with_workspace(&mut workspace);
            let answer = answer.unwrap();
            match workspace.counted_demands() {
                Some(count) => {
                    assert_eq!(count as usize, answer.repaired_count());
                    counted += 1;
                }
                None => {
                    assert!(problem.first_fit_is_optimal());
                    uncounted += 1;
                }
            }
            for part in 1..4 {
                let limits = ScheduleLimits {
                    max_work: answer.work() * part / 4,
                    timeout: None,
                };
                let limited = problem.solve_adaptive_limited_with_workspace(&mut workspace, limits);
                if limited.is_err() {
                    let plan = workspace.plan_before_stop().unwrap().assignment.len();
                    assert!(workspace.counted_demands().unwrap_or(0) as usize <= plan);
                    stops += 1;
                }
            }
        }
    }
    assert!(
        counted > 300 && uncounted > 50 && stops > 300,
        "{counted} {uncounted} {stops}"
    );
}

#[test]
fn no_answer_takes_more_work_than_its_limit() {
    // One layer of the frontier can end its share and pass the limit too.
    let stages = Stages {
        first: 1,
        target: 87,
        share: 78,
        rest: 30,
    };
    let mut answers = 0;
    for (seed, kind) in (0..40).flat_map(|seed| {
        [Machines::Equal, Machines::NearlyEqual, Machines::Unequal].map(|kind| (seed, kind))
    }) {
        let (capacities, families) = machine_problem(seed, kind);
        let mut problem = WeightedRepairProblem::from_families(&capacities, &families)
            .unwrap()
            .with_count_bound();
        problem.count_bound.as_mut().unwrap().plan = Box::default();
        for max_work in 80..260 {
            let mut governor = Governor::new(ScheduleLimits {
                max_work,
                timeout: None,
            });
            let storage = &mut SparseRepairStorage::default();
            let answer = problem.solve_sparse_in_stages::<true>(storage, &mut governor, stages);
            if let Ok(answer) = answer {
                assert!(answer.work() <= max_work, "{seed} {kind:?} {max_work}");
                answers += 1;
            }
        }
    }
    assert!(answers > 1_000, "{answers}");
}

#[test]
fn a_problem_too_large_for_the_plan_search_has_its_plan_improved() {
    // Options times resources reach the limit with 512 jobs and pass it with
    // one more.
    let stages = Stages {
        first: 1,
        target: 1 << 21,
        share: 1_000,
        rest: 1,
    };
    let mut state = 1;
    let families = random_families(&mut state, 64, 513, 8, 20);
    // The pass that the limit `max_work` ends, whether the search for a plan
    // visited jobs, and the size of the largest plan it found. The smaller
    // problem starts from its first plan, which leaves one more job to find,
    // and the larger from none.
    let stop = |jobs: usize, max_work| {
        let mut problem = WeightedRepairProblem::from_families(&[2_500; 64], &families[..jobs])
            .unwrap()
            .with_count_bound();
        assert_eq!(problem.option_count as usize, 8 * jobs);
        if jobs == 513 {
            problem.count_bound.as_mut().unwrap().plan = Box::default();
        }
        let mut governor = Governor::new(ScheduleLimits {
            max_work,
            timeout: None,
        });
        let storage = &mut SparseRepairStorage::default();
        let stopped = problem.solve_sparse_in_stages::<true>(storage, &mut governor, stages);
        assert!(stopped.is_err());
        assert!(problem.check_plan(&governor.plan).is_ok());
        (governor.pass, governor.visits > 0, governor.plan.len())
    };
    // The search for a plan pays 2^20 for its lists, and then visits jobs.
    let (pass, searched, _) = stop(512, (1 << 20) + 10_000);
    assert_eq!((pass, searched), (WorkPass::Target, true));
    // This limit ends the frontier where its share does, so the plan is the one
    // that the improvement starts from under the next limit.
    let (pass, searched, before) = stop(513, 1 + stages.share);
    assert!(pass != WorkPass::Improve && !searched);
    let (pass, searched, after) = stop(513, 10_000);
    assert_eq!((pass, searched), (WorkPass::Improve, false));
    assert!(after > before, "{after} {before}");
}

#[test]
fn deletion_records_take_memory_for_the_states_they_describe() {
    // The bound deletes the first layer, so a few records are all there are.
    // 1,000 jobs may keep 1,024 records each, of 16 bytes and two loads.
    let families = vec![vec![vec![300, 500], vec![500, 300]]; 1_000];
    let problem = WeightedRepairProblem::from_families(&[60_000, 60_000], &families)
        .unwrap()
        .with_count_bound();
    let (answer, peak) = ergodis_test_alloc::peak_bytes(|| problem.solve().unwrap());
    assert!(!answer.count_bound.witnesses.is_empty());
    assert!(answer.count_bound.witnesses.len() < 1_000);
    assert!(peak < 2 << 20, "{peak} bytes");
}

#[test]
fn memory_refused_in_the_middle_of_a_solve_changes_no_optimum() {
    let (mut refused, mut mixed, mut kept) = (0, 0, 0);
    for (seed, (capacities, families, bounded)) in bounded_problems().enumerate() {
        let plain = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let optimum = brute_force_repairs(&capacities, &families);
        let mut state = seed as u64;
        for problem in [&plain, &bounded] {
            // A half, then a quarter, of the growths.
            let half = split_mix(&mut state);
            for refusals in [half, half & split_mix(&mut state)] {
                let (answer, count) = with_refusals(refusals, || problem.solve().unwrap());
                refused += count;
                assert_eq!(answer.repaired_count(), optimum);
                let deletions = answer.dominance_witnesses.len() as u64;
                assert_eq!(answer.replay_dominance(), Ok(deletions));
                let records = answer.count_bound.witnesses.len() as u64;
                assert_eq!(checks(problem, &answer), records);
                // Some layers certified and others not, and states kept for
                // want of room for a record.
                let certified = answer.dominance_layer_starts.len();
                mixed += u32::from(certified != 0 && certified < families.len());
                kept += answer.dominance.witness_capacity_exhausted
                    + answer.count_bound.capacity_exhausted;
            }
        }
    }
    assert!(refused > 0 && mixed > 0 && kept > 0);
}
