use super::*;
use crate::cnf::encode_vc;
use crate::contract::{Formula, TermDef};
use crate::rat::ExactRat;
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
fn initial_clause_refutation_skips_theory_workspace() {
    for extra_apps in [0, 512] {
        let mut terms = vec![TermDef::Zero, var("x"), app("fx", "f", vec![1])];
        terms.extend((0..extra_apps).map(|i| app(&format!("fy{i}"), "f", vec![1])));
        let vc = RefinementVc {
            terms,
            // These bounds encode as opposite literals of the same atom.
            assumptions: vec![diff(2, 0, 0), diff(0, 2, -1)],
            goal: Formula::False,
        };
        let (res, peak) = ergodis_test_alloc::peak_bytes(|| {
            check_vc_cdcl(&vc, SolveLimits::default()).expect("cdcl succeeds")
        });
        let CheckResult::Valid {
            proof:
                UnsatProof::CdclTheory {
                    lemmas,
                    splits,
                    rup_clauses,
                },
            stats,
        } = &res
        else {
            panic!("expected an initial clause refutation, got {res:?}");
        };
        assert!(lemmas.is_empty() && splits.is_empty());
        assert_eq!(rup_clauses, &[Vec::<Lit>::new()]);
        assert_eq!(*stats, CheckStats::default());
        verify_result(&vc, &res).expect("initial clause proof verifies");

        // Boolean setup for one atom fits comfortably below 16 KiB in both
        // shapes. The slot reserve is at least 4 * (4096 + n_terms) bytes,
        // exceeding the bound by at least 12 bytes even without other setup.
        // With 513 applications, the two congruence signature tables alone
        // fill 16 KiB; the other congruence storage puts it over the bound.
        assert!(
            peak < 16 * 1024,
            "initial clause refutation allocated {peak} bytes"
        );
        if extra_apps != 0 {
            let mut table = AtomTable::new();
            let _clauses = encode_vc(&vc, &mut table, |_, _| {});
            let (_, euf_peak) =
                ergodis_test_alloc::peak_bytes(|| Euf::new(&vc, &table, CongruenceMode::Complete));
            assert!(euf_peak > 16 * 1024, "congruence workspace: {euf_peak}");
        }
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

/// Store `clause`, which must be stored.
fn store(cdcl: &mut CdclState, clause: Vec<Lit>) -> ClauseRef {
    match cdcl.add_clause(clause) {
        Added::Stored(c) => c,
        other => panic!("clause not stored: {other:?}"),
    }
}

#[test]
fn literal_values_follow_variables_added_mid_search() {
    let mut cdcl = CdclState::new(2, 0, 0);
    store(&mut cdcl, vec![lit_neg(0), lit_pos(1)]);
    cdcl.trail_lim.push(cdcl.trail.len());
    cdcl.enqueue(lit_pos(0), None);
    assert_eq!(cdcl.propagate(), None);
    // A theory clause over new variables grows the state at level 1 and
    // becomes unit on variable 7.
    let learned = cdcl.add_theory_clause(vec![lit_neg(1), lit_neg(0), lit_pos(7)]);
    assert_eq!(learned, Learned::Searching);
    assert_eq!(cdcl.propagate(), None);
    assert_eq!(cdcl.values.len(), 16);
    assert_eq!(cdcl.values[lit_pos(7) as usize], 1);
    assert!(cdcl.values_mirror_assigns());
    cdcl.backjump(0);
    assert_eq!(cdcl.values[lit_pos(7) as usize], 0);
    assert!(cdcl.values_mirror_assigns());
}

#[test]
fn a_full_arena_ends_the_search_over_budget() {
    let mut cdcl = CdclState::new(3, 0, 0);
    cdcl.clauses = ClauseArena::with_max_offset(0, 1);
    store(&mut cdcl, vec![lit_neg(0), lit_pos(1)]);
    assert_eq!(cdcl.add_clause(vec![lit_neg(1), lit_pos(2)]), Added::Full);
    assert_eq!(
        cdcl.add_theory_clause(vec![lit_neg(0), lit_pos(2)]),
        Learned::Stopped(UnknownReason::Capacity)
    );
    cdcl.learned.clear();
    cdcl.learned.push(lit_pos(2));
    assert!(!cdcl.add_learned());
}

#[test]
fn watched_propagation_is_allocation_free_and_complete() {
    // Implication chain x0 -> x1 -> ... -> x63 plus (!x63 | !x0 | x64) and a
    // ternary clause per step, so watches move as the chain fires.
    let n = 66u32;
    let mut cdcl = CdclState::new(n as usize, 0, 0);
    for v in 0..63 {
        store(&mut cdcl, vec![lit_neg(v), lit_pos(v + 1)]);
        store(&mut cdcl, vec![lit_neg(v), lit_pos(65), lit_pos(v + 1)]);
    }
    store(&mut cdcl, vec![lit_neg(63), lit_neg(0), lit_pos(64)]);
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
fn conflict_analysis_is_allocation_free() {
    // Deciding x0 forces x1 and !x1; analysis learns !x0.
    let mut cdcl = CdclState::new(2, 0, 0);
    store(&mut cdcl, vec![lit_neg(0), lit_pos(1)]);
    store(&mut cdcl, vec![lit_neg(0), lit_neg(1)]);
    let round = |cdcl: &mut CdclState| {
        cdcl.trail_lim.push(cdcl.trail.len());
        cdcl.enqueue(lit_pos(0), None);
        let confl = cdcl.propagate().expect("conflict");
        assert_eq!(cdcl.analyze(confl), 0);
        assert_eq!(cdcl.learned, [lit_neg(0)]);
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
        "CdclState::analyze must not allocate"
    );
}

#[test]
fn attaching_a_falsified_clause_reports_a_conflict() {
    let mut cdcl = CdclState::new(2, 0, 0);
    store(&mut cdcl, vec![lit_neg(0)]);
    store(&mut cdcl, vec![lit_neg(1)]);
    assert_eq!(cdcl.propagate(), None);
    let idx = store(&mut cdcl, vec![lit_pos(0), lit_pos(1)]);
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
    let mut s = CdclState::new(n as usize, 0, 0);
    for c in early {
        if s.add_clause(c.clone()) == Added::Refuted {
            return None;
        }
    }
    let mut late = late.iter();
    loop {
        for (var, &a) in s.assigns.iter().enumerate() {
            let var = var as u32;
            assert_eq!(
                s.values[lit_pos(var) as usize],
                a,
                "literal values mirror assigns"
            );
            assert_eq!(
                s.values[lit_neg(var) as usize],
                -a,
                "literal values mirror assigns"
            );
        }
        if let Some(confl) = s.propagate() {
            if s.decision_level() == 0 {
                return None;
            }
            let bj = s.analyze(confl);
            s.backjump(bj);
            assert!(s.add_learned(), "arena has room");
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
            if s.add_clause(c) == Added::Refuted {
                return None;
            }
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
fn learning_charges_the_capacity_arena_and_trace_add() {
    let mut rng = XorShift(0x2545_f491_4f6c_dd1d);
    let mut learned = 0;
    for _ in 0..3000 {
        let (n, clauses) = random_cnf(&mut rng);
        let mut s = CdclState::new(n as usize, 0, 0);
        if clauses
            .into_iter()
            .any(|c| s.add_clause(c) == Added::Refuted)
        {
            continue;
        }
        let start = s.clauses.capacity_bytes();
        let mut charged = 0;
        loop {
            if let Some(confl) = s.propagate() {
                if s.decision_level() == 0 {
                    break;
                }
                let bj = s.analyze(confl);
                let len = s.learned.len();
                charged += s.clause_bytes(len, true, usize::MAX);
                assert!(s.clauses.reserve(len, usize::MAX) && s.rup_trace.reserve(len, usize::MAX));
                s.rup_trace.push(&s.learned);
                s.backjump(bj);
                assert!(s.add_learned(), "arena has room");
                learned += 1;
                continue;
            }
            let Some(lit) = s.pick_branch_lit() else {
                break;
            };
            s.trail_lim.push(s.trail.len());
            s.enqueue(lit, None);
        }
        let held = s.clauses.capacity_bytes() - start + s.rup_trace.capacity_bytes();
        assert!(held <= charged, "held {held} bytes, charged {charged}");
    }
    assert!(learned >= 10, "the formulas exercise learning: {learned}");
}

/// Search `clauses` with the Boolean core alone, charging each learned
/// clause to `governor` as the search does; returns the learned clauses'
/// least bytes (arena and trace without spare capacity, and watch-list
/// allowances) and whether the governor refused one.
fn search_charged(n: u32, clauses: &[Vec<Lit>], governor: &mut Governor<'_>) -> (usize, bool) {
    let mut s = CdclState::new(n as usize, 0, 0);
    // A formula its input clauses refute learns nothing.
    if clauses
        .iter()
        .any(|c| s.add_clause(c.clone()) == Added::Refuted)
    {
        return (0, false);
    }
    let (arena_start, mut watches) = (s.clauses.capacity_bytes(), 0);
    loop {
        if let Some(confl) = s.propagate() {
            if s.decision_level() == 0 {
                break;
            }
            let bj = s.analyze(confl);
            let len = s.learned.len();
            if s.admit_clause(governor, 0, len, true).is_err() {
                return (0, true);
            }
            watches += 2 * len * std::mem::size_of::<ClauseRef>();
            s.rup_trace.push(&s.learned);
            s.backjump(bj);
            assert!(s.add_learned(), "arena has room");
            continue;
        }
        let Some(lit) = s.pick_branch_lit() else {
            break;
        };
        s.trail_lim.push(s.trail.len());
        s.enqueue(lit, None);
    }
    let arena = s.clauses.len_bytes().saturating_sub(arena_start);
    (arena + s.rup_trace.len_bytes() + watches, false)
}

#[test]
fn a_clause_the_system_refuses_stops_the_search_for_memory() {
    let mut s = CdclState::new(2, 0, 0);
    // No ceiling, and a clause of 2^61 bytes.
    let mut governor = Governor::new(SolveLimits::default(), None);
    let refused = s.admit_clause(&mut governor, 0, 1 << 59, true);
    assert_eq!(refused, Err(UnknownReason::Memory));
    assert_eq!(s.admit_clause(&mut governor, 0, 2, true), Ok(()));
}

#[test]
fn a_ceiling_at_the_least_need_of_a_search_is_enough() {
    let mut rng = XorShift(0x6a09_e667_f3bc_c908);
    let mut checked = 0;
    while checked < 20 {
        let (n, clauses) = random_cnf(&mut rng);
        if clauses.iter().any(|c| c.len() < 2) {
            continue;
        }
        let mut unlimited = Governor::new(SolveLimits::default(), None);
        let (need, refused) = search_charged(n, &clauses, &mut unlimited);
        assert!(!refused);
        if need == 0 {
            continue;
        }
        let limits = |bytes: usize| SolveLimits {
            max_learned_bytes: bytes as u64,
            ..SolveLimits::default()
        };
        let mut exact = Governor::new(limits(need), None);
        assert_eq!(search_charged(n, &clauses, &mut exact), (need, false));
        let mut short = Governor::new(limits(need - 1), None);
        assert!(search_charged(n, &clauses, &mut short).1);
        checked += 1;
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
    let mut cdcl = CdclState::new(3, 0, 0);
    cdcl.trail_lim.push(cdcl.trail.len());
    cdcl.enqueue(lit_pos(0), None);
    cdcl.trail_lim.push(cdcl.trail.len());
    cdcl.enqueue(lit_pos(1), None);
    store(&mut cdcl, vec![lit_pos(2)]);
    cdcl.backjump(0);
    assert_eq!(cdcl.propagate(), None);
    assert_eq!(lit_val(&cdcl.assigns, lit_pos(2)), 1);
    assert_eq!(cdcl.levels[2], 0);
}

/// Verify `proof` with one learned clause removed, or one of its literals
/// removed or negated, for a sample of at most `limit` such changes. The
/// replay compares itself with its reference on each, so this checks that
/// both refuse and accept the same changed certificates; returns how many
/// were verified and how many refused.
fn verify_changed_traces(vc: &RefinementVc, proof: &UnsatProof, limit: usize) -> (usize, usize) {
    let UnsatProof::CdclTheory {
        lemmas,
        splits,
        rup_clauses,
    } = proof
    else {
        return (0, 0);
    };
    let mut changed: Vec<Vec<Vec<Lit>>> = Vec::new();
    for (i, clause) in rup_clauses.iter().enumerate() {
        let mut without = rup_clauses.clone();
        without.remove(i);
        changed.push(without);
        for j in 0..clause.len() {
            let mut shorter = rup_clauses.clone();
            shorter[i].remove(j);
            changed.push(shorter);
            let mut negated = rup_clauses.clone();
            negated[i][j] = lit_not(clause[j]);
            changed.push(negated);
        }
    }
    let stride = changed.len().div_ceil(limit).max(1);
    let (mut verified, mut refused) = (0, 0);
    for rup_clauses in changed.into_iter().step_by(stride) {
        let bad = CheckResult::Valid {
            proof: UnsatProof::CdclTheory {
                lemmas: lemmas.clone(),
                splits: splits.clone(),
                rup_clauses,
            },
            stats: CheckStats::default(),
        };
        match verify_result(vc, &bad) {
            Ok(()) => verified += 1,
            Err(_) => refused += 1,
        }
    }
    (verified, refused)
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
    if let CheckResult::Valid { proof, .. } = &res {
        let (_, refused) = verify_changed_traces(&vc, proof, 400);
        assert!(refused > 0, "no changed trace was refused");
    }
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
            "with a learned literal outside the formula",
            tampered(
                lemmas.clone(),
                splits.clone(),
                std::iter::once(vec![u32::MAX])
                    .chain(rup_clauses.iter().cloned())
                    .collect(),
            ),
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
    let mut euf = Euf::new(&vc, &table, CongruenceMode::Complete);
    let mut check = |table: &mut AtomTable, theory: &mut Tableau, stats: &mut CheckStats| {
        let r = check_theory_conjunction::<false>(
            &vc,
            &assigns,
            table,
            theory,
            &mut euf,
            &mut Vec::new(),
            SolveLimits::default(),
            stats,
            None,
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
        multiplier: ExactRat::ONE,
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
    let mut cdcl = CdclState::new(2, 0, 0);
    store(&mut cdcl, vec![lit_pos(0)]);
    assert_eq!(cdcl.propagate(), None);
    assert_eq!(cdcl.add_theory_clause(vec![lit_neg(0)]), Learned::Refuted);
    assert_eq!(cdcl.rup_trace.last(), Some(&[][..]));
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
    // The tableau reservation, the input clause arena with its padding
    // word, and the input clauses' watch lists, which the search charges at
    // setup.
    let mut table = AtomTable::new();
    let clauses = encode_vc(&vc, &mut table, |_, _| {});
    let words: usize = clauses.iter().map(|c| c.len() + 1).sum();
    let mut cdcl = CdclState::new(table.num_vars(), 0, words);
    for c in clauses {
        assert!(matches!(cdcl.add_clause(c), Added::Stored(_)));
    }
    assert_eq!(cdcl.clauses.capacity_bytes(), 4 * (words + 1));
    let setup = (Tableau::new(vc.terms.len(), &table)
        .expect("tableau")
        .reserved_bytes()
        + cdcl.clauses.capacity_bytes()
        + cdcl.watch_bytes()) as u64;
    // A ceiling below the setup ends the search before it starts.
    let ended = |limits| single(&vc, limits, CdclOptions::default()).expect("no internal error");
    let Ended { result, unknown } = ended(ceiling_limits(setup - 8));
    assert_eq!(unknown, Some(UnknownReason::Memory));
    let CheckResult::BudgetExceeded { stats } = result else {
        panic!("expected the ceiling to refuse the setup, got {result:?}");
    };
    assert_eq!(stats.simplex_pivots, 0);
    // The refusal comes before the tableau is allocated.
    let (_, peak) = ergodis_test_alloc::peak_bytes(|| ended(ceiling_limits(setup - 8)));
    assert!((peak as u64) < setup / 8, "{peak} of {setup} bytes");
    // Room for the setup but not for one split atom ends the search.
    let Ended { result, unknown } = ended(ceiling_limits(setup + 256));
    assert_eq!(unknown, Some(UnknownReason::Memory));
    let CheckResult::BudgetExceeded { stats } = result else {
        panic!("expected the ceiling to end the search, got {result:?}");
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
    table.intern(le.clone());
    table.intern(negate_atom(&le));
    assert_eq!(table.num_vars(), 1);
    let split = SplitKind::LinearBranch {
        terms: terms.clone(),
        floor: 0,
    };
    assert!(split_bytes(&split, &table, 0) >= 3 * 100 * TERM + 2 * VAR_BYTES);
    // Nothing new: only the clause and the split.
    assert!(split_bytes(&split, &table, 1) < 2 * 100 * TERM);

    // Premise and Farkas term lists count at capacity, not length, and a
    // multiplier beyond 64 bits by its digits.
    let mut premises = Vec::with_capacity(8);
    premises.push(le);
    let mut farkas_terms = Vec::with_capacity(256);
    farkas_terms.extend_from_slice(&terms);
    let lemma = TheoryLemma {
        premises,
        proof: UnsatProof::Farkas {
            congruences: Vec::new(),
            terms: vec![FarkasTerm {
                terms: farkas_terms,
                bound: 0,
                multiplier: ExactRat::from_i128(1 << 100),
            }],
        },
    };
    let heap = 8 * std::mem::size_of::<Atom>()
        + 100 * TERM
        + std::mem::size_of::<FarkasTerm>()
        + 256 * TERM
        + 3 * 8;
    assert!(lemma_bytes(&lemma) >= heap + 2 * std::mem::size_of::<TheoryLemma>());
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
    let (mut changed_verified, mut changed_refused) = (0, 0);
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
        let early = check_vc_cdcl_with(&vc, SolveLimits::governed_with(Some(1 << 30), None), EARLY)
            .expect("early congruence solves");
        assert_eq!(
            std::mem::discriminant(&cdcl),
            std::mem::discriminant(&early),
            "round {round}: {cdcl:?} vs early congruence {early:?}"
        );
        for res in [&cdcl, &early, &split] {
            if !matches!(res, CheckResult::BudgetExceeded { .. }) {
                verify_result(&vc, res)
                    .unwrap_or_else(|e| panic!("round {round}: {e:?} for {res:?}"));
            }
        }
        if let CheckResult::Valid { proof, .. } = &cdcl {
            let (verified, refused) = verify_changed_traces(&vc, proof, 24);
            changed_verified += verified;
            changed_refused += refused;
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
    // These traces are short and often redundant, so a changed one may
    // still verify; the replay and its reference agreed on each.
    assert!(changed_verified + changed_refused > 100);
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
        let early = check_vc_cdcl_with(&vc, SolveLimits::governed_with(Some(1 << 30), None), EARLY)
            .expect("early congruence solves");
        assert_eq!(
            std::mem::discriminant(&cdcl),
            std::mem::discriminant(&early),
            "round {round}: {cdcl:?} vs early congruence {early:?}"
        );
        for res in [&cdcl, &early, &split] {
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
    let mut cdcl = CdclState::new(4, 0, 0);
    let mut governor = Governor::new(SolveLimits::default(), None);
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

/// Early congruence closure, other options at their defaults.
const EARLY: CdclOptions = CdclOptions {
    congruence: CongruenceMode::Early,
    seed: 0,
};

/// Applications over six variables with shared and nested arguments, and
/// an atom table of equalities and zero differences between the variables.
fn closure_fixture() -> (RefinementVc, AtomTable, Vec<Lit>) {
    let mut terms = vec![TermDef::Zero];
    for i in 1..=6 {
        terms.push(var(&format!("x{i}")));
    }
    for i in 1..=6 {
        terms.push(app(&format!("f(x{i})"), "f", vec![i]));
    }
    // 13..=15: g(x1, x2), g(x3, x4), g(x5, x6); 16, 17: f(f(x1)), f(f(x2)).
    for (a, b) in [(1, 2), (3, 4), (5, 6)] {
        terms.push(app(&format!("g(x{a},x{b})"), "g", vec![a, b]));
    }
    terms.push(app("f(f(x1))", "f", vec![7]));
    terms.push(app("f(f(x2))", "f", vec![8]));
    let vc = RefinementVc {
        terms,
        assumptions: Vec::new(),
        goal: Formula::False,
    };
    let mut table = AtomTable::new();
    let mut lits = Vec::new();
    for a in 1..=6u32 {
        for b in a + 1..=6 {
            if (a + b) % 2 == 0 {
                lits.push(table.intern(Atom::Eq { lhs: a, rhs: b }));
            } else {
                for (lhs, rhs) in [(a, b), (b, a)] {
                    lits.push(table.intern(Atom::DiffLe { lhs, rhs, bound: 0 }));
                }
            }
        }
    }
    (vc, table, lits)
}

/// Assign and retract the fixture's literals at random for `rounds`,
/// stepping the kept closure as the search does. With `verify`, compare it
/// after every step with a closure rebuilt from the assignment, and
/// require every congruence step to hold in the tableau and to have an
/// explanation by true literals. `assigns` and `trail` are the caller's
/// workspace, one entry per literal; nothing else is allocated unless
/// verifying.
#[allow(clippy::too_many_arguments)]
fn drive_closure(
    vc: &RefinementVc,
    lits: &[Lit],
    sigs: &mut Signatures,
    kept: &mut Closure<true>,
    theory: &mut Tableau,
    rng: &mut XorShift,
    rounds: usize,
    verify: bool,
    assigns: &mut [i8],
    trail: &mut Vec<Lit>,
) -> u32 {
    let mut stats = CheckStats::default();
    for _ in 0..rounds {
        let mut low = usize::MAX;
        if !trail.is_empty() && rng.below(4) == 0 {
            low = rng.below(trail.len() as u64) as usize;
            for &l in &trail[low..] {
                assigns[lit_var(l) as usize] = 0;
            }
            trail.truncate(low);
        } else {
            for _ in 0..1 + rng.below(3) {
                let l = lits[rng.below(lits.len() as u64) as usize];
                if assigns[lit_var(l) as usize] == 0 {
                    assigns[lit_var(l) as usize] = if lit_is_neg(l) { -1 } else { 1 };
                    trail.push(l);
                }
            }
        }
        // Every literal is an equality or a zero difference, so all terms
        // equal is a model and no step conflicts.
        kept.undo(low);
        theory
            .sync(trail, low)
            .and_then(|()| theory.check(&mut stats.simplex_pivots, u32::MAX))
            .and_then(|()| {
                kept.step(
                    sigs,
                    trail,
                    assigns,
                    theory,
                    &mut stats,
                    SolveLimits::default(),
                )
            })
            .expect("equalities are consistent");
        if !verify {
            continue;
        }
        let n = vc.terms.len() as u32;
        let mut reference = UnionFind::<false>::new(n as usize);
        for &l in trail.iter() {
            let m = kept.merges[l as usize];
            if m.other == Lit::MAX || lit_val(assigns, m.other) > 0 {
                reference.union(m.a, m.b);
            }
        }
        Signatures::new(vc).close(&mut reference, |_, _| {});
        for a in 0..n {
            for b in 0..n {
                assert_eq!(
                    kept.uf.same(a, b),
                    reference.same(a, b),
                    "terms {a} and {b}"
                );
            }
        }
        for (k, step) in kept.congruences.iter().enumerate() {
            assert!(theory.value(step.lhs) == theory.value(step.rhs));
            let mut why = BTreeSet::new();
            kept.graph
                .explain(vc, &kept.congruences, &BTreeSet::from([k as u32]), &mut why)
                .expect("explained");
            assert!(why.iter().all(|&l| lit_val(assigns, l) > 0));
        }
    }
    stats.congruence_steps
}

#[test]
fn kept_closure_matches_a_rebuilt_one_under_random_backjumps() {
    let (vc, table, lits) = closure_fixture();
    let mut theory = Tableau::new(vc.terms.len(), &table).expect("tableau");
    let mut sigs = Signatures::new(&vc);
    let mut kept = Closure::<true>::new(&vc, &mut sigs, 0);
    kept.track(&table);
    let mut rng = XorShift(0xc105_0e5e_ed5e_ed01);
    let (mut assigns, mut trail) = (vec![0i8; lits.len()], Vec::with_capacity(lits.len()));
    let steps = drive_closure(
        &vc,
        &lits,
        &mut sigs,
        &mut kept,
        &mut theory,
        &mut rng,
        3000,
        true,
        &mut assigns,
        &mut trail,
    );
    assert!(steps > 1000, "{steps} congruence steps");
}

#[test]
fn closure_steps_and_retractions_do_not_allocate_after_setup() {
    let (vc, table, lits) = closure_fixture();
    let mut theory = Tableau::new(vc.terms.len(), &table).expect("tableau");
    let mut sigs = Signatures::new(&vc);
    let mut kept = Closure::<true>::new(&vc, &mut sigs, 0);
    kept.track(&table);
    let mut rng = XorShift(0xa110_c5e5_0000_0001);
    let (mut assigns, mut trail) = (vec![0i8; lits.len()], Vec::with_capacity(lits.len()));
    // The first rounds add the rows of the congruence equalities, within
    // the reserved pool.
    let (steps, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        drive_closure(
            &vc,
            &lits,
            &mut sigs,
            &mut kept,
            &mut theory,
            &mut rng,
            3000,
            false,
            &mut assigns,
            &mut trail,
        )
    });
    assert_eq!(
        events,
        ergodis_test_alloc::AllocationEvents::default(),
        "Closure::step and Closure::undo must not allocate"
    );
    assert!(steps > 1000, "{steps} congruence steps");
}

#[test]
fn applications_congruent_before_any_merge_are_closed_in_early_mode() {
    // Two terms for f(x) with the first below the second: refuted by
    // congruence alone, with no equality literal to trigger a closure.
    let vc = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("x"),
            app("f(x)", "f", vec![1]),
            app("f(x) again", "f", vec![1]),
        ],
        assumptions: vec![diff(2, 3, -1)],
        goal: Formula::False,
    };
    for options in [CdclOptions::default(), EARLY] {
        let res = check_vc_cdcl_with(&vc, SolveLimits::default(), options).expect("solves");
        assert!(
            matches!(res, CheckResult::Valid { .. }),
            "{options:?}: {res:?}"
        );
        verify_result(&vc, &res).expect("certificate verifies");
    }
}

#[test]
fn early_mode_refutes_by_congruence_before_the_assignment_is_complete() {
    // x = y and f(x) < f(y), with twenty free Boolean choices beside them:
    // early mode refutes at level 0, before deciding any.
    let mut assumptions = vec![
        Formula::Atom {
            atom: Atom::Eq { lhs: 1, rhs: 2 },
        },
        diff(3, 4, -1),
    ];
    for k in 0..20 {
        assumptions.push(Formula::Or {
            items: vec![diff(5, 0, k), diff(0, 5, -k - 1)],
        });
    }
    let vc = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("x"),
            var("y"),
            app("f(x)", "f", vec![1]),
            app("f(y)", "f", vec![2]),
            var("w"),
        ],
        assumptions,
        goal: Formula::False,
    };
    let res = check_vc_cdcl_with(&vc, SolveLimits::default(), EARLY).expect("solves");
    verify_result(&vc, &res).expect("certificate verifies");
    let CheckResult::Valid { stats, .. } = res else {
        panic!("expected a refutation, got {res:?}");
    };
    assert_eq!(stats.branches_explored, 0);
}

#[test]
fn twin_applications_a_literal_merges_first_are_closed_once() {
    // f(x) twice, with a literal that equates the two terms: when it is
    // assigned first, closing the twins derives no step, and the closure
    // must still count them closed until that step is retracted.
    let vc = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("x"),
            app("f(x)", "f", vec![1]),
            app("f(x) again", "f", vec![1]),
            var("y"),
            app("f(y)", "f", vec![4]),
        ],
        assumptions: Vec::new(),
        goal: Formula::False,
    };
    let mut table = AtomTable::new();
    let lits = vec![
        table.intern(Atom::Eq { lhs: 2, rhs: 3 }),
        table.intern(Atom::Eq { lhs: 1, rhs: 4 }),
        table.intern(Atom::Eq { lhs: 3, rhs: 5 }),
    ];
    let mut theory = Tableau::new(vc.terms.len(), &table).expect("tableau");
    let mut sigs = Signatures::new(&vc);
    let mut kept = Closure::<true>::new(&vc, &mut sigs, 0);
    assert!(kept.twins);
    kept.track(&table);
    let mut rng = XorShift(0x7715_0000_0000_0001);
    let (mut assigns, mut trail) = (vec![0i8; lits.len()], Vec::with_capacity(lits.len()));
    let batches = kept.batches.capacity();
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        drive_closure(
            &vc,
            &lits,
            &mut sigs,
            &mut kept,
            &mut theory,
            &mut rng,
            2000,
            false,
            &mut assigns,
            &mut trail,
        )
    });
    assert_eq!(
        events,
        ergodis_test_alloc::AllocationEvents::default(),
        "closing twins a literal already merged must not allocate"
    );
    assert_eq!(kept.batches.capacity(), batches);
    drive_closure(
        &vc,
        &lits,
        &mut sigs,
        &mut kept,
        &mut theory,
        &mut rng,
        2000,
        true,
        &mut assigns,
        &mut trail,
    );
}

#[test]
fn a_closure_step_above_level_zero_conflicts_with_a_verified_lemma() {
    // f(x) < f(y) holds at level 0; deciding x = y makes the step that
    // reads it assert f(x) = f(y), which conflicts inside the step.
    let vc = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("x"),
            var("y"),
            app("f(x)", "f", vec![1]),
            app("f(y)", "f", vec![2]),
        ],
        assumptions: Vec::new(),
        goal: Formula::False,
    };
    let mut table = AtomTable::new();
    let less = table.intern(Atom::DiffLe {
        lhs: 3,
        rhs: 4,
        bound: -1,
    });
    let equal = table.intern(Atom::Eq { lhs: 1, rhs: 2 });
    let mut assigns = vec![0i8; table.num_vars()];
    let assign = |assigns: &mut [i8], l: Lit| {
        assigns[lit_var(l) as usize] = if lit_is_neg(l) { -1 } else { 1 };
    };
    let mut theory = Tableau::new(vc.terms.len(), &table).expect("tableau");
    let mut sigs = Signatures::new(&vc);
    let mut kept = Closure::<true>::new(&vc, &mut sigs, 0);
    kept.track(&table);
    let mut stats = CheckStats::default();
    let mut fixpoint = |kept: &mut Closure<true>,
                        theory: &mut Tableau,
                        trail: &[Lit],
                        assigns: &[i8],
                        low: usize| {
        kept.undo(low);
        theory
            .sync(trail, low)
            .and_then(|()| theory.check(&mut stats.simplex_pivots, u32::MAX))
            .and_then(|()| {
                kept.step(
                    &mut sigs,
                    trail,
                    assigns,
                    theory,
                    &mut stats,
                    SolveLimits::default(),
                )
            })
    };
    let mut trail = vec![less];
    assign(&mut assigns, less);
    assert!(fixpoint(&mut kept, &mut theory, &trail, &assigns, usize::MAX).is_ok());
    // The decision at level 1.
    trail.push(equal);
    assign(&mut assigns, equal);
    let Err(Stop::Conflict(conflict)) =
        fixpoint(&mut kept, &mut theory, &trail, &assigns, usize::MAX)
    else {
        panic!("the step must conflict");
    };
    let (clause, lemma) = theory_conflict(&theory, conflict, &table, |used, lits| {
        kept.graph.explain(&vc, &kept.congruences, used, lits)
    })
    .expect("explained");
    let mut blocked = clause.clone();
    blocked.sort_unstable();
    let mut expected = vec![lit_not(less), lit_not(equal)];
    expected.sort_unstable();
    assert_eq!(blocked, expected);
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
    // Backjumping to level 0 retracts the step and its equality.
    trail.pop();
    assigns[lit_var(equal) as usize] = 0;
    assert!(fixpoint(&mut kept, &mut theory, &trail, &assigns, 1).is_ok());
    assert!(kept.congruences.is_empty() && kept.batches.is_empty());
}

/// `n` integers, pairwise distinct, each within `0..=n - 2`: a pigeonhole
/// refutation that takes several restarts. With `applications`, each
/// integer `p` also has a free variable `y` and the application `g(y)`,
/// and neighbouring `y` may be equal, so that the search merges them and
/// congruence closure derives steps along the way.
pub(super) fn pigeons(n: u32, applications: bool) -> RefinementVc {
    let mut terms = vec![TermDef::Zero];
    let mut assumptions = Vec::new();
    for i in 1..=n {
        terms.push(var(&format!("p{i}")));
        assumptions.push(diff(0, i, 0));
        assumptions.push(diff(i, 0, i64::from(n) - 2));
        for j in 1..i {
            assumptions.push(Formula::Atom {
                atom: Atom::Neq { lhs: j, rhs: i },
            });
        }
    }
    if applications {
        // Terms n + 1..=2n are the y, and 2n + 1..=3n the g(y).
        for i in 1..=n {
            terms.push(var(&format!("y{i}")));
        }
        for i in 1..=n {
            terms.push(app(&format!("g(y{i})"), "g", vec![n + i]));
        }
        for i in 1..n {
            assumptions.push(Formula::Or {
                items: vec![
                    Formula::Atom {
                        atom: Atom::Eq {
                            lhs: n + i,
                            rhs: n + i + 1,
                        },
                    },
                    diff(i, 0, 0),
                ],
            });
        }
    }
    RefinementVc {
        terms,
        assumptions,
        goal: Formula::False,
    }
}

#[test]
fn seeds_change_the_path_and_not_the_answer() {
    let vc = pigeons(6, false);
    let limits = SolveLimits::governed_with(Some(1 << 30), None);
    let run = |seed| {
        let options = CdclOptions {
            seed,
            ..CdclOptions::default()
        };
        let res = check_vc_cdcl_with(&vc, limits, options).expect("solves");
        verify_result(&vc, &res).expect("certificate verifies");
        assert!(
            matches!(res, CheckResult::Valid { .. }),
            "seed {seed}: {res:?}"
        );
        res
    };
    let plain = run(0);
    assert_eq!(plain, check_vc_cdcl(&vc, limits).expect("solves"));
    assert_eq!(run(5), run(5));
    assert!((1..=4).any(|seed| run(seed) != plain));
}

#[test]
fn a_set_cancel_flag_stops_the_search_like_a_passed_deadline() {
    let vc = pigeons(7, false);
    let limits = SolveLimits::governed_with(Some(1 << 30), None);
    let cancel = Control::new(None);
    cancel.cancel();
    let run = |control| solo(&vc, limits, CdclOptions::default(), control).expect("runs");
    let Ended {
        result: stopped,
        unknown,
    } = run(Some(&cancel));
    assert_eq!(unknown, Some(UnknownReason::NotRecorded));
    let CheckResult::BudgetExceeded { stats } = stopped else {
        panic!("a cancelled search must stop: {stopped:?}");
    };
    let whole = run(None);
    let CheckResult::Valid { stats: full, .. } = whole.result else {
        panic!("expected a refutation, got {whole:?}");
    };
    // Cancellation is seen at the first complete assignment or after one
    // stride of learned clauses, long before the search ends.
    assert!(stats.branches_explored < full.branches_explored / 4);
    assert_eq!(run(Some(&Control::new(None))), whole);
}

#[test]
fn wide_value_numbering_is_canonical_and_allocation_free() {
    // A chain of doublings makes integral values wider than i64 while each
    // asserted coefficient and bound remains small.
    let n = 69u32;
    let mut table = AtomTable::new();
    let mut trail = Vec::new();
    trail.push(table.intern(Atom::DiffLe {
        lhs: 1,
        rhs: 0,
        bound: 1,
    }));
    trail.push(table.intern(Atom::DiffLe {
        lhs: 0,
        rhs: 1,
        bound: -1,
    }));
    for i in 2..n - 2 {
        let factor = if i == n - 3 { 1 } else { 2 };
        let terms = vec![(i - 1, -factor), (i, 1)];
        let le = Atom::LinearLe { terms, bound: 0 };
        let ge = Atom::LinearLe {
            terms: vec![(i - 1, factor), (i, -1)],
            bound: 0,
        };
        trail.push(table.intern(le));
        trail.push(table.intern(ge));
    }
    // Two additional terms equal the negative of the largest value.
    for i in n - 2..n {
        trail.push(table.intern(Atom::LinearLe {
            terms: vec![(n - 3, 1), (i, 1)],
            bound: 0,
        }));
        trail.push(table.intern(Atom::LinearLe {
            terms: vec![(n - 3, -1), (i, -1)],
            bound: 0,
        }));
    }
    let mut theory = Tableau::new(n as usize, &table).expect("tableau");
    theory.sync(&trail, usize::MAX).expect("bounds");
    theory.check(&mut 0, u32::MAX).expect("feasible");
    for term in [n - 3, n - 2, n - 1] {
        assert!(theory.value(term).is_integer());
        assert!(theory.value(term).to_i64_exact().is_none());
    }
    let mut order = Vec::with_capacity(n as usize);
    let mut values = vec![0; n as usize];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..10 {
            number_values(&theory, &mut order, &mut values);
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    assert!(values[..(n - 3) as usize]
        .windows(2)
        .all(|pair| pair[0] < pair[1]));
    assert_eq!(values[n as usize - 4], values[n as usize - 3]);
    assert_eq!(values[n as usize - 2], values[n as usize - 1]);
    assert!(values[n as usize - 2] < values[0]);
}

#[test]
fn the_cause_of_a_stop_is_the_one_that_was_met() {
    let past = Some(std::time::Instant::now());
    let limits = |max_learned_bytes, deadline| SolveLimits {
        max_learned_bytes,
        deadline,
        ..SolveLimits::default()
    };
    // The clock is read once in a stride of charges that fit.
    let mut late = Governor::new(limits(u64::MAX, past), None);
    for _ in 1..DEADLINE_STRIDE {
        assert!(!late.charge(1));
    }
    assert!(late.charge(1));
    assert_eq!(late.cause(), UnknownReason::Timeout);
    // Past both limits, the bytes are what `charge` met.
    let mut full = Governor::new(limits(10, past), None);
    assert!(full.charge(11));
    assert_eq!(full.cause(), UnknownReason::Memory);
    // At the ceiling there is still room, so only the deadline is met.
    let mut exact = Governor::new(limits(10, past), None);
    assert!(!exact.charge(10));
    assert!(exact.expired());
    assert_eq!(exact.cause(), UnknownReason::Timeout);
    // A cancelled search does not say that it ran out of time.
    let control = Control::new(None);
    control.cancel();
    let cancelled = Governor::new(limits(10, past), Some(&control));
    assert!(cancelled.expired());
    assert_eq!(cancelled.cause(), UnknownReason::NotRecorded);
}

#[test]
fn a_search_says_which_limit_stopped_it() {
    let vc = pigeons(7, false);
    let limits = SolveLimits::governed_with(Some(1 << 30), None);
    let reason = |limits| {
        let ended = single(&vc, limits, CdclOptions::default()).expect("runs");
        ended.unknown
    };
    assert_eq!(reason(limits), None);
    let deadline = Some(std::time::Instant::now());
    let late = SolveLimits { deadline, ..limits };
    assert_eq!(reason(late), Some(UnknownReason::Timeout));
    // Branch and pivot limits are fixed capacities.
    let max_branches = 10;
    let few = SolveLimits {
        max_branches,
        ..limits
    };
    assert_eq!(reason(few), Some(UnknownReason::Capacity));
    let max_simplex_pivots = 5;
    let few = SolveLimits {
        max_simplex_pivots,
        ..limits
    };
    assert_eq!(reason(few), Some(UnknownReason::Capacity));
}

/// The equation `sum coeff * term = bound` as two linear inequalities.
fn equation(terms: Vec<(u32, i64)>, bound: i64) -> [Formula; 2] {
    let negated = terms.iter().map(|&(t, c)| (t, -c)).collect();
    [lin(terms, bound), lin(negated, -bound)]
}

/// Decide `vc` within a small branch budget, so that a search that does not
/// end fails the test instead of running on.
fn decide_quickly(vc: &RefinementVc) -> CheckResult {
    let limits = SolveLimits {
        max_branches: 2000,
        ..SolveLimits::governed_with(Some(1 << 30), None)
    };
    let res = check_vc_cdcl(vc, limits).expect("solves");
    verify_result(vc, &res).expect("certificate verifies");
    res
}

#[test]
fn an_equation_over_unbounded_terms_is_satisfied() {
    // 4 y + 5 x + 5 z = 5 over y = 1, x = 2, z = 3: the integer solutions
    // are y = 5 m, x + z = 1 - 4 m. Splitting single terms never ends,
    // because the others move every rational solution past each bound.
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("y"), var("x"), var("z")],
        assumptions: equation(vec![(1, 4), (2, 5), (3, 5)], 5).into(),
        goal: Formula::False,
    };
    let CheckResult::Invalid { model, .. } = decide_quickly(&vc) else {
        panic!("expected a model");
    };
    let v = &model.values;
    assert_eq!(4 * v[1] + 5 * v[2] + 5 * v[3], 5);
}

#[test]
fn an_equation_with_large_coprime_coefficients_is_satisfied() {
    // 1000000007 x - 998244353 y = 1 has integer solutions because the
    // coefficients are coprime; the smallest have |x|, |y| below 10^9.
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("x"), var("y")],
        assumptions: equation(vec![(1, 1_000_000_007), (2, -998_244_353)], 1).into(),
        goal: Formula::False,
    };
    let CheckResult::Invalid { model, .. } = decide_quickly(&vc) else {
        panic!("expected a model");
    };
    let (x, y) = (i128::from(model.values[1]), i128::from(model.values[2]));
    assert_eq!(1_000_000_007 * x - 998_244_353 * y, 1);
}

