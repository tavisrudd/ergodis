//! Programs solved and checked without a list of their products.
//!
//! On programs small enough to list, the two evaluators and the two pairs of
//! checkers must agree, on true claims and on altered ones. The expected values
//! are those of a reference that evaluates the rules over tuples and shares no
//! slot, product or order with either. Larger graphs are compared with a graph
//! search.

use crate::allocation_counter::counted;
use crate::properties::{boolean_program, program};
use ergodis_contract::composition_graph::Error as ReplayError;
use ergodis_contract::rule_contract::{
    self as contract, parse_rules, Atom, Certificate, Error, Fact, Program, Relation, Term, SCHEMA,
};
use ergodis_contract::support::SupportCertificate;
use ergodis_contract::unlisted::{admit, MAX_DOMAIN, MAX_PRODUCTS, MAX_SCALARS};
use ergodis_rules::certify::certify;
use ergodis_rules::ordered::OrderedPlan;
use ergodis_rules::WeightedRulePlan;
use ergodis_verify::{grounded, unlisted};
use proptest::collection::vec;
use proptest::prelude::*;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

const CLOSURE: &str = "path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z).";
const DISTANCE: &str = "dist(y) :- dist(x), edge(x,y).";
const COSTS: &str = "bounded-min-plus-u32";

fn relation(name: &str, arity: u8, input: bool) -> Relation {
    Relation {
        name: name.to_owned(),
        arity,
        input,
    }
}

fn source(
    semiring: &str,
    domain: u32,
    relations: Vec<Relation>,
    facts: Vec<Fact>,
    rules: &str,
) -> Program {
    Program {
        schema: SCHEMA.to_owned(),
        semiring: semiring.to_owned(),
        stability: 0,
        domain,
        relations,
        facts,
        rules: parse_rules(rules).unwrap(),
        symmetries: Vec::new(),
    }
}

fn fact(relation: &str, tuple: &[u32], cost: u32) -> Fact {
    Fact {
        relation: relation.to_owned(),
        tuple: tuple.to_vec(),
        cost,
    }
}

/// The exact cost of each derivable tuple, from the rules as written: every
/// choice of labels for the variables, until nothing improves.
fn reference(program: &Program) -> BTreeMap<(String, Vec<u32>), u128> {
    let boolean = program.semiring == "boolean";
    let mut costs = BTreeMap::new();
    for fact in &program.facts {
        let present = if boolean { 1 } else { u32::MAX };
        if boolean == (fact.cost == present) {
            let cost = if boolean { 0 } else { u128::from(fact.cost) };
            let held = costs.entry((fact.relation.clone(), fact.tuple.clone()));
            let held = held.or_insert(cost);
            *held = cost.min(*held);
        }
    }
    let labels = program.domain;
    loop {
        let before = costs.clone();
        for rule in &program.rules {
            for choice in 0..labels.pow(3) {
                let chosen = [
                    choice / labels / labels,
                    choice / labels % labels,
                    choice % labels,
                ];
                let tuple = |atom: &Atom| {
                    let terms = atom.terms.iter().map(|term| match term {
                        Term::Constant(label) => *label,
                        Term::Variable(name) => {
                            chosen["xyz".find(name.as_str()).expect("a variable x, y or z")]
                        }
                    });
                    (atom.relation.clone(), terms.collect::<Vec<_>>())
                };
                let body = rule.body.iter().map(|atom| before.get(&tuple(atom)));
                if let Some(cost) = body.sum::<Option<u128>>() {
                    let held = costs.entry(tuple(&rule.head)).or_insert(cost);
                    *held = cost.min(*held);
                }
            }
        }
        if costs == before {
            return costs;
        }
    }
}

/// The values that the reference expects of a certificate, or `None` when a
/// cost is too large.
fn expected(program: &Program) -> Option<Vec<u32>> {
    let costs = reference(program);
    let boolean = program.semiring == "boolean";
    let mut values = Vec::new();
    for relation in &program.relations {
        let count = program.domain.pow(relation.arity.into());
        for position in 0..count {
            let mut rest = position;
            let mut tuple = Vec::new();
            for _ in 0..relation.arity {
                tuple.insert(0, rest % program.domain);
                rest /= program.domain;
            }
            values.push(match costs.get(&(relation.name.clone(), tuple)) {
                Some(_) if boolean => 1,
                None if boolean => 0,
                Some(&cost) if cost >= u128::from(u32::MAX) => return None,
                Some(&cost) => cost as u32,
                None => u32::MAX,
            });
        }
    }
    values.push(u32::from(boolean));
    Some(values)
}

