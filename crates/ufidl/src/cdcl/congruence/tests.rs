use super::*;

fn vc() -> RefinementVc {
    let var = |name: &str| TermDef::Var { name: name.into() };
    let app = |func: &str, arg: u32| TermDef::App {
        name: format!("{func}({arg})"),
        func: func.into(),
        args: vec![arg],
    };
    RefinementVc {
        // 1..=4: x, y, z, w; 5..=7: f(x), f(y), f(z); 8, 9: g(f(x)), g(f(z)).
        terms: vec![
            TermDef::Zero,
            var("x"),
            var("y"),
            var("z"),
            var("w"),
            app("f", 1),
            app("f", 2),
            app("f", 3),
            app("g", 5),
            app("g", 7),
        ],
        assumptions: Vec::new(),
        goal: crate::contract::Formula::False,
    }
}

#[test]
fn explanations_name_only_the_equalities_used() {
    let vc = vc();
    let mut graph = EqualityGraph::new(vc.terms.len(), 3);
    graph.add_lits(1, 2, 10, NO_LIT);
    graph.add_lits(2, 3, 12, 13);
    graph.add_lits(3, 4, 14, NO_LIT);
    let steps = [
        CongruenceStep { lhs: 5, rhs: 6 },
        CongruenceStep { lhs: 6, rhs: 7 },
        CongruenceStep { lhs: 8, rhs: 9 },
    ];
    for s in &steps {
        graph.add_step(s);
    }

    let mut lits = BTreeSet::new();
    let used = graph.explain(&vc, &steps, &BTreeSet::from([1]), &mut lits);
    assert_eq!(used, Some(vec![steps[1].clone()]));
    assert_eq!(lits, BTreeSet::from([12, 13]));

    // `g(f(x)) = g(f(z))` needs `f(x) = f(z)`, which takes both earlier
    // steps and every literal joining x to z, but not `z = w`.
    let mut lits = BTreeSet::new();
    let used = graph.explain(&vc, &steps, &BTreeSet::from([2]), &mut lits);
    assert_eq!(used, Some(steps.to_vec()));
    assert_eq!(lits, BTreeSet::from([10, 12, 13]));
}
