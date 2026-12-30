use super::*;
use ergodis_contract::unlisted::{decode_certificate, decode_program, decode_support_certificate};
use ergodis_report::{LimitValue, Place};
use ergodis_rules::certify::certify_json;
use ergodis_verify::unlisted;
use serde_json::json;

type Solve = fn(&[u8], bool) -> Result<RuleAnswer, RuleRefusal>;

/// The printed answer, after its program and certificate have passed the
/// checker again and given the same relations.
fn printed(solve: Solve, rules: &str, facts: &Value, support: bool) -> Value {
    let document = json!({"rules": rules, "facts": facts}).to_string();
    let answer = solve(document.as_bytes(), support).unwrap();
    let answer: Value = serde_json::to_value(&answer).unwrap();
    let program = decode_program(answer["program"].to_string().as_bytes()).unwrap();
    let certificate = answer["certificate"].to_string();
    let values = if support {
        let certificate = decode_support_certificate(certificate.as_bytes()).unwrap();
        unlisted::verify_support(&program, &certificate).unwrap();
        certificate.values
    } else {
        let certificate = decode_certificate(certificate.as_bytes()).unwrap();
        unlisted::verify(&program, &certificate).unwrap();
        certificate.values
    };
    let labels = answer["labels"].as_array().unwrap();
    let boolean = program.semiring == "boolean";
    let mut values = values.iter();
    let mut relations = serde_json::Map::new();
    for relation in &program.relations {
        // All tuples, the last label changing first.
        let mut tuples = vec![Vec::new()];
        for _ in 0..relation.arity {
            let longer = |tuple: Vec<u32>| {
                (0..program.domain).map(move |label| [&tuple[..], &[label]].concat())
            };
            tuples = tuples.into_iter().flat_map(longer).collect();
        }
        let mut rows = Vec::new();
        for tuple in tuples {
            let value = *values.next().unwrap();
            let tuple = || -> Vec<_> { tuple.iter().map(|&n| &labels[n as usize]).collect() };
            if boolean && value == 1 {
                rows.push(json!(tuple()));
            } else if !boolean && value != u32::MAX {
                rows.push(json!({"tuple": tuple(), "cost": value}));
            }
        }
        relations.insert(relation.name.clone(), rows.into());
    }
    assert_eq!(answer["relations"], Value::Object(relations));
    answer
}

/// Both kinds of certificate give exactly these relations.
#[track_caller]
fn check(solve: Solve, rules: &str, facts: Value, relations: Value) {
    for support in [false, true] {
        let answer = printed(solve, rules, &facts, support);
        assert_eq!(answer["relations"], relations);
    }
}

fn cost(tuple: Value, cost: u32) -> Value {
    json!({"tuple": tuple, "cost": cost})
}

const PATHS: &str = "path(x, y) :- edge(x, y). path(x, z) :- path(x, y), edge(y, z).";
const REACH: &str = "reach(y) :- reach(x), edge(x, y).";
const DIST: &str = "dist(y) :- dist(x), road(x, y).";

#[test]
fn text_labels_and_a_cycle() {
    check(
        reachable,
        PATHS,
        json!({"edge": [["a", "b"], ["b", "c"]]}),
        json!({"path": [["a", "b"], ["a", "c"], ["b", "c"]], "edge": [["a", "b"], ["b", "c"]]}),
    );
    check(
        reachable,
        PATHS,
        json!({"edge": [["b", "a"], ["a", "b"]]}),
        json!({
            "path": [["a", "a"], ["a", "b"], ["b", "a"], ["b", "b"]],
            "edge": [["a", "b"], ["b", "a"]],
        }),
    );
}

#[test]
fn integer_labels_at_both_ends_of_their_range() {
    let (low, high) = (i64::MIN, i64::MAX);
    check(
        reachable,
        PATHS,
        json!({"edge": [[high - 1, high], [low, high - 1]]}),
        json!({
            "path": [[low, high - 1], [low, high], [high - 1, high]],
            "edge": [[low, high - 1], [high - 1, high]],
        }),
    );
    check(
        least_costs,
        DIST,
        json!({"dist": [cost(json!([low]), 1)], "road": [cost(json!([low, high]), 2)]}),
        json!({
            "dist": [cost(json!([low]), 1), cost(json!([high]), 3)],
            "road": [cost(json!([low, high]), 2)],
        }),
    );
}

