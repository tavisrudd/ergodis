use super::*;
use crate::contract::{Formula, TermDef};
use crate::test_cnf::{random_cnf, XorShift};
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

fn lin(terms: Vec<(u32, i64)>, bound: i64) -> Formula {
    Formula::Atom {
        atom: Atom::LinearLe { terms, bound },
    }
}

#[test]
fn cdcl_avoids_exponential_blowup_on_12_branch_shared_theory_conflict() {
    // 12 independent Boolean disjunctions (2^12 = 4096 paths) plus a shared 2-literal
    // contradiction `x >= 1 /\ x <= 0` that only needs 1 theory-conflict lemma!
    let mut terms = vec![TermDef::Zero, var("x")];
    for k in 0..12 {
        terms.push(var(&format!("b{k}")));
    }
    let mut assumptions = vec![diff(0, 1, -1), diff(1, 0, 0)]; // x >= 1, x <= 0
    for k in 0..12 {
        let bk = (k + 2) as u32;
        assumptions.push(Formula::Or {
            items: vec![diff(bk, 0, 0), diff(0, bk, -1)],
        });
    }
    let vc = RefinementVc {
        terms,
        assumptions,
        goal: Formula::False,
    };
    let res = check_vc_cdcl(&vc, SolveLimits::default()).expect("cdcl succeeds");
    match &res {
        CheckResult::Valid { stats, .. } => {
            assert!(
                stats.idl_runs <= 4,
                "CDCL(T) should learn the 2-literal conflict in <= 4 IDL runs, got {}",
                stats.idl_runs
            );
        }
        other => panic!("expected Valid, got {other:?}"),
    }
    verify_result(&vc, &res).expect("theory lemmas verified");
}

#[test]
fn cdcl_handles_uflia_append_midpoint_and_counterexample() {
    // Append length: len(xs) >= 1, len(ys) >= 1, len(append) == len(xs) + len(ys) => len(append) >= 2
    let vc_valid = RefinementVc {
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
            lin(vec![(6, 1), (4, -1), (5, -1)], 0),
            lin(vec![(6, -1), (4, 1), (5, 1)], 0),
        ],
        goal: diff(0, 6, -2),
    };
    let r1 = check_vc_cdcl(&vc_valid, SolveLimits::default()).expect("cdcl valid");
    assert!(matches!(r1, CheckResult::Valid { .. }));
    verify_result(&vc_valid, &r1).expect("verified");

    // Invalid VC: 2*x + y <= 10, x >= 0, y >= 0 => x <= 4
    let vc_invalid = RefinementVc {
        terms: vec![TermDef::Zero, var("x"), var("y")],
        assumptions: vec![lin(vec![(1, 2), (2, 1)], 10), diff(0, 1, 0), diff(0, 2, 0)],
        goal: diff(1, 0, 4),
    };
    let r2 = check_vc_cdcl(&vc_invalid, SolveLimits::default()).expect("cdcl invalid");
    assert!(matches!(r2, CheckResult::Invalid { .. }));
    verify_result(&vc_invalid, &r2).expect("counterexample verified");
}

#[test]
fn watched_propagation_is_allocation_free_and_complete() {
    // Implication chain x0 -> x1 -> ... -> x63 plus (!x63 | !x0 | x64) and a
    // ternary clause per step, so watches move as the chain fires.
    let n = 66u32;
    let mut cdcl = CdclState::new(n as usize);
    for v in 0..63 {
        cdcl.add_clause(vec![lit_neg(v), lit_pos(v + 1)])
            .expect("clause");
        cdcl.add_clause(vec![lit_neg(v), lit_pos(65), lit_pos(v + 1)])
            .expect("clause");
    }
    cdcl.add_clause(vec![lit_neg(63), lit_neg(0), lit_pos(64)])
        .expect("clause");
    let round = |cdcl: &mut CdclState| {
        cdcl.trail_lim.push(cdcl.trail.len());
        cdcl.enqueue(lit_pos(0), None);
        assert_eq!(cdcl.propagate(), None);
        assert_eq!(lit_val(&cdcl.assigns, lit_pos(64)), 1, "chain reaches x64");
        cdcl.backjump(0);
    };
    round(&mut cdcl);
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..100 {
            round(&mut cdcl);
        }
    });
    assert_eq!(
        events,
        ergodis_test_alloc::AllocationEvents::default(),
        "CdclState::propagate must not allocate"
    );
}