#[test]
fn equations_without_integer_solutions_are_refuted_by_a_linear_branch() {
    // x + 2 y = 1 makes x odd and x - 2 z = 0 makes it even; every term
    // alone has rational solutions on both sides of any split.
    let mut assumptions = Vec::new();
    assumptions.extend(equation(vec![(1, 1), (2, 2)], 1));
    assumptions.extend(equation(vec![(1, 1), (3, -2)], 0));
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("x"), var("y"), var("z")],
        assumptions,
        goal: Formula::False,
    };
    let res = decide_quickly(&vc);
    let CheckResult::Valid {
        proof: UnsatProof::CdclTheory { ref splits, .. },
        ..
    } = res
    else {
        panic!("expected a refutation, got {res:?}");
    };
    // The equations fix y + z at 1/2: the cut splits that form at 0.
    let cut = |terms: &[(u32, i64)], floor: i64| match terms {
        [(2, 1), (3, 1)] => floor == 0,
        [(2, -1), (3, -1)] => floor == -1,
        _ => false,
    };
    assert!(
        splits
            .iter()
            .any(|s| matches!(s, SplitKind::LinearBranch { terms, floor } if cut(terms, *floor))),
        "{splits:?}"
    );
}

#[test]
fn equations_with_large_coefficients_without_integer_solutions_are_refuted() {
    // 1262408 x1 + 2221614 x4 - 160747 x0 = 280940 and
    // 201664 x1 + 372030 x4 - 834887 x0 = 280931 have rational but no
    // integer solutions; the echelon form's fixed forms have coefficients
    // near 4 * 10^18, past the limits of a split, and the shortened ones fit.
    let mut assumptions = Vec::new();
    assumptions.extend(equation(
        vec![(2, 1_262_408), (5, 2_221_614), (1, -160_747)],
        280_940,
    ));
    assumptions.extend(equation(
        vec![(2, 201_664), (5, 372_030), (1, -834_887)],
        280_931,
    ));
    let vc = RefinementVc {
        terms: xs(5),
        assumptions,
        goal: Formula::False,
    };
    let res = decide_quickly(&vc);
    assert!(matches!(res, CheckResult::Valid { .. }), "{res:?}");
}

