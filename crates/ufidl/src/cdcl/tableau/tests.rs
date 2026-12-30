use super::*;
use crate::cdcl::lattice::MAX_EQUATIONS;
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
fn slots_track_active_columns_within_the_initial_reservation() {
    let table = AtomTable::new();
    let n_terms = 4;
    let mut t = Tableau::new(n_terms, &table).expect("tableau");
    let max_rows = 4096;
    let max_cols = n_terms + max_rows;
    let capacity = t.slot.capacity();
    assert_eq!(capacity, max_cols);
    // Every row can hold every term. A row and a column list have a span of 12
    // bytes and a place in the order; an entry has a column, a coefficient
    // and a place in its column's list, which holds two entries of 8 bytes.
    let slots = max_rows * n_terms;
    let rows = max_rows * (16 + 4) + max_cols * (16 + 1) + slots * (8 + size_of::<ExactRat>() + 16);
    let expected = rows
        + max_cols * (size_of::<Column>() + size_of::<ExactRat>() + size_of::<u32>())
        + max_rows * (size_of::<u32>() + size_of::<bool>())
        + n_terms * (size_of::<u32>() + size_of::<ExactRat>())
        + 2 * EXTRA_ATOMS * size_of::<LitBound>()
        + (2 * EXTRA_ATOMS + 2 * n_terms) * size_of::<Undo>()
        + FORM_TERMS_PER_EXTRA_ROW * max_rows * size_of::<(u32, i64)>()
        + (max_rows + 1) * 2 * size_of::<u32>()
        + 2 * max_cols * size_of::<u32>()
        + (MAX_UNKNOWNS + n_terms) * size_of::<u32>()
        + (MAX_EQUATIONS * MAX_UNKNOWNS + 2 * MAX_UNKNOWNS * MAX_UNKNOWNS + 2 * MAX_UNKNOWNS)
            * size_of::<i128>()
        + (n_terms + MAX_UNKNOWNS) * size_of::<ExactRat>()
        // Moving unequal terms apart: 24 bytes for each term and one more, 16
        // for each column and form term, and 32 for each variable.
        + 24 * (n_terms + 1)
        + 16 * (max_cols + FORM_TERMS_PER_EXTRA_ROW * max_rows)
        + 32 * EXTRA_ATOMS;
    assert_eq!(t.reserved_bytes(), expected);
    assert_eq!(t.slot.len(), t.cols.len());

    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for (a, b) in [(1, 2), (2, 3), (1, 3)] {
            let column = t.column(&[(a, 1), (b, -1)]).expect("new column");
            assert_eq!(column as usize + 1, t.cols.len());
            assert_eq!(t.slot.len(), t.cols.len());
            assert_eq!(t.slot[column as usize], NONE);
        }
    });
    assert_eq!(t.slot.capacity(), capacity);
    assert_eq!(t.reserved_bytes(), expected);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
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
    // The chain under a low top, then over a high bottom: going from one to
    // the other takes pivots in every round.
    let mut low_top = trail[..7].to_vec();
    low_top.push(table.intern(diff(8, 0, -50)));
    let mut high_bottom = trail[..7].to_vec();
    high_bottom.push(table.intern(diff(0, 1, -50)));
    let round = |t: &mut Tableau, pivots: &mut u32| {
        for (trail, low, holds) in [
            (&trail[..feasible], 0, true),
            (&trail[..], usize::MAX, false),
            (&low_top[..], 7, true),
            (&high_bottom[..], 7, true),
        ] {
            let checked = t.sync(trail, low).and_then(|()| t.check(pivots, u32::MAX));
            assert_eq!(conflict_of(checked).is_none(), holds);
        }
    };
    // The first tableau enters the lowest-numbered column, and a larger one
    // the column the fewest rows hold.
    for grown in [false, true] {
        let mut t = Tableau::new(n_terms, &table).expect("tableau");
        if grown {
            t.grow(&table, |_| true).expect("a larger tableau");
        }
        let mut pivots = 0;
        round(&mut t, &mut pivots);
        let first = pivots;
        let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            for _ in 0..100 {
                round(&mut t, &mut pivots);
            }
        });
        assert!(pivots >= first + 100, "every round pivots");
        assert_eq!(
            events,
            ergodis_test_alloc::AllocationEvents::default(),
            "bound assertion, pivoting, check and backtrack must not allocate: {grown}"
        );
    }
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
    // A row that is not a difference, never asserted, keeps the potential
    // seed off, so the check pivots.
    table.intern(Atom::LinearLe {
        terms: vec![(1, 1), (2, 1)],
        bound: 0,
    });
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

#[test]
fn adding_a_scratch_row_agrees_with_the_operators_at_the_i64_limits() {
    let n_terms = 12;
    let mut table = AtomTable::new();
    table.intern(diff(1, 2, 0));
    let mut t = Tableau::new(n_terms, &table).expect("tableau");
    let edges = [
        1,
        -1,
        2,
        -2,
        3,
        i64::MAX,
        i64::MAX - 1,
        i64::MIN,
        i64::MIN + 1,
        i64::MAX / 2 + 1,
        i64::MIN / 2,
        1 << 32,
        -(1 << 32),
    ];
    let mut rng = XorShift(0x0add_5c7a_7c40_0001);
    let pick = |rng: &mut XorShift| match rng.below(6) {
        0..=2 => ExactRat::from_i64(edges[rng.below(edges.len() as u64) as usize]),
        3 => ExactRat::from_i64(rng.below(9) as i64 + 1),
        4 => ExactRat::from_ratio_i128(rng.below(7) as i128 + 1, 2 + rng.below(5) as i128),
        _ => ExactRat::from_ratio_i128(i128::from(i64::MAX) * (2 + rng.below(3) as i128), 1),
    };
    // Cases the integer path must hand back to the operators, or handle.
    let (mut product_overflow, mut sum_overflow, mut cancelled, mut fractional_old) = (0, 0, 0, 0);
    for _ in 0..3000 {
        let b = pick(&mut rng);
        let mut scratch: Vec<(u32, ExactRat)> = Vec::new();
        for c in 1..9 {
            if rng.below(2) == 0 {
                scratch.push((c, pick(&mut rng)));
            }
        }
        let mut old: Vec<(u32, ExactRat)> = Vec::new();
        for c in 1..9 {
            match rng.below(4) {
                0 => old.push((c, pick(&mut rng))),
                // The exact negation of the incoming product: cancels to zero.
                1 => {
                    if let Some((_, s)) = scratch.iter().find(|(x, _)| *x == c) {
                        old.push((c, -&(&b * s)));
                    }
                }
                _ => {}
            }
        }
        // What the operators give, zeros dropped.
        let mut expected: Vec<(u32, ExactRat)> = old.clone();
        for (c, s) in &scratch {
            let add = &b * s;
            match expected.iter_mut().find(|(x, _)| x == c) {
                Some((_, v)) => *v = &*v + &add,
                None => expected.push((*c, add)),
            }
        }
        expected.retain(|(_, v)| !v.is_zero());
        expected.sort_by_key(|(c, _)| *c);
        // Tally the cases this round reaches.
        for (c, s) in &scratch {
            let (Some(x), Some(y)) = (b.to_i64_exact(), s.to_i64_exact()) else {
                continue;
            };
            let Some(p) = x.checked_mul(y) else {
                product_overflow += 1;
                continue;
            };
            if let Some((_, o)) = old.iter().find(|(x, _)| x == c) {
                match o.to_i64_exact() {
                    None => fractional_old += 1,
                    Some(o) => match o.checked_add(p) {
                        None => sum_overflow += 1,
                        Some(0) => cancelled += 1,
                        Some(_) => {}
                    },
                }
            }
        }
        let r = t.rows.add(0, 16).expect("row");
        for (c, v) in &old {
            t.rows.push(r, *c, v.clone()).expect("entry");
        }
        t.scratch_cols.clear();
        t.scratch_coeffs.clear();
        for (c, s) in &scratch {
            t.scratch_cols.push(*c);
            t.scratch_coeffs.push(s.clone());
        }
        t.add_scratch(r, &b).expect("within width");
        let mut got: Vec<(u32, ExactRat)> = t
            .rows
            .cols(r)
            .iter()
            .zip(t.rows.coeffs(r))
            .map(|(&c, v)| (c, v.clone()))
            .collect();
        got.sort_by_key(|(c, _)| *c);
        assert_eq!(got, expected, "b {b:?}, scratch {scratch:?}, old {old:?}");
    }
    assert!(product_overflow > 0 && sum_overflow > 0 && cancelled > 0 && fractional_old > 0);
}

