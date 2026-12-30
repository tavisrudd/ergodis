use super::*;
use crate::rat::ExactRat;
use crate::test_cnf::XorShift;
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

fn lin(terms: Vec<(u32, i64)>, bound: i64) -> Formula {
    Formula::Atom {
        atom: Atom::LinearLe { terms, bound },
    }
}

fn lin_eq(terms: Vec<(u32, i64)>, rhs: i64) -> Formula {
    let neg: Vec<(u32, i64)> = terms.iter().map(|&(t, c)| (t, -c)).collect();
    Formula::And {
        items: vec![lin(terms, rhs), lin(neg, -rhs)],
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
        model: ModelCertificate::narrow(vec![0, 5, 5, 1, 2]),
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
fn uflia_append_length_preservation_is_valid_and_verified() {
    // 0: ZERO, 1: xs, 2: ys, 3: append(xs, ys), 4: len(xs), 5: len(ys), 6: len(append(xs, ys))
    let vc = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("xs"),
            var("ys"),
            app("append(xs, ys)", "append", vec![1, 2]),
            app("len(xs)", "len", vec![1]),
            app("len(ys)", "len", vec![2]),
            app("len(append(xs, ys))", "len", vec![3]),
        ],
        assumptions: vec![
            diff(0, 4, -1),                            // len(xs) >= 1
            diff(0, 5, -1),                            // len(ys) >= 1
            lin_eq(vec![(6, 1), (4, -1), (5, -1)], 0), // len(append) == len(xs) + len(ys)
        ],
        goal: diff(0, 6, -2), // len(append) >= 2
    };
    let res = check_vc(&vc, SolveLimits::default()).expect("check succeeds");
    assert!(matches!(res, CheckResult::Valid { .. }), "got {res:?}");
    verify_result(&vc, &res).expect("independent verifier accepts Farkas proof");
}

#[test]
fn uflia_binary_search_midpoint_bounds_are_valid_and_verified() {
    // 0: ZERO, 1: lo, 2: hi, 3: mid
    // lo <= hi, 2*mid <= lo + hi, lo + hi <= 2*mid + 1 => lo <= mid && mid <= hi
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("lo"), var("hi"), var("mid")],
        assumptions: vec![
            diff(0, 1, 0),                          // 0 <= lo
            diff(1, 2, 0),                          // lo <= hi
            lin(vec![(3, 2), (1, -1), (2, -1)], 0), // 2*mid - lo - hi <= 0
            lin(vec![(1, 1), (2, 1), (3, -2)], 1),  // lo + hi - 2*mid <= 1
        ],
        goal: Formula::And {
            items: vec![diff(1, 3, 0), diff(3, 2, 0)],
        },
    };
    let res = check_vc(&vc, SolveLimits::default()).expect("check succeeds");
    assert!(matches!(res, CheckResult::Valid { .. }), "got {res:?}");
    verify_result(&vc, &res).expect("independent verifier accepts midpoint proof");
}

#[test]
fn uflia_integer_parity_infeasibility_is_valid_and_verified() {
    // 2*x - 2*y == 1 => False (solved immediately via GCD tightening + Farkas)
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("x"), var("y")],
        assumptions: vec![lin_eq(vec![(1, 2), (2, -2)], 1)],
        goal: Formula::False,
    };
    let res = check_vc(&vc, SolveLimits::default()).expect("check succeeds");
    assert!(matches!(res, CheckResult::Valid { .. }), "got {res:?}");
    verify_result(&vc, &res).expect("independent verifier accepts GCD-tightened Farkas proof");
}

#[test]
fn uflia_branch_and_bound_forces_unique_integer_point() {
    // 2*x + 3*y == 5, 0 <= x <= 1, 0 <= y <= 1 => x == 1 && y == 1
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("x"), var("y")],
        assumptions: vec![
            lin_eq(vec![(1, 2), (2, 3)], 5),
            diff(0, 1, 0),
            diff(1, 0, 1),
            diff(0, 2, 0),
            diff(2, 0, 1),
        ],
        goal: Formula::And {
            items: vec![eq(1, 1), diff(0, 1, -1), diff(0, 2, -1)],
        },
    };
    let res = check_vc(&vc, SolveLimits::default()).expect("check succeeds");
    assert!(matches!(res, CheckResult::Valid { .. }), "got {res:?}");
    verify_result(&vc, &res).expect("independent verifier accepts B&B proof");
}

