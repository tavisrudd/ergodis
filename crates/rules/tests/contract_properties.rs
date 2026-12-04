//! Generated-program properties for the rule-contract semantics: declared
//! symmetries, the round budget, source binding and the saturating boundary.
//!
//! The generators here are deliberately self-contained rather than shared with
//! `properties.rs`, which installs a counting global allocator that would
//! otherwise measure these programs too.

use ergodis_contract::composition_graph::{Error as ReplayError, Limits};
use ergodis_contract::rule_contract::{
    self as contract, Atom, Certificate, Error, Fact, Program, Relation, Rule, Term, SCHEMA,
};
use ergodis_contract::weight::BoundedMinPlus;
use ergodis_rules::WeightedRulePlan;
use ergodis_verify::composition_graph;
use ergodis_verify::grounded::verify as verify_grounded;
use proptest::collection::vec;
use proptest::prelude::*;

const NAMES: [&str; 3] = ["r0", "r1", "r2"];
const VARIABLES: [&str; 2] = ["x", "y"];

fn base(domain: u32, relations: Vec<Relation>, facts: Vec<Fact>, rules: Vec<Rule>) -> Program {
    Program {
        schema: SCHEMA.to_owned(),
        semiring: "bounded-min-plus-u32".to_owned(),
        stability: 0,
        domain,
        relations,
        facts,
        rules,
        symmetries: Vec::new(),
    }
}

/// The scalar coordinate permutation a domain permutation induces on a
/// grounding: relation slots move with their tuples and the unit is fixed.
fn induced(relations: &[Relation], domain: u32, sigma: &[u32]) -> Vec<u32> {
    let mut permutation = Vec::new();
    let mut offset = 0u32;
    for relation in relations {
        let arity = u32::from(relation.arity);
        let count = domain.pow(arity);
        for code in 0..count {
            let mut digits = Vec::new();
            let mut rest = code;
            for _ in 0..arity {
                digits.push(rest % domain);
                rest /= domain;
            }
            let mut image = 0u32;
            for &digit in digits.iter().rev() {
                image = image * domain + sigma[digit as usize];
            }
            permutation.push(offset + image);
        }
        offset += count;
    }
    permutation.push(offset);
    permutation
}

/// A program with a built-in automorphism: every rule uses variables only, so
/// the grounded product multiset is closed under any domain relabelling, and
/// every generated fact is replaced by its whole orbit at one cost, so the
/// input vector is invariant. `sigma` is a rotation, hence fixed-point free.
fn symmetric_program() -> impl Strategy<Value = (Program, Vec<u32>)> {
    (2u32..=4, vec((1u8..=2, any::<bool>()), 1..=3)).prop_flat_map(|(domain, declared)| {
        let relations: Vec<Relation> = declared
            .into_iter()
            .enumerate()
            .map(|(i, (arity, input))| Relation {
                name: NAMES[i].to_owned(),
                arity,
                input,
            })
            .collect();
        let outputs: Vec<Relation> = relations.iter().filter(|r| !r.input).cloned().collect();
        let facts = vec(
            (0..relations.len(), vec(0..domain, 1..=2), 0u32..=1_000),
            0..=5,
        );
        let rules = if outputs.is_empty() {
            Just(Vec::new()).boxed()
        } else {
            vec(
                (
                    0..outputs.len(),
                    vec(0usize..2, 1..=4),
                    0usize..2,
                    1usize..=2,
                ),
                0..=3,
            )
            .boxed()
        };
        (
            Just(domain),
            Just(relations),
            Just(outputs),
            facts,
            rules,
            1..domain,
        )
            .prop_map(|(domain, relations, outputs, facts, rules, shift)| {
                let sigma: Vec<u32> = (0..domain).map(|v| (v + shift) % domain).collect();
                let mut closed = Vec::new();
                for (index, tuple, cost) in facts {
                    let relation = &relations[index];
                    let arity = usize::from(relation.arity);
                    let mut tuple: Vec<u32> = tuple.into_iter().take(arity).collect();
                    while tuple.len() < arity {
                        tuple.push(0);
                    }
                    let mut orbit = tuple;
                    for _ in 0..domain {
                        closed.push(Fact {
                            relation: relation.name.clone(),
                            tuple: orbit.clone(),
                            cost,
                        });
                        orbit = orbit.iter().map(|&v| sigma[v as usize]).collect();
                    }
                }
                let variable = |i: usize| Term::Variable(VARIABLES[i % 2].to_owned());
                let grounded_rules: Vec<Rule> = rules
                    .into_iter()
                    .map(|(head_index, terms, head_variable, body_atoms)| {
                        let head = &outputs[head_index];
                        let mut cursor = terms.into_iter().cycle();
                        let body: Vec<Atom> = (0..body_atoms)
                            .map(|i| {
                                let relation = &relations[i % relations.len()];
                                Atom {
                                    relation: relation.name.clone(),
                                    terms: (0..relation.arity)
                                        .map(|_| variable(cursor.next().unwrap()))
                                        .collect(),
                                }
                            })
                            .collect();
                        Rule {
                            head: Atom {
                                relation: head.name.clone(),
                                terms: (0..head.arity).map(|_| variable(head_variable)).collect(),
                            },
                            body,
                        }
                    })
                    .collect();
                let permutation = induced(&relations, domain, &sigma);
                let mut program = base(domain, relations, closed, grounded_rules);
                program.symmetries.push(permutation.clone());
                (program, permutation)
            })
    })
}