#[test]
fn attaching_a_falsified_clause_reports_a_conflict() {
    let mut cdcl = CdclState::new(2);
    cdcl.add_clause(vec![lit_neg(0)]).expect("unit");
    cdcl.add_clause(vec![lit_neg(1)]).expect("unit");
    assert_eq!(cdcl.propagate(), None);
    let idx = cdcl
        .add_clause(vec![lit_pos(0), lit_pos(1)])
        .expect("stored");
    assert_eq!(cdcl.propagate(), Some(idx));
}

fn satisfies(assigns: &[i8], clauses: &[Vec<Lit>]) -> bool {
    clauses
        .iter()
        .all(|c| c.iter().any(|&l| lit_val(assigns, l) > 0))
}

fn brute_force_sat(n: u32, clauses: &[Vec<Lit>]) -> bool {
    (0u32..1 << n).any(|bits| {
        let assigns: Vec<i8> = (0..n)
            .map(|v| if bits >> v & 1 == 1 { 1 } else { -1 })
            .collect();
        satisfies(&assigns, clauses)
    })
}

/// Drive the Boolean core alone, adding the `late` clauses one at a time at
/// random decision levels as the theory loop does with blocking clauses.
fn cdcl_sat(n: u32, early: &[Vec<Lit>], late: &[Vec<Lit>], rng: &mut XorShift) -> Option<Vec<i8>> {
    let mut s = CdclState::new(n as usize);
    for c in early {
        s.add_clause(c.clone()).ok()?;
    }
    let mut late = late.iter();
    loop {
        if let Some(confl) = s.propagate() {
            if s.decision_level() == 0 {
                return None;
            }
            let (learned, bj) = s.analyze(confl);
            s.backjump(bj);
            s.add_learned(learned);
            continue;
        }
        let complete = s.assigns.iter().all(|&a| a != 0);
        if (complete || (s.decision_level() > 0 && rng.below(3) == 0)) && late.len() > 0 {
            let c = late.next().expect("late clause").clone();
            // A clause false under the trail is added after backjumping below
            // its highest level, as for a theory blocking clause.
            if c.iter().all(|&l| lit_val(&s.assigns, l) < 0) {
                let max = c
                    .iter()
                    .map(|&l| s.levels[lit_var(l) as usize])
                    .max()
                    .unwrap_or(0);
                if max == 0 {
                    return None;
                }
                s.backjump(max - 1);
            }
            s.add_clause(c).ok()?;
            continue;
        }
        if complete {
            return Some(s.assigns.clone());
        }
        let var = lit_var(s.pick_branch_lit().expect("unassigned variable"));
        s.trail_lim.push(s.trail.len());
        let lit = if rng.below(2) == 0 {
            lit_pos(var)
        } else {
            lit_neg(var)
        };
        s.enqueue(lit, None);
    }
}

#[test]
fn boolean_core_agrees_with_brute_force_on_random_cnf() {
    let mut rng = XorShift(0x9e37_79b9_7f4a_7c15);
    for round in 0..3000 {
        let (n, clauses) = random_cnf(&mut rng);
        let m = clauses.len();
        let split = rng.below(m as u64 + 1) as usize;
        let (early, late) = clauses.split_at(split);
        let expected = brute_force_sat(n, &clauses);
        match cdcl_sat(n, early, late, &mut rng) {
            Some(model) => {
                assert!(expected, "round {round}: sat answer on an unsat CNF");
                assert!(
                    satisfies(&model, &clauses),
                    "round {round}: model violates a clause"
                );
            }
            None => assert!(!expected, "round {round}: unsat answer on a sat CNF"),
        }
    }
}

#[test]
fn unit_clause_added_above_level_zero_survives_backjumps() {
    let mut cdcl = CdclState::new(3);
    cdcl.trail_lim.push(cdcl.trail.len());
    cdcl.enqueue(lit_pos(0), None);
    cdcl.trail_lim.push(cdcl.trail.len());
    cdcl.enqueue(lit_pos(1), None);
    cdcl.add_clause(vec![lit_pos(2)]).expect("unit");
    cdcl.backjump(0);
    assert_eq!(cdcl.propagate(), None);
    assert_eq!(lit_val(&cdcl.assigns, lit_pos(2)), 1);
    assert_eq!(cdcl.levels[2], 0);
}