#[test]
fn labels_sort_as_numbers_or_as_text() {
    check(
        reachable,
        REACH,
        json!({"reach": [[9]], "edge": [[9, 10], [10, -1]]}),
        json!({"reach": [[-1], [9], [10]], "edge": [[9, 10], [10, -1]]}),
    );
    check(
        reachable,
        REACH,
        json!({"reach": [["9"]], "edge": [["9", "10"]]}),
        json!({"reach": [["10"], ["9"]], "edge": [["9", "10"]]}),
    );
}

#[test]
fn nothing_follows_from_empty_facts() {
    check(
        reachable,
        REACH,
        json!({"reach": [], "edge": [[1, 2]]}),
        json!({"reach": [], "edge": [[1, 2]]}),
    );
    for solve in [reachable as Solve, least_costs] {
        let answer = printed(solve, REACH, &json!({"reach": [], "edge": []}), false);
        assert_eq!(answer["relations"], json!({"reach": [], "edge": []}));
        assert_eq!(answer["labels"], json!([]));
    }
}

#[test]
fn a_relation_without_arguments_holds_or_not() {
    let rules = "found() :- path(x, x).";
    let path = json!([["a", "b"], ["b", "b"]]);
    check(
        reachable,
        rules,
        json!({"path": path}),
        json!({"found": [[]], "path": path}),
    );
    check(
        reachable,
        rules,
        json!({"path": [["a", "b"]]}),
        json!({"found": [], "path": [["a", "b"]]}),
    );
    // No label at all.
    check(
        least_costs,
        "found() :- start().",
        json!({"start": [cost(json!([]), 5)]}),
        json!({"found": [cost(json!([]), 5)], "start": [cost(json!([]), 5)]}),
    );
}

#[test]
fn integers_in_rules_are_labels() {
    check(
        reachable,
        "near(y) :- road(7, y). far(4294967295) :- road(x, 8).",
        json!({"road": [[7, 8], [8, 9]]}),
        json!({"near": [[8]], "road": [[7, 8], [8, 9]], "far": [[4_294_967_295_u32]]}),
    );
}

#[test]
fn three_arguments_keep_their_order() {
    check(
        reachable,
        "turned(z, x, y) :- link(x, y, z).",
        json!({"link": [["a", "b", "c"], ["c", "a", "a"]]}),
        json!({
            "turned": [["a", "c", "a"], ["c", "a", "b"]],
            "link": [["a", "b", "c"], ["c", "a", "a"]],
        }),
    );
    // 2 * 16 + 1 * 4 + 3 = 39
    assert_eq!(tuple_at(39, 3, 4).collect::<Vec<_>>(), [2, 1, 3]);
    assert_eq!(tuple_at(0, 0, 4).count(), 0);
}

#[test]
fn least_costs_take_the_cheaper_way_and_the_cheaper_fact() {
    let road = |from, to, price| cost(json!([from, to]), price);
    check(
        least_costs,
        DIST,
        json!({
            "dist": [cost(json!(["home"]), 0)],
            "road": [
                road("home", "mall", 5), road("home", "mall", 4), road("home", "park", 1),
                road("park", "mall", 2), road("mall", "home", 0), road("zoo", "home", 0),
            ],
        }),
        json!({
            "dist": [cost(json!(["home"]), 0), cost(json!(["mall"]), 3), cost(json!(["park"]), 1)],
            "road": [
                road("home", "mall", 4), road("home", "park", 1), road("mall", "home", 0),
                road("park", "mall", 2), road("zoo", "home", 0),
            ],
        }),
    );
}