#[test]
fn uflia_invalid_linear_vc_yields_verified_integer_counterexample() {
    // 2*x + y <= 10, x >= 0, y >= 0 => x <= 4 (FALSE: x=5, y=0)
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("x"), var("y")],
        assumptions: vec![lin(vec![(1, 2), (2, 1)], 10), diff(0, 1, 0), diff(0, 2, 0)],
        goal: diff(1, 0, 4),
    };
    let res = check_vc(&vc, SolveLimits::default()).expect("check succeeds");
    match &res {
        CheckResult::Invalid { model, .. } => {
            assert_eq!(model.values[1], 5);
            assert_eq!(model.values[2], 0);
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
    verify_result(&vc, &res).expect("independent verifier accepts counterexample");
}

#[test]
fn verifier_rejects_tampered_farkas_proof() {
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("x")],
        assumptions: vec![lin(vec![(1, 1)], 0)],
        goal: lin(vec![(1, 1)], 1),
    };
    // Non-canceling variable in Farkas proof must be rejected.
    let bad = CheckResult::Valid {
        proof: UnsatProof::Farkas {
            congruences: vec![],
            terms: vec![FarkasTerm {
                terms: vec![(1, 1)],
                bound: 0,
                multiplier: ExactRat::ONE,
            }],
        },
        stats: CheckStats::default(),
    };
    assert!(verify_result(&vc, &bad).is_err());
}

#[test]
fn differential_fuzz_200_random_uflia_vcs_all_independently_verified() {
    let mut rng = XorShift(0x5EED_CAFE_1602_BEEF);
    let mut next_u64 = || rng.next_u64();

    let mut valid_count = 0usize;
    let mut invalid_count = 0usize;

    for _ in 0..200 {
        // 3 integer vars (1, 2, 3) plus 1 measure f(x1) at 4 and f(x2) at 5.
        let terms = vec![
            TermDef::Zero,
            var("x"),
            var("y"),
            var("z"),
            app("f(x)", "f", vec![1]),
            app("f(y)", "f", vec![2]),
        ];
        // Bound variables to [-4, 4] so every random VC is bounded and decidable quickly,
        // and add 3-5 random linear constraints + occasional EUF equality.
        let mut assumptions = vec![
            diff(0, 1, 4),
            diff(1, 0, 4),
            diff(0, 2, 4),
            diff(2, 0, 4),
            diff(0, 3, 4),
            diff(3, 0, 4),
        ];
        let n_extra = 2 + (next_u64() % 4) as usize;
        for _ in 0..n_extra {
            if next_u64() % 5 == 0 {
                assumptions.push(eq(1, 2));
            } else {
                let c1 = (next_u64() % 7) as i64 - 3;
                let c2 = (next_u64() % 7) as i64 - 3;
                let c3 = (next_u64() % 5) as i64 - 2;
                let rhs = (next_u64() % 17) as i64 - 8;
                assumptions.push(lin(vec![(1, c1), (2, c2), (3, c3)], rhs));
            }
        }
        let g1 = (next_u64() % 5) as i64 - 2;
        let g2 = (next_u64() % 5) as i64 - 2;
        let grhs = (next_u64() % 11) as i64 - 5;
        let goal = if next_u64() % 4 == 0 {
            eq(4, 5)
        } else {
            lin(vec![(1, g1), (2, g2)], grhs)
        };

        let vc = RefinementVc {
            terms,
            assumptions,
            goal,
        };
        let res = check_vc(&vc, SolveLimits::default()).expect("valid VC");
        match &res {
            CheckResult::Valid { .. } => {
                valid_count += 1;
                verify_result(&vc, &res).expect("Farkas/B&B proof must verify");
            }
            CheckResult::Invalid { .. } => {
                invalid_count += 1;
                verify_result(&vc, &res).expect("counterexample model must verify");
            }
            CheckResult::BudgetExceeded { .. } => {
                panic!("Bounded 3-var VC should not exceed default budget");
            }
        }
    }
    assert!(valid_count > 20 && invalid_count > 20);
}

