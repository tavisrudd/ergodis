use super::*;
use crate::test_cnf::XorShift;

fn random_big(rng: &mut XorShift, digits: u64) -> BigInt {
    let mut v = BigInt::from(rng.next_u64());
    for _ in 1..digits {
        v = (v << 64u32) + BigInt::from(rng.next_u64());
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
            rng.next_u64() as i64 >> rng.below(64)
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
        cases.push((ExactRat(Repr::Big { num, den }), b, expected));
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
fn canonical_equal_denominators_and_mixed_integers_compare_without_allocating() {
    let wide = BigInt::from(1u8) << 96u32;
    let mut integers: Vec<_> = [i64::MIN, -1, 0, 1, i64::MAX]
        .into_iter()
        .map(ExactRat::from_i64)
        .collect();
    for n in [
        BigInt::from(i64::MIN) - 1u8,
        BigInt::from(i64::MAX) + 1u8,
        -wide.clone(),
        wide.clone(),
    ] {
        integers.push(ExactRat::from_big(n, BigInt::one()));
    }
    let fractions: Vec<_> = [-3, -1, 1, 3]
        .into_iter()
        .map(|n| ExactRat::from_big(BigInt::from(n), wide.clone()))
        .collect();
    let thirds = vec![
        ExactRat::from_ratio_i128(-1, 3),
        ExactRat::from_ratio_i128(1, 3),
        ExactRat::from_big(-(&wide + 1u8), BigInt::from(3)),
        ExactRat::from_big(&wide + 1u8, BigInt::from(3)),
    ];
    let mut cases = Vec::new();
    for group in [&integers, &fractions, &thirds] {
        for a in group {
            for b in group {
                let (an, ad) = a.as_big_pair();
                let (bn, bd) = b.as_big_pair();
                cases.push((a, b, (an * bd).cmp(&(bn * ad))));
            }
        }
    }
    for &(a, b, expected) in &cases {
        assert_eq!(a.cmp(b), expected, "{a:?} vs {b:?}");
    }
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..10 {
            for &(a, b, _) in &cases {
                std::hint::black_box(a.cmp(b));
            }
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());

    // Unequal denominators still use the general rational ordering.
    let half = ExactRat::from_ratio_i128(1, 2);
    for a in &integers {
        for b in fractions.iter().chain([&half]) {
            let (an, ad) = a.as_big_pair();
            let (bn, bd) = b.as_big_pair();
            let expected = (an * bd).cmp(&(bn * ad));
            assert_eq!(a.cmp(b), expected, "{a:?} vs {b:?}");
            assert_eq!(b.cmp(a), expected.reverse(), "{b:?} vs {a:?}");
        }
    }
}

#[test]
fn integer_conversion_and_the_i64_path_agree_with_the_operators() {
    let mut rng = XorShift(0x51a1_1e57_0000_0001);
    let edges = [
        0,
        1,
        -1,
        2,
        -2,
        i64::MAX,
        i64::MAX - 1,
        i64::MIN,
        i64::MIN + 1,
        i64::MAX / 2 + 1,
        i64::MIN / 2,
        1 << 32,
        -(1 << 32),
    ];
    for _ in 0..4000 {
        let pick = |rng: &mut XorShift| match rng.below(5) {
            0 => ExactRat::from_i64(edges[rng.below(edges.len() as u64) as usize]),
            1 => ExactRat::from_i64(rng.next_u64() as i64),
            2 => ExactRat::from_i64(rng.below(41) as i64 - 20),
            3 => ExactRat::from_ratio_i128(rng.below(41) as i128 - 20, 1 + rng.below(6) as i128),
            _ => ExactRat::from_big(random_big(rng, 2), BigInt::one()),
        };
        let (x, y) = (pick(&mut rng), pick(&mut rng));
        for v in [&x, &y] {
            // The reference: an integer whose numerator fits `i64`.
            let (num, den) = v.as_big_pair();
            let expected = if den.is_one() { num.to_i64() } else { None };
            assert_eq!(v.to_i64_exact(), expected, "{v:?}");
        }
        // The tableau's integer path: `i64` product and sum where they fit.
        if let (Some(a), Some(b)) = (x.to_i64_exact(), y.to_i64_exact()) {
            if let Some(p) = a.checked_mul(b) {
                assert_eq!(ExactRat::from_i64(p), &x * &y);
            }
            if let Some(s) = a.checked_add(b) {
                assert_eq!(ExactRat::from_i64(s), &x + &y);
            }
        }
    }
}

#[test]
fn a_gcd_of_two_to_the_63_keeps_the_sign() {
    // `1/2^63 * i64::MIN` and `(-1/2^63) / (1/2^63)` are both -1; the
    // reduced numerator `i64::MIN / 2^63` must not be read through an `i64`
    // divisor.
    let tiny = ExactRat(Repr::Small {
        num: 1,
        den: 1 << 63,
    });
    let product = &tiny * &ExactRat::from_i64(i64::MIN);
    assert_eq!(product.to_i64_exact(), Some(-1));
    let quotient = &(-&tiny) / &tiny;
    assert_eq!(quotient.to_i64_exact(), Some(-1));
    assert_eq!(
        ExactRat::from_ratio_i128(i128::from(i64::MIN), 1 << 63).to_i64_exact(),
        Some(-1)
    );
}

/// Verify a Farkas refutation of the satisfiable `x <= 3 /\ x <= 5` that
/// weights the two bounds by `m3` and `m5`. The verifier's multiplier tests
/// live here because only this module can build non-canonical `ExactRat`
/// values.
fn verify_bounds_refutation(m3: ExactRat, m5: ExactRat) -> Result<(), crate::UfidlError> {
    use crate::contract::{
        Atom, CheckResult, CheckStats, FarkasTerm, Formula, RefinementVc, TermDef, UnsatProof,
    };
    let at_most = |bound| Formula::Atom {
        atom: Atom::LinearLe {
            terms: vec![(1, 1)],
            bound,
        },
    };
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, TermDef::Var { name: "x".into() }],
        assumptions: vec![at_most(3), at_most(5)],
        goal: Formula::False,
    };
    let term = |bound, multiplier| FarkasTerm {
        terms: vec![(1, 1)],
        bound,
        multiplier,
    };
    let proof = UnsatProof::Farkas {
        congruences: Vec::new(),
        terms: vec![term(3, m3), term(5, m5)],
    };
    let result = CheckResult::Valid {
        proof,
        stats: CheckStats::default(),
    };
    crate::verify::verify_result(&vc, &result)
}

