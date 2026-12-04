use super::*;

#[test]
fn generic_projective_index_round_trips_and_quotients_scalars() {
    let field = SmallField::new(3, 2).unwrap();
    let indexer = ProjectiveIndex::new(&field, 2).unwrap();
    assert_eq!(indexer.point_count(), 9 * 9 + 9 + 1);
    let mut point = [0u8; 3];
    for index in 0..indexer.point_count() {
        indexer.point(index, &mut point).unwrap();
        assert_eq!(indexer.index(&point).unwrap(), index);
        for scalar in 1..field.order() as u8 {
            let scaled = point.map(|coordinate| field.mul(coordinate, scalar));
            assert_eq!(indexer.index(&scaled).unwrap(), index);
        }
    }
    assert_eq!(
        indexer.index(&[0, 0, 0]),
        Err(ProjectiveError::InvalidPoint)
    );
}

#[test]
fn generic_projective_index_handles_higher_dimension() {
    let field = SmallField::new(2, 4).unwrap();
    let indexer = ProjectiveIndex::new(&field, 3).unwrap();
    assert_eq!(indexer.point_count(), 16u64.pow(3) + 16u64.pow(2) + 16 + 1);
    let last = indexer.point_owned(indexer.point_count() - 1).unwrap();
    assert_eq!(&*last, &[0, 0, 0, 1]);
}

#[test]
fn generic_projective_index_accepts_the_largest_representable_binary_space() {
    let field = SmallField::new(2, 8).unwrap();
    let indexer = ProjectiveIndex::new(&field, 7).unwrap();
    assert_eq!(indexer.point_count(), u64::MAX / 255);
    let mut last = [0_u8; 8];
    indexer.point(indexer.point_count() - 1, &mut last).unwrap();
    assert_eq!(last, [0, 0, 0, 0, 0, 0, 0, 1]);
    assert_eq!(indexer.index(&last).unwrap(), indexer.point_count() - 1);
    assert!(matches!(
        ProjectiveIndex::new(&field, 8),
        Err(ProjectiveError::DimensionOverflow)
    ));
}

fn binary_index_agrees<const H: u8>(limit: u64) {
    let field = SmallField::new(2, H).unwrap();
    let generic = ProjectiveIndex::new(&field, 4).unwrap();
    let binary = BinaryProjectiveIndex::<H>::new(&field, 4).unwrap();
    let binary_field = field.binary_extension::<H>().unwrap();
    assert_eq!(generic.point_count(), binary.point_count());
    let mut generic_point = [0_u8; 5];
    let mut binary_point = [0_u8; 5];
    let mut typed_point = [binary_field.zero(); 5];
    for index in 0..generic.point_count().min(limit) {
        generic.point(index, &mut generic_point).unwrap();
        binary.point(index, &mut binary_point).unwrap();
        binary.point_elements(index, &mut typed_point).unwrap();
        assert_eq!(generic_point, binary_point);
        assert_eq!(binary.index(&binary_point).unwrap(), index);
        assert_eq!(binary.index_elements(&typed_point).unwrap(), index);
        for position in 0..typed_point.len() {
            assert_eq!(typed_point[position].value(), binary_point[position]);
        }
    }
}

#[test]
fn binary_projective_index_matches_generic_rank_and_unrank() {
    binary_index_agrees::<3>(u64::MAX);
    binary_index_agrees::<4>(10_000);
    binary_index_agrees::<5>(10_000);
    binary_index_agrees::<6>(10_000);
    binary_index_agrees::<7>(10_000);
    binary_index_agrees::<8>(10_000);

    let field = SmallField::new(2, 6).unwrap();
    assert!(matches!(
        BinaryProjectiveIndex::<4>::new(&field, 4),
        Err(ProjectiveError::UnsupportedOrder)
    ));
    let binary = BinaryProjectiveIndex::<6>::new(&field, 4).unwrap();
    assert_eq!(
        binary.index(&[1, 0, 64, 0, 0]),
        Err(ProjectiveError::InvalidPoint)
    );
}

