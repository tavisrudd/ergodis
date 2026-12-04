//! Support certificates: derivation on real and generated programs, native
//! one-pass checking, mutation rejection, and the raw scalar entry point.

use ergodis_contract::rule_contract::{self as contract, Program};
use ergodis_contract::support::SUPPORT_SCHEMA;
use ergodis_rules::WeightedRulePlan;
use proptest::collection::vec;
use proptest::prelude::*;

fn source() -> Program {
    contract::decode_program(include_bytes!("distance.json")).unwrap()
}

#[test]
fn distance_support_certificate_verifies_and_mutations_are_rejected() {
    let plan = WeightedRulePlan::new(source()).unwrap();
    let mut workspace = plan.workspace();
    plan.evaluate_into(&mut workspace).unwrap();
    let certificate = plan.support_certificate(&workspace).unwrap();
    assert_eq!(certificate.schema, SUPPORT_SCHEMA);
    assert_eq!(&certificate.values[16..20], &[0, 3, 2, 6]);
    plan.verify_support(&certificate).unwrap();
    let bytes = serde_json::to_vec(&certificate).unwrap();
    plan.verify_support(&contract::decode_support_certificate(&bytes).unwrap())
        .unwrap();
    for index in 0..certificate.values.len() {
        let mut forged = certificate.clone();
        forged.values[index] ^= 1;
        assert!(plan.verify_support(&forged).is_err(), "value {index}");
        let mut forged = certificate.clone();
        forged.ranks[index] = forged.ranks[index].wrapping_add(5);
        let _ = plan.verify_support(&forged);
        if certificate.values[index] != u32::MAX {
            let mut forged = certificate.clone();
            forged.witnesses[index] ^= 1;
            assert!(plan.verify_support(&forged).is_err(), "witness {index}");
        }
    }
    // The ranks are the rounds of the retained fixture: 0 for inputs, then 1, 2, 3.
    assert_eq!(&certificate.ranks[16..20], &[0, 2, 1, 3]);
}

#[test]
fn raw_scalar_entry_expresses_cycles_and_unsupported_values_are_rejected() {
    // Coordinates 0..3 and the unit at 3: a two-cycle with a self product.
    let inputs = [5, u32::MAX, u32::MAX, 0];
    let products = [(1, 0, 3), (2, 1, 1), (1, 2, 3), (0, 0, 0)];
    let plan = WeightedRulePlan::from_scalars(&inputs, &products).unwrap();
    let mut workspace = plan.workspace();
    let evaluation = plan.evaluate_into(&mut workspace).unwrap();
    assert_eq!(workspace.values(), &[5, 5, 10, 0]);
    let certificate = plan.support_certificate(&workspace).unwrap();
    plan.verify_support(&certificate).unwrap();
    assert!(evaluation.rounds >= 2);
    // A fixed but unsupported cycle: everything zero satisfies the equations.
    let mut forged = certificate.clone();
    forged.values = vec![0, 0, 0, 0];
    forged.ranks = vec![0; 4];
    forged.witnesses = vec![4, 1, 2, 0];
    assert!(plan.verify_support(&forged).is_err());
    // Unit as output or left factor, or a nonzero unit input, is refused.
    assert!(WeightedRulePlan::from_scalars(&[1, 0], &[(1, 0, 1)]).is_err());
    assert!(WeightedRulePlan::from_scalars(&[1, 0], &[(0, 1, 1)]).is_err());
    assert!(WeightedRulePlan::from_scalars(&[1, 7], &[]).is_err());
}

fn raw_program() -> impl Strategy<Value = (Vec<u32>, Vec<(u32, u32, u32)>)> {
    (2usize..=12).prop_flat_map(|n| {
        let unit = n as u32 - 1;
        let input = prop_oneof![3 => 0u32..=1000, 1 => Just(u32::MAX)];
        let rule = (0..unit, 0..unit, 0..=unit).prop_map(|(o, l, r)| (o, l, r));
        (vec(input, n - 1), vec(rule, 0..=24)).prop_map(move |(mut inputs, rules)| {
            inputs.push(0);
            (inputs, rules)
        })
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Raw programs with cycles, self products and outputs used as factors:
    /// the derived support certificate is accepted natively, its values equal
    /// the ordinary replay-verified certificate, and a unit decrement of any
    /// finite value is rejected.
    #[test]
    fn generated_raw_programs_have_accepted_support((inputs, products) in raw_program()) {
        let plan = WeightedRulePlan::from_scalars(&inputs, &products).unwrap();
        let mut workspace = plan.workspace();
        let certificate = plan.certificate(&mut workspace).unwrap();
        plan.verify(&certificate).unwrap();
        let support = plan.support_certificate(&workspace).unwrap();
        prop_assert_eq!(&support.values, &certificate.values);
        plan.verify_support(&support).unwrap();
        for index in 0..support.values.len() {
            if support.values[index] != u32::MAX && support.values[index] != 0 {
                let mut forged = support.clone();
                forged.values[index] -= 1;
                prop_assert!(plan.verify_support(&forged).is_err());
            }
        }
    }
}