#[test]
fn a_least_cost_past_the_largest_is_refused_and_never_absent() {
    let document = |last: u32, shortcut: bool| {
        let mut road = vec![cost(json!(["a", "b"]), 4_294_967_000)];
        road.push(cost(json!(["b", "c"]), last));
        if shortcut {
            road.push(cost(json!(["a", "c"]), 7));
        }
        json!({"dist": [cost(json!(["a"]), 0)], "road": road})
    };
    let costs = |facts| {
        let answer = printed(least_costs, DIST, &facts, false);
        answer["relations"]["dist"].clone()
    };
    let [a, b] = [cost(json!(["a"]), 0), cost(json!(["b"]), 4_294_967_000)];
    assert_eq!(
        costs(document(294, false)),
        json!([a, b, cost(json!(["c"]), 4_294_967_294)])
    );
    // A cheaper way keeps the costly one out of the answer.
    assert_eq!(
        costs(document(295, true)),
        json!([a, b, cost(json!(["c"]), 7)])
    );
    for support in [false, true] {
        for last in [295, 4_294_967_294] {
            let document = json!({"rules": DIST, "facts": document(last, false)}).to_string();
            let refusal = least_costs(document.as_bytes(), support).unwrap_err();
            let message = "the least cost of dist(\"c\") is more than 4294967294, \
                the most the solver can represent";
            assert_eq!(refusal.report.diagnostics[0].message, message);
            assert_eq!(refusal.report.diagnostics[0].code, "cost-total");
            // The value is the number the message names.
            assert_eq!(refusal.report.value, Some(LimitValue::Count(4_294_967_294)));
        }
    }
}

#[test]
fn answers_agree_with_a_plain_graph_search() {
    let mut state = 1_u64;
    let mut below = |bound: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 33) % bound
    };
    for _ in 0..40 {
        let count = 2 + below(5) as usize;
        // Labels in falling order, so that their numbers differ from the index.
        let label = |index: usize| json!(50 - 7 * index as i64);
        let roads: Vec<_> = (0..below(12))
            .map(|_| (below(count as u64), below(count as u64), below(9)))
            .map(|(from, to, price)| (from as usize, to as usize, price as u32))
            .collect();
        let mut best = vec![None; count];
        best[0] = Some(3);
        for _ in 0..count {
            for &(from, to, price) in &roads {
                if let Some(whole) = best[from].map(|cost| cost + price) {
                    best[to] = Some(best[to].map_or(whole, |held: u32| held.min(whole)));
                }
            }
        }
        let reached = |row: fn(Value, u32) -> Value| -> Vec<Value> {
            let found = best.iter().enumerate().rev();
            found
                .filter_map(|(index, cost)| Some(row(json!([label(index)]), (*cost)?)))
                .collect()
        };
        let priced = roads
            .iter()
            .map(|r| cost(json!([label(r.0), label(r.1)]), r.2));
        let facts =
            json!({"dist": [cost(json!([label(0)]), 3)], "road": priced.collect::<Vec<_>>()});
        let answer = printed(least_costs, DIST, &facts, false);
        assert_eq!(answer["relations"]["dist"], json!(reached(cost)));
        let plain: Vec<_> = roads
            .iter()
            .map(|r| json!([label(r.0), label(r.1)]))
            .collect();
        let facts = json!({"dist": [[label(0)]], "road": plain});
        let answer = printed(reachable, DIST, &facts, true);
        assert_eq!(
            answer["relations"]["dist"],
            json!(reached(|tuple, _| tuple))
        );
    }
}

/// A ring of 300 nodes, whose labels sort differently from their places in it.
#[test]
fn a_closure_over_a_few_hundred_labels() {
    let place = |node: usize| (node * 7) % 300;
    let label = |node: usize| format!("n{node:03}");
    let edges: Vec<_> = (0..300)
        .map(|step| [label(place(step)), label(place(step + 1))])
        .collect();
    // Node `7 * step mod 300` is at `step`, and 7 * 43 = 301.
    let step = |node: usize| (node * 43) % 300;
    let pairs = || (0..300).flat_map(|from| (0..300).map(move |to| (from, to)));
    let tuple = |(from, to)| json!([label(from), label(to)]);
    let answer = printed(reachable, PATHS, &json!({"edge": edges}), true);
    let all: Vec<_> = pairs().map(tuple).collect();
    assert_eq!(answer["relations"]["path"], json!(all));
    let priced: Vec<_> = edges.iter().map(|edge| cost(json!(edge), 3)).collect();
    let answer = printed(least_costs, PATHS, &json!({"edge": priced}), false);
    let costs = pairs().map(|(from, to)| {
        let steps = (299 + step(to) + 300 - step(from)) % 300 + 1;
        cost(tuple((from, to)), 3 * steps as u32)
    });
    assert_eq!(
        answer["relations"]["path"],
        json!(costs.collect::<Vec<_>>())
    );
}

