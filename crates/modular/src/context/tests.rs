use super::*;
use crate::ntt::ntt_primes;
use crate::test_support::{random_residues, reference_product, XorShift};

const TERMS: usize = 300;

fn context(terms: usize) -> PrimeContext {
    let two_adicity = PrimeContext::two_adicity(terms).unwrap();
    PrimeContext::new(ntt_primes(two_adicity).next().unwrap(), terms).unwrap()
}

/// `log f` from `f' = f (log f)'` one coefficient at a time; `f_0 = 1`.
fn reference_log(field: &Montgomery, series: &[u64], terms: usize) -> Vec<u64> {
    let mut out = vec![0u64; terms];
    for n in 1..terms {
        let mut sum = field.mul(field.to_montgomery(n as u64), series[n]);
        for k in 1..n {
            let term = field.mul(
                field.to_montgomery(k as u64),
                field.mul(out[k], series[n - k]),
            );
            sum = field.sub(sum, term);
        }
        out[n] = field.mul(sum, field.inverse_prime(field.to_montgomery(n as u64)));
    }
    out
}

/// `exp f` from `g' = f' g` one coefficient at a time; `f_0 = 0`.
fn reference_exp(field: &Montgomery, series: &[u64], terms: usize) -> Vec<u64> {
    let mut out = vec![0u64; terms];
    out[0] = field.one();
    for n in 1..terms {
        let mut sum = 0;
        for k in 1..=n {
            let term = field.mul(
                field.to_montgomery(k as u64),
                field.mul(series[k], out[n - k]),
            );
            sum = field.add(sum, term);
        }
        out[n] = field.mul(sum, field.inverse_prime(field.to_montgomery(n as u64)));
    }
    out
}

/// Points with repeats and a zero, so no step may divide by a difference.
fn points_with_repeats(field: &Montgomery, rng: &mut XorShift, count: usize) -> Vec<u64> {
    let mut points = random_residues(field, rng, count);
    for i in (0..count).step_by(3) {
        points[i] = points[i / 2];
    }
    if count > 4 {
        points[4] = 0;
    }
    points
}

fn horner(field: &Montgomery, polynomial: &[u64], x: u64) -> u64 {
    polynomial
        .iter()
        .rev()
        .fold(0, |acc, &c| field.add(field.mul(acc, x), c))
}

#[test]
fn construction_refuses_unusable_sizes_and_primes() {
    assert_eq!(PrimeContext::two_adicity(0), Err(ContextError::TermCount));
    assert_eq!(
        PrimeContext::two_adicity(usize::MAX),
        Err(ContextError::TermCount)
    );
    assert_eq!(PrimeContext::two_adicity(300), Ok(10));
    assert_eq!(
        PrimeContext::two_adicity(MAX_TERMS),
        Ok(MAX_TERMS.trailing_zeros() + 1)
    );
    assert_eq!(
        PrimeContext::two_adicity(MAX_TERMS + 1),
        Err(ContextError::TermCount)
    );
    assert_eq!(
        PrimeContext::new(97, 0).unwrap_err(),
        ContextError::TermCount
    );
    assert_eq!(
        PrimeContext::new(97, 100).unwrap_err(),
        ContextError::PrimeTooSmall
    );
    assert_eq!(
        PrimeContext::new(97, 50).unwrap_err(),
        ContextError::Transform(NttError::LengthExceedsTwoAdicity)
    );
    assert_eq!(
        PrimeContext::new(91, 4).unwrap_err(),
        ContextError::Transform(NttError::NotPrime)
    );
}

#[test]
fn integer_tables_hold_reciprocals_and_factorials() {
    let context = context(40);
    let field = *context.field();
    let mut factorial = field.one();
    for k in 1..=40 {
        factorial = field.mul(factorial, field.to_montgomery(k as u64));
        assert_eq!(context.integer(k), field.to_montgomery(k as u64));
        assert_eq!(
            field.mul(context.integer(k), context.reciprocal(k)),
            field.one()
        );
        assert_eq!(context.factorial(k), factorial);
        assert_eq!(
            field.mul(factorial, context.inverse_factorial(k)),
            field.one()
        );
    }
}

#[test]
fn inverse_times_series_is_one() {
    let mut context = context(TERMS);
    let field = *context.field();
    let mut rng = XorShift(23);
    for terms in [1, 2, 3, 31, 64, 65, 200, TERMS] {
        let mut series = random_residues(&field, &mut rng, terms + 5);
        series[0] = field.to_montgomery(1 + rng.next_u64() % 1000);
        let mut inverse = vec![0u64; terms];
        context.inverse(&series, &mut inverse).unwrap();
        let product = reference_product(&field, &series, &inverse, terms);
        assert_eq!(product[0], field.one());
        assert!(product[1..].iter().all(|&c| c == 0), "terms={terms}");
    }
    let mut out = [0u64; 3];
    assert_eq!(
        context.inverse(&[0, field.one()], &mut out),
        Err(NotInvertible)
    );
    assert_eq!(context.inverse(&[], &mut out), Err(NotInvertible));
}

#[test]
fn log_and_exp_match_coefficient_recurrences() {
    let mut context = context(TERMS);
    let field = *context.field();
    let mut rng = XorShift(29);
    for terms in [1, 2, 7, 33, 128, 129, TERMS] {
        let tail = random_residues(&field, &mut rng, terms.saturating_sub(1));
        let mut series = vec![field.one()];
        series.extend_from_slice(&tail);
        let mut log = vec![0u64; terms];
        context.log_unit(&tail, &mut log);
        assert_eq!(
            log,
            reference_log(&field, &series, terms),
            "log terms={terms}"
        );
        let mut exp = vec![0u64; terms];
        context.exp(&log[1..], &mut exp);
        assert_eq!(exp, series, "exp of log terms={terms}");
        let mut shifted = vec![0u64];
        shifted.extend_from_slice(&tail);
        context.exp(&tail, &mut exp);
        assert_eq!(
            exp,
            reference_exp(&field, &shifted, terms),
            "exp terms={terms}"
        );
    }
}

