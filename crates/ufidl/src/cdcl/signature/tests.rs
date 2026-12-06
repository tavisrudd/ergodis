use super::*;
use crate::contract::Formula;
use crate::test_cnf::XorShift;

fn var(name: &str) -> TermDef {
    TermDef::Var { name: name.into() }
}

fn app(func: &str, args: Vec<u32>) -> TermDef {
    TermDef::App {
        name: format!("{func}{args:?}"),
        func: func.into(),
        args,
    }
}

fn vc_of(terms: Vec<TermDef>) -> RefinementVc {
    RefinementVc {
        terms,
        assumptions: Vec::new(),
        goal: Formula::False,
    }
}

/// Congruence closure by comparing every pair of applications until no
/// pair merges.
fn all_pairs_closure(vc: &RefinementVc, uf: &mut UnionFind<false>) {
    let apps: Vec<usize> = (0..vc.terms.len())
        .filter(|&t| matches!(vc.terms[t], TermDef::App { .. }))
        .collect();
    loop {
        let mut changed = false;
        for &a in &apps {
            for &b in &apps {
                let (
                    TermDef::App {
                        func: fa, args: xa, ..
                    },
                    TermDef::App {
                        func: fb, args: xb, ..
                    },
                ) = (&vc.terms[a], &vc.terms[b])
                else {
                    unreachable!()
                };
                if fa == fb
                    && xa.len() == xb.len()
                    && xa.iter().zip(xb).all(|(&x, &y)| uf.same(x, y))
                {
                    changed |= uf.union(a as u32, b as u32);
                }
            }
        }
        if !changed {
            return;
        }
    }
}

/// Terms 1..=4 are variables; the rest are random applications of `f`
/// (unary) and `g` (binary) over earlier terms.
fn random_terms(rng: &mut XorShift) -> Vec<TermDef> {
    let mut terms = vec![TermDef::Zero, var("x"), var("y"), var("z"), var("w")];
    for _ in 0..4 + rng.below(12) {
        let n = terms.len() as u64;
        let arg = |rng: &mut XorShift| 1 + rng.below(n - 1) as u32;
        terms.push(if rng.below(2) == 0 {
            app("f", vec![arg(rng)])
        } else {
            app("g", vec![arg(rng), arg(rng)])
        });
    }
    terms
}

#[test]
fn signature_closure_matches_all_pairs_closure_even_when_every_lookup_collides() {
    let mut rng = XorShift(0x51_6e47_c105_e5ed);
    let mut merges = 0;
    for round in 0..500 {
        let vc = vc_of(random_terms(&mut rng));
        let n = vc.terms.len();
        let equalities: Vec<(u32, u32)> = (0..rng.below(4))
            .map(|_| {
                (
                    1 + rng.below(n as u64 - 1) as u32,
                    1 + rng.below(n as u64 - 1) as u32,
                )
            })
            .collect();
        let start = |uf: &mut UnionFind<false>| {
            for &(a, b) in &equalities {
                uf.union(a, b);
            }
        };
        let mut reference = UnionFind::<false>::new(n);
        start(&mut reference);
        all_pairs_closure(&vc, &mut reference);
        for mut sigs in [Signatures::new(&vc), Signatures::with_one_probe_chain(&vc)] {
            let mut uf = UnionFind::<false>::new(n);
            start(&mut uf);
            let mut steps = Vec::new();
            sigs.close(&mut uf, |a, b| steps.push((a, b)));
            merges += steps.len();
            for a in 0..n as u32 {
                for b in 0..n as u32 {
                    assert_eq!(
                        uf.same(a, b),
                        reference.same(a, b),
                        "round {round}: terms {a} and {b}"
                    );
                }
            }
        }
    }
    assert!(merges > 500, "{merges} congruence merges");
}

#[test]
fn colliding_applications_merge_only_on_matching_symbols_and_classes() {
    // 1, 2: x, y; 3..=6: f(x), f(y), g(x), g(y); x = y.
    let vc = vc_of(vec![
        TermDef::Zero,
        var("x"),
        var("y"),
        app("f", vec![1]),
        app("f", vec![2]),
        app("g", vec![1]),
        app("g", vec![2]),
    ]);
    let mut sigs = Signatures::with_one_probe_chain(&vc);
    let mut uf = UnionFind::<false>::new(vc.terms.len());
    uf.union(1, 2);
    let mut steps = Vec::new();
    let passes = sigs.close(&mut uf, |a, b| steps.push((a, b)));
    assert_eq!(steps, [(3, 4), (5, 6)]);
    assert_eq!(passes, 2);
    assert!(!uf.same(3, 5));

    // With x = y = 1, f(x) = 7 and f(y) = 8 disagree; g agrees.
    let vals = [0, 1, 1, 7, 8, 2, 2];
    assert_eq!(sigs.inconsistent(&vals), Some((0, 1)));
    let vals = [0, 1, 1, 7, 7, 2, 2];
    assert_eq!(sigs.inconsistent(&vals), None);
}
