//! The examples of `docs/rules.md`, and the bundled documents, through the
//! `reachable` and `least-costs` commands.
use serde_json::{json, Value};
use std::time::{Duration, Instant};

use crate::cli::{example, run_with_input};

fn relations(command: &str, document: &str) -> Value {
    let (code, stdout, stderr) = run_with_input(&[command], document);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    let answer: Value = serde_json::from_str(&stdout).unwrap();
    answer["relations"].clone()
}

#[test]
fn each_documented_command_gives_the_relations_shown_after_it() {
    let page = include_str!("../docs/rules.md");
    let mut tried = 0;
    for example in page.split("```sh\necho '").skip(1) {
        let (document, rest) = example.split_once("' | ergodis ").unwrap();
        let (command, rest) = rest.split_once('\n').unwrap();
        let (_, shown) = rest.split_once("```json\n").unwrap();
        let (shown, _) = shown.split_once("\n```").unwrap();
        let shown: Value = serde_json::from_str(shown).unwrap();
        assert_eq!(relations(command, document), shown);
        tried += 1;
    }
    assert_eq!(tried, 2);
}

#[test]
fn the_bundled_documents_have_answers() {
    let read = |name| std::fs::read_to_string(example(name)).unwrap();
    let path = relations("reachable", &read("reachable.json"))["path"].clone();
    assert_eq!(path, json!([["a", "b"], ["a", "c"], ["b", "c"]]));
    let dist = relations("least-costs", &read("least-costs.json"))["dist"].clone();
    let costs: Vec<_> = dist
        .as_array()
        .unwrap()
        .iter()
        .map(|row| &row["cost"])
        .collect();
    assert_eq!(costs, [0, 3, 1]);
}

/// The command prints 64-bit labels as plain digits, and the fields in order.
#[test]
fn the_printed_answer_keeps_large_labels_and_the_order_of_relations() {
    let document = r#"{"rules": "z(x) :- a(x).", "facts": {"a": [[9007199254740993]]}}"#;
    let (code, stdout, _) = run_with_input(&["reachable", "--support"], document);
    assert_eq!(code, Some(0));
    let compact: String = stdout.split_whitespace().collect();
    let start = r#"{"relations":{"z":[[9007199254740993]],"a":[[9007199254740993]]},"labels":[9007199254740993],"program":{"#;
    assert!(compact.starts_with(start), "{stdout}");
    assert!(stdout.contains("finite-boolean-support-certificate.v1"));
}

/// A dense graph with 500 nodes takes far longer than the timeout.
#[test]
fn a_timeout_stops_a_long_solve() {
    let pairs = (0..500).flat_map(|from| (0..500).map(move |to| [from, to]));
    let facts: Vec<_> = pairs.collect();
    let rules = "path(x, y) :- edge(x, y). path(x, z) :- path(x, y), path(y, z).";
    let document = json!({"rules": rules, "facts": {"edge": facts}}).to_string();
    let start = Instant::now();
    let (code, stdout, stderr) = run_with_input(&["reachable", "--timeout", "0.05"], document);
    assert!(start.elapsed() < Duration::from_secs(20));
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    let expected = "error[timeout]: stopped after the timeout of 0.05 seconds, before";
    assert!(stderr.starts_with(expected), "{stderr}");
}

#[test]
fn an_answer_within_the_timeout_is_the_same() {
    let document = std::fs::read_to_string(example("least-costs.json")).unwrap();
    let plain = run_with_input(&["least-costs"], &document);
    assert_eq!(plain.0, Some(0));
    let timed = run_with_input(&["least-costs", "--timeout", "600"], &document);
    assert_eq!(timed, plain);
    let mistake = r#"{"rules": "p(x)", "facts": {}}"#;
    let plain = run_with_input(&["reachable"], mistake);
    let timed = run_with_input(&["reachable", "--timeout", "600"], mistake);
    assert_eq!((timed, plain.0), (plain.clone(), Some(1)));
}