/// The reader of mistakes finds one in every document the typed reader
/// refuses; otherwise the report would be a fault.
#[test]
fn both_readers_refuse_the_same_documents() {
    let odd = [
        "1",
        "-0",
        "-1",
        "1.0",
        "1e3",
        "9223372036854775808",
        "-9223372036854775809",
        "true",
        "null",
        "\"a\"",
        "\"\\ud800\"",
        "[]",
        "[[]]",
        "[1]",
        "[\"a\", 1]",
        "{}",
        "{\"e\": []}",
        "{\"\\ud800\": []}",
        "{\"tuple\": [1], \"cost\": 4294967295}",
        "{\"tuple\": [1], \"cost\": 1}",
        "{\"tuple\": [1]}",
        "{\"tuple\": 1, \"cost\": 1}",
        "{\"tuple\": [1], \"cost\": 1, \"cost\": 1}",
    ];
    let mut documents = Vec::new();
    for value in odd {
        documents.extend([
            value.to_owned(),
            format!("{{\"rules\": {value}, \"facts\": {{}}}}"),
            format!("{{\"rules\": \"p(x) :- e(x).\", \"facts\": {value}}}"),
            format!("{{\"rules\": \"p(x) :- e(x).\", \"facts\": {{\"e\": {value}}}}}"),
            format!("{{\"rules\": \"p(x) :- e(x).\", \"facts\": {{\"e\": [{value}]}}}}"),
            format!("{{\"rules\": \"p(x) :- e(x).\", \"facts\": {{\"e\": [[{value}]]}}}}"),
            format!("{{\"rules\": \"p(x) :- e(x).\", \"facts\": {{\"e\": [], \"e\": {value}}}}}"),
            format!("{{\"rules\": \"p(x) :- e(x).\", \"rules\": {value}, \"facts\": {{}}}}"),
        ]);
    }
    for document in &documents {
        for solve in [reachable as Solve, least_costs] {
            if let Err(refusal) = solve(document.as_bytes(), false) {
                assert_ne!(refusal.report.kind(), Kind::Fault, "{document}");
            }
        }
    }
}

/// The codes of the report for text labels, and the rules it marks.
fn refused(solve: Solve, rules: &str, facts: Value) -> Vec<(&'static str, String)> {
    let document = json!({"rules": rules, "facts": facts}).to_string();
    let report = solve(document.as_bytes(), false).unwrap_err().report;
    let place = |place: &Place| match place {
        Place::Span(span) => {
            let line = rules.split('\n').nth(span.line - 1).unwrap();
            let columns = span.column - 1..span.end_column - 1;
            line[columns].to_owned()
        }
        Place::Path { path } => serde_json::to_string(path).unwrap(),
    };
    let found = report.diagnostics.iter();
    found
        .map(|d| (d.code, d.place.as_ref().map_or(String::new(), place)))
        .collect()
}

#[test]
fn the_program_says_which_relations_only_have_facts() {
    let answer = printed(
        reachable,
        "p(x) :- e(x).",
        &json!({"e": [], "p": [[1]]}),
        false,
    );
    let relations = json!([
        {"name": "p", "arity": 1, "input": false},
        {"name": "e", "arity": 1, "input": true},
    ]);
    assert_eq!(answer["program"]["relations"], relations);
}

#[test]
fn a_refused_certificate_is_not_taken_for_another_failure() {
    let failure = |rejected, error| {
        let mut failure = certify_json(b"{}", false).unwrap_err();
        (failure.rejected, failure.error) = (rejected, error);
        unsolved(failure, &[]).diagnostics[0].code
    };
    let cost = || Error::CostLimit {
        relation: "p".to_owned(),
        tuple: Vec::new(),
    };
    assert_eq!(failure(true, Error::Binding), "answer-rejected");
    assert_eq!(failure(true, cost()), "answer-rejected");
    assert_eq!(failure(false, cost()), "cost-total");
    assert_eq!(failure(false, Error::Binding), "internal");
}

#[test]
fn a_cost_past_the_largest_names_the_fact_in_its_order() {
    let facts = json!({
        "e": [cost(json!(["a", "b"]), 4_294_967_294)], "f": [cost(json!(["a"]), 1)],
    });
    let document = json!({"rules": "p(x, y) :- e(x, y), f(x).", "facts": facts});
    let report = least_costs(document.to_string().as_bytes(), false)
        .unwrap_err()
        .report;
    let message = "the least cost of p(\"a\", \"b\") is more than 4294967294, \
        the most the solver can represent";
    assert_eq!(report.diagnostics[0].message, message);
}

