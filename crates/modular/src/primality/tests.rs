use super::*;

fn is_prime_by_trial_division(n: u64) -> bool {
    n >= 2
        && (2..)
            .take_while(|d| d * d <= n)
            .all(|d| !n.is_multiple_of(d))
}

#[test]
fn primality_matches_trial_division_below_100000() {
    for n in 0..100_000u64 {
        assert_eq!(is_prime_u64(n), is_prime_by_trial_division(n), "n={n}");
    }
}

#[test]
fn known_large_primes_and_pseudoprimes() {
    assert!(is_prime_u64((1 << 61) - 1));
    assert!(is_prime_u64(18_446_744_073_709_551_557));
    assert!(!is_prime_u64(3_215_031_751)); // strong pseudoprime to 2, 3, 5, 7
    assert!(!is_prime_u64(3_825_123_056_546_413_051));
    assert!(is_prime_u64(1_662_803));
}

#[test]
fn factorisations_multiply_back() {
    let cases = [
        1u64,
        2,
        94_779_771,
        793_157_031,
        600_851_475_143,
        (1 << 62) - 57,
        999_999_000_001 * 3,
        u64::MAX,
    ];
    for &n in &cases {
        let factorisation = factor_u64(n);
        let mut product = 1u128;
        for (&prime, &exponent) in factorisation.primes().iter().zip(factorisation.exponents()) {
            assert!(is_prime_u64(prime));
            product *= (prime as u128).pow(exponent);
        }
        assert_eq!(product, n as u128, "n={n}");
    }
    assert_eq!(factor_u64(94_779_771).primes(), &[3, 19, 1_662_803]);
}

#[test]
fn jacobi_symbol_agrees_with_euler_criterion() {
    for &p in &[5u64, 1009, 1_000_000_007, 4_294_967_291, (1 << 61) - 1] {
        let f = Montgomery::new(p);
        for a in 0..200u64 {
            let euler = f.from_montgomery(f.pow(f.to_montgomery(a), (p - 1) / 2));
            let expected = if a % p == 0 {
                0
            } else if euler == 1 {
                1
            } else {
                -1
            };
            assert_eq!(jacobi_symbol(a, p), expected, "a={a} p={p}");
        }
    }
}