#[test]
fn an_equation_beside_an_inequality_is_satisfied() {
    // 5 x0 + x2 = -12 and 40 x1 - 5 x2 + x4 <= 4 over x0, x1, x2, x4 =
    // terms 1, 2, 3, 4: the parameter of the equation and the inequality's
    // other terms move together, so splits on the equation alone do not end.
    let mut assumptions = Vec::new();
    assumptions.extend(equation(vec![(1, 5), (3, 1)], -12));
    assumptions.push(lin(vec![(2, 40), (3, -5), (4, 1)], 4));
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("x0"), var("x1"), var("x2"), var("x4")],
        assumptions,
        goal: Formula::False,
    };
    let CheckResult::Invalid { model, .. } = decide_quickly(&vc) else {
        panic!("expected a model");
    };
    let v = &model.values;
    assert_eq!(5 * v[1] + v[3], -12);
    assert!(40 * v[2] - 5 * v[3] + v[4] <= 4);
}

/// Terms `x0..x(n-1)` as terms `1..=n`.
fn xs(n: usize) -> Vec<TermDef> {
    std::iter::once(TermDef::Zero)
        .chain((0..n).map(|i| var(&format!("x{i}"))))
        .collect()
}

#[test]
fn equations_with_large_coefficients_and_large_rational_values_are_satisfied() {
    // 6 x4 - 86 x2 + 600970842 x1 = -287560702,
    // x0 - 42 x1 - 441630707 x2 = 7 and 2 x1 + 96 x5 - 23 x3 = -7: the
    // first rational solution has values near 10^16, past the range the
    // search splits, and forms of the solutions with coefficients near
    // 10^13.
    let mut assumptions = Vec::new();
    assumptions.extend(equation(
        vec![(5, 6), (3, -86), (2, 600_970_842)],
        -287_560_702,
    ));
    assumptions.extend(equation(vec![(1, 1), (2, -42), (3, -441_630_707)], 7));
    assumptions.extend(equation(vec![(2, 2), (6, 96), (4, -23)], -7));
    let vc = RefinementVc {
        terms: xs(6),
        assumptions,
        goal: Formula::False,
    };
    let CheckResult::Invalid { model, .. } = decide_quickly(&vc) else {
        panic!("expected a model");
    };
    let v: Vec<i128> = model.values.iter().map(|&x| i128::from(x)).collect();
    assert_eq!(6 * v[5] - 86 * v[3] + 600_970_842 * v[2], -287_560_702);
    assert_eq!(v[1] - 42 * v[2] - 441_630_707 * v[3], 7);
    assert_eq!(2 * v[2] + 96 * v[6] - 23 * v[4], -7);
}