#[test]
fn the_verifier_rejects_non_canonical_multipliers_without_panicking() {
    let big = |num: i64, den: i64| {
        ExactRat(Repr::Big {
            num: BigInt::from(num),
            den: BigInt::from(den),
        })
    };
    // `Big { 1, -1 }` is -1, which would cancel `x` and derive `0 <= -2`.
    let cases = [
        big(1, -1),
        big(1, 0),
        ExactRat(Repr::Small { num: 1, den: 0 }),
        ExactRat(Repr::Small { num: 2, den: 2 }),
        big(2, 2),
        // Fits `Small`, so `Big` is not its canonical form.
        big(1, 1),
    ];
    for m5 in cases {
        assert!(!m5.is_canonical(), "{m5:?}");
        let err = verify_bounds_refutation(ExactRat::ONE, m5.clone()).expect_err("rejected");
        assert!(err.0.contains("FarkasTerm 1"), "{m5:?}: {err}");
    }
    // The canonical -1 is rejected as not positive.
    assert!(verify_bounds_refutation(ExactRat::ONE, ExactRat::from_i64(-1)).is_err());
}

#[test]
fn deserialized_zero_and_negative_multipliers_are_rejected_by_the_verifier() {
    for (num, den) in [("0", "1"), ("-1", "1")] {
        let json = format!(r#"{{"terms":[[1,1]],"bound":5,"num":"{num}","den":"{den}"}}"#);
        let term: crate::contract::FarkasTerm = serde_json::from_str(&json).expect(&json);
        assert!(term.multiplier.is_canonical());
        let err = verify_bounds_refutation(ExactRat::ONE, term.multiplier).expect_err(&json);
        assert!(err.0.contains("strictly positive"), "{json}: {err}");
    }
}

#[test]
fn parts_borrow_the_canonical_form_at_the_64_bit_edges() {
    let min = ExactRat::from_i64(i64::MIN);
    assert_eq!(min.parts(), RatParts::Small(i64::MIN, 1));
    let tiny = ExactRat::from_big(BigInt::from(1), BigInt::from(u64::MAX));
    assert_eq!(tiny.parts(), RatParts::Small(1, u64::MAX));
    let two63: BigInt = BigInt::from(1u8) << 63;
    let wide = ExactRat::from_big(two63.clone(), BigInt::from(1));
    assert_eq!(wide.parts(), RatParts::Big(&two63, &BigInt::from(1)));
    let below = ExactRat::from_big(-two63, BigInt::from(1));
    assert_eq!(below.parts(), RatParts::Small(i64::MIN, 1));
}

/// The lowest terms of fractions whose denominator is a power of two, checked
/// against the general greatest common divisor.
#[test]
fn a_power_of_two_denominator_is_reduced_to_lowest_terms() {
    let mut rng = XorShift(0x51ed_270b_9f3c_1a77);
    for _ in 0..2000 {
        let digits = 1 + rng.below(4);
        let num = (random_big(&mut rng, digits) << rng.below(200)) * [1, -1][rng.below(2) as usize];
        let den = BigInt::one() << rng.below(260);
        let g = Integer::gcd(&num, &den);
        let value = ExactRat::from_big(num.clone(), den.clone());
        let lowest = ((num / &g).to_string(), (den / &g).to_string());
        assert_eq!(value.to_string_pair(), lowest);
        assert!(value.is_canonical());
    }
}
