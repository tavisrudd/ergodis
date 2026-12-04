use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;

fn example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("data")
        .join(name)
}

#[test]
fn benchmark_argument_errors_report_diagnostics_with_status_two() {
    for (arguments, message) in [
        (
            vec!["bench-kernels", "scheduler-dense"],
            "required arguments",
        ),
        (
            vec!["bench-kernels", "scheduler-dense", "invalid"],
            "invalid value",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
            .args(arguments)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        if message == "required arguments" {
            assert!(stderr.contains("Usage:"), "{stderr}");
        }
        assert!(stderr.contains(message), "{stderr}");
    }
}

#[test]
fn distance_subcommands_preserve_witnesses_and_create_only_evidence() {
    for (command, input, weight_key, witness_key, weight) in [
        (
            "binary-linear-distance",
            serde_json::json!({"label":"triangle", "coordinate_count":3,
                "generators":[[0,1],[1,2]]}),
            "weight",
            "support",
            2,
        ),
        (
            "css-distance",
            serde_json::json!({"label":"logical", "coordinate_count":3,
                "physical_checks":[[0,1]], "logical_observations":[[2]],
                "anchors":[0,1,2], "maximum_weight":3}),
            "distance",
            "witness",
            1,
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("input.json");
        let evidence = directory.path().join("evidence.jsonl");
        std::fs::write(&source, serde_json::to_vec(&input).unwrap()).unwrap();
        let invoke = || {
            Command::new(env!("CARGO_BIN_EXE_ergodis"))
                .arg(command)
                .arg("--input")
                .arg(&source)
                .arg("--evidence")
                .arg(&evidence)
                .output()
                .unwrap()
        };
        let output = invoke();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let record: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(record["result"][weight_key], weight);
        assert_eq!(
            record["result"][witness_key].as_array().unwrap().len(),
            weight as usize
        );
        if command == "css-distance" {
            assert_eq!(record["result"][witness_key], serde_json::json!([2]));
        }
        let original = std::fs::read(&evidence).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&original).unwrap(), record);
        assert!(!invoke().status.success());
        assert_eq!(std::fs::read(&evidence).unwrap(), original);
    }
}

