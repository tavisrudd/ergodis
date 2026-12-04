//! Fixture-driven parity between the promoted arithmetic kernels and verbatim
//! copies of the retained implementations they were promoted from.
//!
//! Each reference below is a transcription of the retained kernel at its
//! original fixed widths. The promoted library entry points must reproduce
//! their outputs exactly over the sweeps here, which is what licenses the
//! generalizations (run-time carrier length, const-generic coordinate count,
//! const-generic sumset width).
//!
//! One deliberate divergence is asserted at the end: the retained sumset
//! saturated its output whenever either operand was full, even when the other
//! operand was empty. The promoted kernel returns the empty sumset there,
//! which is the correct value; every nonempty fixture agrees.

// The references are transcriptions and must stay index-for-index identical to
// the implementations they check, so the idiomatic-iterator lint is off here.
#![allow(clippy::needless_range_loop)]

use ergodis::arithmetic::{
    lift_autocorrelation, lift_autocorrelation_slices, subgroup_membership_z2k, xor_sumset_into,
    FixedBitmap,
};

fn reference_lift<const N: usize>(
    base: &[u16; N],
    lift: &[u8; N],
    shift: usize,
    exponent: u8,
) -> Option<u16> {
    if N == 0 || !(1..=15).contains(&exponent) {
        return None;
    }
    let half_modulus = 1_u16 << exponent;
    let modulus = u32::from(half_modulus) << 1;
    let mut base_correlation = 0_u64;
    let mut cross_parity = 0_u8;
    let shift = shift % N;
    for index in 0..N {
        let other = (index + shift) % N;
        let left = base[index];
        let right = base[other];
        let left_lift = lift[index];
        let right_lift = lift[other];
        if left >= half_modulus || right >= half_modulus || left_lift > 1 || right_lift > 1 {
            return None;
        }
        base_correlation += u64::from(left) * u64::from(right);
        cross_parity ^= ((left as u8 & right_lift) ^ (left_lift & right as u8)) & 1;
    }
    let lifted = base_correlation + u64::from(half_modulus) * u64::from(cross_parity);
    Some((lifted % u64::from(modulus)) as u16)
}

#[test]
fn the_lift_reproduces_the_retained_fixed_array_outputs() {
    for exponent in 1..=6_u8 {
        let radix = 1_u16 << exponent;
        for seed in 0_u16..512 {
            let base: [u16; 12] = std::array::from_fn(|index| {
                seed.wrapping_mul(index as u16 * 7 + 3)
                    .wrapping_add(index as u16)
                    % radix
            });
            let lift: [u8; 12] = std::array::from_fn(|index| ((seed >> index) & 1) as u8);
            for shift in 0..24 {
                let expected = reference_lift(&base, &lift, shift, exponent)
                    .expect("reference lift accepts the fixture");
                assert_eq!(
                    lift_autocorrelation(&base, &lift, shift, exponent).unwrap(),
                    expected
                );
                assert_eq!(
                    lift_autocorrelation_slices(&base, &lift, shift, exponent).unwrap(),
                    expected
                );
            }
        }
    }
}

fn reference_subtract_multiple(left: u16, multiple: u16, right: u16, modulus: u32) -> u16 {
    ((u32::from(left) + modulus - (u32::from(multiple) * u32::from(right)) % modulus) % modulus)
        as u16
}

fn reference_odd_inverse(value: u16, modulus: u16) -> u16 {
    let mut candidate = 1_u16;
    while (u32::from(value) * u32::from(candidate)) % u32::from(modulus) != 1 {
        candidate += 2;
    }
    candidate
}

struct ReferenceMembership {
    contains: bool,
    pivot_count: u8,
    pivot_valuations: [u8; 8],
    transformed_target: [u16; 8],
    row_transform: [[u16; 8]; 8],
}

