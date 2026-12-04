use super::*;

fn direct<const N: usize>(base: &[u16; N], lift: &[u8; N], shift: usize, k: u8) -> u16 {
    let high = 1_u32 << k;
    let modulus = high << 1;
    let sum = (0..N).fold(0_u64, |sum, index| {
        let left = u32::from(base[index]) + high * u32::from(lift[index]);
        let other = (index + shift) % N;
        let right = u32::from(base[other]) + high * u32::from(lift[other]);
        sum + u64::from(left) * u64::from(right)
    });
    (sum % u64::from(modulus)) as u16
}

/// Ported from the private kernel's exhaustive parity test.
#[test]
fn exhaustive_small_carriers_match_direct_autocorrelation() {
    for exponent in 1..=4 {
        let radix = 1_u32 << exponent;
        for packed_base in 0..radix.pow(3) {
            let mut value = packed_base;
            let mut base = [0_u16; 3];
            for digit in &mut base {
                *digit = (value % radix) as u16;
                value /= radix;
            }
            for packed_lift in 0_u8..8 {
                let lift = [
                    packed_lift & 1,
                    (packed_lift >> 1) & 1,
                    (packed_lift >> 2) & 1,
                ];
                for shift in 0..6 {
                    assert_eq!(
                        lift_autocorrelation(&base, &lift, shift, exponent).unwrap(),
                        direct(&base, &lift, shift, exponent)
                    );
                    assert_eq!(
                        lift_autocorrelation_slices(&base, &lift, shift, exponent).unwrap(),
                        direct(&base, &lift, shift, exponent)
                    );
                }
            }
        }
    }
}

#[test]
fn carriers_of_every_small_length_match_the_direct_sum() {
    for length in 1..=9_usize {
        let base: Vec<u16> = (0..length).map(|index| (index as u16 * 5) & 7).collect();
        let lift: Vec<u8> = (0..length).map(|index| (index as u8 >> 1) & 1).collect();
        for shift in 0..2 * length {
            let high = 8_u32;
            let modulus = high << 1;
            let expected = (0..length).fold(0_u64, |sum, index| {
                let other = (index + shift) % length;
                let left = u32::from(base[index]) + high * u32::from(lift[index]);
                let right = u32::from(base[other]) + high * u32::from(lift[other]);
                sum + u64::from(left) * u64::from(right)
            }) % u64::from(modulus);
            assert_eq!(
                lift_autocorrelation_slices(&base, &lift, shift, 3).unwrap(),
                expected as u16,
                "length {length} shift {shift}"
            );
        }
    }
}

/// Ported from the private kernel's fail-closed test.
#[test]
fn malformed_semantic_inputs_fail_closed() {
    assert_eq!(
        lift_autocorrelation(&[2_u16], &[0], 0, 1),
        Err(TwoAdicError::BaseOutOfRange)
    );
    assert_eq!(
        lift_autocorrelation(&[0_u16], &[2], 0, 1),
        Err(TwoAdicError::NonBinaryLift)
    );
    assert_eq!(
        lift_autocorrelation(&[0_u16], &[0], 0, 0),
        Err(TwoAdicError::InvalidExponent)
    );
    assert_eq!(
        lift_autocorrelation(&[0_u16, 4], &[2_u8, 0], 0, 1),
        Err(TwoAdicError::BaseOutOfRange),
        "a malformed base outranks a malformed lift"
    );
    assert_eq!(
        lift_autocorrelation_slices(&[], &[], 0, 1),
        Err(TwoAdicError::EmptyCarrier)
    );
    assert_eq!(
        lift_autocorrelation_slices(&[0, 0], &[0], 0, 1),
        Err(TwoAdicError::LengthMismatch)
    );
}