fn unlisted_certificates(program: &Program) -> Result<(Certificate, SupportCertificate), Error> {
    let plan = OrderedPlan::new(program.clone())?;
    let mut workspace = plan.workspace();
    let certificate = plan.certificate(&mut workspace)?;
    Ok((certificate, plan.support_certificate(&mut workspace)?))
}

/// The verdict on each certificate without the list. With it the verdict is the
/// same, though a claim with two mistakes may be refused for the other one.
fn verdicts(
    program: &Program,
    certificate: &Certificate,
    support: &SupportCertificate,
) -> (Result<u32, Error>, Result<(), Error>) {
    let rounds = unlisted::verify(program, certificate);
    let listed = grounded::verify(program, certificate).map(|verified| verified.rounds());
    assert_eq!(rounds.clone().ok(), listed.ok());
    let supported = unlisted::verify_support(program, support);
    let listed = grounded::verify_support(program, support);
    assert_eq!(supported.clone().ok(), listed.ok());
    (rounds, supported)
}

/// Compare everything on a program that can also be listed.
fn agree(program: &Program) {
    let plan = WeightedRulePlan::new(program.clone()).unwrap();
    let listed = plan.certificate(&mut plan.workspace());
    let ordered = unlisted_certificates(program);
    let Some(values) = expected(program) else {
        let error = listed.unwrap_err();
        assert!(matches!(error, Error::CostLimit { .. }));
        assert_eq!(ordered.unwrap_err(), error);
        return;
    };
    let (certificate, support) = ordered.unwrap();
    assert_eq!(certificate, listed.unwrap());
    assert_eq!((&certificate.values, &support.values), (&values, &values));
    let accepted = verdicts(program, &certificate, &support);
    assert_eq!(accepted, (Ok(certificate.rounds), Ok(())));
    // The listed evaluator's support certificate names other derivations.
    let mut workspace = plan.workspace();
    plan.evaluate_into(&mut workspace).unwrap();
    let support = plan.support_certificate(&workspace).unwrap();
    assert_eq!(verdicts(program, &certificate, &support), accepted);
}

/// Costs near the largest, so that sums pass it.
fn costly(scale: u32) -> impl Strategy<Value = Program> {
    program().prop_map(move |mut program| {
        for fact in &mut program.facts {
            fact.cost = fact.cost.saturating_mul(scale);
        }
        program
    })
}

fn admitted(program: &Program) -> bool {
    contract::ground(program).is_ok()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    #[test]
    fn costs_agree_with_the_listed_products_and_the_reference(
        program in program().prop_filter("admitted", admitted)
    ) {
        agree(&program);
    }

    #[test]
    fn reachable_facts_agree_with_the_listed_products_and_the_reference(
        program in boolean_program().prop_filter("admitted", admitted)
    ) {
        agree(&program);
    }

    #[test]
    fn the_largest_costs_agree_with_the_listed_products_and_the_reference(
        program in costly(5_000_000).prop_filter("admitted", admitted)
    ) {
        agree(&program);
    }

    /// Alter a true claim. The checkers with and without the list agree, and
    /// they accept no values but the expected ones.
    #[test]
    fn altered_claims_get_the_same_verdict_and_only_true_values_pass(
        program in prop_oneof![program(), boolean_program()].prop_filter("admitted", admitted),
        changes in vec((0..5u8, any::<prop::sample::Index>(), 0..4u32), 1..4),
    ) {
        let (mut certificate, mut support) = unlisted_certificates(&program).unwrap();
        let values = certificate.values.clone();
        let boolean = program.semiring == "boolean";
        for (part, index, change) in changes {
            let index = index.index(values.len());
            let value = match (change, boolean) {
                (0, false) => u32::MAX,
                (change, false) => values[index].wrapping_sub(2).wrapping_add(change),
                (change, true) => change % 3,
            };
            match part {
                0 => certificate.values[index] = value,
                1 => certificate.rounds = (certificate.rounds + change).saturating_sub(2),
                2 => support.values[index] = value,
                3 => support.ranks[index] = change,
                _ => support.witnesses[index] = change,
            }
        }
        let (replayed, supported) = verdicts(&program, &certificate, &support);
        prop_assert!(replayed.is_err() || certificate.values == values);
        prop_assert!(supported.is_err() || support.values == values);
    }
}

/// Facts that would justify each other at no cost.
#[test]
fn a_cycle_without_a_start_is_refused() {
    let relations = vec![relation("p", 1, false)];
    let program = source(
        COSTS,
        2,
        relations,
        Vec::new(),
        "p(0) :- p(1). p(1) :- p(0).",
    );
    let (mut certificate, mut support) = unlisted_certificates(&program).unwrap();
    assert_eq!(certificate.values, [u32::MAX, u32::MAX, 0]);
    certificate.values = vec![5, 5, 0];
    certificate.rounds = 3;
    support.values = vec![5, 5, 0];
    (support.ranks, support.witnesses) = (vec![1, 2, 0], vec![1, 2, 0]);
    let refused = (Err(ReplayError::Claim.into()), Err(Error::Support));
    assert_eq!(verdicts(&program, &certificate, &support), refused);
}