#[test]
fn unsat_certificates_replay_their_clause_trace() {
    // Four pairwise distinct integers in [0, 2]: refuted through
    // disequality trichotomy clauses and learned clauses.
    let mut terms = vec![TermDef::Zero];
    let mut assumptions = Vec::new();
    for v in 1..=4u32 {
        terms.push(var(&format!("x{v}")));
        assumptions.push(diff(0, v, 0));
        assumptions.push(diff(v, 0, 2));
        for w in 1..v {
            assumptions.push(Formula::Atom {
                atom: Atom::Neq { lhs: w, rhs: v },
            });
        }
    }
    let vc = RefinementVc {
        terms,
        assumptions,
        goal: Formula::False,
    };
    let res = check_vc_cdcl(&vc, SolveLimits::governed_with(Some(1 << 30), None)).expect("solves");
    verify_result(&vc, &res).expect("certificate verifies");
    let CheckResult::Valid {
        proof:
            UnsatProof::CdclTheory {
                lemmas,
                splits,
                rup_clauses,
            },
        stats,
    } = res
    else {
        panic!("expected a CdclTheory refutation, got {res:?}");
    };
    assert!(!splits.is_empty() && !rup_clauses.is_empty());
    let tampered = |lemmas, splits, rup_clauses| CheckResult::Valid {
        proof: UnsatProof::CdclTheory {
            lemmas,
            splits,
            rup_clauses,
        },
        stats,
    };
    for (what, bad) in [
        (
            "without splits",
            tampered(lemmas.clone(), Vec::new(), rup_clauses.clone()),
        ),
        (
            "without learned clauses",
            tampered(lemmas.clone(), splits.clone(), Vec::new()),
        ),
        (
            "with only the empty clause",
            tampered(lemmas.clone(), splits.clone(), vec![Vec::new()]),
        ),
        (
            "with a forged split",
            tampered(
                lemmas.clone(),
                vec![SplitKind::Disequality { lhs: 1, rhs: 2 }],
                rup_clauses.clone(),
            ),
        ),
    ] {
        assert!(verify_result(&vc, &bad).is_err(), "accepted {what}");
    }
}

#[test]
fn a_passed_deadline_stops_the_certificate_check() {
    // The pigeonhole refutation from the replay test, checked with a
    // deadline that has already passed.
    let mut terms = vec![TermDef::Zero];
    let mut assumptions = Vec::new();
    for v in 1..=4u32 {
        terms.push(var(&format!("x{v}")));
        assumptions.push(diff(0, v, 0));
        assumptions.push(diff(v, 0, 2));
        for w in 1..v {
            assumptions.push(Formula::Atom {
                atom: Atom::Neq { lhs: w, rhs: v },
            });
        }
    }
    let vc = RefinementVc {
        terms,
        assumptions,
        goal: Formula::False,
    };
    let res = check_vc_cdcl(&vc, SolveLimits::governed_with(Some(1 << 30), None)).expect("solves");
    let past = Some(std::time::Instant::now());
    assert_eq!(
        crate::verify::verify_result_by(&vc, &res, past).expect("no rejection"),
        crate::verify::Verdict::DeadlinePassed
    );
    assert_eq!(
        crate::verify::verify_result_by(&vc, &res, None).expect("verifies"),
        crate::verify::Verdict::Verified
    );
}

#[test]
fn complete_checks_do_not_allocate_after_setup() {
    // x = y, z - x <= 0 and x - z <= 0, f(x) - f(z) <= 5, w != x, w >= 3:
    // congruence merges f(x), f(y) and f(z), and the check ends satisfied.
    let vc = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("x"),
            var("y"),
            var("z"),
            var("w"),
            app("f(x)", "f", vec![1]),
            app("f(y)", "f", vec![2]),
            app("f(z)", "f", vec![3]),
        ],
        assumptions: Vec::new(),
        goal: Formula::False,
    };
    let mut table = AtomTable::new();
    let trail = vec![
        table.intern(Atom::Eq { lhs: 1, rhs: 2 }),
        table.intern(Atom::DiffLe {
            lhs: 3,
            rhs: 1,
            bound: 0,
        }),
        table.intern(Atom::DiffLe {
            lhs: 1,
            rhs: 3,
            bound: 0,
        }),
        table.intern(Atom::LinearLe {
            terms: vec![(5, 1), (7, -1)],
            bound: 5,
        }),
        table.intern(Atom::Neq { lhs: 4, rhs: 1 }),
        table.intern(Atom::DiffLe {
            lhs: 0,
            rhs: 4,
            bound: -3,
        }),
    ];
    assert_eq!(table.zero_pairs.len(), 1);
    let mut assigns = vec![0i8; table.num_vars()];
    for &l in &trail {
        assigns[lit_var(l) as usize] = if lit_is_neg(l) { -1 } else { 1 };
    }
    let mut theory = Tableau::new(vc.terms.len(), &table).expect("tableau");
    let mut stats = CheckStats::default();
    theory
        .sync(&trail, usize::MAX)
        .and_then(|()| theory.check(&mut stats.simplex_pivots, u32::MAX))
        .expect("bounds are feasible");
    let mut euf = Euf::new(&vc, &table);
    let mut check = |table: &mut AtomTable, theory: &mut Tableau, stats: &mut CheckStats| {
        let r = check_theory_conjunction(
            &vc,
            &assigns,
            table,
            theory,
            &mut euf,
            SolveLimits::default(),
            stats,
        );
        assert!(matches!(r, TheoryCheck::Sat));
    };
    // The first check adds the f(x) - f(z) and f(x) - f(y) rows for the
    // congruence equalities, within the reserved pool.
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        check(&mut table, &mut theory, &mut stats);
        for _ in 0..100 {
            check(&mut table, &mut theory, &mut stats);
        }
    });
    let steps = stats.congruence_steps / 101;
    assert_eq!(
        events,
        ergodis_test_alloc::AllocationEvents::default(),
        "the complete-assignment check must not allocate"
    );
    assert_eq!(steps, 2, "f(x) = f(y) = f(z)");
    assert_eq!(stats.congruence_steps, 101 * steps);
}

