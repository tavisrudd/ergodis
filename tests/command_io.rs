//! Where the command reads its input, and what it does when its output or its
//! errors cannot be written.

#[cfg(unix)]
use crate::cli::example;
use crate::cli::run_with_input;
use serde_json::{json, Value};
use std::process::{Command, Stdio};

const JOBS: &str = r#"{"capacities": [1], "jobs": [[[1]], [[1]]]}"#;

/// A small input of each command that takes `FILE`, and a piece of its answer.
const DOCUMENTS: [(&str, &str, &str); 6] = [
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
    ("sat", "p cnf 1 1\n1 0\n", "s SATISFIABLE\nv 1 0\n"),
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

/// One run of each subcommand that prints an answer, with its files in `directory`.
#[cfg(unix)]
fn runs_with_an_answer(directory: &std::path::Path) -> Vec<Vec<String>> {
    let file = |name: &str| directory.join(name).to_str().unwrap().to_owned();
    let mut runs = Vec::new();
    for (command, document, _) in DOCUMENTS {
        std::fs::write(file(command), document).unwrap();
        runs.push(vec![command.to_owned(), file(command)]);
    }
    runs.push(
        ["smt", "--format=json", &file("smt")]
            .map(str::to_owned)
            .into(),
    );
    for (command, name) in [
        ("schedule", "schedule.json"),
        ("compose", "compose.json"),
        ("transfer", "f4-scalar-separation.json"),
        ("transfer-subspace", "transfer-subspace.json"),
        ("transfer-tower", "transfer-tower.json"),
        ("demo-app", "repair-dag.json"),
        ("hall", "hall-projective-q11.json"),
        ("verify-hall", "hall-projective-q11.json"),
    ] {
        let input = example(name).to_str().unwrap().to_owned();
        runs.push(vec![command.to_owned(), "--input".to_owned(), input]);
    }
    // `verify-hall` reads a certificate that `hall` writes.
    let mut writes = runs[runs.len() - 2].clone();
    writes.extend(["--certificate".to_owned(), file("hall.bin")]);
    runs.last_mut().unwrap().extend_from_slice(&writes[3..]);
    // The rule p(x) :- e(x), and one fact of e.
    let terms = json!([{"variable": "x"}]);
    let program = json!({
        "schema": "finite-min-plus-rules.v1", "semiring": "bounded-min-plus-u32",
        "stability": 0, "domain": 1, "symmetries": [],
        "relations": [{"name": "p", "arity": 1, "input": false},
                      {"name": "e", "arity": 1, "input": true}],
        "facts": [{"relation": "e", "tuple": [0], "cost": 2}],
        "rules": [{"head": {"relation": "p", "terms": terms},
                   "body": [{"relation": "e", "terms": terms}]}],
    });
    let code = json!({"label": "pair", "coordinate_count": 2, "generators": [[0, 1]]});
    let css = json!({
        "label": "logical", "coordinate_count": 3, "physical_checks": [[0, 1]],
        "logical_observations": [[2]], "anchors": [0, 1, 2], "maximum_weight": 3,
    });
    for (command, document) in [
        ("rules-cert", program),
        ("binary-linear-distance", code),
        ("css-distance", css),
    ] {
        std::fs::write(file(command), document.to_string()).unwrap();
        runs.push(
            [command, "--input", &file(command)]
                .map(str::to_owned)
                .into(),
        );
    }
    let mut shard = runs.last().unwrap().clone();
    shard.extend(["--shard-index=0", "--shard-count=1", "--evidence"].map(str::to_owned));
    shard.push(file("shard"));
    runs.push(
        ["css-distance-shard-ledger", &file("shard")]
            .map(str::to_owned)
            .into(),
    );
    runs.push(
        ["bench-kernels", "scheduler-flat-small", "1"]
            .map(str::to_owned)
            .into(),
    );
    if cfg!(feature = "parallel") {
        let input = file("css-distance");
        let search = [
            "css-distance-random",
            "--trials=1",
            "--target-weight=3",
            "--input",
            &input,
        ];
        runs.push(search.map(str::to_owned).into());
    }
    for arguments in [writes, shard] {
        let made = Command::new(env!("CARGO_BIN_EXE_ergodis"))
            .args(&arguments)
            .output()
            .unwrap();
        assert!(made.status.success(), "{arguments:?}: {made:?}");
    }
    runs
}

/// The subcommands that `ergodis --help` lists.
#[cfg(unix)]
fn listed_subcommands() -> std::collections::BTreeSet<String> {
    let (_, help, _) = run_with_input(&["--help"], "");
    let list = help
        .split("Commands:\n")
        .nth(1)
        .unwrap()
        .split("\n\n")
        .next()
        .unwrap();
    // A name has two spaces before it; a wrapped description has more.
    let names = list.lines().filter_map(|line| line.strip_prefix("  "));
    let names = names.filter(|line| !line.starts_with(' '));
    names
        .map(|line| line.split(' ').next().unwrap().to_owned())
        .collect()
}

#[cfg(unix)]
#[test]
fn an_answer_without_a_reader_is_an_error_in_every_subcommand() {
    let directory = tempfile::tempdir().unwrap();
    let runs = runs_with_an_answer(directory.path());
    let mut tested: std::collections::BTreeSet<_> = runs.iter().map(|run| run[0].clone()).collect();
    // These two write a file and print nothing.
    tested.extend(["css-automorphism", "css-isomorphism", "help"].map(str::to_owned));
    assert_eq!(tested, listed_subcommands());
    for arguments in &runs {
        let program = env!("CARGO_BIN_EXE_ergodis");
        let answered = Command::new(program).args(arguments).output().unwrap();
        assert!(answered.status.success(), "{arguments:?}: {answered:?}");
        assert!(!answered.stdout.is_empty(), "{arguments:?}");

        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let broken = Command::new(program)
            .args(arguments)
            .stdout(writer)
            .output()
            .unwrap();
        let mut shell = Command::new("sh");
        shell
            .args(["-c", "exec \"$0\" \"$@\" >&-", program])
            .args(arguments);
        let closed = shell.output().unwrap();
        for (output, reason) in [
            (broken, "Broken pipe"),
            (closed, "standard output is closed"),
        ] {
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert_eq!(output.status.code(), Some(1), "{arguments:?}: {stderr}");
            assert!(
                stderr.contains("failed to write"),
                "{arguments:?}: {stderr}"
            );
            assert!(stderr.contains(reason), "{arguments:?}: {stderr}");
        }
    }
}

#[cfg(unix)]
#[test]
fn a_lost_answer_does_not_lose_the_files_of_the_run() {
    let directory = tempfile::tempdir().unwrap();
    runs_with_an_answer(directory.path());
    let file = |name: &str| directory.path().join(name).to_str().unwrap().to_owned();
    std::fs::write(file("two.smt2"), "(check-sat)(assert false)(check-sat)").unwrap();
    std::fs::create_dir(file("certificates")).unwrap();
    let hall = example("hall-projective-q11.json");
    let formula = file("sat");
    let (code, css, shard) = (
        file("binary-linear-distance"),
        file("css-distance"),
        file("shard"),
    );
    let mut runs = vec![
        (
            vec!["binary-linear-distance", "--input", &code, "--evidence"],
            "code",
        ),
        (vec!["css-distance", "--input", &css, "--evidence"], "css"),
        (
            vec!["css-distance-shard-ledger", &shard, "--output"],
            "ledger",
        ),
        (
            vec!["hall", "--input", hall.to_str().unwrap(), "--certificate"],
            "certificate",
        ),
        (vec!["sat", &formula, "--proof"], "proof"),
    ];
    if cfg!(feature = "parallel") {
        let options = [
            "--trials=1",
            "--target-weight=3",
            "--input",
            &css,
            "--evidence",
        ];
        runs.push(([&["css-distance-random"], &options[..]].concat(), "random"));
    }
    let closed = |arguments: &[&str]| {
        let mut shell = Command::new("sh");
        let program = env!("CARGO_BIN_EXE_ergodis");
        shell
            .args(["-c", "exec \"$0\" \"$@\" >&-", program])
            .args(arguments);
        let output = shell.output().unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{arguments:?}: {stderr}");
        assert!(
            stderr.contains("standard output is closed"),
            "{arguments:?}: {stderr}"
        );
        stderr
    };
    for (arguments, name) in &runs {
        let path = file(name);
        let arguments = [&arguments[..], &[&path]].concat();
        closed(&arguments);
        assert!(std::fs::metadata(&path).unwrap().len() > 0, "{arguments:?}");
        // The file exists now, so it cannot be created, and both losses are told. `hall` and
        // `sat` then give no answer.
        if !["hall", "sat"].contains(&arguments[0]) {
            assert!(closed(&arguments).contains(&path), "{arguments:?}");
            // With a reader, the record is printed although the file failed.
            let (code, stdout, stderr) = run_with_input(&arguments, "");
            assert_eq!(code, Some(1), "{arguments:?}");
            assert!(
                serde_json::from_str::<Value>(&stdout).is_ok(),
                "{arguments:?}"
            );
            assert!(stderr.contains(&path), "{arguments:?}: {stderr}");
        }
    }
    let certificates = file("certificates");
    closed(&["smt", &file("two.smt2"), "--dense-out", &certificates]);
    assert_eq!(std::fs::read_dir(&certificates).unwrap().count(), 2);
}

/// A datagram socket keeps each write apart, so the first one is seen alone.
#[cfg(unix)]
#[test]
fn a_document_is_one_write_and_an_smt_answer_is_one_write() {
    use std::os::{fd::OwnedFd, unix::net::UnixDatagram};
    let directory = tempfile::tempdir().unwrap();
    for arguments in runs_with_an_answer(directory.path()) {
        let whole = Command::new(env!("CARGO_BIN_EXE_ergodis"))
            .args(&arguments)
            .output()
            .unwrap();
        let (reader, writer) = UnixDatagram::pair().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_ergodis"))
            .args(&arguments)
            .stdout(OwnedFd::from(writer))
            .spawn()
            .unwrap();
        let mut first = vec![0; 1 << 17];
        let length = reader.recv(&mut first).unwrap();
        assert!(first[..length].ends_with(b"\n"), "{arguments:?}");
        // A time in a record may have fewer digits in one run than in the other.
        let shorter = whole.stdout.len() - whole.stdout.len() / 4;
        assert!(
            length >= shorter,
            "{arguments:?}: {length} of {}",
            whole.stdout.len()
        );
        assert!(child.wait().unwrap().success(), "{arguments:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_closed_standard_output_matters_only_to_an_answer() {
    let run = |script: &str| {
        let mut shell = Command::new("sh");
        shell
            .args(["-c", script, env!("CARGO_BIN_EXE_ergodis")])
            .output()
            .unwrap()
    };
    let silent = run("echo '(declare-const x Int)' | \"$0\" smt >&-");
    assert_eq!(
        (silent.status.code(), silent.stderr.as_slice()),
        (Some(0), &b""[..])
    );
    let discarded = run("echo '(check-sat)' | \"$0\" smt >/dev/null");
    assert_eq!(
        (discarded.status.code(), discarded.stderr.as_slice()),
        (Some(0), &b""[..])
    );
    let closed = run("echo '(check-sat)' | \"$0\" smt >&-");
    assert_eq!(closed.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(closed.stderr).unwrap(),
        "error[unwritable-output]: failed to write the answers: standard output is closed\n"
    );
}

#[cfg(unix)]
#[test]
fn a_failed_certificate_file_and_a_lost_answer_are_both_reported() {
    let directory = tempfile::tempdir().unwrap();
    // A directory in the place of the first certificate file.
    std::fs::create_dir(directory.path().join("check-0.dense")).unwrap();
    let result = Command::new("sh")
        .args([
            "-c",
            "echo '(check-sat)' | \"$0\" smt --dense-out \"$1\" >&-",
        ])
        .arg(env!("CARGO_BIN_EXE_ergodis"))
        .arg(directory.path())
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    let text = String::from_utf8(result.stderr).unwrap();
    let file = text.find("check-0.dense").expect(&text);
    let answer = text.find("standard output is closed").expect(&text);
    assert!(file < answer, "{text}");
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
