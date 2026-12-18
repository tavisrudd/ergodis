//! A least cost of `u32::MAX` or more is refused, naming the fact, by the
//! producer and by both checkers. Costs just below the limit are answered.

use crate::allocation_counter::counted;
use ergodis_contract::rule_contract::{
    self as contract, Certificate, Error, Fact, Program, Relation, SCHEMA,
};
use ergodis_contract::support::SupportCertificate;
use ergodis_rules::certify::certify_json;
use ergodis_rules::WeightedRulePlan;
use ergodis_verify::grounded;
use proptest::collection::vec;
use proptest::prelude::*;

const MAX: u32 = u32::MAX;
const HALF: u32 = 1 << 31;
const PATH: &str = "dist(y) :- dist(x), edge(x,y).";

fn relation(name: &str, arity: u8, input: bool) -> Relation {
    Relation {
        name: name.to_owned(),
        arity,
        input,
    }
}

fn fact(relation: &str, tuple: &[u32], cost: u32) -> Fact {
    Fact {
        relation: relation.to_owned(),
        tuple: tuple.to_vec(),
        cost,
    }
}

/// Four vertices with the relations `edge`, `dist` and `pair`.
fn program(facts: Vec<Fact>, rules: &str) -> Program {
    Program {
        schema: SCHEMA.to_owned(),
        semiring: "bounded-min-plus-u32".to_owned(),
        stability: 0,
        domain: 4,
        relations: vec![
            relation("edge", 2, true),
            relation("dist", 1, false),
            relation("pair", 2, false),
        ],
        facts,
        rules: contract::parse_rules(rules).unwrap(),
        symmetries: Vec::new(),
    }
}

/// Shortest paths from vertex 0.
fn paths(edges: &[(u32, u32, u32)]) -> Program {
    let mut facts = vec![fact("dist", &[0], 0)];
    facts.extend(
        edges
            .iter()
            .map(|&(x, y, cost)| fact("edge", &[x, y], cost)),
    );
    program(facts, PATH)
}

/// The exact least cost of every slot, or `None` for a fact with no derivation.
/// No addition here saturates: an overflow of `u128` would stop the test.
fn exact(program: &Program) -> Vec<Option<u128>> {
    let grounded = contract::ground(program).unwrap();
    let mut values: Vec<Option<u128>> = grounded
        .inputs()
        .iter()
        .map(|&v| (v != MAX).then_some(u128::from(v)))
        .collect();
    loop {
        let mut next = values.clone();
        for rule in grounded.products() {
            if let (Some(left), Some(right)) =
                (values[rule.left as usize], values[rule.right as usize])
            {
                let sum = left.checked_add(right).unwrap();
                let output = &mut next[rule.output as usize];
                *output = Some(output.map_or(sum, |held| held.min(sum)));
            }
        }
        if next == values {
            return values;
        }
        values = next;
    }
}

/// Certificates that make the claim an unguarded evaluator would make: the
/// exact costs clamped at `u32::MAX`.
fn clamped(program: &Program) -> (Certificate, SupportCertificate) {
    let grounded = contract::ground(program).unwrap();
    let carrier = grounded.carrier();
    let values: Vec<u32> = exact(program)
        .into_iter()
        .map(|v| v.map_or(MAX, |v| v.min(u128::from(MAX)) as u32))
        .collect();
    let inputs = contract::decode_values::<ergodis_contract::weight::BoundedMinPlus>;
    let (ranks, witnesses) = ergodis_contract::support::derive(
        &inputs(grounded.inputs()).unwrap(),
        grounded.products(),
        &inputs(&values).unwrap(),
    )
    .unwrap();
    let scalar_count = values.len() as u32;
    (
        Certificate {
            schema: carrier.certificate_schema().to_owned(),
            source_id: grounded.source_id(),
            scalar_count,
            rounds: grounded.round_bound(),
            values: values.clone(),
        },
        SupportCertificate {
            schema: carrier.support_schema().to_owned(),
            source_id: grounded.source_id(),
            scalar_count,
            values,
            ranks,
            witnesses,
        },
    )
}

/// The producer and both checkers give the exact answer, or all refuse with
/// the same fact, whose exact cost is at or above the limit. Returns the fact.
fn agrees(program: &Program) -> Option<(String, Vec<u32>)> {
    let plan = WeightedRulePlan::new(program.clone()).unwrap();
    let mut workspace = plan.workspace();
    let outcome = plan.evaluate_into(&mut workspace);
    let exact = exact(program);
    let (replayed, supported) = clamped(program);
    if exact.iter().flatten().all(|&v| v < u128::from(MAX)) {
        outcome.unwrap();
        assert_eq!(workspace.values(), replayed.values);
        plan.verify(&plan.current_certificate(&workspace).unwrap())
            .unwrap();
        plan.verify_support(&plan.support_certificate(&workspace).unwrap())
            .unwrap();
        grounded::verify(program, &replayed).unwrap();
        grounded::verify_support(program, &supported).unwrap();
        return None;
    }
    let error = outcome.unwrap_err();
    assert_eq!(plan.current_certificate(&workspace), Err(Error::Binding));
    assert_eq!(grounded::verify(program, &replayed).unwrap_err(), error);
    assert_eq!(
        grounded::verify_support(program, &supported),
        Err(error.clone())
    );
    let Error::CostLimit { relation, tuple } = error else {
        panic!("{error:?}");
    };
    let slot = plan.fact_slot(&relation, &tuple).unwrap();
    assert!(exact[slot as usize].unwrap() >= u128::from(MAX));
    Some((relation, tuple))
}

