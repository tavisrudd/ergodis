use super::*;
use crate::cnf::{lit_is_neg, lit_neg, lit_pos};
use crate::test_cnf::{random_cnf, XorShift};

#[test]
fn a_rup_trace_refutes_its_clauses() {
    // (a | b) (a | !b) (!a | b) (!a | !b): learning (a) then the empty
    // clause refutes it.
    let (a, b) = (0, 1);
    let given = vec![
        vec![lit_pos(a), lit_pos(b)],
        vec![lit_pos(a), lit_neg(b)],
        vec![lit_neg(a), lit_pos(b)],
        vec![lit_neg(a), lit_neg(b)],
    ];
    check(2, given.clone(), &[vec![lit_pos(a)]], None).expect("refutation");
    check(2, given.clone(), &[vec![lit_pos(a)], Vec::new()], None).expect("explicit empty clause");
    // The empty clause alone is not a RUP consequence of these clauses.
    assert!(check(2, given.clone(), &[Vec::new()], None).is_err());
    // A clause that does not follow is rejected even if later ones would refute.
    let sat = vec![vec![lit_pos(a), lit_pos(b)]];
    assert!(check(2, sat.clone(), &[vec![lit_neg(a)], Vec::new()], None).is_err());
    assert!(
        check(2, sat, &[], None).is_err(),
        "satisfiable clauses are not refuted"
    );
}

#[test]
fn replay_undoes_each_check_exactly() {
    // A chain x0 -> x1 -> ... -> x7 with (!x7) makes (!x0) RUP; checking it
    // assigns and undoes the whole chain, after which (x0) must still be
    // refuted through the base.
    let mut given: Vec<Vec<Lit>> = (0..7).map(|v| vec![lit_neg(v), lit_pos(v + 1)]).collect();
    given.push(vec![lit_neg(7)]);
    given.push(vec![lit_pos(0), lit_pos(8)]);
    given.push(vec![lit_pos(0), lit_neg(8)]);
    check(9, given, &[vec![lit_neg(0)], vec![lit_pos(8)]], None).expect("refutation");
}

/// Whether unit propagation over `clauses` from the `assumed` literals
/// reaches a conflict, by repeated full scans.
fn scan_conflict(clauses: &[Vec<Lit>], assumed: &[Lit]) -> bool {
    let mut value = std::collections::BTreeMap::new();
    for &l in assumed {
        if value.insert(lit_var(l), !lit_is_neg(l)) == Some(lit_is_neg(l)) {
            return true;
        }
    }
    let lit_value = |value: &std::collections::BTreeMap<u32, bool>, l: Lit| {
        value.get(&lit_var(l)).map(|&v| v != lit_is_neg(l))
    };
    loop {
        let mut changed = false;
        for c in clauses {
            if c.iter().any(|&l| lit_value(&value, l) == Some(true)) {
                continue;
            }
            let mut open: Vec<Lit> = c
                .iter()
                .copied()
                .filter(|&l| lit_value(&value, l).is_none())
                .collect();
            open.sort_unstable();
            open.dedup();
            match open.as_slice() {
                [] => return true,
                [l] => {
                    value.insert(lit_var(*l), !lit_is_neg(*l));
                    changed = true;
                }
                _ => {}
            }
        }
        if !changed {
            return false;
        }
    }
}

#[test]
fn replay_agrees_with_scanning_propagation_on_random_cnf() {
    let mut rng = XorShift(0x2545_f491_4f6c_dd1d);
    for round in 0..3000 {
        let (n, mut clauses) = random_cnf(&mut rng);
        let learned = clauses.pop().expect("one clause at least");
        let negated: Vec<Lit> = learned.iter().map(|&l| lit_not(l)).collect();
        let mut with_learned = clauses.clone();
        with_learned.push(learned.clone());
        let expected = scan_conflict(&clauses, &[])
            || (scan_conflict(&clauses, &negated) && scan_conflict(&with_learned, &[]));
        assert_eq!(
            check(n as usize, clauses.clone(), &[learned], None).is_ok(),
            expected,
            "round {round}"
        );
    }
}

#[test]
fn a_literal_outside_the_formula_is_refused_before_sizing_tables() {
    // (a) (!a) is refuted with no learned clause; a trace literal naming a
    // variable the formula does not have must be refused, not sized for.
    let given = vec![vec![lit_pos(0)], vec![lit_neg(0)]];
    check(1, given.clone(), &[], None).expect("refutation");
    for outside in [u32::MAX, u32::MAX - 1, lit_pos(1), lit_neg(1)] {
        let err = check(1, given.clone(), &[vec![lit_pos(0), outside]], None)
            .expect_err("literal outside the formula");
        assert!(err.0.contains("outside the formula"), "{}", err.0);
    }
}

/// Every clause over `n` variables that mentions each variable once, which
/// together are unsatisfiable, and a trace that resolves them down to the
/// empty clause: all clauses over the first `n - 1` variables, then over
/// the first `n - 2`, and so on.
fn full_formula_and_trace(n: u32) -> (Vec<Vec<Lit>>, Vec<Vec<Lit>>) {
    let over = |vars: u32| {
        (0..1u32 << vars).map(move |signs| {
            (0..vars)
                .map(|v| {
                    if signs >> v & 1 == 0 {
                        lit_pos(v)
                    } else {
                        lit_neg(v)
                    }
                })
                .collect::<Vec<Lit>>()
        })
    };
    (over(n).collect(), (0..n).rev().flat_map(over).collect())
}

