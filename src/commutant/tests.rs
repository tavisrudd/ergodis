use super::*;

#[test]
fn identity_refuses_unsupported_dimensions_before_building_rows() {
    for dimension in [0, 64, 65, usize::MAX] {
        let result = std::panic::catch_unwind(|| PackedBinaryLinearMap::identity(dimension));
        assert!(result.is_ok(), "dimension {dimension} must not panic");
        assert_eq!(result.unwrap(), Err(BinaryCommutantError::Dimension));
    }
    let identity = PackedBinaryLinearMap::identity(63).unwrap();
    assert_eq!(identity.dimension(), 63);
    assert_eq!(identity.apply((1_u64 << 63) - 1), Some((1_u64 << 63) - 1));
}

fn map(rows: &[u64]) -> PackedBinaryLinearMap {
    PackedBinaryLinearMap::new(rows.len(), rows.to_vec()).unwrap()
}

fn multiplication_by_x(degree: usize, polynomial: u64) -> PackedBinaryLinearMap {
    let mut rows = vec![0_u64; degree];
    for source in 0..degree {
        let image = if source + 1 < degree {
            1_u64 << (source + 1)
        } else {
            polynomial & ((1_u64 << degree) - 1)
        };
        let mut bits = image;
        while bits != 0 {
            let target = bits.trailing_zeros() as usize;
            rows[target] |= 1_u64 << source;
            bits &= bits - 1;
        }
    }
    PackedBinaryLinearMap::new(degree, rows).unwrap()
}

#[test]
fn every_two_dimensional_single_generator_commutant_replays() {
    for packed in 0_u64..16 {
        let action = PackedBinaryAction::new(2, vec![map(&[packed & 3, packed >> 2])]).unwrap();
        let commutant = compile_binary_commutant(&action).unwrap();
        verify_binary_commutant(&action, &commutant).unwrap();
    }
}

#[test]
fn central_idempotent_splits_nonisomorphic_blocks() {
    let generator = map(&[0b010, 0b011, 0b100]);
    let action = PackedBinaryAction::new(3, vec![generator.clone()]).unwrap();
    let commutant = compile_binary_commutant(&action).unwrap();
    verify_binary_commutant(&action, &commutant).unwrap();
    assert_eq!(commutant.algebra_dimension(), 3);

    let split = commutant
        .find_central_split(1 << commutant.algebra_dimension())
        .unwrap()
        .unwrap();
    verify_binary_invariant_split(&action, &commutant, &split).unwrap();
    assert_eq!(
        [split.image_dimension(), split.kernel_dimension()]
            .into_iter()
            .product::<usize>(),
        2
    );
    for vector in 0_u64..8 {
        let (image, kernel) = split.project(vector).unwrap();
        assert_eq!(split.reconstruct(image, kernel), Some(vector));
        let compact = split.project_coordinates(vector).unwrap();
        assert_eq!(
            split.reconstruct_coordinates(compact.0, compact.1),
            Some(vector)
        );
        assert_eq!(
            split.project(generator.apply(vector).unwrap()).unwrap(),
            (
                generator.apply(image).unwrap(),
                generator.apply(kernel).unwrap()
            )
        );
    }
}

#[test]
fn trivial_action_is_one_isotypic_block() {
    let action =
        PackedBinaryAction::new(2, vec![PackedBinaryLinearMap::identity(2).unwrap()]).unwrap();
    let commutant = compile_binary_commutant(&action).unwrap();
    assert_eq!(commutant.algebra_dimension(), 4);
    verify_binary_commutant(&action, &commutant).unwrap();
    assert!(commutant.find_central_split(16).unwrap().is_none());
}

#[test]
fn coordinate_cycle_induces_irreducible_even_parity_action() {
    let subspace = Matrix::new::<2>(2, 3, [1, 1, 0, 0, 1, 1]).unwrap();
    let permutations = vec![vec![1_u16, 2, 0].into_boxed_slice()];
    let action = compile_binary_subspace_action(&subspace, &permutations).unwrap();
    verify_binary_subspace_action(&subspace, &permutations, &action).unwrap();
    let generator = &action.generators()[0];
    assert_eq!(
        generator
            .compose(generator)
            .unwrap()
            .compose(generator)
            .unwrap(),
        PackedBinaryLinearMap::identity(2).unwrap()
    );
    let commutant = compile_binary_commutant(&action).unwrap();
    verify_binary_commutant(&action, &commutant).unwrap();
    assert_eq!(commutant.algebra_dimension(), 2);
    assert!(commutant.find_central_split(4).unwrap().is_none());
    let field = certify_binary_extension_field(&action, generator.clone(), 2).unwrap();
    assert_eq!(field.scalar_dimension(), 1);
    verify_binary_extension_field(&action, &field).unwrap();
}

