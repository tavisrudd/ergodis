//! The Boolean carrier: transitive closure and same-generation sources,
//! replay over the Boolean weight, the min-plus lift, support certificates,
//! wire-encoding admission, incremental updates and cross-carrier rejection.

use ergodis_contract::rule_contract::{
    self as contract, Carrier, Error, Program, BOOLEAN_CERTIFICATE_SCHEMA, CERTIFICATE_SCHEMA,
};
use ergodis_contract::support::{BOOLEAN_SUPPORT_SCHEMA, SUPPORT_SCHEMA};
use ergodis_rules::WeightedRulePlan;
use ergodis_verify::grounded::{verify as verify_grounded, Verified};

fn closure() -> Program {
    contract::decode_program(include_bytes!("closure.json")).unwrap()
}

fn same_generation() -> Program {
    contract::decode_program(include_bytes!("same_generation.json")).unwrap()
}

/// Independent naive Boolean Kleene iteration over the grounded equations.
fn naive(program: &Program) -> (Vec<u32>, u32) {
    let grounded = contract::ground(program).unwrap();
    let mut values: Vec<bool> = grounded.inputs().iter().map(|&v| v == 1).collect();
    let mut changing = 0;
    loop {
        let mut next = values.clone();
        for rule in grounded.products() {
            next[rule.output as usize] |= values[rule.left as usize] && values[rule.right as usize];
        }
        if next == values {
            return (values.into_iter().map(u32::from).collect(), changing);
        }
        changing += 1;
        values = next;
    }
}

/// The same source over bounded min-plus with every present fact at cost zero.
fn lifted(program: &Program) -> Program {
    let mut lifted = program.clone();
    lifted.semiring = Carrier::BoundedMinPlus.declaration().to_owned();
    lifted.facts.retain(|f| f.cost == 1);
    for fact in &mut lifted.facts {
        fact.cost = 0;
    }
    lifted
}

fn pairs(values: &[u32], offset: usize, domain: usize) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    for x in 0..domain {
        for y in 0..domain {
            if values[offset + x * domain + y] == 1 {
                out.push((x as u32, y as u32));
            }
        }
    }
    out
}

fn check_source(program: &Program) -> (WeightedRulePlan, contract::Certificate) {
    let plan = WeightedRulePlan::new(program.clone()).unwrap();
    assert_eq!(plan.carrier(), Carrier::Boolean);
    let mut workspace = plan.workspace();
    let evaluation = plan.evaluate_into(&mut workspace).unwrap();
    let certificate = plan.current_certificate(&workspace).unwrap();
    assert_eq!(certificate.schema, BOOLEAN_CERTIFICATE_SCHEMA);
    let (expected, changing) = naive(program);
    assert_eq!(certificate.values, expected);
    assert_eq!(evaluation.rounds, changing + 1);
    assert_eq!(plan.wire_values(&workspace).unwrap(), expected);
    assert!(matches!(
        verify_grounded(program, &certificate),
        Ok(Verified::Boolean(_))
    ));
    plan.verify(&certificate).unwrap();
    // Every value flip is rejected by Boolean replay, and the round count is sharp.
    for index in 0..certificate.values.len() {
        let mut forged = certificate.clone();
        forged.values[index] ^= 1;
        assert!(plan.verify(&forged).is_err(), "value {index}");
    }
    let mut forged = certificate.clone();
    forged.rounds -= 1;
    assert!(plan.verify(&forged).is_err());
    forged = certificate.clone();
    forged.values[0] = 2;
    assert_eq!(plan.verify(&forged), Err(Error::Encoding));
    forged = certificate.clone();
    forged.schema = CERTIFICATE_SCHEMA.to_owned();
    assert_eq!(plan.verify(&forged), Err(Error::Schema));
    // The lifted min-plus program decodes to the same valuation and round count.
    let lifted_plan = WeightedRulePlan::new(lifted(program)).unwrap();
    let mut lifted_workspace = lifted_plan.workspace();
    let lifted_evaluation = lifted_plan.evaluate_into(&mut lifted_workspace).unwrap();
    let lifted_certificate = lifted_plan.current_certificate(&lifted_workspace).unwrap();
    assert_eq!(lifted_certificate.schema, CERTIFICATE_SCHEMA);
    assert_eq!(lifted_evaluation.rounds, evaluation.rounds);
    let decoded: Vec<u32> = lifted_certificate
        .values
        .iter()
        .map(|&v| u32::from(v != u32::MAX))
        .collect();
    assert_eq!(decoded, certificate.values);
    assert_eq!(workspace.values(), lifted_workspace.values());
    assert!(matches!(
        verify_grounded(lifted_plan.source(), &lifted_certificate),
        Ok(Verified::BoundedMinPlus(_))
    ));
    // Support certificates check in one pass and reject every mutation.
    let support = plan.support_certificate(&workspace).unwrap();
    assert_eq!(support.schema, BOOLEAN_SUPPORT_SCHEMA);
    assert_eq!(support.values, certificate.values);
    plan.verify_support(&support).unwrap();
    for index in 0..support.values.len() {
        let mut forged = support.clone();
        forged.values[index] ^= 1;
        assert!(
            plan.verify_support(&forged).is_err(),
            "support value {index}"
        );
        if support.values[index] == 1 {
            let mut forged = support.clone();
            forged.witnesses[index] = (forged.witnesses[index] + 1) % (support.values.len() as u32);
            assert!(plan.verify_support(&forged).is_err(), "witness {index}");
        }
    }
    let mut forged = support.clone();
    forged.schema = SUPPORT_SCHEMA.to_owned();
    assert_eq!(plan.verify_support(&forged), Err(Error::Schema));
    (plan, certificate)
}

