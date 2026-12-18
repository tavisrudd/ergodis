use super::*;

fn x_vc(assumptions: Vec<Formula>) -> RefinementVc {
    RefinementVc {
        terms: vec![TermDef::Zero, TermDef::Var { name: "x".into() }],
        assumptions,
        goal: Formula::False,
    }
}

#[test]
fn public_entry_points_validate_their_input() {
    // `3 * MAX * x <= 0` is false at `x = MAX`, but the sum of the three
    // products wraps `i128` to a negative value. Validation refuses the
    // coefficients before any evaluation.
    let vc = x_vc(vec![Formula::Atom {
        atom: Atom::LinearLe {
            terms: vec![(1, i64::MAX), (1, i64::MAX), (1, i64::MAX)],
            bound: 0,
        },
    }]);
    let model = ModelCertificate::narrow(vec![0, i64::MAX]);
    assert!(verify_model(&vc, &model).is_err());
    // A term index past the terms is refused, not read out of bounds.
    let vc = x_vc(vec![Formula::Atom {
        atom: Atom::DiffLe {
            lhs: 7,
            rhs: 0,
            bound: 0,
        },
    }]);
    assert!(verify_model(&vc, &ModelCertificate::narrow(vec![0, 0])).is_err());
    let proof = UnsatProof::Farkas {
        congruences: Vec::new(),
        terms: Vec::new(),
    };
    assert!(verify_unsat(&vc, &proof).is_err());
}

#[test]
fn wide_model_values_are_checked_exactly() {
    // x - 2^32 * p <= 0 and p - 2^32 * q <= 0 with q = 2^39: x = 2^103 is a
    // model, and x = 2^103 + 1 is not.
    let terms = vec![
        TermDef::Zero,
        TermDef::Var { name: "x".into() },
        TermDef::Var { name: "p".into() },
        TermDef::Var { name: "q".into() },
    ];
    let le = |terms, bound| Formula::Atom {
        atom: Atom::LinearLe { terms, bound },
    };
    let vc = RefinementVc {
        terms,
        assumptions: vec![
            le(vec![(1, 1), (2, -(1 << 32))], 0),
            le(vec![(2, 1), (3, -(1 << 32))], 0),
            le(vec![(3, 1)], 1 << 39),
            le(vec![(3, -1)], -(1 << 39)),
        ],
        goal: Formula::False,
    };
    let two = |power: u32| BigInt::from(2).pow(power);
    let wide = |x: BigInt| ModelCertificate {
        values: vec![0, 0, 0, 1 << 39],
        wide: vec![(1, x), (2, two(71))],
    };
    assert!(verify_model(&vc, &wide(two(103))).is_ok());
    assert!(verify_model(&vc, &wide(two(103) + 1)).is_err());
    // A wide entry must replace a 0, be in term order and not fit i64.
    let mut model = wide(two(103));
    model.values[1] = 5;
    assert!(verify_model(&vc, &model).is_err());
    let mut model = wide(two(103));
    model.wide.swap(0, 1);
    assert!(verify_model(&vc, &model).is_err());
    let narrow = ModelCertificate {
        values: vec![0, 0],
        wide: vec![(1, BigInt::from(1u64 << 40))],
    };
    assert!(verify_model(&x_vc(Vec::new()), &narrow).is_err());
}

#[test]
fn wide_model_values_are_written_as_decimal_text() {
    let model = ModelCertificate {
        values: vec![0, 0],
        wide: vec![(1, -BigInt::from(2).pow(64))],
    };
    let text = serde_json::to_string(&model).unwrap();
    assert_eq!(
        text,
        r#"{"values":[0,0],"wide":[[1,"-18446744073709551616"]]}"#
    );
    assert_eq!(
        serde_json::from_str::<ModelCertificate>(&text).unwrap(),
        model
    );
    let narrow = ModelCertificate::narrow(vec![0, 3]);
    assert_eq!(
        serde_json::to_string(&narrow).unwrap(),
        r#"{"values":[0,3]}"#
    );
}