#[test]
fn binary_projective_hot_rank_and_unrank_allocate_nothing() {
    let field = SmallField::new(2, 6).unwrap();
    let binary = BinaryProjectiveIndex::<6>::new(&field, 4).unwrap();
    let binary_field = field.binary_extension::<6>().unwrap();
    let mut point = [0_u8; 5];
    let mut typed_point = [binary_field.zero(); 5];
    let (checksum, events) = ergodis_test_alloc::measure_allocations(|| {
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        let mut checksum = 0_u64;
        for index in 0..10_000 {
            binary.point(index, &mut point).unwrap();
            checksum ^= binary.index(&point).unwrap();
            binary.point_elements(index, &mut typed_point).unwrap();
            checksum ^= binary.index_elements(&typed_point).unwrap();
        }
        checksum
    });
    assert_eq!(checksum, 0);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

fn three_projective_generator_bytes() -> Box<[u8]> {
    [
        // Identity.
        1, 0, 0, 0, 1, 0, 0, 0, 1, // Swap the first two coordinates.
        0, 1, 0, 1, 0, 0, 0, 0, 1, // Shear the first coordinate by the second.
        1, 1, 0, 0, 1, 0, 0, 0, 1,
    ]
    .into()
}

fn three_projective_generators(field: &SmallField) -> [Matrix; 3] {
    let bytes = three_projective_generator_bytes();
    std::array::from_fn(|generator| {
        Matrix::new_with_field(
            field,
            3,
            3,
            bytes[generator * 9..(generator + 1) * 9].to_vec(),
        )
        .unwrap()
    })
}

fn three_weighted_projective_generators(field: &SmallField) -> [Matrix; 3] {
    let bytes = [
        // Weighted diagonal.
        1, 0, 0, 0, 2, 0, 0, 0, 3, // Weighted upper shear.
        1, 2, 0, 0, 1, 0, 0, 0, 1, // Weighted reversal.
        0, 0, 2, 0, 3, 0, 4, 0, 0,
    ];
    std::array::from_fn(|generator| {
        Matrix::new_with_field(
            field,
            3,
            3,
            bytes[generator * 9..(generator + 1) * 9].to_vec(),
        )
        .unwrap()
    })
}

#[test]
fn projective_action_pack_matches_independent_matrix_application() {
    let field = SmallField::new(2, 3).unwrap();
    let pack = ProjectiveLinearActionPack::<3>::new(&field, 2, three_projective_generators(&field))
        .unwrap();
    let index = ProjectiveIndex::new(&field, 2).unwrap();
    let matrices = three_projective_generator_bytes();
    let mut point = [0_u8; 3];
    let mut image = [0_u8; 3];
    let mut workspace = pack.workspace();
    let mut runner = pack.runner(&mut workspace).unwrap();
    for point_index in 0..pack.point_count() {
        index.point(point_index, &mut point).unwrap();
        let actual = runner.successors(point_index).unwrap();
        for generator in 0..3 {
            let matrix = &matrices[generator * 9..(generator + 1) * 9];
            for row in 0..3 {
                image[row] = (0..3).fold(0_u8, |sum, column| {
                    field.add(sum, field.mul(matrix[row * 3 + column], point[column]))
                });
            }
            assert_eq!(actual[generator], index.index(&image).unwrap());
        }
    }

    let malformed = Matrix::new_with_field(&field, 2, 2, vec![1, 0, 0, 1]).unwrap();
    assert!(matches!(
        ProjectiveLinearActionPack::<1>::new(&field, 2, [malformed]),
        Err(ProjectiveError::InvalidLinearAction)
    ));
    let singular = Matrix::new_with_field(&field, 3, 3, vec![0_u8; 9]).unwrap();
    assert!(matches!(
        ProjectiveLinearActionPack::<1>::new(&field, 2, [singular]),
        Err(ProjectiveError::InvalidLinearAction)
    ));
    let other_modulus = if field.modulus() == [1, 0, 1, 1] {
        [1, 1, 0, 1]
    } else {
        [1, 0, 1, 1]
    };
    let other = SmallField::from_modulus(2, &other_modulus).unwrap();
    let wrong_field = three_projective_generators(&other)
        .into_iter()
        .next()
        .unwrap();
    assert!(matches!(
        ProjectiveLinearActionPack::<1>::new(&field, 2, [wrong_field]),
        Err(ProjectiveError::InvalidLinearAction)
    ));
}

#[test]
fn projective_action_runner_allocates_nothing() {
    let field = SmallField::new(2, 3).unwrap();
    let pack = ProjectiveLinearActionPack::<3>::new(&field, 2, three_projective_generators(&field))
        .unwrap();
    let mut workspace = pack.workspace();
    let mut runner = pack.runner(&mut workspace).unwrap();
    let (checksum, events) = ergodis_test_alloc::measure_allocations(|| {
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        let mut checksum = 0_u64;
        for round in 0..10_000_u64 {
            let successors = runner.successors(round % pack.point_count()).unwrap();
            checksum ^= successors.into_iter().fold(0, u64::wrapping_add);
        }
        checksum
    });
    assert_ne!(checksum, 0);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn binary_projective_action_pack_matches_generic_and_fails_closed() {
    let field = SmallField::new(2, 3).unwrap();
    let generic =
        ProjectiveLinearActionPack::<3>::new(&field, 2, three_projective_generators(&field))
            .unwrap();
    let binary = BinaryProjectiveLinearActionPack::<3, 3>::new(
        &field,
        2,
        three_projective_generators(&field),
    )
    .unwrap();
    assert_eq!(generic.point_count(), binary.point_count());
    let mut generic_workspace = generic.workspace();
    let mut binary_workspace = binary.workspace();
    let point_count = binary.point_count();
    let mut generic_runner = generic.runner(&mut generic_workspace).unwrap();
    let mut binary_runner = binary.runner(&mut binary_workspace).unwrap();
    for point in 0..generic.point_count() {
        assert_eq!(
            generic_runner.successors(point).unwrap(),
            binary_runner.successors(point).unwrap()
        );
    }
    assert_eq!(
        binary_runner.successors(point_count),
        Err(ProjectiveError::PointOutOfRange)
    );

    let wrong_degree = BinaryProjectiveLinearActionPack::<4, 3>::new(
        &field,
        2,
        three_projective_generators(&field),
    );
    assert!(matches!(
        wrong_degree,
        Err(ProjectiveError::UnsupportedOrder)
    ));
    let singular = Matrix::new_with_field(&field, 3, 3, vec![0_u8; 9]).unwrap();
    assert!(matches!(
        BinaryProjectiveLinearActionPack::<3, 1>::new(&field, 2, [singular]),
        Err(ProjectiveError::InvalidLinearAction)
    ));
}

#[test]
fn binary_projective_action_runner_allocates_nothing() {
    let field = SmallField::new(2, 3).unwrap();
    let pack = BinaryProjectiveLinearActionPack::<3, 3>::new(
        &field,
        2,
        three_projective_generators(&field),
    )
    .unwrap();
    let mut workspace = pack.workspace();
    let mut runner = pack.runner(&mut workspace).unwrap();
    let (checksum, events) = ergodis_test_alloc::measure_allocations(|| {
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        let mut checksum = 0_u64;
        for round in 0..10_000_u64 {
            let successors = runner.successors(round % pack.point_count()).unwrap();
            checksum ^= successors.into_iter().fold(0, u64::wrapping_add);
        }
        checksum
    });
    assert_ne!(checksum, 0);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn sparse_binary_projective_action_matches_dense_binary_pack() {
    let field = SmallField::new(2, 3).unwrap();
    let dense = BinaryProjectiveLinearActionPack::<3, 3>::new(
        &field,
        2,
        three_projective_generators(&field),
    )
    .unwrap();
    let sparse = BinarySparseProjectiveLinearActionPack::<3, 3>::new(
        &field,
        2,
        three_projective_generators(&field),
    )
    .unwrap();
    let lane = BinaryLaneProjectiveLinearActionPack::<3, 3, 3>::new(
        &field,
        2,
        three_projective_generators(&field),
    )
    .unwrap();
    assert_eq!(dense.point_count(), sparse.point_count());
    assert_eq!(dense.point_count(), lane.point_count());
    let mut dense_workspace = dense.workspace();
    let mut sparse_workspace = sparse.workspace();
    let mut lane_workspace = lane.workspace();
    {
        let mut dense_runner = dense.runner(&mut dense_workspace).unwrap();
        let mut sparse_runner = sparse.runner(&mut sparse_workspace).unwrap();
        let mut lane_runner = lane.runner(&mut lane_workspace).unwrap();
        for point in 0..dense.point_count() {
            let dense_successors = dense_runner.successors(point).unwrap();
            assert_eq!(dense_successors, sparse_runner.successors(point).unwrap());
            assert_eq!(dense_successors, lane_runner.successors(point).unwrap());
        }
        assert_eq!(
            sparse_runner.successors(sparse.point_count()),
            Err(ProjectiveError::PointOutOfRange)
        );
        assert_eq!(
            lane_runner.successors(lane.point_count()),
            Err(ProjectiveError::PointOutOfRange)
        );
    }

    let singular =
        std::array::from_fn(|_| Matrix::new_with_field(&field, 3, 3, vec![0; 9]).unwrap());
    assert!(matches!(
        BinarySparseProjectiveLinearActionPack::<3, 3>::new(&field, 2, singular),
        Err(ProjectiveError::InvalidLinearAction)
    ));
    let singular =
        std::array::from_fn(|_| Matrix::new_with_field(&field, 3, 3, vec![0; 9]).unwrap());
    assert!(matches!(
        BinaryLaneProjectiveLinearActionPack::<3, 3, 3>::new(&field, 2, singular),
        Err(ProjectiveError::InvalidLinearAction)
    ));

    let smaller = BinarySparseProjectiveLinearActionPack::<3, 3>::new(
        &field,
        1,
        std::array::from_fn(|_| Matrix::new_with_field(&field, 2, 2, vec![1, 0, 0, 1]).unwrap()),
    )
    .unwrap();
    let mut wrong_workspace = smaller.workspace();
    assert!(matches!(
        sparse.runner(&mut wrong_workspace),
        Err(ProjectiveError::InvalidLinearAction)
    ));
    assert!(matches!(
        BinaryLaneProjectiveLinearActionPack::<3, 2, 3>::new(
            &field,
            1,
            three_projective_generators(&field)
        ),
        Err(ProjectiveError::InvalidLinearAction)
    ));
}

#[test]
fn sparse_binary_projective_action_runner_allocates_nothing() {
    let field = SmallField::new(2, 3).unwrap();
    let pack = BinarySparseProjectiveLinearActionPack::<3, 3>::new(
        &field,
        2,
        three_projective_generators(&field),
    )
    .unwrap();
    let mut workspace = pack.workspace();
    let mut runner = pack.runner(&mut workspace).unwrap();
    let (checksum, events) = ergodis_test_alloc::measure_allocations(|| {
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        let mut checksum = 0_u64;
        for round in 0..10_000_u64 {
            let successors = runner.successors(round % pack.point_count()).unwrap();
            checksum ^= successors.into_iter().fold(0, u64::wrapping_add);
        }
        checksum
    });
    assert_ne!(checksum, 0);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());

    let lane = BinaryLaneProjectiveLinearActionPack::<3, 3, 3>::new(
        &field,
        2,
        three_projective_generators(&field),
    )
    .unwrap();
    let mut workspace = lane.workspace();
    let mut runner = lane.runner(&mut workspace).unwrap();
    let (checksum, events) = ergodis_test_alloc::measure_allocations(|| {
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        let mut checksum = 0_u64;
        for round in 0..10_000_u64 {
            let successors = runner.successors(round % lane.point_count()).unwrap();
            checksum ^= successors.into_iter().fold(0, u64::wrapping_add);
        }
        checksum
    });
    assert_ne!(checksum, 0);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn lane_binary_projective_action_matches_weighted_sparse_pack() {
    let field = SmallField::new(2, 3).unwrap();
    let sparse = BinarySparseProjectiveLinearActionPack::<3, 3>::new(
        &field,
        2,
        three_weighted_projective_generators(&field),
    )
    .unwrap();
    let lane = BinaryLaneProjectiveLinearActionPack::<3, 3, 3>::new(
        &field,
        2,
        three_weighted_projective_generators(&field),
    )
    .unwrap();
    let mut sparse_workspace = sparse.workspace();
    let mut lane_workspace = lane.workspace();
    let mut sparse_runner = sparse.runner(&mut sparse_workspace).unwrap();
    let mut lane_runner = lane.runner(&mut lane_workspace).unwrap();
    for point in 0..sparse.point_count() {
        assert_eq!(
            sparse_runner.successors(point).unwrap(),
            lane_runner.successors(point).unwrap()
        );
    }
    assert!(matches!(
        BinaryLaneProjectiveLinearActionPack::<3, 9, 3>::new(
            &field,
            8,
            three_weighted_projective_generators(&field)
        ),
        Err(ProjectiveError::InvalidLinearAction)
    ));
}

#[test]
fn lane_binary_unit_reversal_uses_exact_byte_permutation() {
    let field = SmallField::new(2, 3).unwrap();
    let reversal = Matrix::new_with_field(&field, 3, 3, vec![0, 0, 1, 0, 1, 0, 1, 0, 0]).unwrap();
    let generic = ProjectiveLinearActionPack::<1>::new(&field, 2, [reversal.clone()]).unwrap();
    let lane = BinaryLaneProjectiveLinearActionPack::<3, 3, 1>::new(&field, 2, [reversal]).unwrap();
    assert_eq!(lane.actions[0].unit_start, BINARY_LANE_UNIT_REVERSAL);

    let mut generic_workspace = generic.workspace();
    let mut generic_runner = generic.runner(&mut generic_workspace).unwrap();
    let mut lane_workspace = lane.workspace();
    let mut lane_runner = lane.runner(&mut lane_workspace).unwrap();
    let (checksum, events) = ergodis_test_alloc::measure_allocations(|| {
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        let mut checksum = 0_u64;
        for point in 0..lane.point_count() {
            let expected = generic_runner.successors(point).unwrap();
            let actual = lane_runner.successors(point).unwrap();
            assert_eq!(actual, expected);
            checksum ^= actual[0].rotate_left((point & 63) as u32);
        }
        checksum
    });
    assert_ne!(checksum, 0);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn lane_binary_pascal_action_uses_exact_subset_zeta_transform() {
    let field = SmallField::new(2, 3).unwrap();
    let pascal = Matrix::new_with_field(
        &field,
        5,
        5,
        vec![
            1, 0, 0, 0, 0, // 0
            1, 1, 0, 0, 0, // 1
            1, 0, 1, 0, 0, // 2
            1, 1, 1, 1, 0, // 3
            1, 0, 0, 0, 1, // 4
        ],
    )
    .unwrap();
    let generic = ProjectiveLinearActionPack::<1>::new(&field, 4, [pascal.clone()]).unwrap();
    let lane = BinaryLaneProjectiveLinearActionPack::<3, 5, 1>::new(&field, 4, [pascal]).unwrap();
    assert_eq!(lane.actions[0].unit_start, BINARY_LANE_SUBSET_ZETA);

    let mut generic_workspace = generic.workspace();
    let mut generic_runner = generic.runner(&mut generic_workspace).unwrap();
    let mut lane_workspace = lane.workspace();
    let mut lane_runner = lane.runner(&mut lane_workspace).unwrap();
    let (checksum, events) = ergodis_test_alloc::measure_allocations(|| {
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        let mut checksum = 0_u64;
        for point in 0..lane.point_count() {
            let expected = generic_runner.successors(point).unwrap();
            let actual = lane_runner.successors(point).unwrap();
            assert_eq!(actual, expected);
            checksum ^= actual[0].rotate_left((point & 63) as u32);
        }
        checksum
    });
    assert_ne!(checksum, 0);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn ternary_planes_have_exact_incidence_parameters() {
    for (order, expected_hash) in [
        (9, 11_772_883_917_756_675_483u64),
        (27, 2_893_137_983_085_941_033u64),
    ] {
        let plane = ProjectivePlane::ternary(order).unwrap();
        let point_count = order as usize * order as usize + order as usize + 1;
        assert_eq!(plane.points().len(), point_count);
        assert!(
            (0..point_count).all(|line| plane.incident(line).unwrap().len() == order as usize + 1)
        );
        let first = plane.incident(0).unwrap();
        for line in 1..point_count {
            let second = plane.incident(line).unwrap();
            assert_eq!(
                first
                    .iter()
                    .filter(|point| second.binary_search(point).is_ok())
                    .count(),
                1
            );
        }
        let hash = plane
            .incidence
            .iter()
            .fold(14_695_981_039_346_656_037u64, |hash, &point| {
                (hash ^ u64::from(point)).wrapping_mul(1_099_511_628_211)
            });
        assert_eq!(hash, expected_hash);
    }
}

#[test]
fn unsupported_order_is_rejected() {
    assert_eq!(
        ProjectivePlane::ternary(3).unwrap_err(),
        ProjectiveError::UnsupportedOrder
    );
}
