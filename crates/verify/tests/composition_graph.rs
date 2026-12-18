use ergodis_contract::composition_graph::{Error, Limits, ProductRule};
use ergodis_contract::weight::{
    semi_naive_product, Boolean, BoundedMinPlus as M, Stability, TransitionWeight,
};
use ergodis_verify::composition_graph::verify;

const LIMITS: Limits = Limits {
    max_variables: 32,
    max_rules: 128,
    max_rounds: 64,
};

fn laws<W: TransitionWeight + std::fmt::Debug>(values: &[W]) {
    for &a in values {
        assert_eq!(a.plus(W::zero()), a);
        assert_eq!(a.times(W::one()), a);
        assert_eq!(a.times(W::zero()), W::zero());
        assert_eq!(W::one().plus(a), W::one());
        let mut bytes = vec![0; W::ENCODED_BYTES];
        assert!(a.encode(&mut bytes));
        assert_eq!(W::decode(&bytes), Some(a));
        assert_eq!(W::decode(&bytes[..bytes.len() - 1]), None);
        assert!(!a.encode(&mut []));
        for &b in values {
            assert_eq!(a.plus(b), b.plus(a));
            assert_eq!(a.plus(b.minus(a)), a.plus(b));
            assert_eq!(b.minus(a) == W::zero(), a.plus(b) == a);
            for &c in values {
                assert_eq!(a.plus(b).plus(c), a.plus(b.plus(c)));
                assert_eq!(a.times(b).times(c), a.times(b.times(c)));
                assert_eq!(a.times(b.plus(c)), a.times(b).plus(a.times(c)));
                for &d in values {
                    assert_eq!(
                        a.times(b).plus(semi_naive_product(a, b, c, d)),
                        a.plus(c).times(b.plus(d))
                    );
                }
            }
        }
    }
}

#[test]
fn admitted_weight_laws_and_canonical_codecs() {
    laws(&[
        M(0),
        M(1),
        M(2),
        M(u32::MAX / 2),
        M(u32::MAX - 1),
        M(u32::MAX),
    ]);
    laws(&[Boolean(false), Boolean(true)]);
    assert_eq!(M::PROPERTIES.stability, Stability::Uniform(0));
    assert!(!std::hint::black_box(M::PROPERTIES.exact_carrier));
    assert!(std::hint::black_box(M::PROPERTIES.has_minus));
    assert_eq!(Boolean::decode(&[2]), None);
    assert_eq!(M(u32::MAX - 1).times(M(1)), M::zero());
}

#[test]
fn unsupported_cycle_is_not_a_least_solution() {
    let rules = [ProductRule::new(0, 0, 1)];
    assert_eq!(
        verify(&[M::zero(), M::one()], &rules, &[M(7), M(0)], LIMITS).unwrap_err(),
        Error::Claim
    );
    let mut state = verify(&[M(7), M(0)], &rules, &[M(7), M(0)], LIMITS).unwrap();
    // Retraction cannot leave a self-supported cost behind.
    assert_eq!(
        state.replace_input(0, 0, M(7), M::zero(), &[M(7), M(0)]),
        Err(Error::Claim)
    );
    assert_eq!(state.sequence(), 0);
    assert_eq!(state.inputs(), &[M(7), M(0)]);
    state
        .replace_input(0, 0, M(7), M::zero(), &[M::zero(), M(0)])
        .unwrap();
    assert_eq!(state.sequence(), 1);
    assert_eq!(
        state.replace_input(0, 0, M::zero(), M(1), &[M(1), M(0)]),
        Err(Error::Stale)
    );
}

#[test]
fn a_value_too_large_for_the_carrier_is_refused() {
    let rules = [ProductRule::new(2, 0, 1)];
    let half = 1 << 31;
    let hidden = [M(half), M(half - 1), M::zero()];
    assert_eq!(
        verify(&hidden, &rules, &hidden, LIMITS).unwrap_err(),
        Error::Saturated(2)
    );
    let inputs = [M(half), M(half - 2), M::zero()];
    let claim = [M(half), M(half - 2), M(u32::MAX - 1)];
    let mut state = verify(&inputs, &rules, &claim, LIMITS).unwrap();
    assert_eq!(
        state.replace_input(0, 1, M(half - 2), M(half - 1), &hidden),
        Err(Error::Saturated(2))
    );
    assert_eq!(
        (state.sequence(), state.inputs(), state.values()),
        (0, &inputs[..], &claim[..])
    );
    // Without a factor the output is absent, which the claim may say.
    let absent = [M(half), M::zero(), M::zero()];
    state
        .replace_input(0, 1, M(half - 2), M::zero(), &absent)
        .unwrap();
}

