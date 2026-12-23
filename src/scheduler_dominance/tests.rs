use super::*;
use std::cell::Cell;

thread_local! {
    static RECORD_LIMIT: Cell<usize> = const { Cell::new(usize::MAX) };
}

pub(super) fn record_limit() -> usize {
    RECORD_LIMIT.get()
}

/// Runs `solve` with room for at most `limit` deletion records.
pub(crate) fn with_record_limit<T>(limit: usize, solve: impl FnOnce() -> T) -> T {
    RECORD_LIMIT.set(limit);
    let result = solve();
    RECORD_LIMIT.set(usize::MAX);
    result
}

fn layout() -> DominanceLayout {
    DominanceLayout::new(&[7, 7, 7]).unwrap()
}

#[test]
fn lanes_round_trip_through_the_packed_layout() {
    let layout = layout();
    let packed = layout.pack(&[0, 5, 7]).unwrap();
    assert_eq!(layout.lane(packed, 0), 0);
    assert_eq!(layout.lane(packed, 1), 5);
    assert_eq!(layout.lane(packed, 2), 7);
    assert_eq!(packed & layout.guard, 0);
}

#[test]
fn packed_comparison_agrees_with_the_coordinate_comparison() {
    let layout = DominanceLayout::new(&[5, 9]).unwrap();
    for left0 in 0..=5u32 {
        for left1 in 0..=9u32 {
            for right0 in 0..=5u32 {
                for right1 in 0..=9u32 {
                    let left = layout.pack(&[left0, left1]).unwrap();
                    let right = layout.pack(&[right0, right1]).unwrap();
                    assert_eq!(
                        layout.dominates_packed(left, right),
                        left0 >= right0 && left1 >= right1,
                        "({left0},{left1}) >= ({right0},{right1})"
                    );
                }
            }
        }
    }
}

#[test]
fn wide_capacities_have_no_layout() {
    assert!(DominanceLayout::new(&[u32::MAX; 4]).is_none());
    assert!(DominanceLayout::new(&[]).is_none());
}

#[test]
fn replay_accepts_an_honest_witness_and_rejects_every_forgery() {
    let layout = layout();
    let genuine = DominanceWitness {
        packed_dominator: layout.pack(&[4, 4, 4]).unwrap(),
        packed_pruned: layout.pack(&[1, 2, 3]).unwrap(),
        dominator: 0,
        pruned: 1,
        dominator_repairs: 3,
        pruned_repairs: 3,
    };
    assert_eq!(
        replay_dominance_witnesses(&layout, &[genuine], &[0]).unwrap(),
        1
    );

    let mut forged = genuine;
    forged.packed_pruned = layout.pack(&[1, 2, 5]).unwrap();
    assert_eq!(
        replay_dominance_witnesses(&layout, &[forged], &[0]),
        Err(DominanceReplayError::LoadNotDominating {
            index: 0,
            coordinate: 2
        })
    );

    let mut forged = genuine;
    forged.dominator_repairs = 2;
    assert_eq!(
        replay_dominance_witnesses(&layout, &[forged], &[0]),
        Err(DominanceReplayError::RepairsNotDominating { index: 0 })
    );

    let mut forged = genuine;
    forged.pruned = forged.dominator;
    assert_eq!(
        replay_dominance_witnesses(&layout, &[forged], &[0]),
        Err(DominanceReplayError::SelfDominating { index: 0 })
    );

    let mut forged = genuine;
    forged.packed_dominator |= layout.guard;
    assert_eq!(
        replay_dominance_witnesses(&layout, &[forged], &[0]),
        Err(DominanceReplayError::LaneOutOfRange {
            index: 0,
            coordinate: 0
        })
    );

    assert_eq!(
        replay_dominance_witnesses(&layout, &[genuine], &[1, 0]),
        Err(DominanceReplayError::LayerBoundsNotMonotone { layer: 1 })
    );
}

