use ergodis_contract::rule_contract::{decode_program, Error};
use ergodis_rules::WeightedRulePlan;
use std::process::Command;

fn original() -> WeightedRulePlan {
    WeightedRulePlan::new(decode_program(include_bytes!("distance.json")).unwrap()).unwrap()
}

#[test]
fn improvements_retractions_and_workspace_binding() {
    let original = original();
    let mut held = original.workspace();
    assert!(matches!(
        original.current_certificate(&held),
        Err(Error::Binding)
    ));
    original.evaluate_into(&mut held).unwrap();
    let improved = original.with_fact("edge", &[0, 1], 1).unwrap();
    let mut candidate = held.clone();
    let improvement = original.update_into(&improved, &mut candidate).unwrap();
    assert_eq!(improvement.product_checks, 9);
    assert_eq!(&candidate.values()[16..20], &[0, 1, 2, 4]);
    assert_eq!(&held.values()[16..20], &[0, 3, 2, 6]);
    improved
        .verify(&improved.current_certificate(&candidate).unwrap())
        .unwrap();
    assert!(matches!(
        original.current_certificate(&candidate),
        Err(Error::Binding)
    ));
    assert!(matches!(
        improved.update_into(&original, &mut held),
        Err(Error::Binding)
    ));
    improved.update_into(&original, &mut candidate).unwrap();
    assert_eq!(candidate.values(), held.values());
    original
        .verify(&original.current_certificate(&candidate).unwrap())
        .unwrap();

    let no_origin = original.with_fact("dist", &[0], u32::MAX).unwrap();
    original.update_into(&no_origin, &mut held).unwrap();
    assert_eq!(&held.values()[16..20], &[u32::MAX; 4]);
    no_origin
        .verify(&no_origin.current_certificate(&held).unwrap())
        .unwrap();
    assert!(original.with_fact("missing", &[], 0).is_err());
    assert!(original.with_fact("edge", &[0, 4], 0).is_err());
    assert!(original.with_fact("edge", &[0], 0).is_err());
}

#[test]
fn dynamic_updates_match_independent_python_oracle() {
    let output = Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/update_oracle.py"
        ))
        .output()
        .unwrap();
    assert!(output.status.success());
    let cases: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let (mut updates, mut refused) = (0, 0);
    for case in cases.as_array().unwrap() {
        let mut source = decode_program(include_bytes!("distance.json")).unwrap();
        source.domain = case["n"].as_u64().unwrap() as u32;
        source.facts = serde_json::from_value(case["facts"].clone()).unwrap();
        let first = source.domain.pow(2) as usize;
        let count = source.domain as usize;
        let mut plan = WeightedRulePlan::new(source).unwrap();
        let mut workspace = plan.workspace();
        plan.evaluate_into(&mut workspace).unwrap();
        let expected: Vec<u32> = serde_json::from_value(case["distances"].clone()).unwrap();
        assert_eq!(&workspace.values()[first..first + count], expected);
        for change in case["updates"].as_array().unwrap() {
            let relation = change["relation"].as_str().unwrap();
            let tuple: Vec<u32> = serde_json::from_value(change["tuple"].clone()).unwrap();
            let old = change["old"].as_u64().unwrap() as u32;
            assert_eq!(
                plan.input(plan.fact_slot(relation, &tuple).unwrap()),
                Some(old)
            );
            let changed = plan
                .with_fact(relation, &tuple, change["new"].as_u64().unwrap() as u32)
                .unwrap();
            if change["refused"].as_bool().unwrap() {
                let refusal = plan.update_into(&changed, &mut workspace.clone());
                assert!(matches!(refusal, Err(Error::CostLimit { .. })));
                refused += 1;
            } else {
                plan.update_into(&changed, &mut workspace).unwrap();
                plan = changed;
            }
            let expected: Vec<u32> = serde_json::from_value(change["distances"].clone()).unwrap();
            assert_eq!(&workspace.values()[first..first + count], expected);
            let certificate = plan.current_certificate(&workspace).unwrap();
            plan.verify(&certificate).unwrap();
            let mut fresh = plan.workspace();
            plan.evaluate_into(&mut fresh).unwrap();
            assert_eq!(fresh.values(), workspace.values());
            updates += 1;
        }
    }
    assert_eq!(updates, 512);
    assert!(refused > 0 && refused < updates / 2, "{refused}");
}