#[test]
fn an_equation_with_widely_spaced_solutions_beside_inequalities_is_satisfied() {
    // 567070809 x0 + 72 x1 = 522958734 has integer solutions about 6 * 10^7
    // apart in x1, so rounding to one moves x1 past the slack of
    // -78117625 x3 - x0 - 12 x1 <= -183532500 and past earlier splits on x0.
    let mut assumptions = Vec::new();
    assumptions.extend(equation(vec![(1, 567_070_809), (2, 72)], 522_958_734));
    assumptions.push(lin(vec![(4, -78_117_625), (1, -1), (2, -12)], -183_532_500));
    assumptions.push(lin(vec![(3, 1), (4, 66), (1, -44)], -48_919_123));
    let vc = RefinementVc {
        terms: xs(5),
        assumptions,
        goal: Formula::False,
    };
    let CheckResult::Invalid { model, .. } = decide_quickly(&vc) else {
        panic!("expected a model");
    };
    let v: Vec<i128> = model.values.iter().map(|&x| i128::from(x)).collect();
    assert_eq!(567_070_809 * v[1] + 72 * v[2], 522_958_734);
    assert!(-78_117_625 * v[4] - v[1] - 12 * v[2] <= -183_532_500);
    assert!(v[3] + 66 * v[4] - 44 * v[1] <= -48_919_123);
}

