//! Every error of `assign`, `select`, `sat`, `smt`, `reachable` and `least-costs`, as text and
//! as JSON, exactly as `fixtures/error_catalogue.txt` lists it, and the examples of
//! `docs/errors.md`.
use serde_json::{json, Value};

use crate::cli::run_with_input;

fn option(cost: i64, value: i64) -> Value {
    json!({"cost": cost, "value": value})
}

fn rules(text: &str, facts: Value) -> Value {
    json!({"rules": text, "facts": facts})
}

/// The documents and scripts too long to list in the fixture.
fn generated(name: &str) -> Vec<u8> {
    let table = |budget: u32, groups: i64, cost: fn(i64) -> i64| {
        let groups: Vec<_> = (0..groups).map(|i| json!([option(cost(i), 1)])).collect();
        json!({"budget": budget, "groups": groups})
    };
    let document = match name {
        "@byte-order-mark" => return "\u{feff}{\"capacities\": [1], \"jobs\": []}".into(),
        "@latin-1" => return b"{\"capacities\": [1], \"jobs\": [],\n \"caf\xe9\": 1}".into(),
        "@utf-16" => return b"\xff\xfe{\0}\0".into(),
        "@hidden-characters" => {
            let name = "\u{9b}\u{7f}\u{61c}{0}{option}";
            return format!("{{\"capacities\": [1], \"jobs\": [], \"{name}\": 1}}").into();
        }
        "@uneven" => json!({"capacities": [5, 4], "jobs": [vec![[1, 1, 1]; 41]]}),
        "@wrong-everywhere" => {
            let jobs: Vec<_> = (1..18).map(|load| json!([[-load]])).collect();
            json!({"capacities": [1], "jobs": jobs})
        }
        "@contended" => {
            let load = |i, j, k| (i * j + k) % 4 + i32::from(j == k);
            let jobs: Vec<Vec<_>> = (1..31)
                .map(|i| (1..6).map(|j| [0, 1, 2].map(|k| load(i, j, k))).collect())
                .collect();
            json!({"capacities": [20, 21, 22], "jobs": jobs})
        }
        "@wide-group" => json!({"budget": 5, "groups": [vec![option(1, 1); 256]]}),
        "@many-groups" => json!({"budget": 10, "groups": vec![[option(1, 1)]; 70_000]}),
        "@many-budgets" => {
            let budgets: Vec<_> = (0..3000).collect();
            json!({"budget": budgets, "groups": vec![[option(1, 1)]; 400]})
        }
        "@large-values" => json!({"budget": 5, "groups": vec![[option(1, 1 << 62)]; 3]}),
        "@busy-table" => table(1_900_000, 5000, |i| i % 911 + 997),
        "@wide-table" => table(6_000_000, 20, |i| 1_000_003 + i),
        "@large-proof" => {
            let mut groups = vec![vec![option(500_000, 1); 255]; 16];
            groups.push(vec![option(1, 1)]);
            json!({"budget": 2_097_151, "groups": groups})
        }
        "@nested" => return "(".repeat(1_100_000).into(),
        "@latin-1-script" => return b"(declare-const |caf\xe9| Int)".into(),
        "@many-arguments" => {
            let (types, values) = ("Int ".repeat(17), " 1".repeat(17));
            let declare = format!("(declare-fun h ({types}) Int)");
            return format!("{declare}\n(assert (= 1 (h{values})))\n(check-sat)").into();
        }
        "@many-distinct" => {
            let values: String = (0..9000).map(|i| format!(" {i}")).collect();
            return format!("(assert (distinct{values}))").into();
        }
        "@doubling" => {
            let mut script =
                String::from("(declare-fun f (Int) Int)\n(define-fun d0 ((v Int)) Int (f v))\n");
            for (i, step) in (1..40).map(|i: u32| (i, 3i64.pow(i))) {
                let last = format!("d{}", i - 1);
                let body = format!("(+ ({last} v) ({last} (+ v {step})))");
                script += &format!("(define-fun d{i} ((v Int)) Int {body})\n");
            }
            return (script + "(assert (= (d39 1) 0))").into();
        }
        "@1025-labels" => {
            let facts: Vec<_> = (0..1025).map(|label| [label]).collect();
            rules("p(x) :- e(x).", json!({"e": facts}))
        }
        "@2000-labels" => {
            let facts: Vec<_> = (0..1999).map(|label| [label, label + 1]).collect();
            let text = "path(x, y) :- edge(x, y).\npath(x, z) :- path(x, y), edge(y, z).";
            rules(text, json!({"edge": facts}))
        }
        "@33-relations" => {
            let text: String = (1..33).map(|i| format!("p(x) :- e{i}(x). ")).collect();
            let facts = (1..33).map(|i| (format!("e{i}"), json!([])));
            rules(&text, Value::Object(facts.collect()))
        }
        "@262145-facts" => {
            let fact = json!({"tuple": ["a"], "cost": 1});
            rules("p(x) :- e(x).", json!({"e": vec![fact; 262_145]}))
        }
        "@repeated-facts" => {
            let facts: Vec<_> = (0..262_145).map(|i| [i % 20, (i + 1) % 20]).collect();
            rules("p(x) :- e(x, y).", json!({"e": facts}))
        }
        "@wide-relation" => {
            let facts: Vec<_> = (0..200).map(|label| [label; 3]).collect();
            rules("p(x) :- link(x, y, z).", json!({"link": facts}))
        }
        "@closure" => {
            let facts: Vec<_> = (0..699).map(|label| [label, label + 1]).collect();
            let text = "path(x, y) :- edge(x, y).\npath(x, z) :- path(x, y), edge(y, z).";
            rules(text, json!({"edge": facts}))
        }
        "@many-choices" => {
            let facts: Vec<_> = (0..239).map(|label| [label, label + 1]).collect();
            let text = "p(x) :- e(x, y), p(z). ".repeat(20);
            rules(&text, json!({"e": facts}))
        }
        "@long-labels" => {
            // 17 labels of 500000 characters, or 500002 bytes in JSON.
            let label = |node: usize| format!("{}{:02}", "x".repeat(499_998), node % 17);
            let facts: Vec<_> = (0..17).map(|node| [label(node), label(node + 1)]).collect();
            let text = "path(x, y) :- edge(x, y).\npath(x, z) :- path(x, y), edge(y, z).";
            // path has 17 * 17 facts and edge 17, each of 2 * 500002 + 4 bytes
            // with its brackets and commas. With the bracket that opens each
            // list, and the labels once more, that is 314502484 bytes.
            rules(text, json!({"edge": facts}))
        }
        "@long-rules" => rules(&" ".repeat((1 << 20) + 1), json!({})),
        "@129-rules" => rules(&"p(x) :- e(x). ".repeat(129), json!({"e": []})),
        other => panic!("no document is named {other}"),
    };
    document.to_string().into()
}