/// Ported from the private kernel's row-sum identity test.
#[test]
fn row_sum_identity_matches_independent_full_correlation_sum() {
    for exponent in 1..=6 {
        let mask = (1_u64 << exponent) - 1;
        for packed in 0_u32..4096 {
            let coefficients = [
                u64::from(packed & 15),
                u64::from((packed >> 4) & 15),
                u64::from((packed >> 8) & 15),
            ];
            let direct = (0..3).fold(0_u64, |total, shift| {
                total
                    + (0..3).fold(0_u64, |sum, point| {
                        sum + coefficients[point] * coefficients[(point + shift) % 3]
                    })
            }) & mask;
            assert_eq!(
                autocorrelation_total_from_row_sum(coefficients.iter().sum(), exponent).unwrap(),
                direct as u16
            );
        }
    }
}

fn direct_binary_quadratic<const N: usize, const SHIFTS: usize>(
    point_classes: &[u8; N],
    shifts: &[u16; SHIFTS],
    weights: &[u8; SHIFTS],
    class_bits: u64,
) -> u8 {
    let coefficients =
        std::array::from_fn::<_, N, _>(|point| (class_bits >> point_classes[point]) as u8 & 1);
    shifts
        .iter()
        .zip(weights)
        .fold(0_u8, |value, (&shift, &weight)| {
            let correlation = (0..N).fold(0_u8, |sum, point| {
                sum ^ (coefficients[point] & coefficients[(point + usize::from(shift)) % N])
            });
            value ^ (correlation & weight)
        })
}

/// Ported from the private kernel's exhaustive quadratic-form oracle test.
#[test]
fn quadratic_basis_proof_matches_exhaustive_oracle() {
    let classes = [0_u8, 1, 2, 1, 2, 1, 2];
    for encoded_shifts in 0_u16..343 {
        let mut value = encoded_shifts;
        let shifts = std::array::from_fn(|_| {
            let shift = value % 7;
            value /= 7;
            shift
        });
        for packed_weights in 0_u8..8 {
            let weights = std::array::from_fn(|index| (packed_weights >> index) & 1);
            let proved = prove_binary_orbit_autocorrelation_invariant::<7, 3, 3>(
                &classes, &shifts, &weights,
            )
            .unwrap();
            let exhaustive = (0_u64..8)
                .all(|input| direct_binary_quadratic(&classes, &shifts, &weights, input) == 0);
            assert_eq!(proved, exhaustive);
            let form = synthesize_binary_orbit_autocorrelation_form::<7, 3, 3>(
                &classes, &shifts, &weights,
            )
            .unwrap();
            for input in 0_u64..8 {
                assert_eq!(
                    form.evaluate(input),
                    direct_binary_quadratic(&classes, &shifts, &weights, input)
                );
            }
        }
    }
}

/// Ported from the private kernel's orbit-semantics fail-closed test.
#[test]
fn malformed_orbit_semantics_fail_closed() {
    assert_eq!(
        prove_binary_orbit_autocorrelation_invariant::<3, 2, 1>(&[0, 1, 2], &[1], &[1]),
        Err(TwoAdicError::InvalidOrbitSemantics)
    );
    assert_eq!(
        prove_binary_orbit_autocorrelation_invariant::<3, 2, 1>(&[0, 1, 0], &[3], &[1]),
        Err(TwoAdicError::InvalidOrbitSemantics)
    );
}

/// Ported from the private kernel's zero-allocation test.
#[test]
fn quadratic_synthesis_and_replay_allocate_nothing() {
    let classes = [0_u8, 1, 2, 1, 2, 1, 2];
    let shifts = [1_u16, 2, 3];
    let weights = [1_u8, 1, 1];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for input in 0_u64..1_024 {
            let form = synthesize_binary_orbit_autocorrelation_form::<7, 3, 3>(
                &classes, &shifts, &weights,
            )
            .unwrap();
            std::hint::black_box(form.evaluate(input & 7));
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn the_lift_allocates_nothing() {
    let base = [1_u16, 2, 3, 4, 5, 6, 7, 0, 3, 5, 1, 2];
    let lift = [1_u8, 0, 1, 1, 0, 0, 1, 0, 1, 1, 0, 1];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for shift in 0..1_024 {
            std::hint::black_box(lift_autocorrelation(&base, &lift, shift % 12, 3).unwrap());
            std::hint::black_box(lift_autocorrelation_slices(&base, &lift, shift % 12, 3).unwrap());
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}
