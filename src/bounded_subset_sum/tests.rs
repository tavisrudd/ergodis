use super::*;

const BOUNDS: BoundedSubsetSumBounds = BoundedSubsetSumBounds {
    maximum_items: 32,
    maximum_sum_width: 1_024,
    maximum_reachability_words: 1_024,
    maximum_transitions: 32_768,
};

#[test]
fn signed_multiset_count_and_witness_replay() {
    let plan = BoundedSubsetSumPlan::compile(&[-3, -1, 0, 2, 2, 5], 4, BOUNDS).unwrap();
    let mut workspace = plan.workspace();
    let certificate = plan.certificate(&mut workspace).unwrap();
    assert_eq!(certificate.subset_count, 8);
    plan.verify_certificate(&mut workspace, &certificate)
        .unwrap();
    let snapshot = plan.snapshot();
    let encoded = serde_json::to_vec(&snapshot).unwrap();
    let decoded: BoundedSubsetSumSnapshot = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(
        BoundedSubsetSumPlan::from_snapshot(&decoded, BOUNDS).unwrap(),
        plan
    );
}

#[test]
fn agrees_with_exhaustive_small_multisets() {
    for target in -5..=7 {
        let weights = [-2, -1, 1, 2, 2, 3];
        let plan = BoundedSubsetSumPlan::compile(&weights, target, BOUNDS).unwrap();
        let mut workspace = plan.workspace();
        let mut witness = vec![0; plan.witness_words()];
        let expected = (0_u64..1_u64 << weights.len())
            .filter(|mask| {
                weights
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| mask & (1_u64 << index) != 0)
                    .map(|(_, &weight)| weight)
                    .sum::<i64>()
                    == target
            })
            .count() as u64;
        for _ in 0..3 {
            workspace.counts.fill(u64::MAX);
            workspace.scratch.fill(u64::MAX);
            workspace.reachability.fill(u64::MAX);
            witness.fill(u64::MAX);
            let actual = plan.solve_into(&mut workspace, &mut witness).unwrap();
            assert_eq!(actual, expected, "target {target}");
        }
    }
}

