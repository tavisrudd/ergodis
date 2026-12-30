//! Claims written by hand for programs small enough to work out by hand. Each
//! false claim breaks one condition alone, so it passes if that check is gone.

use super::*;
use ergodis_contract::rule_contract::{parse_rules, Fact, Relation, SCHEMA};
use ergodis_test_alloc::counted;

const NONE: u32 = u32::MAX;
const COSTS: &str = "bounded-min-plus-u32";

fn program(
    semiring: &str,
    domain: u32,
    relations: &[(&str, u8)],
    rules: &str,
    facts: &[(&str, &[u32], u32)],
) -> Program {
    let relation = |&(name, arity): &(&str, u8)| Relation {
        name: name.to_owned(),
        arity,
        input: false,
    };
    let fact = |&(relation, tuple, cost): &(&str, &[u32], u32)| Fact {
        relation: relation.to_owned(),
        tuple: tuple.to_vec(),
        cost,
    };
    Program {
        schema: SCHEMA.to_owned(),
        semiring: semiring.to_owned(),
        stability: 0,
        domain,
        relations: relations.iter().map(relation).collect(),
        facts: facts.iter().map(fact).collect(),
        rules: parse_rules(rules).unwrap(),
        symmetries: Vec::new(),
    }
}

/// `p(x) :- q(x).` over the labels 0 and 1, where `q(0)` costs 5. The slots are
/// p(0), p(1), q(0), q(1) and the unit. Product 0 derives p(0) from q(0), and
/// product 1 derives p(1) from q(1).
fn copy() -> Program {
    let relations = [("p", 1), ("q", 1)];
    program(COSTS, 2, &relations, "p(x) :- q(x).", &[("q", &[0], 5)])
}

fn certificate(program: &Program, rounds: u32, values: &[u32]) -> Certificate {
    let equations = admit(program).unwrap();
    Certificate {
        schema: equations.carrier().certificate_schema().to_owned(),
        source_id: equations.source_id(),
        scalar_count: values.len() as u32,
        rounds,
        values: values.to_vec(),
    }
}

fn supported(
    program: &Program,
    values: &[u32],
    ranks: &[u32],
    witnesses: &[u32],
) -> SupportCertificate {
    let equations = admit(program).unwrap();
    SupportCertificate {
        schema: equations.carrier().support_schema().to_owned(),
        source_id: equations.source_id(),
        scalar_count: values.len() as u32,
        values: values.to_vec(),
        ranks: ranks.to_vec(),
        witnesses: witnesses.to_vec(),
    }
}

/// The true claims about `copy`.
fn true_claims() -> (Certificate, SupportCertificate) {
    let values = [5, NONE, 5, NONE, 0];
    let support = supported(&copy(), &values, &[1, 0, 0, 0, 0], &[1, 0, 0, 0, 0]);
    (certificate(&copy(), 2, &values), support)
}

const CLAIM: Error = Error::Replay(ReplayError::Claim);

#[test]
fn the_true_claims_are_accepted() {
    let (values, support) = true_claims();
    // One round derives p(0), and one more finds no change.
    assert_eq!(verify(&copy(), &values), Ok(2));
    assert_eq!(verify_support(&copy(), &support), Ok(()));
}

#[test]
fn a_certificate_of_another_program_is_refused() {
    let (values, support) = true_claims();
    // The same shape and the same answer: the given fact is only repeated.
    let mut other = copy();
    other.facts.push(other.facts[0].clone());
    assert_eq!(verify(&other, &values), Err(Error::Binding));
    assert_eq!(verify_support(&other, &support), Err(Error::Binding));
}

#[test]
fn another_schema_is_refused() {
    let (mut values, mut support) = true_claims();
    values.schema = "finite-boolean-certificate.v1".to_owned();
    support.schema = "finite-boolean-support-certificate.v1".to_owned();
    assert_eq!(verify(&copy(), &values), Err(Error::Schema));
    assert_eq!(verify_support(&copy(), &support), Err(Error::Schema));
}

#[test]
fn another_count_or_length_is_refused() {
    let (values, support) = true_claims();
    for count in [4, 6] {
        let mut values = values.clone();
        let mut support = support.clone();
        (values.scalar_count, support.scalar_count) = (count, count);
        assert_eq!(verify(&copy(), &values), Err(Error::Binding));
        assert_eq!(verify_support(&copy(), &support), Err(Error::Binding));
    }
    let mut longer = (values, support.clone());
    longer.0.values.push(NONE);
    longer.1.values.push(NONE);
    assert_eq!(verify(&copy(), &longer.0), Err(Error::Binding));
    assert_eq!(verify_support(&copy(), &longer.1), Err(Error::Binding));
    let mut ranks = support.clone();
    ranks.ranks.push(0);
    assert_eq!(verify_support(&copy(), &ranks), Err(Error::Support));
    let mut witnesses = support;
    witnesses.witnesses.push(0);
    assert_eq!(verify_support(&copy(), &witnesses), Err(Error::Support));
}

