use super::*;

#[test]
fn canonical_basis_is_stable() {
    let matrix = Matrix::new::<3>(3, 3, vec![2, 1, 0, 1, 2, 0, 0, 0, 0]).unwrap();
    let basis = matrix.canonical_row_basis::<3>().unwrap();
    assert_eq!(basis.rows(), 1);
    assert_eq!(basis.as_slice(), &[1, 2, 0]);
    assert_eq!(basis.canonical_row_basis::<3>().unwrap(), basis);
}

#[test]
fn row_space_containment_uses_rank_not_presented_row_count() {
    let redundant = Matrix::new::<2>(2, 2, vec![1, 0, 1, 0]).unwrap();
    let inside = Matrix::new::<2>(1, 2, vec![1, 0]).unwrap();
    let outside = Matrix::new::<2>(1, 2, vec![0, 1]).unwrap();
    assert!(redundant.row_space_contains::<2>(&inside).unwrap());
    assert!(!redundant.row_space_contains::<2>(&outside).unwrap());
}

#[test]
fn gf4_elimination_uses_extension_multiplication() {
    use crate::field::Gf4;

    let matrix = Matrix::new_field::<Gf4>(2, 3, vec![2, 1, 3, 1, 3, 2]).unwrap();
    let basis = matrix.canonical_row_basis_field::<Gf4>().unwrap();
    assert_eq!(basis.rows(), 1);
    assert_eq!(basis.as_slice(), &[1, 3, 2]);
}

#[test]
fn gf4_two_by_two_ranks_match_exhaustive_determinants() {
    use crate::field::Gf4;

    for encoded in 0u16..256 {
        let mut value = encoded;
        let mut data = [0u8; 4];
        for entry in &mut data {
            *entry = (value & 3) as u8;
            value >>= 2;
        }
        let basis = Matrix::new_field::<Gf4>(2, 2, data.to_vec())
            .unwrap()
            .canonical_row_basis_field::<Gf4>()
            .unwrap();
        let determinant = Gf4::sub(Gf4::mul(data[0], data[3]), Gf4::mul(data[1], data[2]));
        let expected_rank = if determinant != 0 {
            2
        } else if data.iter().any(|&entry| entry != 0) {
            1
        } else {
            0
        };
        assert_eq!(basis.rows(), expected_rank, "encoded matrix {encoded}");
    }
}

#[test]
fn null_space_returns_a_canonical_right_kernel() {
    let matrix = Matrix::new::<3>(2, 3, vec![1, 2, 0, 0, 1, 1]).unwrap();
    let kernel = matrix.null_space::<3>().unwrap();
    assert_eq!(kernel.rows(), 1);
    assert_eq!(kernel.as_slice(), &[2, 2, 1]);
    for row in 0..matrix.rows() {
        let product = (0..matrix.cols()).fold(0, |sum, column| {
            Prime::<3>::add(
                sum,
                Prime::<3>::mul(matrix.row(row)[column], kernel.row(0)[column]),
            )
        });
        assert_eq!(product, 0);
    }
}

#[test]
fn runtime_extension_field_elimination_and_null_space_replay() {
    let field = SmallField::new(3, 2).unwrap();
    let matrix = Matrix::new_with_field(&field, 2, 4, vec![1, 3, 4, 2, 0, 1, 5, 7]).unwrap();
    let kernel = matrix.null_space_with(&field).unwrap();
    assert_eq!(kernel.rows(), matrix.cols() - 2);
    for matrix_row in 0..matrix.rows() {
        for kernel_row in 0..kernel.rows() {
            let product = (0..matrix.cols()).fold(0, |sum, column| {
                field.add(
                    sum,
                    field.mul(
                        matrix.row(matrix_row)[column],
                        kernel.row(kernel_row)[column],
                    ),
                )
            });
            assert_eq!(product, 0);
        }
    }
}

#[test]
fn runtime_and_static_gf4_null_spaces_match_exhaustively_on_two_by_two_matrices() {
    use crate::field::Gf4;

    let field = SmallField::new(2, 2).unwrap();
    for encoded in 0u16..256 {
        let mut value = encoded;
        let mut data = [0u8; 4];
        for entry in &mut data {
            *entry = (value & 3) as u8;
            value >>= 2;
        }
        let matrix = Matrix::new_field::<Gf4>(2, 2, data.to_vec()).unwrap();
        assert_eq!(
            matrix.null_space_with(&field).unwrap(),
            matrix.null_space_field::<Gf4>().unwrap(),
            "encoded matrix {encoded}"
        );
    }
}

