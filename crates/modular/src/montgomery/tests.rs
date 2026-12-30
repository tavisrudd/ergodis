use super::*;
use crate::test_support::XorShift;

fn plain_mul(a: u64, b: u64, n: u64) -> u64 {
    (a as u128 * b as u128 % n as u128) as u64
}

#[test]
fn montgomery_matches_plain_arithmetic() {
    let moduli = [
        3u64,
        5,
        1_000_003,
        1_890_058_237,
        (1 << 61) - 1,
        u64::MAX - 58,
        u64::MAX,
    ];
    let mut rng = XorShift(0x1234_5678_9abc_def0);
    for &n in &moduli {
        let f = Montgomery::new(n);
        for _ in 0..2000 {
            let (a, b) = (rng.next_u64() % n, rng.next_u64() % n);
            let (am, bm) = (f.to_montgomery(a), f.to_montgomery(b));
            assert_eq!(f.from_montgomery(f.mul(am, bm)), plain_mul(a, b, n));
            assert_eq!(
                f.from_montgomery(f.add(am, bm)),
                ((a as u128 + b as u128) % n as u128) as u64
            );
            assert_eq!(
                f.from_montgomery(f.sub(am, bm)),
                ((a as u128 + n as u128 - b as u128) % n as u128) as u64
            );
        }
        assert_eq!(f.from_montgomery(f.one()), 1);
    }
}

#[test]
fn conversion_accepts_unreduced_words() {
    let mut rng = XorShift(0x0bad_cafe_f00d_1234);
    for n in [3u64, 1_000_003, (1 << 61) - 1, u64::MAX - 58] {
        let f = Montgomery::new(n);
        for a in [
            0,
            1,
            n - 1,
            n,
            n + 1,
            u64::MAX,
            rng.next_u64(),
            rng.next_u64(),
        ] {
            assert_eq!(f.from_montgomery(f.to_montgomery(a)), a % n, "n={n} a={a}");
        }
        assert_eq!(f.from_montgomery(f.from_signed(-1)), n - 1);
    }
}

#[test]
fn fermat_inverse_inverts() {
    for &p in &[5u64, 1009, 1_000_000_007, 4_294_967_291, (1 << 61) - 1] {
        let f = Montgomery::new(p);
        for a in 1..200u64 {
            if a % p != 0 {
                let am = f.to_montgomery(a);
                assert_eq!(f.from_montgomery(f.mul(am, f.inverse_prime(am))), 1);
            }
        }
    }
}

#[test]
fn digits_reduce_like_wide_remainders() {
    let mut rng = XorShift(0x5eed_0001);
    for n in [3u64, 1_000_003, (1 << 61) - 1, u64::MAX - 58] {
        let f = Montgomery::new(n);
        for len in 0..5 {
            let digits: Vec<u64> = (0..len).map(|_| rng.next_u64()).collect();
            let expected = digits.iter().fold(0u64, |acc, &d| {
                ((((acc as u128) << 64) | d as u128) % n as u128) as u64
            });
            assert_eq!(
                f.from_montgomery(f.from_digits(digits.iter().copied())),
                expected
            );
        }
    }
}

#[test]
fn wide_reduction_folds_digits_of_any_size() {
    let mut rng = XorShift(0x005e_ed0f_d161_7500);
    for n in [3u64, 1_000_003, (1 << 61) - 1, u64::MAX - 58, u64::MAX] {
        let f = Montgomery::new(n);
        for len in 1..6 {
            let mut digits: Vec<u64> = (0..len).map(|_| rng.next_u64()).collect();
            digits[0] |= u64::MAX << 60;
            let folded = digits.iter().fold(0, |acc, &d| f.reduce_wide(acc, d));
            // `folded` is `x R^(1-w)`; multiplying by `R^w` in Montgomery
            // form restores `x`.
            let radix_power = (0..len).fold(f.one(), |acc, _| f.mul(acc, f.to_montgomery(f.one())));
            let expected = f.from_digits(digits.iter().rev().copied());
            assert_eq!(f.mul(folded, radix_power), expected, "n={n} len={len}");
        }
    }
}

#[test]
fn wide_reduction_matches_wide_remainders() {
    for n in [3u64, 1_000_003, (1 << 61) - 1, u64::MAX - 58, u64::MAX] {
        let f = Montgomery::new(n);
        // `R^-1 mod n`, as a plain residue.
        let r_inverse = f.from_montgomery(1);
        for high in [0, n - 1, n, u64::MAX] {
            for low in [0, u64::MAX] {
                let reduced = f.reduce_wide(low, high);
                let value = ((u128::from(high) << 64) | u128::from(low)) % u128::from(n);
                let expected = (value * u128::from(r_inverse) % u128::from(n)) as u64;
                assert_eq!(u128::from(reduced) % u128::from(n), u128::from(expected));
                if high < n {
                    assert!(reduced < n, "n={n} high={high} low={low}");
                }
            }
        }
        assert_eq!(f.r_squared(), f.to_montgomery(f.one()));
    }
}