fn run_application(input: Value) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args(["demo-app", "--input", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    serde_json::to_writer(child.stdin.take().unwrap(), &input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn transfer_cli_replays_the_gf4_separation() {
    let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args([
            "transfer",
            "--input",
            example("f4-scalar-separation.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let analyses = value["analyses"].as_array().unwrap();
    assert_eq!(value["comparison"]["all_scalar_escape_costs_equal"], true);
    assert_eq!(value["comparison"]["gamma_values_differ"], true);
    assert_eq!(analyses[0]["scalar_escape_cost"], 3);
    assert_eq!(analyses[1]["scalar_escape_cost"], 3);
    assert_eq!(analyses[0]["gamma"], 1);
    assert_eq!(analyses[1]["gamma"], 2);
    assert_eq!(analyses[0]["block_labels"], serde_json::json!([1, 2]));
    assert_eq!(analyses[1]["block_labels"], serde_json::json!([1, 2]));
}

#[test]
fn compose_cli_retains_legacy_prime_schema() {
    let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args([
            "compose",
            "--input",
            example("compose.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["feasible"], true);
    assert_eq!(value["cost"], 2);
}

fn run_compose(input: &Value, parallel: bool) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ergodis"));
    command.args(["compose", "--input", "-"]);
    if parallel {
        command.args(["--parallel", "--threads", "2"]);
    }
    let mut child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    serde_json::to_writer(child.stdin.take().unwrap(), input).unwrap();
    child.wait_with_output().unwrap()
}

fn target_composition_input() -> Value {
    serde_json::json!({"field":{"kind":"prime","order":17},
        "inner":{"rows":1,"cols":1,"entries":[
            {"label":{"rows":1,"cols":1,"data":[0]},"cost":0},
            {"label":{"rows":1,"cols":1,"data":[1]},"cost":2}]},
        "target_inner":{"rows":1,"cols":1,"entries":[
            {"label":{"rows":1,"cols":1,"data":[1]},"cost":7}]},
        "target_block":1,"outer_blocks":[{"rows":1,"cols":1,"data":[1]},{"rows":1,"cols":1,"data":[1]}],
        "target":{"rows":1,"cols":1,"data":[1]}})
}

#[test]
fn compose_cli_uses_distinct_target_costs_in_both_execution_modes() {
    for field in [
        serde_json::json!({"kind":"prime","order":2}),
        serde_json::json!({"kind":"prime","order":17}),
        serde_json::json!({"kind":"prime","order":251}),
        serde_json::json!({"kind":"binary-extension","degree":2,"modulus":[1,1,1]}),
    ] {
        let mut input = target_composition_input();
        input["field"] = field;
        let output = run_compose(&input, false);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["cost"], 7);
        assert_eq!(result["local_labels"][0]["data"], serde_json::json!([0]));
        assert_eq!(result["local_labels"][1]["data"], serde_json::json!([1]));
        if cfg!(feature = "parallel") {
            let parallel = run_compose(&input, true);
            assert!(
                parallel.status.success(),
                "{}",
                String::from_utf8_lossy(&parallel.stderr)
            );
            assert_eq!(
                serde_json::from_slice::<Value>(&parallel.stdout).unwrap(),
                result
            );
        }
    }
}

#[test]
fn compose_cli_rejects_incomplete_target_and_invalid_field_inputs() {
    for missing in ["target_inner", "target_block"] {
        let mut input = target_composition_input();
        input.as_object_mut().unwrap().remove(missing);
        assert!(!run_compose(&input, false).status.success());
    }
    for order in [0, 1, 4, 9, 255] {
        let mut input = target_composition_input();
        input["field"]["order"] = order.into();
        assert!(!run_compose(&input, false).status.success());
    }
    let mut input = target_composition_input();
    input["target_block"] = 2.into();
    assert!(!run_compose(&input, false).status.success());
    let mut input = target_composition_input();
    input["target_inner"]["rows"] = 2.into();
    assert!(!run_compose(&input, false).status.success());
}

#[test]
fn hall_cli_matches_the_projective_q11_complete_exchange() {
    let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args([
            "hall",
            "--input",
            example("hall-projective-q11.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["saturated"], true);
    assert_eq!(value["cardinality"], 2);
    assert_eq!(value["matching"], serde_json::json!([0, 1]));
}

#[test]
fn transfer_cli_fails_closed_on_insufficient_budget() {
    let mut value: Value =
        serde_json::from_slice(&std::fs::read(example("f4-scalar-separation.json")).unwrap())
            .unwrap();
    value["candidate_budget"] = 7.into();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args(["transfer", "--input", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    serde_json::to_writer(child.stdin.take().unwrap(), &value).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("budget is 7"));
}

#[test]
fn target_subspace_cli_returns_matrix_witnesses() {
    let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args([
            "transfer-subspace",
            "--input",
            example("transfer-subspace.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["demand_dimension"], 2);
    assert_eq!(value["target_union_cost"], 2);
    assert_eq!(value["inner_dual_distance"], 2);
    assert_eq!(value["ordinary_candidates_examined"], 256);
    assert_eq!(value["target_candidates_examined"], 16);
    assert_eq!(value["outer_functionals_examined"], 15);
    assert!(value["zero_target_coefficients"]["data"].is_array());
}

#[test]
fn transfer_tower_cli_expands_leaf_coefficient_witnesses() {
    let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args([
            "transfer-tower",
            "--input",
            example("transfer-tower.json").to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["levels"], 2);
    assert_eq!(value["cost"], 2);
    assert_eq!(value["witness_nodes"], 7);
    assert_eq!(value["witness"]["target_normalized"], true);
    assert_eq!(
        value["witness"]["children"][0]["children"][0]["target_normalized"],
        true
    );
    assert!(
        value["witness"]["children"][0]["children"][0]["coefficient_witness"]["data"].is_array()
    );
}

#[test]
fn application_cli_covers_storage_graph_qc_vector_and_gpu_front_ends() {
    let ceph = run_application(serde_json::json!({
        "kind": "ceph-xor",
        "coordinate_count": 8,
        "layers": [
            {"parity": 1, "data": [2, 3]},
            {"parity": 5, "data": [6, 7]},
            {"parity": 0, "data": [1, 2, 3]},
            {"parity": 4, "data": [5, 6, 7]}
        ],
        "target": 2,
        "unavailable": [2]
    }));
    assert_eq!(ceph["supports"], serde_json::json!([[1, 3]]));

    let ceph_compressed = run_application(serde_json::json!({
        "kind": "ceph-xor",
        "coordinate_count": 8,
        "layers": [
            {"parity": 1, "data": [2, 3]},
            {"parity": 5, "data": [6, 7]},
            {"parity": 0, "data": [1, 2, 3]},
            {"parity": 4, "data": [5, 6, 7]}
        ],
        "target": 2,
        "unavailable": [2],
        "exact_reliability": true,
        "resource_of_coordinate": [0, 0, 0, 1, 0, 0, 0, 0],
        "capacities": [3, 3],
        "demand_count": 3
    }));
    assert_eq!(
        ceph_compressed["reliability"]["success_counts_by_available"],
        serde_json::json!(["0", "0", "1", "5", "10", "10", "5", "1"])
    );
    assert_eq!(ceph_compressed["scheduling"]["repaired_count"], 3);
    assert_eq!(
        ceph_compressed["scheduling"]["assignment"][0]["representative_support"],
        serde_json::json!([1, 3])
    );

    let azure = run_application(serde_json::json!({
        "kind": "azure-lrc",
        "capacities": [6, 6, 6, 6, 6, 6, 3, 0, 0],
        "demand_count": 3
    }));
    assert_eq!(azure["repaired_count"], 3);

    let dag = run_application(serde_json::json!({
        "kind": "repair-dag",
        "capacities": [1, 1],
        "tasks": [
            {"predecessors": 0, "loads": [1, 0]},
            {"predecessors": 0, "loads": [0, 1]},
            {"predecessors": 3, "loads": [1, 1]}
        ]
    }));
    assert_eq!(dag["slots"], 2);

    let qc = run_application(serde_json::json!({
        "kind": "qc-ldpc",
        "check_groups": 2,
        "variable_groups": 2,
        "lift": 2,
        "shifts": [0, 0, 0, 1],
        "objective": "trapping",
        "size": 4,
        "maximum_odd_checks": 0
    }));
    assert_eq!(qc["found"], true);

    let vector = run_application(serde_json::json!({
        "kind": "vector-repair",
        "field": {"kind": "prime", "order": 2},
        "generator": {"rows": 3, "cols": 5, "data": [1,0,0,1,0, 0,1,0,1,0, 0,0,1,0,1]},
        "coordinate_nodes": [0,0,1,2,2],
        "target": {"rows": 3, "cols": 2, "data": [1,0,0,1,0,0]}
    }));
    assert_eq!(vector["node_cost"], 1);

    let gpu = run_application(serde_json::json!({
        "kind": "gpu-checkpoint",
        "data_shards": 2,
        "shard_nodes": [0,1,2,3],
        "node_racks": [0,0,1,1],
        "failed_shards": [0],
        "replacement_nodes": [0],
        "capacities": [2,2,2,2,2,1],
        "option_budget": 10
    }));
    assert_eq!(gpu["repaired_count"], 1);
}

#[cfg(feature = "parallel")]
#[test]
fn transfer_tower_parallel_cli_matches_sequential_json() {
    let run = |parallel: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ergodis"));
        command.args([
            "transfer-tower",
            "--input",
            example("transfer-tower.json").to_str().unwrap(),
        ]);
        if parallel {
            command.args(["--parallel", "--threads", "2"]);
        }
        command.output().unwrap().stdout
    };
    assert_eq!(run(false), run(true));
}

#[test]
fn rules_cert_cli_emits_verified_support_certificate() {
    let program = serde_json::json!({
        "schema": "finite-min-plus-rules.v1",
        "semiring": "bounded-min-plus-u32",
        "stability": 0,
        "domain": 4,
        "relations": [{"name": "s", "arity": 1, "input": false}],
        "facts": [
            {"relation": "s", "tuple": [0], "cost": 0},
            {"relation": "s", "tuple": [1], "cost": 2},
            {"relation": "s", "tuple": [2], "cost": 3}
        ],
        "rules": [{
            "head": {"relation": "s", "terms": [{"constant": 3}]},
            "body": [
                {"relation": "s", "terms": [{"constant": 1}]},
                {"relation": "s", "terms": [{"constant": 2}]}
            ]
        }],
        "symmetries": []
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args(["rules-cert", "--input", "-", "--support"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    serde_json::to_writer(child.stdin.take().unwrap(), &program).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let cert: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(cert["schema"], "finite-min-plus-support-certificate.v1");
    assert_eq!(cert["values"][0], 0);
    assert_eq!(cert["values"][1], 2);
    assert_eq!(cert["values"][2], 3);
    assert_eq!(cert["values"][3], 5);
}