/// Assert the trail's bounds one pivot at a time and return the pivoting
/// work and pivot count the check adds.
fn pivot_work_of(t: &mut Tableau, trail: &[Lit]) -> (u64, u32) {
    let before = t.pivot_work();
    let mut pivots = 0;
    assert!(conflict_of(
        t.sync(trail, 0)
            .and_then(|()| t.check(&mut pivots, u32::MAX))
    )
    .is_none());
    (t.pivot_work() - before, pivots)
}

#[test]
fn pivot_work_counts_rewritten_entries_only_when_pivoting() {
    // `x1 + x2 >= 5`, `x1 + x3 <= 100` and `x4 + x5 <= 100`: the first
    // needs a pivot. With three rows every column is dense, so the pivot
    // counts all three rows as rewritten, not only those holding its column.
    let le = |terms: Vec<(u32, i64)>, bound| Atom::LinearLe { terms, bound };
    let mut table = AtomTable::new();
    let goal = table.intern(le(vec![(1, -1), (2, -1)], -5));
    let other = table.intern(le(vec![(1, 1), (3, 1)], 100));
    table.intern(le(vec![(4, 1), (5, 1)], 100));
    let mut t = Tableau::new(6, &table).expect("tableau");
    assert_eq!(
        pivot_work_of(&mut t, &[other]),
        (0, 0),
        "a satisfied bound needs no pivot"
    );
    // One pivot on an unlisted column: (1 + 3 rows) times a two-entry row.
    assert_eq!(pivot_work_of(&mut t, &[other, goal]), ((1 + 3) * 2, 1));
}

#[test]
fn pivot_work_of_a_listed_column_counts_its_rows() {
    // Seven rows over their own pairs of terms, then `x1 + x2 >= 5`. The
    // goal row is registered among seven others, so its columns stay
    // listed: each holds one entry, below the dense share of the rows.
    let le = |terms: Vec<(u32, i64)>, bound| Atom::LinearLe { terms, bound };
    let mut table = AtomTable::new();
    for i in 0..7u32 {
        table.intern(le(vec![(3 + 2 * i, 1), (4 + 2 * i, 1)], 100));
    }
    let goal = table.intern(le(vec![(1, -1), (2, -1)], -5));
    let mut t = Tableau::new(17, &table).expect("tableau");
    // One pivot on a column listed in the pivot row alone: (1 + 1 row)
    // times a two-entry row.
    assert_eq!(pivot_work_of(&mut t, &[goal]), ((1 + 1) * 2, 1));
}

/// `x1 < x2 < ... < x(n-1)`, as literals of `table`.
fn strict_chain(n_terms: u32, table: &mut AtomTable) -> Vec<Lit> {
    (1..n_terms - 1)
        .map(|v| table.intern(diff(v, v + 1, -1)))
        .collect()
}

#[test]
fn a_chain_of_differences_is_seeded_without_pivoting() {
    // Pivoting this chain fills its rows in quadratically; potentials
    // settle it at once.
    let n_terms = 3000;
    let mut table = AtomTable::new();
    let mut trail = strict_chain(n_terms, &mut table);
    trail.push(table.intern(diff(0, 1, -7)));
    let mut t = Tableau::new(n_terms as usize, &table).expect("tableau");
    let mut pivots = 0;
    t.sync(&trail, usize::MAX).expect("bounds fit");
    t.check(&mut pivots, u32::MAX).expect("a chain is feasible");
    assert_eq!(pivots, 0);
    assert!(t.value(0).is_zero());
    assert!(t.value(1).cmp_int(7) != Ordering::Less);
    for v in 1..n_terms - 1 {
        let step = t.value(v + 1) - t.value(v);
        assert!(step.cmp_int(1) != Ordering::Less, "x{v}");
    }
}