fn admitted_symmetric() -> impl Strategy<Value = (Program, Vec<u32>)> {
    symmetric_program().prop_filter("admitted by grounding", |(p, _)| {
        contract::ground(p).is_ok()
    })
}

fn certified(program: &Program) -> (WeightedRulePlan, Certificate) {
    let plan = WeightedRulePlan::new(program.clone()).unwrap();
    let certificate = plan.certificate(&mut plan.workspace()).unwrap();
    (plan, certificate)
}

/// The recursive relations every general program below is built over: one
/// input edge relation and two derived unary relations.
fn relations() -> Vec<Relation> {
    vec![
        Relation {
            name: "e".to_owned(),
            arity: 2,
            input: true,
        },
        Relation {
            name: "p".to_owned(),
            arity: 1,
            input: false,
        },
        Relation {
            name: "q".to_owned(),
            arity: 1,
            input: false,
        },
    ]
}

const RULE_TEXT: [&str; 4] = [
    "p(y) :- p(x), e(x,y).",
    "q(x) :- p(x).",
    "p(x) :- q(x), e(x,x).",
    "q(y) :- q(x), e(x,y).",
];

/// Recursive programs over a fixed admissible rule pool and generated facts,
/// so every draw is admitted and no rejection sampling is needed. `costs`
/// selects the cost band, which is what separates the ordinary properties from
/// the saturating-boundary one.
fn general_program(costs: impl Strategy<Value = u32> + Clone) -> impl Strategy<Value = Program> {
    (2u32..=4, vec(any::<bool>(), 4)).prop_flat_map(move |(domain, chosen)| {
        let rules: Vec<Rule> = RULE_TEXT
            .iter()
            .zip(&chosen)
            .filter(|(_, &take)| take)
            .flat_map(|(text, _)| contract::parse_rules(text).unwrap())
            .collect();
        let fact =
            (0usize..2, vec(0..domain, 2), costs.clone()).prop_map(move |(kind, xy, cost)| {
                let (relation, tuple) = if kind == 0 {
                    ("e", xy.clone())
                } else {
                    ("p", xy[..1].to_vec())
                };
                Fact {
                    relation: relation.to_owned(),
                    tuple,
                    cost,
                }
            });
        vec(fact, 1..=8).prop_map(move |facts| base(domain, relations(), facts, rules.clone()))
    })
}

/// `dist(y) :- dist(x), edge(x,y).` on a unit-cost path `0 -> 1 -> ... -> length`
/// inside a domain of `domain` vertices, with `dist(0)` the only base fact.
fn chain(domain: u32, length: u32) -> Program {
    let mut facts = vec![Fact {
        relation: "dist".to_owned(),
        tuple: vec![0],
        cost: 0,
    }];
    for x in 0..length {
        facts.push(Fact {
            relation: "edge".to_owned(),
            tuple: vec![x, x + 1],
            cost: 1,
        });
    }
    base(
        domain,
        vec![
            Relation {
                name: "edge".to_owned(),
                arity: 2,
                input: true,
            },
            Relation {
                name: "dist".to_owned(),
                arity: 1,
                input: false,
            },
        ],
        facts,
        contract::parse_rules("dist(y) :- dist(x), edge(x,y).").unwrap(),
    )
}

/// Independent naive Kleene iteration in `u128` with an explicit clamp at the
/// absent sentinel, so that saturation is modelled rather than inherited from
/// the implementation's own `saturating_add`. Returns the valuation and the
/// number of rounds in which some coordinate changed.
fn naive_clamped(program: &Program) -> (Vec<u32>, u32) {
    let grounded = contract::ground(program).unwrap();
    let sentinel = u128::from(u32::MAX);
    let mut values: Vec<u128> = grounded.inputs().iter().map(|&v| u128::from(v)).collect();
    let mut changing = 0;
    loop {
        let mut next = values.clone();
        for rule in grounded.products() {
            let candidate =
                (values[rule.left as usize] + values[rule.right as usize]).min(sentinel);
            let output = &mut next[rule.output as usize];
            *output = (*output).min(candidate);
        }
        if next == values {
            return (values.into_iter().map(|v| v as u32).collect(), changing);
        }
        changing += 1;
        values = next;
    }
}

