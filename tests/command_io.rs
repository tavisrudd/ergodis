//! Where the command reads its input, and what it does when its output or its
//! errors cannot be written.

use crate::cli::run_with_input;
use serde_json::{json, Value};
use std::process::{Command, Stdio};

const JOBS: &str = r#"{"capacities": [1], "jobs": [[[1]], [[1]]]}"#;

/// A small input of each command that takes `FILE`, and a piece of its answer.
const DOCUMENTS: [(&str, &str, &str); 5] = [
    ("assign", JOBS, "\"assigned\": 1"),
    (
        "select",
        r#"{"budget": 5, "groups": [[{"cost": 3, "value": 4}]]}"#,
        "\"cost\": 3",
    ),
    (
        "reachable",
        r#"{"rules": "p(x) :- e(x).", "facts": {"e": [["a"]]}}"#,
        "\"p\"",
    ),
    (
        "least-costs",
        r#"{"rules": "p(x) :- e(x).", "facts": {"e": [{"tuple": ["a"], "cost": 2}]}}"#,
        "\"cost\": 2",
    ),
    ("smt", "(check-sat)", "sat\n"),
];

#[test]
fn a_file_can_be_named_with_or_without_the_option() {
    let directory = tempfile::tempdir().unwrap();
    for (command, document, answer) in DOCUMENTS {
        let path = directory.path().join(command);
        std::fs::write(&path, document).unwrap();
        let path = path.to_str().unwrap();
        for arguments in [vec![path], vec!["--input", path], vec!["-"], vec![]] {
            let arguments = [&[command][..], &arguments].concat();
            let (code, stdout, stderr) = run_with_input(&arguments, document);
            assert_eq!((code, stderr.as_str()), (Some(0), ""), "{arguments:?}");
            assert!(stdout.contains(answer), "{arguments:?}: {stdout}");
        }
        let (code, _, stderr) = run_with_input(&[command, "--input", "-", path], document);
        assert_eq!(code, Some(2), "{command}");
        assert!(stderr.contains("cannot be used with"), "{stderr}");
        let (code, _, stderr) = run_with_input(&[command, "/no/such/file"], "");
        assert_eq!(code, Some(1));
        assert!(stderr.starts_with("error[unreadable-input]: "), "{stderr}");
    }
}

#[test]
fn the_distance_commands_read_standard_input() {
    // The rows 110 and 011 generate words of weight 2. The check {0, 1} leaves
    // the unit word on coordinate 2, which the observation {2} sees.
    let code = json!({"label": "triangle", "coordinate_count": 3, "generators": [[0, 1], [1, 2]]});
    let css = json!({
        "label": "logical", "coordinate_count": 3, "physical_checks": [[0, 1]],
        "logical_observations": [[2]], "anchors": [0, 1, 2], "maximum_weight": 3,
    });
    let mut runs = vec![
        (vec!["binary-linear-distance"], &code, "weight", 2),
        (vec!["css-distance"], &css, "distance", 1),
    ];
    if cfg!(feature = "parallel") {
        let shard = ["--shard-index", "0", "--shard-count", "1"];
        runs.push((
            [&["css-distance"], &shard[..]].concat(),
            &css,
            "distance",
            1,
        ));
    }
    for (arguments, document, key, least) in runs {
        let document = document.to_string();
        let arguments = [&arguments[..], &["--input", "-"]].concat();
        let (status, stdout, stderr) = run_with_input(&arguments, &document);
        assert_eq!((status, stderr.as_str()), (Some(0), ""), "{arguments:?}");
        let record: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(record["result"][key], least, "{arguments:?}");
        if arguments.len() > 3 {
            // The shard names its input by the hash of the bytes read.
            let hash = blake3::hash(document.as_bytes()).to_hex().to_string();
            assert_eq!(record["input_blake3"], hash);
        }
    }
}

#[test]
fn a_schedule_timeout_out_of_range_is_explained() {
    let schedule = r#"{"capacities": [1], "families": [[[1]]]}"#;
    let (code, stdout, stderr) = run_with_input(&["schedule", "--timeout", "-1"], schedule);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    let text = "error[option-range]: --timeout is -1, but it must be 0 or more seconds\n";
    assert_eq!(stderr, text);
}

/// Run `arguments` on `input` with each of standard output and standard error
/// captured, or on the device that is always full.
#[cfg(target_os = "linux")]
fn run_full(arguments: &[&str], input: &str, full: [bool; 2]) -> (Option<i32>, String) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("input");
    std::fs::write(&path, input).unwrap();
    let sink = |full| match full {
        true => Stdio::from(std::fs::File::create("/dev/full").unwrap()),
        false => Stdio::piped(),
    };
    let output = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .args(arguments)
        .stdin(std::fs::File::open(&path).unwrap())
        .stdout(sink(full[0]))
        .stderr(sink(full[1]))
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    (output.status.code(), stderr)
}

#[cfg(target_os = "linux")]
#[test]
fn an_answer_that_cannot_be_written_is_an_error_with_a_code() {
    for (command, document, _) in DOCUMENTS {
        let mut runs = vec![vec![command]];
        if command == "smt" {
            runs.push(vec![command, "--format=json"]);
        }
        for arguments in runs {
            let (code, stderr) = run_full(&arguments, document, [true, false]);
            assert_eq!(code, Some(1), "{arguments:?}");
            assert!(stderr.starts_with("error[unwritable-output]: failed to write"));
            let arguments = [&arguments[..], &["--error-format=json"]].concat();
            let (code, stderr) = run_full(&arguments, document, [true, false]);
            assert_eq!(code, Some(1), "{arguments:?}");
            let report: Value = serde_json::from_str(&stderr).unwrap();
            let diagnostic = &report["diagnostics"][0];
            assert_eq!(diagnostic["code"], "unwritable-output", "{arguments:?}");
            let message = diagnostic["message"].as_str().unwrap();
            assert!(message.contains("No space left on device"), "{message}");
        }
    }
    // Two of the three jobs fit, but the six units have room for three, so the
    // search runs. The limit comes first, then the loss of the plan.
    let searched =
        r#"{"capacities": [3, 3], "jobs": [[[2, 0], [0, 2]], [[2, 0], [0, 2]], [[2, 0], [0, 2]]]}"#;
    let stopped = ["assign", "--max-work=0", "--error-format=json"];
    let (code, stderr) = run_full(&stopped, searched, [true, false]);
    assert_eq!(code, Some(1));
    let report: Value = serde_json::from_str(&stderr).unwrap();
    let codes = report["diagnostics"].as_array().unwrap();
    let codes: Vec<_> = codes.iter().map(|one| one["code"].as_str()).collect();
    assert_eq!(codes, [Some("max-work"), Some("unwritable-output")]);
}

#[cfg(target_os = "linux")]
#[test]
fn an_error_that_cannot_be_written_still_gives_its_status() {
    for (command, document, _) in DOCUMENTS {
        for full in [[false, true], [true, true]] {
            let missing = [command, "--input", "/no/such/file"];
            assert_eq!(run_full(&missing, "", full).0, Some(1), "{command}");
        }
        assert_eq!(run_full(&[command], document, [true, true]).0, Some(1));
        assert_eq!(run_full(&[command], document, [false, true]).0, Some(0));
    }
    // The lines of timings are lost, and the answer stands.
    let timed = ["smt", "--check-time", "--work"];
    assert_eq!(run_full(&timed, "(check-sat)", [false, true]).0, Some(0));
}
