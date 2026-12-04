use super::*;

#[test]
fn maximum_width_gray_keeps_the_witness() {
    let generator = Matrix::new::<2>(1, u16::MAX as usize, vec![1; u16::MAX as usize]).unwrap();
    let compiled = CompiledBinaryLinearCode::compile(&generator).unwrap();
    let result = compiled.minimum_nonzero_weight();
    assert_eq!(result.weight, Some(u16::MAX));
    assert_eq!(result.candidates, 1);
    assert_eq!(result.support.len(), usize::from(u16::MAX));
    assert!(result.support.iter().copied().eq(0..u16::MAX));
}

#[test]
fn maximum_width_systematic_keeps_the_witness_without_allocating() {
    let generator = Matrix::new::<2>(1, u16::MAX as usize, vec![1; u16::MAX as usize]).unwrap();
    let mut compiled = CompiledBinaryLinearCode::compile(&generator).unwrap();
    // A rank-one basis is systematic on any one of its nonzero columns.
    compiled.systematic_bases = compiled.basis_words.clone();
    compiled.information_set_count = 1;
    let mut workspace = compiled.workspace();
    let (summary, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        compiled.minimum_nonzero_weight_brouwer_zimmermann_scan(&mut workspace)
    });
    assert_eq!(summary.weight, Some(u16::MAX));
    assert_eq!(summary.candidates, 1);
    assert!(workspace.best == compiled.basis_words);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn direct_compile_refuses_zero_coordinates() {
    for rows in [0, 1] {
        let generator = Matrix::zeros::<2>(rows, 0).unwrap();
        assert!(matches!(
            CompiledBinaryLinearCode::compile(&generator),
            Err(BinaryLinearCodeError::InvalidPreparationShape)
        ));
    }
}

#[test]
fn preparation_reuses_shape_contract_for_fresh_binary_data() {
    let plan = BinaryLinearCodePreparation::<2, 8>::new(BinaryLinearPreparation::GrayOnly).unwrap();
    let automatic =
        BinaryLinearCodePreparation::<2, 8>::new(BinaryLinearPreparation::Automatic).unwrap();
    for (rows, columns, entries, expected) in [
        (1, 4, vec![1, 1, 0, 0], Some(2)),
        (
            2,
            8,
            vec![0, 0, 1, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0],
            Some(1),
        ),
        (0, 3, vec![], None),
    ] {
        let matrix = Matrix::new::<2>(rows, columns, entries).unwrap();
        let input = plan.admit(&matrix).unwrap();
        let compiled = plan.compile(&input).unwrap();
        let reference = CompiledBinaryLinearCode::compile(&matrix).unwrap();
        assert_eq!(compiled.minimum_nonzero_weight().weight, expected);
        assert_eq!(
            compiled.minimum_nonzero_weight(),
            reference.minimum_nonzero_weight()
        );
        assert_eq!(
            automatic.compile(&input).unwrap().minimum_nonzero_weight(),
            reference.minimum_nonzero_weight()
        );
    }
}

#[test]
fn preparation_and_matrix_boundaries_reject_invalid_inputs() {
    assert!(BinaryLinearCodePreparation::<64, 8>::new(BinaryLinearPreparation::GrayOnly).is_err());
    assert!(BinaryLinearCodePreparation::<2, 0>::new(BinaryLinearPreparation::GrayOnly).is_err());
    assert!(
        BinaryLinearCodePreparation::<2, 65536>::new(BinaryLinearPreparation::GrayOnly).is_err()
    );
    let plan = BinaryLinearCodePreparation::<2, 4>::new(BinaryLinearPreparation::GrayOnly).unwrap();
    for matrix in [
        Matrix::zeros::<2>(3, 4).unwrap(),
        Matrix::zeros::<2>(2, 5).unwrap(),
        Matrix::zeros::<2>(0, 0).unwrap(),
    ] {
        assert_eq!(
            plan.admit(&matrix).unwrap_err(),
            BinaryLinearCodeError::OutsidePreparationShape
        );
    }
    let wrong_field = Matrix::new::<3>(1, 4, vec![0, 1, 0, 0]).unwrap();
    assert_eq!(
        plan.admit(&wrong_field).unwrap_err(),
        BinaryLinearCodeError::Matrix(MatrixError::FieldMismatch)
    );
    let mut unchecked =
        serde_json::to_value(Matrix::new::<2>(1, 4, vec![1, 0, 0, 0]).unwrap()).unwrap();
    unchecked["data"] = serde_json::json!([2, 0, 0, 0]);
    assert!(serde_json::from_value::<Matrix>(unchecked.clone()).is_err());
    unchecked["data"] = serde_json::json!([1]);
    assert!(serde_json::from_value::<Matrix>(unchecked).is_err());
}