#[test]
#[ignore = "Manual release timing harness for the 6 Liquid VC workloads"]
fn bench_six_liquid_workloads() {
    use std::time::Instant;

    let run_bench = |name: &str, vc: &RefinementVc, iters: usize| {
        let res0 = check_vc(vc, SolveLimits::default()).expect("check succeeds");
        verify_result(vc, &res0).expect("verify succeeds");
        let mut solve_us = Vec::with_capacity(iters);
        let mut verify_us = Vec::with_capacity(iters);
        for _ in 0..iters {
            let t0 = Instant::now();
            let r = check_vc(vc, SolveLimits::default()).expect("check");
            let t1 = Instant::now();
            verify_result(vc, &r).expect("verify");
            let t2 = Instant::now();
            solve_us.push(t1.duration_since(t0).as_nanos() as f64 / 1000.0);
            verify_us.push(t2.duration_since(t1).as_nanos() as f64 / 1000.0);
        }
        solve_us.sort_by(|a, b| a.total_cmp(b));
        verify_us.sort_by(|a, b| a.total_cmp(b));
        let s_med = solve_us[iters / 2];
        let v_med = verify_us[iters / 2];
        println!(
            "{name:28}  solve_med={s_med:7.2} us  verify_med={v_med:7.2} us  total={:7.2} us",
            s_med + v_med
        );
    };

    // 1. bounds_congruent_len
    let vc1 = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("i"),
            var("xs"),
            var("ys"),
            app("len(xs)", "len", vec![2]),
            app("len(ys)", "len", vec![3]),
        ],
        assumptions: vec![diff(0, 1, 0), diff(1, 4, -1), eq(2, 3)],
        goal: Formula::And {
            items: vec![diff(0, 1, 0), diff(1, 5, -1)],
        },
    };
    run_bench("bounds_congruent_len", &vc1, 500);

    // 2. bounds_chain_50
    let mut terms2 = vec![TermDef::Zero];
    for k in 0..50 {
        terms2.push(var(&format!("x{k}")));
    }
    terms2.push(var("n")); // id 51
    let mut assumps2 = vec![diff(0, 1, 0)];
    for k in 1..50 {
        assumps2.push(diff(k, k + 1, 0));
    }
    assumps2.push(diff(50, 51, -1));
    let vc2 = RefinementVc {
        terms: terms2,
        assumptions: assumps2,
        goal: Formula::And {
            items: vec![diff(0, 50, 0), diff(50, 51, -1)],
        },
    };
    run_bench("bounds_chain_50", &vc2, 200);

    // 3. append_length
    let vc3 = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("xs"),
            var("ys"),
            app("append(xs, ys)", "append", vec![1, 2]),
            app("len(xs)", "len", vec![1]),
            app("len(ys)", "len", vec![2]),
            app("len(append(xs, ys))", "len", vec![3]),
        ],
        assumptions: vec![
            diff(0, 4, -1),
            diff(0, 5, -1),
            lin_eq(vec![(6, 1), (4, -1), (5, -1)], 0),
        ],
        goal: diff(0, 6, -2),
    };
    run_bench("append_length", &vc3, 500);

    // 4. binary_search_midpoint
    let vc4 = RefinementVc {
        terms: vec![TermDef::Zero, var("lo"), var("hi"), var("mid")],
        assumptions: vec![
            diff(0, 1, 0),
            diff(1, 2, 0),
            lin(vec![(3, 2), (1, -1), (2, -1)], 0),
            lin(vec![(1, 1), (2, 1), (3, -2)], 1),
        ],
        goal: Formula::And {
            items: vec![diff(1, 3, 0), diff(3, 2, 0)],
        },
    };
    run_bench("binary_search_midpoint", &vc4, 500);

    // 5. ledger_conservation_fee
    // 1:ba, 2:bb, 3:amt, 4:fee, 5:ba2, 6:bb2, 7:net
    let vc5 = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("ba"),
            var("bb"),
            var("amt"),
            var("fee"),
            var("ba2"),
            var("bb2"),
            var("net"),
        ],
        assumptions: vec![
            diff(0, 1, 0),
            diff(0, 2, 0),
            diff(0, 3, 0),
            diff(3, 1, 0),
            diff(0, 4, 0),
            lin(vec![(4, 2), (3, -1)], 0),
            lin_eq(vec![(5, 1), (1, -1), (3, 1)], 0),
            lin_eq(vec![(6, 1), (2, -1), (3, -1)], 0),
            lin_eq(vec![(7, 1), (3, -1), (4, 1)], 0),
        ],
        goal: Formula::And {
            items: vec![
                lin_eq(vec![(5, 1), (6, 1), (1, -1), (2, -1)], 0),
                diff(0, 5, 0),
                diff(0, 6, 0),
                diff(4, 7, 0),
            ],
        },
    };
    run_bench("ledger_conservation_fee", &vc5, 500);

    // 6. branch_and_bound_2x_3y
    let vc6 = RefinementVc {
        terms: vec![TermDef::Zero, var("x"), var("y")],
        assumptions: vec![
            lin_eq(vec![(1, 2), (2, 3)], 5),
            diff(0, 1, 0),
            diff(1, 0, 1),
            diff(0, 2, 0),
            diff(2, 0, 1),
        ],
        goal: Formula::And {
            items: vec![diff(0, 1, -1), diff(1, 0, 1), diff(0, 2, -1), diff(2, 0, 1)],
        },
    };
    run_bench("branch_and_bound_2x_3y", &vc6, 500);
}