#[track_caller]
fn refused(program: &Program, relation: &str, tuple: &[u32]) {
    assert_eq!(agrees(program), Some((relation.to_owned(), tuple.to_vec())));
}

#[test]
fn a_recursive_cost_is_refused_from_the_limit_on() {
    for last in [HALF - 3, HALF - 2] {
        let source = paths(&[(0, 1, HALF), (1, 2, last)]);
        assert_eq!(agrees(&source), None);
        assert_eq!(
            exact(&source)[18],
            Some(u128::from(HALF) + u128::from(last))
        );
    }
    for last in [HALF - 1, HALF, MAX - 1] {
        refused(&paths(&[(0, 1, HALF), (1, 2, last)]), "dist", &[2]);
    }
}

#[test]
fn unary_and_binary_rules_are_refused_from_the_limit_on() {
    // A copied cost is below the limit whenever the fact it copies is.
    let copy = |cost| program(vec![fact("edge", &[1, 2], cost)], "pair(x,y) :- edge(x,y).");
    assert_eq!(agrees(&copy(MAX - 1)), None);
    assert_eq!(agrees(&copy(MAX)), None);

    let join = |left, right| {
        program(
            vec![fact("edge", &[3, 1], left), fact("edge", &[1, 2], right)],
            "pair(x,z) :- edge(x,y), edge(y,z).",
        )
    };
    assert_eq!(agrees(&join(MAX - 2, 1)), None);
    assert_eq!(agrees(&join(MAX - 1, 0)), None);
    refused(&join(MAX - 2, 2), "pair", &[3, 2]);
    refused(&join(MAX - 1, 1), "pair", &[3, 2]);

    // One rule may use the same fact twice.
    let square = |cost| {
        program(
            vec![fact("edge", &[1, 1], cost)],
            "pair(x,x) :- edge(x,x), edge(x,x).",
        )
    };
    assert_eq!(agrees(&square(HALF - 1)), None);
    refused(&square(HALF), "pair", &[1, 1]);
}

#[test]
fn a_fact_behind_a_hidden_one_is_covered_by_it() {
    // dist(3) is derivable only through dist(2), whose own cost is too large.
    refused(
        &paths(&[(0, 1, HALF), (1, 2, HALF), (2, 3, 0)]),
        "dist",
        &[2],
    );
    // Small steps after a large one cross the limit in a later round.
    refused(
        &paths(&[(0, 1, MAX - 2), (1, 2, 1), (2, 3, 1)]),
        "dist",
        &[3],
    );
}

#[test]
fn a_cheaper_derivation_makes_an_overflowing_one_irrelevant() {
    let source = paths(&[(0, 1, HALF), (1, 2, HALF), (0, 3, 1), (3, 2, MAX - 2)]);
    assert_eq!(agrees(&source), None);
    // A cycle above the limit changes nothing either.
    assert_eq!(agrees(&paths(&[(0, 1, HALF), (1, 1, HALF)])), None);
}

#[test]
fn an_infinite_input_cost_still_means_an_absent_fact() {
    let source = paths(&[(0, 1, HALF), (1, 2, MAX)]);
    assert_eq!(agrees(&source), None);
    assert_eq!(exact(&source)[18], None);
}

#[test]
fn an_update_into_the_limit_is_refused_and_one_out_of_it_is_answered() {
    let low = WeightedRulePlan::new(paths(&[(0, 1, HALF), (2, 3, HALF)])).unwrap();
    let mut workspace = low.workspace();
    low.evaluate_into(&mut workspace).unwrap();
    // The new edge makes dist(2) affordable and dist(3) too expensive.
    let joined = low.with_fact("edge", &[1, 2], 0).unwrap();
    let mut refused = workspace.clone();
    let error = low.update_into(&joined, &mut refused).unwrap_err();
    assert_eq!(
        error,
        Error::CostLimit {
            relation: "dist".to_owned(),
            tuple: vec![3],
        }
    );
    assert_eq!(
        error.to_string(),
        "the cost of dist(3) is above 4294967294, the largest cost allowed"
    );
    assert_eq!(joined.current_certificate(&refused), Err(Error::Binding));
    // A worsening restarts, and meets the same check.
    let cheap = joined.with_fact("edge", &[2, 3], HALF - 2).unwrap();
    cheap.evaluate_into(&mut refused).unwrap();
    assert_eq!(refused.values()[19], MAX - 1);
    assert_eq!(cheap.update_into(&joined, &mut refused), Err(error));
}