#[test]
fn one_inequality_over_unbounded_terms_is_satisfied() {
    // 18 y + z - 44 x <= -1, with x, y and z terms 1, 2 and 3. Each split moves the
    // rational solution one step along an unbounded edge and leaves x or y
    // fractional again; z = -1 with x = y = 0 satisfies it.
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("x"), var("y"), var("z")],
        assumptions: vec![lin(vec![(2, 18), (3, 1), (1, -44)], -1)],
        goal: Formula::False,
    };
    let CheckResult::Invalid { model, .. } = decide_quickly(&vc) else {
        panic!("expected a model");
    };
    let v = &model.values;
    assert!(18 * v[2] + v[3] - 44 * v[1] <= -1, "{v:?}");
}

#[test]
fn two_inequalities_over_unbounded_terms_are_satisfied() {
    // 2 x1 + x3 < 34 x2 < 2 x0 + x1, with x0 to x3 terms 1 to 4; x0 = 1,
    // x1 = x2 = 0, x3 = -1 satisfies both.
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, var("x0"), var("x1"), var("x2"), var("x3")],
        assumptions: vec![
            lin(vec![(2, 2), (4, 1), (3, -34)], -1),
            lin(vec![(3, 34), (1, -2), (2, -1)], -1),
        ],
        goal: Formula::False,
    };
    let CheckResult::Invalid { model, .. } = decide_quickly(&vc) else {
        panic!("expected a model");
    };
    let v = &model.values;
    assert!(2 * v[2] + v[4] - 34 * v[3] <= -1, "{v:?}");
    assert!(34 * v[3] - 2 * v[1] - v[2] <= -1, "{v:?}");
}

#[test]
fn an_exhausted_theory_check_past_the_deadline_is_a_timeout() {
    let limits = |timeout| SolveLimits::governed_with(Some(1 << 30), timeout);
    let past = limits(Some(std::time::Duration::ZERO));
    assert_eq!(
        exhausted(&Governor::new(past, None)),
        UnknownReason::Timeout
    );
    let open = limits(None);
    assert_eq!(
        exhausted(&Governor::new(open, None)),
        UnknownReason::Capacity
    );
}
