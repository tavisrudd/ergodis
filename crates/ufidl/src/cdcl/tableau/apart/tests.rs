use super::*;
use crate::cdcl::tableau::{AtomTable, Stop};
use crate::cnf::Lit;
use crate::contract::Atom;
use crate::test_cnf::XorShift;

/// The tableau of `atoms` over `n_terms` terms with all of them asserted and
/// checked, and its values, or `None` when they are infeasible or some value
/// is a fraction.
fn feasible(n_terms: usize, atoms: &[Atom]) -> Option<(Tableau, Vec<i64>)> {
    let mut table = AtomTable::new();
    let trail: Vec<Lit> = atoms.iter().map(|a| table.intern(a.clone())).collect();
    let mut t = Tableau::new(n_terms, &table).expect("tableau");
    let mut pivots = 0;
    match t
        .sync(&trail, usize::MAX)
        .and_then(|()| t.check(&mut pivots, u32::MAX))
    {
        Ok(()) => {}
        Err(Stop::Conflict(_)) => return None,
        Err(e) => panic!("{e:?}"),
    }
    let vals = (0..n_terms as u32)
        .map(|x| t.value(x).to_i64_exact())
        .collect::<Option<_>>()?;
    Some((t, vals))
}

fn at_most(terms: &[(u32, i64)], bound: i64) -> Atom {
    Atom::LinearLe {
        terms: terms.to_vec(),
        bound,
    }
}

fn holds(atoms: &[Atom], vals: &[i64]) -> bool {
    atoms.iter().all(|a| match a {
        Atom::LinearLe { terms, bound } => {
            let sum: i64 = terms.iter().map(|&(x, k)| k * vals[x as usize]).sum();
            sum <= *bound
        }
        _ => unreachable!("only linear atoms"),
    })
}

#[test]
fn free_terms_move_apart_and_bounded_ones_only_within_their_bounds() {
    let pairs: Vec<(u32, u32)> = (1..=5).flat_map(|i| (0..i).map(move |j| (j, i))).collect();
    // Five terms that differ from each other and from 0, first free, then in
    // 1..=5, which leaves one value each, then in 1..=4, which is too few.
    for (range, found) in [(None, true), (Some((1, 5)), true), (Some((1, 4)), false)] {
        let mut atoms = vec![at_most(&[(1, 1), (2, -1)], 100)];
        for x in 1..=5 {
            if let Some((lo, hi)) = range {
                atoms.extend([at_most(&[(x, 1)], hi), at_most(&[(x, -1)], -lo)]);
            }
        }
        let (t, mut vals) = feasible(6, &atoms).expect("feasible");
        let before = vals.clone();
        assert_eq!(t.move_apart(&mut vals, &pairs), found, "{range:?}");
        if found {
            assert!(holds(&atoms, &vals));
            assert!(pairs
                .iter()
                .all(|&(a, b)| vals[a as usize] != vals[b as usize]));
        } else {
            assert_eq!(vals, before, "a failed try leaves the values");
        }
    }
}

#[test]
fn a_pass_stays_within_the_bytes_it_is_charged() {
    // Every pair of 60 terms has a literal, and each term is in two bounded
    // forms; the tables are cut to what they hold, so nothing is to spare.
    let n = 60;
    let mut table = AtomTable::new();
    let mut pairs = Vec::new();
    for b in 1..n {
        for a in 0..b {
            table.intern(Atom::Neq { lhs: a, rhs: b });
            pairs.push((a, b));
        }
    }
    let chain: Vec<Lit> = (2..n)
        .map(|x| table.intern(at_most(&[(x - 1, 1), (x, 1)], 1_000)))
        .collect();
    let mut t = Tableau::new(n as usize, &table).expect("tableau");
    t.sync(&chain, usize::MAX).expect("the bounds hold at zero");
    t.cols.shrink_to_fit();
    t.form_terms.shrink_to_fit();
    t.lit_bounds.shrink_to_fit();
    let mut vals = vec![0; n as usize];
    let (moved, peak) = ergodis_test_alloc::peak_bytes(|| t.move_apart(&mut vals, &pairs));
    assert!(moved);
    let list = pairs.len() * size_of::<(u32, u32)>();
    let charged = t.sizes().apart_bytes();
    assert!(
        peak + list <= charged,
        "{peak} and {list} of {charged} bytes"
    );
}

#[test]
fn an_equality_holds_both_of_its_terms() {
    // x1 = x2, so neither can move alone, and they must differ.
    let atoms = [
        at_most(&[(1, 1), (2, -1)], 0),
        at_most(&[(1, -1), (2, 1)], 0),
    ];
    let (t, mut vals) = feasible(3, &atoms).expect("feasible");
    assert!(!t.move_apart(&mut vals, &[(1, 2)]));
}

#[test]
fn values_moved_apart_keep_every_random_bound() {
    let mut rng = XorShift(0x5eed_a9a2_7000_0001);
    let (mut moved, mut kept) = (0, 0);
    for round in 0..2_000 {
        let n = 3 + rng.below(5);
        let term = |rng: &mut XorShift| 1 + rng.below(n - 1) as u32;
        let atoms: Vec<Atom> = (0..rng.below(8))
            .map(|_| {
                let (x, y) = (term(&mut rng), term(&mut rng));
                let k = |rng: &mut XorShift| [-3, -2, -1, 1, 2, 3][rng.below(6) as usize];
                let terms = if x == y {
                    vec![(x, k(&mut rng))]
                } else {
                    vec![(x.min(y), k(&mut rng)), (x.max(y), k(&mut rng))]
                };
                at_most(&terms, rng.below(12) as i64 - 3)
            })
            .collect();
        let pairs: Vec<(u32, u32)> = (0..1 + rng.below(8))
            .map(|_| (rng.below(n) as u32, rng.below(n) as u32))
            .filter(|(a, b)| a != b)
            .collect();
        let Some((t, mut vals)) = feasible(n as usize, &atoms) else {
            continue;
        };
        let before = vals.clone();
        if t.move_apart(&mut vals, &pairs) {
            moved += 1;
            assert!(holds(&atoms, &vals), "round {round}");
            assert_eq!(vals[0], 0);
            assert!(pairs
                .iter()
                .all(|&(a, b)| vals[a as usize] != vals[b as usize]));
        } else {
            kept += 1;
            assert_eq!(vals, before);
        }
    }
    assert!(moved > 200 && kept > 20, "{moved} moved, {kept} kept");
}