/// A fact that borrows the derivation of another fact of the same cost.
#[test]
fn a_witness_for_another_fact_is_refused() {
    let relations = vec![relation("p", 1, false), relation("q", 1, true)];
    let facts = vec![fact("q", &[0], 5)];
    let program = source(COSTS, 2, relations, facts, "p(x) :- q(x).");
    let (mut certificate, mut support) = unlisted_certificates(&program).unwrap();
    let absent = u32::MAX;
    assert_eq!(support.values, [5, absent, 5, absent, 0]);
    assert_eq!(support.witnesses, [1, 0, 0, 0, 0]);
    assert_eq!(support.ranks, [1, 0, 0, 0, 0]);
    certificate.values[1] = 5;
    (support.values[1], support.witnesses[1], support.ranks[1]) = (5, 1, 1);
    let refused = (Err(ReplayError::Claim.into()), Err(Error::Support));
    assert_eq!(verdicts(&program, &certificate, &support), refused);
}

fn graph(semiring: &str, domain: u32, edges: &[(u32, u32, u32)], rules: &str) -> Program {
    let edges = edges
        .iter()
        .map(|&(x, y, cost)| fact("edge", &[x, y], cost));
    let mut facts: Vec<_> = edges.collect();
    let derived = if rules == DISTANCE {
        facts.push(fact("dist", &[0], u32::from(semiring == "boolean")));
        relation("dist", 1, false)
    } else {
        relation("path", 2, false)
    };
    let relations = vec![derived, relation("edge", 2, true)];
    source(semiring, domain, relations, facts, rules)
}

/// Deterministic edges with costs from 0 to 99, about `degree` from each node,
/// and none into or out of the last few nodes.
fn edges(domain: u32, degree: u32) -> Vec<(u32, u32, u32)> {
    let mut state = 7_u64;
    let mut below = |bound: u32| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        ((state >> 33) % u64::from(bound)) as u32
    };
    let nodes = domain - 3;
    (0..nodes * degree)
        .map(|_| (below(nodes), below(nodes), below(100)))
        .collect()
}

/// The least cost of a path with at least one edge from `start` to each node,
/// by Dijkstra's algorithm.
fn search(domain: u32, edges: &[(u32, u32, u32)], start: u32) -> Vec<Option<u32>> {
    let mut after = vec![Vec::new(); domain as usize];
    for &(from, to, cost) in edges {
        after[from as usize].push((to, cost));
    }
    let mut costs = vec![None; domain as usize];
    let mut queue = BinaryHeap::new();
    queue.extend(
        after[start as usize]
            .iter()
            .map(|&(to, cost)| Reverse((cost, to))),
    );
    while let Some(Reverse((cost, node))) = queue.pop() {
        if costs[node as usize].is_none() {
            costs[node as usize] = Some(cost);
            let further = after[node as usize].iter();
            queue.extend(further.map(|&(to, more)| Reverse((cost + more, to))));
        }
    }
    costs
}

/// The closure at both sides of the size from which it is no longer listed,
/// and far beyond it.
#[test]
fn closures_agree_with_a_graph_search() {
    for (domain, degree) in [(24, 2), (25, 2), (32, 3), (33, 3), (90, 2), (300, 3)] {
        let edges = edges(domain, degree);
        let costs: Vec<_> = (0..domain)
            .flat_map(|start| search(domain, &edges, start))
            .collect();
        let given: Vec<_> = edges.iter().map(|&(x, y, _)| (x, y, 1)).collect();
        for (semiring, edges) in [(COSTS, &edges), ("boolean", &given)] {
            let program = graph(semiring, domain, edges, CLOSURE);
            assert_eq!(contract::ground(&program).is_ok(), domain <= 24);
            for support in [false, true] {
                let certified = certify(program.clone(), support).unwrap();
                let paths = &certified.values[..costs.len()];
                for (value, cost) in paths.iter().zip(&costs) {
                    let boolean = u32::from(cost.is_some());
                    let cost = cost.unwrap_or(u32::MAX);
                    assert_eq!(*value, if semiring == COSTS { cost } else { boolean });
                }
            }
        }
    }
}

