//! The examples of `docs/rules.md`, and the bundled documents, through the
//! `reachable` and `least-costs` commands.
use serde_json::{json, Value};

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
