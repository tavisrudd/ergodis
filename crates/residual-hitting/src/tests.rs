use super::*;

#[test]
fn iterative_solver_and_streamed_refutation_cover_the_bounded_domain() {
    let clauses = [1_u64, 2, 4, 8];
    let mut workspace = ResidualHittingWorkspace::new(4);
    assert!(!workspace.is_hittable(&clauses, 0xf, 3).unwrap());
    assert!(workspace.is_hittable(&clauses, 0xf, 4).unwrap());

    let mut proof = Vec::new();
    assert_eq!(
        workspace
            .write_refutation(&clauses, 0xf, 3, 4, &mut proof)
            .unwrap(),
        Some(4)
    );
    assert_eq!(
        verify_residual_hitting_refutation(&clauses, 0xf, 3, &mut &proof[..]).unwrap(),
        4
    );
    assert_eq!(proof.len(), 32 + 4 * 4);

    let mut limited = Vec::new();
    assert!(matches!(
        workspace.write_refutation(&clauses, 0xf, 3, 3, &mut limited),
        Err(ResidualHittingError::EvidenceLimit {
            required: 4,
            maximum: 3
        })
    ));
    assert!(limited.is_empty());

    let last = proof.len() - 1;
    proof[last] ^= 1;
    assert!(verify_residual_hitting_refutation(&clauses, 0xf, 3, &mut &proof[..]).is_err());
}

#[test]
fn empty_clause_is_an_immediate_refutation() {
    let clauses = [0_u64];
    let mut workspace = ResidualHittingWorkspace::new(8);
    assert!(!workspace.is_hittable(&clauses, 0xffff, 8).unwrap());
    let mut proof = Vec::new();
    assert_eq!(
        workspace
            .write_refutation(&clauses, 0xffff, 8, 1, &mut proof)
            .unwrap(),
        Some(1)
    );
    assert_eq!(
        verify_residual_hitting_refutation(&clauses, 0xffff, 8, &mut &proof[..]).unwrap(),
        1
    );
    assert_eq!(proof.len(), 36);
}

#[test]
fn workspace_and_search_normalize_budgets_to_the_mask_universe() {
    let mut workspace = ResidualHittingWorkspace::new(u32::MAX);
    assert_eq!(workspace.chosen.len(), 65);
    assert!(workspace.is_hittable(&[1_u64, 2], 0b11, u32::MAX).unwrap());
}

#[test]
fn iterative_solver_matches_bruteforce_on_every_four_element_hypergraph() {
    let mut workspace = ResidualHittingWorkspace::new(4);
    for family in 0_u64..1_u64 << 16 {
        let clauses = (0_u64..16)
            .filter(|clause| family >> clause & 1 != 0)
            .collect::<Vec<_>>();
        for budget in 0..=4 {
            let brute = (0_u64..16).any(|chosen| {
                chosen.count_ones() <= budget && clauses.iter().all(|clause| clause & chosen != 0)
            });
            assert_eq!(
                workspace.is_hittable(&clauses, 0xf, budget).unwrap(),
                brute,
                "family={family:#x} budget={budget}"
            );
        }
    }
}

#[test]
fn streamed_refutations_replay_on_every_three_element_hypergraph() {
    let mut workspace = ResidualHittingWorkspace::new(3);
    for family in 0_u64..1_u64 << 8 {
        let clauses = (0_u64..8)
            .filter(|clause| family >> clause & 1 != 0)
            .collect::<Vec<_>>();
        for budget in 0..=3 {
            let mut proof = Vec::new();
            let records = workspace
                .write_refutation(&clauses, 0b111, budget, 8, &mut proof)
                .unwrap();
            if let Some(records) = records {
                assert_eq!(
                    verify_residual_hitting_refutation(&clauses, 0b111, budget, &mut &proof[..],)
                        .unwrap(),
                    records,
                    "family={family:#x} budget={budget}"
                );
            } else {
                assert!(proof.is_empty(), "family={family:#x} budget={budget}");
            }
        }
    }
}

#[test]
fn disjoint_clauses_reject_at_the_root_without_allocating() {
    let clauses: Vec<u64> = (0..12).map(|i| 3u64 << (2 * i)).collect();
    let available = (1u64 << 24) - 1;
    let mut workspace = ResidualHittingWorkspace::new(12);
    let mut old_states = 0;
    assert!(!workspace
        .is_hittable_impl::<false, true>(&clauses, available, 11, &mut old_states)
        .unwrap());
    assert_eq!(old_states, (1 << 12) - 1);
    let mut new_states = 0;
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..100 {
            new_states = 0;
            assert!(!workspace
                .is_hittable_impl::<true, true>(&clauses, available, 11, &mut new_states)
                .unwrap());
        }
    });
    assert_eq!(new_states, 1);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

proptest::proptest! {
    #[test]
    fn packing_preserves_decisions_and_streams(
        clauses in proptest::collection::vec(0u64..256, 0..20),
        budget in 0u32..=8,
    ) {
        let mut old = ResidualHittingWorkspace::new(8);
        let mut new = ResidualHittingWorkspace::new(8);
        let old_answer = old.is_hittable_impl::<false, false>(&clauses, 255, budget, &mut 0).unwrap();
        let new_answer = new.is_hittable(&clauses, 255, budget).unwrap();
        proptest::prop_assert_eq!(old_answer, new_answer);
        let mut old_proof = Vec::new();
        let mut new_proof = Vec::new();
        let old_records = old.write_refutation_impl::<false, _>(&clauses, 255, budget, 256, &mut old_proof).unwrap();
        let new_records = new.write_refutation(&clauses, 255, budget, 256, &mut new_proof).unwrap();
        proptest::prop_assert_eq!(old_records, new_records);
        proptest::prop_assert_eq!(old_proof, new_proof);
    }
}

#[test]
fn near_full_budget_shortcuts_require_nontrivial_clauses() {
    let mut workspace = ResidualHittingWorkspace::new(4);
    let pairs = [0b0011, 0b0101, 0b1001, 0b0110, 0b1010, 0b1100];
    assert!(workspace.is_hittable(&pairs, 0b1111, 3).unwrap());
    assert!(!workspace.is_hittable(&pairs, 0b1111, 2).unwrap());
    assert!(!workspace.is_hittable(&[1, 2, 4, 8], 0b1111, 3).unwrap());
    assert!(!workspace.is_hittable(&[0], 0b1111, 4).unwrap());
}