#[test]
fn an_unknown_relation_is_reported_once() {
    let rules = "p(x) :- a(x).\nq(x) :- a(x).";
    let found = refused(reachable, rules, json!({}));
    assert_eq!(found, [("unknown-relation", "a".to_owned())]);
}

#[test]
fn an_integer_among_text_labels_comes_before_other_mistakes() {
    let rules = "p(x) :- e(x, 7).\nq(z) :- e(x, x).";
    let found = refused(reachable, rules, json!({"e": [["a", "b"]]}));
    assert_eq!(found, [("mixed-labels", "7".to_owned())]);
}

#[test]
fn a_given_fact_of_a_derived_relation_has_the_length_of_the_rules() {
    let facts = json!({"p": [["a", "b"]], "e": []});
    let found = refused(reachable, "p(x) :- e(x).", facts);
    assert_eq!(found, [("tuple-length", "[\"facts\",\"p\",0]".to_owned())]);
}

#[test]
fn every_unusable_rule_is_reported() {
    let rules = "p(z) :- e(x).\nq(x) :- e(x).\nr(w) :- e(x).";
    let found = refused(reachable, rules, json!({"e": []}));
    let marked: Vec<_> = found.iter().map(|(_, place)| place.as_str()).collect();
    assert_eq!(marked, ["z", "w"]);
}

#[test]
fn a_wrong_number_of_arguments_is_one_mistake() {
    let only = |rules: &str, marked: &str| {
        let found = refused(reachable, rules, json!({"e": []}));
        let found: Vec<_> = found.iter().map(|(_, place)| place.as_str()).collect();
        assert_eq!(found, [marked]);
    };
    only(
        "p(x) :- e(x, y, z, w).\nq(x) :- e(x, y).\nr(y) :- e(x, y).",
        "e(x, y, z, w)",
    );
    only("p(x, w) :- e(x).\nq(x) :- p(x).", "w");
    only(
        "p(x) :- e(x, y, y).\nq(x) :- e(x, x).\nr(x) :- e(x, x).",
        "e(x, x)",
    );
}

/// `rules-cert` reads a program that is as large as the command can print.
#[test]
fn the_printed_program_is_small_enough_to_check() {
    let name = "e".repeat(64);
    let facts = json!({&name: vec![["a"]; 50_000]});
    let document = json!({"rules": format!("p(x) :- {name}(x)."), "facts": facts});
    let answer = reachable(document.to_string().as_bytes(), false).unwrap();
    let printed = serde_json::to_string_pretty(&answer).unwrap();
    let line = printed
        .lines()
        .find_map(|line| line.trim().strip_prefix("\"program\": "));
    let program = line.unwrap().trim_end_matches(',');
    let certificate = certify_json(program.as_bytes(), false).unwrap();
    assert_eq!(certificate, answer.certificate);
}

/// Past the limit facts are read and counted, over all relations together.
#[test]
fn facts_past_the_limit_are_not_kept() {
    let half = vec![["a"]; 131_073];
    let document = json!({"p": half, "q": half}).to_string();
    let given: Given<Vec<Label>> = serde_json::from_str(&document).unwrap();
    let kept: Vec<usize> = given.relations.iter().map(|(_, rows)| rows.len()).collect();
    assert_eq!((given.count, kept), (262_146, vec![131_073, 131_071]));
    // A mistake there is still found.
    let mut facts = vec![json!(["a"]); 262_144];
    facts.push(json!("b"));
    let found = refused(reachable, "p(x) :- e(x).", json!({"e": facts}));
    assert_eq!(
        found,
        [("not-a-tuple", "[\"facts\",\"e\",262144]".to_owned())]
    );
}

/// 262200 facts name 262201 labels, of which those that are kept name 262145.
/// The rules of the second program take one label, so all the tuples are wrong,
/// but only 262144 of them are kept. The number of facts is the only true one.
#[test]
fn too_many_facts_are_refused_before_anything_in_them_is_counted() {
    let facts: Vec<_> = (0..262_200).map(|i| [i, i + 1]).collect();
    for rules in ["p(x) :- e(x, y).", "p(x) :- e(x)."] {
        let document = json!({"rules": rules, "facts": {"e": facts}}).to_string();
        let report = reachable(document.as_bytes(), false).unwrap_err().report;
        let text = "error[facts]: there are 262200 facts, but a program can have at most 262144";
        assert_eq!(report.to_string().trim_end(), text);
    }
}