fn limits(max_rounds: u32) -> Limits {
    Limits {
        max_variables: contract::MAX_SCALARS as u32,
        max_rules: contract::MAX_PRODUCTS as u32,
        max_rounds,
    }
}

/// Replay the grounded equations of `program` against `claim` with an explicit
/// round budget, over the min-plus carrier.
fn replay(program: &Program, claim: &[u32], max_rounds: u32) -> Result<u32, ReplayError> {
    let grounded = contract::ground(program).unwrap();
    let inputs: Vec<BoundedMinPlus> = grounded
        .inputs()
        .iter()
        .copied()
        .map(BoundedMinPlus)
        .collect();
    let claim: Vec<BoundedMinPlus> = claim.iter().copied().map(BoundedMinPlus).collect();
    composition_graph::verify(&inputs, grounded.products(), &claim, limits(max_rounds))
        .map(|graph| graph.rounds())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// A declared symmetry is admitted exactly when it is an automorphism of
    /// the grounded system, and the least solution is then invariant under it.
    /// Both certificate kinds verify; breaking one orbit is refused as
    /// `Invariance`, before any replay.
    #[test]
    fn declared_symmetry_permutes_the_certified_values(
        (program, permutation) in admitted_symmetric(),
        which in any::<prop::sample::Index>(),
    ) {
        let (plan, certificate) = certified(&program);
        for (i, &image) in permutation.iter().enumerate() {
            prop_assert_eq!(certificate.values[i], certificate.values[image as usize]);
        }
        prop_assert_eq!(plan.verify(&certificate), Ok(()));
        let mut workspace = plan.workspace();
        plan.evaluate_into(&mut workspace).unwrap();
        let support = plan.support_certificate(&workspace).unwrap();
        prop_assert_eq!(plan.verify_support(&support), Ok(()));

        let moved: Vec<usize> = permutation
            .iter()
            .enumerate()
            .filter(|&(i, &image)| image as usize != i)
            .map(|(i, _)| i)
            .collect();
        prop_assume!(!moved.is_empty());
        let slot = moved[which.index(moved.len())];
        let mut forged = certificate.clone();
        forged.values[slot] = forged.values[slot].wrapping_add(1);
        prop_assert_eq!(plan.verify(&forged), Err(Error::Invariance));
        let mut forged_support = support.clone();
        forged_support.values[slot] = forged_support.values[slot].wrapping_add(1);
        prop_assert_eq!(plan.verify_support(&forged_support), Err(Error::Invariance));
    }

    /// The round bound is sharp on chains and the producer and the independent
    /// checker agree on it. A path of `length` unit edges converges in
    /// `length + 1` producer sweeps, the replay accepts exactly that budget and
    /// refuses one less, and the replay's own scan count equals it. The
    /// grounding's admitted bound `min(N, M + 1)` covers every chain in the
    /// domain.
    #[test]
    fn round_bound_is_sharp_and_the_two_evaluators_agree(
        domain in 2u32..=8,
        which in any::<prop::sample::Index>(),
    ) {
        let length = which.index(domain as usize - 1) as u32 + 1;
        let program = chain(domain, length);
        let (plan, certificate) = certified(&program);
        prop_assert_eq!(certificate.rounds, length + 1);
        let (expected, changing) = naive_clamped(&program);
        prop_assert_eq!(&certificate.values, &expected);
        prop_assert_eq!(certificate.rounds, changing + 1);
        prop_assert_eq!(
            replay(&program, &certificate.values, length + 1),
            Ok(length + 1)
        );
        prop_assert_eq!(
            replay(&program, &certificate.values, length),
            Err(ReplayError::Budget)
        );
        prop_assert!(certificate.rounds <= plan.round_bound());
        prop_assert_eq!(plan.round_bound(), (domain * domain + domain + 1).min(domain + 1));
        prop_assert_eq!(
            verify_grounded(&program, &certificate).unwrap().rounds(),
            length + 1
        );
    }

    /// `rounds` is a claimed from-zero bound, not a measurement: verification
    /// succeeds for exactly the claims between the true convergence round and
    /// the grounding's admitted `min(N, M + 1)`, and nothing above that is
    /// admitted at all. The measured replay count is the same for every
    /// accepted claim.
    #[test]
    fn the_rounds_field_is_an_admitted_budget(
        program in general_program(0u32..=1_000),
        claimed in 0u32..=24,
    ) {
        let (plan, certificate) = certified(&program);
        let (_, changing) = naive_clamped(&program);
        let productive = changing + 1;
        prop_assert_eq!(certificate.rounds, productive);
        let mut forged = certificate.clone();
        forged.rounds = claimed;
        let outcome = verify_grounded(&program, &forged);
        if claimed > plan.round_bound() {
            prop_assert_eq!(outcome.err(), Some(Error::Budget));
        } else if claimed >= productive {
            prop_assert_eq!(outcome.unwrap().rounds(), productive);
        } else {
            prop_assert!(matches!(outcome, Err(Error::Replay(_))));
        }
    }

    /// A certificate is bound to the source that produced it. Perturbing one
    /// fact cost leaves the scalar count alone and changes the identity, and
    /// neither program then accepts the other's certificate; a JSON round trip
    /// of a certificate still verifies against its own source.
    #[test]
    fn certificates_do_not_transplant_between_sources(
        program in general_program(0u32..=1_000),
        which in any::<prop::sample::Index>(),
        delta in 1u32..=7,
    ) {
        let (left, left_certificate) = certified(&program);
        let mut other = program.clone();
        let index = which.index(other.facts.len());
        other.facts[index].cost += delta;
        let (right, right_certificate) = certified(&other);
        prop_assert_eq!(left_certificate.scalar_count, right_certificate.scalar_count);
        prop_assume!(left.source_id() != right.source_id());
        prop_assert_eq!(left.verify(&right_certificate), Err(Error::Binding));
        prop_assert_eq!(right.verify(&left_certificate), Err(Error::Binding));
        let bytes = serde_json::to_vec(&left_certificate).unwrap();
        let decoded = contract::decode_certificate(&bytes).unwrap();
        prop_assert_eq!(&decoded, &left_certificate);
        prop_assert_eq!(left.verify(&decoded), Ok(()));
    }

    /// At the saturating boundary the sparse producer, an exact `u128` oracle
    /// with an explicit clamp, and the independent replay all agree. Once a
    /// coordinate reaches the sentinel no improvement elsewhere moves it: that
    /// is the declared `exact_carrier: false` precondition, stated as a
    /// property rather than as prose.
    #[test]
    fn the_saturating_carrier_boundary_is_consistent(
        program in general_program(u32::MAX / 2..=u32::MAX),
        which in any::<prop::sample::Index>(),
    ) {
        let (plan, certificate) = certified(&program);
        let (expected, _) = naive_clamped(&program);
        prop_assert_eq!(&certificate.values, &expected);
        prop_assert_eq!(plan.verify(&certificate), Ok(()));
        // At this cost band every derived coordinate saturates, so the sentinel
        // is reached by addition rather than only by absence.
        prop_assume!(certificate.values.contains(&u32::MAX));
        let slot = which.index(program.facts.len());
        let improved = plan
            .with_fact(&program.facts[slot].relation, &program.facts[slot].tuple, 0)
            .unwrap();
        let after = improved.certificate(&mut improved.workspace()).unwrap();
        let (oracle, _) = naive_clamped(improved.source());
        prop_assert_eq!(&after.values, &oracle);
        prop_assert_eq!(improved.verify(&after), Ok(()));
        for (before, now) in certificate.values.iter().zip(&after.values) {
            // Improving one fact can only lower coordinates. Where the value
            // stays at the sentinel it is indistinguishable from absent, which
            // is exactly what `exact_carrier: false` declares.
            prop_assert!(now <= before);
        }
    }

    /// `with_fact` rebinds the grounding instead of rebuilding it, and the
    /// streamed source identity is byte-identical to the one a full
    /// re-grounding computes, for every program and every update sequence.
    #[test]
    fn streamed_identity_matches_full_grounding(
        program in general_program(0u32..=1_000),
        updates in vec((any::<prop::sample::Index>(), 0u32..=1_000, any::<bool>()), 1..=6),
    ) {
        let mut plan = WeightedRulePlan::new(program.clone()).unwrap();
        prop_assert_eq!(
            plan.source_id(),
            contract::ground(&program).unwrap().source_id()
        );
        // Targets come from the original program: an update can remove a fact,
        // leaving the live source with fewer of them.
        let targets: Vec<(String, Vec<u32>)> = program
            .facts
            .iter()
            .map(|f| (f.relation.clone(), f.tuple.clone()))
            .collect();
        for (which, cost, remove) in updates {
            let (relation, tuple) = &targets[which.index(targets.len())];
            let value = if remove { u32::MAX } else { cost };
            plan = plan.with_fact(relation, tuple, value).unwrap();
            let fresh = contract::ground(plan.source()).unwrap();
            prop_assert_eq!(plan.source_id(), fresh.source_id());
            prop_assert_eq!(plan.round_bound(), fresh.round_bound());
            for (slot, &input) in fresh.inputs().iter().enumerate() {
                prop_assert_eq!(plan.input(slot as u32), Some(input));
            }
            let certificate = plan.certificate(&mut plan.workspace()).unwrap();
            let (expected, _) = naive_clamped(plan.source());
            prop_assert_eq!(&certificate.values, &expected);
            prop_assert_eq!(plan.verify(&certificate), Ok(()));
        }
    }
}