#[test]
fn compensating_terms_are_refuted_by_a_linear_branch() {
    // c = 4a + 4b with 1 <= c <= 3: rationally feasible, integrally not.
    // Splitting a alone never ends, because b compensates; the row's
    // integer part a + b does.
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("a"), var("b"), var("c")],
        assumptions: vec![
            lin(vec![(3, 1), (1, -4), (2, -4)], 0),
            lin(vec![(3, -1), (1, 4), (2, 4)], 0),
            diff(0, 3, -1),
            diff(3, 0, 3),
        ],
        goal: Formula::False,
    };
    let res = check_vc_cdcl(&vc, SolveLimits::governed_with(Some(1 << 30), None)).expect("solves");
    let CheckResult::Valid {
        proof:
            UnsatProof::CdclTheory {
                ref lemmas,
                ref splits,
                ref rup_clauses,
            },
        ..
    } = res
    else {
        panic!("expected a refutation, got {res:?}");
    };
    assert!(splits
        .iter()
        .any(|s| matches!(s, SplitKind::LinearBranch { .. })));
    verify_result(&vc, &res).expect("certificate verifies");
    // A linear branch is validated like any linear atom of the input: a
    // term outside the input, a coefficient or a bound past the limits is
    // refused.
    for forged_split in [
        SplitKind::LinearBranch {
            terms: vec![(9, 1)],
            floor: 0,
        },
        SplitKind::LinearBranch {
            terms: vec![(1, i64::MAX)],
            floor: 0,
        },
        SplitKind::LinearBranch {
            terms: vec![(1, 1)],
            floor: crate::contract::MAX_BOUND_ABS,
        },
    ] {
        let mut forged = splits.clone();
        forged.push(forged_split);
        let bad = CheckResult::Valid {
            proof: UnsatProof::CdclTheory {
                lemmas: lemmas.clone(),
                splits: forged,
                rup_clauses: rup_clauses.clone(),
            },
            stats: CheckStats::default(),
        };
        assert!(verify_result(&vc, &bad).is_err());
    }
}

/// `x >= 5`: satisfiable, so no certificate may refute it.
fn x_at_least_five() -> RefinementVc {
    RefinementVc {
        terms: vec![TermDef::Zero, var("x")],
        assumptions: vec![diff(0, 1, -5)],
        goal: Formula::False,
    }
}

/// A lemma refuting `x >= 5 /\ premise` by `(-x <= -5) + (x <= bound)`.
fn lemma_against_x_at_least_five(premise: Atom, bound: i64) -> TheoryLemma {
    let one = |terms, bound| FarkasTerm {
        terms,
        bound,
        num: "1".into(),
        den: "1".into(),
    };
    TheoryLemma {
        premises: vec![
            Atom::DiffLe {
                lhs: 0,
                rhs: 1,
                bound: -5,
            },
            premise,
        ],
        proof: UnsatProof::Farkas {
            congruences: Vec::new(),
            terms: vec![one(vec![(1, -1)], -5), one(vec![(1, 1)], bound)],
        },
    }
}