#[test]
fn short_tails_are_padded_with_zeros() {
    let mut context = context(8);
    let field = *context.field();
    let mut exp = [0u64; 4];
    context.exp(&[], &mut exp);
    assert_eq!(exp, [field.one(), 0, 0, 0]);
    let mut log = [0u64; 5];
    context.log_unit(&[field.one()], &mut log);
    let minus_one = field.neg(field.one());
    let half = context.reciprocal(2);
    let third = context.reciprocal(3);
    let quarter = context.reciprocal(4);
    assert_eq!(
        log,
        [
            0,
            field.one(),
            field.neg(half),
            third,
            field.mul(minus_one, quarter)
        ]
    );
}

#[test]
fn weighted_power_sums_match_direct_sums() {
    let mut rng = XorShift(37);
    for (terms, count) in [
        (1, 5),
        (4, 9),
        (10, 1),
        (40, 100),
        (20, 130),
        (300, 77),
        (3, 1000),
    ] {
        let mut context = context(terms.max(4));
        let field = *context.field();
        let points = points_with_repeats(&field, &mut rng, count);
        let weights = random_residues(&field, &mut rng, count);
        let mut out = vec![field.one(); terms];
        context.power_sums(&points, &weights, &mut out);
        for (k, &value) in out.iter().enumerate() {
            let direct = points.iter().zip(&weights).fold(0, |acc, (&x, &w)| {
                field.add(acc, field.mul(w, field.pow(x, k as u64)))
            });
            assert_eq!(value, direct, "terms={terms} count={count} k={k}");
        }
    }
}

#[test]
fn evaluation_matches_horner() {
    let mut rng = XorShift(41);
    for (terms, count) in [
        (3, 4),
        (1, 11),
        (8, 8),
        (200, 75),
        (50, 300),
        (2, 1000),
        (0, 3),
    ] {
        let mut context = context(terms.max(4));
        let field = *context.field();
        let points = points_with_repeats(&field, &mut rng, count);
        let polynomial = random_residues(&field, &mut rng, terms);
        let mut out = vec![u64::MAX; count];
        context.evaluate(&polynomial, &points, &mut out);
        for (i, (&x, &value)) in points.iter().zip(&out).enumerate() {
            assert_eq!(
                value,
                horner(&field, &polynomial, x),
                "terms={terms} point={i}"
            );
        }
    }
}

#[test]
fn rebinding_switches_every_table_to_the_new_prime() {
    let terms = 64;
    let two_adicity = PrimeContext::two_adicity(terms).unwrap();
    let primes: Vec<u64> = ntt_primes(two_adicity).take(3).collect();
    let mut rebound = PrimeContext::new(primes[0], terms).unwrap();
    let mut rng = XorShift(43);
    for &prime in &primes[1..] {
        rebound.rebind(prime).unwrap();
        let mut fresh = PrimeContext::new(prime, terms).unwrap();
        let field = *fresh.field();
        assert_eq!(rebound.field().modulus(), prime);
        let tail = random_residues(&field, &mut rng, terms - 1);
        let points = points_with_repeats(&field, &mut rng, 100);
        let (mut a, mut b) = (vec![0u64; terms], vec![0u64; terms]);
        rebound.exp(&tail, &mut a);
        fresh.exp(&tail, &mut b);
        assert_eq!(a, b);
        let (mut a, mut b) = (vec![0u64; 100], vec![0u64; 100]);
        rebound.evaluate(&tail, &points, &mut a);
        fresh.evaluate(&tail, &points, &mut b);
        assert_eq!(a, b);
    }
    let before = *rebound.field();
    assert_eq!(rebound.rebind(13).unwrap_err(), ContextError::PrimeTooSmall);
    assert_eq!(
        rebound.rebind(1_000_003).unwrap_err(),
        ContextError::Transform(NttError::LengthExceedsTwoAdicity)
    );
    assert_eq!(*rebound.field(), before);
}

#[test]
#[should_panic(expected = "longer than the context's term count")]
fn oversized_series_panic() {
    let mut context = context(8);
    let mut out = [0u64; 9];
    context.exp(&[], &mut out);
}

#[test]
fn repeated_operations_do_not_allocate() {
    let terms = 100;
    let mut context = context(terms);
    let field = *context.field();
    let next_prime = ntt_primes(PrimeContext::two_adicity(terms).unwrap())
        .nth(1)
        .unwrap();
    let mut rng = XorShift(47);
    let points = points_with_repeats(&field, &mut rng, 250);
    let weights = random_residues(&field, &mut rng, 250);
    let tail = random_residues(&field, &mut rng, terms - 1);
    let mut series = vec![field.one()];
    series.extend_from_slice(&tail);
    let mut out = vec![0u64; terms];
    let mut values = vec![0u64; 250];
    let ((), events) = ergodis_test_alloc::measure_allocations(|| {
        for round in 0..3 {
            if round == 2 {
                context.rebind(next_prime).unwrap();
            }
            context.inverse(&series, &mut out).unwrap();
            context.log_unit(&tail, &mut out);
            context.exp(&tail, &mut out);
            context.multiply(&series, &tail, &mut out);
            context.middle_product(&series, &tail, &mut out[..50]);
            context.power_sums(&points, &weights, &mut out);
            context.evaluate(&series, &points, &mut values);
        }
    });
    assert_eq!(events, Default::default());
}
