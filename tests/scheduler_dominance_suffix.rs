use ergodis::scheduler_dominance::{
    certified_pareto_keep_into, DominanceMode, DominanceStorage, FrontierState,
};

#[test]
fn saturated_suffix_must_not_discard_a_feasible_completion() {
    let capacity = 2_000_000_000;
    let mut storage = DominanceStorage::default();
    storage.begin_solve(&[capacity], DominanceMode::ClampedSuffix);
    storage.begin_suffix_maxima(3, 1).fill(capacity);
    storage.seed_suffix_maxima(1);
    storage.advance_layer(0, 1);
    storage.advance_layer(1, 1);
    let states = [
        FrontierState {
            load_start: 0,
            repairs: 1,
        },
        FrontierState {
            load_start: 1,
            repairs: 2,
        },
    ];
    let mut keep = Vec::new();
    assert!(storage.prepare(states.len(), 1, &mut keep));
    assert!(certified_pareto_keep_into(
        &mut storage,
        &states,
        &[0, 1_000_000_000],
        &[capacity],
        &mut keep,
    ));
    // A remaining demand with load 2 billion fits only the first state.
    // It reaches two repairs, while the second state's only completion is skip.
    assert_eq!(
        keep[0], 1,
        "a state with an unmatched feasible completion must remain"
    );
}

#[test]
fn capped_suffix_comparisons_preserve_the_exact_remaining_total() {
    let mut storage = DominanceStorage::default();
    storage.begin_solve(&[2_000_000_000], DominanceMode::ClampedSuffix);
    storage.begin_suffix_maxima(3, 1).fill(2_000_000_000);
    storage.seed_suffix_maxima(1);
    assert_eq!(storage.suffix_maximum_mut(), &[u32::MAX]);
    for (demand, remaining) in [4_000_000_000, 2_000_000_000, 0].into_iter().enumerate() {
        storage.advance_layer(demand, 1);
        assert_eq!(storage.suffix_maximum_mut(), &[remaining]);
    }
}

#[test]
fn suffix_tracking_resets_when_a_workspace_returns_to_exact_mode() {
    let mut storage = DominanceStorage::default();
    storage.begin_solve(&[2_000_000_000], DominanceMode::ClampedSuffix);
    storage.begin_suffix_maxima(3, 1).fill(2_000_000_000);
    storage.seed_suffix_maxima(1);
    storage.begin_solve(&[7], DominanceMode::Exact);
    storage.advance_layer(0, 1);
    assert_eq!(storage.suffix_maximum_mut(), &[0]);
    assert!(!storage.needs_suffix_maxima());
}
