use super::*;

#[test]
fn both_methods_agree_with_exhaustive_signed_multisets() {
    for weights in [
        &[-65, -3, 0, 2, 64, 65][..],
        &[-2, -1, 1, 2, 2, 3][..],
        &[0, 0, 0][..],
    ] {
        for target in -140..=140 {
            let expected = (0_u64..1_u64 << weights.len()).any(|mask| {
                weights
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| mask >> i & 1 != 0)
                    .map(|(_, &w)| w)
                    .sum::<i64>()
                    == target
            });
            for method in [SubsetSumMethod::Bitmap, SubsetSumMethod::MeetInTheMiddle] {
                let plan = SubsetSumFeasibilityPlan::compile(
                    weights,
                    target,
                    SubsetSumFeasibilityBounds::default(),
                    method,
                )
                .unwrap();
                let mut workspace = plan.workspace();
                let mut witness = vec![0; plan.witness_words()];
                assert_eq!(
                    plan.solve_into(&mut workspace, &mut witness).unwrap(),
                    expected,
                    "{weights:?} {target} {method:?}"
                );
                if expected {
                    plan.verify_witness(&witness).unwrap();
                } else {
                    assert!(witness.iter().all(|&word| word == 0));
                }
            }
        }
    }
}

#[test]
fn both_evaluation_methods_allocate_nothing() {
    for method in [SubsetSumMethod::Bitmap, SubsetSumMethod::MeetInTheMiddle] {
        let plan = SubsetSumFeasibilityPlan::compile(
            &[-65, -3, 2, 64, 65],
            63,
            SubsetSumFeasibilityBounds::default(),
            method,
        )
        .unwrap();
        let mut workspace = plan.workspace();
        let mut witness = vec![0; plan.witness_words()];
        let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            for _ in 0..1_000 {
                std::hint::black_box(plan.solve_into(&mut workspace, &mut witness).unwrap());
            }
        });
        assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    }
}

#[test]
fn bitmap_witness_spans_multiple_words_and_count_overflow_is_irrelevant() {
    let weights = [1; 70];
    let plan = SubsetSumFeasibilityPlan::compile(
        &weights,
        69,
        SubsetSumFeasibilityBounds::default(),
        SubsetSumMethod::Automatic,
    )
    .unwrap();
    let mut workspace = plan.workspace();
    let mut witness = [0; 2];
    assert!(plan.solve_into(&mut workspace, &mut witness).unwrap());
    plan.verify_witness(&witness).unwrap();
    assert_eq!(
        witness.iter().map(|word| word.count_ones()).sum::<u32>(),
        69
    );
    let zero_plan = SubsetSumFeasibilityPlan::compile(
        &[0; 80],
        0,
        SubsetSumFeasibilityBounds::default(),
        SubsetSumMethod::Automatic,
    )
    .unwrap();
    assert!(zero_plan
        .solve_into(&mut zero_plan.workspace(), &mut [0; 2])
        .unwrap());
}

#[test]
fn admission_and_witness_fail_closed() {
    let bounds = SubsetSumFeasibilityBounds::default();
    assert_eq!(
        SubsetSumFeasibilityPlan::compile(&[i64::MAX, 1], 0, bounds, SubsetSumMethod::Automatic)
            .unwrap_err(),
        Error::SumRange
    );
    let plan = SubsetSumFeasibilityPlan::compile(&[1, 2, 3], 3, bounds, SubsetSumMethod::Automatic)
        .unwrap();
    assert_eq!(plan.verify_witness(&[1]), Err(Error::InvalidCertificate));
    assert_eq!(
        plan.verify_witness(&[1_u64 << 63 | 4]),
        Err(Error::InvalidCertificate)
    );
    let narrow = SubsetSumFeasibilityBounds {
        maximum_bitmap_words: 0,
        ..bounds
    };
    assert_eq!(
        SubsetSumFeasibilityPlan::compile(&[1, 2, 3], 3, narrow, SubsetSumMethod::Automatic)
            .unwrap()
            .method(),
        SubsetSumMethod::MeetInTheMiddle
    );
}