fn cdcl_certificate(lemmas: Vec<TheoryLemma>, splits: Vec<SplitKind>) -> CheckResult {
    CheckResult::Valid {
        proof: UnsatProof::CdclTheory {
            lemmas,
            splits,
            rup_clauses: vec![Vec::new()],
        },
        stats: CheckStats::default(),
    }
}

#[test]
fn a_linear_branch_with_a_minimum_coefficient_is_refused() {
    // `MIN * x <= 0 \/ MIN * x >= 1` would be a tautology, but `-MIN`
    // and `|MIN|` do not fit in 64 bits. Read with a wrapped divisor, the
    // two atoms become `x <= 0` and `x <= 1`, each refuted under
    // `x >= 5`, which would refute a satisfiable input.
    let min_le = |bound| Atom::LinearLe {
        terms: vec![(1, i64::MIN)],
        bound,
    };
    let forged = cdcl_certificate(
        vec![
            lemma_against_x_at_least_five(min_le(0), 0),
            lemma_against_x_at_least_five(min_le(-1), 1),
        ],
        vec![SplitKind::LinearBranch {
            terms: vec![(1, i64::MIN)],
            floor: 0,
        }],
    );
    assert!(verify_result(&x_at_least_five(), &forged).is_err());
}

#[test]
fn a_linear_branch_with_a_minimum_floor_is_refused() {
    for terms in [vec![(1, 1)], vec![(1, -1)]] {
        let forged = cdcl_certificate(
            Vec::new(),
            vec![SplitKind::LinearBranch {
                terms,
                floor: i64::MIN,
            }],
        );
        assert!(verify_result(&x_at_least_five(), &forged).is_err());
    }
}

#[test]
fn a_lemma_premise_with_a_minimum_coefficient_is_refused() {
    // `x >= 5 /\ x <= 3` is refuted by its first lemma. The second lemma's
    // premise `MIN * x <= 0` only reads as `x <= 0` through a wrapped
    // divisor, so the certificate is malformed and refused.
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("x")],
        assumptions: vec![diff(0, 1, -5), diff(1, 0, 3)],
        goal: Formula::False,
    };
    let x_at_most_three = Atom::DiffLe {
        lhs: 1,
        rhs: 0,
        bound: 3,
    };
    let sound = vec![lemma_against_x_at_least_five(x_at_most_three, 3)];
    verify_result(&vc, &cdcl_certificate(sound.clone(), Vec::new()))
        .expect("the sound certificate verifies");
    let mut forged = sound;
    forged.push(lemma_against_x_at_least_five(
        Atom::LinearLe {
            terms: vec![(1, i64::MIN)],
            bound: 0,
        },
        0,
    ));
    assert!(verify_result(&vc, &cdcl_certificate(forged, Vec::new())).is_err());
}

#[test]
fn a_farkas_term_whose_merge_overflows_is_refused() {
    // `x >= 5 /\ x <= 3` is unsatisfiable, but the second Farkas term is
    // written as `(MAX + MAX + 3) * x <= 3`. Merged with wrapping 64-bit
    // addition it reads as `x <= 3`, which the premise justifies; the form
    // it denotes is not an active constraint.
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("x")],
        assumptions: vec![diff(0, 1, -5), diff(1, 0, 3)],
        goal: Formula::False,
    };
    let x_at_most_three = Atom::DiffLe {
        lhs: 1,
        rhs: 0,
        bound: 3,
    };
    let mut lemma = lemma_against_x_at_least_five(x_at_most_three, 3);
    verify_result(&vc, &cdcl_certificate(vec![lemma.clone()], Vec::new()))
        .expect("the sound certificate verifies");
    let UnsatProof::Farkas { terms, .. } = &mut lemma.proof else {
        unreachable!("the lemma is a Farkas proof");
    };
    terms[1].terms = vec![(1, i64::MAX), (1, i64::MAX), (1, 3)];
    let forged = cdcl_certificate(vec![lemma], Vec::new());
    assert!(verify_result(&vc, &forged).is_err());
}

