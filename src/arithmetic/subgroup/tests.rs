use super::*;

fn brute<const DIM: usize>(generators: &[[u16; DIM]], target: [u16; DIM], modulus: u16) -> bool {
    let mut coefficients = [0_u16; 4];
    loop {
        let mut value = [0_u16; DIM];
        for (column, generator) in generators.iter().enumerate() {
            for row in 0..DIM {
                value[row] = ((u32::from(value[row])
                    + u32::from(coefficients[column]) * u32::from(generator[row]))
                    % u32::from(modulus)) as u16;
            }
        }
        if value == target {
            return true;
        }
        let mut column = 0;
        while column < generators.len() {
            coefficients[column] += 1;
            if coefficients[column] != modulus {
                break;
            }
            coefficients[column] = 0;
            column += 1;
        }
        if column == generators.len() {
            return false;
        }
    }
}

/// Exhaustive parity against brute force at the eight-coordinate width.
#[test]
fn exhaustive_small_systems_match_brute_force() {
    for encoded in 0_u16..256 {
        let generators = [
            [encoded & 3, (encoded >> 2) & 3, 0, 0, 0, 0, 0, 0],
            [(encoded >> 4) & 3, (encoded >> 6) & 3, 0, 0, 0, 0, 0, 0],
        ];
        for target in 0_u16..16 {
            let target = [target & 3, (target >> 2) & 3, 0, 0, 0, 0, 0, 0];
            assert_eq!(
                subgroup_membership_z2k(&generators, target, 2)
                    .unwrap()
                    .contains,
                brute(&generators, target, 4)
            );
        }
    }
}

#[test]
fn other_coordinate_counts_match_brute_force() {
    for encoded in 0_u16..256 {
        let two = [
            [encoded & 3, (encoded >> 2) & 3],
            [(encoded >> 4) & 3, (encoded >> 6) & 3],
        ];
        for target in 0_u16..16 {
            let target = [target & 3, (target >> 2) & 3];
            assert_eq!(
                subgroup_membership_z2k(&two, target, 2).unwrap().contains,
                brute(&two, target, 4)
            );
        }
        let five = [
            [encoded & 3, (encoded >> 2) & 3, 0, 2, 0],
            [(encoded >> 4) & 3, (encoded >> 6) & 3, 2, 0, 0],
        ];
        for target in 0_u16..16 {
            let target = [target & 3, (target >> 2) & 3, 0, 0, 0];
            assert_eq!(
                subgroup_membership_z2k(&five, target, 2).unwrap().contains,
                brute(&five, target, 4)
            );
        }
    }
}

#[test]
fn a_widened_system_agrees_with_the_eight_coordinate_kernel() {
    let generators_eight = [
        [1_u16, 2, 4, 8, 3, 6, 12, 0],
        [2, 1, 5, 9, 7, 4, 8, 2],
        [0, 4, 2, 6, 10, 12, 14, 8],
    ];
    let generators_twelve: [[u16; 12]; 3] = std::array::from_fn(|index| {
        std::array::from_fn(|coordinate| {
            generators_eight[index]
                .get(coordinate)
                .copied()
                .unwrap_or(0)
        })
    });
    for seed in 0_u16..256 {
        let target_eight: [u16; 8] = std::array::from_fn(|coordinate| {
            (seed.wrapping_mul(2 * coordinate as u16 + 1) + coordinate as u16) & 15
        });
        let target_twelve: [u16; 12] =
            std::array::from_fn(|coordinate| target_eight.get(coordinate).copied().unwrap_or(0));
        assert_eq!(
            subgroup_membership_z2k(&generators_eight, target_eight, 4)
                .unwrap()
                .contains,
            subgroup_membership_z2k(&generators_twelve, target_twelve, 4)
                .unwrap()
                .contains
        );
    }
}

/// Ported from the private kernel's zero-allocation test.
#[test]
fn kernel_allocates_nothing() {
    let generators = [[1, 2, 4, 8, 3, 6, 12, 0]; 32];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for target in 0_u16..256 {
            std::hint::black_box(
                subgroup_membership_z2k(&generators, [target & 15, 0, 0, 0, 0, 0, 0, 0], 4)
                    .unwrap(),
            );
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

/// Ported from the private kernel's row-transform replay test.
#[test]
fn reported_row_transform_reproduces_target_and_residue() {
    let generators = [
        [1_u16, 2, 4, 8, 3, 6, 12, 0],
        [2, 1, 5, 9, 7, 4, 8, 2],
        [0, 4, 2, 6, 10, 12, 14, 8],
    ];
    for seed in 0_u16..256 {
        let target = std::array::from_fn(|coordinate| {
            (seed.wrapping_mul(2 * coordinate as u16 + 1) + coordinate as u16) & 15
        });
        let reduced = subgroup_membership_z2k(&generators, target, 4).unwrap();
        let replayed: [u16; 8] = std::array::from_fn(|row| {
            reduced.row_transform[row]
                .iter()
                .zip(target)
                .fold(0_u16, |sum, (&coefficient, value)| {
                    (sum + coefficient * value) & 15
                })
        });
        assert_eq!(replayed, reduced.transformed_target);
        assert_eq!(reduced.quotient_residue() == [0; 8], reduced.contains);
    }
}

#[test]
fn malformed_inputs_fail_closed() {
    assert_eq!(
        subgroup_membership_z2k(&[[0_u16; 8]], [0; 8], 0),
        Err(SubgroupError::InvalidExponent)
    );
    assert_eq!(
        subgroup_membership_z2k(&[[0_u16; 0]], [], 4),
        Err(SubgroupError::InvalidDimension)
    );
    assert_eq!(
        subgroup_membership_z2k(&[[16_u16; 8]], [0; 8], 4),
        Err(SubgroupError::CoordinateOutOfRange)
    );
    assert_eq!(
        subgroup_membership_z2k(&[[0_u16; 8]; 65], [0; 8], 4),
        Err(SubgroupError::TooManyGenerators)
    );
}
