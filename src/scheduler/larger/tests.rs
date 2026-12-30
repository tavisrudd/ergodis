use serde_json::Value;

use super::super::tests::{assert_fits, brute_force_repairs, machine_problem, Machines};
use super::super::{
    BoundReplayError, CountBoundReplay, Refusal, Resource, ScheduleLimits, SchedulerError,
    WeightedParallelRepairResult, WeightedRepairWorkspace, STAGES,
};
use super::*;
use crate::scheduler_bound::{replay_exhaustion, BoundError};

const KINDS: [Machines; 3] = [Machines::Equal, Machines::NearlyEqual, Machines::Unequal];

fn governor(max_work: u64) -> Governor {
    Governor::new(limits(max_work))
}

fn limits(max_work: u64) -> ScheduleLimits {
    ScheduleLimits {
        max_work,
        timeout: None,
    }
}

/// Jobs with processors and memory on equal machines, as (capacities,
/// options, optimum). A constraint solver gave each optimum but the fourth,
/// where it stopped at 71. There a plan of 72 jobs and the price bound of 72
/// were found by a separate program, and each test here checks both again.
fn packings() -> impl Iterator<Item = (Vec<u32>, Vec<Vec<Vec<u32>>>, usize)> {
    let inputs: Vec<Value> = serde_json::from_str(include_str!("packing.json")).unwrap();
    inputs.into_iter().map(|input| {
        let pair = |value: &Value| [0, 1].map(|index| value[index].as_u64().unwrap() as u32);
        let machines = input["machines"].as_u64().unwrap() as usize;
        let on = |loads: [u32; 2], machine: usize| {
            let mut option = vec![0; 2 * machines];
            option[2 * machine..][..2].copy_from_slice(&loads);
            option
        };
        let families = (input["jobs"].as_array().unwrap().iter())
            .map(|job| {
                (0..machines)
                    .map(|machine| on(pair(job), machine))
                    .collect()
            })
            .collect();
        let optimum = input["optimum"].as_u64().unwrap() as usize;
        (pair(&input["capacity"]).repeat(machines), families, optimum)
    })
}

/// Checks `answer` by both replays, the second on the options as given.
fn assert_replays(
    problem: &WeightedRepairProblem,
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    answer: &WeightedParallelRepairResult,
) {
    let replay = problem.replay_count_bounds(answer).unwrap();
    assert!(matches!(replay, CountBoundReplay::ProvedOptimal { .. }));
    let certificate = &answer.count_bound;
    replay_exhaustion(
        capacities,
        families,
        answer.repaired_count() as u32,
        &certificate.multipliers,
        certificate.denominator,
    )
    .unwrap();
}

#[test]
fn a_plan_of_the_target_fits_and_exists_only_up_to_the_optimum() {
    for (seed, kind) in (0..60).flat_map(|seed| KINDS.map(|kind| (seed, kind))) {
        let (capacities, families) = machine_problem(seed, kind);
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let optimum = brute_force_repairs(&capacities, &families);
        let find = |target| {
            let mut governor = governor(u64::MAX);
            let plan = problem.plan_of(target, &[], 1 << 17, &mut governor);
            (plan, governor.used)
        };
        for target in 0..=optimum {
            let (plan, work) = find(target);
            let plan = plan.unwrap_or_else(|| panic!("{seed} {kind:?} {target}"));
            assert_fits(&problem, &plan);
            assert_eq!(plan.len(), target);
            assert_eq!(problem.check_plan(&plan), Ok(()));
            assert_eq!(find(target), (Some(plan), work));
        }
        for target in optimum + 1..=families.len() + 1 {
            assert_eq!(find(target).0, None, "{seed} {kind:?}");
        }
    }
}

