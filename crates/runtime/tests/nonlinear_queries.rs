use ergodis_runtime::recursive::{FactReplacement, RecursiveQuery};
use serde::Deserialize;
use serde_json::json;
use std::process::Command;

#[derive(Deserialize)]
struct Case {
    inputs: [u32; 3],
    expected: [u32; 3],
}

#[test]
fn nonlinear_updates_match_exhaustive_fixed_points() {
    let output = Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/nonlinear_oracle.py"
        ))
        .output()
        .unwrap();
    assert!(output.status.success());
    let cases: Vec<Case> = serde_json::from_slice(&output.stdout).unwrap();
    let atom = |name: &str| json!({"relation":name,"terms":[{"variable":"x"}]});
    let names = ["a", "b", "c"];
    // Both factors can change, including the aliasing product a*a.
    let source = json!({
        "schema":"finite-min-plus-rules.v1","semiring":"bounded-min-plus-u32","stability":0,"domain":1,
        "relations":names.map(|name|json!({"name":name,"arity":1,"input":false})),
        "facts":[], "symmetries":[],
        "rules":[
            {"head":atom("a"),"body":[atom("b"),atom("c")]},
            {"head":atom("b"),"body":[atom("a"),atom("a")]},
            {"head":atom("c"),"body":[atom("b")]}
        ]
    });
    let mut query = RecursiveQuery::from_json(&serde_json::to_vec(&source).unwrap(), 100).unwrap();
    for case in &cases {
        for (i, name) in names.iter().enumerate() {
            query
                .replace(&FactReplacement {
                    schema: 1,
                    expected_sequence: query.sequence(),
                    expected_source: query.source_id(),
                    relation: (*name).into(),
                    tuple: vec![0],
                    expected_old: query.input(name, &[0]).unwrap(),
                    value: case.inputs[i],
                })
                .unwrap();
        }
        assert_eq!(&query.values()[..3], &case.expected);
        query.verify(&query.snapshot().certificate).unwrap();
    }
    assert_eq!(query.sequence(), 81);
}