#[test]
fn every_catalogue_entry_prints_its_exact_text_and_json() {
    let catalogue = include_str!("fixtures/error_catalogue.txt");
    let entries: Vec<&str> = catalogue.split("=== ").skip(1).collect();
    assert!(!entries.is_empty());
    for entry in entries {
        let (request, report) = entry.split_once("\n--- text\n").unwrap();
        if request.starts_with("assign --threads 5000") && !cfg!(feature = "parallel") {
            continue; // Without that feature, two threads are already too many.
        }
        let (text, json) = report.split_once("\n--- json\n").unwrap();
        // A stopped assign prints its best plan on standard output, and a
        // stopped check of a selection its answers.
        let (json, plan) = match json.split_once("\n--- stdout\n") {
            Some((json, plan)) => (json, Some(format!("{}\n", plan.trim_end()))),
            None => (json, None),
        };
        let (command, document) = request.split_once('\n').unwrap();
        let document = match document.starts_with('@') {
            true => generated(document),
            false => document.into(),
        };
        let arguments: Vec<&str> = command.split(' ').collect();
        let json = json.trim_end();
        let data: Value = serde_json::from_str(json).unwrap();
        // What a script printed before its mistake stays on standard output.
        let printed = plan.unwrap_or_else(|| data["output"].as_str().unwrap().to_owned());
        let expect = |arguments: &[&str], report: &str| {
            let (code, stdout, stderr) = run_with_input(arguments, &document);
            assert_eq!(
                (code, stdout.as_str()),
                (Some(1), printed.as_str()),
                "{request}"
            );
            // The recorded plan is checked apart from the program: its
            // count matches the message, and it fits the capacities.
            if let Some(jobs) = best_plan_jobs(&data) {
                assert_best_plan(&document, &stdout, jobs);
            }
            assert_eq!(stderr.trim_end_matches('\n'), report, "{request}");
        };
        expect(&arguments, text);
        assert!(json.chars().all(|c| !c.is_control()), "{request}");
        expect(
            &[&arguments[..], &["--error-format", "json"]].concat(),
            json,
        );
    }
}

/// The number of jobs a stopped `assign` says its best plan assigns.
fn best_plan_jobs(report: &Value) -> Option<u64> {
    let message = report["diagnostics"][0]["message"].as_str()?;
    let (_, rest) = message.split_once("the best plan found assigns ")?;
    rest.split(' ').next()?.parse().ok()
}

