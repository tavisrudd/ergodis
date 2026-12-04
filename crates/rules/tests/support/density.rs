#![allow(dead_code)]
//! Deterministic distance fixtures for the replay profile, shared with the
//! test that pins their frontier behaviour.
//!
//! All three fixtures run `dist(y) :- dist(x), edge(x,y).` with `dist(0)` as
//! the only origin, so they differ only in the edge relation.
//!
//! - `sparse`: a unit-cost ring, one improving coordinate per round.
//! - `dense`: the ring plus every other edge at cost 1,000. Dense in edges, but
//!   the expensive edges are dominated after the first wave, so the frontier
//!   collapses back to the ring.
//! - `competitive`: the forward half of the complete graph, edge `(x, y)` for
//!   `x < y` at cost `3^min(y - x, 20)`. That cost is strictly convex in hop
//!   length, so for every `y` the best `k+1`-hop path beats the best `k`-hop
//!   path and coordinate `y` improves in each of the first `y` rounds. The
//!   frontier therefore stays dense for the whole run, which is the negative
//!   control the sparse and dense fixtures do not provide. Backward edges are
//!   omitted: at this cost scale they can never improve anything, so including
//!   them would inflate the frontier's work without changing any result.

use ergodis_contract::composition_graph::ProductRule;
use ergodis_contract::rule_contract::{parse_rules, Fact, Program, Relation, SCHEMA};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Density {
    Sparse,
    Dense,
    Competitive,
}

impl Density {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "sparse" => Some(Self::Sparse),
            "dense" => Some(Self::Dense),
            "competitive" => Some(Self::Competitive),
            _ => None,
        }
    }
}

/// The cost of the competitive fixture's forward edge from `x` to `y`.
pub fn competitive_cost(x: u32, y: u32) -> u32 {
    3u32.pow((y - x).min(20))
}

pub fn program(domain: u32, density: Density) -> Program {
    let mut facts = vec![Fact {
        relation: "dist".into(),
        tuple: vec![0],
        cost: 0,
    }];
    for x in 0..domain {
        for y in 0..domain {
            let cost = match density {
                Density::Competitive if x < y => Some(competitive_cost(x, y)),
                Density::Competitive => None,
                _ => {
                    let chain = y == (x + 1) % domain;
                    if chain {
                        Some(1)
                    } else if density == Density::Dense {
                        Some(1_000)
                    } else {
                        None
                    }
                }
            };
            if let Some(cost) = cost {
                facts.push(Fact {
                    relation: "edge".into(),
                    tuple: vec![x, y],
                    cost,
                });
            }
        }
    }
    Program {
        schema: SCHEMA.into(),
        semiring: "bounded-min-plus-u32".into(),
        stability: 0,
        domain,
        relations: vec![
            Relation {
                name: "edge".into(),
                arity: 2,
                input: true,
            },
            Relation {
                name: "dist".into(),
                arity: 1,
                input: false,
            },
        ],
        facts,
        rules: parse_rules("dist(y) :- dist(x), edge(x,y).").unwrap(),
        symmetries: vec![],
    }
}

/// The scalar slots holding `dist`, after the `edge` relation's own block.
pub fn distance_slots(domain: u32) -> std::ops::Range<usize> {
    let first = (domain * domain) as usize;
    first..first + domain as usize
}

/// The least distances each fixture must produce.
pub fn expected_distances(domain: u32, density: Density) -> Vec<u32> {
    match density {
        Density::Competitive => (0..domain).map(|y| 3 * y).collect(),
        _ => (0..domain).collect(),
    }
}

/// Plain synchronous Kleene iteration over every product each round, with no
/// frontier and no dependency index: the reference the sparse evaluator's
/// answers and round counts are compared against.
/// Returns the valuation, the round count on the producer's convention (the
/// final scan that changes nothing is counted) and the products visited.
pub fn full_scan(
    inputs: &[u32],
    products: &[ProductRule],
    max_rounds: u32,
) -> (Vec<u32>, u32, u64) {
    let mut values = inputs.to_vec();
    let mut next = values.clone();
    let mut product_checks = 0u64;
    for round in 1..=max_rounds {
        let mut changed = false;
        product_checks += products.len() as u64;
        next.copy_from_slice(&values);
        for rule in products {
            let candidate = values[rule.left as usize].saturating_add(values[rule.right as usize]);
            let output = &mut next[rule.output as usize];
            if candidate < *output {
                *output = candidate;
                changed = true;
            }
        }
        std::mem::swap(&mut values, &mut next);
        if !changed {
            return (values, round, product_checks);
        }
    }
    panic!("full scan did not converge within the admitted round bound");
}

/// The number of `dist` coordinates that change in each synchronous round, from
/// an independent naive Kleene iteration written without the frontier or the
/// delta encoding.
pub fn changed_per_round(program: &Program) -> Vec<usize> {
    let grounded = ergodis_contract::rule_contract::ground(program).unwrap();
    let slots = distance_slots(program.domain);
    let mut values = grounded.inputs().to_vec();
    let mut counts = Vec::new();
    loop {
        let mut next = values.clone();
        for rule in grounded.products() {
            let candidate = values[rule.left as usize].saturating_add(values[rule.right as usize]);
            let output = &mut next[rule.output as usize];
            *output = (*output).min(candidate);
        }
        let changed = slots.clone().filter(|&i| next[i] != values[i]).count();
        if changed == 0 && next == values {
            return counts;
        }
        counts.push(changed);
        values = next;
    }
}