#[test]
fn complete_check_congruence_conflict_is_a_verified_lemma() {
    // x = y or x = z, and f(x) - f(y) <= -1 and f(x) - f(z) <= -1: every
    // complete assignment merges f(x) with f(y) or f(z) by congruence,
    // which contradicts the arithmetic.
    let vc = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("x"),
            var("y"),
            var("z"),
            app("f(x)", "f", vec![1]),
            app("f(y)", "f", vec![2]),
            app("f(z)", "f", vec![3]),
        ],
        assumptions: vec![
            Formula::Or {
                items: vec![
                    Formula::Atom {
                        atom: Atom::Eq { lhs: 1, rhs: 2 },
                    },
                    Formula::Atom {
                        atom: Atom::Eq { lhs: 1, rhs: 3 },
                    },
                ],
            },
            lin(vec![(4, 1), (5, -1)], -1),
            lin(vec![(4, 1), (6, -1)], -1),
        ],
        goal: Formula::False,
    };
    let res = check_vc_cdcl(&vc, SolveLimits::governed_with(Some(1 << 30), None)).expect("solves");
    verify_result(&vc, &res).expect("certificate verifies");
    let CheckResult::Valid {
        proof: UnsatProof::CdclTheory { ref lemmas, .. },
        ..
    } = res
    else {
        panic!("expected a refutation, got {res:?}");
    };
    let with_congruence: Vec<&TheoryLemma> = lemmas
        .iter()
        .filter(|l| matches!(&l.proof, UnsatProof::Farkas { congruences, .. } if !congruences.is_empty()))
        .collect();
    assert!(!with_congruence.is_empty());
    for lemma in with_congruence {
        let premises = RefinementVc {
            terms: vc.terms.clone(),
            assumptions: lemma
                .premises
                .iter()
                .map(|atom| Formula::Atom { atom: atom.clone() })
                .collect(),
            goal: Formula::False,
        };
        crate::verify::verify_unsat(&premises, &lemma.proof).expect("lemma verifies alone");
    }
}

#[test]
fn a_theory_clause_false_at_level_zero_refutes() {
    let mut cdcl = CdclState::new(2);
    cdcl.add_clause(vec![lit_pos(0)]).expect("unit");
    assert_eq!(cdcl.propagate(), None);
    assert_eq!(cdcl.add_theory_clause(vec![lit_neg(0)]), Learned::Refuted);
    assert_eq!(cdcl.rup_trace.last(), Some(&Vec::new()));
    // A clause with a literal still open only extends the search.
    assert_eq!(
        cdcl.add_theory_clause(vec![lit_neg(0), lit_pos(1)]),
        Learned::Searching
    );
}

/// x = 2y and x = 2z + 1: rationally feasible, integrally infeasible, and
/// no single atom shows it, so the refutation needs integer splits.
fn parity_split_vc() -> RefinementVc {
    RefinementVc {
        terms: vec![TermDef::Zero, var("x"), var("y"), var("z")],
        assumptions: vec![
            lin(vec![(1, 1), (2, -2)], 0),
            lin(vec![(1, -1), (2, 2)], 0),
            lin(vec![(1, 1), (3, -2)], 1),
            lin(vec![(1, -1), (3, 2)], -1),
        ],
        goal: Formula::False,
    }
}

/// Governed limits whose learned-memory ceiling is at least `ceiling`
/// and at most two bytes above it.
fn ceiling_limits(ceiling: u64) -> SolveLimits {
    // Governed limits take three quarters of the available memory.
    SolveLimits::governed_with(Some(ceiling.div_ceil(3) * 4), None)
}

#[test]
fn split_atoms_reach_the_memory_ceiling_as_budget_exceeded() {
    let vc = parity_split_vc();
    // The tableau reservation, which the search charges at setup.
    let mut table = AtomTable::new();
    let mut enc = TseitinEncoder::new(&mut table);
    for a in &vc.assumptions {
        enc.assert_nnf(&to_nnf(a, false));
    }
    let setup = Tableau::new(vc.terms.len(), &table)
        .expect("tableau")
        .reserved_bytes() as u64;
    // Room for the setup but not for one split atom ends the search.
    let res = check_vc_cdcl(&vc, ceiling_limits(setup + 256)).expect("no internal error");
    let CheckResult::BudgetExceeded { stats } = res else {
        panic!("expected the ceiling to end the search, got {res:?}");
    };
    // The search ran past setup: the tableau pivoted before the first split.
    assert!(stats.simplex_pivots > 0);
    // With room for the splits the input is refuted.
    let res = check_vc_cdcl(&vc, ceiling_limits(setup + (1 << 20))).expect("no internal error");
    assert!(matches!(res, CheckResult::Valid { .. }));
    verify_result(&vc, &res).expect("certificate verifies");
}