/// 4 is no worse than the product of 5, but nothing derives it.
#[test]
fn a_cost_below_the_least_is_refused() {
    let (mut values, mut support) = true_claims();
    (values.values[0], support.values[0]) = (4, 4);
    assert_eq!(verify(&copy(), &values), Err(CLAIM));
    assert_eq!(verify_support(&copy(), &support), Err(Error::Support));
}

/// Every value that is left has its derivation.
#[test]
fn a_missing_fact_is_refused() {
    let (mut values, mut support) = true_claims();
    (values.values[0], support.values[0]) = (NONE, NONE);
    assert_eq!(verify(&copy(), &values), Err(CLAIM));
    assert_eq!(verify_support(&copy(), &support), Err(Error::Support));
    let mut facts = copy();
    facts.semiring = "boolean".to_owned();
    facts.facts[0].cost = 1;
    let values = [0, 0, 1, 0, 1];
    let claim = certificate(&facts, 2, &values);
    assert_eq!(verify(&facts, &claim), Err(CLAIM));
    let support = supported(&facts, &values, &[0; 5], &[0; 5]);
    assert_eq!(verify_support(&facts, &support), Err(Error::Support));
}

/// q(1) costs 5 and q(0) is absent, so the absent first factor must not hide
/// p(1), which costs 5.
#[test]
fn a_missing_fact_after_an_absent_one_is_refused() {
    let relations = [("p", 1), ("q", 1)];
    let program = program(COSTS, 2, &relations, "p(x) :- q(x).", &[("q", &[1], 5)]);
    let values = [NONE, NONE, NONE, 5, 0];
    assert_eq!(
        verify(&program, &certificate(&program, 1, &values)),
        Err(CLAIM)
    );
    let support = supported(&program, &values, &[0; 5], &[0; 5]);
    assert_eq!(verify_support(&program, &support), Err(Error::Support));
}

/// p(1) costs 5 + 7. Both q(0) and q(1) are present, so only the absent r(0),
/// the right factor of the first product, could hide it.
#[test]
fn a_missing_fact_after_an_absent_right_factor_is_refused() {
    let relations = [("p", 1), ("q", 1), ("r", 1)];
    let facts: [(&str, &[u32], u32); 3] = [("q", &[0], 3), ("q", &[1], 5), ("r", &[1], 7)];
    let program = program(COSTS, 2, &relations, "p(x) :- q(x), r(x).", &facts);
    let values = [NONE, NONE, 3, 5, NONE, 7, 0];
    assert_eq!(
        verify(&program, &certificate(&program, 1, &values)),
        Err(CLAIM)
    );
    let support = supported(&program, &values, &[0; 7], &[0; 7]);
    assert_eq!(verify_support(&program, &support), Err(Error::Support));
}

/// p(0) costs 5 through q(0), and 7 through r(0). The claim of 7 has a
/// derivation, but the product of 5 is better.
#[test]
fn a_cost_above_the_least_is_refused() {
    let relations = [("p", 1), ("q", 1), ("r", 1)];
    let facts: [(&str, &[u32], u32); 2] = [("q", &[0], 5), ("r", &[0], 7)];
    let program = program(COSTS, 1, &relations, "p(x) :- q(x). p(x) :- r(x).", &facts);
    let values = [7, 5, 7, 0];
    assert_eq!(
        verify(&program, &certificate(&program, 2, &values)),
        Err(CLAIM)
    );
    let support = supported(&program, &values, &[1, 0, 0, 0], &[2, 0, 0, 0]);
    assert_eq!(verify_support(&program, &support), Err(Error::Support));
}

/// The claims leave out the given fact, or give it another cost.
#[test]
fn a_changed_input_is_refused() {
    for (given, derived) in [(NONE, NONE), (6, 6), (4, 4)] {
        let (mut values, mut support) = true_claims();
        for claimed in [&mut values.values, &mut support.values] {
            (claimed[2], claimed[0]) = (given, derived);
        }
        assert_eq!(verify(&copy(), &values), Err(CLAIM));
        assert_eq!(verify_support(&copy(), &support), Err(Error::Support));
    }
}

/// p(1) names the derivation of p(0), which has the same cost.
#[test]
fn a_witness_for_another_fact_is_refused() {
    let values = [5, 5, 5, NONE, 0];
    assert_eq!(
        verify(&copy(), &certificate(&copy(), 2, &values)),
        Err(CLAIM)
    );
    let support = supported(&copy(), &values, &[1, 1, 0, 0, 0], &[1, 1, 0, 0, 0]);
    assert_eq!(verify_support(&copy(), &support), Err(Error::Support));
}

