use super::*;
use crate::ternary_orbit_syndrome_meet_in_middle;
use proptest::prelude::*;

fn option(label: u32, residue: &[u8], total: i32) -> OrbitOption {
    OrbitOption {
        label,
        residue: residue.into(),
        totals: vec![total].into_boxed_slice(),
    }
}

fn gcd(mut left: i128, mut right: i128) -> i128 {
    left = left.abs();
    right = right.abs();
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}

fn determinant_three(matrix: &[Vec<i128>]) -> i128 {
    matrix[0][0] * (matrix[1][1] * matrix[2][2] - matrix[1][2] * matrix[2][1])
        - matrix[0][1] * (matrix[1][0] * matrix[2][2] - matrix[1][2] * matrix[2][0])
        + matrix[0][2] * (matrix[1][0] * matrix[2][1] - matrix[1][1] * matrix[2][0])
}

#[test]
fn compresses_redundant_coordinates_and_preserves_witness() {
    let families = vec![
        vec![option(10, &[1, 2, 0, 1], 0), option(11, &[2, 1, 0, 2], 1)],
        vec![option(20, &[0, 1, 1, 2], 0), option(21, &[1, 0, 1, 0], 1)],
    ];
    let TernaryAffineCompilation::Feasible(compiled) =
        compile_ternary_affine_constraints(&families, &[2, 2, 1, 1], &[1]).unwrap()
    else {
        panic!("target should lie in the affine option span");
    };
    assert_eq!(compiled.original_width, 4);
    assert_eq!(compiled.compressed_width, 1);
    let result = ternary_orbit_syndrome_meet_in_middle(
        &compiled.option_families,
        &compiled.target_residue,
        &compiled.target_totals,
    )
    .unwrap();
    assert_eq!(result.choices.as_deref(), Some(&[10, 21][..]));
}

#[test]
fn returns_checkable_annihilator_for_excluded_target() {
    let families = vec![vec![option(1, &[0, 0, 0], 0), option(2, &[1, 2, 0], 0)]];
    let TernaryAffineCompilation::Infeasible(obstruction) =
        compile_ternary_affine_constraints(&families, &[0, 0, 1], &[0]).unwrap()
    else {
        panic!("target should be outside the affine option span");
    };
    for option in &families[0] {
        let delta = difference(&option.residue, &families[0][0].residue);
        assert_eq!(pairing(&obstruction.annihilator, &delta), 0);
    }
    assert_eq!(
        pairing(&obstruction.annihilator, &obstruction.target_difference),
        obstruction.nonzero_pairing
    );
    assert_ne!(obstruction.nonzero_pairing, 0);
}

#[test]
fn drops_a_forced_zero_rank_syndrome() {
    let families = vec![vec![option(1, &[2, 1], 3)], vec![option(2, &[1, 2], 4)]];
    let TernaryAffineCompilation::Feasible(compiled) =
        compile_ternary_affine_constraints(&families, &[0, 0], &[7]).unwrap()
    else {
        panic!("forced target should be feasible");
    };
    assert_eq!(compiled.compressed_width, 0);
    assert!(compiled.target_residue.is_empty());
    assert!(compiled
        .option_families
        .iter()
        .flatten()
        .all(|option| option.residue.is_empty()));
}

#[test]
fn binary_orbit_families_have_rank_at_most_the_family_count() {
    const WIDTH: usize = 102;
    const FAMILIES: usize = 32;
    let families: Vec<_> = (0..FAMILIES)
        .map(|family| {
            let mut residue = vec![0; WIDTH];
            for (coordinate, value) in residue.iter_mut().enumerate() {
                *value = ((family * 17 + coordinate * 11 + coordinate / 7) % 3) as u8;
            }
            vec![
                option((2 * family) as u32, &[0; WIDTH], 0),
                option((2 * family + 1) as u32, &residue, 1),
            ]
        })
        .collect();
    let target = vec![0u8; WIDTH];
    let TernaryAffineCompilation::Feasible(compiled) =
        compile_ternary_affine_constraints(&families, &target, &[0]).unwrap()
    else {
        panic!("the all-baseline target must be feasible");
    };
    assert!(compiled.compressed_width <= FAMILIES as u32);
    assert!(compiled.compressed_width.div_ceil(21) <= 2);
}

