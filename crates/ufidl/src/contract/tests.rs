use super::*;

#[test]
fn dropping_a_deep_formula_does_not_recurse() {
    let f = std::thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(|| {
            let mut f = Formula::True;
            for k in 0..1_000_000 {
                f = if k % 3 == 0 {
                    Formula::Not { inner: Box::new(f) }
                } else if k % 3 == 1 {
                    Formula::And {
                        items: vec![f, Formula::False],
                    }
                } else {
                    Formula::Implies {
                        lhs: Box::new(Formula::False),
                        rhs: Box::new(f),
                    }
                };
            }
            drop(f);
        })
        .expect("thread");
    f.join().expect("no stack overflow");
}

fn vc_over(n_vars: usize, assumptions: Vec<Formula>) -> RefinementVc {
    let mut terms = vec![TermDef::Zero];
    terms.extend((1..=n_vars).map(|i| TermDef::Var {
        name: format!("x{i}"),
    }));
    RefinementVc {
        terms,
        assumptions,
        goal: Formula::False,
    }
}

#[test]
fn term_and_node_limits_admit_their_bound_and_refuse_one_more() {
    // `assumptions` hold two nodes, the goal one: three in all.
    let two = vec![Formula::And {
        items: vec![Formula::True],
    }];
    let vc = vc_over(3, two);
    assert!(vc.validated_within(4, 3).is_ok());
    assert!(vc.validated_within(3, 3).is_err());
    assert!(vc.validated_within(4, 2).is_err());
    assert_eq!(MAX_TERMS, 1 << 24);
    assert_eq!(MAX_FORMULA_NODES, 1 << 24);
}

#[test]
fn formula_depth_is_limited() {
    let nest = |depth: usize| {
        let mut f = Formula::True;
        for _ in 1..depth {
            f = Formula::Not { inner: Box::new(f) };
        }
        f
    };
    let at = move |depth| RefinementVc {
        terms: vec![TermDef::Zero],
        assumptions: Vec::new(),
        goal: nest(depth),
    };
    // Solving and checking recurse over the formula too.
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            let vc = at(MAX_FORMULA_DEPTH);
            let res = crate::check_vc_cdcl(&vc, crate::SolveLimits::default()).expect("solved");
            crate::verify_result(&vc, &res).expect("verified");
            assert!(at(MAX_FORMULA_DEPTH + 1).validate().is_err());
        })
        .expect("thread")
        .join()
        .expect("no stack overflow");
}

#[test]
fn coefficient_magnitudes_are_limited_by_their_sum() {
    let half = (MAX_COEFF_SUM / 2) as i64;
    let le = |terms: Vec<(u32, i64)>| {
        vc_over(
            2,
            vec![Formula::Atom {
                atom: Atom::LinearLe { terms, bound: 0 },
            }],
        )
    };
    // At the limit, with a wide constraint and large coefficients.
    assert!(le(vec![(1, half), (2, -half)]).validate().is_ok());
    assert!(le(vec![(1, 1); 600]).validate().is_ok());
    let size = le(vec![(1, 1); 600]).validated_size().expect("valid");
    assert_eq!(size.linear_entries, 600);
    // One past it, and coefficients whose magnitudes overflow `u64`.
    assert!(le(vec![(1, half), (2, -half - 1)]).validate().is_err());
    assert!(le(vec![(1, i64::MIN), (2, i64::MIN)]).validate().is_err());
    // Merging the duplicate terms of a valid constraint stays exact.
    let merged = canonicalize_linear(&[(1, half), (1, half)]).expect("fits");
    assert_eq!(merged, vec![(1, 2 * half)]);
}

#[test]
fn farkas_multipliers_serialize_as_decimal_strings_in_lowest_terms() {
    let term = FarkasTerm {
        terms: vec![(1, -2)],
        bound: 3,
        multiplier: ExactRat::from_ratio_i128(3, 2),
    };
    let json = r#"{"terms":[[1,-2]],"bound":3,"num":"3","den":"2"}"#;
    assert_eq!(serde_json::to_string(&term).unwrap(), json);
    let unreduced = r#"{"terms":[[1,-2]],"bound":3,"num":"6","den":"4"}"#;
    assert_eq!(serde_json::from_str::<FarkasTerm>(unreduced).unwrap(), term);
    let json_of = |num: &str, den: &str| {
        format!(r#"{{"terms":[[1,-2]],"bound":3,"num":"{num}","den":"{den}"}}"#)
    };
    let bad = [
        ("1", "0"),
        ("1", "-2"),
        ("x", "1"),
        ("1", "y"),
        ("", "1"),
        ("1", ""),
    ];
    for (num, den) in bad {
        let bad = json_of(num, den);
        assert!(serde_json::from_str::<FarkasTerm>(&bad).is_err(), "{bad}");
    }
    // Past 64 bits and negative values come back byte for byte.
    for (num, den) in [
        ("1180591620717411303425", "2"),
        ("-5", "36893488147419103232"),
    ] {
        let json = json_of(num, den);
        let term: FarkasTerm = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&term).unwrap(), json);
    }
    // A sign or leading zeros are read and written in canonical form.
    for (num, canonical) in [("+3", "3"), ("007", "7")] {
        let term: FarkasTerm = serde_json::from_str(&json_of(num, "1")).unwrap();
        assert_eq!(
            serde_json::to_string(&term).unwrap(),
            json_of(canonical, "1")
        );
    }
}