#[test]
fn the_first_seed_reserves_its_workspace_and_later_seeds_allocate_nothing() {
    let n_terms = 200;
    let mut table = AtomTable::new();
    let one_apart = strict_chain(n_terms, &mut table);
    // The same chain two apart: every row is out of bounds again.
    let two_apart: Vec<Lit> = (1..n_terms - 1)
        .map(|v| table.intern(diff(v, v + 1, -2)))
        .collect();
    let mut tableaus: Vec<Tableau> = (0..10)
        .map(|_| Tableau::new(n_terms as usize, &table).expect("tableau"))
        .collect();
    let mut pivots = 0;
    let seed = |t: &mut Tableau, trail: &[Lit], low: usize, pivots: &mut u32| {
        t.sync(trail, low).expect("bounds fit");
        t.check(pivots, u32::MAX).expect("a chain is feasible");
    };
    let (_, first) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for t in &mut tableaus {
            seed(t, &one_apart, usize::MAX, &mut pivots);
        }
    });
    // Each tableau reserves the potentials' buffers once, at its first seed.
    assert_eq!(first.allocations, 10 * 10);
    let (_, later) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for t in &mut tableaus {
            seed(t, &two_apart, 0, &mut pivots);
        }
    });
    assert_eq!(pivots, 0);
    assert_eq!(later, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn a_closed_chain_of_differences_is_a_verified_cycle_conflict() {
    let n_terms = 3000;
    let mut table = AtomTable::new();
    let mut trail = strict_chain(n_terms, &mut table);
    trail.push(table.intern(diff(n_terms - 1, 1, -1)));
    let mut t = Tableau::new(n_terms as usize, &table).expect("tableau");
    let mut pivots = 0;
    let c = conflict_of(
        t.sync(&trail, usize::MAX)
            .and_then(|()| t.check(&mut pivots, u32::MAX)),
    )
    .expect("a closed chain is infeasible");
    assert_eq!(pivots, 0);
    assert!(matches!(c, Conflict::Cycle));
    assert_verified(&t, &table, n_terms as usize, c);
}

#[test]
fn seeded_difference_systems_agree_with_from_scratch_simplex() {
    let mut rng = XorShift(0x2545_f491_4f6c_dd1d);
    let (mut sat, mut cycles) = (0, 0);
    for _ in 0..200 {
        // A chain through the terms in a random order, each step at least
        // 0 to 2 apart, so that most of its rows start below their bounds
        // and the seed runs; random forward differences the chain allows
        // or forbids; and, in some systems, a closing difference or bounds
        // on the ends that may make a cycle.
        let n_terms = 100;
        let mut order: Vec<u32> = (1..n_terms as u32).collect();
        for i in (1..order.len()).rev() {
            order.swap(i, rng.below(i as u64 + 1) as usize);
        }
        let mut atoms = Vec::new();
        for w in order.windows(2) {
            atoms.push((w[0], w[1], -(rng.below(3) as i64)));
        }
        for _ in 0..rng.below(20) {
            let i = rng.below(order.len() as u64 - 1) as usize;
            let j = i + 1 + rng.below((order.len() - i - 1) as u64) as usize;
            atoms.push((order[i], order[j], rng.below(9) as i64 - 6 - (j - i) as i64));
        }
        if rng.below(2) == 0 {
            let last = order[order.len() - 1];
            atoms.push((last, order[0], rng.below(200) as i64 - 120));
        }
        // Single-term bounds at both ends, through the constant zero:
        // `first >= low` and `last <= high`, which may close a cycle.
        if rng.below(2) == 0 {
            let (first, last) = (order[0], order[order.len() - 1]);
            atoms.push((0, first, -(rng.below(10) as i64)));
            atoms.push((last, 0, rng.below(300) as i64));
        }
        let mut table = AtomTable::new();
        let mut rows = Vec::new();
        let mut trail = Vec::new();
        for (lhs, rhs, bound) in atoms {
            let (terms, bound) =
                gcd_tighten_linear(&[(lhs, 1), (rhs, -1)], bound).expect("small forms merge");
            trail.push(table.intern(diff(lhs, rhs, bound)));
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
                cycles += usize::from(matches!(c, Conflict::Cycle));
                assert_verified(&t, &table, n_terms, c);
            }
            (new, old) => panic!("disagree on {rows:?}: {new:?} vs {old:?}"),
        }
    }
    // Most infeasible systems cross two bounds on one form before any cycle.
    assert!(sat > 50 && cycles > 10, "{sat} feasible, {cycles} cycles");
}

#[test]
fn repaired_difference_systems_agree_with_from_scratch_simplex() {
    let mut rng = XorShift(0x4e9a_1ced_0000_0001);
    let (mut checks, mut cycles) = (0, 0);
    for _ in 0..60 {
        // Differences of ten terms, and bounds on single ones, through the
        // constant zero. A search asserts them one by one and goes back.
        let n_terms = 11;
        let mut table = AtomTable::new();
        let atoms: Vec<Lit> = (0..60)
            .map(|_| {
                let lhs = rng.below(n_terms) as u32;
                let rhs = (lhs + 1 + rng.below(n_terms - 1) as u32) % n_terms as u32;
                table.intern(diff(lhs, rhs, rng.below(14) as i64 - 4))
            })
            .collect();
        let n_terms = n_terms as usize;
        let mut t = Tableau::new(n_terms, &table).expect("tableau");
        t.grow(&table, |_| true).expect("a larger tableau");
        let mut trail: Vec<Lit> = Vec::new();
        let mut low = 0;
        for _ in 0..80 {
            let l = atoms[rng.below(atoms.len() as u64) as usize];
            let l = if rng.below(4) == 0 { lit_not(l) } else { l };
            if !trail.contains(&l) && !trail.contains(&lit_not(l)) {
                trail.push(l);
            }
            let mut pivots = 0;
            let checked = t
                .sync(&trail, low)
                .and_then(|()| t.check(&mut pivots, u32::MAX));
            low = usize::MAX;
            assert_eq!(pivots, 0, "values are moved without a pivot");
            checks += 1;
            let rows = scratch_rows(&table, &trail);
            let old = solve_dual_simplex(n_terms, &rows, u32::MAX, &mut 0);
            match (conflict_of(checked), old) {
                (None, SimplexOutcome::Feasible(_)) => {
                    for row in &rows {
                        let mut sum = ExactRat::ZERO;
                        for &(v, c) in &row.terms {
                            sum = &sum + &(&ExactRat::from_i64(c) * t.value(v));
                        }
                        assert!(sum.cmp_int(row.bound) != Ordering::Greater, "{row:?}");
                    }
                    if rng.below(6) == 0 {
                        low = rng.below(trail.len() as u64 + 1) as usize;
                        trail.truncate(low);
                    }
                }
                (Some(c), SimplexOutcome::Unsat(_)) => {
                    cycles += usize::from(matches!(c, Conflict::RepairCycle));
                    assert_verified(&t, &table, n_terms, c);
                    low = rng.below(trail.len() as u64) as usize;
                    trail.truncate(low);
                }
                (new, old) => panic!("disagree on {rows:?}: {new:?} vs {old:?}"),
            }
        }
    }
    assert!(checks == 4_800 && cycles > 50, "{cycles} cycles");
}