#[test]
fn jobs_change_places_when_no_single_move_helps() {
    // With jobs of 3, 2 and 2 on one machine of 6 and of 3 and 2 on another,
    // moving any one job leaves an excess. Exchanging a 3 and a 2 leaves none.
    let families = [3, 2, 2, 3, 2].map(|size| vec![vec![size, 0], vec![0, size]]);
    let problem = WeightedRepairProblem::from_families(&[6, 6], &families).unwrap();
    let mut search = Search::new(&problem, &[]);
    for (demand, machine) in [(0, 0), (1, 0), (2, 0), (3, 1), (4, 1)] {
        let loads = &families[demand as usize][machine];
        let mut options = problem.families[demand as usize].options();
        let option = options.find(|&option| *problem.option_load_box(option) == **loads);
        search.set(demand, option.unwrap());
    }
    assert_eq!(
        [search.resources[0].used, search.resources[1].used],
        [7.0, 5.0]
    );
    // The step costs 32 and one for each resource. It visits five jobs, and
    // for each of the three on the first machine costs 8, reads one other
    // option (2), and visits five jobs again, two of which it scores (3 each).
    assert_eq!(search.step(u64::MAX), Step::Worked(34 + 5 + 3 * 21));
    assert_eq!(
        [search.resources[0].used, search.resources[1].used],
        [6.0, 6.0]
    );
    assert!(search.fits());
}

#[test]
fn a_search_without_a_possible_change_ends() {
    // Both jobs are held at their only option.
    let families = vec![vec![vec![2]]; 2];
    let problem = WeightedRepairProblem::from_families(&[3], &families).unwrap();
    let mut governor = governor(u64::MAX);
    let found = problem.plan_of(2, &[(0, 0)], u64::MAX, &mut governor);
    // The lists take two passes over the two loads, at two units each: 8. The
    // step takes 32, and one for the resource. It visits both jobs, and
    // looks for a move of each: 1 and 8 for each.
    assert_eq!((found, governor.used), (None, 8 + 33 + 2 * 9));
}

#[test]
fn a_solve_ends_the_same_at_a_limit_of_its_own_work() {
    for (seed, kind) in (0..60).flat_map(|seed| KINDS.map(|kind| (seed, kind))) {
        let (capacities, families) = machine_problem(seed, kind);
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        for target in 1..=families.len() {
            let find = |max_work| {
                let mut governor = governor(max_work);
                let plan = problem.plan_of(target, &[], 1 << 13, &mut governor);
                (plan, governor.used, governor.charge::<true>(0).is_err())
            };
            let (plan, used, refused) = find(u64::MAX);
            assert!(!refused);
            assert_eq!(find(used), (plan, used, false), "{seed} {kind:?} {target}");
        }
    }
}

#[test]
fn loads_near_32_bits_are_added_exactly() {
    // One unit too much for a machine, and exactly full.
    let half = 1 << 31;
    for (size, fits) in [(half, false), (half - 1, true)] {
        let families = [vec![vec![half]], vec![vec![size]]];
        let problem = WeightedRepairProblem::from_families(&[u32::MAX], &families).unwrap();
        let found = problem.plan_of(2, &[], 1 << 10, &mut governor(u64::MAX));
        assert_eq!(found.is_some(), fits);
    }
}

/// `count` jobs with one option and 24 that go on either of two resources,
/// whose loads have no even split, so no plan holds every job.
fn pinned(count: u32) -> (Vec<u32>, Vec<Vec<Vec<u32>>>) {
    let either = (0..24).map(|index| 100_000 + 2 * (index * index * 97 % 1_000) + 2);
    let either: Vec<u32> = either.collect();
    let half = either.iter().sum::<u32>() / 2;
    let mut families = vec![vec![vec![2, 2]]; count as usize];
    families.extend(
        either
            .iter()
            .map(|&size| vec![vec![size, 0], vec![0, size]]),
    );
    (vec![half - 1 + 2 * count; 2], families)
}

/// The first `count` jobs, each at its first option, which need not fit.
fn first_options(problem: &WeightedRepairProblem, count: usize) -> Plan {
    let families = problem.families[..count].iter().enumerate();
    families
        .map(|(demand, family)| (demand as u32, family.option_start))
        .collect()
}