#[test]
fn algebra_rejects_a_different_field_presentation() {
    use crate::field::Gf4;

    let binary = Matrix::new::<2>(1, 2, vec![1, 1]).unwrap();
    assert_eq!(
        binary.canonical_row_basis_field::<Gf4>(),
        Err(MatrixError::FieldMismatch)
    );
    assert_eq!(
        binary.transpose_field::<Gf4>(),
        Err(MatrixError::FieldMismatch)
    );
    assert_eq!(
        binary.append_row_field::<Gf4>(&[1, 0]),
        Err(MatrixError::FieldMismatch)
    );

    let quaternary = Matrix::new_field::<Gf4>(1, 2, vec![1, 1]).unwrap();
    assert_eq!(
        binary.row_space_contains::<2>(&quaternary),
        Err(MatrixError::FieldMismatch)
    );
}

#[test]
fn runtime_basis_identity_rejects_equal_order_reinterpretation() {
    let first = SmallField::from_modulus(2, &[1, 1, 0, 1]).unwrap();
    let second = SmallField::from_modulus(2, &[1, 0, 1, 1]).unwrap();
    let matrix = Matrix::new_with_field(&first, 1, 2, vec![2, 4]).unwrap();
    assert_eq!(
        matrix.canonical_row_basis_with(&second),
        Err(MatrixError::FieldMismatch)
    );
    assert_eq!(
        matrix.null_space_with(&second),
        Err(MatrixError::FieldMismatch)
    );
}

#[test]
fn serialized_matrix_retains_its_field_identity() {
    let matrix = Matrix::new::<3>(1, 2, vec![1, 2]).unwrap();
    let encoded = serde_json::to_vec(&matrix).unwrap();
    let decoded: Matrix = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(decoded, matrix);
    assert_eq!(
        decoded.canonical_row_basis::<2>(),
        Err(MatrixError::FieldMismatch)
    );

    let mut forged = serde_json::to_value(&matrix).unwrap();
    forged["field"] = serde_json::json!(0);
    assert!(serde_json::from_value::<Matrix>(forged).is_err());
}

#[test]
fn packed_reducer_checks_capacity_and_resets_multiword_labels_without_allocating() {
    let mut reducer = PackedBinaryReducer::<0>::new(258, 257, 5).unwrap();
    let mut prepared = PackedBinaryReducer::<0>::new(258, 257, 5).unwrap();
    let mut unlabelled = PackedBinaryReducer::<0, false>::new(258, 257, 0).unwrap();
    assert!(unlabelled.row_labels.is_empty());
    let mut source = [0; 5];
    let mut label = [0; 5];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..4 {
            reducer.reset::<true>();
            prepared.reset::<true>();
            unlabelled.reset::<true>();
            for bit in 0..257 {
                source.fill(0);
                label.fill(0);
                source[bit / 64] = 1 << (bit % 64);
                label[bit / 64] = 1 << (bit % 64);
                let mut prepared_label = label;
                prepared.insertion_row().copy_from_slice(&source);
                assert!(prepared
                    .insert_prepared::<true, false>(&mut prepared_label, 0, 0)
                    .unwrap());
                assert!(reducer.insert::<true>(&source, &mut label).unwrap());
                assert_eq!(prepared_label, label);
                assert!(unlabelled.insert::<true>(&source, &mut []).unwrap());
            }
            source.fill(u64::MAX);
            source[4] = 1;
            label.fill(0);
            let mut prepared_label = label;
            prepared.insertion_row().copy_from_slice(&source);
            assert!(!prepared
                .insert_prepared::<true, false>(&mut prepared_label, 0, 0)
                .unwrap());
            assert!(!reducer.insert::<true>(&source, &mut label).unwrap());
            assert_eq!(prepared_label, label);
            assert_eq!(prepared.row_additions, reducer.row_additions);
            assert_eq!(
                prepared.coefficient_word_updates,
                reducer.coefficient_word_updates
            );
            assert_eq!(
                prepared.provenance_word_updates,
                reducer.provenance_word_updates
            );
            assert!(!unlabelled.insert::<true>(&source, &mut []).unwrap());
            assert_eq!(unlabelled.rank(), reducer.rank());
            assert_eq!(unlabelled.row_additions, reducer.row_additions);
            assert_eq!(
                unlabelled.coefficient_word_updates,
                reducer.coefficient_word_updates
            );
            assert_eq!(unlabelled.provenance_word_updates, 0);
            assert!(reducer.provenance_word_updates > 0);
            assert_eq!(label, [u64::MAX, u64::MAX, u64::MAX, u64::MAX, 1]);
            assert_eq!(reducer.rank(), 257);
            source.fill(0);
            source[4] = 2;
            prepared.insertion_row().copy_from_slice(&source);
            assert_eq!(
                prepared.insert_prepared::<true, false>(&mut label, 0, 0),
                Err(MatrixError::DimensionOverflow)
            );
            assert_eq!(
                reducer.insert::<true>(&source, &mut label),
                Err(MatrixError::DimensionOverflow)
            );
        }
    });
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
    assert!(matches!(
        PackedBinaryReducer::<0, false>::new(1, 1, 1),
        Err(MatrixError::Shape)
    ));
    assert!(matches!(
        PackedBinaryReducer::<1>::new(1, 1, 2),
        Err(MatrixError::Shape)
    ));
    assert!(matches!(
        PackedBinaryReducer::<0>::new(1, u32::MAX as usize, 1),
        Err(MatrixError::DimensionOverflow)
    ));
}