#[test]
fn bounded_commutant_search_discovers_f4_without_hot_loop_allocation() {
    let generator = map(&[0b10, 0b11]);
    let action = PackedBinaryAction::new(2, vec![generator]).unwrap();
    let commutant = compile_binary_commutant(&action).unwrap();
    let search = commutant.search_extension_field(&[2], 4).unwrap();
    let field = search.field.unwrap();
    assert_eq!(field.degree(), 2);
    assert!(search.combinations_examined <= 4);
    assert!(search.invertible_candidates > 0);
    assert!(search.degree_tests > 0);
    verify_binary_extension_field(&action, &field).unwrap();
}

#[test]
fn bounded_commutant_search_discovers_f8_and_rejects_product_algebra() {
    let generator = map(&[0b100, 0b101, 0b010]);
    let action = PackedBinaryAction::new(3, vec![generator]).unwrap();
    let commutant = compile_binary_commutant(&action).unwrap();
    let search = commutant.search_extension_field(&[3, 3], 8).unwrap();
    let field = search.field.unwrap();
    assert_eq!(field.degree(), 3);
    verify_binary_extension_field(&action, &field).unwrap();

    let product_generator = map(&[0b010, 0b011, 0b100]);
    let product_action = PackedBinaryAction::new(3, vec![product_generator]).unwrap();
    let product_commutant = compile_binary_commutant(&product_action).unwrap();
    let product_search = product_commutant
        .search_extension_field(&[3], 1_u64 << product_commutant.algebra_dimension())
        .unwrap();
    assert!(product_search.field.is_none());
    assert!(product_search.degree_tests > 0);
}

#[test]
fn bounded_commutant_search_validates_degrees_and_divisibility() {
    let action = PackedBinaryAction::new(3, Vec::new()).unwrap();
    let commutant = compile_binary_commutant(&action).unwrap();
    assert_eq!(
        commutant.search_extension_field(&[1], 1).unwrap_err(),
        BinaryCommutantError::FieldDegree
    );
    let search = commutant.search_extension_field(&[2], 1).unwrap();
    assert!(search.field.is_none());
    assert_eq!(search.combinations_examined, 0);
}

#[test]
fn bounded_commutant_search_matches_exhaustive_two_dimensional_oracle() {
    for action_bits in 0_u64..16 {
        let action_generator = map(&[action_bits & 3, action_bits >> 2]);
        let action = PackedBinaryAction::new(2, vec![action_generator.clone()]).unwrap();
        let commutant = compile_binary_commutant(&action).unwrap();
        let search = commutant
            .search_extension_field(&[2], 1_u64 << commutant.algebra_dimension())
            .unwrap();
        let exhaustive_exists = (0_u64..16).any(|candidate_bits| {
            let candidate = map(&[candidate_bits & 3, candidate_bits >> 2]);
            candidate.commutes_with(&action_generator)
                && certify_binary_extension_field_exhaustive(&action, candidate, 2).is_ok()
        });
        assert_eq!(
            search.field.is_some(),
            exhaustive_exists,
            "action={action_bits:#x}"
        );
        if let Some(field) = search.field {
            verify_binary_extension_field(&action, &field).unwrap();
        }
    }
}

#[test]
fn replay_rejects_a_dependent_commutant_basis() {
    let action = PackedBinaryAction::new(2, vec![map(&[0b10, 0b11])]).unwrap();
    let mut commutant = compile_binary_commutant(&action).unwrap();
    assert!(commutant.basis.len() >= 2);
    commutant.basis[0] = commutant.basis[1].clone();
    assert_eq!(
        verify_binary_commutant(&action, &commutant).unwrap_err(),
        BinaryCommutantError::Certificate
    );
}

#[test]
fn induced_action_rejects_noninvariant_subspace() {
    let subspace = Matrix::new::<2>(1, 3, [1, 1, 0]).unwrap();
    let permutations = vec![vec![1_u16, 2, 0].into_boxed_slice()];
    assert_eq!(
        compile_binary_subspace_action(&subspace, &permutations).unwrap_err(),
        BinaryCommutantError::NotInvariant
    );
}

#[test]
fn identity_does_not_fake_an_extension_field() {
    let action =
        PackedBinaryAction::new(2, vec![PackedBinaryLinearMap::identity(2).unwrap()]).unwrap();
    assert_eq!(
        certify_binary_extension_field(&action, PackedBinaryLinearMap::identity(2).unwrap(), 2,)
            .unwrap_err(),
        BinaryCommutantError::NotExtensionField
    );
}

#[test]
fn irreducibility_certificate_matches_exhaustive_field_check() {
    let generator = map(&[0b100, 0b101, 0b010]);
    let action = PackedBinaryAction::new(3, vec![generator.clone()]).unwrap();
    let fast = certify_binary_extension_field(&action, generator.clone(), 3).unwrap();
    let exhaustive =
        certify_binary_extension_field_exhaustive(&action, generator.clone(), 3).unwrap();
    assert_eq!(fast.degree(), exhaustive.degree());
    assert_eq!(fast.generator(), exhaustive.generator());

    let product_generator = map(&[0b010, 0b011, 0b100]);
    let product_action = PackedBinaryAction::new(3, vec![product_generator.clone()]).unwrap();
    assert_eq!(
        certify_binary_extension_field(&product_action, product_generator.clone(), 3).unwrap_err(),
        BinaryCommutantError::NotExtensionField
    );
    assert_eq!(
        certify_binary_extension_field_exhaustive(&product_action, product_generator, 3)
            .unwrap_err(),
        BinaryCommutantError::NotExtensionField
    );
}

