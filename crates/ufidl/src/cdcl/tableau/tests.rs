use super::*;
use crate::cdcl::lit_not;
use crate::contract::{Formula, RefinementVc, TermDef, UnsatProof};
use crate::simplex::{solve_dual_simplex, LinearRow, SimplexOutcome};
use crate::test_cnf::XorShift;
use crate::verify::verify_unsat;

fn diff(lhs: u32, rhs: u32, bound: i64) -> Atom {
    Atom::DiffLe { lhs, rhs, bound }
}

fn vc_over(n_terms: usize, premises: Vec<Atom>) -> RefinementVc {
    let mut terms = vec![TermDef::Zero];
    for i in 1..n_terms {
        terms.push(TermDef::Var {
            name: format!("x{i}"),
        });
    }
    RefinementVc {
        terms,
        assumptions: premises
            .into_iter()
            .map(|atom| Formula::Atom { atom })
            .collect(),
        goal: Formula::False,
    }
}

/// Check that `conflict` has a Farkas proof the verifier accepts from its
/// premise literals alone.
fn assert_verified(t: &Tableau, table: &AtomTable, n_terms: usize, conflict: Conflict) {
    let mut lits = BTreeSet::new();
    let mut steps = BTreeSet::new();
    let terms = t.explain(conflict, &mut lits, &mut steps);
    assert!(steps.is_empty());
    let premises = lits.iter().filter_map(|&l| table.atom_of(l)).collect();
    let proof = UnsatProof::Farkas {
        congruences: Vec::new(),
        terms,
    };
    verify_unsat(&vc_over(n_terms, premises), &proof).expect("Farkas explanation verifies");
}

fn conflict_of(r: Result<(), Stop>) -> Option<Conflict> {
    match r {
        Ok(()) => None,
        Err(Stop::Conflict(c)) => Some(c),
        Err(Stop::Exhausted) => panic!("capacity exhausted"),
        Err(Stop::Internal(why)) => panic!("internal error: {why}"),
    }
}

fn run(t: &mut Tableau, trail: &[Lit], low: usize) -> Option<Conflict> {
    let mut pivots = 0;
    conflict_of(
        t.sync(trail, low)
            .and_then(|()| t.check(&mut pivots, u32::MAX)),
    )
}

#[test]
fn bounds_retract_on_backtrack() {
    let mut table = AtomTable::new();
    let x_le_y = table.intern(diff(1, 2, 0));
    let y_le_3 = table.intern(diff(2, 0, 3));
    let x_ge_5 = table.intern(diff(0, 1, -5));
    let mut t = Tableau::new(3, &table).expect("tableau");
    assert!(run(&mut t, &[x_le_y, y_le_3], usize::MAX).is_none());
    let c = run(&mut t, &[x_le_y, y_le_3, x_ge_5], usize::MAX).expect("x >= 5 > y >= x");
    assert_verified(&t, &table, 3, c);
    // Retract `x >= 5`: feasible again with the same tableau.
    assert!(run(&mut t, &[x_le_y, y_le_3], 2).is_none());
    // Replace `y <= 3` by its negation: `x >= 5` now fits.
    assert!(run(&mut t, &[x_le_y, lit_not(y_le_3), x_ge_5], 1).is_none());
    assert!(t.value(1).cmp_int(5) != Ordering::Less);
    assert!(t.value(2).cmp_int(4) != Ordering::Less);
}

#[test]
fn crossing_bounds_and_constant_atoms_explain() {
    let mut table = AtomTable::new();
    let le = table.intern(Atom::LinearLe {
        terms: vec![(1, 2), (2, 2)],
        bound: 3,
    });
    let ge = table.intern(Atom::LinearLe {
        terms: vec![(1, -1), (2, -1)],
        bound: -2,
    });
    let never = table.intern(diff(1, 1, -1));
    let mut t = Tableau::new(3, &table).expect("tableau");
    let c = run(&mut t, &[le, ge], usize::MAX).expect("x + y <= 1 and x + y >= 2");
    assert!(matches!(c, Conflict::Bound { .. }));
    assert_verified(&t, &table, 3, c);
    let c = run(&mut t, &[never], 0).expect("0 <= -1");
    assert!(matches!(c, Conflict::Constant { .. }));
    assert_verified(&t, &table, 3, c);
}