#[test]
fn a_resolution_trace_of_the_full_formula_is_accepted_until_a_clause_is_changed() {
    let (given, trace) = full_formula_and_trace(6);
    check(6, given.clone(), &trace, None).expect("refutation");
    // Without one given clause the formula is satisfiable, so the trace
    // must be refused, whichever clause is missing.
    for missing in 0..given.len() {
        let mut fewer = given.clone();
        fewer.remove(missing);
        assert!(check(6, fewer, &trace, None).is_err(), "without {missing}");
    }
    // A learned clause that lost a literal is not a RUP consequence here.
    let mut shortened = trace.clone();
    shortened[0].pop();
    assert!(check(6, given, &shortened, None).is_err());
}

/// The watch invariants at the base: each active clause of two or more
/// literals is watched exactly by its first two, every blocker is a literal
/// of its clause, and a clause with a false watched literal is satisfied.
fn assert_watches_valid(r: &Replay, active: usize) {
    let clause = |c: usize| &r.lits[r.start[c] as usize..r.start[c + 1] as usize];
    let mut entries = 0;
    for l in 0..r.watch_len.len() {
        let from = r.watch_start[l] as usize;
        for w in &r.watch[from..from + r.watch_len[l] as usize] {
            let lits = clause(w.clause as usize);
            assert!((w.clause as usize) < active && lits.len() >= 2);
            assert!(lits[..2].contains(&(l as Lit)), "watched literal leads");
            assert!(lits.contains(&w.blocker), "blocker is in its clause");
            entries += 1;
        }
    }
    let watched = (0..active).filter(|&c| clause(c).len() >= 2);
    assert_eq!(entries, 2 * watched.clone().count());
    for c in watched {
        let lits = clause(c);
        assert_ne!(lits[0], lits[1]);
        if lits[..2].iter().any(|&l| r.value(l) < 0) {
            assert!(lits.iter().any(|&l| r.value(l) > 0), "clause {c}");
        }
    }
}

/// A random clause of zero to three literals over `n` variables.
fn random_clause(rng: &mut XorShift, n: u32) -> Vec<Lit> {
    (0..rng.below(4))
        .map(|_| {
            let v = rng.below(u64::from(n)) as u32;
            if rng.below(2) == 0 {
                lit_pos(v)
            } else {
                lit_neg(v)
            }
        })
        .collect()
}

#[test]
fn replay_agrees_with_the_reference_on_random_traces_and_keeps_its_watches() {
    let mut rng = XorShift(0x9e37_79b9_7f4a_7c15);
    let (mut accepted, mut refused) = (0, 0);
    for round in 0..4000 {
        let (n, given) = random_cnf(&mut rng);
        // A trace of clauses the formula implies by propagation, with now
        // and then one that it may not imply.
        let mut trace: Vec<Vec<Lit>> = Vec::new();
        for _ in 0..rng.below(12) {
            let clause = random_clause(&mut rng, n);
            let so_far: Vec<Vec<Lit>> = given.iter().chain(&trace).cloned().collect();
            let negated: Vec<Lit> = clause.iter().map(|&l| lit_not(l)).collect();
            if scan_conflict(&so_far, &negated) || rng.below(16) == 0 {
                trace.push(clause);
            }
        }
        let got = check(n as usize, given.clone(), &trace, None);
        assert_eq!(
            got.clone().map(|_| ()).map_err(|e| e.0),
            reference::check(n as usize, &given, &trace),
            "round {round}"
        );
        if got.is_ok() {
            accepted += 1;
        } else {
            refused += 1;
        }

        // The same replay step by step, with the watches checked after
        // every clause; it stops where `check` stops.
        let all: Vec<&[Lit]> = given.iter().chain(&trace).map(Vec::as_slice).collect();
        let mut r = Replay::new(n as usize, &all);
        for c in 0..all.len() {
            if c >= given.len() && !r.implied(c) {
                break;
            }
            assert_watches_valid(&r, c);
            if r.activate(c) {
                break;
            }
            assert_watches_valid(&r, c + 1);
        }
    }
    assert!(accepted > 200 && refused > 200, "{accepted} {refused}");
}

#[test]
fn replaying_learned_clauses_does_not_allocate_after_setup() {
    let (given, trace) = full_formula_and_trace(9);
    let all: Vec<&[Lit]> = given.iter().chain(&trace).map(Vec::as_slice).collect();
    let mut r = Replay::new(9, &all);
    let (refuted, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for c in 0..all.len() {
            assert!(c < given.len() || r.implied(c), "clause {c}");
            if r.activate(c) {
                return true;
            }
        }
        false
    });
    assert!(refuted);
    assert_eq!(
        events,
        ergodis_test_alloc::AllocationEvents::default(),
        "the replay must not allocate after setup"
    );
}