#[test]
fn irreducibility_theorem_matches_exhaustive_through_degree_eight() {
    for degree in 2..=8 {
        let action = PackedBinaryAction::new(degree, Vec::new()).unwrap();
        for tail in (1_u64..1_u64 << degree).step_by(2) {
            let generator = multiplication_by_x(degree, (1_u64 << degree) | tail);
            let theorem =
                certify_binary_extension_field(&action, generator.clone(), degree).is_ok();
            let exhaustive =
                certify_binary_extension_field_exhaustive(&action, generator, degree).is_ok();
            assert_eq!(theorem, exhaustive, "degree={degree}, tail={tail:#x}");
        }
    }
}

#[test]
fn quotient_action_retains_modulo_subspace_mixing() {
    let subspace = Matrix::new::<2>(1, 3, [1, 1, 1]).unwrap();
    let superspace = Matrix::new::<2>(3, 3, [1, 0, 0, 0, 1, 0, 0, 0, 1]).unwrap();
    let permutations = vec![vec![1_u16, 2, 0].into_boxed_slice()];
    let action = compile_binary_quotient_action(&subspace, &superspace, &permutations).unwrap();
    verify_binary_quotient_action(&subspace, &superspace, &permutations, &action).unwrap();
    assert_eq!(action.dimension(), 2);
    let generator = &action.generators()[0];
    assert_eq!(
        generator
            .compose(generator)
            .unwrap()
            .compose(generator)
            .unwrap(),
        PackedBinaryLinearMap::identity(2).unwrap()
    );
    let field = certify_binary_extension_field(&action, generator.clone(), 2).unwrap();
    verify_binary_extension_field(&action, &field).unwrap();
}

#[test]
fn quotient_action_rejects_nonnested_and_noninvariant_inputs() {
    let left = Matrix::new::<2>(1, 3, [1, 0, 0]).unwrap();
    let right = Matrix::new::<2>(1, 3, [0, 1, 0]).unwrap();
    assert_eq!(
        compile_binary_quotient_action(&left, &right, &[]).unwrap_err(),
        BinaryCommutantError::QuotientShape
    );

    let full = Matrix::new::<2>(3, 3, [1, 0, 0, 0, 1, 0, 0, 0, 1]).unwrap();
    let swap = vec![vec![1_u16, 0, 2].into_boxed_slice()];
    assert_eq!(
        compile_binary_quotient_action(&left, &full, &swap).unwrap_err(),
        BinaryCommutantError::NotInvariant
    );
}

#[test]
fn css_logical_action_is_computed_modulo_checks() {
    let physical = Matrix::new::<2>(1, 3, [1, 1, 1]).unwrap();
    let logical = Matrix::new::<2>(2, 3, [1, 0, 0, 0, 1, 0]).unwrap();
    let permutations = vec![vec![1_u16, 2, 0].into_boxed_slice()];
    let action = compile_binary_css_logical_action(&physical, &logical, &permutations).unwrap();
    verify_binary_css_logical_action(&physical, &logical, &permutations, &action).unwrap();
    assert_eq!(action.dimension(), 2);
    let generator = &action.generators()[0];
    let field = certify_binary_extension_field(&action, generator.clone(), 2).unwrap();
    assert_eq!(field.scalar_dimension(), 1);
}

#[test]
fn commutant_workspace_is_rejected_before_large_allocation() {
    let identity = PackedBinaryLinearMap::identity(63).unwrap();
    let action = PackedBinaryAction::new(63, vec![identity; 100]).unwrap();
    assert!(binary_commutant_workspace_upper_bound(&action).unwrap() > 128 * 1024 * 1024);
    assert_eq!(
        compile_binary_commutant(&action).unwrap_err(),
        BinaryCommutantError::ResourceLimit
    );
}

#[test]
#[ignore = "retained instruction-count probe for prepared extension-field search"]
fn prepared_extension_field_probe() {
    let iterations: usize = std::env::var("ERGODIS_REDUCER_ITERATIONS")
        .unwrap()
        .parse()
        .unwrap();
    let dimension = 24;
    let mut generator = vec![0; dimension];
    for block in 0..8 {
        for (row, bits) in [0b100, 0b101, 0b010].into_iter().enumerate() {
            generator[3 * block + row] = bits << (3 * block);
        }
    }
    let mut workspace = ExtensionFieldSearchWorkspace::new(dimension, dimension).unwrap();
    workspace.set_generator(&generator);
    for degree in 2..=dimension {
        workspace.build_power(&generator, degree);
    }
    let mut accepted = 0;
    for _ in 0..iterations {
        for degree in [2, 3, 4, 6, 8, 12, 24] {
            accepted += usize::from(
                std::hint::black_box(&mut workspace).has_irreducible_minimal_polynomial(degree),
            );
        }
    }
    assert_eq!(accepted, iterations);
}
