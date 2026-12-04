use super::*;
use crate::ranked_completeness;
use ergodis_contract::datalog::DATALOG_SCHEMA;
use ergodis_contract::rule_contract::{parse_rules, Fact, Program, Relation};
use std::collections::BTreeSet;

const DOMAIN: u32 = 5;

/// Rules over one input relation `edge` and one derived binary relation
/// `h`, chosen so that every body length and every pruning level of the
/// two closed-world checkers is reached: the level after which every head
/// variable is bound is noted beside each.
const RULES: &[&str] = &[
    // Three atoms, head bound after the first.
    "h(x,y) :- edge(x,y), edge(y,z), edge(z,x).",
    // Three atoms, head bound after the second.
    "h(x,z) :- edge(x,y), edge(y,z), edge(z,w).",
    // Four atoms, head bound after the first.
    "h(x,y) :- edge(x,y), edge(y,z), edge(z,w), edge(w,x).",
    // Four atoms, head bound after the second.
    "h(x,z) :- edge(x,y), edge(y,z), edge(z,w), edge(w,v).",
    // Four atoms, head bound after the third.
    "h(x,w) :- edge(x,y), edge(y,z), edge(z,w), edge(w,v).",
    // Head bound only by the last atom: nothing to prune.
    "h(x,w) :- edge(x,y), edge(y,z), edge(z,w).",
];

fn program(rule: &str, edges: &[(u32, u32)]) -> Program {
    let binary = |name: &str, input: bool| Relation {
        name: name.to_owned(),
        arity: 2,
        input,
    };
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: DOMAIN,
        relations: vec![binary("edge", true), binary("h", false)],
        facts: edges
            .iter()
            .map(|&(x, y)| Fact {
                relation: "edge".to_owned(),
                tuple: vec![x, y],
                cost: 1,
            })
            .collect(),
        rules: parse_rules(rule).unwrap(),
        symmetries: Vec::new(),
    }
}

/// Every head tuple some body match yields, by enumerating every
/// assignment of the rule's variables.
fn heads(admitted: &Admitted, edges: &BTreeSet<(u32, u32)>) -> BTreeSet<(u32, u32)> {
    let rule = &admitted.rules()[0];
    let variables = u32::from(rule.variables);
    let value = |slot: &Slot, assignment: &[u32]| match *slot {
        Slot::Constant(value) => value,
        Slot::Variable(v) => assignment[usize::from(v)],
    };
    let mut out = BTreeSet::new();
    for code in 0..DOMAIN.pow(variables) {
        let assignment: Vec<u32> = (0..variables)
            .map(|v| code / DOMAIN.pow(v) % DOMAIN)
            .collect();
        let matched = rule.body.iter().all(|atom| {
            edges.contains(&(
                value(&atom.slots[0], &assignment),
                value(&atom.slots[1], &assignment),
            ))
        });
        if matched {
            out.insert((
                value(&rule.head.slots[0], &assignment),
                value(&rule.head.slots[1], &assignment),
            ));
        }
    }
    out
}

/// Both closed-world checkers' verdicts on `edge` with `h` holding
/// exactly `listed`.
fn verdicts(
    admitted: &Admitted,
    edges: &BTreeSet<(u32, u32)>,
    listed: &BTreeSet<(u32, u32)>,
) -> [Result<(), u32>; 2] {
    let mut candidates = vec![Vec::new(), Vec::new()];
    let mut store = RelationStore::new(admitted, &mut candidates, DIRECT_LIMIT);
    for &(x, y) in edges {
        assert!(store.insert(0, &[x, y]));
    }
    for &(x, y) in listed {
        assert!(store.insert(1, &[x, y]));
    }
    let mut indexes = JoinIndexes::new(admitted.relations().len(), DIRECT_LIMIT);
    let trace = closed_world(admitted, &store, &mut indexes);
    let mut indexes = JoinIndexes::new(admitted.relations().len(), DIRECT_LIMIT);
    let ranked = ranked_completeness::closed_world(admitted, &store, &mut indexes);
    [trace, ranked]
}

/// Present-head pruning skips only subtrees whose head is present, so a
/// missing head is still found at every pruning level: removing any one
/// derivable head tuple makes both checkers reject the rule, the full set
/// is accepted, and a head nothing derives changes nothing.
#[test]
fn a_missing_head_is_found_at_every_pruning_level() {
    let graphs: [&[(u32, u32)]; 3] = [
        &[(0, 1), (1, 2), (2, 0), (2, 3), (3, 0), (3, 4), (1, 0)],
        &[
            (0, 1),
            (1, 0),
            (1, 2),
            (2, 1),
            (2, 3),
            (3, 2),
            (0, 3),
            (3, 0),
            (2, 0),
        ],
        &[(0, 1), (0, 2), (1, 2), (2, 0), (2, 1), (4, 4)],
    ];
    for rule in RULES {
        for graph in graphs {
            let edges: BTreeSet<(u32, u32)> = graph.iter().copied().collect();
            let admitted = datalog::admit(&program(rule, graph)).unwrap();
            let derived = heads(&admitted, &edges);
            assert!(!derived.is_empty(), "{rule}: the case is vacuous");
            assert_eq!(
                verdicts(&admitted, &edges, &derived),
                [Ok(()), Ok(())],
                "{rule}"
            );
            for missing in &derived {
                let mut listed = derived.clone();
                listed.remove(missing);
                assert_eq!(
                    verdicts(&admitted, &edges, &listed),
                    [Err(0), Err(0)],
                    "{rule}: {missing:?} is missing"
                );
            }
            let mut extra = derived.clone();
            extra.extend((0..DOMAIN).map(|x| (x, x)));
            assert_eq!(
                verdicts(&admitted, &edges, &extra),
                [Ok(()), Ok(())],
                "{rule}"
            );
        }
    }
}