/// The scan's antichain must equal the baseline all-pairs antichain.
#[test]
fn certified_scan_reproduces_the_all_pairs_antichain() {
    let capacities = [6u32, 6, 6];
    let width = capacities.len();
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..200 {
        let count = (next() % 40) as usize + 1;
        let mut loads = Vec::new();
        let mut states = Vec::new();
        for _ in 0..count {
            let start = loads.len() as u32;
            for &capacity in &capacities {
                loads.push((next() % u64::from(capacity + 1)) as u32);
            }
            states.push(FrontierState {
                load_start: start,
                repairs: (next() % 5) as u32,
            });
        }
        // The frontier never holds two states with the same load vector.
        let mut seen = std::collections::HashSet::new();
        states.retain(|state| {
            let start = state.load_start as usize;
            seen.insert(loads[start..start + width].to_vec())
        });

        for mode in [DominanceMode::Exact, DominanceMode::ClampedSuffix] {
            let suffix = [3, 4, 2];
            let residual = |state: &FrontierState, coordinate: usize| {
                let free = capacities[coordinate] - loads[state.load_start as usize + coordinate];
                if mode == DominanceMode::ClampedSuffix {
                    free.min(suffix[coordinate])
                } else {
                    free
                }
            };
            let expected: Vec<u8> = states
                .iter()
                .enumerate()
                .map(|(index, state)| {
                    u8::from(!states.iter().enumerate().any(|(other_index, other)| {
                        other_index != index
                            && other.repairs >= state.repairs
                            && (0..width).all(|c| residual(other, c) >= residual(state, c))
                            && (other.repairs > state.repairs
                                || other_index < index
                                || (0..width).any(|c| residual(other, c) > residual(state, c)))
                    }))
                })
                .collect();
            let mut storage = DominanceStorage::default();
            storage.begin_solve(&capacities, mode);
            storage.suffix_maximum_mut().copy_from_slice(&suffix);
            let mut keep = Vec::new();
            assert!(storage.prepare(states.len(), 1, &mut keep));
            let (accepted, events) = ergodis_test_alloc::measure_allocations(|| {
                certified_pareto_keep_into(&mut storage, &states, &loads, &capacities, &mut keep)
            });
            assert!(accepted);
            assert_eq!(events, Default::default());
            assert_eq!(keep, expected);
            assert_eq!(
                replay_dominance_witnesses(
                    storage.layout().unwrap(),
                    storage.witnesses(),
                    storage.layer_starts(),
                )
                .unwrap(),
                storage.counters().pruned_states
            );
        }
    }
}

#[test]
fn clamping_prunes_at_least_as_much_as_the_exact_relation() {
    let (capacities, loads, states) = nondominating_frontier();

    let mut keep_exact = Vec::new();
    let mut storage = DominanceStorage::default();
    storage.begin_solve(&capacities, DominanceMode::Exact);
    assert!(storage.prepare(states.len(), 1, &mut keep_exact));
    certified_pareto_keep_into(&mut storage, &states, &loads, &capacities, &mut keep_exact);
    assert_eq!(keep_exact, [1, 1, 1]);

    let mut keep_clamped = Vec::new();
    let mut storage = DominanceStorage::default();
    storage.begin_solve(&capacities, DominanceMode::ClampedSuffix);
    // One demand remains and no option loads more than 1 on either
    // resource, so every residual clamps to 1 and all three states become
    // interchangeable.
    storage.suffix_maximum_mut().copy_from_slice(&[1, 1]);
    assert!(storage.prepare(states.len(), 1, &mut keep_clamped));
    certified_pareto_keep_into(
        &mut storage,
        &states,
        &loads,
        &capacities,
        &mut keep_clamped,
    );
    assert_eq!(keep_clamped.iter().map(|&k| u32::from(k)).sum::<u32>(), 1);
    assert_eq!(storage.counters().pruned_states, 2);
}

#[test]
fn legacy_mode_declines_the_certified_path() {
    let mut storage = DominanceStorage::default();
    storage.begin_solve(&[4, 4], DominanceMode::Legacy);
    assert!(!storage.certified());
    let mut keep = Vec::new();
    assert!(!certified_pareto_keep_into(
        &mut storage,
        &[],
        &[],
        &[4, 4],
        &mut keep
    ));
}

fn nondominating_frontier() -> ([u32; 2], [u32; 6], [FrontierState; 3]) {
    let capacities = [10u32, 10];
    let loads = [0u32, 9, 1, 8, 2, 7];
    let states = [
        FrontierState {
            load_start: 0,
            repairs: 1,
        },
        FrontierState {
            load_start: 2,
            repairs: 1,
        },
        FrontierState {
            load_start: 4,
            repairs: 1,
        },
    ];
    (capacities, loads, states)
}