#[test]
fn governed_limits_set_no_deadline_for_an_unrepresentable_timeout() {
    let limits = SolveLimits::governed_with(None, Some(std::time::Duration::MAX));
    assert_eq!(limits.deadline, None);
    let limits = SolveLimits::governed_with(None, Some(std::time::Duration::from_secs(1)));
    assert!(limits.deadline.is_some());
}

/// Whether `edges`, each `lhs - rhs <= bound` over terms below `n`, have
/// a negative cycle, by Bellman-Ford from a virtual source.
fn negative_cycle_exists(n: usize, edges: &[(u32, u32, i64)]) -> bool {
    let mut d = vec![0i64; n];
    for _ in 0..=n {
        let mut changed = false;
        for &(lhs, rhs, bound) in edges {
            if d[rhs as usize] + bound < d[lhs as usize] {
                d[lhs as usize] = d[rhs as usize] + bound;
                changed = true;
            }
        }
        if !changed {
            return false;
        }
    }
    true
}

/// `check_vc` on the conjunction of `edges` over `n` terms, verified, and
/// whether it found them unsatisfiable.
fn decide_differences(n: usize, edges: &[(u32, u32, i64)]) -> bool {
    let mut terms = vec![TermDef::Zero];
    terms.extend((1..n).map(|i| var(&format!("x{i}"))));
    let vc = RefinementVc {
        terms,
        assumptions: edges.iter().map(|&(l, r, b)| diff(l, r, b)).collect(),
        goal: Formula::False,
    };
    let limits = SolveLimits::governed(None);
    let res = check_vc(&vc, limits).expect("check succeeds");
    verify_result(&vc, &res).expect("the answer verifies");
    match res {
        CheckResult::Valid { .. } => true,
        CheckResult::Invalid { .. } => false,
        CheckResult::BudgetExceeded { .. } => panic!("no budget runs out on {edges:?}"),
    }
}

#[test]
fn long_cycles_of_differences_get_verified_certificates() {
    // All edges negative: the search closes the cycle by a back edge.
    let n = 400;
    let mut edges: Vec<_> = (1..n as u32 - 1).map(|i| (i + 1, i, -1)).collect();
    edges.push((1, n as u32 - 1, -1));
    assert!(decide_differences(n, &edges));
    // Steps that alternate up and down, so that not every reduced cost is
    // negative: the cycle shows among the parent edges.
    let mut edges: Vec<_> = (1..n as u32 - 1)
        .map(|i| (i + 1, i, if i % 2 == 0 { 1 } else { -2 }))
        .collect();
    edges.push((1, n as u32 - 1, 0));
    assert!(decide_differences(n, &edges));
    // The same cycle loosened by its weight is satisfiable.
    let weight: i64 = edges.iter().map(|e| e.2).sum();
    edges.last_mut().expect("an edge").2 -= weight;
    assert!(!decide_differences(n, &edges));
}

#[test]
fn random_differences_agree_with_bellman_ford() {
    let mut rng = XorShift(0xd1b5_4a32_d192_ed03);
    let (mut unsat, mut sat) = (0, 0);
    for _ in 0..300 {
        let n = 3 + rng.below(30) as usize;
        let m = rng.below(3 * n as u64) as usize;
        let edges: Vec<_> = (0..m)
            .map(|_| {
                let lhs = rng.below(n as u64) as u32;
                let rhs = rng.below(n as u64) as u32;
                (lhs, rhs, rng.below(9) as i64 - 4)
            })
            .filter(|&(l, r, _)| l != r)
            .collect();
        let found = decide_differences(n, &edges);
        assert_eq!(found, negative_cycle_exists(n, &edges), "{edges:?}");
        if found {
            unsat += 1;
        } else {
            sat += 1;
        }
    }
    assert!(unsat > 50 && sat > 50, "{unsat} unsat, {sat} sat");
}
