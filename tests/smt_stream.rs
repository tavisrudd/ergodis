//! `ergodis smt` answers each command as soon as it has arrived.

use crate::cli::run_with_input;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

/// Longest wait for one answer; a loaded machine can be slow to start.
const ANSWER_WAIT: Duration = Duration::from_secs(60);

/// `ergodis smt` with `arguments`, its input open, and its output lines as
/// they arrive.
fn dialogue(arguments: &[&str]) -> (Child, ChildStdin, Receiver<String>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .arg("smt")
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input = child.stdin.take().unwrap();
    let output = BufReader::new(child.stdout.take().unwrap());
    let (lines, received) = mpsc::channel();
    std::thread::spawn(move || {
        for line in output.lines() {
            if lines.send(line.unwrap()).is_err() {
                return;
            }
        }
    });
    (child, input, received)
}

/// Send `command`, without a newline, and wait for the line it prints.
fn ask(input: &mut ChildStdin, lines: &Receiver<String>, command: &str) -> String {
    input.write_all(command.as_bytes()).unwrap();
    input.flush().unwrap();
    lines
        .recv_timeout(ANSWER_WAIT)
        .unwrap_or_else(|e| panic!("{command}: {e}"))
}

/// The standard error of `child` once it has ended, and its status.
fn ended(child: Child) -> (Option<i32>, String) {
    let output = child.wait_with_output().unwrap();
    (
        output.status.code(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

#[test]
fn smt_answers_each_command_before_the_next_is_sent() {
    let (child, mut input, lines) = dialogue(&[]);
    let declare = "(declare-const x Int)\n(assert (> x 3))\n";
    assert_eq!(
        ask(&mut input, &lines, &format!("{declare}(check-sat)")),
        "sat"
    );
    assert_eq!(
        ask(&mut input, &lines, "\n(push 1)(assert (< x 2))(check-sat)"),
        "unsat"
    );
    assert_eq!(ask(&mut input, &lines, "(pop 1)\n(check-sat)"), "sat");
    // `exit` ends the run while the input is still open.
    input.write_all(b"\n(exit)\n").unwrap();
    input.flush().unwrap();
    assert_eq!(ended(child), (Some(0), String::new()));
    drop(input);
    assert!(lines.recv().is_err());
}

#[test]
fn smt_marks_a_mistake_by_its_place_in_the_whole_input() {
    let (child, mut input, lines) = dialogue(&[]);
    assert_eq!(
        ask(&mut input, &lines, "(declare-const x Int)\n(check-sat)\n"),
        "sat"
    );
    input.write_all(b"(assert (> y 1))\n").unwrap();
    drop(input);
    let (code, stderr) = ended(child);
    assert_eq!(code, Some(1));
    assert!(stderr.starts_with("error[unknown-symbol]"), "{stderr}");
    assert!(stderr.contains("--> script, line 3, column 12"), "{stderr}");
    // The first declaration is marked where it is in the text.
    let (code, stdout, stderr) = run_with_input(
        &["smt"],
        "(declare-const x Int)\n(check-sat)\n  (declare-const x Bool)\n",
    );
    assert_eq!((code, stdout.as_str()), (Some(1), "sat\n"));
    assert!(stderr.contains("line 3, column 18"), "{stderr}");
    assert!(stderr.contains("1 | (declare-const x Int)"), "{stderr}");
}

#[test]
fn smt_answers_before_a_mistake_in_reading() {
    for (script, answers, error) in [
        (
            "(check-sat)\n(assert (> x 1)",
            "sat\n",
            "error[unclosed-bracket]",
        ),
        (
            "(check-sat)\n(check-sat))",
            "sat\nsat\n",
            "error[extra-bracket]",
        ),
        (
            "(check-sat)\n(assert #z)",
            "sat\n",
            "error[malformed-number]",
        ),
    ] {
        let (code, stdout, stderr) = run_with_input(&["smt"], script);
        assert_eq!((code, stdout.as_str()), (Some(1), answers), "{script}");
        assert!(stderr.starts_with(error), "{stderr}");
        assert!(stderr.contains("line 2"), "{stderr}");
    }
    let (code, stdout, stderr) = run_with_input(&["smt"], b"(check-sat)\n(assert \xff)\n");
    assert_eq!((code, stdout.as_str()), (Some(1), "sat\n"));
    assert!(stderr.starts_with("error[not-text]"), "{stderr}");
    assert!(stderr.contains("line 2, column 9"), "{stderr}");
}

#[test]
fn smt_flushes_each_answer_to_a_file_and_keeps_it_when_interrupted() {
    let directory = tempfile::tempdir().unwrap();
    for signal in ["INT", "TERM"] {
        let path = directory.path().join(format!("answers-{signal}.txt"));
        let mut child = Command::new(env!("CARGO_BIN_EXE_ergodis"))
            .arg("smt")
            .stdin(Stdio::piped())
            .stdout(std::fs::File::create(&path).unwrap())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(b"(check-sat)\n").unwrap();
        input.flush().unwrap();
        let start = std::time::Instant::now();
        while std::fs::read_to_string(&path).unwrap() != "sat\n" {
            assert!(start.elapsed() < ANSWER_WAIT, "no answer in the file");
            std::thread::sleep(Duration::from_millis(10));
        }
        let pid = child.id().to_string();
        let killed = Command::new("kill").args(["-s", signal, &pid]).status();
        assert!(killed.unwrap().success());
        let status = child.wait().unwrap();
        assert!(!status.success(), "{signal}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "sat\n", "{signal}");
    }
}

#[test]
fn smt_stops_waiting_for_input_when_its_time_ends() {
    let (child, mut input, lines) = dialogue(&["--timeout", "1"]);
    input.write_all(b"(check-sat)").unwrap();
    input.flush().unwrap();
    // A loaded machine can reach the time before the check runs, or before
    // the check arrives.
    if let Ok(answer) = lines.recv_timeout(ANSWER_WAIT) {
        assert!(["sat", "unknown"].contains(&answer.as_str()), "{answer}");
    }
    // The input stays open; the time ends while the command waits for it.
    let (code, stderr) = ended(child);
    drop(input);
    assert_eq!(code, Some(1));
    assert!(stderr.starts_with("error[timeout]"), "{stderr}");
}

#[test]
fn smt_gives_the_same_answers_whatever_the_input_parts() {
    let script = "; checks\n(declare-fun f (Int) Int)\n(declare-const |a b| Int)\n\
                  (assert (= (f |a b|) 2))(check-sat)(get-model)\n\
                  (set-info :note \"a \"\"(\"\" b\")(assert (= |a b| (f |a b|)))\n\
                  (check-sat)(get-model)(assert (> |a b| 2))(check-sat)";
    let (code, whole, stderr) = run_with_input(&["smt"], script);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert!(whole.starts_with("sat\n(model\n"), "{whole}");
    assert!(whole.ends_with(")\nunsat\n"), "{whole}");
    let (child, mut input, lines) = dialogue(&[]);
    for byte in script.as_bytes() {
        input.write_all(std::slice::from_ref(byte)).unwrap();
        input.flush().unwrap();
    }
    drop(input);
    assert_eq!(ended(child), (Some(0), String::new()));
    let parts: String = lines.iter().map(|line| line + "\n").collect();
    assert_eq!(parts, whole);
}

#[test]
fn smt_stops_when_its_answers_cannot_be_written() {
    let (mut child, mut input, lines) = dialogue(&[]);
    assert_eq!(ask(&mut input, &lines, "(check-sat)\n"), "sat");
    // The reader of the answers goes away while the writer keeps sending.
    drop(lines);
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(start.elapsed() < ANSWER_WAIT, "the command kept running");
        // Writing fails once the command has ended.
        let _ = input
            .write_all(b"(check-sat)\n")
            .and_then(|()| input.flush());
        std::thread::sleep(Duration::from_millis(10));
    };
    drop(input);
    assert_eq!(status.code(), Some(1));
    let (_, stderr) = ended(child);
    assert!(stderr.contains("error[unwritable-output]"), "{stderr}");
    assert!(stderr.contains("failed to write the answers"), "{stderr}");
}

#[test]
fn smt_quotes_the_same_excerpt_from_a_file_and_a_pipe() {
    let directory = tempfile::tempdir().unwrap();
    for script in [
        "(declare-fun x () Int)(check-sat)(get-value (y))(check-sat)",
        "(check-sat)|q|(check-sat)",
        "(check-sat)\"str\"(check-sat)",
        "(check-sat)#x1f(check-sat)",
        "(check-sat)(assert (> 1 #z))(check-sat)",
    ] {
        let path = directory.path().join("script.smt2");
        std::fs::write(&path, script).unwrap();
        for format in ["text", "json"] {
            let file = ["smt", "--error-format", format, path.to_str().unwrap()];
            let (code, from_file, file_error) = run_with_input(&file, "");
            assert_eq!(code, Some(1), "{script}");
            let (child, mut input, lines) = dialogue(&["--error-format", format]);
            // The command ends at the error, so later writes may fail.
            for byte in script.as_bytes() {
                let byte = std::slice::from_ref(byte);
                let _ = input.write_all(byte).and_then(|()| input.flush());
            }
            drop(input);
            let (code, pipe_error) = ended(child);
            let from_pipe: String = lines.iter().map(|line| line + "\n").collect();
            assert_eq!(code, Some(1), "{script}");
            assert_eq!(from_pipe, from_file, "{script}");
            assert_eq!(pipe_error, file_error, "{script} {format}");
        }
    }
}

/// A check that the solver takes far longer than a test waits to refute:
/// `pigeons` pigeons in one hole fewer.
fn pigeonhole(pigeons: usize) -> String {
    let holes = pigeons - 1;
    let name = |p: usize, h: usize| format!("x{p}_{h}");
    let mut script = String::new();
    for p in 0..pigeons {
        for h in 0..holes {
            script += &format!("(declare-const {} Bool)\n", name(p, h));
        }
        let any: Vec<_> = (0..holes).map(|h| name(p, h)).collect();
        script += &format!("(assert (or {}))\n", any.join(" "));
    }
    for h in 0..holes {
        for p in 0..pigeons {
            for q in p + 1..pigeons {
                script += &format!("(assert (or (not {}) (not {})))\n", name(p, h), name(q, h));
            }
        }
    }
    script + "(check-sat)\n"
}

#[test]
fn smt_stops_a_file_when_its_answers_cannot_be_written() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("script.smt2");
    std::fs::write(&path, format!("(check-sat)\n{}", pigeonhole(12))).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ergodis"))
        .arg("smt")
        .arg(&path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // No one reads the answers, so the first fails, and the long check after
    // it never runs.
    drop(child.stdout.take());
    let start = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < ANSWER_WAIT, "the command kept solving");
        std::thread::sleep(Duration::from_millis(10));
    }
    let (code, stderr) = ended(child);
    assert_eq!(code, Some(1));
    assert!(stderr.contains("error[unwritable-output]"), "{stderr}");
}

#[test]
fn smt_answers_every_check_it_has_received_when_one_times_out() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("script.smt2");
    for asserts in [1, 200, 50_000] {
        let rest = "(assert (or x0_0 x0_1))\n".repeat(asserts);
        let script = format!("(check-sat)\n{}{rest}(check-sat)\n", pigeonhole(12));
        std::fs::write(&path, &script).unwrap();
        let named = [path.to_str().unwrap()];
        let run = |arguments: &[&str], file: bool| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_ergodis"));
            if file {
                command.stdin(std::fs::File::open(&path).unwrap());
            }
            let output = command.arg("smt").args(arguments).output().unwrap();
            let text = |bytes| String::from_utf8(bytes).unwrap();
            (
                output.status.code(),
                text(output.stdout),
                text(output.stderr),
            )
        };
        answers_all(|timeout| run(&[timeout, &named].concat(), false));
        // A file that standard input reads is like a file that is named.
        answers_all(|timeout| run(timeout, true));
        if asserts < 1000 {
            // A pipe brings a longer text in more parts than are read ahead.
            answers_all(|timeout| run_with_input(&[&["smt"], timeout].concat(), &script));
        }
    }
}