#[test]
fn a_grown_chain_asserted_bound_by_bound_moves_values_without_pivots_or_allocation() {
    let n_terms = 400;
    let mut table = AtomTable::new();
    let trail = strict_chain(n_terms, &mut table);
    let mut t = Tableau::new(n_terms as usize, &table).expect("tableau");
    t.grow(&table, |_| true).expect("a larger tableau");
    let mut pivots = 0;
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for round in 0..3 {
            for n in 1..=trail.len() {
                let low = if n == 1 && round > 0 { 0 } else { usize::MAX };
                let checked = t
                    .sync(&trail[..n], low)
                    .and_then(|()| t.check(&mut pivots, u32::MAX));
                assert!(checked.is_ok());
            }
        }
    });
    assert_eq!(pivots, 0);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    // Past its deadline a check stops at once, though it needs no pivot.
    t.deadline = Some(std::time::Instant::now());
    let stopped = t
        .sync(&trail, 0)
        .and_then(|()| t.check_until(&mut pivots, u32::MAX, t.deadline));
    assert!(matches!(stopped, Err(Stop::Exhausted)));
}

#[test]
fn a_seed_past_its_deadline_stops_in_the_first_tableau_too() {
    // The whole chain is out of bounds, so the check seeds, without a pivot.
    let n_terms = 400;
    let mut table = AtomTable::new();
    let trail = strict_chain(n_terms, &mut table);
    for (deadline, stops) in [(None, false), (Some(std::time::Instant::now()), true)] {
        let mut t = Tableau::new(n_terms as usize, &table).expect("tableau");
        t.deadline = deadline;
        t.sync(&trail, usize::MAX).expect("the bounds hold apart");
        let seeded = t.seed();
        assert_eq!(matches!(seeded, Err(Stop::Exhausted)), stops);
        assert_eq!(matches!(seeded, Ok(true)), !stops);
    }
}

#[test]
fn a_short_chain_pivots_without_the_seed() {
    // Fewer rows out of bounds than the seed needs: the simplex pivots.
    let n_terms = SEED_MIN_VIOLATED as u32;
    let mut table = AtomTable::new();
    let trail = strict_chain(n_terms, &mut table);
    let mut t = Tableau::new(n_terms as usize, &table).expect("tableau");
    let mut pivots = 0;
    t.sync(&trail, usize::MAX).expect("bounds fit");
    t.check(&mut pivots, u32::MAX).expect("a chain is feasible");
    assert!(pivots > 0);
    for v in 1..n_terms - 1 {
        let step = t.value(v + 1) - t.value(v);
        assert!(step.cmp_int(1) != Ordering::Less, "x{v}");
    }
}

#[test]
fn ordering_many_input_forms_once_matches_inserting_each() {
    // More forms than `SORT_ONCE_FORMS`, in a shuffled order and each
    // twice with different bounds: `Tableau::new` orders them once, while
    // registering the same atoms into an empty tableau inserts each.
    let n_terms = 1000u32;
    let mut rng = XorShift(0x5851_f42d_4c95_7f2d);
    let mut pairs = Vec::new();
    while pairs.len() < SORT_ONCE_FORMS + 500 {
        let (a, b) = (1 + rng.below(999) as u32, 1 + rng.below(999) as u32);
        if a != b && !pairs.contains(&(a, b)) && !pairs.contains(&(b, a)) {
            pairs.push((a, b));
        }
    }
    let mut table = AtomTable::new();
    for round in 0..2 {
        for &(a, b) in &pairs {
            table.intern(diff(a, b, round));
        }
    }
    let once = Tableau::new(n_terms as usize, &table).expect("tableau");
    let mut each = Tableau::new(n_terms as usize, &AtomTable::new()).expect("tableau");
    each.register(&table).expect("the rows fit");
    assert_eq!(once.form_order.len(), pairs.len());
    assert_eq!(once.form_order, each.form_order);
    let forms: Vec<&[(u32, i64)]> = once.form_order.iter().map(|&s| once.form(s)).collect();
    assert!(forms.windows(2).all(|w| w[0] < w[1]), "ordered");
    let mut once = once;
    for &(a, b) in &pairs {
        let form = if a < b {
            [(a, 1), (b, -1)]
        } else {
            [(b, 1), (a, -1)]
        };
        let slacks = once.cols.len();
        let col = once.column(&form).expect("an existing form");
        assert_eq!(once.cols.len(), slacks, "no new column");
        assert_eq!(once.form(col - n_terms), &form[..]);
    }
}

/// The literals of `sum coeff * term = bound` as two linear atoms.
fn equation(table: &mut AtomTable, terms: &[(u32, i64)], bound: i64) -> [Lit; 2] {
    let negated = terms.iter().map(|&(t, c)| (t, -c)).collect();
    [
        table.intern(Atom::LinearLe {
            terms: terms.to_vec(),
            bound,
        }),
        table.intern(Atom::LinearLe {
            terms: negated,
            bound: -bound,
        }),
    ]
}

#[test]
fn reducing_and_rounding_equalities_do_not_allocate_after_setup() {
    // x1 + 2 x2 = 1 and x1 - 2 x3 = 0 have no integer solution, so without a
    // cut the reduction ends without a split; 4 x5 + 5 x4 + 5 x6 = 5 has
    // some, and rounding its parameters is checked against every bound.
    let n_terms = 7;
    let mut table = AtomTable::new();
    let mut trail = Vec::new();
    trail.extend(equation(&mut table, &[(1, 1), (2, 2)], 1));
    trail.extend(equation(&mut table, &[(1, 1), (3, -2)], 0));
    trail.extend(equation(&mut table, &[(5, 4), (4, 5), (6, 5)], 5));
    let mut t = Tableau::new(n_terms, &table).expect("tableau");
    assert!(run(&mut t, &trail, 0).is_none());
    let mut out = Vec::with_capacity(n_terms);
    assert!(t.lattice_direction(1, false, None).is_none());
    let (_, reducing) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..100 {
            // Forgetting the last build makes each round build the system.
            t.built_from.clear();
            assert!(t.lattice_direction(1, false, None).is_none());
        }
    });
    // Rounding needs every equation integral, so it runs on a tableau of
    // the solvable equation alone.
    let mut table = AtomTable::new();
    let trail = equation(&mut table, &[(5, 4), (4, 5), (6, 5)], 5);
    let mut t = Tableau::new(n_terms, &table).expect("tableau");
    assert!(run(&mut t, &trail, 0).is_none());
    t.vals[5] = ExactRat::from_ratio_i128(5, 4);
    t.vals[4] = ExactRat::ZERO;
    t.vals[6] = ExactRat::ZERO;
    assert!(t.lattice_direction(5, false, None).is_some());
    let (_, rounding) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..100 {
            assert!(t.round_values(&mut out));
        }
    });
    assert_eq!(4 * out[5] + 5 * out[4] + 5 * out[6], 5);
    assert_eq!(
        (reducing, rounding),
        Default::default(),
        "gathering, reducing and rounding the equalities must not allocate"
    );
}

