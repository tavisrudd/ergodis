use super::*;

#[test]
fn luby_sequence_prefix() {
    let terms: Vec<u32> = (1..=15).map(luby).collect();
    assert_eq!(terms, [1, 1, 2, 1, 1, 2, 4, 1, 1, 2, 1, 1, 2, 4, 8]);
}

#[test]
fn ties_decide_lowest_index_first() {
    let mut order = VarOrder::new(4, 0);
    let assigns = [0i8; 4];
    let picked: Vec<u32> = (0..4)
        .map(|_| order.next_decision(&assigns).expect("unassigned").0)
        .collect();
    assert_eq!(picked, [0, 1, 2, 3]);
    assert_eq!(order.next_decision(&assigns), None);
}

#[test]
fn most_active_unassigned_variable_comes_first() {
    let mut order = VarOrder::new(5, 0);
    order.bump(3);
    order.decay();
    order.bump(1);
    order.bump(1);
    let mut assigns = [0i8; 5];
    assigns[1] = 1;
    // Variable 1 is the most active but assigned; it is skipped and dropped.
    assert_eq!(order.next_decision(&assigns), Some((3, false)));
    assigns[1] = 0;
    order.unassign(1, true);
    assert_eq!(order.next_decision(&assigns), Some((1, true)));
    assert_eq!(order.next_decision(&assigns), Some((0, false)));
}

#[test]
fn bump_of_queued_variable_reorders_heap() {
    let mut order = VarOrder::new(64, 0);
    for v in (0..64).rev() {
        for _ in 0..v {
            order.bump(v);
        }
    }
    let assigns = [0i8; 64];
    let picked: Vec<u32> = (0..64)
        .map(|_| order.next_decision(&assigns).expect("unassigned").0)
        .collect();
    let expected: Vec<u32> = (0..64).rev().collect();
    assert_eq!(picked, expected);
}

#[test]
fn rescaling_keeps_order() {
    let mut order = VarOrder::new(3, 0);
    for _ in 0..6000 {
        order.decay();
    }
    order.bump(2);
    order.bump(2);
    order.bump(0);
    let assigns = [0i8; 3];
    assert_eq!(order.next_decision(&assigns).map(|d| d.0), Some(2));
    assert_eq!(order.next_decision(&assigns).map(|d| d.0), Some(0));
}

#[test]
fn grow_adds_unassigned_variables() {
    let mut order = VarOrder::new(2, 0);
    let assigns = [1i8, 1, 0];
    order.grow(3);
    assert_eq!(order.next_decision(&assigns), Some((2, false)));
}

#[test]
fn decisions_and_unassignments_do_not_allocate_after_setup() {
    let n = 256u32;
    let mut order = VarOrder::new(n as usize, 0);
    let mut assigns = vec![0i8; n as usize];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for round in 0..8 {
            for v in (0..n).step_by(3) {
                order.bump(v);
            }
            order.decay();
            while let Some((v, negative)) = order.next_decision(&assigns) {
                assigns[v as usize] = if negative { -1 } else { 1 };
            }
            for v in 0..n {
                assigns[v as usize] = 0;
                order.unassign(v, (v + round) % 2 == 0);
            }
        }
    });
    assert_eq!(
        events,
        ergodis_test_alloc::AllocationEvents::default(),
        "VarOrder must not allocate after setup"
    );
}

#[test]
fn a_seed_reorders_ties_and_nothing_a_conflict_has_ordered() {
    let assigns = [0i8; 16];
    let picks = |seed: u64| -> Vec<u32> {
        let mut order = VarOrder::new(16, seed);
        (0..16)
            .map(|_| order.next_decision(&assigns).expect("unassigned").0)
            .collect()
    };
    let by_index: Vec<u32> = (0..16).collect();
    assert_eq!(picks(0), by_index);
    let seeded = picks(1);
    assert_ne!(seeded, by_index);
    assert_ne!(seeded, picks(2));
    assert_eq!(seeded, picks(1));
    // One bump outweighs every start activity.
    let mut order = VarOrder::new(16, 1);
    order.bump(*seeded.last().expect("16 variables"));
    assert_eq!(
        order.next_decision(&assigns).map(|d| d.0),
        seeded.last().copied()
    );
    // Variables added later draw start activities too.
    let mut grown = VarOrder::new(2, 1);
    grown.grow(16);
    assert!(grown.activity.iter().all(|&a| (0.0..1e-6).contains(&a)));
    assert!(grown.activity[2..].iter().any(|&a| a > 0.0));
}

#[test]
fn diversification_is_deterministic_and_keeps_conflict_priority_and_heap_membership() {
    let picks = |epoch| {
        let mut order = VarOrder::new(32, 0);
        let mut assigns = [0i8; 32];
        let (assigned, _) = order.next_decision(&assigns).expect("first");
        assigns[assigned as usize] = 1;
        let bumped = (assigned + 1) % 32;
        order.bump(bumped);
        order.diversify(NonZeroU64::new(epoch).unwrap());
        let mut picked = Vec::new();
        while let Some(pick) = order.next_decision(&assigns) {
            picked.push(pick);
        }
        assert_eq!(picked[0].0, bumped);
        assert!(picked.windows(2).all(|pair| {
            order.activity[pair[0].0 as usize] >= order.activity[pair[1].0 as usize]
        }));
        let draws: Vec<_> = picked.iter().skip(1).map(|p| p.1).collect();
        assert!(
            draws.windows(2).any(|pair| !pair[0] && pair[1]),
            "phases must not be ranked by the activity draw"
        );
        let mut vars: Vec<_> = picked.iter().map(|p| p.0).collect();
        vars.sort_unstable();
        assert_eq!(vars, (0..32).filter(|&v| v != assigned).collect::<Vec<_>>());
        assert_eq!(order.seed, 0, "later variables keep the original seed");
        picked
    };
    assert_eq!(picks(1), picks(1));
    assert_ne!(picks(1), picks(2));
    assert!(picks(1).iter().any(|p| p.1));
    assert!(picks(1).iter().any(|p| !p.1));
}

#[test]
fn diversification_does_not_allocate() {
    let mut order = VarOrder::new(256, 1);
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for epoch in 1..=16 {
            order.diversify(NonZeroU64::new(epoch).unwrap());
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}