/// Check that `run`, given the arguments of a timeout, answers three checks of
/// which the second takes longer than any timeout tried. A loaded host can
/// take a short time to start the command and read the script, which is then
/// the error `timeout`, so a longer time is tried after that.
fn answers_all(run: impl Fn(&[&str]) -> (Option<i32>, String, String)) {
    for seconds in ["1", "8", "64"] {
        let (code, stdout, stderr) = run(&["--timeout", seconds]);
        if stderr.starts_with("error[timeout]") && seconds != "64" {
            continue;
        }
        assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
        let answers: Vec<_> = stdout.lines().collect();
        assert!(["sat", "unknown"].contains(&answers[0]), "{stdout}");
        assert_eq!(answers[1..], ["unknown"; 2], "{stdout}");
        return;
    }
}

#[test]
fn smt_stops_a_writer_that_never_ends_at_its_timeout() {
    let (child, mut input, lines) = dialogue(&["--timeout", "1"]);
    let reader = std::thread::spawn(move || lines.iter().count());
    while input.write_all(b"(push 1)(check-sat)(pop 1)\n").is_ok() {}
    let (code, stderr) = ended(child);
    assert_eq!(code, Some(1));
    assert!(stderr.starts_with("error[timeout]"), "{stderr}");
    assert!(reader.join().unwrap() > 0);
}
