use std::cell::Cell;
use std::collections::BTreeSet;

use super::super::tests::{generic_load_instance, split_mix};
use super::super::*;
use super::*;
use crate::scheduler_dominance::tests::{with_record_limit, with_refusals};

thread_local! {
    static FIRST: Cell<usize> = const { Cell::new(FIRST_DROP) };
    static DROPS: Cell<u32> = const { Cell::new(0) };
    static MOST: Cell<usize> = const { Cell::new(MOST_NODES) };
}

pub(super) fn first_drop() -> usize {
    FIRST.get()
}

pub(super) fn most_nodes() -> usize {
    MOST.get()
}

/// Notes that dead nodes were dropped.
pub(super) fn note_drop() {
    DROPS.set(DROPS.get() + 1);
}

/// Runs `solve` with dead nodes dropped from `first` nodes on, and returns how
/// often they were.
pub(in crate::scheduler) fn with_first_drop<T>(
    first: usize,
    solve: impl FnOnce() -> T,
) -> (T, u32) {
    FIRST.set(first);
    DROPS.set(0);
    let result = solve();
    FIRST.set(FIRST_DROP);
    (result, DROPS.get())
}

fn state(witness: u32, repairs: u32) -> ScheduleState {
    ScheduleState {
        load_start: 0,
        witness,
        repairs,
        aux: 0,
    }
}

#[test]
fn dropping_dead_nodes_keeps_every_live_plan_and_the_order() {
    let mut dropped = 0;
    for seed in 0..300_u64 {
        let mut random = seed;
        let mut below = |limit: usize| (split_mix(&mut random) % limit as u64) as usize;
        let mut tree = PlanTree::default();
        // Without room for the list, only the largest plan is in it.
        let _ = with_refusals(u64::from(seed % 4 == 0), || tree.begin(40, false));
        let mut states = vec![state(NONE, 0)];
        for layer in 0..40 {
            let (start, old) = (tree.nodes.len(), states.len());
            for _ in 0..below(200) {
                let from = states[below(old)];
                let node = PlanNode {
                    parent: from.witness,
                    option: layer,
                };
                states.push(state(
                    add_node(&mut tree.nodes, node).unwrap(),
                    from.repairs + 1,
                ));
            }
            // The first state is the empty plan, which nothing drops.
            let mut place = 0;
            states.retain(|_| {
                place += 1;
                place == 1 || below(3) == 0
            });
            tree.finish_layer(&mut states, start, None);
            let ends = |tree: &PlanTree, states: &[ScheduleState]| -> Vec<u32> {
                let listed = tree.finished().layers.iter().map(|plan| plan.node);
                states
                    .iter()
                    .map(|state| state.witness)
                    .chain(listed)
                    .collect()
            };
            let plans = |tree: &PlanTree, ends: &[u32]| -> Vec<Vec<u32>> {
                let plan = |&end: &u32| chain(&tree.nodes, end).collect();
                ends.iter().map(plan).collect()
            };
            let (old_ends, old_nodes) = (ends(&tree, &states), tree.nodes.clone());
            let old = plans(&tree, &old_ends);
            let mut live = BTreeSet::new();
            for &end in &old_ends {
                let mut node = end;
                while node != NONE && live.insert(node) {
                    node = old_nodes[node as usize].parent;
                }
            }
            let refused = seed % 3 == 0 && layer % 5 != 4;
            let refusals = [0, 1 + u64::from(layer % 2)][usize::from(refused)];
            let before = tree.nodes.len();
            with_refusals(refusals, || tree.drop_dead(&mut states));
            let new_ends = ends(&tree, &states);
            assert_eq!(plans(&tree, &new_ends), old, "seed {seed}, layer {layer}");
            if tree.nodes.len() == before {
                assert!(live.len() == before || refused);
                continue;
            }
            dropped += before - tree.nodes.len();
            assert_eq!(tree.nodes.len(), live.len());
            assert_eq!(tree.drop_at, FIRST_DROP);
            // The live nodes, in their old order.
            for (&(mut old), node) in live.iter().zip(&tree.nodes) {
                assert_eq!(old_nodes[old as usize].option, node.option);
                old = old_nodes[old as usize].parent;
                let place = live.range(..old).count() as u32;
                assert_eq!(node.parent, if old == NONE { NONE } else { place });
            }
        }
    }
    assert!(dropped > 100_000, "{dropped}");
}

/// A problem on a few small resources whose dense search has many dead nodes.
fn dense_problem(seed: u64) -> Option<WeightedRepairProblem> {
    let mut state = seed;
    let mut below = |limit: u64| (split_mix(&mut state) % limit) as u32;
    let width = [1, 2, 2, 3][below(4) as usize];
    let capacity = 12 + below(18);
    let most = 4 + u64::from(below(12));
    let families: Vec<Vec<Vec<u32>>> = (0..15 + below(20))
        .map(|_| {
            let option = |below: &mut dyn FnMut(u64) -> u32| {
                let load = |below: &mut dyn FnMut(u64) -> u32| match below(5) {
                    0 => 0,
                    _ => 1 + below(most),
                };
                (0..width).map(|_| load(below)).collect()
            };
            (0..1 + below(3)).map(|_| option(&mut below)).collect()
        })
        .collect();
    let problem = WeightedRepairProblem::from_families(&vec![capacity; width], &families).ok()?;
    (problem.dense_route() == Some(DenseRoute::General)).then_some(problem)
}