/// The retained eight-coordinate reduction, transcribed with its original
/// index arithmetic.
fn reference_membership(
    generators: &[[u16; 8]],
    target: [u16; 8],
    exponent: u8,
) -> ReferenceMembership {
    let modulus_u16 = 1_u16 << exponent;
    let modulus = u32::from(modulus_u16);
    let mut matrix = [[0_u16; 64]; 8];
    for (column, generator) in generators.iter().enumerate() {
        for row in 0..8 {
            matrix[row][column] = generator[row];
        }
    }
    let mut transformed_target = target;
    let mut row_transform = [[0_u16; 8]; 8];
    for (row, transform_row) in row_transform.iter_mut().enumerate() {
        transform_row[row] = 1;
    }
    let mut pivot_valuations = [exponent; 8];
    let mut pivot = 0_usize;
    while pivot < 8 && pivot < generators.len() {
        let mut chosen = None;
        let mut chosen_valuation = exponent;
        for row in pivot..8 {
            for column in pivot..generators.len() {
                let value = matrix[row][column];
                if value != 0 {
                    let valuation = value.trailing_zeros() as u8;
                    if chosen.is_none() || valuation < chosen_valuation {
                        chosen = Some((row, column));
                        chosen_valuation = valuation;
                    }
                }
            }
        }
        let Some((chosen_row, chosen_column)) = chosen else {
            break;
        };
        matrix.swap(pivot, chosen_row);
        transformed_target.swap(pivot, chosen_row);
        row_transform.swap(pivot, chosen_row);
        for row in 0..8 {
            matrix[row].swap(pivot, chosen_column);
        }

        let divisor = 1_u16 << chosen_valuation;
        let odd_part = matrix[pivot][pivot] / divisor;
        let inverse = reference_odd_inverse(odd_part, modulus_u16);
        for column in pivot..generators.len() {
            matrix[pivot][column] =
                ((u32::from(matrix[pivot][column]) * u32::from(inverse)) % modulus) as u16;
        }
        transformed_target[pivot] =
            ((u32::from(transformed_target[pivot]) * u32::from(inverse)) % modulus) as u16;
        for coordinate in 0..8 {
            row_transform[pivot][coordinate] = ((u32::from(row_transform[pivot][coordinate])
                * u32::from(inverse))
                % modulus) as u16;
        }

        for row in 0..8 {
            if row == pivot {
                continue;
            }
            let quotient = matrix[row][pivot] / divisor;
            for column in pivot..generators.len() {
                matrix[row][column] = reference_subtract_multiple(
                    matrix[row][column],
                    quotient,
                    matrix[pivot][column],
                    modulus,
                );
            }
            transformed_target[row] = reference_subtract_multiple(
                transformed_target[row],
                quotient,
                transformed_target[pivot],
                modulus,
            );
            for coordinate in 0..8 {
                row_transform[row][coordinate] = reference_subtract_multiple(
                    row_transform[row][coordinate],
                    quotient,
                    row_transform[pivot][coordinate],
                    modulus,
                );
            }
        }
        for column in 0..generators.len() {
            if column == pivot {
                continue;
            }
            let quotient = matrix[pivot][column] / divisor;
            for row in pivot..8 {
                matrix[row][column] = reference_subtract_multiple(
                    matrix[row][column],
                    quotient,
                    matrix[row][pivot],
                    modulus,
                );
            }
        }
        pivot_valuations[pivot] = chosen_valuation;
        pivot += 1;
    }

    let mut contains = true;
    for row in 0..pivot {
        contains &= transformed_target[row] & ((1_u16 << pivot_valuations[row]) - 1) == 0;
    }
    contains &= transformed_target[pivot..].iter().all(|&value| value == 0);
    ReferenceMembership {
        contains,
        pivot_count: pivot as u8,
        pivot_valuations,
        transformed_target,
        row_transform,
    }
}

