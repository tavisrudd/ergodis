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
