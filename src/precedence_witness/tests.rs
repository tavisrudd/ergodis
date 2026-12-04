use super::*;
use std::cell::Cell;

thread_local! {
    static CANDIDATE_TRACE: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

pub(super) fn record_candidate(depth: u16, mask: u64) {
    CANDIDATE_TRACE.with(|trace| {
        let (hash, count) = trace.get();
        trace.set((
            hash.rotate_left(7) ^ mask.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ u64::from(depth),
            count + 1,
        ));
    });
}

pub(crate) fn take_candidate_trace() -> (u64, u64) {
    CANDIDATE_TRACE.with(|trace| trace.replace((0, 0)))
}

#[test]
fn retained_witnesses_replay_and_the_loop_allocates_nothing() {
    let required: [&[u32]; 6] = [&[], &[], &[0], &[1], &[2], &[3]];
    for dimensions in 1..=LANES {
        let mut loads = [[0; LANES]; 6];
        for (task, row) in loads.iter_mut().enumerate() {
            row[task % dimensions] = 1;
        }
        let mut capacity = [u32::MAX; LANES];
        capacity[..dimensions].fill(2);
        for _ in 0..4 {
            let mut slots = [0; 6];
            let (found, _) = schedule(
                &required,
                &loads,
                &[3, 3, 2, 2, 1, 1],
                &capacity,
                dimensions,
                3,
                &mut slots,
            );
            assert!(found);
            for task in 0..6 {
                assert!(required[task]
                    .iter()
                    .all(|&p| slots[p as usize] < slots[task]));
            }
            for slot in 0..3 {
                for d in 0..dimensions {
                    assert!(
                        loads
                            .iter()
                            .enumerate()
                            .filter(|(t, _)| slots[*t] == slot)
                            .map(|(_, r)| r[d])
                            .sum::<u32>()
                            <= 2
                    );
                }
            }
        }
    }
}

#[test]
fn an_unfound_schedule_does_not_overwrite_the_witness() {
    let mut slots = [9; 2];
    assert!(
        !schedule(
            &[&[], &[0]],
            &[[1, 0, 0, 0]; 2],
            &[2, 1],
            &[1, u32::MAX, u32::MAX, u32::MAX],
            1,
            1,
            &mut slots
        )
        .0
    );
    assert_eq!(slots, [9; 2]);
}

#[test]
fn ready_load_above_u32_capacity_requires_separate_batches() {
    let mut slots = [9u16; 2];
    let (found, _) = schedule(
        &[&[], &[]],
        &[[u32::MAX, 0, 0, 0], [1, 0, 0, 0]],
        &[1, 1],
        &[u32::MAX; LANES],
        1,
        2,
        &mut slots,
    );
    assert!(found);
    assert_ne!(slots[0], slots[1]);
    assert!(slots.iter().all(|&slot| slot < 2));
}