#[test]
fn split_and_lemma_charges_count_term_lists_at_capacity() {
    const TERM: usize = std::mem::size_of::<(u32, i64)>();
    let terms: Vec<(u32, i64)> = (1..=100).map(|t| (t, 1)).collect();
    // A linear branch stores its terms in the split, in its atom and in the
    // atom's index key.
    let mut table = AtomTable::new();
    let le = Atom::LinearLe {
        terms: terms.clone(),
        bound: 0,
    };
    let clause = [table.intern(le.clone()), table.intern(negate_atom(&le))];
    assert_eq!(table.num_vars(), 1);
    let split = SplitKind::LinearBranch {
        terms: terms.clone(),
        floor: 0,
    };
    assert!(split_bytes(&split, clause.len(), &table, 0) >= 3 * 100 * TERM + 2 * VAR_BYTES);
    // Nothing new: only the clause and the split.
    assert!(split_bytes(&split, clause.len(), &table, 1) < 2 * 100 * TERM);

    // Premise and Farkas term lists and multiplier strings count at
    // capacity, not length.
    let mut premises = Vec::with_capacity(8);
    premises.push(le);
    let mut farkas_terms = Vec::with_capacity(256);
    farkas_terms.extend_from_slice(&terms);
    let mut num = String::with_capacity(32);
    num.push('1');
    let lemma = TheoryLemma {
        premises,
        proof: UnsatProof::Farkas {
            congruences: Vec::new(),
            terms: vec![FarkasTerm {
                terms: farkas_terms,
                bound: 0,
                num,
                den: "1".into(),
            }],
        },
    };
    let heap = 8 * std::mem::size_of::<Atom>()
        + 100 * TERM
        + std::mem::size_of::<FarkasTerm>()
        + 256 * TERM
        + 32
        + 1;
    assert!(lemma_bytes(&lemma, 2) >= heap + 2 * std::mem::size_of::<TheoryLemma>());
}

/// A random atom over terms `1..=n`.
fn random_atom(rng: &mut XorShift, n: u64) -> Atom {
    let term = |rng: &mut XorShift| 1 + rng.below(n) as u32;
    match rng.below(4) {
        0 => Atom::DiffLe {
            lhs: term(rng),
            rhs: term(rng),
            bound: rng.below(7) as i64 - 3,
        },
        1 => Atom::LinearLe {
            terms: vec![
                (term(rng), rng.below(5) as i64 - 2),
                (term(rng), rng.below(5) as i64 - 2),
            ],
            bound: rng.below(9) as i64 - 4,
        },
        2 => Atom::Eq {
            lhs: term(rng),
            rhs: term(rng),
        },
        _ => Atom::Neq {
            lhs: term(rng),
            rhs: term(rng),
        },
    }
}

/// A random formula over terms `1..=n` of depth at most `depth` with `Or`,
/// `And` and `Not`.
fn random_formula(rng: &mut XorShift, n: u64, depth: u32) -> Formula {
    match if depth == 0 { 0 } else { rng.below(4) } {
        0 => Formula::Atom {
            atom: random_atom(rng, n),
        },
        1 => Formula::Not {
            inner: Box::new(random_formula(rng, n, depth - 1)),
        },
        2 => Formula::Or {
            items: (0..2).map(|_| random_formula(rng, n, depth - 1)).collect(),
        },
        _ => Formula::And {
            items: (0..2).map(|_| random_formula(rng, n, depth - 1)).collect(),
        },
    }
}

#[test]
fn cdcl_agrees_with_the_case_split_solver_on_random_uflia_vcs() {
    let mut rng = XorShift(0x5eed_cdc1_0bad_f00d);
    let (mut valid, mut invalid) = (0, 0);
    for round in 0..300 {
        // x, y and z within [-4, 4], f(x) and f(y) free.
        let mut assumptions = Vec::new();
        for v in 1..=3 {
            assumptions.push(diff(0, v, 4));
            assumptions.push(diff(v, 0, 4));
        }
        for _ in 0..2 + rng.below(3) {
            assumptions.push(random_formula(&mut rng, 5, 2));
        }
        let vc = RefinementVc {
            terms: vec![
                TermDef::Zero,
                var("x"),
                var("y"),
                var("z"),
                app("f(x)", "f", vec![1]),
                app("f(y)", "f", vec![2]),
            ],
            assumptions,
            goal: random_formula(&mut rng, 5, 1),
        };
        let cdcl = check_vc_cdcl(&vc, SolveLimits::governed_with(Some(1 << 30), None))
            .expect("cdcl solves");
        let split = crate::check_vc(&vc, SolveLimits::default()).expect("case split solves");
        for res in [&cdcl, &split] {
            if !matches!(res, CheckResult::BudgetExceeded { .. }) {
                verify_result(&vc, res)
                    .unwrap_or_else(|e| panic!("round {round}: {e:?} for {res:?}"));
            }
        }
        match (&cdcl, &split) {
            (CheckResult::Valid { .. }, CheckResult::Valid { .. }) => valid += 1,
            (CheckResult::Invalid { .. }, CheckResult::Invalid { .. }) => invalid += 1,
            (_, CheckResult::BudgetExceeded { .. }) => {}
            _ => panic!("round {round}: cdcl {cdcl:?} vs case split {split:?}"),
        }
    }
    assert!(
        valid > 30 && invalid > 30,
        "{valid} valid, {invalid} invalid"
    );
}

