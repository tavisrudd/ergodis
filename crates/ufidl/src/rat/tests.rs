use super::*;
use crate::test_cnf::XorShift;

fn random_big(rng: &mut XorShift, digits: u64) -> BigInt {
    let mut v = BigInt::from(rng.next());
    for _ in 1..digits {
        v = (v << 64u32) + BigInt::from(rng.next());
    }
    v
}

#[test]
fn big_cmp_int_agrees_with_the_cross_product_and_does_not_allocate() {
    let mut rng = XorShift(0x9e37_79b9_7f4a_7c15);
    let edges = [0, 1, -1, 2, -2, i64::MAX, i64::MIN, i64::MIN + 1];
    let mut cases = Vec::new();
    for _ in 0..2000 {
        let digits = 1 + rng.below(3);
        let den = random_big(&mut rng, digits) + 1u32;
        let b = if rng.below(3) == 0 {
            edges[rng.below(edges.len() as u64) as usize]
        } else {
            rng.next() as i64 >> rng.below(64)
        };
        // Near `b * den`, where only the low digits decide, or arbitrary.
        let num = if rng.below(2) == 0 {
            BigInt::from(b) * &den + (rng.below(5) as i64 - 2)
        } else {
            let digits = 1 + rng.below(4);
            let n = random_big(&mut rng, digits);
            if rng.below(2) == 0 {
                -n
            } else {
                n
            }
        };
        let expected = num.cmp(&(BigInt::from(b) * &den));
        cases.push((ExactRat::Big { num, den }, b, expected));
    }
    for (v, b, expected) in &cases {
        assert_eq!(v.cmp_int(*b), *expected, "{v:?} vs {b}");
    }
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for (v, b, _) in &cases {
            std::hint::black_box(v.cmp_int(*b));
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn a_gcd_of_two_to_the_63_keeps_the_sign() {
    // `1/2^63 * i64::MIN` and `(-1/2^63) / (1/2^63)` are both -1; the
    // reduced numerator `i64::MIN / 2^63` must not be read through an `i64`
    // divisor.
    let tiny = ExactRat::Small {
        num: 1,
        den: 1 << 63,
    };
    let product = &tiny * &ExactRat::from_i64(i64::MIN);
    assert_eq!(product.to_i64_exact(), Some(-1));
    let quotient = &(-&tiny) / &tiny;
    assert_eq!(quotient.to_i64_exact(), Some(-1));
    assert_eq!(
        ExactRat::from_ratio_i128(i128::from(i64::MIN), 1 << 63).to_i64_exact(),
        Some(-1)
    );
}
