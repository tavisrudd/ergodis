use super::*;
use crate::applications::{schedule_repair_dag, RepairTask};

#[test]
fn state_table_sizing_refuses_arithmetic_overflow() {
    for states in [usize::MAX, usize::MAX / 2] {
        let result = std::panic::catch_unwind(|| state_table_size(states));
        assert!(result.is_ok(), "state count {states} must not panic");
        assert_eq!(result.unwrap(), Err(PrecedenceSurfaceError::Shape));
    }
    assert_eq!(state_table_size(1), Ok(2));
    assert_eq!(state_table_size(3), Ok(8));
    let largest = 1_usize << (usize::BITS - 2);
    assert_eq!(state_table_size(largest), Ok(largest * 2));
}

#[test]
fn small_control_has_an_unsettled_cell_before_state_pool_sizing() {
    let predecessors = [0_u64; 32];
    let mut loads = [0_u16; 32];
    loads[..6].copy_from_slice(&[2, 2, 2, 3, 3, 3]);
    let surface = PrecedenceSurface::new(&predecessors, &loads, &[5], 1).unwrap();
    assert!(surface.counters().open_cells > 0);
}

#[test]
fn advancing_work_keeps_cumulative_future_supply() {
    let offsets = [0, 0, 0, 1, 2, 2];
    let parents = [0, 1];
    let loads = [
        [1, 0, 0, 0],
        [1, 0, 0, 0],
        [0, 1, 0, 0],
        [0, 1, 0, 0],
        [1, 0, 0, 0],
    ];
    let capacity = [2, 1, u32::MAX, u32::MAX];
    let input = PipelineInput {
        offsets: &offsets,
        parents: &parents,
        loads: &loads,
        capacity: &capacity,
        weights: [1, 2, 0, 0],
    };
    let mut scratch = PipelineScratch {
        future: [0; MAX_BOUNDED_TASKS],
        generation: 0,
        selected: [0; MAX_BOUNDED_TASKS],
        ready: [0; MAX_BOUNDED_TASKS],
        placed: [0; MAX_BOUNDED_TASKS],
    };
    scratch.selected[0] = 1;
    let (_, allocations) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..1_000 {
            assert_eq!(
                input.score(&mut scratch, 1, 1),
                input.score(&mut scratch, 4, 1)
            );
        }
    });
    assert_eq!(allocations, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn pipeline_scheduling_replays_without_hot_allocations() {
    let required: [&[u32]; 5] = [&[], &[], &[0], &[1], &[]];
    let loads = [
        [1, 0, 0, 0],
        [1, 0, 0, 0],
        [0, 1, 0, 0],
        [0, 1, 0, 0],
        [1, 0, 0, 0],
    ];
    let capacity = [2, 1, u32::MAX, u32::MAX];
    for _ in 0..10 {
        let mut slots = [0u16; 5];
        let (count, _) = pipeline_schedule(
            &required,
            &loads,
            &capacity,
            &[2, 2, 1, 1, 1],
            2,
            &mut slots,
        );
        let count = count.unwrap();
        let mut used = [[0u32; LANES]; 5];
        for task in 0..5 {
            assert!(required[task]
                .iter()
                .all(|&parent| slots[parent as usize] < slots[task]));
            add(&mut used[slots[task] as usize], &loads[task]);
        }
        assert!(used[..count as usize]
            .iter()
            .all(|row| fits(row, &capacity)));
    }
}

/// Deterministic random DAGs: task `i` may depend on earlier tasks only.
fn instance(seed: u64, tasks: usize, dimensions: usize) -> (Vec<u64>, Vec<u16>) {
    let mut state = seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut predecessors = vec![0u64; tasks];
    for (task, mask) in predecessors.iter_mut().enumerate() {
        for earlier in 0..task {
            if next() % 4 == 0 {
                *mask |= 1 << earlier;
            }
        }
    }
    let loads = (0..tasks * dimensions)
        .map(|_| (next() % 3) as u16)
        .collect();
    (predecessors, loads)
}

/// Check a schedule: every task once, after its predecessors, within capacity.
fn replay(predecessors: &[u64], loads: &[u16], capacity: &[u16], batches: &[u64]) {
    let dimensions = capacity.len();
    let mut done = 0u64;
    for &batch in batches {
        assert_ne!(batch, 0);
        assert_eq!(batch & done, 0, "a task runs twice");
        let mut used = vec![0u32; dimensions];
        for task in 0..predecessors.len() {
            if batch & (1 << task) != 0 {
                assert_eq!(
                    predecessors[task] & !done,
                    0,
                    "a task runs before a predecessor"
                );
                for d in 0..dimensions {
                    used[d] += u32::from(loads[task * dimensions + d]);
                }
            }
        }
        assert!(used.iter().zip(capacity).all(|(&u, &c)| u <= u32::from(c)));
        done |= batch;
    }
    assert_eq!(
        done,
        (1u64 << predecessors.len()) - 1,
        "a task is never run"
    );
}

/// Layered work with a sink after each top task: tasks of the first
/// dimension, each top task followed by one task of the second, so the
/// sinks are twins.
fn layered_instance(seed: u64, lower: usize, top: usize) -> (Vec<u64>, Vec<u16>) {
    let (mut predecessors, _) = instance(seed, lower + top, 1);
    let mut loads = [1u16, 0].repeat(lower + top);
    for task in lower..lower + top {
        predecessors.push(1u64 << task);
        loads.extend([0, 1]);
    }
    (predecessors, loads)
}

/// Rollout-shaped work: a root, libraries after it, and per service a
/// chain of `stages` tasks after the root and one or two libraries, the
/// chain alternating between the two dimensions. Services that share
/// libraries form interchangeable strands, and libraries with a single
/// service extend them. Predecessor lists are direct or transitive by
/// seed, and task indices are shuffled so that strand ranks disagree
/// with first-task order.
fn rollout_instance(
    seed: u64,
    libraries: usize,
    services: usize,
    stages: usize,
) -> (Vec<u64>, Vec<u16>) {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let transitive = seed % 2 == 0;
    let mut predecessors = vec![0u64];
    let mut loads = vec![1u16, 0];
    predecessors.resize(1 + libraries, 1);
    loads.resize(2 * (1 + libraries), 0);
    for library in 1..=libraries {
        loads[2 * library] = 1;
    }
    for _ in 0..services {
        let mut first = 1u64 | 1 << (1 + next() as usize % libraries);
        if next() % 3 == 0 {
            first |= 1 << (1 + next() as usize % libraries);
        }
        let mut chain = first;
        for stage in 0..stages {
            let task = predecessors.len();
            predecessors.push(if transitive || stage == 0 {
                chain
            } else {
                1u64 << (task - 1)
            });
            loads.extend(if stage % 2 == 0 { [1, 0] } else { [0, 1] });
            chain |= 1u64 << task;
        }
    }
    let tasks = predecessors.len();
    let mut place: Vec<usize> = (0..tasks).collect();
    for i in (1..tasks).rev() {
        place.swap(i, next() as usize % (i + 1));
    }
    let mut shuffled = vec![0u64; tasks];
    let mut shuffled_loads = vec![0u16; 2 * tasks];
    for task in 0..tasks {
        shuffled[place[task]] = (0..tasks)
            .filter(|&earlier| predecessors[task] & (1u64 << earlier) != 0)
            .fold(0u64, |mask, earlier| mask | 1u64 << place[earlier]);
        shuffled_loads[2 * place[task]..2 * place[task] + 2]
            .copy_from_slice(&loads[2 * task..2 * task + 2]);
    }
    (shuffled, shuffled_loads)
}

#[test]
fn interchangeable_strands_are_counted() {
    // A root and `k` two-task strands after it: one finished set for the
    // empty start, then per count of finished first tasks and finished
    // strands, at most one.
    for k in [3usize, 12, 30] {
        let mut predecessors = vec![0u64];
        let mut loads = vec![1u16, 0];
        for strand in 0..k {
            predecessors.extend([1, 1u64 << (2 * strand + 1)]);
            loads.extend([1, 0, 0, 1]);
        }
        let bound = 1 + (k + 1) * (k + 2) / 2;
        let mut surface =
            PrecedenceSurface::new(&predecessors, &loads, &[2, 2], bound as u32).unwrap();
        surface.build().unwrap();
        assert!(surface.counters().states as usize <= bound);
        let mut batches = vec![0u64; predecessors.len()];
        let slots = surface.query(&[1, 1], &mut batches).unwrap().unwrap();
        assert_eq!(usize::from(slots), k + 2);
        replay(
            &predecessors,
            &loads,
            &[1, 1],
            &batches[..usize::from(slots)],
        );
    }
}

/// Random, layered and rollout-shaped instances: seed, predecessor
/// masks, loads and dimensions.
fn fixtures() -> Vec<(u64, Vec<u64>, Vec<u16>, usize)> {
    let random = (0..40u64).map(|seed| {
        let tasks = 3 + (seed % 9) as usize;
        let dimensions = 1 + (seed % 2) as usize;
        let (predecessors, loads) = instance(seed, tasks, dimensions);
        (seed, predecessors, loads, dimensions)
    });
    let layered = (0..12u64).map(|seed| {
        let (predecessors, loads) =
            layered_instance(seed, 2 + (seed % 3) as usize, 2 + (seed % 4) as usize);
        (100 + seed, predecessors, loads, 2)
    });
    let rollouts = (0..24u64).map(|seed| {
        let stages = 1 + (seed % 3) as usize;
        let services = [7, 5, 4][stages - 1];
        let (predecessors, loads) =
            rollout_instance(seed, 2 + (seed % 3) as usize, services, stages);
        (200 + seed, predecessors, loads, 2)
    });
    random.chain(layered).chain(rollouts).collect()
}

fn repair_tasks(predecessors: &[u64], loads: &[u16], dimensions: usize) -> Vec<RepairTask> {
    (0..predecessors.len())
        .map(|task| RepairTask {
            predecessors: predecessors[task],
            loads: loads[task * dimensions..(task + 1) * dimensions].into(),
        })
        .collect()
}

fn capacity_of(surface: &PrecedenceSurface, cell: usize, dimensions: usize) -> Vec<u16> {
    surface.cells[cell][..dimensions]
        .iter()
        .map(|&c| c as u16)
        .collect()
}

#[test]
#[allow(clippy::needless_range_loop)]
fn every_cell_matches_the_single_capacity_scheduler() {
    // Cells closed by the bounds before any slot, cells where the search
    // beat the incumbent, and bound rejections, over all fixtures.
    let (mut closed, mut improved, mut pruned) = (0, 0, 0);
    for (seed, predecessors, loads, dimensions) in fixtures() {
        let tasks = predecessors.len();
        let maxima = vec![3u16; dimensions];
        let mut surface = PrecedenceSurface::new(&predecessors, &loads, &maxima, 1 << 14).unwrap();
        surface.build().unwrap();
        pruned += surface.counters().pruned;
        let repair = repair_tasks(&predecessors, &loads, dimensions);
        // The search's bound of the whole task set equals the bound of
        // the incumbents before any slot.
        let every: Vec<u16> = (0..surface.cells() as u16).collect();
        let mut root = vec![0u8; surface.cells()];
        let mut per_capacity = surface.per_capacity.clone();
        let mut columns = Columns::new(&surface.bounds);
        columns.fill(&surface.bounds, &surface.cells, &every);
        surface.bounds.bound(
            surface.all,
            &surface.cells,
            &every,
            &columns,
            &mut per_capacity,
            &mut root,
        );
        let mut batches = vec![0u64; tasks];
        for cell in 0..surface.cells() {
            let capacity = capacity_of(&surface, cell, dimensions);
            let reference = schedule_repair_dag(&capacity, &repair, 1 << 24);
            let answer = surface.query(&capacity, &mut batches).unwrap();
            let plan = surface.plan(&capacity, &mut batches).unwrap();
            assert_eq!(plan.map(|p| p.slots), answer);
            assert!(plan.is_none_or(|p| p.lower == p.slots));
            match (answer, reference) {
                (Some(slots), Ok(reference)) => {
                    assert_eq!(slots, reference.slots, "seed {seed} capacity {capacity:?}");
                    replay(
                        &predecessors,
                        &loads,
                        &capacity,
                        &batches[..usize::from(slots)],
                    );
                    let (lower, upper) = (surface.lower[cell], surface.upper[cell]);
                    assert!(lower <= slots && slots <= upper, "seed {seed} {capacity:?}");
                    assert_eq!(u16::from(root[cell]), lower, "seed {seed} {capacity:?}");
                    replay(
                        &predecessors,
                        &loads,
                        &capacity,
                        &surface.upper_batches[cell * tasks..cell * tasks + usize::from(upper)],
                    );
                    closed += usize::from(lower == upper);
                    improved += usize::from(slots < upper);
                }
                (None, Err(_)) => assert_eq!(surface.upper[cell], UNREACHED),
                (answer, reference) => {
                    panic!("seed {seed} capacity {capacity:?}: {answer:?} against {reference:?}")
                }
            }
        }
    }
    assert!(
        closed > 0 && improved > 0 && pruned > 0,
        "{closed} {improved} {pruned}"
    );
}

#[test]
fn past_the_state_capacity_every_cell_keeps_a_schedule_and_a_bound() {
    let (mut stopped, mut gaps) = (0, 0);
    for (seed, predecessors, loads, dimensions) in fixtures() {
        let tasks = predecessors.len();
        let maxima = vec![3u16; dimensions];
        let mut whole = PrecedenceSurface::new(&predecessors, &loads, &maxima, 1 << 14).unwrap();
        whole.build().unwrap();
        let needed = whole.counters().states as u32;
        if needed < 3 {
            continue;
        }
        let mut surface =
            PrecedenceSurface::new(&predecessors, &loads, &maxima, needed / 2).unwrap();
        assert_eq!(surface.build(), Err(PrecedenceSurfaceError::WorkspaceLimit));
        assert!(surface.is_exhausted());
        assert_eq!(
            surface.advance_build(1),
            Err(PrecedenceSurfaceError::WorkspaceLimit)
        );
        stopped += 1;
        let repair = repair_tasks(&predecessors, &loads, dimensions);
        let mut batches = vec![0u64; tasks];
        for cell in 0..surface.cells() {
            let capacity = capacity_of(&surface, cell, dimensions);
            assert_eq!(
                surface.query(&capacity, &mut batches),
                Err(PrecedenceSurfaceError::NotBuilt)
            );
            let plan = surface.plan(&capacity, &mut batches).unwrap();
            let reference = schedule_repair_dag(&capacity, &repair, 1 << 24);
            match (plan, reference) {
                (Some(plan), Ok(reference)) => {
                    assert!(plan.lower <= reference.slots && reference.slots <= plan.slots);
                    if plan.lower == plan.slots {
                        assert_eq!(plan.slots, reference.slots);
                    }
                    gaps += usize::from(plan.lower < plan.slots);
                    replay(
                        &predecessors,
                        &loads,
                        &capacity,
                        &batches[..usize::from(plan.slots)],
                    );
                }
                (None, Err(_)) => {}
                (plan, reference) => panic!("seed {seed} {capacity:?}: {plan:?} {reference:?}"),
            }
        }
        surface.reset_build();
        assert!(!surface.is_exhausted());
    }
    assert!(stopped > 0 && gaps > 0, "{stopped} {gaps}");
}

#[test]
fn bounds_past_the_task_limit_hold_a_valid_schedule() {
    // Three rollout-shaped parts side by side, beyond 63 tasks: replay
    // each incumbent from its slots and check the bound against it.
    let mut predecessors: Vec<Vec<u32>> = Vec::new();
    let mut loads = Vec::new();
    for part in 0..4u64 {
        let (masks, part_loads) = rollout_instance(part, 3, 9, 2);
        let base = predecessors.len() as u32;
        for mask in masks {
            predecessors.push(ones(mask).map(|t| base + t as u32).collect());
        }
        loads.extend(part_loads);
    }
    let tasks = predecessors.len();
    assert!(tasks > MAX_PRECEDENCE_TASKS);
    let bounds = PrecedenceBounds::new(&predecessors, &loads, &[4, 3]).unwrap();
    assert_eq!(bounds.cells(), 12);
    let mut slots = vec![0u16; tasks];
    let mut closed = 0;
    for runners in 1..=4u16 {
        for deploys in 1..=3u16 {
            let plan = bounds
                .plan(&[runners, deploys], &mut slots)
                .unwrap()
                .unwrap();
            assert!(plan.lower <= plan.slots);
            closed += usize::from(plan.lower == plan.slots);
            let mut used = vec![[0u32; 2]; usize::from(plan.slots)];
            for task in 0..tasks {
                let slot = usize::from(slots[task]);
                for &p in &predecessors[task] {
                    assert!(
                        usize::from(slots[p as usize]) < slot,
                        "a task before its predecessor"
                    );
                }
                used[slot][0] += u32::from(loads[2 * task]);
                used[slot][1] += u32::from(loads[2 * task + 1]);
            }
            assert!(used.iter().all(|u| u[0] <= u32::from(runners)
                && u[1] <= u32::from(deploys)
                && u[0] + u[1] > 0));
            // Rebuilds over runners, after the root rebuild.
            let rebuilds = loads.iter().step_by(2).map(|&l| u32::from(l)).sum::<u32>();
            assert!(u32::from(plan.lower) >= rebuilds.div_ceil(u32::from(runners)));
        }
    }
    assert!(closed > 0);
    assert_eq!(
        PrecedenceBounds::new(&[vec![1u32], vec![0]], &[1, 1], &[2])
            .unwrap()
            .plan(&[1], &mut slots),
        Ok(None),
        "a cycle has no schedule"
    );
    assert_eq!(
        PrecedenceBounds::new(&[vec![0u32]], &[1], &[2]).err(),
        Some(PrecedenceSurfaceError::Shape)
    );
}

#[test]
fn a_reset_clears_only_the_sets_a_build_kept() {
    let (predecessors, loads) = instance(5, 10, 2);
    let mut surface = PrecedenceSurface::new(&predecessors, &loads, &[3, 3], 1 << 16).unwrap();
    for _ in 0..3 {
        surface.build().unwrap();
        assert!(surface.counters().states > 1);
        surface.reset_build();
        assert_eq!(
            surface.table.iter().filter(|&&slot| slot != NONE).count(),
            1
        );
    }
}

#[test]
fn stepwise_build_matches_one_build() {
    let (predecessors, loads) = instance(7, 12, 2);
    let mut whole = PrecedenceSurface::new(&predecessors, &loads, &[3, 2], 1 << 14).unwrap();
    whole.build().unwrap();
    let mut steps = PrecedenceSurface::new(&predecessors, &loads, &[3, 2], 1 << 14).unwrap();
    while !steps.advance_build(3).unwrap() {}
    assert_eq!(whole.counters(), steps.counters());
    let (mut a, mut b) = (vec![0u64; 12], vec![0u64; 12]);
    for runners in 1..=3 {
        for slots in 1..=2 {
            assert_eq!(
                whole.query(&[runners, slots], &mut a).unwrap(),
                steps.query(&[runners, slots], &mut b).unwrap()
            );
            assert_eq!(a, b);
        }
    }
    steps.reset_build();
    assert_eq!(
        steps.query(&[1, 1], &mut b),
        Err(PrecedenceSurfaceError::NotBuilt)
    );
}

#[test]
fn shape_and_capacity_errors() {
    assert_eq!(
        PrecedenceSurface::new(&[1], &[1], &[1], 8).err(),
        Some(PrecedenceSurfaceError::Shape),
        "a task cannot precede itself"
    );
    assert_eq!(
        PrecedenceSurface::new(&[0, 4], &[1, 1], &[1], 8).err(),
        Some(PrecedenceSurfaceError::Shape),
        "a predecessor must be a task"
    );
    assert_eq!(
        PrecedenceSurface::new(&[0], &[1], &[0], 8).err(),
        Some(PrecedenceSurfaceError::Shape)
    );
    let (predecessors, loads) = instance(7, 14, 2);
    let mut surface = PrecedenceSurface::new(&predecessors, &loads, &[3, 3], 8).unwrap();
    assert_eq!(surface.build(), Err(PrecedenceSurfaceError::WorkspaceLimit));
    let mut surface = PrecedenceSurface::new(&[0, 1], &[2, 1], &[2], 8).unwrap();
    surface.build().unwrap();
    let mut batches = [0u64; 2];
    assert_eq!(
        surface.query(&[1], &mut batches),
        Ok(None),
        "a load above capacity"
    );
    assert_eq!(surface.query(&[2], &mut batches), Ok(Some(2)));
    assert_eq!(batches, [1, 2]);
    assert_eq!(
        surface.query(&[3], &mut batches),
        Err(PrecedenceSurfaceError::Capacity)
    );
    let mut empty = PrecedenceSurface::new(&[], &[], &[2, 2], 1).unwrap();
    empty.build().unwrap();
    assert_eq!(empty.query(&[2, 1], &mut []), Ok(Some(0)));
}

#[test]
fn the_search_allocates_nothing_after_construction() {
    // Bounds close some cells and prune others, so new sets are bounded
    // in the hot loop.
    let (predecessors, loads) = instance(7, 18, 2);
    let mut surface = PrecedenceSurface::new(&predecessors, &loads, &[3, 3], 1 << 15).unwrap();
    surface.build().unwrap();
    let warm = surface.counters();
    assert!(
        warm.batches > warm.states && warm.states > 64 && warm.pruned > 0,
        "{warm:?}"
    );
    for _ in 0..4 {
        surface.reset_build();
        let (result, events) = ergodis_test_alloc::measure_allocations(|| {
            while !surface.advance_build(17)? {}
            Ok::<_, PrecedenceSurfaceError>(())
        });
        result.unwrap();
        assert_eq!(surface.counters(), warm);
        assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    }
}

#[test]
fn proved_chain_budgets_reserve_only_the_empty_root() {
    let predecessors = [0, 1, 2, 4];
    let loads = [1, 0, 0, 1, 1, 0, 0, 1];
    let mut surface = PrecedenceSurface::new(&predecessors, &loads, &[4, 4], 1 << 19).unwrap();
    assert_eq!(surface.masks.len(), 1);
    assert!(surface.workspace_bytes() < 1024);
    surface.build().unwrap();
    assert_eq!(surface.counters().states, 1);
    let mut batches = [0; 4];
    for runners in 1..=4 {
        for slots in 1..=4 {
            let capacity = [runners, slots];
            let plan = surface.plan(&capacity, &mut batches).unwrap().unwrap();
            assert_eq!((plan.lower, plan.slots), (4, 4));
            replay(&predecessors, &loads, &capacity, &batches);
        }
    }
}

#[test]
fn a_finite_mask_pool_completes_nontrivial_small_searches() {
    for seed in 0..32 {
        let (predecessors, loads) = instance(seed, 8, 2);
        let mut surface = PrecedenceSurface::new(&predecessors, &loads, &[3, 3], 1 << 19).unwrap();
        if surface.open_count == 0 {
            continue;
        }
        assert_eq!(surface.masks.len(), 256);
        surface.build().unwrap();
        let mut batches = [0; 8];
        for runners in 1..=3 {
            for slots in 1..=3 {
                let capacity = [runners, slots];
                if let Some(plan) = surface.plan(&capacity, &mut batches).unwrap() {
                    assert_eq!(plan.lower, plan.slots);
                    replay(
                        &predecessors,
                        &loads,
                        &capacity,
                        &batches[..usize::from(plan.slots)],
                    );
                }
            }
        }
        return;
    }
    panic!("the fixture set must exercise an unsettled budget");
}

#[test]
fn occupied_bound_levels_match_full_grid() {
    let mut cases: Vec<(Vec<Vec<u32>>, Vec<u16>)> = (0..16)
        .map(|seed| {
            let (masks, loads) = instance(seed, 4 + seed as usize % 24, 2);
            (
                masks
                    .into_iter()
                    .map(|mask| ones(mask).map(|t| t as u32).collect())
                    .collect(),
                loads,
            )
        })
        .collect();
    for tasks in [0, 63, 64, 65, 70] {
        let predecessors = (0..tasks)
            .map(|t| if t == 0 { vec![] } else { vec![(t - 1) as u32] })
            .collect();
        cases.push((predecessors, [1, 1].repeat(tasks)));
    }
    let mut contended = Vec::new();
    let mut loads = Vec::new();
    for layer in 0..3 {
        for task in 0..12 {
            contended.push(if layer == 0 {
                vec![]
            } else {
                ((layer - 1) * 12..layer * 12).collect()
            });
            loads.extend(if task % 2 == 0 { [1, 0] } else { [0, 1] });
        }
    }
    cases.push((contended, loads));
    for (predecessors, loads) in cases {
        let tasks = predecessors.len();
        let mut heads = vec![0usize; tasks];
        for task in 0..tasks {
            heads[task] = predecessors[task]
                .iter()
                .map(|&p| heads[p as usize] + 1)
                .max()
                .unwrap_or(0);
        }
        let mut tails = vec![1usize; tasks];
        for task in (0..tasks).rev() {
            for &p in &predecessors[task] {
                tails[p as usize] = tails[p as usize].max(tails[task] + 1);
            }
        }
        let chain = (0..tasks).map(|t| heads[t] + tails[t]).max().unwrap_or(0) as u64;
        let bounds = PrecedenceBounds::new(&predecessors, &loads, &[3, 3]).unwrap();
        for cell in 0..bounds.cells() {
            let capacity = bounds.grid[cell];
            if (0..tasks).any(|t| (0..2).any(|d| u32::from(loads[t * 2 + d]) > capacity[d])) {
                assert_eq!(bounds.lower[cell], UNREACHED);
                continue;
            }
            let mut full = chain;
            for a in 0..BOUND_LEVELS {
                for b in 0..BOUND_LEVELS {
                    for d in 0..2 {
                        let load: u64 = (0..tasks)
                            .filter(|&t| heads[t].min(63) >= a && tails[t].min(64) > b)
                            .map(|t| u64::from(loads[t * 2 + d]))
                            .sum();
                        if load > 0 {
                            full = full.max((a + b) as u64 + load.div_ceil(u64::from(capacity[d])));
                        }
                    }
                }
            }
            assert_eq!(
                u64::from(bounds.lower[cell]),
                full,
                "tasks {tasks}, cell {cell}"
            );
        }
    }
}

#[test]
fn bound_scans_allocate_nothing() {
    let mut sums = vec![0u64; 3 * 3 * LANES];
    let capacity = [3, 3, u32::MAX, u32::MAX];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..100 {
            sums.fill(0);
            sums[0] = 1;
            accumulate_bound_sums::<false>(&mut sums, 3, 3, 2);
            assert_eq!(bound_from_sums(&sums, 3, 3, 2, &capacity, 0), 1);
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn beam_finishes_wide_ready_layer_and_surface_keeps_a_valid_incumbent() {
    let roots: Vec<u32> = (0..42).collect();
    let mut predecessors = vec![Vec::<u32>::new(); 48];
    for row in &mut predecessors[42..] {
        *row = roots.clone();
    }
    let mut loads = vec![1u16; 42];
    loads.extend([38, 32, 19, 13, 13, 13]);
    let required: Vec<&[u32]> = predecessors.iter().map(Vec::as_slice).collect();
    let rows: Vec<[u32; LANES]> = loads.iter().map(|&v| [u32::from(v), 0, 0, 0]).collect();
    let mut tail = [1u32; 48];
    tail[..42].fill(2);
    let capacity = [64, u32::MAX, u32::MAX, u32::MAX];
    let mut old_slots = [0u16; 48];
    let old = crate::precedence_witness::beam::<1, false>(
        &required,
        &rows,
        &tail,
        &capacity,
        3,
        &mut old_slots,
    );
    assert_eq!(old, (false, 16_777_216));
    let mut masks = vec![0u64; 48];
    let root_mask = (1u64 << 42) - 1;
    masks[42..].fill(root_mask);
    let mut surface = PrecedenceSurface::new(&masks, &loads, &[64], 1).unwrap();
    let mut batches = [0u64; 48];
    assert_eq!(surface.build(), Err(PrecedenceSurfaceError::WorkspaceLimit));
    let result = surface.plan(&[64], &mut batches).unwrap().unwrap();
    assert_eq!((result.lower, result.slots), (3, 3));
    replay(&masks, &loads, &[64], &batches[..3]);
}

#[test]
fn beam_whole_ready_matches_completed_subset_enumeration() {
    for seed in 0..32u64 {
        let tasks = 4 + seed as usize % 9;
        let (masks, loads) = instance(seed, tasks, 2);
        let predecessors: Vec<Vec<u32>> = masks
            .iter()
            .map(|&m| ones(m).map(|t| t as u32).collect())
            .collect();
        let required: Vec<&[u32]> = predecessors.iter().map(Vec::as_slice).collect();
        let rows: Vec<[u32; LANES]> = loads
            .chunks_exact(2)
            .map(|r| [u32::from(r[0]), u32::from(r[1]), 0, 0])
            .collect();
        let mut tail = vec![1u32; tasks];
        for t in (0..tasks).rev() {
            for &p in &predecessors[t] {
                tail[p as usize] = tail[p as usize].max(tail[t] + 1);
            }
        }
        for cap in [2, 4, 16] {
            let capacity = [cap, cap, u32::MAX, u32::MAX];
            for horizon in [2, 4, 6] {
                let mut old_slots = vec![9u16; tasks];
                let mut new_slots = old_slots.clone();
                crate::precedence_witness::candidate_trace();
                let old = crate::precedence_witness::beam::<2, false>(
                    &required,
                    &rows,
                    &tail,
                    &capacity,
                    horizon,
                    &mut old_slots,
                );
                let old_trace = crate::precedence_witness::candidate_trace();
                let new = crate::precedence_witness::beam::<2, true>(
                    &required,
                    &rows,
                    &tail,
                    &capacity,
                    horizon,
                    &mut new_slots,
                );
                let new_trace = crate::precedence_witness::candidate_trace();
                assert_eq!(
                    old_trace, new_trace,
                    "candidate order: seed {seed}, cap {cap}, horizon {horizon}"
                );
                assert!(old.1 < 16_777_216);
                assert_eq!(new.0, old.0, "seed {seed}, cap {cap}, horizon {horizon}");
                assert_eq!(
                    new_slots, old_slots,
                    "seed {seed}, cap {cap}, horizon {horizon}"
                );
                assert!(new.1 <= old.1);
            }
        }
    }
}