#[test]
fn agrees_with_from_scratch_simplex_on_random_systems() {
    let mut rng = XorShift(0x9e37_79b9_7f4a_7c15);
    let (mut sat, mut unsat) = (0, 0);
    for _ in 0..400 {
        let n_terms = 4;
        let mut table = AtomTable::new();
        let mut rows = Vec::new();
        let mut trail = Vec::new();
        for _ in 0..3 + rng.below(6) {
            let terms: Vec<(u32, i64)> = (1..n_terms as u32)
                .map(|v| (v, rng.below(7) as i64 - 3))
                .collect();
            let (terms, bound) =
                gcd_tighten_linear(&terms, rng.below(13) as i64 - 6).expect("small forms merge");
            trail.push(table.intern(Atom::LinearLe {
                terms: terms.clone(),
                bound,
            }));
            rows.push(LinearRow { terms, bound });
        }
        if trail.iter().any(|&l| trail.contains(&lit_not(l))) {
            continue;
        }
        let mut t = Tableau::new(n_terms, &table).expect("tableau");
        let mut pivots = 0;
        let old = solve_dual_simplex(n_terms, &rows, u32::MAX, &mut pivots);
        match (run(&mut t, &trail, usize::MAX), old) {
            (None, SimplexOutcome::Feasible(_)) => {
                sat += 1;
                for row in &rows {
                    let mut sum = ExactRat::ZERO;
                    for &(v, c) in &row.terms {
                        sum = &sum + &(&ExactRat::from_i64(c) * t.value(v));
                    }
                    assert!(sum.cmp_int(row.bound) != Ordering::Greater, "{row:?}");
                }
            }
            (Some(c), SimplexOutcome::Unsat(_)) => {
                unsat += 1;
                assert_verified(&t, &table, n_terms, c);
            }
            (new, old) => panic!("disagree on {rows:?}: {new:?} vs {old:?}"),
        }
    }
    assert!(sat > 50 && unsat > 50, "{sat} feasible, {unsat} infeasible");
}

#[test]
fn assert_check_and_backtrack_do_not_allocate_after_setup() {
    // A chain x1 <= x2 <= ... <= x8 with bounds at both ends that force
    // pivots, and a final bound that conflicts.
    let n_terms = 9;
    let mut table = AtomTable::new();
    let mut trail = Vec::new();
    for v in 1..8 {
        trail.push(table.intern(diff(v, v + 1, -1)));
    }
    trail.push(table.intern(diff(0, 1, -2)));
    trail.push(table.intern(diff(8, 0, 20)));
    let feasible = trail.len();
    trail.push(table.intern(diff(8, 0, 5)));
    let mut t = Tableau::new(n_terms, &table).expect("tableau");
    let round = |t: &mut Tableau| {
        assert!(run(t, &trail[..feasible], 0).is_none());
        assert!(run(t, &trail, usize::MAX).is_some());
    };
    round(&mut t);
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..100 {
            round(&mut t);
        }
    });
    assert_eq!(
        events,
        ergodis_test_alloc::AllocationEvents::default(),
        "bound assertion, pivoting, check and backtrack must not allocate"
    );
}

#[test]
fn explaining_a_conflict_allocates_only_its_lists() {
    // x1 <= x2 - 1 <= ... with 2 * x1 + 3 * x8 at least 40 and x8 at most
    // 5: a row conflict whose multipliers come from the tableau's rows. They
    // fit 64 bits; a multiplier past 64 bits is still cloned with its digits.
    let n_terms = 9;
    let mut table = AtomTable::new();
    let mut trail = Vec::new();
    for v in 1..8 {
        trail.push(table.intern(diff(v, v + 1, -1)));
    }
    trail.push(table.intern(Atom::LinearLe {
        terms: vec![(1, -2), (8, -3)],
        bound: -40,
    }));
    trail.push(table.intern(diff(8, 0, 5)));
    let mut t = Tableau::new(n_terms, &table).expect("tableau");
    let c = run(&mut t, &trail, usize::MAX).expect("2 * x1 + 3 * x8 <= 2 * (5 - 7) + 15 < 40");
    assert!(matches!(c, Conflict::Row { .. }), "{c:?}");
    assert_verified(&t, &table, n_terms, c);
    // The first explanation fills the reason sets; the second inserts
    // nothing new into them.
    let (mut lits, mut steps) = (BTreeSet::new(), BTreeSet::new());
    t.explain(c, &mut lits, &mut steps);
    let (terms, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        t.explain(c, &mut lits, &mut steps)
    });
    assert!(terms.iter().any(|f| f.multiplier != ExactRat::ONE));
    let lists = 1 + terms.iter().filter(|f| !f.terms.is_empty()).count();
    assert_eq!(
        events.allocations, lists as u64,
        "only the term list and each term's coefficients allocate, never a multiplier"
    );
}