#[test]
fn rounding_needs_a_reduced_system() {
    let table = AtomTable::new();
    let mut t = Tableau::new(3, &table).expect("tableau");
    let mut out = Vec::with_capacity(3);
    assert!(!t.round_values(&mut out));
}

/// A tableau with 3 x1 - 7 x2 = 1 and `bounds`, its values set to the
/// rational solution x1 = 3, x2 = 8/7, x3 = 0, and the system reduced
/// around x2. The integer solutions have x1 = 5 mod 7, so rounding the
/// parameter moves x1 to 5.
fn rounded_beside(bounds: &[Atom]) -> (Tableau, Vec<i64>, bool) {
    let n_terms = 4;
    let mut table = AtomTable::new();
    let mut trail = Vec::new();
    trail.extend(equation(&mut table, &[(1, 3), (2, -7)], 1));
    for atom in bounds {
        trail.push(table.intern(atom.clone()));
    }
    let mut t = Tableau::new(n_terms, &table).expect("tableau");
    assert!(run(&mut t, &trail, 0).is_none());
    t.vals[1] = ExactRat::from_i64(3);
    t.vals[2] = ExactRat::from_ratio_i128(8, 7);
    t.vals[3] = ExactRat::ZERO;
    assert!(t.lattice_direction(2, false, None).is_some());
    let mut out = Vec::with_capacity(n_terms);
    let rounded = t.round_values(&mut out);
    (t, out, rounded)
}

#[test]
fn rounding_past_a_bound_of_the_system_moves_along_a_free_direction() {
    // x1 <= 3 has nothing outside the system to move, so x1 steps back by
    // the free direction (7, 3) to -2.
    let (_, out, rounded) = rounded_beside(&[diff(1, 0, 3)]);
    assert!(rounded);
    assert_eq!((out[1], out[2]), (-2, -1));
}

#[test]
fn rounding_past_a_bound_moves_the_outside_term_that_changes_it_most() {
    // x1 + 10 x3 <= 3: x3 changes the form by 10 per step, the free
    // direction by 7, so x3 moves down one step and x1 stays at 5.
    let bound = Atom::LinearLe {
        terms: vec![(1, 1), (3, 10)],
        bound: 3,
    };
    let (_, out, rounded) = rounded_beside(&[bound]);
    assert!(rounded);
    assert_eq!((out[1], out[2], out[3]), (5, 2, -1));
}

#[test]
fn a_system_past_the_workspace_skips_only_its_own_terms() {
    // 3 x1 - 7 x2 = 1 fits; x3 + ... + x67 = 0 has more unknowns than the
    // workspace holds. With the same meeting columns, a term of the large
    // system is skipped and x2 still gets its split.
    let big = MAX_UNKNOWNS as u32 + 1;
    let n_terms = 3 + big as usize;
    let mut table = AtomTable::new();
    let mut trail = Vec::new();
    trail.extend(equation(&mut table, &[(1, 3), (2, -7)], 1));
    let wide: Vec<(u32, i64)> = (3..3 + big).map(|t| (t, 1)).collect();
    trail.extend(equation(&mut table, &wide, 0));
    let mut t = Tableau::new(n_terms, &table).expect("tableau");
    assert!(run(&mut t, &trail, 0).is_none());
    t.vals[1] = ExactRat::from_i64(3);
    t.vals[2] = ExactRat::from_ratio_i128(8, 7);
    assert!(t.lattice_direction(3, false, None).is_none());
    assert!(t.lattice_failed);
    assert!(t.lattice_direction(2, false, None).is_some());
    // The large system is built again, and fails again, only when asked.
    assert!(t.lattice_direction(3, false, None).is_none());
    assert!(t.lattice_failed);
}

/// Each row's basic column and its entries sorted by column, and every
/// column's value: the state a cube test must leave as it found it, exactly
/// up to the order of the entries within each row.
type SimplexState = (Vec<(u32, Vec<(u32, ExactRat)>)>, Vec<ExactRat>);

/// The [`SimplexState`] of `t`.
fn simplex_state(t: &Tableau) -> SimplexState {
    let rows = (0..t.rows.len())
        .map(|r| {
            let mut entries: Vec<_> = t
                .rows
                .cols(r)
                .iter()
                .copied()
                .zip(t.rows.coeffs(r).iter().cloned())
                .collect();
            entries.sort_by_key(|&(c, _)| c);
            (t.rows.basic(r), entries)
        })
        .collect();
    (rows, t.vals.clone())
}

#[test]
fn the_cube_test_rounds_inside_the_bounds_and_restores_the_tableau() {
    // 18 x2 + x3 - 44 x1 <= -1, x2 - x1 <= -1, x1 = 0 and x3 >= 5. The
    // trial tightens the first row by 32 and the second by 1; x3 >= 5 then
    // needs a pivot, which the trial must undo.
    let n_terms = 4;
    let mut table = AtomTable::new();
    let trail = [
        table.intern(Atom::LinearLe {
            terms: vec![(1, -44), (2, 18), (3, 1)],
            bound: -1,
        }),
        table.intern(Atom::LinearLe {
            terms: vec![(1, -1), (2, 1)],
            bound: -1,
        }),
        table.intern(diff(0, 1, 0)),
        table.intern(diff(1, 0, 0)),
        table.intern(diff(0, 3, -5)),
    ];
    let mut t = Tableau::new(n_terms, &table).expect("tableau");
    assert!(run(&mut t, &trail, 0).is_none());
    let before = simplex_state(&t);
    let mut out = Vec::with_capacity(n_terms);
    let mut pivots = 0;
    assert_eq!(
        t.cube_values(&mut out, &mut pivots, u32::MAX, None).ok(),
        Some(true)
    );
    assert!(pivots > 0, "x3 >= 5 makes the trial pivot");
    assert!(18 * out[2] + out[3] - 44 * out[1] <= -1, "{out:?}");
    assert!(out[2] - out[1] <= -1, "{out:?}");
    assert!(
        before == simplex_state(&t),
        "the trial leaves the basis and values as they were"
    );
    // The first trial reserved the trial's lists, once, for the search to
    // charge; later ones allocate nothing.
    let charged = t.take_cube_reservation();
    assert!(charged >= t.cols.len() * size_of::<ExactRat>());
    assert_eq!(t.take_cube_reservation(), 0);
    let (_, allocations) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..100 {
            assert_eq!(
                t.cube_values(&mut out, &mut pivots, u32::MAX, None).ok(),
                Some(true)
            );
        }
    });
    assert_eq!(
        allocations,
        Default::default(),
        "a cube test must not allocate"
    );
    assert!(before == simplex_state(&t));
}

