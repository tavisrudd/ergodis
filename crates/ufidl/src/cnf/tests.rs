use super::*;
use crate::contract::to_nnf;
use crate::test_cnf::XorShift;

/// The atom `x_i <= 0`, one Boolean variable per `i`.
fn atom(i: u32) -> Atom {
    Atom::DiffLe {
        lhs: i + 1,
        rhs: 0,
        bound: 0,
    }
}

/// A random formula over `n` atoms with every connective, at most `depth`
/// levels deep.
fn random_formula(rng: &mut XorShift, n: u32, depth: u32) -> Formula {
    let leaf = depth == 0 || rng.below(4) == 0;
    match if leaf { rng.below(3) } else { 3 + rng.below(4) } {
        0 if rng.below(8) == 0 => Formula::True,
        0 if rng.below(8) == 0 => Formula::False,
        0..=2 => Formula::Atom {
            atom: atom(rng.below(n as u64) as u32),
        },
        3 => Formula::Not {
            inner: Box::new(random_formula(rng, n, depth - 1)),
        },
        4 => Formula::Implies {
            lhs: Box::new(random_formula(rng, n, depth - 1)),
            rhs: Box::new(random_formula(rng, n, depth - 1)),
        },
        k => {
            let items = (0..rng.below(4))
                .map(|_| random_formula(rng, n, depth - 1))
                .collect();
            if k == 5 {
                Formula::And { items }
            } else {
                Formula::Or { items }
            }
        }
    }
}

fn eval(f: &Formula, truth: &dyn Fn(&Atom) -> bool) -> bool {
    match f {
        Formula::True => true,
        Formula::False => false,
        Formula::Atom { atom } => truth(atom),
        Formula::Not { inner } => !eval(inner, truth),
        Formula::And { items } => items.iter().all(|i| eval(i, truth)),
        Formula::Or { items } => items.iter().any(|i| eval(i, truth)),
        Formula::Implies { lhs, rhs } => !eval(lhs, truth) || eval(rhs, truth),
    }
}

#[test]
fn tseitin_encoding_is_equisatisfiable_on_random_formulas() {
    let mut rng = XorShift(0x5851_f42d_4c95_7f2d);
    let mut checked = 0;
    for round in 0..2000 {
        let n = 1 + rng.below(3) as u32;
        let f = random_formula(&mut rng, n, 4);
        let mut table = AtomTable::new();
        let mut enc = TseitinEncoder::new(&mut table);
        enc.assert_nnf(&to_nnf(&f, false));
        let clauses = enc.clauses;
        let vars = table.num_vars() as u32;
        if vars > 18 {
            continue;
        }
        checked += 1;
        // For each truth assignment to the atoms, the formula holds exactly
        // when some assignment of the auxiliary variables satisfies the
        // clauses whose atom variables agree with it.
        for atoms in 0u32..1 << n {
            let truth = |a: &Atom| match *a {
                Atom::DiffLe {
                    lhs,
                    rhs: 0,
                    bound: 0,
                } => atoms >> (lhs - 1) & 1 == 1,
                ref other => {
                    let Atom::DiffLe { rhs, .. } = negate_atom(other) else {
                        unreachable!("only difference atoms are generated")
                    };
                    atoms >> (rhs - 1) & 1 == 0
                }
            };
            let expected = eval(&f, &truth);
            // An atom met only negated is interned as its negation.
            let fixed: Vec<(u32, bool)> = (0..n)
                .filter_map(|i| {
                    let holds = atoms >> i & 1 == 1;
                    match table.index.get(&atom(i)) {
                        Some(&l) => Some((lit_var(l), holds != lit_is_neg(l))),
                        None => table
                            .index
                            .get(&negate_atom(&atom(i)))
                            .map(|&l| (lit_var(l), holds == lit_is_neg(l))),
                    }
                })
                .collect();
            let found = (0u32..1 << vars).any(|bits| {
                let value = |v: u32| bits >> v & 1 == 1;
                fixed.iter().all(|&(v, b)| value(v) == b)
                    && clauses
                        .iter()
                        .all(|c| c.iter().any(|&l| value(lit_var(l)) != lit_is_neg(l)))
            });
            assert_eq!(found, expected, "round {round}: {f:?} atoms {atoms:b}");
        }
    }
    assert!(checked > 1500, "only {checked} formulas were small enough");
}

#[test]
fn input_encoding_matches_whole_formula_encoding_and_reports_each_conjunct() {
    let mut rng = XorShift(0x2545_f491_4f6c_dd1d);
    for round in 0..500 {
        let n = 1 + rng.below(4) as u32;
        let mut assumptions: Vec<Formula> = (0..1 + rng.below(3))
            .map(|_| random_formula(&mut rng, n, 3))
            .collect();
        // A nested top-level conjunction, which the conjuncts flatten.
        assumptions.push(Formula::And {
            items: vec![
                random_formula(&mut rng, n, 2),
                Formula::And {
                    items: vec![random_formula(&mut rng, n, 2)],
                },
            ],
        });
        let vc = RefinementVc {
            terms: (0..=n)
                .map(|i| match i {
                    0 => crate::contract::TermDef::Zero,
                    i => crate::contract::TermDef::Var {
                        name: format!("x{i}"),
                    },
                })
                .collect(),
            assumptions,
            goal: random_formula(&mut rng, n, 3),
        };
        let mut whole = AtomTable::new();
        let mut enc = TseitinEncoder::new(&mut whole);
        for a in &vc.assumptions {
            enc.assert_nnf(&to_nnf(a, false));
        }
        enc.assert_nnf(&to_nnf(&vc.goal, true));
        let expected = enc.clauses;

        let mut table = AtomTable::new();
        let mut next = 0;
        let clauses = encode_vc(&vc, &mut table, |f, range| {
            assert!(!matches!(f, Formula::And { .. }), "round {round}");
            assert_eq!(range.start, next, "round {round}: ranges are consecutive");
            next = range.end;
        });
        assert_eq!(next, clauses.len(), "round {round}");
        assert_eq!(clauses, expected, "round {round}");
        assert_eq!(table.atoms, whole.atoms, "round {round}");
    }
}

#[test]
fn encoding_stops_once_its_deadline_has_passed() {
    let vc = RefinementVc {
        terms: vec![crate::contract::TermDef::Zero],
        assumptions: vec![Formula::True, Formula::False],
        goal: Formula::False,
    };
    let past = Some(std::time::Instant::now());
    let mut table = AtomTable::new();
    assert_eq!(encode_vc_until(&vc, &mut table, |_, _| {}, past), None);
    let later = std::time::Instant::now().checked_add(std::time::Duration::from_secs(3600));
    let mut whole = AtomTable::new();
    assert_eq!(
        encode_vc_until(&vc, &mut whole, |_, _| {}, later),
        Some(encode_vc(&vc, &mut AtomTable::new(), |_, _| {}))
    );
}