#[test]
fn the_steps_allocate_nothing() {
    // Exchanges on equal machines, jobs with one option, and options at more
    // places than exchanges are made for, each with and without a job left out.
    let (equal, machines, _) = packings().nth(1).unwrap();
    let scattered: Vec<Vec<Vec<u32>>> = (1..64_u32)
        .map(|bits| {
            let loads = |bits: u32| (0..6).map(|index| bits >> index & 1).collect();
            vec![loads(bits), loads(64 - bits)]
        })
        .collect();
    let (capacities, families) = pinned(100);
    for (capacities, mut families) in [
        (equal, machines),
        (capacities, families),
        (vec![10; 6], scattered),
    ] {
        let jobs = families.len();
        for left_out in [0, 3] {
            // Each fills every resource, so it never helps.
            families.extend(vec![vec![capacities.clone()]; left_out]);
            let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
            let mut search = Search::new(&problem, &first_options(&problem, jobs));
            let (work, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
                let mut work = 0;
                for _ in 0..500 {
                    match search.step(BLOCK) {
                        Step::Worked(done) => work += done,
                        Step::Stuck(_) => panic!("no change is possible"),
                    }
                }
                work
            });
            assert!(!search.fits() && work > 50_000, "{work}");
            assert_eq!(events, Default::default());
        }
    }
}

#[test]
fn every_visit_is_charged() {
    for count in [0, 100, 1_000] {
        let (capacities, families) = pinned(count);
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let mut governor = governor(u64::MAX);
        let work = 1 << 18;
        let jobs = families.len();
        let plan = first_options(&problem, jobs);
        assert_eq!(problem.plan_of(jobs, &plan, work, &mut governor), None);
        assert!(governor.visits > 0 && governor.visits <= governor.used);
        assert!(governor.used <= work + BLOCK);
        // And with a job left out, for which any other can go.
        let before = (governor.used, governor.visits);
        let found = problem.plan_of(jobs - 1, &plan[..jobs - 1], work, &mut governor);
        assert_fits(&problem, &found.unwrap());
        assert!(governor.visits - before.1 <= governor.used - before.0);
    }
}

#[test]
fn the_clock_is_read_after_a_block_of_visits() {
    // The time is over from the start, which shows when the clock is read.
    for left_out in [0, 1] {
        let (capacities, mut families) = pinned(500);
        let jobs = families.len();
        families.extend(vec![vec![vec![200_000, 0], vec![0, 200_000]]; left_out]);
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let mut governor = Governor::new(ScheduleLimits {
            max_work: u64::MAX,
            timeout: Some(std::time::Duration::ZERO),
        });
        // The lists take less work than lies between two readings.
        let plan = first_options(&problem, jobs);
        assert_eq!(problem.plan_of(jobs, &plan, u64::MAX, &mut governor), None);
        assert!(governor.charge::<true>(0).is_err());
        assert!(governor.visits > 0 && governor.visits <= 2 * BLOCK);
    }
}

#[test]
fn a_plan_found_by_the_last_work_is_kept() {
    let (capacities, families, optimum) = packings().nth(1).unwrap();
    let problem = WeightedRepairProblem::from_families(&capacities, &families)
        .unwrap()
        .with_adaptive_count_bound();
    let mut workspace = WeightedRepairWorkspace::new();
    let answer = problem.solve_adaptive_with_workspace(&mut workspace);
    let work = answer.unwrap().work();
    // One less, and the work that finds the plan passes the limit.
    let limit = work - 1;
    let stopped = problem.solve_adaptive_limited_with_workspace(&mut workspace, limits(limit));
    let refused = Refusal::capacity(Resource::Work, limit);
    assert_eq!(stopped, Err(SchedulerError::Refused(refused)));
    let stop = workspace.plan_before_stop().unwrap();
    assert_eq!((stop.assignment.len(), stop.at_most), (optimum, optimum));
}