#[test]
fn prepared_dominance_reuses_changing_frontier_sizes_and_modes() {
    let (capacities, loads, states) = nondominating_frontier();
    let mut storage = DominanceStorage::default();
    let mut keep = Vec::new();
    for mode in [
        DominanceMode::Exact,
        DominanceMode::ClampedSuffix,
        DominanceMode::Exact,
    ] {
        storage.begin_solve(&capacities, mode);
        storage.suffix_maximum_mut().fill(1);
        assert!(storage.prepare(3, 5, &mut keep));
        let (_, events) = ergodis_test_alloc::measure_allocations(|| {
            for count in [3, 1, 2, 0, 3] {
                assert!(certified_pareto_keep_into(
                    &mut storage,
                    &states[..count],
                    &loads,
                    &capacities,
                    &mut keep
                ));
                assert_eq!(keep.len(), count);
                for (index, &value) in keep.iter().enumerate() {
                    assert_eq!(value, u8::from(mode == DominanceMode::Exact || index == 0));
                }
            }
        });
        assert_eq!(events, Default::default());
        assert_eq!(storage.layer_starts().len(), 5);
        assert_eq!(
            replay_dominance_witnesses(
                storage.layout().unwrap(),
                storage.witnesses(),
                storage.layer_starts()
            )
            .unwrap(),
            storage.counters().pruned_states
        );
    }
}

#[test]
fn insufficient_dominance_scratch_declines_without_writes_or_allocation() {
    let (capacities, loads, states) = nondominating_frontier();
    for missing in 0..8 {
        let mut storage = DominanceStorage::default();
        storage.begin_solve(&capacities, DominanceMode::Exact);
        let mut keep = Vec::new();
        assert!(storage.prepare(3, 1, &mut keep));
        keep.push(9);
        match missing {
            0 => storage.packed = Vec::new(),
            1 => storage.mass = Vec::new(),
            2 => storage.order = Vec::new(),
            3 => storage.kept = Vec::new(),
            4 => storage.kept_packed = Vec::new(),
            5 => storage.kept_repairs = Vec::new(),
            6 => keep = Vec::new(),
            7 => storage.layer_starts = Vec::new(),
            _ => unreachable!(),
        }
        let expected = keep.clone();
        let (accepted, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            certified_pareto_keep_into(&mut storage, &states, &loads, &capacities, &mut keep)
        });
        assert!(!accepted);
        assert_eq!(events, Default::default());
        assert_eq!(keep, expected);
        assert!(storage.witnesses().is_empty());
        assert!(storage.layer_starts().is_empty());
        assert_eq!(storage.counters(), DominanceCounters::default());
    }
}

#[test]
fn full_witness_storage_keeps_states_without_uncertified_deletions() {
    let (capacities, loads, states) = nondominating_frontier();
    let mut storage = DominanceStorage::default();
    storage.begin_solve(&capacities, DominanceMode::ClampedSuffix);
    storage.suffix_maximum_mut().fill(1);
    let mut keep = Vec::new();
    assert!(storage.prepare(3, 1, &mut keep));
    storage.witnesses = Vec::new();
    let (accepted, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        certified_pareto_keep_into(&mut storage, &states, &loads, &capacities, &mut keep)
    });
    assert!(accepted);
    assert_eq!(events, Default::default());
    assert_eq!(keep, [1, 1, 1]);
    assert!(storage.witnesses().is_empty());
    assert_eq!(storage.counters().pruned_states, 0);
    assert_eq!(storage.counters().witness_capacity_exhausted, 2);
}

#[test]
fn unrepresentable_preparation_and_unpacked_lanes_preserve_the_output() {
    let (capacities, loads, states) = nondominating_frontier();
    let mut storage = DominanceStorage::default();
    storage.begin_solve(&capacities, DominanceMode::Exact);
    let mut keep = vec![9];
    if let Some(overflow) = (u32::MAX as usize).checked_add(1) {
        let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            assert!(!storage.prepare(overflow, 1, &mut keep));
            assert!(!storage.prepare(3, overflow, &mut keep));
        });
        assert_eq!(events, Default::default());
        assert_eq!(keep, [9]);
    }
    assert!(storage.prepare(3, 1, &mut keep));
    let (accepted, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        certified_pareto_keep_into(&mut storage, &states, &loads, &[20, 20], &mut keep)
    });
    assert!(!accepted);
    assert_eq!(events, Default::default());
    assert_eq!(keep, [9]);
    assert!(storage.layer_starts().is_empty());
}
