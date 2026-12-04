use ergodis::scheduler::WeightedRepairProblem;
use ergodis::scheduler_dominance::{
    replay_dominance_witnesses, DominanceLayout, DominanceReplayError, DominanceWitness,
};

#[test]
fn admitted_full_width_capacity_has_a_usable_lane() {
    let result = std::panic::catch_unwind(|| {
        let Some(layout) = DominanceLayout::new(&[u32::MAX]) else {
            return;
        };
        assert!(u64::from(layout.lane_limit(0)) > u64::from(u32::MAX));
    });
    assert!(
        result.is_ok(),
        "layout must refuse or represent a 32-bit lane"
    );
}

#[test]
fn unsupported_full_width_lanes_use_the_exact_scheduler_fallback() {
    for capacity in [1_u32 << 31, u32::MAX - 1, u32::MAX] {
        assert!(DominanceLayout::new(&[capacity]).is_none());
        let problem = WeightedRepairProblem::from_families(
            &[capacity],
            &[vec![vec![capacity]], vec![vec![capacity]]],
        )
        .unwrap();
        let answer = problem.solve().unwrap();
        assert_eq!(answer.repaired_count(), 1);
        assert_eq!(&*answer.total_loads, &[u64::from(capacity)]);
        assert!(answer.dominance_layout.is_none());
        assert!(answer.dominance_witnesses.is_empty());
    }
}

#[test]
fn largest_supported_lanes_preserve_their_guards_and_replay() {
    let capacity = i32::MAX as u32;
    let layout = DominanceLayout::new(&[capacity; 2]).unwrap();
    let packed = u64::from(capacity) | (u64::from(capacity) << 32);
    for coordinate in 0..2 {
        assert_eq!(layout.lane_limit(coordinate), 1_u32 << 31);
        assert_eq!(layout.lane(packed, coordinate), capacity);
        assert_eq!(layout.lane_raw(packed, coordinate), capacity);
    }
    let witness = DominanceWitness {
        packed_dominator: packed,
        packed_pruned: 0,
        dominator: 0,
        pruned: 1,
        dominator_repairs: 1,
        pruned_repairs: 1,
    };
    assert_eq!(replay_dominance_witnesses(&layout, &[witness], &[0]), Ok(1));
    let forged = DominanceWitness {
        packed_dominator: packed | (1_u64 << 63),
        ..witness
    };
    assert_eq!(layout.lane_raw(forged.packed_dominator, 1), u32::MAX);
    assert_eq!(
        replay_dominance_witnesses(&layout, &[forged], &[0]),
        Err(DominanceReplayError::LaneOutOfRange {
            index: 0,
            coordinate: 1
        })
    );
}