#[test]
fn nested_applications_agree_with_the_all_pairs_case_split_solver() {
    // The case-split solver closes congruence over all application pairs;
    // CDCL(T) uses the signature table.
    let mut rng = XorShift(0xc0_6e75_51a7_e5ed);
    let (mut valid, mut invalid, mut steps) = (0, 0, 0);
    for round in 0..300 {
        let mut assumptions = Vec::new();
        for v in 1..=3 {
            assumptions.push(diff(0, v, 3));
            assumptions.push(diff(v, 0, 3));
        }
        for _ in 0..2 + rng.below(3) {
            assumptions.push(random_formula(&mut rng, 8, 2));
        }
        let vc = RefinementVc {
            // 1..=3: x, y, z; 4..=8: f(x), f(y), f(f(x)), g(x, y), g(y, f(x)).
            terms: vec![
                TermDef::Zero,
                var("x"),
                var("y"),
                var("z"),
                app("f(x)", "f", vec![1]),
                app("f(y)", "f", vec![2]),
                app("f(f(x))", "f", vec![4]),
                app("g(x,y)", "g", vec![1, 2]),
                app("g(y,f(x))", "g", vec![2, 4]),
            ],
            assumptions,
            goal: random_formula(&mut rng, 8, 1),
        };
        let cdcl = check_vc_cdcl(&vc, SolveLimits::governed_with(Some(1 << 30), None))
            .expect("cdcl solves");
        let split = crate::check_vc(&vc, SolveLimits::default()).expect("case split solves");
        for res in [&cdcl, &split] {
            if !matches!(res, CheckResult::BudgetExceeded { .. }) {
                verify_result(&vc, res)
                    .unwrap_or_else(|e| panic!("round {round}: {e:?} for {res:?}"));
            }
        }
        match (&cdcl, &split) {
            (CheckResult::Valid { stats, .. }, CheckResult::Valid { .. }) => {
                valid += 1;
                steps += stats.congruence_steps;
            }
            (CheckResult::Invalid { stats, .. }, CheckResult::Invalid { .. }) => {
                invalid += 1;
                steps += stats.congruence_steps;
            }
            (_, CheckResult::BudgetExceeded { .. }) => {}
            _ => panic!("round {round}: cdcl {cdcl:?} vs case split {split:?}"),
        }
    }
    assert!(
        valid > 30 && invalid > 30 && steps > 30,
        "{valid} valid, {invalid} invalid, {steps} congruence steps"
    );
}

#[test]
fn a_theory_conflict_backjumps_one_level_below_its_top() {
    let lemma = || TheoryLemma {
        premises: Vec::new(),
        proof: UnsatProof::DirectFalse,
    };
    let mut cdcl = CdclState::new(4);
    let mut governor = Governor::new(SolveLimits::default());
    let mut lemmas = Vec::new();
    for v in 0..3 {
        cdcl.trail_lim.push(cdcl.trail.len());
        cdcl.enqueue(lit_pos(v), None);
    }
    // One literal at the top level: it is asserted one level down.
    let learned = learn_theory_conflict(
        &mut cdcl,
        &mut governor,
        &mut lemmas,
        vec![lit_neg(0), lit_neg(2)],
        lemma(),
    );
    assert_eq!(learned, Learned::Searching);
    assert_eq!(cdcl.decision_level(), 2);
    assert_eq!(lit_val(&cdcl.assigns, lit_neg(2)), 1);
    // Two literals at the top level: both are open one level down.
    let learned = learn_theory_conflict(
        &mut cdcl,
        &mut governor,
        &mut lemmas,
        vec![lit_neg(1), lit_pos(2)],
        lemma(),
    );
    assert_eq!(learned, Learned::Searching);
    assert_eq!(cdcl.decision_level(), 1);
    assert_eq!(lit_val(&cdcl.assigns, lit_pos(1)), 0);
    assert_eq!(lit_val(&cdcl.assigns, lit_pos(2)), 0);
    assert_eq!(lemmas.len(), 2);
}
