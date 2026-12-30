//! `ergodis smt` under a limit on its address space answers every check.

use std::fmt::Write as _;
use std::io::Write as _;
use std::process::{Command, Stdio};

/// An easy check, then one whose simplex tableau reserves about 100 MB: 300
/// inequalities of three terms each. Both are satisfiable.
fn script() -> String {
    let mut text = String::from("(declare-const a Int)(assert (> a 3))(check-sat)\n");
    for i in 0..300 {
        writeln!(text, "(declare-const x{i} Int)").unwrap();
    }
    for i in 0..300 {
        let (j, k) = ((i + 1) % 300, (7 * i + 3) % 300);
        writeln!(text, "(assert (<= (+ x{i} x{j} x{k}) {}))", i % 5).unwrap();
    }
    text + "(check-sat)\n"
}

/// `ergodis smt` on [`script`] with at most `kib` KiB of address space: its
/// status, or `None` when a signal ended it, and its two outputs. It writes
/// no core dump.
fn smt_within(kib: &str) -> (Option<i32>, String, String) {
    let mut child = Command::new("sh")
        .args(["-c", "ulimit -c 0; ulimit -v \"$1\"; shift; exec \"$@\""])
        .args(["sh", kib, env!("CARGO_BIN_EXE_ergodis"), "smt"])
        .args(["--format", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    // A command that stops early does not read it all.
    let _ = input.write_all(script().as_bytes());
    drop(input);
    let output = child.wait_with_output().unwrap();
    (
        output.status.code(),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

#[test]
fn a_check_too_large_for_the_address_space_answers_unknown() {
    let (status, out, err) = smt_within("120000");
    assert_eq!((status, err.as_str()), (Some(0), ""), "{out}");
    let answer: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(answer["output"], "sat\nunknown\n");
    assert_eq!(answer["checks"][0]["answer"], "sat");
    assert_eq!(answer["checks"][1]["reason"], "memory");
}

#[test]
fn the_same_check_is_decided_without_the_limit() {
    let (status, out, err) = smt_within("unlimited");
    assert_eq!((status, err.as_str()), (Some(0), ""), "{out}");
    let answer: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(answer["output"], "sat\nsat\n");
}