#[test]
fn packed_reset_clears_occupied_rows_and_spare_without_touching_unused_capacity() {
    let mut reducer = PackedBinaryReducer::<0, false>::new(9, 8, 0).unwrap();
    for row in [1, 2] {
        reducer.insertion_row()[0] = row;
        assert!(reducer
            .insert_prepared::<true, false>(&mut [], 0, 0)
            .unwrap());
    }
    reducer.insertion_row()[0] = 7;
    reducer.pivot_rows[3..].fill(19);
    reducer.reset::<true>();
    assert_eq!(reducer.rank(), 0);
    assert_eq!(reducer.pivot_to_row_for_column(0), None);
    assert_eq!(reducer.pivot_to_row_for_column(1), None);
    assert_eq!(&reducer.pivot_rows[..3], &[0, 0, 0]);
    assert!(reducer.pivot_rows[3..].iter().all(|&word| word == 19));
}

#[test]
fn coefficient_block_width_preserves_reduction_and_provenance() {
    compare_coefficient_blocks::<8, false>();
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            compare_coefficient_blocks::<4, true>();
        }
        if std::arch::is_x86_feature_detected!("avx512f") {
            compare_coefficient_blocks::<8, true>();
        }
    }
}

fn compare_coefficient_blocks<const WORDS: usize, const SIMD: bool>() {
    use proptest::{prelude::*, strategy::ValueTree, test_runner::TestRunner};
    let mut runner = TestRunner::deterministic();
    let mut covered_tails = 0;
    for variables in [511_usize, 512, 513, 1023, 1024, 8193] {
        let words = variables.div_ceil(64);
        for leading_words in 0..words {
            let mut sources =
                proptest::collection::vec(proptest::collection::vec(any::<u64>(), words), 16)
                    .new_tree(&mut runner)
                    .unwrap()
                    .current();
            for source in &mut sources {
                source[..leading_words].fill(0);
                source[leading_words] |= 1;
                if !variables.is_multiple_of(64) {
                    source[words - 1] &= (1 << (variables % 64)) - 1;
                }
            }
            // The zero prefixes move the first pivot through every word.
            // Duplicating the first row guarantees a reduction at each offset,
            // covering every tail for blocks of four and eight words.
            sources.push(sources[0].clone());
            let mut baseline = PackedBinaryReducer::<0>::new(variables, 17, 1).unwrap();
            let mut selected = PackedBinaryReducer::<0>::new(variables, 17, 1).unwrap();
            let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
                for (index, source) in sources.iter().enumerate() {
                    baseline.insertion_row().copy_from_slice(source);
                    selected.insertion_row().copy_from_slice(source);
                    let mut a = [1 << index];
                    let mut b = a;
                    // SIMD instantiations are called only from the x86-64
                    // feature checks at the test entry.
                    let candidate = selected.insert_prepared_kernel::<true, WORDS, SIMD, false>(
                        &mut b,
                        0,
                        selected.full_end(),
                    );
                    assert_eq!(
                        baseline.insert_prepared::<true, false>(&mut a, 0, 0),
                        candidate
                    );
                    assert_eq!(a, b);
                }
                let first_word = selected.row_pivots[0] as usize / 64;
                assert_eq!(first_word, leading_words);
                assert!(selected.row_additions > 0);
                covered_tails |= 1 << ((words - first_word - usize::from(SIMD)) % WORDS);
                assert_eq!(baseline.pivot_rows, selected.pivot_rows);
                assert_eq!(baseline.row_pivots, selected.row_pivots);
                assert_eq!(baseline.row_labels, selected.row_labels);
                assert_eq!(baseline.rank(), selected.rank());
                assert_eq!(baseline.row_additions, selected.row_additions);
                assert_eq!(
                    baseline.coefficient_word_updates,
                    selected.coefficient_word_updates
                );
                assert_eq!(
                    baseline.provenance_word_updates,
                    selected.provenance_word_updates
                );
            });
            assert_eq!(events.allocations, 0);
            assert_eq!(events.reallocations, 0);
        }
    }
    assert_eq!(covered_tails, (1 << WORDS) - 1);
}

