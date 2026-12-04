#[path = "lineage_fixture/mod.rs"]
mod lineage_fixture;

use ergodis_runtime::lineage::LineageReadout;
use lineage_fixture::{records, run_id};
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn real_records_match_independent_python_for_origin_changes() {
    let records = records(15);
    let origins = [vec![0], vec![0, 3], vec![3], vec![], vec![0]];
    let request = serde_json::json!({
        "records": records.iter().map(|record| record.encode()).collect::<Vec<_>>(),
        "origins": origins.iter().map(|set| set.iter().map(|i| run_id(*i).to_string()).collect::<Vec<_>>()).collect::<Vec<_>>()
    });
    let mut child = Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/lineage_oracle.py"
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(&request).unwrap())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let expected: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
    let mut query = LineageReadout::new(&records, run_id(0), 10).unwrap();
    let changes = [(3, true), (0, false), (3, false), (0, true)];
    for (step, expected) in expected.iter().enumerate() {
        if step > 0 {
            let (run, enabled) = changes[step - 1];
            query
                .set_origin(query.sequence(), run_id(run), enabled)
                .unwrap();
        }
        let readout = query.readout();
        assert_eq!(serde_json::to_value(&readout.depths).unwrap(), *expected);
        query.verify_readout(&readout).unwrap();
        let mut forged = readout.clone();
        forged.depths[1].forks = Some(99);
        assert!(query.verify_readout(&forged).is_err());
    }
}

#[test]
fn catalogue_order_is_canonical_and_bad_links_are_rejected() {
    let records = records(7);
    let query = LineageReadout::new(&records, run_id(0), 10).unwrap();
    let mut reversed = records.clone();
    reversed.reverse();
    let permuted = LineageReadout::new(&reversed, run_id(0), 10).unwrap();
    assert_eq!(query.readout(), permuted.readout());
    assert!(LineageReadout::new(&records[1..], run_id(0), 10).is_err());
    assert!(LineageReadout::new(&records, run_id(99), 10).is_err());
    reversed.push(records[0].clone());
    assert!(LineageReadout::new(&reversed, run_id(0), 10).is_err());
}

#[test]
fn json_origin_update_binds_catalogue_and_sequence_transactionally() {
    let records = records(7);
    let input = serde_json::json!({"schema":1, "records":records.iter().map(|r|r.encode()).collect::<Vec<_>>(), "origin":run_id(0).to_string(), "max_updates":10});
    let mut query = LineageReadout::from_json(&serde_json::to_vec(&input).unwrap()).unwrap();
    let initial = query.readout();
    let mut update = serde_json::json!({"schema":1, "expected_sequence":"0", "expected_catalogue":query.catalogue_id(), "run":run_id(3).to_string(), "enabled":true});
    update["expected_catalogue"][0] = serde_json::json!(255);
    assert!(query
        .set_origin_json(&serde_json::to_vec(&update).unwrap())
        .is_err());
    assert_eq!(query.readout(), initial);
    update["expected_catalogue"] = serde_json::json!(query.catalogue_id());
    let wire = serde_json::to_vec(&update).unwrap();
    query.set_origin_json(&wire).unwrap();
    let held = query.readout();
    assert!(query.set_origin_json(&wire).is_err());
    assert_eq!(query.readout(), held);
}
