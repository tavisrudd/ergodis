use super::*;
use serde_json::{json, Value};

fn ask(request: Value) -> Value {
    let bytes = answer(request.to_string().as_bytes());
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
fn values_cross_the_boundary_as_exact_text() {
    let reply = ask(json!({ "select": {
        "problem": { "budget": 1, "groups": [[{ "cost": 1, "value": 9_007_199_254_740_993_i64 }]] },
        "check": true,
    }}));
    let selection = json!({
        "budget": 1, "values": ["9007199254740993"], "cost": 1, "choices": [0],
        "certificate_checked": true,
    });
    assert_eq!(reply, json!({ "answer": [selection] }));
}

#[test]
fn an_assignment_names_options_by_index() {
    let problem = json!({ "capacities": [2], "jobs": [[[3], [2]], [[1]], []] });
    let reply = ask(json!({ "assign": { "problem": problem, "max_work": null } }));
    let answer = &reply["answer"];
    // Either job fits alone, so only the count and the form are certain.
    assert_eq!(
        (&answer["assigned"], &answer["all_assigned"]),
        (&json!(1), &json!(false))
    );
    assert_eq!(answer["choices"].as_array().unwrap().len(), 3);
    assert!(answer["work"].is_u64());
}

#[test]
fn a_limit_is_a_report_with_its_number() {
    // Each capacity has room for one job of two units, but their sum has room
    // for three, so the problem is searched. The options of a job are tried in
    // ascending order of their loads, so the first takes the second capacity.
    let job = json!([[2, 0], [0, 2]]);
    let reply = ask(json!({ "assign": {
        "problem": { "capacities": [3, 3], "jobs": [job, job, job] },
        "max_work": 0,
    }}));
    let error = &reply["error"];
    assert_eq!(
        (&error["kind"], &error["value"]),
        (&json!("limit"), &json!(0))
    );
    let limit = &error["diagnostics"][0];
    assert_eq!(limit["code"], json!("max-work"));
    assert_eq!(limit["option"], json!("max_work"));
    let text = limit["text"].as_str().unwrap();
    assert!(text.starts_with("error[max-work]: stopped at {option}, 0;"));
    assert_eq!(reply["best"]["choices"], json!([1, 0, null]));
}

#[test]
fn a_mistake_in_a_problem_has_a_path() {
    let problem = json!({ "capacities": [5, 4], "jobs": [[[3, 0]], [[2]]] });
    let reply = ask(json!({ "assign": { "problem": problem, "max_work": null } }));
    let mistake = &reply["error"]["diagnostics"][0];
    assert_eq!(mistake["place"], json!({ "path": ["jobs", 1, 0] }));
    let message = "{0} has 1 load, but there are 2 capacities";
    assert_eq!(mistake["message"], json!(message));
}

#[test]
fn each_smt_response_ends_its_line() {
    let reply = ask(json!({ "smt": { "script": "(set-logic QF_UFLIA)(check-sat)(check-sat)" } }));
    assert_eq!(reply["answer"]["output"], json!("sat\nsat\n"));
}

#[test]
fn model_integers_are_decimal_text() {
    let script = "(declare-const x Int)(declare-const on Bool)(assert (= x 9007199254740993))
        (assert on)(check-sat)(assert (< x 0))(check-sat)(declare-const y Int)";
    let reply = ask(json!({ "smt": { "script": script } }));
    let model = json!({ "x": "9007199254740993", "on": true });
    let checks = json!([
        { "answer": "sat", "model": model, "certificate_checked": true },
        { "answer": "unsat", "certificate_checked": true },
    ]);
    let answer = json!({ "output": "sat\nunsat\n", "checks": checks });
    assert_eq!(reply, json!({ "answer": answer }));
}

#[test]
fn a_script_refused_part_way_keeps_its_earlier_answers() {
    let script = "(set-logic QF_UFLIA)(check-sat)(declare-const x Real)(check-sat)";
    let reply = ask(json!({ "smt": { "script": script } }));
    assert_eq!(reply["error"]["output"], json!("sat\n"));
    let mistake = &reply["error"]["diagnostics"][0];
    assert_eq!(mistake["code"], json!("unsupported-type"));
    assert_eq!(mistake["place"]["source"], json!("script"));
    let text = mistake["text"].as_str().unwrap();
    let first = "error[unsupported-type]: the type `Real` is not supported\n";
    assert!(text.starts_with(first) && text.contains("^^^^"), "{text}");
}

#[test]
fn rule_labels_keep_every_digit_as_text() {
    let problem = json!({ "rules": "p(x) :- e(x).", "facts": { "e": [[i64::MIN], [i64::MAX]] } });
    let reply = ask(json!({ "reachable": { "problem": problem, "support": false } }));
    let tuples = json!([["-9223372036854775808"], ["9223372036854775807"]]);
    let answer = &reply["answer"];
    assert_eq!(answer["relations"], json!({ "p": tuples, "e": tuples }));
    let labels = json!(["-9223372036854775808", "9223372036854775807"]);
    assert_eq!(
        (&answer["labels"], &answer["integer_labels"]),
        (&labels, &json!(true))
    );
    assert_eq!(answer["program"]["domain"], json!(2));
    let schema = "finite-boolean-certificate.v1";
    assert_eq!(answer["certificate"]["schema"], json!(schema));
}

#[test]
fn rule_costs_are_numbers_and_text_labels_are_marked() {
    let problem = json!({
        "rules": "p(x) :- e(x).", "facts": { "e": [{ "tuple": ["7"], "cost": 4294967294_u32 }] }
    });
    let reply = ask(json!({ "least_costs": { "problem": problem, "support": true } }));
    let rows = json!([{ "tuple": ["7"], "cost": 4294967294_u32 }]);
    let answer = &reply["answer"];
    assert_eq!(answer["relations"], json!({ "p": rows, "e": rows }));
    assert_eq!(answer["integer_labels"], json!(false));
    let schema = "finite-min-plus-support-certificate.v1";
    assert_eq!(answer["certificate"]["schema"], json!(schema));
}

#[test]
fn a_mistake_in_rules_is_a_report_with_its_place() {
    let problem = json!({ "rules": "p(x) :- e(x).\np(x) :- f(x).", "facts": { "e": [] } });
    let reply = ask(json!({ "reachable": { "problem": problem, "support": false } }));
    let error = &reply["error"];
    assert_eq!(error["kind"], json!("input"));
    let mistake = &error["diagnostics"][0];
    assert_eq!(mistake["code"], json!("unknown-relation"));
    assert_eq!(mistake["place"]["line"], json!(2));
    let text = "error[unknown-relation]: `f` has no facts and no rule derives it\n  \
        --> rules, line 2, column 9\n  |\n2 | p(x) :- f(x).\n  |         ^ always empty";
    assert_eq!(mistake["text"], json!(text));
}

#[test]
fn a_malformed_request_is_a_fault() {
    let reply = ask(json!({ "assign": { "problem": {} }, "more": 1 }));
    assert_eq!(reply["error"]["kind"], json!("fault"));
    assert_eq!(reply["error"]["diagnostics"][0]["code"], json!("internal"));
}

#[test]
fn the_exported_calls_pass_one_buffer_back_and_forth() {
    assert!(!reserve(2).is_null());
    let length = solve();
    let reply = BUFFER.with_borrow(|buffer| buffer.clone());
    assert_eq!(
        (length, reply.starts_with(b"{\"error\":")),
        (reply.len(), true)
    );
}

/// Applications of a function to numerals take the class that runs two
/// searches in turns. This test runs natively, where reading the clock
/// works, so it checks only the answers; the test of the same scripts in
/// `test/solve.test.mjs` runs the WebAssembly module, where a read of the
/// clock traps.
#[test]
fn functions_applied_to_numerals_are_satisfiable() {
    for script in [
        "(declare-fun f (Int) Int)(assert (= (f 1) 3))(check-sat)",
        "(declare-fun f (Int) Int)(assert (= (f 0) 0))(check-sat)",
        "(declare-fun f (Int) Int)(assert (> (f (+ 1 1)) 3))(check-sat)",
    ] {
        let reply = ask(json!({ "smt": { "script": script } }));
        assert_eq!(
            reply["answer"]["output"],
            json!("sat\n"),
            "{script}: {reply}"
        );
    }
}
