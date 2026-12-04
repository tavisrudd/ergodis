use super::*;
fn oracle(f: &[Vec<Vec<u32>>], c: &[u32]) -> u32 {
    if f.is_empty() {
        return 0;
    }
    let mut best = oracle(&f[1..], c);
    for o in &f[0] {
        if o.iter().zip(c).all(|(x, y)| x <= y) {
            let r: Vec<_> = c.iter().zip(o).map(|(x, y)| x - y).collect();
            best = best.max(1 + oracle(&f[1..], &r));
        }
    }
    best
}
#[test]
fn generated_exact_counts() {
    let mut seed = 17u32;
    for _ in 0..160 {
        let mut f = vec![];
        for _ in 0..6 {
            let mut g = vec![];
            for _ in 0..2 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                g.push(vec![seed % 4, (seed >> 8) % 4]);
            }
            f.push(g);
        }
        if let Some(c) = propose(&f, &[5, 5]) {
            let checked = check(&f, &[5, 5], &c).unwrap();
            let reduced: Vec<_> = checked.retained().iter().map(|&i| f[i].clone()).collect();
            for a in 0..=5 {
                for b in 0..=5 {
                    assert_eq!(oracle(&f, &[a, b]), oracle(&reduced, &[a, b]));
                }
            }
        }
    }
}
#[test]
fn rejects_forged_scope_bound_and_dominators() {
    let (f, c) = uniform_fixture(8, 2, false);
    let m = [2, 2];
    assert_eq!(check(&f, &m, &c).unwrap().retained(), &[0, 1]);
    assert!(check(&f, &[3, 2], &c).is_none());
    let mut bad = c.clone();
    bad.upper = 1;
    assert!(check(&f, &m, &bad).is_none());
    let mut bad = c.clone();
    bad.removals[0].dominators[1] = bad.removals[0].dominators[0];
    assert!(check(&f, &m, &bad).is_none());
    let mut bad = c.clone();
    bad.removals[0].dominators[0] = 7;
    assert!(check(&f, &m, &bad).is_none());
    let mut changed = f.clone();
    changed[0][0][0] = 10;
    assert!(check(&changed, &m, &c).is_none());
    let mut bad = c;
    bad.weights = vec![u32::MAX; 2];
    bad.maxima = vec![u32::MAX; 2];
    assert!(check(&f, &bad.maxima, &bad).is_none());
}
#[test]
fn simultaneous_removal_chain() {
    let f: Vec<_> = (1..=8).map(|x| vec![vec![x]]).collect();
    let c = Certificate {
        maxima: vec![2],
        weights: vec![1],
        upper: 2,
        removals: (2..8)
            .map(|i| Removal {
                family: i,
                dominators: vec![i - 2, i - 1],
            })
            .collect(),
    };
    assert_eq!(check(&f, &[2], &c).unwrap().retained(), &[0, 1]);
}
#[test]
fn conditional_charge_strict_boundary() {
    // The global bound is four, but the expensive family cannot coexist
    // with even one of its substitutes. Equality must not justify removal.
    let f: Vec<_> = [1, 6, 6, 10].into_iter().map(|x| vec![vec![x]]).collect();
    let mut c = Certificate {
        maxima: vec![10],
        weights: vec![1],
        upper: 4,
        removals: vec![Removal {
            family: 2,
            dominators: vec![1],
        }],
    };
    assert_eq!(check(&f, &[10], &c).unwrap().retained(), &[0, 1, 3]);
    c.removals[0].dominators = vec![0];
    assert!(check(&f, &[10], &c).is_none());
    let f: Vec<_> = [1, 5, 5, 10].into_iter().map(|x| vec![vec![x]]).collect();
    c.removals[0].dominators = vec![1];
    assert!(check(&f, &[10], &c).is_none());
}
#[test]
fn zero_and_unbounded_costs() {
    let f = vec![vec![vec![1]]; 3];
    let c = propose(&f, &[0]).unwrap();
    assert!(check(&f, &[0], &c).unwrap().retained().is_empty());
    assert!(propose(&vec![vec![vec![0]]; 3], &[5]).is_none());
    assert!(propose(&f, &[3]).is_none());
}