/// The printed best plan assigns `jobs` jobs, each by one of its options,
/// within the capacities of `document`.
fn assert_best_plan(document: &[u8], printed: &str, jobs: u64) {
    let input: Value = serde_json::from_slice(document).unwrap();
    let plan: Value = serde_json::from_str(printed).unwrap();
    let capacities = input["capacities"].as_array().unwrap();
    let mut totals = vec![0; capacities.len()];
    let mut assigned = 0;
    for (job, choice) in plan["choices"].as_array().unwrap().iter().enumerate() {
        let Some(option) = choice.as_u64() else {
            continue;
        };
        assigned += 1;
        let loads = input["jobs"][job][option as usize].as_array().unwrap();
        for (total, load) in totals.iter_mut().zip(loads) {
            *total += load.as_u64().unwrap();
        }
    }
    assert_eq!((assigned, plan["assigned"].as_u64()), (jobs, Some(jobs)));
    for (total, capacity) in totals.iter().zip(capacities) {
        assert!(*total <= capacity.as_u64().unwrap(), "{printed}");
    }
}

#[test]
fn an_unreadable_file_is_reported_like_any_mistake() {
    for command in ["assign", "select", "sat", "smt", "reachable", "least-costs"] {
        let arguments = [command, "--input", "/no/such/file", "--error-format=json"];
        let (code, stdout, stderr) = run_with_input(&arguments, "");
        assert_eq!((code, stdout.as_str()), (Some(1), ""));
        let report: Value = serde_json::from_str(&stderr).unwrap();
        assert_eq!(report["diagnostics"][0]["code"], "unreadable-input");
        let message = report["diagnostics"][0]["message"].as_str().unwrap();
        assert!(message.contains("/no/such/file"), "{message}");
    }
}

#[test]
fn an_error_of_smt_comes_after_its_timing_and_work_lines() {
    let script = "(check-sat)\n(get-value (x))";
    let arguments = ["smt", "--check-time", "--work", "--error-format=json"];
    let (code, stdout, stderr) = run_with_input(&arguments, script);
    assert_eq!((code, stdout.as_str()), (Some(1), "sat\n"));
    let lines: Vec<_> = stderr.lines().collect();
    let [times, work, report] = lines[..] else {
        panic!("{stderr}");
    };
    assert!(times.starts_with("solve_ns=") && work.starts_with("decisions="));
    let report: Value = serde_json::from_str(report).unwrap();
    assert_eq!(report["output"], "sat\n");
    assert_eq!(report["diagnostics"][0]["code"], "unsupported-command");
}

/// The codes `docs/errors.md` describes, each with the text of its section.
fn documented_codes() -> Vec<(&'static str, &'static str)> {
    include_str!("../docs/errors.md")
        .split("\n### `")
        .skip(1)
        .map(|section| section.split_once("`\n").unwrap())
        .collect()
}

#[test]
fn the_page_of_codes_describes_each_code_once() {
    let documented: Vec<_> = documented_codes().iter().map(|(code, _)| *code).collect();
    let mut distinct = documented.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), documented.len());
    for line in include_str!("fixtures/error_catalogue.txt").lines() {
        let Some(rest) = line.strip_prefix("error[") else {
            continue;
        };
        let (code, _) = rest.split_once(']').unwrap();
        assert!(documented.contains(&code), "{code} is not described");
    }
}

#[test]
fn documented_examples_fail_with_their_code_and_work_once_corrected() {
    let mut tried = 0;
    for (code, section) in documented_codes() {
        if code == "threads" && !cfg!(feature = "parallel") {
            continue; // Without that feature, two threads are already too many.
        }
        let examples: Vec<_> = section
            .lines()
            .filter_map(|line| line.strip_prefix("echo '"))
            .map(|line| line.split_once("' | ergodis ").unwrap())
            .collect();
        let [wrong, corrected] = examples[..] else {
            assert!(
                examples.is_empty(),
                "{code} needs a wrong and a right example"
            );
            continue;
        };
        let run = |(document, command): (&str, &str)| {
            run_with_input(&command.split(' ').collect::<Vec<_>>(), document)
        };
        let (status, _, stderr) = run(wrong);
        assert_eq!(status, Some(1), "{code}");
        assert!(stderr.starts_with(&format!("error[{code}]: ")), "{stderr}");
        let (status, _, stderr) = run(corrected);
        assert_eq!((status, stderr.as_str()), (Some(0), ""), "{code}");
        tried += 1;
    }
    assert!(tried > 0);
}
