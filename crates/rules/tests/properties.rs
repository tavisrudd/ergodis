//! Generated-program properties for finite min-plus rule compilation.
//!
//! Every property compares the sparse semi-naive evaluator against an
//! independent naive Kleene iteration over the same grounded equations, and
//! against the verifier's own replay. Costs stay far below the saturating
//! sentinel, which is a declared precondition of the contract.

use ergodis_contract::composition_graph::{Error as ReplayError, Limits};
use ergodis_contract::rule_contract::{
    self as contract, Atom, Carrier, Fact, Program, Relation, Rule, Term, SCHEMA,
};
use ergodis_contract::weight::Boolean;
use ergodis_rules::WeightedRulePlan;
use ergodis_verify::composition_graph;
use ergodis_verify::grounded::{verify as verify_grounded, Verified};
use proptest::collection::vec;
use proptest::prelude::*;
use std::collections::BTreeSet;

use crate::allocation_counter;
use allocation_counter::counted;

const NAMES: [&str; 3] = ["r0", "r1", "r2"];
const VARIABLES: [&str; 3] = ["x", "y", "z"];
const MAX_COST: u32 = 1_000;

#[derive(Clone, Debug)]
struct Shape {
    domain: u32,
    relations: Vec<Relation>,
}

fn shape() -> impl Strategy<Value = Shape> {
    (1u32..=4, vec((0u8..=2, any::<bool>()), 1..=3)).prop_map(|(domain, declared)| Shape {
        domain,
        relations: declared
            .into_iter()
            .enumerate()
            .map(|(i, (arity, input))| Relation {
                name: NAMES[i].to_owned(),
                arity,
                input,
            })
            .collect(),
    })
}

fn tuple(domain: u32, arity: u8) -> impl Strategy<Value = Vec<u32>> {
    vec(0..domain, usize::from(arity))
}

fn fact(shape: Shape) -> impl Strategy<Value = Fact> {
    let domain = shape.domain;
    (0..shape.relations.len(), 0..=MAX_COST).prop_flat_map(move |(index, cost)| {
        let relation = shape.relations[index].clone();
        tuple(domain, relation.arity).prop_map(move |tuple| Fact {
            relation: relation.name.clone(),
            tuple,
            cost,
        })
    })
}

fn term(domain: u32) -> impl Strategy<Value = Term> {
    prop_oneof![
        3 => (0usize..3).prop_map(|i| Term::Variable(VARIABLES[i].to_owned())),
        1 => (0..domain).prop_map(Term::Constant),
    ]
}

fn body_atom(shape: Shape) -> impl Strategy<Value = Atom> {
    let domain = shape.domain;
    (0..shape.relations.len()).prop_flat_map(move |index| {
        let relation = shape.relations[index].clone();
        vec(term(domain), usize::from(relation.arity)).prop_map(move |terms| Atom {
            relation: relation.name.clone(),
            terms,
        })
    })
}