fn uniform_fixture(
    families: usize,
    capacity: u32,
    duplicate: bool,
) -> (Vec<Vec<Vec<u32>>>, Certificate) {
    let families = vec![vec![vec![1, 1]]; families];
    let mut certificate = propose(&families, &[capacity; 2]).unwrap();
    if duplicate {
        let removal = certificate.removals.last_mut().unwrap();
        removal.dominators[1] = removal.dominators[0];
    }
    (families, certificate)
}

fn exercise_checks(
    families: &[Vec<Vec<u32>>],
    certificate: &Certificate,
    expected: Option<&[usize]>,
    repeats: usize,
) -> Option<Checked> {
    let mut last = None;
    for _ in 0..repeats {
        let actual = check(
            std::hint::black_box(families),
            &certificate.maxima,
            certificate,
        );
        assert_eq!(actual.as_ref().map(Checked::retained), expected);
        last = actual;
    }
    last
}

#[test]
fn shared_dominators_preserve_verdicts_and_retained_order() {
    for (capacity, duplicate) in [(2, false), (32, false), (2, true), (0, false)] {
        let (families, certificate) = uniform_fixture(64, capacity, duplicate);
        let retained: Vec<_> = (0..capacity as usize).collect();
        exercise_checks(
            &families,
            &certificate,
            (!duplicate).then_some(&retained[..]),
            100,
        );
    }
}

#[test]
#[ignore]
fn substitution_counter_probe() {
    let repeats = std::env::var("ERGODIS_SUBSTITUTION_REPEATS")
        .ok()
        .map(|value| value.parse::<usize>().unwrap())
        .unwrap_or(1_000);
    let case = std::env::var("ERGODIS_SUBSTITUTION_CASE").unwrap_or_else(|_| "valid".into());
    let (capacity, duplicate) = match case.as_str() {
        "valid" => (2, false),
        "wide" => (32, false),
        "duplicate" => (2, true),
        "zero" => (0, false),
        _ => panic!("unknown substitution fixture"),
    };
    assert!(repeats > 0);
    let (families, certificate) = uniform_fixture(64, capacity, duplicate);
    let retained: Vec<_> = (0..capacity as usize).collect();
    let actual = exercise_checks(
        &families,
        &certificate,
        (!duplicate).then_some(&retained[..]),
        repeats,
    );
    let indices = actual.as_ref().map_or(&[][..], Checked::retained);
    let (weighted_capacity, minima) =
        charges(&families, &certificate.maxima, &certificate.weights).unwrap();
    println!(
        r#"READOUT {{"case":"{case}","accepted":{},"retained":{indices:?},"upper":{},"removals":{},"dominators":{},"weighted_capacity":{weighted_capacity},"minimum_charge":{}}}"#,
        actual.is_some(),
        certificate.upper,
        certificate.removals.len(),
        certificate
            .removals
            .iter()
            .map(|r| r.dominators.len())
            .sum::<usize>(),
        minima[0]
    );
}

#[test]
fn removal_checks_do_not_allocate() {
    let (_, events) = ergodis_test_alloc::measure_allocations(
        shared_dominators_preserve_verdicts_and_retained_order,
    );
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn marker_stamps_cover_the_admitted_limit_and_reset_per_check() {
    let (mut families, mut certificate) = uniform_fixture(4096, 1, false);
    certificate.removals.last_mut().unwrap().dominators[0] = 4094;
    let (_, events) = ergodis_test_alloc::measure_allocations(|| {
        exercise_checks(&families, &certificate, Some(&[0]), 2);
        certificate.removals.reverse();
        exercise_checks(&families, &certificate, Some(&[0]), 1);
        let valid = certificate.clone();
        certificate.removals.push(certificate.removals[0].clone());
        assert!(check(&families, &certificate.maxima, &certificate).is_none());
        certificate.removals.push(certificate.removals[0].clone());
        assert!(check(&families, &certificate.maxima, &certificate).is_none());
        families.push(families[0].clone());
        assert!(check(&families, &valid.maxima, &valid).is_none());
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());

    let (families, certificate) = uniform_fixture(4096, 0, false);
    let (_, events) = ergodis_test_alloc::measure_allocations(|| {
        exercise_checks(&families, &certificate, Some(&[]), 1);
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}