/// A chain has the most rounds, and each value is reached in its own.
#[test]
fn a_long_chain_states_its_rounds() {
    let domain = 400;
    let chain: Vec<_> = (1..domain).map(|node| (node - 1, node, 1)).collect();
    let program = graph(COSTS, domain, &chain, DISTANCE);
    let (mut certificate, support) = unlisted_certificates(&program).unwrap();
    let distances: Vec<u32> = (0..domain).collect();
    assert_eq!(certificate.values[..400], distances);
    assert_eq!(support.ranks[..400], distances);
    // 399 rounds with a change, and one without.
    assert_eq!(certificate.rounds, 400);
    assert_eq!(unlisted::verify(&program, &certificate), Ok(400));
    // Node 0 is also a possible output, so 400 outputs allow 401 rounds.
    certificate.rounds = 401;
    assert_eq!(unlisted::verify(&program, &certificate), Ok(400));
    certificate.rounds = 402;
    assert_eq!(unlisted::verify(&program, &certificate), Err(Error::Budget));
    certificate.rounds = 399;
    let short = Err(ReplayError::Budget.into());
    assert_eq!(unlisted::verify(&program, &certificate), short);
}

/// A cost of 4294967295 is refused by the evaluator and by the checker, also
/// where only a list would be too long.
#[test]
fn a_hidden_cost_is_refused_at_a_larger_size() {
    let road = |last| [(0, 40, u32::MAX - 10), (40, 41, last), (41, 42, 0)];
    let program = graph(COSTS, 60, &road(9), DISTANCE);
    let (certificate, support) = unlisted_certificates(&program).unwrap();
    assert_eq!(certificate.values[41..43], [u32::MAX - 1; 2]);
    unlisted::verify_support(&program, &support).unwrap();
    let program = graph(COSTS, 60, &road(10), DISTANCE);
    let error = Error::CostLimit {
        relation: "dist".to_owned(),
        tuple: vec![41],
    };
    assert_eq!(unlisted_certificates(&program).unwrap_err(), error);
    // The claim that the two facts are absent, bound to this program.
    let source_id = admit(&program).unwrap().source_id();
    let absent = |values: &[u32]| {
        let mut values = values.to_vec();
        values[41..43].fill(u32::MAX);
        // The road from 40 to 41, after the 60 distances.
        values[60 + 40 * 60 + 41] = 10;
        values
    };
    let certificate = Certificate {
        source_id,
        values: absent(&certificate.values),
        ..certificate
    };
    let support = SupportCertificate {
        source_id,
        values: absent(&support.values),
        ..support
    };
    assert_eq!(unlisted::verify(&program, &certificate), Err(error.clone()));
    assert_eq!(unlisted::verify_support(&program, &support), Err(error));
}

#[test]
fn each_bound_is_tried_at_its_edge() {
    let unary = |domain| {
        let relations = vec![relation("p", 1, false), relation("q", 1, false)];
        source(COSTS, domain, relations, Vec::new(), "p(x) :- q(x).")
    };
    admit(&unary(MAX_DOMAIN)).unwrap();
    assert_eq!(admit(&unary(MAX_DOMAIN + 1)).unwrap_err(), Error::Budget);
    assert_eq!(admit(&unary(u32::MAX)).unwrap_err(), Error::Budget);
    // 1023 ** 2 + 2 * 1023 = 1048575 slots, and the unit is one more.
    let mut relations = vec![relation("edge", 2, false)];
    relations.extend(["p", "q"].map(|name| relation(name, 1, false)));
    let mut wide = source(COSTS, 1023, relations, Vec::new(), "p(x) :- q(x).");
    assert_eq!(admit(&wide).unwrap().inputs().len(), MAX_SCALARS);
    wide.relations.push(relation("found", 0, false));
    assert_eq!(admit(&wide).unwrap_err(), Error::Budget);
    // 644 ** 3 + 644 ** 2 = 267504720 products, and 645 labels have 268752150.
    let closure = |domain| graph(COSTS, domain, &[], CLOSURE);
    let products = admit(&closure(644)).unwrap().products();
    assert_eq!(products, 267_504_720);
    assert!(products as usize <= MAX_PRODUCTS && 268_752_150 > MAX_PRODUCTS);
    assert_eq!(admit(&closure(645)).unwrap_err(), Error::Budget);
    let mut symmetric = graph(COSTS, 40, &[], DISTANCE);
    symmetric.symmetries = vec![(0..1641).collect()];
    assert_eq!(admit(&symmetric).unwrap_err(), Error::Budget);
}

#[test]
fn repeated_evaluation_without_a_list_has_no_allocation() {
    let program = graph(COSTS, 60, &edges(60, 3), CLOSURE);
    let plan = OrderedPlan::new(program).unwrap();
    let mut workspace = plan.workspace();
    let ((), allocations) = counted(|| {
        for _ in 0..20 {
            plan.evaluate_into(&mut workspace).unwrap();
        }
    });
    assert_eq!(allocations, 0);
}