#[test]
fn checks_past_the_bland_threshold_end_with_the_right_answer() {
    // x1 >= 0 and x_v <= x_{v+1} - 1 up a long chain: every chain row
    // starts below its bound, so one check takes more than BLAND_AFTER
    // pivots and finishes under Bland's rule.
    let n_terms = 2 * BLAND_AFTER as usize;
    let last = n_terms as u32 - 1;
    let mut table = AtomTable::new();
    let mut trail = vec![table.intern(diff(0, 1, 0))];
    for v in 1..last {
        trail.push(table.intern(diff(v, v + 1, -1)));
    }
    let fits = table.intern(diff(last, 0, i64::from(last) - 1));
    let too_low = table.intern(diff(last, 0, i64::from(last) - 2));
    for (top, feasible) in [(fits, true), (too_low, false)] {
        let mut t = Tableau::new(n_terms, &table).expect("tableau");
        let mut with_top = trail.clone();
        with_top.push(top);
        let mut pivots = 0;
        let r = t
            .sync(&with_top, usize::MAX)
            .and_then(|()| t.check(&mut pivots, u32::MAX));
        assert!(pivots > BLAND_AFTER, "{pivots} pivots");
        match conflict_of(r) {
            None => {
                assert!(feasible);
                assert!(t.value(1).cmp_int(0) != Ordering::Less);
                for v in 1..last {
                    let gap = t.value(v + 1) - t.value(v);
                    assert!(gap.cmp_int(1) != Ordering::Less, "x{v} and x{}", v + 1);
                }
                assert!(t.value(last).cmp_int(i64::from(last) - 1) != Ordering::Greater);
            }
            Some(c) => {
                assert!(!feasible);
                assert_verified(&t, &table, n_terms, c);
            }
        }
    }
}

#[test]
fn literal_tables_grow_past_the_split_reserve() {
    let mut table = AtomTable::new();
    let x_le_0 = table.intern(diff(1, 0, 0));
    let mut t = Tableau::new(2, &table).expect("tableau");
    let mut last = x_le_0;
    for k in 1..=EXTRA_ATOMS as i64 + 8 {
        last = table.intern(diff(0, 1, -k));
    }
    t.register(&table).expect("tables grow");
    // `x >= big` against `x <= 0` still explains from the grown tables.
    let c = run(&mut t, &[x_le_0, last], usize::MAX).expect("x <= 0 and x >= big");
    assert_verified(&t, &table, 2, c);
}

#[test]
fn row_direction_is_the_integer_part_of_a_fractional_row() {
    // c - 4a - 4b = 0 with c = 2: a + b = 1/2 in the relaxation.
    let mut table = AtomTable::new();
    let row = [(3, 1), (1, -4), (2, -4)];
    let le = table.intern(Atom::LinearLe {
        terms: row.to_vec(),
        bound: 0,
    });
    let ge = table.intern(Atom::LinearLe {
        terms: row.iter().map(|&(t, c)| (t, -c)).collect(),
        bound: 0,
    });
    let c_is_2 = [table.intern(diff(3, 0, 2)), table.intern(diff(0, 3, -2))];
    let mut t = Tableau::new(4, &table).expect("tableau");
    assert!(run(&mut t, &[le, ge, c_is_2[0], c_is_2[1]], usize::MAX).is_none());
    let fractional = (1..4)
        .find(|&x| !t.value(x).is_integer())
        .expect("a or b fractional");
    let (terms, floor) = t.row_direction(fractional).expect("basic and fractional");
    let mut value = ExactRat::ZERO;
    for &(x, c) in &terms {
        value = &value + &(&ExactRat::from_i64(c) * t.value(x));
    }
    assert!(!value.is_integer());
    assert_eq!(value.floor_i64(), Some(floor));
    // Every coefficient is an integer and the form keeps a and b together.
    assert!(terms.iter().any(|&(x, _)| x == 1) && terms.iter().any(|&(x, _)| x == 2));
}