#[test]
fn transitive_closure_over_a_cycle() {
    let source = closure();
    let (plan, certificate) = check_source(&source);
    let domain = source.domain as usize;
    let mut reached = pairs(&certificate.values, domain * domain, domain);
    reached.sort_unstable();
    let mut expected = vec![(0, 1), (0, 2), (0, 3)];
    for x in 1..4 {
        for y in 1..4 {
            expected.push((x, y));
        }
    }
    expected.sort_unstable();
    assert_eq!(reached, expected);
    // A Boolean fact valued zero contributes nothing: edge (4,4) is absent.
    assert_eq!(certificate.values[4 * domain + 4], 0);
    // Adding the edge 4 -> 0 incrementally reaches the whole cycle from 4.
    let updated = plan.with_fact("edge", &[4, 0], 1).unwrap();
    let mut workspace = plan.workspace();
    plan.evaluate_into(&mut workspace).unwrap();
    let evaluation = plan.update_into(&updated, &mut workspace).unwrap();
    let (expected, _) = naive(updated.source());
    assert_eq!(updated.wire_values(&workspace).unwrap(), expected);
    assert!(evaluation.rounds >= 2);
    let incremental = updated.current_certificate(&workspace).unwrap();
    updated.verify(&incremental).unwrap();
    assert_eq!(pairs(&expected, domain * domain, domain).len(), 12 + 4);
    // Removing the edge 3 -> 1 restarts from zero and shrinks the closure.
    let removed = updated.with_fact("edge", &[3, 1], 0).unwrap();
    assert!(removed.source().facts.iter().all(|f| f.tuple != [3, 1]));
    let evaluation = updated.update_into(&removed, &mut workspace).unwrap();
    let (expected, changing) = naive(removed.source());
    assert_eq!(removed.wire_values(&workspace).unwrap(), expected);
    assert_eq!(evaluation.rounds, changing + 1);
    removed
        .verify(&removed.current_certificate(&workspace).unwrap())
        .unwrap();
}

#[test]
fn same_generation_over_a_tree() {
    let source = same_generation();
    let (_, certificate) = check_source(&source);
    let domain = source.domain as usize;
    let mut same = pairs(&certificate.values, domain * domain, domain);
    same.sort_unstable();
    let mut expected = Vec::new();
    for generation in [vec![1, 2], vec![3, 4, 5], vec![6]] {
        for &x in &generation {
            for &y in &generation {
                expected.push((x, y));
            }
        }
    }
    expected.sort_unstable();
    assert_eq!(same, expected);
}

#[test]
fn boolean_facts_must_be_canonical_and_carriers_do_not_mix() {
    let mut source = closure();
    source.facts[0].cost = 2;
    assert_eq!(
        WeightedRulePlan::new(source.clone()).err(),
        Some(Error::Encoding)
    );
    source.facts[0].cost = 1;
    source.semiring = "max-times".to_owned();
    assert_eq!(WeightedRulePlan::new(source).err(), Some(Error::Schema));
    // A min-plus certificate for the lifted source does not bind the Boolean one.
    let source = closure();
    let plan = WeightedRulePlan::new(source.clone()).unwrap();
    let lifted_plan = WeightedRulePlan::new(lifted(&source)).unwrap();
    let mut workspace = lifted_plan.workspace();
    let certificate = lifted_plan.certificate(&mut workspace).unwrap();
    assert_eq!(plan.verify(&certificate), Err(Error::Schema));
    let mut relabelled = certificate.clone();
    relabelled.schema = BOOLEAN_CERTIFICATE_SCHEMA.to_owned();
    assert_eq!(plan.verify(&relabelled), Err(Error::Binding));
    relabelled.source_id = plan.source_id();
    assert_eq!(plan.verify(&relabelled), Err(Error::Encoding));

    // The evaluator crate keeps its descriptor accessor without exporting the
    // module ABI symbols.
    let descriptor = ergodis_rules::provider_descriptor();
    assert_eq!(
        ergodis_rules::provider::descriptor(),
        ergodis_rules::provider_descriptor()
    );
    let descriptor: serde_json::Value = serde_json::from_slice(descriptor).unwrap();
    assert_eq!(
        descriptor["semirings"]["boolean"]["certificate"],
        BOOLEAN_CERTIFICATE_SCHEMA
    );
    assert_eq!(
        descriptor["semirings"]["bounded-min-plus-u32"]["support"],
        SUPPORT_SCHEMA
    );
}
