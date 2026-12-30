use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

pub fn example(name: &str) -> PathBuf {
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

/// Runs `arguments` with `input` on standard input: exit code, standard
/// output and standard error.
pub fn run_with_input(
    arguments: &[&str],
    input: impl AsRef<[u8]>,
) -> (Option<i32>, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args(arguments)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // A command that refuses its options exits without reading the input.
    let _ = std::io::Write::write_all(&mut child.stdin.take().unwrap(), input.as_ref());
    let output = child.wait_with_output().unwrap();
    (
        output.status.code(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

/// The command with `arguments`, a file among them, and at most `kib` KiB of
/// address space. It writes no core dump.
#[cfg(target_os = "linux")]
pub fn within_address_space(kib: u32, arguments: &[&std::ffi::OsStr]) -> std::process::Output {
    Command::new("sh")
        .args(["-c", "ulimit -c 0; ulimit -v \"$0\"; exec \"$@\""])
        .args([&kib.to_string(), env!("CARGO_BIN_EXE_ergodis")])
        .args(arguments)
        .output()
        .unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn select_reports_memory_that_the_system_refuses() {
    // A table of two layers of cells of 16 bytes and ten rows of one byte a
    // cell; its check needs 40 bytes a cell more, half of them for the verifier.
    let selection = |budget: u32| {
        let groups: Vec<_> = (1..=10)
            .map(|i| json!([{"cost": 1, "value": 1}, {"cost": budget / 2 + i, "value": 9}]))
            .collect();
        input_file(
            "select.json",
            &json!({"budget": budget, "groups": groups}).to_string(),
        )
    };
    // Twenty options of 24 bytes and ten groups of 8.
    let bytes = 1_100_001 * (16 * 2 + 10) + 20 * 24 + 10 * 8;
    let table = format!(
        "error[memory]: the system refused the memory for the table, which needs {bytes} bytes\n"
    );
    for (budget, options, message, help) in [
        (
            1_100_000,
            &["--no-check"][..],
            table.as_str(),
            "more memory for the process helps too",
        ),
        (
            600_000,
            &[][..],
            "error[certificate-memory]: the system refused the memory for the proof of this answer\n",
            "pass --no-check for the same answer without a checked proof",
        ),
    ] {
        let (_directory, path) = selection(budget);
        let mut arguments: Vec<&std::ffi::OsStr> = vec!["select".as_ref(), path.as_ref()];
        arguments.extend(options.iter().map(std::ffi::OsStr::new));
        let refused = within_address_space(60_000, &arguments);
        let errors = String::from_utf8(refused.stderr).unwrap();
        assert_eq!(
            (refused.status.code(), &refused.stdout[..]),
            (Some(1), &b""[..]),
            "{errors}"
        );
        assert!(errors.starts_with(message), "{errors}");
        assert!(errors.contains(help), "{errors}");
        let given = within_address_space(400_000, &arguments);
        assert_eq!(given.status.code(), Some(0));
    }
}

/// An `assign` document that runs for many seconds: sixty jobs of two
/// options each on sixty-five capacities. That is more resources than the
/// count bound accepts, so the frontier search runs without it.
fn long_assign_document() -> String {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut load = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % 20 + 1
    };
    let jobs: Vec<Vec<Vec<u64>>> = (0..60)
        .map(|_| (0..2).map(|_| (0..65).map(|_| load()).collect()).collect())
        .collect();
    json!({"capacities": vec![100; 65], "jobs": jobs}).to_string()
}

/// A file of `text` that lives as long as the returned directory.
pub fn input_file(name: &str, text: &str) -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(name);
    std::fs::write(&path, text).unwrap();
    (directory, path)
}

/// Whether `child` exits within `seconds`, killing it if not.
fn exits_within(child: &mut std::process::Child, seconds: u64) -> Option<i32> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    while std::time::Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            return status.code();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    None
}

/// The command with `--parent-pipe 3` and `arguments`, run so that its
/// descriptor 3 is what would be its standard input, which becomes
/// `/dev/null`.
fn watching_descriptor_three(arguments: &[&std::ffi::OsStr]) -> Command {
    let mut command = Command::new("sh");
    command
        .args(["-c", r#"exec "$0" --parent-pipe 3 "$@" 3<&0 </dev/null"#])
        .arg(env!("CARGO_BIN_EXE_ergodis"))
        .args(arguments);
    command
}

#[test]
fn parent_pipe_ends_the_command_when_its_write_end_closes() {
    let (_directory, path) = input_file("long.json", &long_assign_document());
    let (reader, writer) = std::io::pipe().unwrap();
    let mut child =
        watching_descriptor_three(&["assign".as_ref(), "--input".as_ref(), path.as_ref()])
            .stdin(reader)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(
        child.try_wait().unwrap().is_none(),
        "the command ended early"
    );
    drop(writer);
    assert_eq!(exits_within(&mut child, 30), Some(125));
}

#[test]
fn parent_pipe_refuses_a_descriptor_that_is_not_a_pipe() {
    let (_directory, path) = input_file("small.json", r#"{"capacities": [1], "jobs": [[[1]]]}"#);
    let refused = |output: std::process::Output, message: &str| {
        assert_eq!(output.status.code(), Some(1), "{message}");
        assert!(output.stdout.is_empty(), "{message}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(message), "{stderr}");
    };
    // Descriptor 3 is a regular file.
    let output = watching_descriptor_three(&["assign".as_ref(), "--input".as_ref(), path.as_ref()])
        .stdin(std::fs::File::open(&path).unwrap())
        .output()
        .unwrap();
    refused(
        output,
        "--parent-pipe 3 is not a pipe; pass the read end of a pipe whose write end the \
         caller keeps",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args(["--parent-pipe=99", "assign", "--input"])
        .arg(&path)
        .output()
        .unwrap();
    refused(output, "--parent-pipe 99 is not an open descriptor");
    // A standard stream is refused even when it is a pipe, as standard
    // input is here, since the command reads its input from it.
    for descriptor in ["0", "1", "2"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ergodis"))
            .args([&format!("--parent-pipe={descriptor}"), "assign"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let document = br#"{"capacities": [1], "jobs": [[[1]]]}"#;
        let _ = std::io::Write::write_all(&mut child.stdin.take().unwrap(), document);
        let message = format!(
            "--parent-pipe {descriptor} is a standard stream, which the command reads or \
             writes; pass a descriptor above 2"
        );
        refused(child.wait_with_output().unwrap(), &message);
    }
}

#[test]
fn without_parent_pipe_a_closed_standard_input_does_not_end_the_command() {
    let (_directory, path) = input_file("long.json", &long_assign_document());
    let mut child = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args(["assign", "--input"])
        .arg(&path)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    drop(child.stdin.take());
    assert_eq!(exits_within(&mut child, 1), None);

    let (_small, path) = input_file("small.json", r#"{"capacities": [2], "jobs": [[[1], [2]]]}"#);
    let answer = |watched: bool| {
        let (reader, writer) = std::io::pipe().unwrap();
        let arguments = ["assign".as_ref(), "--input".as_ref(), path.as_os_str()];
        let mut command = match watched {
            true => watching_descriptor_three(&arguments),
            false => {
                let mut command = Command::new(env!("CARGO_BIN_EXE_ergodis"));
                command.args(arguments);
                command
            }
        };
        let output = command.stdin(reader).output().unwrap();
        drop(writer);
        (output.status.code(), output.stdout, output.stderr)
    };
    let plain = answer(false);
    assert_eq!(plain.0, Some(0));
    assert_eq!(answer(true), plain);
}

#[test]
fn check_time_reports_the_time_of_a_portfolio() {
    // Applications to constant arguments put the check in a portfolio.
    let script = "(declare-fun f (Int) Int) (declare-const x Int) (assert (> (f 1) x)) \
                  (assert (< (f 2) x)) (assert (= (f 1) (f 2))) (check-sat)";
    let (code, stdout, stderr) = run_with_input(&["smt", "--check-time"], script);
    assert_eq!((code, stdout.as_str()), (Some(0), "unsat\n"), "{stderr}");
    let race = stderr
        .lines()
        .find_map(|line| line.strip_prefix("race answered="))
        .unwrap_or_else(|| panic!("no race line: {stderr}"));
    let thread_ns: u64 = race
        .split(' ')
        .find_map(|field| field.strip_prefix("thread_ns="))
        .and_then(|ns| ns.parse().ok())
        .unwrap_or_else(|| panic!("no thread_ns: {race}"));
    assert!(thread_ns > 0, "{race}");
}

#[test]
fn schedule_cli_prints_answers_and_refusals() {
    let input = std::fs::read_to_string(example("schedule.json")).unwrap();
    let (code, stdout, _) = run_with_input(&["schedule"], &input);
    assert_eq!(code, Some(0));
    assert!(stdout.starts_with("{\n  \"repaired_count\": 2,\n  \"complete\": true,\n"));
    // Two of the three families fit, but the six units have room for three,
    // so the problem is searched, and its first layer takes two units of work.
    let input = r#"{"capacities": [3, 3], "families": [
        [[2, 0], [0, 2]], [[2, 0], [0, 2]], [[2, 0], [0, 2]]]}"#;
    let (code, stdout, stderr) = run_with_input(&["schedule", "--max-work", "1"], input);
    assert_eq!(code, Some(1));
    assert_eq!(
        stdout,
        "{\n  \"refused\": \"max-work\",\n  \"limit\": 1\n}\n"
    );
    assert_eq!(
        stderr,
        "Error: the schedule search stopped at its --max-work limit\n"
    );
}

#[test]
fn select_cli_answers_each_budget_and_reports_the_check() {
    let input = std::fs::read_to_string(example("select.json")).unwrap();
    for (arguments, checked) in [(&["select"][..], true), (&["select", "--no-check"], false)] {
        let (code, stdout, stderr) = run_with_input(arguments, &input);
        assert_eq!(code, Some(0), "{stderr}");
        let output: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(
            output["answers"],
            serde_json::json!([
                {"budget": 5, "values": [8], "cost": 5, "choices": [0, null, 0],
                 "certificate_checked": checked},
                {"budget": 7, "values": [12], "cost": 7, "choices": [0, 0, null],
                 "certificate_checked": checked}
            ])
        );
    }
}

#[test]
fn a_timeout_stops_a_long_selection_and_leaves_a_short_one_as_it_is() {
    let input = std::fs::read_to_string(example("select.json")).unwrap();
    let plain = run_with_input(&["select"], &input);
    assert_eq!(plain.0, Some(0));
    assert_eq!(
        run_with_input(&["select", "--timeout", "600"], &input),
        plain
    );
    // 1200 million updates from a small document, so that the time ends in the
    // build and not while the document is read.
    let options: Vec<_> = (0..200)
        .map(|i| serde_json::json!({"cost": 75 * i + 1, "value": i + 1}))
        .collect();
    let input = serde_json::json!({"budget": 300_000, "groups": vec![options; 20]}).to_string();
    let start = std::time::Instant::now();
    let (code, stdout, stderr) = run_with_input(&["select", "--timeout", "0.3"], &input);
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    let expected = "error[timeout]: stopped after the timeout of 0.3 seconds, before the \
                    answer was found\n";
    assert!(stderr.starts_with(expected), "{stderr}");
}

#[test]
fn assign_cli_answers_alike_for_either_document_and_thread_count() {
    let jobs = std::fs::read_to_string(example("assign.json")).unwrap();
    let schedule = std::fs::read_to_string(example("schedule.json")).unwrap();
    let mut runs = vec![(vec!["assign"], &jobs), (vec!["assign"], &schedule)];
    if cfg!(feature = "parallel") {
        runs.push((vec!["assign", "--threads", "2", "--timeout", "60"], &jobs));
    } else {
        let arguments = ["assign", "--threads", "2", "--error-format", "json"];
        let (code, stdout, stderr) = run_with_input(&arguments, &jobs);
        assert_eq!((code, stdout.as_str()), (Some(1), ""));
        let report: Value = serde_json::from_str(&stderr).unwrap();
        assert_eq!(report["kind"], "unsupported");
        assert_eq!(report["diagnostics"][0]["code"], "one-thread");
        let message = "{option} is 2, but this build of ergodis has one thread";
        assert_eq!(report["diagnostics"][0]["message"], message);
    }
    for (arguments, input) in runs {
        let (code, stdout, stderr) = run_with_input(&arguments, input);
        assert_eq!(code, Some(0), "{stderr}");
        let output: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(
            (&output["assigned"], &output["all_assigned"]),
            (&2.into(), &true.into())
        );
        assert_eq!(output["total_loads"], serde_json::json!([1, 1]));
        assert_eq!(output["choices"].as_array().unwrap().len(), 2);
    }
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

/// The standard output of `ergodis smt` on `script`, its JSON and whether it
/// succeeded, with its standard error.
fn smt_json(options: &[&str], script: &str) -> (Option<i32>, Value, String) {
    let arguments = [&["smt", "--format", "json"], options].concat();
    let (code, stdout, stderr) = run_with_input(&arguments, script);
    (code, serde_json::from_str(&stdout).unwrap(), stderr)
}

#[test]
fn smt_cli_prints_its_answers_as_data() {
    let script = "(declare-const |a b| Int)(assert (= |a b| 9007199254740993))(check-sat)
        (assert (< |a b| 0))(check-sat)";
    let expect = |checked| {
        json!({ "output": "sat\nunsat\n", "checks": [
            { "answer": "sat", "model": { "a b": 9007199254740993i64 },
              "certificate_checked": checked },
            { "answer": "unsat", "certificate_checked": checked },
        ]})
    };
    let (code, document, stderr) = smt_json(&[], script);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert_eq!(document, expect(true));
    assert_eq!(smt_json(&["--no-check"], script).1, expect(false));

    // The other lines stay on standard error.
    let (code, document, stderr) = smt_json(&["--check-time", "--work"], script);
    assert_eq!((code, document), (Some(0), expect(true)));
    let lines: Vec<_> = stderr.lines().collect();
    assert_eq!(lines.len(), 2, "{stderr}");
    assert!(lines[0].starts_with("solve_ns=") && lines[1].starts_with("decisions="));

    let race = "(declare-const x Int)(assert (= x 3))(check-sat)";
    let (code, document, _) = smt_json(&["--race"], race);
    assert_eq!(code, Some(0));
    assert_eq!(document["checks"][0]["model"], json!({ "x": 3 }));

    let (_, stdout, _) = run_with_input(&["smt"], script);
    assert_eq!(stdout, "sat\nunsat\n");
}

#[test]
fn smt_cli_prints_a_document_whenever_the_script_was_read() {
    let nothing = json!({ "output": "", "checks": [] });
    for (script, error) in [
        ("(check-sat", "error[unclosed-bracket]"),
        ("(check-sat))", "error[extra-bracket]"),
        ("(assert (> y 1))(check-sat)", "error[unknown-symbol]"),
    ] {
        let (code, document, stderr) = smt_json(&[], script);
        assert_eq!((code, &document), (Some(1), &nothing), "{script}");
        assert!(stderr.starts_with(error), "{stderr}");
    }
    let (code, document, _) = smt_json(&["--dense-out", "/no/such/directory"], "(check-sat)");
    assert_eq!((code, document), (Some(1), nothing));

    let script = "(declare-const x Int)(assert (= x 3))(check-sat)(assert (> y 1))";
    let (code, document, stderr) = smt_json(&["--error-format", "json"], script);
    let check = json!({ "answer": "sat", "model": { "x": 3 }, "certificate_checked": true });
    assert_eq!(code, Some(1));
    assert_eq!(document, json!({ "output": "sat\n", "checks": [check] }));
    let report: Value = serde_json::from_str(&stderr).unwrap();
    assert_eq!(report["diagnostics"][0]["code"], "unknown-symbol");
    assert_eq!(report["output"], "sat\n");

    let missing = ["smt", "--format=json", "--input", "/no/such/file"];
    let (code, stdout, _) = run_with_input(&missing, "");
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
}

#[test]
fn smt_cli_reads_a_script_named_without_input() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("problem.smt2");
    std::fs::write(&path, "(declare-const x Int)(assert (> x 2))(check-sat)").unwrap();
    let path = path.to_str().unwrap();
    for arguments in [vec!["smt", path], vec!["smt", "--input", path]] {
        let (code, stdout, stderr) = run_with_input(&arguments, "");
        assert_eq!(
            (code, stdout.as_str(), stderr.as_str()),
            (Some(0), "sat\n", "")
        );
    }
    // Standard input stays the default, and one script is read at a time.
    let (_, stdout, _) = run_with_input(&["smt"], "(check-sat)");
    assert_eq!(stdout, "sat\n");
    let (code, _, stderr) = run_with_input(&["smt", "--input", "-", path], "");
    assert_eq!(code, Some(2));
    assert!(stderr.contains("cannot be used with"), "{stderr}");
}

#[test]
fn benchmark_variant_errors_name_the_known_variants() {
    for variant in ["x", "projective-action-x:5", "jin-fu:bogus"] {
        let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
            .args(["bench-kernels", variant, "1"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{variant}");
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        let unknown = format!("unknown benchmark variant `{variant}`; the variants are");
        assert!(stderr.contains(&unknown), "{stderr}");
        assert!(stderr.contains("scheduler-dense, ") && stderr.contains("projective-action, "));
    }
}

#[test]
fn benchmark_backend_and_parameter_errors_exit_with_status_one() {
    for (variant, message) in [
        (
            "prime-arithmetic:bogus",
            "unknown backend `bogus` for `prime-arithmetic`; its backends are gf7, gf7-typed",
        ),
        (
            "hall:dense:0:0:50:1:1",
            "unknown backend `dense` for `hall`; its backends are bitmap, adjacency, csr, auto",
        ),
        (
            "hall:bitmap:0:0:50:1:1",
            "hall takes 0 < left <= right and a density of at most 1000 per mille",
        ),
    ] {
        for repetitions in ["0", "1"] {
            let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
                .args(["bench-kernels", variant, repetitions])
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1), "{variant}");
            assert!(output.stdout.is_empty(), "{variant}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(message), "{stderr}");
        }
    }
}

#[test]
fn hall_cli_refuses_a_graph_past_its_size_limits_before_allocating() {
    for (left, right, message) in [
        (
            2_147_483_648_u64,
            2,
            "left_count is 2147483648, but hall takes at most 16777216 vertices on each side",
        ),
        (
            1,
            16_777_217,
            "right_count is 16777217, but hall takes at most 16777216 vertices on each side",
        ),
        // 131073 rows of 65536 / 64 = 1024 words of 8 bytes.
        (
            131_073,
            65_536,
            "a graph of 131073 by 65536 vertices needs 1073750016 bytes for its adjacency \
             matrix, but hall allocates at most 1073741824",
        ),
    ] {
        let input = json!({"left_count": left, "right_count": right, "edges": [[0, 0]]});
        // The replay checks the graph before it opens the certificate.
        let replay = ["verify-hall", "--certificate", "/no/such/file"];
        for arguments in [&["hall"][..], &replay[..]] {
            let command = arguments[0];
            let (code, stdout, stderr) = run_with_input(arguments, input.to_string());
            assert_eq!(
                (code, stdout.as_str()),
                (Some(1), ""),
                "{command}: {stderr}"
            );
            assert!(stderr.contains(message), "{command}: {stderr}");
        }
    }
}

#[test]
fn help_states_the_select_limits_and_the_smt_unknown_reasons() {
    let help = |command: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
            .args([command, "--help"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0));
        String::from_utf8(output.stdout).unwrap()
    };
    let select = help("select");
    for words in [
        "65535 groups",
        "256 MiB",
        "2^33 comparisons",
        "round each cost up",
    ] {
        assert!(select.contains(words), "{words}: {select}");
    }
    let smt = help("smt");
    for reason in [
        "`timeout`",
        "`memory`",
        "`integer-range`",
        "`capacity`",
        "`not-recorded`",
    ] {
        assert!(smt.contains(reason), "{reason}: {smt}");
    }
}