#[test]
fn normalized_scaling_and_early_prefix_preserve_witnesses() {
    let mut seed = 0x4d59_5df4_d0f3_3173_u64;
    for _ in 0..100 {
        let mut weights = [0_i64; 7];
        for weight in &mut weights {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            *weight = ((seed >> 32) % 9) as i64 - 4;
        }
        let scaled: Vec<_> = weights.iter().map(|w| w * 6).collect();
        for target in -8..=8 {
            for method in [SubsetSumMethod::Bitmap, SubsetSumMethod::MeetInTheMiddle] {
                let original = SubsetSumFeasibilityPlan::compile(
                    &weights,
                    target,
                    SubsetSumFeasibilityBounds::default(),
                    method,
                )
                .unwrap();
                let enlarged = SubsetSumFeasibilityPlan::compile(
                    &scaled,
                    target * 6,
                    SubsetSumFeasibilityBounds::default(),
                    method,
                )
                .unwrap();
                let mut a = [0];
                let mut b = [0];
                let found = original
                    .solve_into(&mut original.workspace(), &mut a)
                    .unwrap();
                assert_eq!(
                    enlarged
                        .solve_into(&mut enlarged.workspace(), &mut b)
                        .unwrap(),
                    found
                );
                assert_eq!(a, b, "{weights:?}, {target}, {method:?}");
                let expected = (0..1_u64 << weights.len()).find(|mask| {
                    weights
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| mask & (1 << i) != 0)
                        .map(|(_, w)| *w)
                        .sum::<i64>()
                        == target
                });
                assert_eq!(found, expected.is_some());
                if found {
                    enlarged.verify_witness(&b).unwrap();
                }
                if method == SubsetSumMethod::Bitmap && found {
                    assert_eq!(Some(a[0]), expected);
                }
            }
        }
    }
    let plan = SubsetSumFeasibilityPlan::compile(
        &[1; 64],
        1,
        SubsetSumFeasibilityBounds::default(),
        SubsetSumMethod::Bitmap,
    )
    .unwrap();
    let mut workspace = plan.workspace();
    assert!(plan.solve_into(&mut workspace, &mut [0]).unwrap());
    assert_eq!(workspace.work_items(), 2);
}

#[test]
fn zero_targets_and_nondivisible_targets_preserve_results() {
    let bounds = SubsetSumFeasibilityBounds::default();
    let halves =
        SubsetSumFeasibilityPlan::compile(&[-1, 1], 0, bounds, SubsetSumMethod::MeetInTheMiddle)
            .unwrap();
    let mut witness = [0];
    assert!(halves
        .solve_into(&mut halves.workspace(), &mut witness)
        .unwrap());
    assert_eq!(witness, [3]);
    for method in [SubsetSumMethod::Bitmap, SubsetSumMethod::MeetInTheMiddle] {
        for weights in [&[0, 0][..], &[i64::MIN, 0][..]] {
            let plan = SubsetSumFeasibilityPlan::compile(weights, 0, bounds, method).unwrap();
            let mut witness = [0];
            assert!(plan
                .solve_into(&mut plan.workspace(), &mut witness)
                .unwrap());
            plan.verify_witness(&witness).unwrap();
            if method == SubsetSumMethod::Bitmap {
                assert_eq!(witness, [0]);
            }
        }
        let plan = SubsetSumFeasibilityPlan::compile(&[-6, 12], 1, bounds, method).unwrap();
        let mut witness = [u64::MAX];
        assert!(!plan
            .solve_into(&mut plan.workspace(), &mut witness)
            .unwrap());
        assert_eq!(witness, [0]);
        let plan =
            SubsetSumFeasibilityPlan::compile(&[i64::MIN, 0], i64::MIN, bounds, method).unwrap();
        assert!(plan
            .solve_into(&mut plan.workspace(), &mut witness)
            .unwrap());
        plan.verify_witness(&witness).unwrap();
    }
}

#[test]
fn scaled_early_prefix_allocates_nothing() {
    let plan = SubsetSumFeasibilityPlan::compile(
        &[64; 64],
        64,
        SubsetSumFeasibilityBounds::default(),
        SubsetSumMethod::Bitmap,
    )
    .unwrap();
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
fn automatic_preserves_admitted_method_and_witness_after_scaling() {
    let plan = SubsetSumFeasibilityPlan::compile(
        &[-64_000, 64_000],
        0,
        SubsetSumFeasibilityBounds::default(),
        SubsetSumMethod::Automatic,
    )
    .unwrap();
    assert_eq!(plan.method(), SubsetSumMethod::MeetInTheMiddle);
    let mut witness = [0];
    assert!(plan
        .solve_into(&mut plan.workspace(), &mut witness)
        .unwrap());
    assert_eq!(witness, [3]);
}
