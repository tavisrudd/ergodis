use super::*;
use crate::field::Gf4;

#[test]
fn candidate_loops_retain_improvements_and_ties_without_allocating() {
    let normalization = Matrix::new::<2>(2, 2, vec![1, 0, 0, 1]).unwrap();
    let (_, events) = ergodis_test_alloc::measure_allocations(|| {
        for _ in 0..8 {
            let general = compile_binary_target_subspace::<Gf4>(
                &[1, 2, 1, 2],
                &[0, 1],
                &normalization,
                256,
                16,
            )
            .unwrap();
            let scalar = compile_binary_rank_one::<Gf4>(&[1, 2, 1, 2], 0, 16).unwrap();
            assert_eq!(general.target_union_cost(), 2);
            assert_eq!(scalar.recovery_cost(), 1);
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn prepared_label_storage_uses_the_reachable_span_and_refuses_unreservable_sizes() {
    let table = PreparedWitnessTable::new::<Gf4>([1, 1].into_iter(), vec![0; 8]).unwrap();
    assert_eq!(table.slots.len(), 256);
    assert!(matches!(
        PreparedWitnessTable::new::<Gf4>([1, 2].into_iter(), vec![0; 31]),
        Err(TransferError::WitnessCapacity)
    ));
}

#[test]
#[ignore = "retained enumeration counter and profile probe"]
fn enumeration_profile() {
    let repetitions: usize = std::env::var("ERGODIS_TRANSFER_REPEATS")
        .unwrap()
        .parse()
        .unwrap();
    let scalar = std::env::var("ERGODIS_TRANSFER_SCALAR").unwrap() == "1";
    let columns = [1, 2, 1, 2];
    let normalization = Matrix::new::<2>(2, 2, vec![1, 0, 0, 1]).unwrap();
    let mut candidates = 0;
    let mut checksum = 0;
    if scalar {
        for _ in 0..repetitions {
            let profile =
                compile_binary_rank_one::<Gf4>(std::hint::black_box(&columns), 0, 16).unwrap();
            candidates += profile.candidates_examined();
            checksum += profile.recovery_cost();
            std::hint::black_box(profile);
        }
    } else {
        for _ in 0..repetitions {
            let profile = compile_binary_target_subspace::<Gf4>(
                std::hint::black_box(&columns),
                &[0, 1],
                &normalization,
                256,
                16,
            )
            .unwrap();
            candidates +=
                profile.ordinary_candidates_examined() + profile.target_candidates_examined();
            checksum += profile.target_union_cost();
            std::hint::black_box(profile);
        }
    }
    println!("candidates={candidates} checksum={checksum}");
}

#[test]
fn paper_gf4_profiles_have_equal_scalars_and_different_labels() {
    let first = compile_binary_rank_one::<Gf4>(&[1, 1, 2], 0, 8).unwrap();
    let second = compile_binary_rank_one::<Gf4>(&[1, 1, 3], 0, 8).unwrap();
    assert_eq!(first.recovery_cost(), 1);
    assert_eq!(second.recovery_cost(), 1);
    assert_eq!(first.inner_dual().unwrap().cost, 2);
    assert_eq!(second.inner_dual().unwrap().cost, 2);
    assert_eq!(first.k_p().rows(), 0);
    assert_eq!(first.d_p().as_slice(), &[1, 0]);
    assert_eq!(first.quotient_dimension(), 1);
    assert_eq!(first.k_p(), second.k_p());
    assert_eq!(first.d_p(), second.d_p());
    let ordinary_first = first
        .ordinary()
        .iter()
        .map(|entry| entry.as_ref().map(|witness| witness.cost))
        .collect::<Vec<_>>();
    let ordinary_second = second
        .ordinary()
        .iter()
        .map(|entry| entry.as_ref().map(|witness| witness.cost))
        .collect::<Vec<_>>();
    let target_first = first
        .target_normalized()
        .iter()
        .map(|entry| entry.as_ref().map(|witness| witness.cost))
        .collect::<Vec<_>>();
    let target_second = second
        .target_normalized()
        .iter()
        .map(|entry| entry.as_ref().map(|witness| witness.cost))
        .collect::<Vec<_>>();
    assert_eq!(ordinary_first, [Some(0), Some(1), Some(1), Some(2)]);
    assert_eq!(ordinary_second, [Some(0), Some(1), Some(2), Some(1)]);
    assert_eq!(target_first, [Some(1), Some(0), Some(2), Some(1)]);
    assert_eq!(target_second, [Some(1), Some(0), Some(1), Some(2)]);
}

#[test]
fn target_subspace_rank_one_specializes_to_scalar_profile() {
    let normalization = Matrix::new::<2>(1, 1, vec![1]).unwrap();
    let general =
        compile_binary_target_subspace::<Gf4>(&[1, 1, 2], &[0], &normalization, 8, 4).unwrap();
    let scalar = compile_binary_rank_one::<Gf4>(&[1, 1, 2], 0, 8).unwrap();
    assert_eq!(general.demand_dimension(), 1);
    assert_eq!(general.target_union_cost(), scalar.recovery_cost());
    assert_eq!(general.ordinary_candidates_examined(), 8);
    assert_eq!(general.target_candidates_examined(), 4);
    let general_costs = general
        .ordinary()
        .iter()
        .map(|entry| (entry.label.as_slice()[0], entry.cost))
        .collect::<Vec<_>>();
    let scalar_costs = scalar
        .ordinary()
        .iter()
        .enumerate()
        .filter_map(|(label, entry)| entry.as_ref().map(|entry| (label as u8, entry.cost)))
        .collect::<Vec<_>>();
    assert_eq!(general_costs, scalar_costs);
}

#[test]
fn rank_two_target_union_retains_matrix_labels_and_witness() {
    let normalization = Matrix::new::<2>(2, 2, vec![1, 0, 0, 1]).unwrap();
    let profile =
        compile_binary_target_subspace::<Gf4>(&[1, 2, 1, 2], &[0, 1], &normalization, 256, 16)
            .unwrap();
    assert_eq!(profile.demand_dimension(), 2);
    assert_eq!(profile.target_union_cost(), 2);
    assert_eq!(profile.inner_dual().unwrap().cost, 2);
    let zero = profile
        .target_normalized()
        .iter()
        .find(|entry| entry.label.as_slice() == [0, 0])
        .unwrap();
    assert_eq!(zero.cost, 2);
    assert_eq!(zero.coefficients.as_slice(), &[1, 0, 0, 1, 1, 0, 0, 1]);
    let (ordinary, target) = profile.cost_tables::<Gf4>().unwrap();
    assert_eq!(ordinary.shape(), (1, 2));
    assert_eq!(target.shape(), (1, 2));
}

#[test]
fn target_subspace_rejects_dependent_normalization_columns() {
    let normalization = Matrix::new::<2>(2, 2, vec![1, 0, 1, 0]).unwrap();
    assert!(matches!(
        compile_binary_target_subspace::<Gf4>(&[1, 2, 1, 2], &[0, 1], &normalization, 256, 16),
        Err(TransferError::DependentNormalization)
    ));
}

#[test]
fn target_subspace_rejects_nonbinary_matrix_presentation() {
    let normalization = Matrix::new_field::<Gf4>(1, 1, vec![1]).unwrap();
    assert!(matches!(
        compile_binary_target_subspace::<Gf4>(&[1, 1, 2], &[0], &normalization, 8, 4),
        Err(TransferError::Matrix(MatrixError::FieldMismatch))
    ));
}

#[test]
fn enumeration_budget_fails_closed() {
    let error = compile_binary_rank_one::<Gf4>(&[1, 1, 2], 0, 7).unwrap_err();
    assert!(matches!(
        error,
        TransferError::CandidateBudget {
            required: 8,
            budget: 7
        }
    ));
}

#[test]
fn binary_compiler_rejects_odd_characteristic() {
    use crate::field::Prime;

    assert!(matches!(
        compile_binary_rank_one::<Prime<3>>(&[1, 1], 0, 4),
        Err(TransferError::BaseFieldMismatch)
    ));
}

#[test]
fn packed_pair_bases_match_matrix_elimination_for_all_three_column_encoders() {
    use crate::field::Gf4;

    for encoded in 0u8..64 {
        let columns = [encoded & 3, (encoded >> 2) & 3, (encoded >> 4) & 3];
        for target in 0..3 {
            let Ok(profile) = compile_binary_rank_one::<Gf4>(&columns, target, 8) else {
                continue;
            };
            let normalization = Matrix::new::<2>(1, 1, vec![1]).unwrap();
            let general =
                compile_binary_target_subspace::<Gf4>(&columns, &[target], &normalization, 8, 4)
                    .unwrap();
            for (entries, scalar) in [
                (general.ordinary(), profile.ordinary()),
                (general.target_normalized(), profile.target_normalized()),
            ] {
                assert_eq!(entries.len(), scalar.iter().flatten().count());
                for entry in entries {
                    let expected = scalar[entry.label.as_slice()[0] as usize].as_ref().unwrap();
                    assert_eq!(entry.cost, expected.cost);
                    assert_eq!(
                        entry.coefficients.as_slice(),
                        expected.coefficients.as_ref()
                    );
                }
            }
            let mut dual_rows = Vec::new();
            let mut shortened_rows = Vec::new();
            for mask in 1u8..8 {
                let label = columns
                    .iter()
                    .enumerate()
                    .fold(0u8, |label, (index, &column)| {
                        if mask & (1 << index) == 0 {
                            label
                        } else {
                            Gf4::add(label, column)
                        }
                    });
                if label != 0 {
                    continue;
                }
                let helper_row = (0..3)
                    .filter(|&coordinate| coordinate != target)
                    .map(|coordinate| (mask >> coordinate) & 1)
                    .collect::<Vec<_>>();
                dual_rows.extend_from_slice(&helper_row);
                if mask & (1 << target) == 0 {
                    shortened_rows.extend_from_slice(&helper_row);
                }
            }
            let expected_d = Matrix::new::<2>(dual_rows.len() / 2, 2, dual_rows)
                .unwrap()
                .canonical_row_basis::<2>()
                .unwrap();
            let expected_k = Matrix::new::<2>(shortened_rows.len() / 2, 2, shortened_rows)
                .unwrap()
                .canonical_row_basis::<2>()
                .unwrap();
            assert_eq!(profile.d_p(), &expected_d);
            assert_eq!(profile.k_p(), &expected_k);
        }
    }
}