#[test]
fn smith_compilation_preserves_coupled_integer_lattice() {
    let families = vec![
        vec![
            OrbitOption {
                label: 10,
                residue: Box::new([]),
                totals: vec![0, 0].into_boxed_slice(),
            },
            OrbitOption {
                label: 11,
                residue: Box::new([]),
                totals: vec![2, 4].into_boxed_slice(),
            },
        ],
        vec![
            OrbitOption {
                label: 20,
                residue: Box::new([]),
                totals: vec![0, 0].into_boxed_slice(),
            },
            OrbitOption {
                label: 21,
                residue: Box::new([]),
                totals: vec![6, 10].into_boxed_slice(),
            },
        ],
    ];
    let IntegerAffineCompilation::Feasible(compiled) =
        compile_integer_affine_constraints(&families, &[], &[8, 14]).unwrap()
    else {
        panic!("sum of the two nonbaseline differences must be feasible");
    };
    assert_eq!(compiled.smith_diagonal.as_ref(), &[2, 2]);
    let result = ternary_orbit_syndrome_meet_in_middle(
        &compiled.option_families,
        &compiled.target_residue,
        &compiled.target_totals,
    )
    .unwrap();
    assert_eq!(result.choices.as_deref(), Some(&[11, 21][..]));

    let IntegerAffineCompilation::Infeasible(obstruction) =
        compile_integer_affine_constraints(&families, &[], &[1, 2]).unwrap()
    else {
        panic!("odd first coordinate must violate the lattice congruence");
    };
    assert!(obstruction.modulus > 1);
    assert_ne!(obstruction.pairing, 0);
}

#[test]
fn smith_compilation_certifies_a_rational_span_obstruction() {
    let families = vec![vec![
        OrbitOption {
            label: 1,
            residue: Box::new([]),
            totals: vec![0, 0].into_boxed_slice(),
        },
        OrbitOption {
            label: 2,
            residue: Box::new([]),
            totals: vec![1, 2].into_boxed_slice(),
        },
    ]];
    let IntegerAffineCompilation::Infeasible(obstruction) =
        compile_integer_affine_constraints(&families, &[], &[0, 1]).unwrap()
    else {
        panic!("target lies outside the rational option-difference span");
    };
    assert_eq!(obstruction.modulus, 0);
    assert_ne!(obstruction.pairing, 0);
}

proptest! {
    #[test]
    fn smith_transform_replays_random_three_by_three_matrices(
        entries in prop::collection::vec(-5i16..=5, 9)
    ) {
        let original: Vec<Vec<i128>> = entries
            .chunks_exact(3)
            .map(|row| row.iter().map(|&value| i128::from(value)).collect())
            .collect();
        let (diagonal, transform) = smith_left_transform(original.clone()).unwrap();
        for column in 0..3 {
            let source: Vec<_> = original.iter().map(|row| row[column]).collect();
            let transformed = transform_integer_vector(&transform, &source).unwrap();
            for (index, &divisor) in diagonal.iter().enumerate() {
                prop_assert_eq!(transformed[index] % divisor, 0);
            }
            prop_assert!(transformed[diagonal.len()..].iter().all(|&value| value == 0));
        }
        prop_assert_eq!(determinant_three(&transform).abs(), 1);
        let determinant = determinant_three(&original);
        if determinant != 0 {
            prop_assert_eq!(diagonal.len(), 3);
            prop_assert_eq!(diagonal.iter().product::<i128>(), determinant.abs());
        }
    }

    #[test]
    fn smith_diagonal_matches_rectangular_determinantal_divisors(
        entries in prop::collection::vec(-7i16..=7, 6)
    ) {
        let matrix = vec![
            entries[0..3].iter().map(|&value| i128::from(value)).collect(),
            entries[3..6].iter().map(|&value| i128::from(value)).collect(),
        ];
        let (diagonal, transform) = smith_left_transform(matrix.clone()).unwrap();
        let minors = [
            matrix[0][0] * matrix[1][1] - matrix[0][1] * matrix[1][0],
            matrix[0][0] * matrix[1][2] - matrix[0][2] * matrix[1][0],
            matrix[0][1] * matrix[1][2] - matrix[0][2] * matrix[1][1],
        ];
        let maximal_divisor = minors.into_iter().fold(0, gcd);
        let expected_rank = if maximal_divisor != 0 {
            2
        } else if matrix.iter().flatten().any(|&value| value != 0) {
            1
        } else {
            0
        };
        prop_assert_eq!(diagonal.len(), expected_rank);
        let expected_divisor = if expected_rank == 2 {
            maximal_divisor
        } else if expected_rank == 1 {
            matrix.iter().flatten().copied().fold(0, gcd)
        } else {
            1
        };
        prop_assert_eq!(diagonal.iter().product::<i128>(), expected_divisor);
        let transform_determinant =
            transform[0][0] * transform[1][1] - transform[0][1] * transform[1][0];
        prop_assert_eq!(transform_determinant.abs(), 1);
    }
}