#[test]
fn subgroup_membership_reproduces_the_retained_eight_coordinate_reduction() {
    for exponent in [2_u8, 3, 4] {
        let radix = 1_u16 << exponent;
        for seed in 0_u16..384 {
            let generator_count = 1 + usize::from(seed % 5);
            let generators: Vec<[u16; 8]> = (0..generator_count)
                .map(|index| {
                    std::array::from_fn(|coordinate| {
                        seed.wrapping_mul(index as u16 * 13 + 5)
                            .wrapping_add(coordinate as u16 * 3)
                            % radix
                    })
                })
                .collect();
            let target: [u16; 8] = std::array::from_fn(|coordinate| {
                seed.wrapping_mul(2 * coordinate as u16 + 1)
                    .wrapping_add(coordinate as u16)
                    % radix
            });
            let expected = reference_membership(&generators, target, exponent);
            let actual = subgroup_membership_z2k(&generators, target, exponent).unwrap();
            assert_eq!(actual.contains, expected.contains, "seed {seed}");
            assert_eq!(actual.pivot_count, expected.pivot_count, "seed {seed}");
            assert_eq!(
                actual.pivot_valuations, expected.pivot_valuations,
                "seed {seed}"
            );
            assert_eq!(
                actual.transformed_target, expected.transformed_target,
                "seed {seed}"
            );
            assert_eq!(actual.row_transform, expected.row_transform, "seed {seed}");
        }
    }
}

/// The retained 256-element sumset, transcribed verbatim.
fn reference_xor_sumset_256_into(
    output: &mut [u64; 4],
    left: &[u64; 4],
    right: &[u64; 4],
    offset: u8,
) {
    if output.iter().all(|&word| word == u64::MAX) {
        return;
    }
    if left.iter().all(|&word| word == u64::MAX) || right.iter().all(|&word| word == u64::MAX) {
        output.fill(u64::MAX);
        return;
    }
    for (left_word_index, &left_word) in left.iter().enumerate() {
        let mut left_bits = left_word;
        while left_bits != 0 {
            let left_bit = (left_word_index * 64 + left_bits.trailing_zeros() as usize) as u8;
            left_bits &= left_bits - 1;
            for (right_word_index, &right_word) in right.iter().enumerate() {
                let mut right_bits = right_word;
                while right_bits != 0 {
                    let right_bit =
                        (right_word_index * 64 + right_bits.trailing_zeros() as usize) as u8;
                    right_bits &= right_bits - 1;
                    let value = left_bit ^ right_bit ^ offset;
                    output[usize::from(value >> 6)] |= 1_u64 << (value & 63);
                }
            }
        }
    }
}

#[test]
fn the_sumset_reproduces_the_retained_fixed_width_outputs() {
    let mut state = 0x1234_5678_9abc_def0_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for round in 0..256 {
        let left_words: [u64; 4] = std::array::from_fn(|_| next() & next());
        let right_words: [u64; 4] = std::array::from_fn(|_| next() & next() & next());
        if left_words.iter().all(|&word| word == 0) || right_words.iter().all(|&word| word == 0) {
            continue;
        }
        let offset = (round * 7 % 256) as u8;
        let mut expected = [0_u64; 4];
        reference_xor_sumset_256_into(&mut expected, &left_words, &right_words, offset);
        let mut actual = FixedBitmap::<4>::empty();
        xor_sumset_into(
            &mut actual,
            &FixedBitmap::from_words(left_words),
            &FixedBitmap::from_words(right_words),
            u32::from(offset),
        );
        assert_eq!(*actual.words(), expected, "round {round}");
    }
}

#[test]
fn the_documented_divergence_is_the_empty_operand_case() {
    let mut retained = [0_u64; 4];
    reference_xor_sumset_256_into(&mut retained, &[u64::MAX; 4], &[0; 4], 5);
    assert_eq!(retained, [u64::MAX; 4]);

    let mut promoted = FixedBitmap::<4>::empty();
    xor_sumset_into(
        &mut promoted,
        &FixedBitmap::full(),
        &FixedBitmap::empty(),
        5,
    );
    assert!(promoted.is_empty());
}