#[test]
fn solve_hot_section_allocates_nothing() {
    let plan = BoundedSubsetSumPlan::compile(&[-3, -1, 0, 2, 2, 5], 4, BOUNDS).unwrap();
    let mut workspace = plan.workspace();
    let mut witness = vec![0; plan.witness_words()];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..1_000 {
            std::hint::black_box(plan.solve_into(&mut workspace, &mut witness).unwrap());
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn forged_certificate_and_overflow_fail_closed() {
    let plan = BoundedSubsetSumPlan::compile(&[1, 2, 3], 3, BOUNDS).unwrap();
    let mut workspace = plan.workspace();
    let mut certificate = plan.certificate(&mut workspace).unwrap();
    certificate.witness_words[0] = 1;
    assert_eq!(
        plan.verify_certificate(&mut workspace, &certificate),
        Err(BoundedSubsetSumError::InvalidCertificate)
    );

    let zeros = vec![0; 64];
    let wide_bounds = BoundedSubsetSumBounds {
        maximum_items: 64,
        maximum_sum_width: 1,
        maximum_reachability_words: 65,
        maximum_transitions: 128,
    };
    let overflow = BoundedSubsetSumPlan::compile(&zeros, 0, wide_bounds).unwrap();
    assert_eq!(
        overflow.solve_into(&mut overflow.workspace(), &mut [0]),
        Err(BoundedSubsetSumError::CountOverflow)
    );
}

#[test]
fn normalized_counts_and_witnesses_match_enumeration() {
    let mut seed = 0x4d59_5df4_d0f3_3173_u64;
    for _ in 0..100 {
        let mut weights = [0_i64; 7];
        for weight in &mut weights {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            *weight = ((seed >> 32) % 9) as i64 - 4;
        }
        weights.sort_unstable();
        let scaled: Vec<_> = weights.iter().map(|w| w * 6).collect();
        for target in -8..=8 {
            let plan = BoundedSubsetSumPlan::compile(&scaled, target * 6, BOUNDS).unwrap();
            let mut witness = [0];
            let actual = plan
                .solve_into(&mut plan.workspace(), &mut witness)
                .unwrap();
            let matches: Vec<_> = (0..1_u64 << weights.len())
                .filter(|mask| {
                    weights
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| mask & (1 << i) != 0)
                        .map(|(_, w)| *w)
                        .sum::<i64>()
                        == target
                })
                .collect();
            assert_eq!(actual, matches.len() as u64);
            assert_eq!(witness[0], matches.first().copied().unwrap_or(0));
            let certificate = plan.certificate(&mut plan.workspace()).unwrap();
            plan.verify_certificate(&mut plan.workspace(), &certificate)
                .unwrap();
            assert_eq!(plan.snapshot().weights.as_ref(), scaled);
        }
    }
}

#[test]
fn nondivisible_target_is_zero_even_when_unscaled_count_overflows() {
    let unscaled_prefix = (0..64).try_fold(1_u64, |count, _| count.checked_add(count));
    assert_eq!(unscaled_prefix, None);
    let ordinary = BoundedSubsetSumPlan::compile(&[-6, 12], 1, BOUNDS).unwrap();
    assert_eq!(
        ordinary.solve_into(&mut ordinary.workspace(), &mut [0]),
        Ok(0)
    );
    let mut weights = vec![0; 64];
    weights.push(2);
    let bounds = BoundedSubsetSumBounds {
        maximum_items: 65,
        maximum_sum_width: 3,
        maximum_reachability_words: 66,
        maximum_transitions: 260,
    };
    let plan = BoundedSubsetSumPlan::compile(&weights, 1, bounds).unwrap();
    assert_eq!(plan.solve_into(&mut plan.workspace(), &mut [0; 2]), Ok(0));
    let divisible = BoundedSubsetSumPlan::compile(&weights, 2, bounds).unwrap();
    assert_eq!(
        divisible.solve_into(&mut divisible.workspace(), &mut [0; 2]),
        Err(BoundedSubsetSumError::CountOverflow)
    );
    let zeros = BoundedSubsetSumPlan::compile(&[0; 4], 0, BOUNDS).unwrap();
    assert_eq!(zeros.solve_into(&mut zeros.workspace(), &mut [0]), Ok(16));
    let extreme = BoundedSubsetSumPlan::compile(&[i64::MIN, 0], i64::MIN, BOUNDS).unwrap();
    let certificate = extreme.certificate(&mut extreme.workspace()).unwrap();
    assert_eq!(certificate.subset_count, 2);
    extreme
        .verify_certificate(&mut extreme.workspace(), &certificate)
        .unwrap();
}

#[test]
fn normalized_solve_allocates_nothing() {
    let plan = BoundedSubsetSumPlan::compile(&[-18, -6, 0, 12, 12, 30], 24, BOUNDS).unwrap();
    let mut workspace = plan.workspace();
    let mut witness = [0];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..1_000 {
            std::hint::black_box(plan.solve_into(&mut workspace, &mut witness).unwrap());
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn caller_budgets_admit_wide_counts_and_refuse_each_exceeded_bound() {
    let weights = [1, 1_048_575];
    let bounds = BoundedSubsetSumBounds {
        maximum_items: 2,
        maximum_sum_width: 1_048_577,
        maximum_reachability_words: 49_155,
        maximum_transitions: MAX_SUBSET_SUM_TRANSITIONS,
    };
    let plan = BoundedSubsetSumPlan::compile(&weights, 1, bounds).unwrap();
    let mut witness = [0];
    assert_eq!(plan.solve_into(&mut plan.workspace(), &mut witness), Ok(1));
    assert_eq!(witness, [1]);
    let transitions = plan.transition_bound();
    assert!(BoundedSubsetSumPlan::compile(
        &weights,
        1,
        BoundedSubsetSumBounds {
            maximum_transitions: transitions,
            ..bounds
        }
    )
    .is_ok());
    for (limited, expected) in [
        (
            BoundedSubsetSumBounds {
                maximum_items: 1,
                ..bounds
            },
            BoundedSubsetSumError::ItemLimit,
        ),
        (
            BoundedSubsetSumBounds {
                maximum_sum_width: 1_048_576,
                ..bounds
            },
            BoundedSubsetSumError::WidthLimit,
        ),
        (
            BoundedSubsetSumBounds {
                maximum_reachability_words: 49_154,
                ..bounds
            },
            BoundedSubsetSumError::ReachabilityLimit,
        ),
        (
            BoundedSubsetSumBounds {
                maximum_transitions: transitions - 1,
                ..bounds
            },
            BoundedSubsetSumError::TransitionLimit,
        ),
    ] {
        assert_eq!(
            BoundedSubsetSumPlan::compile(&weights, 1, limited).unwrap_err(),
            expected
        );
    }
    let huge = BoundedSubsetSumBounds {
        maximum_sum_width: usize::MAX,
        ..bounds
    };
    assert_eq!(
        BoundedSubsetSumPlan::compile(&[1, 4_294_967_295], 1, huge).unwrap_err(),
        BoundedSubsetSumError::WindowLimit
    );
}

#[test]
fn configured_limits_and_range_overflow_refuse_at_boundaries() {
    let maxima = BoundedSubsetSumBounds {
        maximum_items: MAX_SUBSET_SUM_ITEMS,
        maximum_sum_width: usize::MAX,
        maximum_reachability_words: MAX_SUBSET_SUM_REACHABILITY_WORDS,
        maximum_transitions: MAX_SUBSET_SUM_TRANSITIONS,
    };
    assert_eq!(validate_bounds(maxima), Ok(()));
    for (limits, expected) in [
        (
            BoundedSubsetSumBounds {
                maximum_items: MAX_SUBSET_SUM_ITEMS + 1,
                ..maxima
            },
            BoundedSubsetSumError::ItemLimit,
        ),
        (
            BoundedSubsetSumBounds {
                maximum_sum_width: 0,
                ..maxima
            },
            BoundedSubsetSumError::WidthLimit,
        ),
        (
            BoundedSubsetSumBounds {
                maximum_reachability_words: MAX_SUBSET_SUM_REACHABILITY_WORDS + 1,
                ..maxima
            },
            BoundedSubsetSumError::ReachabilityLimit,
        ),
        (
            BoundedSubsetSumBounds {
                maximum_transitions: MAX_SUBSET_SUM_TRANSITIONS + 1,
                ..maxima
            },
            BoundedSubsetSumError::TransitionLimit,
        ),
    ] {
        assert_eq!(validate_bounds(limits), Err(expected));
    }
    assert_eq!(
        BoundedSubsetSumPlan::compile(&[i64::MIN, -1], 0, maxima).unwrap_err(),
        BoundedSubsetSumError::SumRange
    );
}

#[cfg(target_pointer_width = "32")]
#[test]
fn count_array_larger_than_addressable_slice_is_refused() {
    let bounds = BoundedSubsetSumBounds {
        maximum_sum_width: usize::MAX,
        ..BOUNDS
    };
    assert_eq!(
        BoundedSubsetSumPlan::compile(&[1, 268_435_454], 0, bounds).unwrap_err(),
        BoundedSubsetSumError::StorageLimit
    );
}