#[test]
fn nonlinear_cross_term_and_budget_rejection() {
    let rules = [ProductRule::new(1, 0, 0), ProductRule::new(2, 1, 1)];
    let mut state = verify(
        &[M(8), M::zero(), M::zero()],
        &rules,
        &[M(8), M(16), M(32)],
        LIMITS,
    )
    .unwrap();
    state
        .replace_input(0, 0, M(8), M(3), &[M(3), M(6), M(12)])
        .unwrap();
    state
        .replace_input(1, 0, M(3), M(9), &[M(9), M(18), M(36)])
        .unwrap();
    let short = Limits {
        max_rounds: 1,
        ..LIMITS
    };
    assert_eq!(
        verify(
            &[M(8), M::zero(), M::zero()],
            &rules,
            &[M(8), M(16), M(32)],
            short
        )
        .unwrap_err(),
        Error::Budget
    );
    assert_eq!(
        verify(&[M(0)], &[ProductRule::new(0, 1, 0)], &[M(0)], LIMITS).unwrap_err(),
        Error::Shape
    );
    assert_eq!(verify(&[M(0)], &[], &[], LIMITS).unwrap_err(), Error::Shape);
    assert_eq!(
        verify(
            &[M(0)],
            &[],
            &[M(0)],
            Limits {
                max_variables: 0,
                ..LIMITS
            }
        )
        .unwrap_err(),
        Error::Budget
    );

    // Initial empty facts converge cheaply; a later insertion can exhaust the
    // same admitted budget and must leave the entire snapshot unchanged.
    let absent = [M::zero(); 3];
    let mut bounded = verify(&absent, &rules, &absent, short).unwrap();
    assert_eq!(
        bounded.replace_input(0, 0, M::zero(), M(8), &[M(8), M(16), M(32)]),
        Err(Error::Budget)
    );
    assert_eq!(bounded.inputs(), &absent);
    assert_eq!(bounded.values(), &absent);
    assert_eq!(bounded.sequence(), 0);
}

#[test]
fn every_two_variable_boolean_graph_and_replacement() {
    // Independent full polynomial iteration; includes repeated factors and cycles.
    fn oracle(inputs: &[Boolean], rules: &[ProductRule]) -> Vec<Boolean> {
        let mut values = vec![Boolean(false); inputs.len()];
        loop {
            let mut next = inputs.to_vec();
            for r in rules {
                next[r.output as usize].0 |=
                    values[r.left as usize].0 && values[r.right as usize].0;
            }
            if next == values {
                return values;
            }
            values = next;
        }
    }
    for mask in 0..256 {
        let rules: Vec<_> = (0..8)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| ProductRule::new(i / 4, (i / 2) % 2, i % 2))
            .collect();
        for bits in 0..4 {
            let inputs = [Boolean(bits & 1 != 0), Boolean(bits & 2 != 0)];
            let claim = oracle(&inputs, &rules);
            let state = verify(&inputs, &rules, &claim, LIMITS).unwrap();
            for i in 0..2 {
                let mut updated = inputs;
                updated[i].0 = !updated[i].0;
                let mut trial = state.clone();
                trial
                    .replace_input(
                        0,
                        i as u32,
                        inputs[i],
                        updated[i],
                        &oracle(&updated, &rules),
                    )
                    .unwrap();
            }
        }
    }
}

#[test]
fn independent_python_min_plus_graph_and_update_oracle() {
    #[derive(serde::Deserialize)]
    struct Update {
        index: u32,
        old: u32,
        new: u32,
        claim: Vec<u32>,
        refused: bool,
    }
    #[derive(serde::Deserialize)]
    struct Case {
        inputs: Vec<u32>,
        rules: Vec<[u32; 3]>,
        claim: Vec<u32>,
        refused: bool,
        updates: Vec<Update>,
    }
    let output = std::process::Command::new("python3")
        .args(["-c", include_str!("composition_graph_oracle.py")])
        .output()
        .expect("Python oracle must run");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let cases: Vec<Case> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(cases.len(), 160);
    let (mut refused, mut accepted) = (0, 0);
    for case in cases {
        let inputs: Vec<_> = case.inputs.into_iter().map(M).collect();
        let rules: Vec<_> = case
            .rules
            .into_iter()
            .map(|[o, l, r]| ProductRule::new(o, l, r))
            .collect();
        let claim: Vec<_> = case.claim.into_iter().map(M).collect();
        let verified = verify(&inputs, &rules, &claim, LIMITS);
        if case.refused {
            assert!(matches!(verified, Err(Error::Saturated(_))));
            refused += 1;
            continue;
        }
        let mut state = verified.unwrap();
        for update in case.updates {
            let seq = state.sequence();
            let expected: Vec<_> = update.claim.into_iter().map(M).collect();
            let mut forged = expected.clone();
            forged[0].0 ^= 1;
            let held = state.values().to_vec();
            assert_eq!(
                state.replace_input(seq, update.index, M(update.old), M(update.new), &forged),
                Err(Error::Claim)
            );
            assert_eq!(state.values(), held);
            assert_eq!(state.sequence(), seq);
            let outcome =
                state.replace_input(seq, update.index, M(update.old), M(update.new), &expected);
            if update.refused {
                assert!(matches!(outcome, Err(Error::Saturated(_))));
                assert_eq!((state.sequence(), state.values()), (seq, &held[..]));
                refused += 1;
            } else {
                outcome.unwrap();
                assert_eq!(state.values(), expected);
                accepted += 1;
            }
        }
    }
    assert!(refused > 20 && accepted > 1000, "{refused} {accepted}");
}
