#![cfg(feature = "parallel")]

use serde_json::json;
use std::process::Command;

fn assert_row_refusal(physical_rows: usize, logical_rows: usize, kind: &str) {
    let mut physical = vec![Vec::<u16>::new(); physical_rows];
    let mut logical = vec![Vec::<u16>::new(); logical_rows];
    // Invalid coordinates distinguish dense conversion from row-count admission.
    physical[0].push(1);
    logical[0].push(1);
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("problem.json");
    std::fs::write(
        &input,
        serde_json::to_vec(&json!({
            "label": "oversized",
            "coordinate_count": 1,
            "physical_checks": physical,
            "logical_observations": logical,
        }))
        .unwrap(),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args(["css-distance-random", "--input"])
        .arg(input)
        .args(["--trials", "1", "--target-weight", "1"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(
        message.contains(&format!("too many {kind} rows")),
        "{message}"
    );
}

#[test]
fn physical_row_limit_precedes_dense_conversion() {
    assert_row_refusal(usize::from(u16::MAX) + 1, 1, "physical");
}

#[test]
fn logical_row_limit_precedes_any_dense_conversion() {
    assert_row_refusal(1, usize::from(u16::MAX) + 1, "logical");
}
