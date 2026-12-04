use super::*;
use crate::verify::verify_result;

fn var(name: &str) -> TermDef {
    TermDef::Var {
        name: name.to_string(),
    }
}

fn app(name: &str, func: &str, args: Vec<u32>) -> TermDef {
    TermDef::App {
        name: name.to_string(),
        func: func.to_string(),
        args,
    }
}

fn diff(lhs: u32, rhs: u32, bound: i64) -> Formula {
    Formula::Atom {
        atom: Atom::DiffLe { lhs, rhs, bound },
    }
}

fn eq(lhs: u32, rhs: u32) -> Formula {
    Formula::Atom {
        atom: Atom::Eq { lhs, rhs },
    }
}

fn neq(lhs: u32, rhs: u32) -> Formula {
    Formula::Atom {
        atom: Atom::Neq { lhs, rhs },
    }
}

#[test]
fn array_bounds_with_congruent_len_is_valid_and_verified() {
    // 0: ZERO, 1: i, 2: xs, 3: ys, 4: len(xs), 5: len(ys)
    let vc = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("i"),
            var("xs"),
            var("ys"),
            app("len(xs)", "len", vec![2]),
            app("len(ys)", "len", vec![3]),
        ],
        assumptions: vec![
            diff(0, 1, 0),  // 0 <= i
            diff(1, 4, -1), // i < len(xs)
            eq(2, 3),       // xs == ys
        ],
        goal: Formula::And {
            items: vec![diff(0, 1, 0), diff(1, 5, -1)],
        },
    };
    let res = check_vc(&vc, SolveLimits::default()).expect("check succeeds");
    assert!(matches!(res, CheckResult::Valid { .. }));
    verify_result(&vc, &res).expect("independent verifier accepts valid proof");
}

#[test]
fn off_by_one_bounds_bug_yields_verified_counterexample() {
    // 0: ZERO, 1: i, 2: n
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("i"), var("n")],
        assumptions: vec![
            diff(0, 1, 0), // 0 <= i
            diff(1, 2, 0), // i <= n (off-by-one!)
        ],
        goal: diff(1, 2, -1), // i < n
    };
    let res = check_vc(&vc, SolveLimits::default()).expect("check succeeds");
    match &res {
        CheckResult::Invalid { model, .. } => {
            assert_eq!(model.values[1], model.values[2]);
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
    verify_result(&vc, &res).expect("independent verifier accepts counterexample");
}

#[test]
fn safe_division_nonzero_refinement_is_valid() {
    // (x >= 1 || x <= -1) => x != 0
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("x")],
        assumptions: vec![Formula::Or {
            items: vec![diff(0, 1, -1), diff(1, 0, -1)],
        }],
        goal: neq(1, 0),
    };
    let res = check_vc(&vc, SolveLimits::default()).expect("check succeeds");
    assert!(matches!(res, CheckResult::Valid { .. }));
    verify_result(&vc, &res).expect("verified");
}

#[test]
fn nelson_oppen_contrapositive_congruence_is_valid() {
    // f(a) != f(b) => a != b
    let vc = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("a"),
            var("b"),
            app("f(a)", "f", vec![1]),
            app("f(b)", "f", vec![2]),
        ],
        assumptions: vec![neq(3, 4)],
        goal: neq(1, 2),
    };
    let res = check_vc(&vc, SolveLimits::default()).expect("check succeeds");
    assert!(matches!(res, CheckResult::Valid { .. }));
    verify_result(&vc, &res).expect("verified");
}

#[test]
fn tight_zero_diff_deduces_equality_and_triggers_congruence() {
    // a <= b, b <= a, f(a) < c => f(b) < c
    let vc = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("a"),
            var("b"),
            var("c"),
            app("f(a)", "f", vec![1]),
            app("f(b)", "f", vec![2]),
        ],
        assumptions: vec![diff(1, 2, 0), diff(2, 1, 0), diff(4, 3, -1)],
        goal: diff(5, 3, -1),
    };
    let res = check_vc(&vc, SolveLimits::default()).expect("check succeeds");
    assert!(matches!(res, CheckResult::Valid { .. }));
    verify_result(&vc, &res).expect("verified");
}

#[test]
fn verifier_rejects_tampered_proof_and_incongruent_model() {
    // 0: ZERO, 1: a, 2: b, 3: f(a), 4: f(b)
    let vc = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("a"),
            var("b"),
            app("f(a)", "f", vec![1]),
            app("f(b)", "f", vec![2]),
        ],
        assumptions: vec![eq(1, 2)],
        goal: eq(3, 4),
    };
    let res = check_vc(&vc, SolveLimits::default()).expect("check succeeds");
    verify_result(&vc, &res).expect("valid proof accepted");

    // Tamper 1: fake incongruent model claiming a==b==5 but f(a)==1, f(b)==2.
    let bad_model = CheckResult::Invalid {
        model: ModelCertificate {
            values: vec![0, 5, 5, 1, 2],
        },
        stats: CheckStats::default(),
    };
    assert!(verify_result(&vc, &bad_model).is_err());

    // Tamper 2: bogus cycle with non-negative sum.
    let bad_proof = CheckResult::Valid {
        proof: UnsatProof::NegativeCycle {
            congruences: vec![],
            edges: vec![
                CycleEdge {
                    lhs: 1,
                    rhs: 2,
                    bound: 0,
                },
                CycleEdge {
                    lhs: 2,
                    rhs: 1,
                    bound: 0,
                },
            ],
        },
        stats: CheckStats::default(),
    };
    assert!(verify_result(&vc, &bad_proof).is_err());
}

#[test]
fn idl_workspace_hot_loop_is_allocation_free() {
    let edges = [
        DiffEdge {
            weight: 0,
            lhs: 0,
            rhs: 1,
        },
        DiffEdge {
            weight: -1,
            lhs: 1,
            rhs: 2,
        },
        DiffEdge {
            weight: 0,
            lhs: 2,
            rhs: 0,
        },
    ];
    let mut ws = IdlWorkspace::new(4, 16);
    ws.reserve_edges(edges.len());
    // Warm up once, then assert zero allocations across 100 iterations.
    assert_eq!(ws.solve_idl(&edges), IdlOutcome::NegativeCycle);
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..100 {
            assert_eq!(ws.solve_idl(&edges), IdlOutcome::NegativeCycle);
        }
    });
    assert_eq!(
        events,
        ergodis_test_alloc::AllocationEvents::default(),
        "IdlWorkspace::solve_idl must not allocate"
    );
}