#[test]
fn the_cube_test_checks_equalities_it_cannot_tighten() {
    // x1 + 2 x2 = 1 makes x1 odd and x1 - 2 x3 = 0 makes it even: the
    // equalities have rational solutions but no integer one, so no rounding
    // of them holds every bound.
    let n_terms = 4;
    let mut table = AtomTable::new();
    let mut trail = Vec::new();
    trail.extend(equation(&mut table, &[(1, 1), (2, 2)], 1));
    trail.extend(equation(&mut table, &[(1, 1), (3, -2)], 0));
    let mut t = Tableau::new(n_terms, &table).expect("tableau");
    assert!(run(&mut t, &trail, 0).is_none());
    let before = simplex_state(&t);
    let mut out = Vec::with_capacity(n_terms);
    let mut pivots = 0;
    assert_eq!(
        t.cube_values(&mut out, &mut pivots, u32::MAX, None).ok(),
        Some(false)
    );
    assert!(before == simplex_state(&t));
}

#[test]
fn the_cube_test_sets_a_term_an_equality_defines() {
    // x2 = -14 x1 beside 18 x3 + x4 - 44 x1 <= -1 and x1 >= 1 / 2 as
    // 2 x1 - x5 >= 1 with x5 <= 0: rounding x1 and x2 apart breaks the
    // equality unless x2 is set from x1.
    let n_terms = 6;
    let mut table = AtomTable::new();
    let mut trail = Vec::new();
    trail.extend(equation(&mut table, &[(1, 14), (2, 1)], 0));
    trail.push(table.intern(Atom::LinearLe {
        terms: vec![(1, -44), (3, 18), (4, 1)],
        bound: -1,
    }));
    trail.push(table.intern(Atom::LinearLe {
        terms: vec![(1, -2), (5, 1)],
        bound: -1,
    }));
    trail.push(table.intern(diff(5, 0, 0)));
    let mut t = Tableau::new(n_terms, &table).expect("tableau");
    assert!(run(&mut t, &trail, 0).is_none());
    let before = simplex_state(&t);
    let mut out = Vec::with_capacity(n_terms);
    let mut pivots = 0;
    assert_eq!(
        t.cube_values(&mut out, &mut pivots, u32::MAX, None).ok(),
        Some(true)
    );
    assert_eq!(14 * out[1] + out[2], 0, "{out:?}");
    assert!(18 * out[3] + out[4] - 44 * out[1] <= -1, "{out:?}");
    assert!(2 * out[1] - out[5] >= 1 && out[5] <= 0, "{out:?}");
    assert!(before == simplex_state(&t));
}

/// A tableau over terms 1 to 4 with four rows, `x1 + x2 <= -1` violated at
/// zero and three that hold, asserted but not yet checked.
fn four_rows() -> Tableau {
    let mut table = AtomTable::new();
    let le = |terms: Vec<(u32, i64)>, bound| Atom::LinearLe { terms, bound };
    let trail = [
        table.intern(le(vec![(1, 1), (2, 1)], -1)),
        table.intern(le(vec![(1, 1), (3, 1)], 5)),
        table.intern(le(vec![(2, 1), (4, 1)], 5)),
        table.intern(le(vec![(3, 1), (4, 1)], 5)),
    ];
    let mut t = Tableau::new(5, &table).expect("tableau");
    t.sync(&trail, 0).expect("bounds hold apart");
    t
}

#[test]
fn a_pivot_whose_column_list_has_no_room_leaves_the_tableau() {
    // The leaving slack needs a list entry in the pivot row; with the pool
    // of column lists full, the pivot fails before the basis changes.
    let mut t = four_rows();
    let before = simplex_state(&t);
    t.rows.fill_lists();
    let mut pivots = 0;
    assert!(matches!(
        t.check(&mut pivots, u32::MAX),
        Err(Stop::Exhausted)
    ));
    assert!(
        before == simplex_state(&t),
        "row, basis and values as they were"
    );
}

#[test]
fn a_pivot_row_coefficient_out_of_range_leaves_the_tableau() {
    // Give the violated row coefficients 2^-600 and 2^600: pivoting on the
    // first makes the second 2^1200, past the rational width, and the pivot
    // undoes the row.
    let mut t = four_rows();
    let r = (0..t.rows.len())
        .find(|&r| t.rows.cols(r).contains(&1) && t.rows.cols(r).contains(&2))
        .expect("the row of x1 + x2");
    let big = num_bigint::BigInt::from(1u8) << 600usize;
    let k = t.rows.cols(r).iter().position(|&c| c == 1).expect("x1");
    for (i, coeff) in t.rows.coeffs_mut(r).iter_mut().enumerate() {
        *coeff = if i == k {
            ExactRat::from_big(num_bigint::BigInt::from(1u8), big.clone())
        } else {
            ExactRat::from_big(big.clone(), num_bigint::BigInt::from(1u8))
        };
    }
    let before = simplex_state(&t);
    assert!(matches!(
        t.pivot::<true, false>(r, k, 1, -1, None),
        Err(Stop::Exhausted)
    ));
    assert!(
        before == simplex_state(&t),
        "row, basis and values as they were"
    );
}

/// The chain of [`checks_past_the_bland_threshold_end_with_the_right_answer`]
/// over `n_terms` terms, feasible, which one check pivots up.
fn long_chain(n_terms: usize) -> (AtomTable, Vec<Lit>, usize) {
    let last = n_terms as u32 - 1;
    let mut table = AtomTable::new();
    let mut trail = vec![table.intern(diff(0, 1, 0))];
    for v in 1..last {
        trail.push(table.intern(diff(v, v + 1, -1)));
    }
    trail.push(table.intern(diff(last, 0, i64::from(last) - 1)));
    table.intern(Atom::LinearLe {
        terms: vec![(1, 1), (2, 1)],
        bound: 0,
    });
    (table, trail, n_terms)
}

/// `y + x_i >= 10` for 100 terms `x_i >= 0`, with `y <= 20`: every row
/// starts below its bound, and the first pivot brings in `y`, the lowest
/// term, which rewrites every row, more than one block of [`DEADLINE_ROWS`].
fn wide_rows() -> (AtomTable, Vec<Lit>, usize) {
    let (y, n) = (1u32, 100u32);
    let mut table = AtomTable::new();
    let mut trail = vec![table.intern(diff(y, 0, 20))];
    for x in 2..n + 2 {
        trail.push(table.intern(diff(0, x, 0)));
        trail.push(table.intern(Atom::LinearLe {
            terms: vec![(y, -1), (x, -1)],
            bound: -10,
        }));
    }
    (table, trail, n as usize + 2)
}