/// There are two products, so witness 3 names none.
#[test]
fn a_witness_past_the_products_is_refused() {
    for witness in [3, u32::MAX] {
        let (_, mut support) = true_claims();
        support.witnesses[0] = witness;
        assert_eq!(verify_support(&copy(), &support), Err(Error::Support));
    }
}

/// a(0) and b(0) derive each other with e(0), which costs nothing. The cycle is
/// closed at any cost, so only the ranks refuse it. It is the left factor in
/// one program and the right one in the other.
#[test]
fn facts_that_derive_each_other_are_refused() {
    let relations = [("a", 1), ("b", 1), ("e", 1)];
    for rules in [
        "a(x) :- b(x), e(x). b(x) :- a(x), e(x).",
        "a(x) :- e(x), b(x). b(x) :- e(x), a(x).",
    ] {
        let program = program(COSTS, 1, &relations, rules, &[("e", &[0], 0)]);
        let values = [5, 5, 0, 0];
        assert_eq!(
            verify(&program, &certificate(&program, 3, &values)),
            Err(CLAIM)
        );
        for ranks in [[1, 1, 0, 0], [1, 2, 0, 0], [2, 1, 0, 0]] {
            let support = supported(&program, &values, &ranks, &[1, 2, 0, 0]);
            assert_eq!(verify_support(&program, &support), Err(Error::Support));
        }
    }
}

/// Two outputs allow three rounds, and the values need two.
#[test]
fn rounds_are_checked_from_both_sides() {
    let (mut values, _) = true_claims();
    let mut with = |rounds| {
        values.rounds = rounds;
        verify(&copy(), &values)
    };
    assert_eq!(with(1), Err(Error::Replay(ReplayError::Budget)));
    assert_eq!(with(3), Ok(2));
    assert_eq!(with(4), Err(Error::Budget));
}

/// 4294967295 is the sum, which must not be reported as absent.
#[test]
fn a_cost_that_the_carrier_cannot_hold_is_refused() {
    let relations = [("p", 1), ("q", 1), ("r", 1)];
    let hidden = |last| {
        let facts: [(&str, &[u32], u32); 2] = [("q", &[0], NONE - 1), ("r", &[0], last)];
        program(COSTS, 1, &relations, "p(x) :- q(x), r(x).", &facts)
    };
    let error = Error::CostLimit {
        relation: "p".to_owned(),
        tuple: vec![0],
    };
    let values = [NONE, NONE - 1, 1, 0];
    let claim = certificate(&hidden(1), 1, &values);
    assert_eq!(verify(&hidden(1), &claim), Err(error.clone()));
    let support = supported(&hidden(1), &values, &[0; 4], &[0; 4]);
    assert_eq!(verify_support(&hidden(1), &support), Err(error));
    // One less can be held.
    let claim = certificate(&hidden(0), 2, &[NONE - 1, NONE - 1, 0, 0]);
    assert_eq!(verify(&hidden(0), &claim), Ok(2));
}

#[test]
fn a_boolean_value_is_0_or_1() {
    let mut facts = copy();
    facts.semiring = "boolean".to_owned();
    facts.facts[0].cost = 1;
    let claim = |value| certificate(&facts, 2, &[value, 0, 1, 0, 1]);
    assert_eq!(verify(&facts, &claim(1)), Ok(2));
    assert_eq!(verify(&facts, &claim(2)), Err(Error::Encoding));
}

/// The passes over a chain of 300 nodes allocate nothing but the two lists of
/// `rounds`, which are as long as the slots.
#[test]
fn the_loops_of_the_checker_have_no_allocation() {
    let steps: Vec<[u32; 2]> = (1..300).map(|node| [node - 1, node]).collect();
    let mut facts: Vec<(&str, &[u32], u32)> =
        steps.iter().map(|step| ("edge", &step[..], 1)).collect();
    facts.push(("dist", &[0], 0));
    let relations = [("dist", 1), ("edge", 2)];
    let rules = "dist(y) :- dist(x), edge(x, y).";
    let chain = program(COSTS, 300, &relations, rules, &facts);
    // Node n is n steps from the start, by product (n - 1) * 300 + n.
    let mut values: Vec<u32> = (0..300).collect();
    let mut witnesses = vec![0];
    witnesses.extend((1..300).map(|node| (node - 1) * 300 + node + 1));
    let mut ranks = values.clone();
    for from in 0..300 {
        values.extend((0..300).map(|to| if to == from + 1 { 1 } else { NONE }));
    }
    values.push(0);
    ranks.resize(values.len(), 0);
    witnesses.resize(values.len(), 0);
    let equations = admit(&chain).unwrap();
    let claim = Claim::<BoundedMinPlus>::new(&equations, &values).unwrap();
    assert_eq!(counted(|| claim.closed()), (Some(None), 0));
    assert_eq!(counted(|| claim.rounds()), (Some(300), 2));
    let supported = counted(|| claim.supported(&ranks, &witnesses));
    assert_eq!(supported, (true, 0));
}