#[test]
fn explicit_gray_preparation_omits_only_optional_systematic_bases() {
    let mut entries = vec![0; 24 * 48];
    for row in 0..24 {
        entries[row * 48 + row] = 1;
        entries[row * 48 + 24 + row] = 1;
    }
    let matrix = Matrix::new::<2>(24, 48, entries).unwrap();
    let plan =
        BinaryLinearCodePreparation::<24, 48>::new(BinaryLinearPreparation::GrayOnly).unwrap();
    let input = plan.admit(&matrix).unwrap();
    let gray = plan.compile(&input).unwrap();
    let automatic = CompiledBinaryLinearCode::compile(&matrix).unwrap();
    assert_eq!(gray.basis_words, automatic.basis_words);
    assert_eq!(gray.rank(), automatic.rank());
    assert_eq!(gray.information_set_count(), 0);
    assert!(gray.systematic_bases.is_empty());
    assert_eq!(gray.recommended_algorithm(), BinaryLinearAlgorithm::Gray);
    assert_eq!(automatic.information_set_count(), 2);
}

#[test]
fn typed_preparation_preserves_allocation_free_gray_scans() {
    let matrix = Matrix::new::<2>(2, 4, vec![1, 1, 0, 0, 0, 0, 1, 1]).unwrap();
    let plan = BinaryLinearCodePreparation::<2, 4>::new(BinaryLinearPreparation::GrayOnly).unwrap();
    let compiled = plan.compile(&plan.admit(&matrix).unwrap()).unwrap();
    let mut workspace = compiled.workspace();
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..32 {
            let summary = compiled.minimum_nonzero_weight_gray_scan(&mut workspace);
            assert_eq!(summary.weight, Some(2));
            assert_eq!(summary.candidates, 3);
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

fn force_brouwer_zimmermann(mut compiled: CompiledBinaryLinearCode) -> CompiledBinaryLinearCode {
    let rank = compiled.rank();
    let word_count = compiled.word_count as usize;
    let systematic_bases = compile_disjoint_systematic_bases(
        &compiled.basis_words,
        rank,
        word_count,
        compiled.coordinate_count(),
    );
    compiled.information_set_count = (systematic_bases.len() / (rank * word_count)) as u16;
    compiled.systematic_row_upper_bound = systematic_bases
        .chunks_exact(word_count)
        .map(packed_weight)
        .min()
        .unwrap_or(u16::MAX);
    compiled.systematic_bases = systematic_bases.into_boxed_slice();
    compiled
}

#[test]
fn gray_enumeration_finds_and_replays_the_minimum_word() {
    let generator = Matrix::new::<2>(
        3,
        8,
        vec![
            1, 1, 1, 1, 0, 0, 0, 0, //
            0, 0, 1, 1, 1, 1, 0, 0, //
            0, 0, 0, 0, 1, 1, 1, 1,
        ],
    )
    .unwrap();
    let compiled = CompiledBinaryLinearCode::compile(&generator).unwrap();
    let result = compiled.minimum_nonzero_weight();
    assert_eq!(compiled.rank(), 3);
    assert_eq!(result.weight, Some(4));
    assert_eq!(result.candidates, 7);
    assert_eq!(result.support.len(), 4);
}

#[test]
fn rank_zero_code_has_no_nonzero_word() {
    let generator = Matrix::new::<2>(0, 9, Vec::new()).unwrap();
    let compiled = CompiledBinaryLinearCode::compile(&generator).unwrap();
    assert_eq!(compiled.minimum_nonzero_weight().weight, None);
}

#[test]
fn weight_one_is_an_exact_early_stop() {
    let generator = Matrix::new::<2>(2, 4, vec![1, 0, 0, 0, 0, 1, 1, 0]).unwrap();
    let result = CompiledBinaryLinearCode::compile(&generator)
        .unwrap()
        .minimum_nonzero_weight();
    assert_eq!(result.weight, Some(1));
    assert_eq!(&*result.support, &[0]);
    assert_eq!(result.candidates, 1);
}

#[test]
fn brouwer_zimmermann_matches_gray_on_deterministic_small_codes() {
    let mut seed = 0x4d59_5df4_d0f3_3173u64;
    for rank in 4..=10 {
        let coordinates = rank * 3;
        for _ in 0..12 {
            let mut data = vec![0u8; rank * coordinates];
            for row in 0..rank {
                data[row * coordinates + row] = 1;
                data[row * coordinates + rank + row] = 1;
                for coordinate in 2 * rank..coordinates {
                    seed = seed
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1_442_695_040_888_963_407);
                    data[row * coordinates + coordinate] = (seed >> 63) as u8;
                }
            }
            let matrix = Matrix::new::<2>(rank, coordinates, data).unwrap();
            let compiled =
                force_brouwer_zimmermann(CompiledBinaryLinearCode::compile(&matrix).unwrap());
            assert!(compiled.information_set_count() >= 2);
            let gray = compiled.minimum_nonzero_weight_gray_scan(&mut compiled.workspace());
            let bz =
                compiled.minimum_nonzero_weight_brouwer_zimmermann_scan(&mut compiled.workspace());
            assert_eq!(bz.weight, gray.weight);
        }
    }
}

#[test]
fn automatic_crossover_uses_information_set_lower_bound() {
    let rank = 24;
    let coordinates = rank * 2;
    let mut data = vec![0u8; rank * coordinates];
    for row in 0..rank {
        data[row * coordinates + row] = 1;
        data[row * coordinates + rank + row] = 1;
    }
    let matrix = Matrix::new::<2>(rank, coordinates, data).unwrap();
    let compiled = CompiledBinaryLinearCode::compile(&matrix).unwrap();
    assert_eq!(compiled.information_set_count(), 2);
    assert_eq!(
        compiled.recommended_algorithm(),
        BinaryLinearAlgorithm::BrouwerZimmermann
    );
    let result = compiled.minimum_nonzero_weight();
    assert_eq!(result.weight, Some(2));
    assert_eq!(result.candidates, 48);
}

#[test]
fn affine_walk_matches_exhaustive_offsets_and_resumes_without_allocation() {
    let generator = Matrix::new::<2>(
        3,
        6,
        vec![1, 0, 0, 1, 1, 0, 0, 1, 0, 1, 0, 1, 0, 0, 1, 0, 1, 1],
    )
    .unwrap();
    let rows = [0b011001u64, 0b101010, 0b110100];
    for offset in 0..64u64 {
        for target in 0..=6u16 {
            let code =
                BinaryAffineCode::compile(&generator, &[offset], target, 1, 1 << 20).unwrap();
            let expected = (0..8).any(|u| {
                let r =
                    rows.iter().enumerate().fold(
                        offset,
                        |r, (j, &row)| if u >> j & 1 != 0 { r ^ row } else { r },
                    );
                r.count_ones() <= u32::from(target)
            });
            let mut workspace = code.workspace();
            let mut cursor = BinaryAffineCursor::default();
            let (found, allocations) =
                ergodis_test_alloc::measure_current_thread_allocations(|| {
                    let mut found = false;
                    while let Some(weight) = code.next(&mut cursor, &mut workspace) {
                        assert_eq!(
                            weight as u32,
                            workspace
                                .affine_candidate()
                                .iter()
                                .map(|w| w.count_ones())
                                .sum::<u32>()
                        );
                        assert!(weight <= target);
                        found = true;
                    }
                    found
                });
            assert_eq!(found, expected, "offset={offset}, target={target}");
            assert_eq!(cursor.seen_bounded_vector(), expected);
            assert_eq!(cursor.candidates(), code.candidate_bound());
            assert_eq!(allocations, ergodis_test_alloc::AllocationEvents::default());
            assert_eq!(code.next(&mut cursor, &mut workspace), None);
        }
    }
}

#[test]
fn affine_preparation_checks_coordinates_tail_bits_and_budget() {
    let generator = Matrix::new::<2>(1, 2, vec![1, 1]).unwrap();
    for sets in [[&[0u16][..], &[2u16][..]], [&[0, 0][..], &[1][..]]] {
        assert!(BinaryAffineCode::compile_with_information_sets(
            &generator,
            &[0],
            0,
            sets,
            1 << 20
        )
        .is_err());
    }
    assert!(BinaryAffineCode::compile(&generator, &[4], 0, 0, 1 << 20).is_err());
    assert!(BinaryAffineCode::compile(&generator, &[0], 0, 0, 0).is_err());
    let zero = Matrix::zeros::<2>(0, 65).unwrap();
    let code = BinaryAffineCode::compile(&zero, &[0, 1], 1, 0, 100).unwrap();
    let mut cursor = BinaryAffineCursor::default();
    let mut workspace = code.workspace();
    assert_eq!(code.next(&mut cursor, &mut workspace), Some(1));
    assert_eq!(workspace.affine_candidate(), &[0, 1]);
    assert!(BinaryAffineCode::compile(&zero, &[0, 2], 1, 0, 100).is_err());
}

#[test]
fn affine_resume_can_reject_first_lift_and_accept_a_later_vector() {
    let generator = Matrix::new::<2>(1, 2, vec![1, 1]).unwrap();
    let code = BinaryAffineCode::compile(&generator, &[1], 1, 0, 100).unwrap();
    let mut cursor = BinaryAffineCursor::default();
    let mut workspace = code.workspace();
    assert_eq!(code.next(&mut cursor, &mut workspace), Some(1));
    let first = workspace.affine_candidate()[0];
    let mut found_different = false;
    while code.next(&mut cursor, &mut workspace).is_some() {
        found_different |= workspace.affine_candidate()[0] != first;
    }
    assert!(found_different);
    assert!(cursor.seen_bounded_vector());
    assert_eq!(cursor.candidates(), code.candidate_bound());
}

#[test]
fn affine_cursor_repeated_exhaustion_allocates_nothing() {
    let mut entries = vec![0u8; 32 * 64];
    for j in 0..32 {
        entries[j * 64 + j] = 1;
        entries[j * 64 + 32 + j] = 1;
    }
    let generator = Matrix::new::<2>(32, 64, entries).unwrap();
    let code = BinaryAffineCode::compile(&generator, &[u32::MAX as u64], 7, 0, 1 << 24).unwrap();
    assert_eq!(code.candidate_bound(), 10978);
    let mut workspace = code.workspace();
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..128 {
            let mut cursor = BinaryAffineCursor::default();
            assert_eq!(code.next(&mut cursor, &mut workspace), None);
            assert_eq!(cursor.candidates(), 10978);
            assert!(!cursor.seen_bounded_vector());
            std::hint::black_box(workspace.affine_candidate());
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}