/// Head terms are drawn from the body's variables, so every generated rule is
/// range restricted; the remaining admission checks decide the rest.
fn rule(shape: Shape) -> impl Strategy<Value = Rule> {
    let outputs: Vec<Relation> = shape
        .relations
        .iter()
        .filter(|r| !r.input)
        .cloned()
        .collect();
    let domain = shape.domain;
    (vec(body_atom(shape), 1..=2), 0..outputs.len().max(1)).prop_flat_map(move |(body, index)| {
        let head = outputs[index % outputs.len().max(1)].clone();
        let variables: Vec<String> = body
            .iter()
            .flat_map(|atom| atom.terms.iter())
            .filter_map(|term| match term {
                Term::Variable(v) => Some(v.clone()),
                Term::Constant(_) => None,
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let head_term = if variables.is_empty() {
            (0..domain).prop_map(Term::Constant).boxed()
        } else {
            prop_oneof![
                3 => (0..variables.len()).prop_map(move |i| Term::Variable(variables[i].clone())),
                1 => (0..domain).prop_map(Term::Constant),
            ]
            .boxed()
        };
        vec(head_term, usize::from(head.arity)).prop_map(move |terms| Rule {
            head: Atom {
                relation: head.name.clone(),
                terms,
            },
            body: body.clone(),
        })
    })
}

pub(crate) fn program() -> impl Strategy<Value = Program> {
    shape().prop_flat_map(|shape| {
        let has_output = shape.relations.iter().any(|r| !r.input);
        let rules = if has_output {
            vec(rule(shape.clone()), 0..=4).boxed()
        } else {
            Just(Vec::new()).boxed()
        };
        (vec(fact(shape.clone()), 0..=6), rules).prop_map(move |(facts, rules)| Program {
            schema: SCHEMA.to_owned(),
            semiring: "bounded-min-plus-u32".to_owned(),
            stability: 0,
            domain: shape.domain,
            relations: shape.relations.clone(),
            facts,
            rules,
            symmetries: Vec::new(),
        })
    })
}

fn admitted() -> impl Strategy<Value = Program> {
    program().prop_filter("admitted by grounding", |p| contract::ground(p).is_ok())
}

/// The same generated shapes over the Boolean carrier: every fact is present
/// (`1`) or, occasionally, an explicit absent fact (`0`).
pub(crate) fn boolean_program() -> impl Strategy<Value = Program> {
    program().prop_flat_map(|program| {
        let count = program.facts.len();
        vec(prop_oneof![7 => Just(1u32), 1 => Just(0u32)], count).prop_map(move |values| {
            let mut boolean = program.clone();
            boolean.semiring = Carrier::Boolean.declaration().to_owned();
            for (fact, value) in boolean.facts.iter_mut().zip(values) {
                fact.cost = value;
            }
            boolean
        })
    })
}

fn admitted_boolean() -> impl Strategy<Value = Program> {
    boolean_program().prop_filter("admitted by grounding", |p| contract::ground(p).is_ok())
}

/// Independent naive Boolean Kleene iteration over the grounded equations.
fn naive_boolean(program: &Program) -> (Vec<u32>, u32) {
    let grounded = contract::ground(program).unwrap();
    let mut values: Vec<bool> = grounded.inputs().iter().map(|&v| v == 1).collect();
    let mut changing_rounds = 0;
    loop {
        let mut next = values.clone();
        for rule in grounded.products() {
            next[rule.output as usize] |= values[rule.left as usize] && values[rule.right as usize];
        }
        if next == values {
            return (values.into_iter().map(u32::from).collect(), changing_rounds);
        }
        changing_rounds += 1;
        values = next;
    }
}

/// Independent oracle: naive synchronous Kleene iteration over the grounded
/// equations until no coordinate changes. Returns the valuation and the number
/// of rounds in which some value changed.
fn naive(program: &Program) -> (Vec<u32>, u32) {
    let grounded = contract::ground(program).unwrap();
    let mut values = grounded.inputs().to_vec();
    let mut changing_rounds = 0;
    loop {
        let mut next = values.clone();
        for rule in grounded.products() {
            let candidate = values[rule.left as usize].saturating_add(values[rule.right as usize]);
            let output = &mut next[rule.output as usize];
            *output = (*output).min(candidate);
        }
        if next == values {
            return (values, changing_rounds);
        }
        changing_rounds += 1;
        values = next;
    }
}

fn distinct_outputs(program: &Program) -> usize {
    contract::ground(program)
        .unwrap()
        .products()
        .iter()
        .map(|r| r.output)
        .collect::<BTreeSet<_>>()
        .len()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Sparse evaluation agrees with naive Kleene iteration, the fresh
    /// certificate verifies, and the evaluation loop allocates nothing.
    #[test]
    fn evaluation_matches_naive_fixpoint(program in admitted()) {
        let plan = WeightedRulePlan::new(program.clone()).unwrap();
        let mut workspace = plan.workspace();
        let (evaluation, allocations) = counted(|| plan.evaluate_into(&mut workspace).unwrap());
        prop_assert_eq!(allocations, 0);
        let (expected, _) = naive(&program);
        prop_assert_eq!(workspace.values(), expected.as_slice());
        let certificate = plan.current_certificate(&workspace).unwrap();
        prop_assert_eq!(certificate.rounds, evaluation.rounds);
        prop_assert_eq!(&certificate.values, &expected);
        prop_assert_eq!(plan.verify(&certificate), Ok(()));
    }

    /// The round count includes the final fixedness scan, so it is one more
    /// than the number of changing rounds and never exceeds the scalar count
    /// or the distinct-rule-output bound `M + 1` proved in the Lean contract.
    #[test]
    fn rounds_respect_scalar_and_output_bounds(program in admitted()) {
        let plan = WeightedRulePlan::new(program.clone()).unwrap();
        let mut workspace = plan.workspace();
        let evaluation = plan.evaluate_into(&mut workspace).unwrap();
        let (_, changing) = naive(&program);
        let scalars = plan.source().relations.iter()
            .map(|r| program.domain.pow(u32::from(r.arity)))
            .sum::<u32>() + 1;
        let outputs = distinct_outputs(&program) as u32;
        prop_assert_eq!(evaluation.rounds, changing + 1);
        prop_assert!(evaluation.rounds <= scalars);
        prop_assert!(evaluation.rounds <= outputs + 1);
    }

    /// Any single-coordinate perturbation of a valid certificate is rejected,
    /// in either direction, because verification replays from the source.
    #[test]
    fn perturbed_certificates_are_rejected(
        program in admitted(),
        index in any::<prop::sample::Index>(),
        delta in 1u32..=3,
        upward in any::<bool>(),
    ) {
        let plan = WeightedRulePlan::new(program).unwrap();
        let mut workspace = plan.workspace();
        let certificate = plan.certificate(&mut workspace).unwrap();
        let slot = index.index(certificate.values.len());
        let mut forged = certificate.clone();
        let value = forged.values[slot];
        forged.values[slot] = if upward {
            value.saturating_add(delta)
        } else {
            value.saturating_sub(delta)
        };
        prop_assume!(forged.values[slot] != value);
        prop_assert!(plan.verify(&forged).is_err());
    }

    /// Incremental update after replacing, improving, worsening or removing
    /// one fact yields exactly the fresh least solution, the rebound
    /// certificate verifies against the updated source, and no allocation
    /// occurs in either propagation.
    #[test]
    fn incremental_update_matches_fresh_evaluation(
        program in admitted(),
        which in any::<prop::sample::Index>(),
        seed in any::<u64>(),
        value in prop_oneof![4 => (0..=MAX_COST).prop_map(Some), 1 => Just(None)],
    ) {
        let plan = WeightedRulePlan::new(program.clone()).unwrap();
        let relation = &program.relations[which.index(program.relations.len())];
        let tuple: Vec<u32> = (0..relation.arity)
            .map(|i| ((seed >> (8 * i)) % u64::from(program.domain)) as u32)
            .collect();
        let updated = plan
            .with_fact(&relation.name, &tuple, value.unwrap_or(u32::MAX))
            .unwrap();
        let mut workspace = plan.workspace();
        plan.evaluate_into(&mut workspace).unwrap();
        let (evaluation, allocations) =
            counted(|| plan.update_into(&updated, &mut workspace).unwrap());
        prop_assert_eq!(allocations, 0);
        let (expected, _) = naive(updated.source());
        prop_assert_eq!(workspace.values(), expected.as_slice());
        let scalars = expected.len() as u32;
        prop_assert!(evaluation.rounds <= scalars);
        let certificate = updated.current_certificate(&workspace).unwrap();
        prop_assert_eq!(updated.verify(&certificate), Ok(()));
        if updated.source_id() != plan.source_id() {
            prop_assert_eq!(plan.current_certificate(&workspace), Err(contract::Error::Binding));
        }
    }

    /// Relabelling the finite domain by a permutation permutes the least
    /// solution coordinatewise: grounding layout and `fact_slot` agree.
    #[test]
    fn domain_relabelling_permutes_the_solution(
        program in admitted(),
        seed in any::<u64>(),
    ) {
        let domain = program.domain as usize;
        let mut permutation: Vec<u32> = (0..program.domain).collect();
        let mut state = seed | 1;
        for i in (1..domain).rev() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            permutation.swap(i, (state % (i as u64 + 1)) as usize);
        }
        let relabel = |term: &Term| match term {
            Term::Constant(c) => Term::Constant(permutation[*c as usize]),
            other => other.clone(),
        };
        let mut relabelled = program.clone();
        for fact in &mut relabelled.facts {
            for value in &mut fact.tuple {
                *value = permutation[*value as usize];
            }
        }
        for rule in &mut relabelled.rules {
            rule.head.terms = rule.head.terms.iter().map(relabel).collect();
            for atom in &mut rule.body {
                atom.terms = atom.terms.iter().map(relabel).collect();
            }
        }
        let original = WeightedRulePlan::new(program.clone()).unwrap();
        let permuted = WeightedRulePlan::new(relabelled).unwrap();
        let mut a = original.workspace();
        let mut b = permuted.workspace();
        original.evaluate_into(&mut a).unwrap();
        permuted.evaluate_into(&mut b).unwrap();
        for relation in &program.relations {
            let arity = usize::from(relation.arity);
            for code in 0..domain.pow(arity as u32) {
                let mut tuple = vec![0u32; arity];
                let mut rest = code;
                for slot in tuple.iter_mut().rev() {
                    *slot = (rest % domain) as u32;
                    rest /= domain;
                }
                let image: Vec<u32> = tuple.iter().map(|&v| permutation[v as usize]).collect();
                let from = original.fact_slot(&relation.name, &tuple).unwrap();
                let to = permuted.fact_slot(&relation.name, &image).unwrap();
                prop_assert_eq!(a.values()[from as usize], b.values()[to as usize]);
            }
        }
    }

    /// Over the Boolean carrier the producer agrees with naive Boolean
    /// iteration, the generic replay over the Boolean weight accepts the
    /// certificate at its own round count and rejects it one round earlier,
    /// the support certificate checks, and the min-plus lift of the same
    /// source decodes to the same valuation with the same round count.
    #[test]
    fn boolean_carrier_matches_naive_replay_and_min_plus_lift(program in admitted_boolean()) {
        let plan = WeightedRulePlan::new(program.clone()).unwrap();
        prop_assert_eq!(plan.carrier(), Carrier::Boolean);
        let mut workspace = plan.workspace();
        let (evaluation, allocations) = counted(|| plan.evaluate_into(&mut workspace).unwrap());
        prop_assert_eq!(allocations, 0);
        let (expected, changing) = naive_boolean(&program);
        let certificate = plan.current_certificate(&workspace).unwrap();
        prop_assert_eq!(&certificate.values, &expected);
        prop_assert_eq!(evaluation.rounds, changing + 1);
        prop_assert!(evaluation.rounds <= expected.len() as u32);
        prop_assert!(evaluation.rounds <= distinct_outputs(&program) as u32 + 1);
        prop_assert!(matches!(
            verify_grounded(&program, &certificate),
            Ok(Verified::Boolean(_))
        ));
        let grounded = contract::ground(&program).unwrap();
        let inputs: Vec<Boolean> = grounded.inputs().iter().map(|&v| Boolean(v == 1)).collect();
        let claim: Vec<Boolean> = expected.iter().map(|&v| Boolean(v == 1)).collect();
        let limits = |max_rounds| Limits {
            max_variables: contract::MAX_SCALARS as u32,
            max_rules: contract::MAX_PRODUCTS as u32,
            max_rounds,
        };
        prop_assert!(composition_graph::verify(&inputs, grounded.products(), &claim,
            limits(certificate.rounds)).is_ok());
        if certificate.rounds > 0 {
            prop_assert_eq!(
                composition_graph::verify(&inputs, grounded.products(), &claim,
                    limits(certificate.rounds - 1)).err(),
                Some(ReplayError::Budget)
            );
        }
        let support = plan.support_certificate(&workspace).unwrap();
        prop_assert_eq!(plan.verify_support(&support), Ok(()));
        let mut lifted = program.clone();
        lifted.semiring = Carrier::BoundedMinPlus.declaration().to_owned();
        lifted.facts.retain(|f| f.cost == 1);
        for fact in &mut lifted.facts {
            fact.cost = 0;
        }
        let lifted_plan = WeightedRulePlan::new(lifted).unwrap();
        let mut lifted_workspace = lifted_plan.workspace();
        let lifted_evaluation = lifted_plan.evaluate_into(&mut lifted_workspace).unwrap();
        prop_assert_eq!(lifted_evaluation.rounds, evaluation.rounds);
        let decoded: Vec<u32> = lifted_workspace.values().iter()
            .map(|&v| u32::from(v != u32::MAX)).collect();
        prop_assert_eq!(&decoded, &expected);
    }

    /// Any single Boolean value flip of a valid certificate is rejected.
    #[test]
    fn perturbed_boolean_certificates_are_rejected(
        program in admitted_boolean(),
        index in any::<prop::sample::Index>(),
    ) {
        let plan = WeightedRulePlan::new(program).unwrap();
        let mut workspace = plan.workspace();
        let certificate = plan.certificate(&mut workspace).unwrap();
        let slot = index.index(certificate.values.len());
        let mut forged = certificate.clone();
        forged.values[slot] ^= 1;
        prop_assert!(plan.verify(&forged).is_err());
    }

    /// Rendering rules in the adapter grammar and parsing them back is the
    /// identity on admitted rule lists.
    #[test]
    fn rule_grammar_round_trips(program in admitted()) {
        fn render(atom: &Atom) -> String {
            let terms: Vec<String> = atom.terms.iter().map(|t| match t {
                Term::Variable(v) => v.clone(),
                Term::Constant(c) => c.to_string(),
            }).collect();
            format!("{}({})", atom.relation, terms.join(", "))
        }
        let text: String = program.rules.iter().map(|rule| {
            let body: Vec<String> = rule.body.iter().map(render).collect();
            format!("{} :- {}.\n", render(&rule.head), body.join(", "))
        }).collect();
        prop_assert_eq!(contract::parse_rules(&text).unwrap(), program.rules);
    }
}