#[test]
fn an_answer_with_costs_near_the_limit_allocates_nothing() {
    let plan = WeightedRulePlan::new(paths(&[(0, 1, HALF), (1, 2, HALF - 2)])).unwrap();
    let cheaper = plan.with_fact("edge", &[0, 1], HALF - 1).unwrap();
    let mut workspace = plan.workspace();
    for _ in 0..3 {
        let ((), allocations) = counted(|| {
            plan.evaluate_into(&mut workspace).unwrap();
            plan.update_into(&cheaper, &mut workspace).unwrap();
        });
        assert_eq!(allocations, 0);
        assert_eq!(workspace.values()[18], MAX - 2);
    }
}

#[test]
fn a_document_over_the_limit_names_the_failed_step_and_the_fact() {
    let source = paths(&[(0, 1, HALF), (1, 2, HALF)]);
    for support in [false, true] {
        let error = certify_json(&serde_json::to_vec(&source).unwrap(), support)
            .unwrap_err()
            .to_string();
        assert_eq!(
            error,
            "failed to evaluate weighted-rule certificate: \
             the cost of dist(2) is above 4294967294, the largest cost allowed"
        );
    }
}

#[test]
fn boolean_reachability_has_no_limit() {
    let mut source = paths(&[(0, 1, 1), (1, 2, 1), (2, 3, 1)]);
    source.semiring = "boolean".to_owned();
    source.facts[0].cost = 1;
    let plan = WeightedRulePlan::new(source).unwrap();
    let mut workspace = plan.workspace();
    let certificate = plan.certificate(&mut workspace).unwrap();
    assert_eq!(&certificate.values[16..20], &[1; 4]);
    plan.verify(&certificate).unwrap();
    plan.verify_support(&plan.support_certificate(&workspace).unwrap())
        .unwrap();
}

/// Costs whose sums fall on both sides of the limit.
fn cost() -> impl Strategy<Value = u32> {
    prop_oneof![
        4 => 0u32..=3,
        3 => HALF - 3..=HALF + 2,
        2 => MAX - 5..=MAX - 1,
        2 => (MAX / 3 - 2)..=(MAX / 3 + 2),
        1 => Just(MAX),
        1 => any::<u32>(),
    ]
}

const RULES: [&str; 8] = [
    "dist(y) :- dist(x), edge(x,y).",
    "dist(x) :- pair(x,x).",
    "dist(x) :- dist(x), dist(y).",
    "dist(2) :- edge(x,y), dist(y).",
    "pair(x,y) :- edge(x,y).",
    "pair(x,z) :- pair(x,y), pair(y,z).",
    "pair(x,y) :- dist(x), dist(y).",
    "pair(y,x) :- pair(x,y), edge(y,x).",
];

fn near_the_limit() -> impl Strategy<Value = Program> {
    let edge = (0u32..4, 0u32..4, cost()).prop_map(|(x, y, c)| fact("edge", &[x, y], c));
    let dist = (0u32..4, cost()).prop_map(|(x, c)| fact("dist", &[x], c));
    (
        vec(prop_oneof![3 => edge, 1 => dist], 1..=8),
        vec(any::<bool>(), RULES.len()),
    )
        .prop_map(|(facts, chosen)| {
            let rules: String = RULES
                .iter()
                .zip(chosen)
                .filter_map(|(&rule, take)| take.then_some(rule))
                .collect();
            program(facts, &rules)
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    /// Fresh evaluation and both checkers agree with exact arithmetic on
    /// whether a program is answered, and on the answer or the refused fact.
    #[test]
    fn random_programs_agree_with_exact_arithmetic(program in near_the_limit()) {
        agrees(&program);
    }

    /// Updating a held result gives the outcome of a fresh evaluation, and so
    /// does reusing a workspace whose evaluation was refused. Improving a fact
    /// never raises a cost.
    #[test]
    fn random_updates_agree_with_exact_arithmetic(
        program in near_the_limit(),
        (x, y) in (0u32..4, 0u32..4),
        cost in cost(),
    ) {
        let plan = WeightedRulePlan::new(program).unwrap();
        let mut workspace = plan.workspace();
        let held = plan.evaluate_into(&mut workspace);
        let before = workspace.values().to_vec();
        let updated = plan.with_fact("edge", &[x, y], cost).unwrap();
        let outcome = match held {
            Ok(_) => plan.update_into(&updated, &mut workspace),
            Err(_) => {
                let refused = plan.update_into(&updated, &mut workspace);
                prop_assert_eq!(refused, Err(Error::Binding));
                updated.evaluate_into(&mut workspace)
            }
        };
        match agrees(updated.source()) {
            None => {
                outcome.unwrap();
                prop_assert_eq!(workspace.values(), clamped(updated.source()).0.values);
                let slot = plan.fact_slot("edge", &[x, y]).unwrap();
                if held.is_ok() && updated.input(slot) <= plan.input(slot) {
                    prop_assert!(workspace.values().iter().zip(&before).all(|(now, then)| now <= then));
                }
            }
            Some((relation, tuple)) => {
                prop_assert_eq!(outcome, Err(Error::CostLimit { relation, tuple }));
            }
        }
    }
}
