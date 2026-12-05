use super::*;
use crate::cnf::{lit_neg, lit_pos};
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
    check(given.clone(), &[vec![lit_pos(a)]], None).expect("refutation");
    check(given.clone(), &[vec![lit_pos(a)], Vec::new()], None).expect("explicit empty clause");
    // The empty clause alone is not a RUP consequence of these clauses.
    assert!(check(given.clone(), &[Vec::new()], None).is_err());
    // A clause that does not follow is rejected even if later ones would refute.
    let sat = vec![vec![lit_pos(a), lit_pos(b)]];
    assert!(check(sat.clone(), &[vec![lit_neg(a)], Vec::new()], None).is_err());
    assert!(
        check(sat, &[], None).is_err(),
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
    check(given, &[vec![lit_neg(0)], vec![lit_pos(8)]], None).expect("refutation");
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
        let (_, mut clauses) = random_cnf(&mut rng);
        let learned = clauses.pop().expect("one clause at least");
        let negated: Vec<Lit> = learned.iter().map(|&l| lit_not(l)).collect();
        let mut with_learned = clauses.clone();
        with_learned.push(learned.clone());
        let expected = scan_conflict(&clauses, &[])
            || (scan_conflict(&clauses, &negated) && scan_conflict(&with_learned, &[]));
        assert_eq!(
            check(clauses.clone(), &[learned], None).is_ok(),
            expected,
            "round {round}"
        );
    }
}
