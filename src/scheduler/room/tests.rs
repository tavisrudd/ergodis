use std::cell::Cell;

use super::super::frontier::tests::{problems, SHORT};
use super::super::plan_tree::tests::with_first_drop;
use super::super::tests::{brute_force_repairs, generic_load_instance, split_mix};
use super::super::*;
use super::*;
use crate::scheduler_dominance::tests::{with_record_limit, with_refusals};

thread_local! {
    /// How many growths the system still allows, and how many it refuses after them.
    static LEFT: Cell<(u32, u32)> = const { Cell::new((u32::MAX, 0)) };
    static REFUSED: Cell<bool> = const { Cell::new(false) };
    /// Growths whose memory was compared with the limit, while that is asked for.
    static JUDGED: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Whether the system refuses this growth.
pub(super) fn refuses() -> bool {
    let (allowed, refused) = LEFT.get();
    match (allowed, refused) {
        (0, 0) | (u32::MAX, _) => false,
        (0, refused) => {
            LEFT.set((0, refused.saturating_sub(u32::from(refused < u32::MAX))));
            REFUSED.set(true);
            true
        }
        _ => {
            LEFT.set((allowed - 1, refused));
            false
        }
    }
}

/// Small buffers of a search that it does not count: those for one row of loads, for
/// each option and for each layer.
const UNCOUNTED: usize = 6 << 10;

/// Compares what the process has held at most so far, as its allocator counts it, with
/// `limit`.
pub(super) fn judge(limit: u64) {
    if let Some(judged) = JUDGED.get() {
        let peak = ergodis_test_alloc::peak_so_far();
        assert!(peak as u64 <= limit + UNCOUNTED as u64, "{peak} of {limit}");
        JUDGED.set(Some(judged + 1));
    }
}

/// Runs `solve` on a system that allows `growths` growths and refuses all after
/// them, and returns whether it came to that.
pub(in crate::scheduler) fn with_growths<T>(growths: u32, solve: impl FnOnce() -> T) -> (T, bool) {
    with_refused(growths, u32::MAX, solve)
}

/// [`with_growths`], with only the next `refused` growths refused.
fn with_refused<T>(growths: u32, refused: u32, solve: impl FnOnce() -> T) -> (T, bool) {
    LEFT.set((growths, refused));
    REFUSED.set(false);
    let result = solve();
    LEFT.set((u32::MAX, 0));
    (result, REFUSED.get())
}

fn is_memory(error: &SchedulerError) -> bool {
    error.is_for(Resource::WorkspaceBytes)
}

/// How a search is run.
#[derive(Clone, Copy, Debug)]
enum Route {
    Sparse,
    Stages,
    Dense,
    /// Dense, with several threads for the passes over a large table.
    #[cfg(feature = "parallel")]
    Parallel,
    /// As the command does, with the count over kinds of job first.
    Adaptive,
}

/// What a search gave, and its governor.
type Ran = (
    Result<WeightedParallelRepairResult, SchedulerError>,
    Governor,
);

/// Runs `problem` with buffers of at most `memory` bytes.
fn run(problem: &WeightedRepairProblem, route: Route, memory: u64) -> Ran {
    run_within(problem, route, memory, u64::MAX)
}

/// [`run`] with a limit on the work.
fn run_within(problem: &WeightedRepairProblem, route: Route, memory: u64, max_work: u64) -> Ran {
    let mut governor = Governor::new(ScheduleLimits {
        max_work,
        timeout: None,
    });
    governor.memory = memory;
    let sparse = &mut SparseRepairStorage::default();
    let answer = match route {
        Route::Sparse => problem.solve_sparse_with_storage::<true>(sparse, &mut governor),
        Route::Stages => problem.solve_sparse_in_stages::<true>(sparse, &mut governor, SHORT),
        Route::Dense => {
            let workspace = &mut WeightedRepairWorkspace::new();
            problem.solve_dense_lattice_governed(workspace, false, &mut governor)
        }
        #[cfg(feature = "parallel")]
        Route::Parallel => {
            let workspace = &mut WeightedRepairWorkspace::new();
            problem.solve_dense_lattice_governed(workspace, true, &mut governor)
        }
        Route::Adaptive => {
            let workspace = &mut WeightedRepairWorkspace::new();
            problem.solve_adaptive_governed::<true>(workspace, &mut governor, false)
        }
    };
    (answer, governor)
}

/// Checks what a search under limited memory gave: the answer of a search without
/// the limit, or a stopped plan. Returns whether it stopped.
fn check(
    name: &str,
    problem: &WeightedRepairProblem,
    whole: &WeightedParallelRepairResult,
    optimum: usize,
    (answer, governor): Ran,
) -> bool {
    let error = match answer {
        Ok(answer) => {
            assert_eq!(answer.repaired_count(), optimum, "{name}");
            assert_eq!(whole.repaired_count(), optimum, "{name}");
            problem.replay_count_bounds(&answer).unwrap();
            return false;
        }
        Err(error) => error,
    };
    assert!(is_memory(&error), "{name}: {error}");
    check_plan(name, problem, optimum, governor);
    true
}

/// Checks that a stop left a plan that fits, with a right bound.
fn check_plan(name: &str, problem: &WeightedRepairProblem, optimum: usize, governor: Governor) {
    let plan = governor.best.expect("a stop leaves a plan");
    let size = plan.assignment.len();
    let families = problem.materialize_families();
    let mut totals = vec![0_u64; problem.capacities.len()];
    for (index, choice) in plan.assignment.iter().enumerate() {
        assert!(index == 0 || plan.assignment[index - 1].demand < choice.demand);
        assert!(families[choice.demand as usize].contains(&choice.loads.to_vec()));
        let loads = totals.iter_mut().zip(&choice.loads);
        loads.for_each(|(total, &load)| *total += u64::from(load));
    }
    let mut loads = totals.iter().zip(&problem.capacities);
    assert!(
        loads.all(|(&total, &most)| total <= u64::from(most)),
        "{name}"
    );
    assert!(size <= optimum && optimum <= plan.at_most, "{name}");
    assert!(size >= governor.counted.unwrap_or(0) as usize, "{name}");
}

/// `problem` and how to solve it, on every route that it has.
fn routes(problem: &WeightedRepairProblem) -> Vec<(String, WeightedRepairProblem, Route)> {
    let bounded = problem.clone().with_count_bound();
    let mut bare = bounded.clone();
    bare.count_bound.as_mut().unwrap().plan = Box::default();
    let mut routes = vec![
        ("sparse".to_owned(), problem.clone(), Route::Sparse),
        ("bounded".to_owned(), bare.clone(), Route::Sparse),
        ("stages".to_owned(), bare, Route::Stages),
    ];
    let unrecorded = (problem.clone()).with_dominance_mode(DominanceMode::Legacy);
    routes.push(("no records".to_owned(), unrecorded, Route::Sparse));
    if let Some(route) = problem.dense_route() {
        routes.push((format!("{route:?}"), problem.clone(), Route::Dense));
    }
    routes
}

/// Problems whose options are graded, which the narrow dense search solves.
fn graded() -> impl Iterator<Item = (Vec<u32>, Vec<Vec<Vec<u32>>>)> {
    (0..4).map(|seed| {
        let options = |demand: u64| {
            let first = (seed + demand) as u32 % 3;
            vec![vec![first, 2 - first, 1], vec![1, 1, 1], vec![0, 1, 2]]
        };
        (vec![5, 4, 6], (0..7).map(options).collect())
    })
}

#[test]
fn memory_refused_at_any_growth_leaves_a_right_plan() {
    let (mut stops, mut kinds) = (0, std::collections::BTreeSet::new());
    for (seed, (capacities, families)) in problems().take(60).chain(graded()).enumerate() {
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let optimum = brute_force_repairs(&capacities, &families);
        for (name, problem, route) in routes(&problem) {
            let whole = run(&problem, route, u64::MAX).0.unwrap();
            for (first, records) in [(4, 0), (4, 3), (usize::MAX, usize::MAX)] {
                for growths in 0.. {
                    let ((result, _), refused) = with_growths(growths, || {
                        with_first_drop(first, || {
                            with_record_limit(records, || run(&problem, route, u64::MAX))
                        })
                    });
                    let name = format!("{name}, seed {seed}, {growths} growths");
                    if check(&name, &problem, &whole, optimum, result) {
                        stops += 1;
                        kinds.insert(name.split(',').next().unwrap().to_owned());
                    }
                    if !refused {
                        break;
                    }
                }
            }
        }
    }
    let expected = [
        "General",
        "Narrow",
        "bounded",
        "no records",
        "sparse",
        "stages",
    ];
    assert!(kinds.iter().eq(expected), "{kinds:?}");
    assert!(stops > 5_000, "{stops}");
}

#[test]
fn a_search_never_holds_more_than_its_limit() {
    let (mut stops, mut ends, mut judged) = (0, 0, 0);
    for seed in 0..3 {
        let graded = {
            let mut state = seed;
            let mut below = |limit: u64| (split_mix(&mut state) % limit) as u32;
            let mut option = || {
                let first = below(7);
                let second = below(u64::from(7 - first));
                vec![first, second, 6 - first - second]
            };
            let families: Vec<Vec<_>> = (0..12)
                .map(|_| (0..3).map(|_| option()).collect())
                .collect();
            WeightedRepairProblem::from_families(&[17, 19, 18], &families).unwrap()
        };
        let problems = [
            generic_load_instance(seed, 3, 14, 3, 9, 34),
            generic_load_instance(seed, 2, 24, 3, 8, 60),
            graded,
        ];
        for problem in &problems {
            for (name, problem, route) in routes(problem) {
                let ((whole, _), peak) =
                    ergodis_test_alloc::peak_bytes(|| run(&problem, route, u64::MAX));
                let whole = whole.unwrap();
                let optimum = whole.repaired_count();
                for part in 1..14 {
                    let limit = peak as u64 * part / 12;
                    if limit < 4 * UNCOUNTED as u64 {
                        continue;
                    }
                    for first in [64, usize::MAX] {
                        JUDGED.set(Some(0));
                        let (result, _) = ergodis_test_alloc::peak_bytes(|| {
                            with_first_drop(first, || run(&problem, route, limit)).0
                        });
                        judged += JUDGED.replace(None).unwrap();
                        if let Err(error) = &result.0 {
                            let refused = Refusal::capacity(Resource::WorkspaceBytes, limit);
                            assert_eq!(*error, SchedulerError::Refused(refused));
                            assert!(part < 13, "{name}: needs {peak}, stopped at {limit}");
                            stops += 1;
                        } else {
                            ends += u32::from(part < 12);
                        }
                        check(&name, &problem, &whole, optimum, result);
                    }
                }
            }
        }
    }
    assert!(
        stops > 100 && ends > 20 && judged > 5_000,
        "{stops} {ends} {judged}"
    );
}

#[test]
fn a_depth_first_search_goes_on_when_the_frontier_has_no_memory() {
    // Stages in which the depth-first search ends after the frontier's share.
    let stages = Stages {
        first: 1,
        target: 1,
        share: 1 << 20,
        rest: 1 << 20,
    };
    let mut proved = 0;
    for seed in 0..80 {
        let mut problem = generic_load_instance(seed, 3, 11, 3, 9, 24).with_count_bound();
        problem.count_bound.as_mut().unwrap().plan = Box::default();
        let optimum = problem.solve().unwrap().repaired_count();
        let solve = |max_work| {
            let mut governor = Governor::new(ScheduleLimits {
                max_work,
                timeout: None,
            });
            governor.memory = 2_000;
            let storage = &mut SparseRepairStorage::default();
            let answer = problem.solve_sparse_in_stages::<true>(storage, &mut governor, stages);
            (answer, governor)
        };
        let (answer, _) = solve(u64::MAX);
        let answer = answer.unwrap();
        assert_eq!(answer.repaired_count(), optimum);
        if answer.count_bound.exhausted == 0 {
            continue;
        }
        proved += 1;
        assert!(matches!(
            problem.replay_count_bounds(&answer),
            Ok(CountBoundReplay::ProvedOptimal { .. })
        ));
        // With a limit on the work, the search ends at the memory.
        let (stopped, governor) = solve(u64::MAX - 1);
        assert!(is_memory(&stopped.unwrap_err()));
        assert!(governor.best.unwrap().assignment.len() <= optimum);
    }
    assert!(proved > 4, "{proved}");
}

#[test]
fn a_limit_on_the_memory_is_for_one_solve() {
    let problem = generic_load_instance(1, 3, 11, 3, 9, 24);
    let workspace = &mut WeightedRepairWorkspace::new();
    let solve = |workspace: &mut WeightedRepairWorkspace| {
        let limits = ScheduleLimits::UNLIMITED;
        problem.solve_adaptive_limited_with_workspace(workspace, limits)
    };
    workspace.limit_memory(Some(2_000));
    assert!(is_memory(&solve(workspace).unwrap_err()));
    assert_eq!(solve(workspace), problem.solve_adaptive());
}

#[test]
fn a_buffer_grows_within_what_the_others_leave() {
    let mut buffer = vec![0_u64; 100];
    let mut other = Vec::<u8>::with_capacity(300);
    let mut grow_so = |buffer: &mut Vec<u64>, sparing, limit, more, most| {
        let mut held = Held::new(limit).with(buffer).with(&mut other);
        held.sparing = sparing;
        held.grow(buffer, more, most)
    };
    let refusal = |limit| {
        let refusal = Refusal::capacity(Resource::WorkspaceBytes, limit);
        Err(SchedulerError::Refused(refusal))
    };
    // The other buffer counts though it is empty, and so does the old block of this one,
    // beside a new one of 101 entries at least.
    let limit = 300 + 8 * 100 + 8 * 101;
    let short = grow_so(&mut buffer, true, limit - 1, 1, usize::MAX);
    assert_eq!(short, refusal(limit - 1));
    // The usual step does not fit, but a little more does.
    let short = grow_so(&mut buffer, false, limit, 1, usize::MAX);
    assert_eq!(short, refusal(limit));
    grow_so(&mut buffer, true, limit, 1, usize::MAX).unwrap();
    assert_eq!(buffer.capacity(), 101);
    // An eighth more than the 104 that it needs.
    grow_so(&mut buffer, true, u64::MAX, 4, usize::MAX).unwrap();
    assert_eq!(buffer.capacity(), 117);
    // Up to the size that is asked for, and beyond it when that is not enough.
    grow_so(&mut buffer, false, u64::MAX, 20, 150).unwrap();
    assert_eq!(buffer.capacity(), 150);
    grow_so(&mut buffer, false, u64::MAX, 60, 150).unwrap();
    assert_eq!(buffer.capacity(), 160);
    let refused = with_growths(0, || grow_so(&mut buffer, false, u64::MAX, 400, usize::MAX));
    assert_eq!(refused, (refusal(0), true));
    // An empty buffer gives up its block for the new one.
    buffer.clear();
    grow_so(&mut buffer, false, 300 + 8 * 400, 400, 400).unwrap();
    assert_eq!(buffer.capacity(), 400);
}

/// Memory refused at any growth, and any limit on it, in a dense search whose passes over
/// the table have four threads.
#[cfg(feature = "parallel")]
#[test]
fn four_threads_stop_for_want_of_memory_as_one_does() {
    let body = || {
        let (mut stops, mut judged) = (0, 0);
        for seed in 0..2 {
            let problem = generic_load_instance(seed, 2, 24, 3, 40, 255);
            assert!(matches!(problem.dense_route(), Some(DenseRoute::General)));
            let route = Route::Parallel;
            let solve = |memory| run(&problem, route, memory);
            let ((whole, governor), peak) = ergodis_test_alloc::peak_bytes(|| solve(u64::MAX));
            assert_eq!(governor.pass, WorkPass::DenseLattice);
            assert_eq!(whole, run(&problem, Route::Dense, u64::MAX).0);
            let whole = whole.unwrap();
            let optimum = whole.repaired_count();
            for growths in 0.. {
                let (result, refused) = with_growths(growths, || solve(u64::MAX));
                let name = format!("seed {seed}, {growths} growths");
                stops += u32::from(check(&name, &problem, &whole, optimum, result));
                if !refused {
                    break;
                }
            }
            for part in 1..12 {
                let limit = peak as u64 * part / 12;
                JUDGED.set(Some(0));
                let (result, _) = ergodis_test_alloc::peak_bytes(|| solve(limit));
                judged += JUDGED.replace(None).unwrap();
                let name = format!("seed {seed}, {limit} bytes");
                stops += u32::from(check(&name, &problem, &whole, optimum, result));
            }
        }
        assert!(stops > 40 && judged > 200, "{stops} {judged}");
    };
    let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build();
    pool.unwrap().install(body);
}

/// A problem of `jobs` jobs of `kinds` kinds, few enough to be counted by kind.
fn few_kinds(seed: u64, jobs: usize, kinds: usize) -> (Vec<u32>, Vec<Vec<Vec<u32>>>) {
    let mut state = seed;
    let mut below = |limit: u64| (split_mix(&mut state) % limit) as u32;
    let mut option = || vec![1 + below(4), below(5)];
    let kinds: Vec<_> = (0..kinds).map(|_| vec![option(), option()]).collect();
    let capacities = vec![jobs as u32 + below(6), jobs as u32 + below(9)];
    let families = kinds.iter().cycle().take(jobs).cloned().collect();
    (capacities, families)
}

#[test]
fn a_solve_with_a_limit_on_its_work_repeats_or_says_that_it_had_no_memory() {
    let (mut same, mut stops, mut kinds) = (0, 0, 0);
    let counted = (0..12).map(|seed| few_kinds(seed, 9, 2));
    let problems = problems().take(24).chain(counted).chain(graded());
    for (seed, (capacities, families)) in problems.enumerate() {
        let problem = WeightedRepairProblem::from_families(&capacities, &families).unwrap();
        let optimum = brute_force_repairs(&capacities, &families);
        let mut routes = routes(&problem);
        let mut searched = problem.clone();
        searched.first_fit = None;
        routes.push(("adaptive".to_owned(), searched, Route::Adaptive));
        if problem.dense_route().is_some() {
            // Without a first plan, which can hide that the list of plans is missing.
            let mut bare = problem.clone().with_count_bound();
            bare.count_bound.as_mut().unwrap().plan = Box::default();
            routes.push(("bare dense".to_owned(), bare, Route::Dense));
        }
        for (name, problem, route) in routes {
            for max_work in [60, 300, u64::MAX - 1] {
                for first in [4, usize::MAX] {
                    let solve = || {
                        with_first_drop(first, || run_within(&problem, route, u64::MAX, max_work)).0
                    };
                    let whole = solve();
                    kinds += u32::from(whole.1.pass == WorkPass::CountedTypes);
                    let mut check = |refusal: String, (answer, governor): Ran| {
                        let name = format!("{name}, seed {seed}, work {max_work}, {refusal}");
                        if answer.as_ref().is_err_and(is_memory) {
                            check_plan(&name, &problem, optimum, governor);
                            stops += 1;
                            return;
                        }
                        assert_eq!(answer, whole.0, "{name}");
                        let ends = [&governor, &whole.1].map(|end| (end.used, end.counted));
                        assert_eq!(ends[0], ends[1], "{name}");
                        assert_eq!(governor.best, whole.1.best, "{name}");
                        same += 1;
                    };
                    for count in [1, 2, 3, u32::MAX] {
                        for growths in 0.. {
                            let (result, refused) = with_refused(growths, count, solve);
                            check(format!("{count} after {growths} growths"), result);
                            if !refused {
                                break;
                            }
                        }
                    }
                    for growth in 0..64 {
                        let (result, refused) = with_refusals(1 << growth, solve);
                        check(format!("room {growth}"), result);
                        if refused == 0 {
                            break;
                        }
                    }
                }
            }
        }
    }
    assert!(
        same > 1_000 && stops > 1_000 && kinds > 10,
        "{same} {stops} {kinds}"
    );
}