#[test]
fn a_check_refuses_a_plan_that_is_none() {
    let families = vec![vec![vec![2, 0], vec![0, 2]]; 3];
    let problem = WeightedRepairProblem::from_families(&[3, 3], &families).unwrap();
    let options: Vec<u32> = problem.families.iter().map(|f| f.option_start).collect();
    let refused = |plan: &[(u32, u32)]| problem.check_plan(plan).unwrap_err();
    assert_eq!(
        problem.check_plan(&[(0, options[0]), (1, options[1] + 1)]),
        Ok(())
    );
    let over = BoundReplayError::Plan(BoundError::CapacityExceeded);
    assert_eq!(refused(&[(0, options[0]), (1, options[1])]), over);
    let twice = BoundReplayError::Plan(BoundError::DemandReused);
    assert_eq!(refused(&[(0, options[0]), (0, options[0] + 1)]), twice);
    let foreign = BoundReplayError::Plan(BoundError::NotAnOption);
    assert_eq!(refused(&[(0, options[1])]), foreign);
    assert_eq!(refused(&[(1, options[0])]), foreign);
    let unknown = BoundReplayError::UnknownJob { demand: 3, jobs: 3 };
    assert_eq!(refused(&[(3, 0)]), unknown);
}

#[test]
fn packings_onto_equal_machines_are_proved() {
    for (capacities, families, optimum) in packings() {
        let problem = WeightedRepairProblem::from_families(&capacities, &families)
            .unwrap()
            .with_adaptive_count_bound();
        let most = STAGES.first + STAGES.target;
        let answer = problem
            .solve_adaptive_limited_with_workspace(
                &mut WeightedRepairWorkspace::new(),
                limits(most),
            )
            .unwrap();
        assert_eq!(answer.repaired_count(), optimum);
        assert!(answer.work() >= STAGES.first);
        assert_replays(&problem, &capacities, &families, &answer);
    }
}

#[cfg(feature = "parallel")]
#[test]
fn a_parallel_solve_gives_the_same_plan_and_work() {
    let (capacities, families, optimum) = packings().nth(1).unwrap();
    let problem = WeightedRepairProblem::from_families(&capacities, &families)
        .unwrap()
        .with_adaptive_count_bound();
    let workspace = &mut WeightedRepairWorkspace::new();
    let serial = problem.solve_adaptive_with_workspace(workspace).unwrap();
    let parallel = (problem.solve_adaptive_parallel_with_workspace(workspace)).unwrap();
    assert_eq!(serial.repaired_count(), optimum);
    assert_eq!((parallel.work(), &parallel), (serial.work(), &serial));
}

#[test]
fn a_stop_in_the_search_for_a_plan_gives_the_best_plan_and_bound() {
    // Both searches examine some moves for the 71st job, the optimum. The
    // bound of the second is 72 until equal machines are priced alike.
    for (capacities, families, optimum) in packings().skip(1).step_by(4).take(2) {
        let problem = WeightedRepairProblem::from_families(&capacities, &families)
            .unwrap()
            .with_adaptive_count_bound();
        let mut workspace = WeightedRepairWorkspace::new();
        for more in [0, 1_000] {
            let limit = STAGES.first + more;
            let refused = Refusal::capacity(Resource::Work, limit);
            let stopped =
                problem.solve_adaptive_limited_with_workspace(&mut workspace, limits(limit));
            assert_eq!(stopped, Err(SchedulerError::Refused(refused)));
            assert_eq!(workspace.stop_pass, Some(WorkPass::Target));
            let stop = workspace.plan_before_stop().unwrap();
            assert_eq!(
                (stop.assignment.len(), stop.at_most),
                (optimum - 1, optimum)
            );
            assert!(stop.work > limit && stop.work <= limit + BLOCK);
            // The bound is that of the prices given with it, so the check
            // needs no partial plan but the empty one.
            let bounded = replay_exhaustion(
                &capacities,
                &families,
                stop.at_most as u32,
                &stop.multipliers,
                stop.denominator,
            );
            assert_eq!(bounded, Ok(1));
        }
    }
}
