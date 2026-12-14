use super::*;
use crate::test_support::{random_residues, reference_product, test_prime, XorShift};

fn bit_reverse(index: usize, bits: u32) -> usize {
    index.reverse_bits() >> (usize::BITS - bits)
}

#[test]
fn primes_have_the_requested_two_adicity_and_descend() {
    let primes: Vec<u64> = ntt_primes(32).take(8).collect();
    for pair in primes.windows(2) {
        assert!(pair[0] > pair[1]);
    }
    for &p in &primes {
        assert!(p < NTT_PRIME_BOUND && is_prime_u64(p));
        assert_eq!((p - 1) % (1 << 32), 0);
    }
}

#[test]
fn table_construction_rejects_bad_inputs() {
    let prime = ntt_primes(4).next().unwrap();
    assert_eq!(NttPrime::new(15, 4).unwrap_err(), NttError::NotPrime);
    assert_eq!(
        NttPrime::new(prime, 12).unwrap_err(),
        NttError::LengthNotPowerOfTwo
    );
    assert_eq!(
        NttPrime::new(prime, 1).unwrap_err(),
        NttError::LengthNotPowerOfTwo
    );
    let two_adicity = (prime - 1).trailing_zeros();
    assert_eq!(
        NttPrime::new(prime, 1 << (two_adicity + 1)).unwrap_err(),
        NttError::LengthExceedsTwoAdicity
    );
    // Both refused before the tables are allocated.
    assert_eq!(
        NttPrime::new(17, 1 << (usize::BITS - 1)).unwrap_err(),
        NttError::LengthTooLarge
    );
    assert_eq!(
        NttPrime::new(17, 1 << 20).unwrap_err(),
        NttError::LengthExceedsTwoAdicity
    );
}

/// A valid prime and order whose tables exceed a 32-bit address space.
#[cfg(target_pointer_width = "32")]
#[test]
fn tables_beyond_the_address_space_are_refused() {
    assert_eq!(
        NttPrime::new(3_221_225_473, 1 << 28).unwrap_err(),
        NttError::LengthTooLarge
    );
}

#[test]
fn forward_transform_evaluates_at_roots_in_bit_reversed_order() {
    let prime = test_prime(16);
    let field = *prime.field();
    let mut rng = XorShift(7);
    for bits in 1..=4u32 {
        let len = 1usize << bits;
        let input = random_residues(&field, &mut rng, len);
        let mut transformed = input.clone();
        prime.forward(&mut transformed);
        let root = field.pow(
            multiplicative_generator(&field),
            (field.modulus() - 1) / len as u64,
        );
        for (position, &value) in transformed.iter().enumerate() {
            let point = field.pow(root, bit_reverse(position, bits) as u64);
            let expected = input
                .iter()
                .rev()
                .fold(0, |acc, &c| field.add(field.mul(acc, point), c));
            assert_eq!(value, expected, "len={len} position={position}");
        }
    }
}

#[test]
fn inverse_undoes_forward() {
    let prime = test_prime(1 << 10);
    let field = *prime.field();
    let mut rng = XorShift(11);
    for bits in 1..=10 {
        let input = random_residues(&field, &mut rng, 1 << bits);
        let mut values = input.clone();
        prime.forward(&mut values);
        prime.inverse(&mut values);
        assert_eq!(values, input);
    }
}

#[test]
fn products_match_schoolbook_across_the_threshold() {
    let prime = test_prime(1 << 12);
    let field = *prime.field();
    let mut multiplier = Multiplier::new(1 << 12);
    let mut rng = XorShift(13);
    let shapes = [
        (1, 1, 1),
        (1, 50, 60),
        (3, 4, 2),
        (32, 33, 64),
        (33, 33, 65),
        (33, 33, 20),
        (100, 7, 200),
        (200, 300, 499),
        (200, 300, 150),
        (1000, 1000, 1999),
        (1000, 1000, 1000),
    ];
    for (left_len, right_len, out_len) in shapes {
        let left = random_residues(&field, &mut rng, left_len);
        let right = random_residues(&field, &mut rng, right_len);
        let mut out = vec![u64::MAX; out_len];
        multiplier.multiply(&prime, &left, &right, &mut out);
        assert_eq!(
            out,
            reference_product(&field, &left, &right, out_len),
            "shape=({left_len}, {right_len}, {out_len})"
        );
    }
}

#[test]
fn empty_factors_give_zero() {
    let prime = test_prime(8);
    let field = *prime.field();
    let mut multiplier = Multiplier::new(8);
    let mut out = [field.one(); 3];
    multiplier.multiply(&prime, &[], &[field.one()], &mut out);
    assert_eq!(out, [0; 3]);
}

#[test]
fn repeated_products_do_not_allocate() {
    let prime = test_prime(1 << 11);
    let field = *prime.field();
    let mut multiplier = Multiplier::new(1 << 11);
    let mut rng = XorShift(17);
    let left = random_residues(&field, &mut rng, 1000);
    let right = random_residues(&field, &mut rng, 600);
    let mut out = vec![0u64; 1200];
    let ((), events) = ergodis_test_alloc::measure_allocations(|| {
        for _ in 0..4 {
            multiplier.multiply(&prime, &left, &right, &mut out);
            multiplier.multiply(&prime, &left[..10], &right, &mut out);
            multiplier.middle_product(&prime, &right, &left, &mut out[..300]);
        }
    });
    assert_eq!(events, Default::default());
}

#[test]
fn middle_products_match_the_definition() {
    let prime = test_prime(1 << 12);
    let field = *prime.field();
    let mut multiplier = Multiplier::new(1 << 12);
    let mut rng = XorShift(19);
    for (weights_len, series_len, out_len) in [
        (1, 1, 1),
        (5, 3, 9),
        (40, 100, 40),
        (300, 900, 300),
        (700, 200, 64),
        (64, 2000, 1000),
    ] {
        let weights = random_residues(&field, &mut rng, weights_len);
        let series = random_residues(&field, &mut rng, series_len);
        let mut out = vec![u64::MAX; out_len];
        multiplier.middle_product(&prime, &weights, &series, &mut out);
        let expected: Vec<u64> = (0..out_len)
            .map(|j| {
                weights.iter().enumerate().fold(0, |acc, (i, &w)| {
                    let c = series.get(i + j).copied().unwrap_or(0);
                    field.add(acc, field.mul(w, c))
                })
            })
            .collect();
        assert_eq!(
            out, expected,
            "shape=({weights_len}, {series_len}, {out_len})"
        );
    }
}
