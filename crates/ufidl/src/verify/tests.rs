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
    let model = ModelCertificate {
        values: vec![0, i64::MAX],
    };
    assert!(verify_model(&vc, &model).is_err());
    // A term index past the terms is refused, not read out of bounds.
    let vc = x_vc(vec![Formula::Atom {
        atom: Atom::DiffLe {
            lhs: 7,
            rhs: 0,
            bound: 0,
        },
    }]);
    assert!(verify_model(&vc, &ModelCertificate { values: vec![0, 0] }).is_err());
    let proof = UnsatProof::Farkas {
        congruences: Vec::new(),
        terms: Vec::new(),
    };
    assert!(verify_unsat(&vc, &proof).is_err());
}