/// What a dense search gives under a limit: its answer and its work, or the plan
/// that it left and the count that goes with it.
fn dense(
    problem: &WeightedRepairProblem,
    parallel: bool,
    max_work: u64,
) -> Result<(WeightedParallelRepairResult, u64), (StoppedPlan, Option<u32>)> {
    let limits = ScheduleLimits {
        max_work,
        timeout: None,
    };
    let mut governor = Governor::new(limits);
    let workspace = &mut WeightedRepairWorkspace::new();
    match problem.solve_dense_lattice_governed(workspace, parallel, &mut governor) {
        Ok(answer) => {
            let work = answer.work();
            Ok((answer, work))
        }
        Err(_) => Err((governor.best.unwrap(), governor.counted)),
    }
}

#[test]
fn a_dense_search_that_drops_nodes_gives_and_leaves_the_same_plans() {
    let (mut problems, mut stops, mut drops) = (0, 0, 0);
    // The last of these leaves other plans when the listed ones are dropped.
    for seed in (0..80).chain([260]) {
        let Some(problem) = dense_problem(seed) else {
            continue;
        };
        let (whole, none) = with_first_drop(usize::MAX, || dense(&problem, false, u64::MAX));
        assert_eq!(none, 0);
        let (answer, work) = whole.unwrap();
        let (again, dropped) = with_first_drop(16, || dense(&problem, false, u64::MAX));
        assert_eq!(again.unwrap(), (answer, work));
        if dropped == 0 {
            continue;
        }
        problems += 1;
        drops += dropped;
        let mut least = 0;
        for step in 1..12 {
            let limit = work * step / 12;
            let kept = with_first_drop(usize::MAX, || dense(&problem, false, limit)).0;
            let (left, _) = with_first_drop(16, || dense(&problem, false, limit));
            assert_eq!(left, kept, "seed {seed}, limit {limit}");
            let Err((plan, counted)) = left else {
                panic!("a search under a lower limit finished");
            };
            let size = plan.assignment.len();
            assert!(size >= least && size >= counted.unwrap_or(0) as usize);
            least = size;
            stops += 1;
        }
    }
    assert!(
        problems > 20 && stops > 200 && drops > 60,
        "{problems} {stops} {drops}"
    );
}

#[test]
fn a_search_refuses_more_nodes_than_have_an_index() {
    // The last index is the sign for no node.
    assert_eq!(MOST_NODES, u32::MAX as usize);
    // Two demands with two options each, all of which fit and are kept: the
    // layers add 2 and then 6 nodes, one for each state and option.
    let families = vec![vec![vec![1, 0], vec![0, 1]], vec![vec![4, 0], vec![0, 4]]];
    let problem = WeightedRepairProblem::from_families(&[9, 9], &families).unwrap();
    assert_eq!(problem.dense_route(), Some(DenseRoute::General));
    for (most, refused) in [(8, false), (7, true), (2, true), (1, true)] {
        MOST.set(most);
        let answers = [problem.solve(), problem.solve_dense_lattice()];
        MOST.set(MOST_NODES);
        for answer in answers {
            let expected = match refused {
                true => Err(SchedulerError::TooLarge),
                false => Ok(2),
            };
            assert_eq!(
                answer.map(|answer| answer.repaired_count()),
                expected,
                "{most}"
            );
        }
    }
}

#[cfg(feature = "parallel")]
#[test]
fn four_threads_drop_nodes_as_one_does() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .unwrap();
    // Large enough for the parallel table pass.
    let problem = generic_load_instance(0xbead, 2, 24, 4, 40, 300);
    let (expected, drops) = with_first_drop(64, || dense(&problem, false, u64::MAX));
    assert!(drops > 1);
    let work = expected.as_ref().unwrap().1;
    assert_eq!(expected, dense(&problem, false, u64::MAX));
    for limit in [work / 3, work / 2, work * 4 / 5, u64::MAX] {
        let one = with_first_drop(64, || dense(&problem, false, limit)).0;
        let four = pool.install(|| with_first_drop(64, || dense(&problem, true, limit)));
        assert_eq!(four.0, one);
        assert!(four.1 > 0);
    }
}

#[test]
fn a_sparse_search_that_drops_nodes_gives_the_same_plan_and_records() {
    let mut drops = 0;
    for seed in 0..24 {
        let problem = generic_load_instance(seed, 3, 11, 3, 9, 24);
        let clamped = (problem.clone()).with_dominance_mode(DominanceMode::ClampedSuffix);
        let bounded = problem.clone().with_count_bound();
        let mut bare = bounded.clone();
        bare.count_bound.as_mut().unwrap().plan = Box::default();
        for problem in [&problem, &clamped, &bounded, &bare] {
            for records in [0, 5, usize::MAX] {
                let solve = |first| {
                    with_first_drop(first, || {
                        with_record_limit(records, || problem.solve().unwrap())
                    })
                };
                let (kept, _) = solve(usize::MAX);
                let (dropped, times) = solve(8);
                drops += times;
                assert_eq!((dropped.work(), &dropped), (kept.work(), &kept));
                assert_eq!(dropped.dominance_witnesses, kept.dominance_witnesses);
                assert_eq!(dropped.count_bound, kept.count_bound);
                assert_eq!(dropped.replay_dominance(), kept.replay_dominance());
                dropped.replay_dominance().unwrap();
                if problem.count_bound.is_some() {
                    problem.replay_count_bounds(&dropped).unwrap();
                }
            }
        }
    }
    assert!(drops > 400, "{drops}");
}