#[test]
fn spanned_insertion_matches_full_insertion_without_allocating() {
    compare_spanned_insertion::<4, false>();
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            compare_spanned_insertion::<4, true>();
        }
        if std::arch::is_x86_feature_detected!("avx512f") {
            compare_spanned_insertion::<8, true>();
        }
    }
}

fn compare_spanned_insertion<const WORDS: usize, const SIMD: bool>() {
    use proptest::{prelude::*, strategy::ValueTree, test_runner::TestRunner};
    let mut runner = TestRunner::deterministic();
    for variables in [64_usize, 65, 640, 1025] {
        let last = variables / 64;
        // Sparse rows with bits a few words apart, so bounds and masks matter.
        let rows = proptest::collection::vec(
            (
                proptest::collection::btree_set(0..variables, 1..=4),
                any::<bool>(),
            ),
            variables + 8,
        )
        .new_tree(&mut runner)
        .unwrap()
        .current();
        let label_words = rows.len().div_ceil(64);
        let mut full =
            PackedBinaryReducer::<0>::new(variables + 1, rows.len(), label_words).unwrap();
        let mut spanned =
            PackedBinaryReducer::<0>::new_spanned(variables + 1, rows.len(), label_words).unwrap();
        let mut full_label = vec![0; label_words];
        let mut spanned_label = vec![0; label_words];
        let mut full_values = vec![0; variables.div_ceil(64)];
        let mut spanned_values = vec![0; variables.div_ceil(64)];
        let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            for _ in 0..2 {
                full.reset::<true>();
                spanned.reset::<true>();
                for (index, (support, rhs)) in rows.iter().enumerate() {
                    full_label.fill(0);
                    spanned_label.fill(0);
                    full_label[index / 64] = 1 << (index % 64);
                    spanned_label[index / 64] = 1 << (index % 64);
                    let source = full.insertion_row();
                    for &bit in support {
                        source[bit / 64] |= 1 << (bit % 64);
                    }
                    source[last] |= u64::from(*rhs) << (variables % 64);
                    let source = spanned.insertion_row();
                    let (mut begin, mut end) = (usize::MAX, 0);
                    for &bit in support {
                        source[bit / 64] |= 1 << (bit % 64);
                        begin = begin.min(bit / 64);
                        end = end.max(bit / 64 + 1);
                    }
                    let end = end.min(last);
                    source[last] |= u64::from(*rhs) << (variables % 64);
                    assert_eq!(
                        full.insert_prepared::<true, false>(&mut full_label, 0, 0),
                        // SIMD instantiations are called only from the x86-64
                        // feature checks at the test entry.
                        spanned.insert_prepared_kernel::<true, WORDS, SIMD, true>(
                            &mut spanned_label,
                            begin,
                            end
                        )
                    );
                    assert_eq!(full_label, spanned_label);
                }
                assert_eq!(full.rank(), spanned.rank());
                assert_eq!(full.row_pivots, spanned.row_pivots);
                assert_eq!(full.pivot_rows, spanned.pivot_rows);
                assert_eq!(full.row_labels, spanned.row_labels);
                assert_eq!(full.row_additions, spanned.row_additions);
                assert!(spanned.coefficient_word_updates <= full.coefficient_word_updates);
                if full.pivot_to_row_for_column(variables).is_none() {
                    full.affine_assignment::<false>(variables, &mut full_values);
                    spanned.affine_assignment::<true>(variables, &mut spanned_values);
                    assert_eq!(full_values, spanned_values);
                }
            }
        });
        assert_eq!(events.allocations, 0);
        assert_eq!(events.reallocations, 0);
    }
}

#[test]
fn full_insertion_into_a_spanned_reducer_keeps_later_spans_exact() {
    // Eleven coefficient words: a full insertion with a middle word must be
    // bounded by the whole width, or a later spanned reduction skips it.
    let variables = 640;
    let mut spanned = PackedBinaryReducer::<0, false>::new_spanned(variables + 1, 4, 0).unwrap();
    let mut full = PackedBinaryReducer::<0, false>::new(variables + 1, 4, 0).unwrap();
    for reducer in [&mut spanned, &mut full] {
        let row = reducer.insertion_row();
        row[0] = 1;
        row[5] = 1;
        assert!(reducer
            .insert_prepared::<false, false>(&mut [], 0, 0)
            .unwrap());
    }
    spanned.insertion_row()[0] = 1;
    assert!(spanned
        .insert_prepared::<false, true>(&mut [], 0, 1)
        .unwrap());
    full.insertion_row()[0] = 1;
    assert!(full.insert_prepared::<false, false>(&mut [], 0, 0).unwrap());
    assert_eq!(spanned.row_pivots, full.row_pivots);
    assert_eq!(spanned.pivot_rows, full.pivot_rows);
    assert_eq!(spanned.pivot_to_row_for_column(320), Some(1));
}