fn timed_check(
    (table, trail, n_terms): &(AtomTable, Vec<Lit>, usize),
    deadline: Option<std::time::Instant>,
) -> (Tableau, Result<(), Stop>, u32) {
    let mut t = Tableau::new(*n_terms, table).expect("tableau");
    let mut pivots = 0;
    let r = t
        .sync(trail, usize::MAX)
        .and_then(|()| t.check_until(&mut pivots, u32::MAX, deadline));
    (t, r, pivots)
}

#[test]
fn a_timed_check_past_its_deadline_stops_at_the_sixteenth_pivot() {
    // Fewer terms than one block of rows: no pivot reads the clock itself.
    let chain = long_chain(DEADLINE_ROWS - 4);
    let (_, untimed, all) = timed_check(&chain, None);
    assert!(untimed.is_ok() && all > DEADLINE_PIVOTS, "{all} pivots");
    let past = Some(std::time::Instant::now());
    let (_, r, pivots) = timed_check(&chain, past);
    assert!(matches!(r, Err(Stop::Exhausted)));
    assert_eq!(pivots, DEADLINE_PIVOTS - 1);
}

#[test]
fn a_wide_pivot_past_its_deadline_stops_inside_its_rows() {
    let system = wide_rows();
    let (_, untimed, pivots) = timed_check(&system, None);
    assert!(pivots >= 1, "{pivots} pivots");
    assert!(conflict_of(untimed).is_none(), "y = 10 fits");
    let past = Some(std::time::Instant::now());
    let (_, r, stopped) = timed_check(&system, past);
    assert!(matches!(r, Err(Stop::Exhausted)));
    // The stop came inside the first, wide pivot, before any per-pivot read.
    assert_eq!(stopped, 1);
}

#[test]
fn a_future_deadline_checks_as_the_untimed_check() {
    let later = std::time::Instant::now().checked_add(std::time::Duration::from_secs(3600));
    for system in [long_chain(2 * BLAND_AFTER as usize), wide_rows()] {
        let (untimed, r0, p0) = timed_check(&system, None);
        let (timed, r1, p1) = timed_check(&system, later);
        assert_eq!(p0, p1);
        assert_eq!(conflict_of(r0).is_some(), conflict_of(r1).is_some());
        for x in 0..system.2 as u32 {
            assert_eq!(untimed.value(x), timed.value(x), "x{x}");
        }
    }
}

#[test]
fn a_setup_past_its_deadline_stops() {
    let (table, _, n_terms) = long_chain(2 * BLAND_AFTER as usize);
    let past = Some(std::time::Instant::now());
    assert!(matches!(
        Tableau::new_until(n_terms, &table, past, |_| true),
        Err(Unbuilt::Exhausted)
    ));
    assert!(Tableau::new_until(n_terms, &table, None, |_| true).is_ok());
}

#[test]
fn a_cube_trial_past_its_deadline_ends_the_search() {
    // The trial of the_cube_test_rounds_inside_the_bounds_and_restores_the_tableau,
    // with no room for its pivot: untimed, the room runs out and the trial
    // gives up; past the deadline the same stop ends the search instead.
    let n_terms = 4;
    let mut table = AtomTable::new();
    let trail = [
        table.intern(Atom::LinearLe {
            terms: vec![(1, -44), (2, 18), (3, 1)],
            bound: -1,
        }),
        table.intern(Atom::LinearLe {
            terms: vec![(1, -1), (2, 1)],
            bound: -1,
        }),
        table.intern(diff(0, 1, 0)),
        table.intern(diff(1, 0, 0)),
        table.intern(diff(0, 3, -5)),
    ];
    let mut out = Vec::with_capacity(n_terms);
    for (deadline, ends) in [(None, false), (Some(std::time::Instant::now()), true)] {
        let mut t = Tableau::new(n_terms, &table).expect("tableau");
        assert!(run(&mut t, &trail, 0).is_none());
        let mut pivots = 0;
        let trial = t.cube_values(&mut out, &mut pivots, 0, deadline);
        assert_eq!(matches!(trial, Err(Stop::Exhausted)), ends, "{deadline:?}");
        if !ends {
            assert_eq!(trial.ok(), Some(false));
        }
    }
}

#[test]
fn a_repair_that_lowers_term_zero_reads_the_clock() {
    // x1 >= 0 and x1 <= x2 - 5: from zeros the row lowers x1, which its own
    // bound holds, so term 0 falls instead and the other terms rise.
    // Few terms are settled, so only the read at each broken bound stops it.
    let n_terms = 40;
    let mut table = AtomTable::new();
    let mut trail = vec![table.intern(diff(0, 1, 0)), table.intern(diff(1, 2, -5))];
    for v in 3..n_terms - 1 {
        trail.push(table.intern(diff(v, v + 1, 0)));
    }
    for (deadline, stops) in [(None, false), (Some(std::time::Instant::now()), true)] {
        let mut t = Tableau::new(n_terms as usize, &table).expect("tableau");
        t.grow(&table, |_| true).expect("a larger tableau");
        t.sync(&trail, 0).expect("the bounds hold apart");
        t.deadline = deadline;
        let repaired = t.repair();
        assert_eq!(matches!(repaired, Err(Stop::Exhausted)), stops);
        if !stops {
            assert!(matches!(repaired, Ok(Repaired::Feasible)));
            // x1 keeps its bound, and the terms that no fall reached rose.
            assert_eq!(t.value(1).to_i64_exact(), Some(0));
            assert_eq!(t.value(3).to_i64_exact(), Some(5));
        }
    }
}

#[test]
fn asserting_a_trail_reads_the_clock_by_the_values_it_moves() {
    // Each bound of x1 is above the last and moves it with all of its rows.
    let (n_terms, bounds) = (200, 100);
    let mut table = AtomTable::new();
    for v in 2..n_terms {
        table.intern(diff(1, v, 0));
    }
    let trail: Vec<Lit> = (1..=bounds).map(|b| table.intern(diff(0, 1, -b))).collect();
    assert!((n_terms as i64 - 2) * bounds > DEADLINE_MOVES as i64);
    for (deadline, stops) in [(None, false), (Some(std::time::Instant::now()), true)] {
        let mut t = Tableau::new(n_terms as usize, &table).expect("tableau");
        t.deadline = deadline;
        let asserted = t.sync(&trail, 0);
        assert_eq!(matches!(asserted, Err(Stop::Exhausted)), stops);
    }
}