#[test]
fn an_unregistered_literal_is_an_internal_error() {
    let mut table = AtomTable::new();
    let known = table.intern(diff(1, 0, 3));
    let mut t = Tableau::new(2, &table).expect("tableau");
    let unknown = table.intern(diff(1, 0, 1));
    assert!(matches!(
        t.sync(&[known, unknown], usize::MAX),
        Err(Stop::Internal(_))
    ));
}

/// The from-scratch rows of the literals on `trail`.
fn scratch_rows(table: &AtomTable, trail: &[Lit]) -> Vec<LinearRow> {
    trail
        .iter()
        .map(|&l| {
            let (terms, bound) = match table.atom_of(l).expect("atom") {
                Atom::LinearLe { terms, bound } => (terms, bound),
                Atom::DiffLe { lhs, rhs, bound } => (vec![(lhs, 1), (rhs, -1)], bound),
                other => panic!("unexpected atom {other:?}"),
            };
            let (terms, bound) = gcd_tighten_linear(&terms, bound).expect("small forms merge");
            LinearRow { terms, bound }
        })
        .collect()
}

/// Every column's row list holds exactly the rows a scan finds it in.
fn assert_column_lists_match_a_scan(t: &mut Tableau) {
    rows::tests::assert_lists_match_a_scan(&mut t.rows, t.cols.len() as u32);
}

#[test]
fn retraction_agrees_with_from_scratch_solves_under_random_backtracking() {
    let mut rng = XorShift(0x2545_f491_4f6c_dd1d);
    let n_terms = 4;
    let (mut sat, mut unsat) = (0, 0);
    for _ in 0..60 {
        let mut table = AtomTable::new();
        let mut atoms = Vec::new();
        for _ in 0..10 {
            let lit = if rng.below(3) == 0 {
                let lhs = rng.below(n_terms as u64) as u32;
                let rhs = rng.below(n_terms as u64) as u32;
                table.intern(diff(lhs, rhs, rng.below(9) as i64 - 4))
            } else {
                let terms = (1..n_terms as u32)
                    .map(|v| (v, rng.below(7) as i64 - 3))
                    .collect();
                table.intern(Atom::LinearLe {
                    terms,
                    bound: rng.below(13) as i64 - 6,
                })
            };
            atoms.push(lit);
        }
        let mut t = Tableau::new(n_terms, &table).expect("tableau");
        let mut trail: Vec<Lit> = Vec::new();
        let mut low = usize::MAX;
        for _ in 0..40 {
            if !trail.is_empty() && rng.below(3) == 0 {
                let keep = rng.below(trail.len() as u64) as usize;
                trail.truncate(keep);
                low = low.min(keep);
            } else {
                let lit = atoms[rng.below(atoms.len() as u64) as usize];
                let lit = if rng.below(2) == 0 { lit } else { lit_not(lit) };
                if trail.contains(&lit) || trail.contains(&lit_not(lit)) {
                    continue;
                }
                trail.push(lit);
            }
            let got = run(&mut t, &trail, low);
            low = usize::MAX;
            assert_column_lists_match_a_scan(&mut t);
            let rows = scratch_rows(&table, &trail);
            let mut pivots = 0;
            match (
                got,
                solve_dual_simplex(n_terms, &rows, u32::MAX, &mut pivots),
            ) {
                (None, SimplexOutcome::Feasible(_)) => sat += 1,
                (Some(c), SimplexOutcome::Unsat(_)) => {
                    unsat += 1;
                    assert_verified(&t, &table, n_terms, c);
                }
                (new, old) => panic!("disagree on {rows:?}: {new:?} vs {old:?}"),
            }
        }
    }
    assert!(
        sat > 100 && unsat > 100,
        "{sat} feasible, {unsat} infeasible"
    );
}