#[test]
fn the_steps_of_a_complete_check_read_the_clock() {
    // The system of rounded_beside, and terms outside it that rounding finds
    // above their bounds.
    let (first, n_terms) = (4, 4 + DEADLINE_BROKEN as u32 + 6);
    let mut table = AtomTable::new();
    let mut trail = Vec::new();
    trail.extend(equation(&mut table, &[(1, 3), (2, -7)], 1));
    trail.extend((first..n_terms).map(|x| table.intern(diff(x, 0, -5))));
    let now = Some(std::time::Instant::now());
    let mut t = Tableau::new(n_terms as usize, &table).expect("tableau");
    assert!(run(&mut t, &trail, 0).is_none());
    t.vals[1] = ExactRat::from_i64(3);
    t.vals[2] = ExactRat::from_ratio_i128(8, 7);
    for x in first..n_terms {
        t.vals[x as usize] = ExactRat::ZERO;
    }
    let mut out = Vec::new();
    t.deadline = now;
    assert!(t.lattice_direction(2, false, None).is_none());
    // An equation set from its terms, one pass over the forms at a time.
    let mut values = vec![0; n_terms as usize];
    assert!(!t.settle_equalities(&mut values));
    t.deadline = None;
    t.lattice_failed = false;
    assert!(t.lattice_direction(2, false, None).is_some());
    t.deadline = now;
    assert!(!t.round_values(&mut out));
    t.deadline = None;
    assert!(
        t.round_values(&mut out),
        "without a deadline it repairs them"
    );
}

#[test]
fn undoing_a_cube_trial_reads_the_clock() {
    // The trial of the_cube_test_rounds_inside_the_bounds_and_restores_the_tableau
    // makes fewer pivots than its own reads need.
    let n_terms = 4;
    let mut table = AtomTable::new();
    let trail = [
        table.intern(Atom::LinearLe {
            terms: vec![(1, -44), (2, 18), (3, 1)],
            bound: -1,
        }),
        table.intern(Atom::LinearLe {
            terms: vec![(1, -1), (2, 1)],
            bound: -1,
        }),
        table.intern(diff(0, 1, 0)),
        table.intern(diff(1, 0, 0)),
        table.intern(diff(0, 3, -5)),
    ];
    let mut out = Vec::with_capacity(n_terms);
    for (deadline, ends) in [(None, false), (Some(std::time::Instant::now()), true)] {
        let mut t = Tableau::new(n_terms, &table).expect("tableau");
        assert!(run(&mut t, &trail, 0).is_none());
        let mut pivots = 0;
        let trial = t.cube_values(&mut out, &mut pivots, u32::MAX, deadline);
        assert_eq!(matches!(trial, Err(Stop::Exhausted)), ends);
        assert!(ends || (pivots > 0 && pivots < DEADLINE_PIVOTS), "{pivots}");
    }
}

#[test]
fn values_beyond_64_bits_read_the_clock_by_their_number() {
    let mut t = Tableau::new(1, &AtomTable::default()).expect("builds");
    t.deadline = Some(std::time::Instant::now());
    assert!(t.count_big(DEADLINE_BIG_VALUES - 1, 65).is_ok());
    assert!(matches!(t.count_big(1, 65), Err(Stop::Exhausted)));
    // Without a deadline only the width stops it.
    t.deadline = None;
    assert!(t.count_big(DEADLINE_BIG_VALUES, MAX_RAT_BITS).is_ok());
    let wide = t.count_big(1, MAX_RAT_BITS + 1);
    assert!(matches!(wide, Err(Stop::Exhausted)));
}

#[test]
fn limited_work_on_big_values_ends_after_its_words() {
    let mut t = Tableau::new(1, &AtomTable::default()).expect("builds");
    t.limit_big_work();
    // A value of 65 to 128 bits is two words.
    assert!(t.count_big(BIG_WORK as usize / 2, 65).is_ok());
    assert!(matches!(t.count_big(1, 65), Err(Stop::Exhausted)));
}

#[test]
fn a_check_that_enters_columns_by_fill_in_ends_when_that_cycles() {
    // Eight rows over five terms with most bounds 0. Entering the column the
    // fewest rows hold comes back to a basis and values it had, and would go
    // round for good.
    let n_terms = 6;
    for seed in [836_939, 865_990, 915_765, 979_069, 985_881] {
        let rows = degenerate_rows(n_terms, seed);
        let mut table = AtomTable::new();
        let trail: Vec<Lit> = rows
            .iter()
            .map(|r| {
                table.intern(Atom::LinearLe {
                    terms: r.terms.clone(),
                    bound: r.bound,
                })
            })
            .collect();
        // The tableau after at most `max_pivots` pivots of one check.
        let check = |max_pivots| {
            let mut t = Tableau::new(n_terms, &table).expect("tableau");
            t.grow(&table, |_| true).expect("a larger tableau");
            let mut pivots = 0;
            let r = t
                .sync(&trail, usize::MAX)
                .and_then(|()| t.check(&mut pivots, max_pivots));
            (t, pivots, r)
        };
        let states: Vec<_> = (0..BLAND_AFTER)
            .map(|max| {
                let (t, _, r) = check(max);
                assert!(matches!(r, Err(Stop::Exhausted)), "{seed}: {max} pivots");
                simplex_state(&t)
            })
            .collect();
        let last = states.last().expect("states");
        let seen = states[..states.len() - 1].iter().any(|s| s == last);
        assert!(seen, "{seed}: no basis comes back");
        // The lowest-numbered rule takes over and ends the check.
        let (t, pivots, r) = check(u32::MAX);
        assert!(pivots > BLAND_AFTER && pivots < BLAND_AFTER + 16);
        match (
            conflict_of(r),
            solve_dual_simplex(n_terms, &rows, u32::MAX, &mut 0),
        ) {
            (None, SimplexOutcome::Feasible(_)) => {}
            (Some(c), SimplexOutcome::Unsat(_)) => assert_verified(&t, &table, n_terms, c),
            (new, old) => panic!("{seed}: {new:?} vs {old:?}"),
        }
    }
}

/// Eight rows with bounds mostly 0, so that most bases are degenerate.
fn degenerate_rows(n_terms: usize, seed: u64) -> Vec<LinearRow> {
    let mut rng = XorShift(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut rows = Vec::new();
    while rows.len() < 8 {
        let terms: Vec<(u32, i64)> = (1..n_terms as u32)
            .map(|v| (v, rng.below(9) as i64 - 4))
            .collect();
        let bound = if rng.below(4) == 0 { -1 } else { 0 };
        let (terms, bound) = gcd_tighten_linear(&terms, bound).expect("small forms merge");
        if terms.len() > 1 && !rows.iter().any(|r: &LinearRow| r.terms == terms) {
            rows.push(LinearRow { terms, bound });
        }
    }
    rows
}
