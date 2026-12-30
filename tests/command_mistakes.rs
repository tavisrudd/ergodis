//! What `compose`, `demo-app` and `rules-cert` say about a document whose
//! parts do not fit together.

use crate::cli::run_with_input;
use serde_json::{json, Value};

/// Change the value at a JSON pointer of `document`, or add a field there.
fn with(document: &Value, pointer: &str, value: Value) -> Value {
    let mut document = document.clone();
    match document.pointer_mut(pointer) {
        Some(place) => *place = value,
        None => {
            let (parent, field) = pointer.rsplit_once('/').unwrap();
            document.pointer_mut(parent).unwrap()[field] = value;
        }
    }
    document
}

/// Each change of the good `document` stops `command` with its own message.
fn check(command: &str, document: &Value, changes: &[(&str, Value, &str)]) {
    let (code, _, stderr) = run_with_input(&[command], document.to_string());
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{document}");
    for (pointer, value, message) in changes {
        let document = with(document, pointer, value.clone());
        let (code, stdout, stderr) = run_with_input(&[command], document.to_string());
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{document}");
        assert_eq!(stderr, format!("Error: {message}\n"), "{document}");
    }
}

fn matrix(rows: usize, cols: usize, data: &[u8]) -> Value {
    json!({"rows": rows, "cols": cols, "data": data})
}

#[test]
fn compose_names_the_matrix_that_does_not_fit() {
    let inner = json!({"rows": 1, "cols": 1, "entries": [
        {"label": matrix(1, 1, &[0]), "cost": 0}, {"label": matrix(1, 1, &[1]), "cost": 2}]});
    let good = json!({"prime": 3, "inner": inner, "target": matrix(1, 1, &[1]),
        "outer_blocks": [matrix(1, 1, &[1]), matrix(1, 1, &[2])]});
    check("compose", &good, &[
        ("/outer_blocks", json!([]), "outer_blocks is an empty list, but at least one block is needed"),
        ("/outer_blocks/1", matrix(1, 2, &[1, 1]),
         "outer_blocks[1] has 2 columns, but inner has 1 row; a block needs one column for each row of a label"),
        ("/outer_blocks/1", matrix(2, 1, &[1, 1]), "outer_blocks[1] has 2 rows, but outer_blocks[0] has 1"),
        ("/outer_blocks/1", matrix(1, 1, &[1, 2]),
         "outer_blocks[1] is 1 by 1, so its data needs 1 number, not 2"),
        ("/outer_blocks/1", matrix(1, 1, &[7]),
         "outer_blocks[1].data[0] is 7, but a number of this field must be below 3"),
        ("/target", matrix(2, 1, &[1, 1]),
         "target is 2 by 1, but it must be 1 by 1: the rows of an outer block by the columns of inner"),
        ("/inner/entries", json!([]),
         "inner.entries is an empty list, but a table needs the cost of at least one label"),
        ("/inner/entries/1/label", matrix(1, 2, &[0, 1]),
         "inner.entries[1].label is 1 by 2, but inner is 1 by 1"),
    ]);
    let targeted = with(
        &with(&good, "/target_inner", inner),
        "/target_block",
        json!(1),
    );
    check(
        "compose",
        &targeted,
        &[
            (
                "/target_block",
                json!(2),
                "target_block is 2, but there are 2 outer blocks, counted from 0",
            ),
            (
                "/target_inner/rows",
                json!(2),
                "target_inner is 2 by 1, but inner is 1 by 1",
            ),
        ],
    );
}

#[test]
fn a_repair_plan_names_the_task_that_can_never_run() {
    let task =
        |predecessors: u64, loads: &[u16]| json!({"predecessors": predecessors, "loads": loads});
    let good = json!({"kind": "repair-dag", "capacities": [2],
        "tasks": [task(0, &[1]), task(1, &[1]), task(2, &[1])]});
    check("demo-app", &good, &[
        ("/tasks/1", task(1, &[3]),
         "tasks[1].loads[0] is 3, but capacities[0] is 2, so the task never fits"),
        ("/tasks/1", task(1, &[1, 1]), "tasks[1] has 2 loads, but there is 1 capacity"),
        // Bit 3 names a fourth task.
        ("/tasks/1", task(8, &[1]), "tasks[1].predecessors is 8, which names task 3, \
         but the last task is 2; bit i of the number stands for task i"),
        ("/tasks/1", task(2, &[1]), "tasks[1] names itself as a predecessor"),
        // Task 2 waits for task 1, and now task 1 for task 2.
        ("/tasks/1", task(4, &[1]),
         "the predecessors form a cycle: task 1, which waits for 2, which waits for 1"),
        // Task 0 waits for 2, 2 for 1, and 1 for 0.
        ("/tasks/0", task(4, &[1]),
         "the predecessors form a cycle: task 0, which waits for 2, which waits for 1, which waits for 0"),
        ("/tasks", Value::from(vec![task(0, &[1]); 64]), "there are 64 tasks, but there can be at most 63"),
    ]);
}

#[test]
fn the_other_demo_models_name_the_field_that_does_not_fit() {
    let code = json!({"kind": "qc-ldpc", "check_groups": 1, "variable_groups": 2, "lift": 3,
        "shifts": [0, 1], "objective": "stopping", "size": 1});
    check(
        "demo-app",
        &code,
        &[
            ("/lift", json!(0), "lift is 0, but it must be 1 or more"),
            (
                "/shifts/1",
                json!(3),
                "shifts[1] is 3, but it must be below lift, which is 3",
            ),
            (
                "/shifts",
                json!([0]),
                "shifts has 1 item, but it needs 2, check_groups times variable_groups",
            ),
        ],
    );
    let vector = json!({"kind": "vector-repair", "field": {"kind": "prime", "order": 2},
        "generator": matrix(1, 2, &[1, 1]), "coordinate_nodes": [0, 1], "target": matrix(1, 1, &[1])});
    check(
        "demo-app",
        &vector,
        &[
            (
                "/coordinate_nodes",
                json!([0]),
                "coordinate_nodes has 1 item, but it needs 2, the columns of generator",
            ),
            (
                "/target",
                matrix(2, 1, &[1, 1]),
                "target has 2 rows, but generator has 1",
            ),
            (
                "/generator/data/1",
                json!(2),
                "generator.data[1] is 2, but a number of this field must be below 2",
            ),
        ],
    );
    let ceph = json!({"kind": "ceph-xor", "coordinate_count": 3, "target": 0, "unavailable": [0],
        "patterns": ["cDD"]});
    check(
        "demo-app",
        &ceph,
        &[
            (
                "/target",
                json!(3),
                "target is 3, but it must be below coordinate_count, which is 3",
            ),
            (
                "/unavailable/0",
                json!(5),
                "unavailable[0] is 5, but it must be below coordinate_count, which is 3",
            ),
            (
                "/patterns/0",
                json!("cD"),
                "patterns[0] has 2 characters, but coordinate_count is 3",
            ),
            (
                "/patterns/0",
                json!("cDx"),
                "patterns[0] has 'x' at position 2, but it can hold only 'c', 'D' and '_'",
            ),
            (
                "/patterns/0",
                json!("DDD"),
                "patterns[0] has the layer \"DDD\", but a layer has one 'c' and at least one 'D'",
            ),
        ],
    );
    // Each supports list needs one bit for each coordinate, of 128; the
    // compressed form that reliability uses has room for 256.
    let wide = |count: usize, exact: bool| {
        let mut wide = with(&ceph, "/coordinate_count", json!(count));
        wide["patterns"][0] = json!(format!("cDD{}", "_".repeat(count - 3)));
        with(&wide, "/exact_reliability", json!(exact))
    };
    for (most, exact) in [(128, false), (256, true)] {
        let message = format!("coordinate_count is 300, but it can be at most {most}");
        check(
            "demo-app",
            &wide(most, exact),
            &[("/coordinate_count", json!(300), &message)],
        );
    }
    let layered = json!({"kind": "ceph-xor", "coordinate_count": 3, "target": 0, "unavailable": [0],
        "layers": [{"parity": 0, "data": [1, 2]}]});
    check(
        "demo-app",
        &layered,
        &[(
            "/layers/0/data/1",
            json!(0),
            "layers[0] has coordinate 0 twice",
        )],
    );
    // Three shards on three nodes, of which any two give the third.
    let checkpoint = json!({"kind": "gpu-checkpoint", "data_shards": 2, "shard_nodes": [0, 1, 2],
        "node_racks": [0, 0, 0], "failed_shards": [2], "replacement_nodes": [2],
        "capacities": [1, 1, 2, 2, 0]});
    check(
        "demo-app",
        &checkpoint,
        &[
            (
                "/shard_nodes/1",
                json!(3),
                "shard_nodes[1] is 3, but it must be below the number of nodes, which is 3",
            ),
            (
                "/capacities",
                json!([1, 1, 2]),
                "capacities has 3 items, but it needs 5: one for each node, \
         one within a rack and one between racks",
            ),
            (
                "/replacement_nodes",
                json!([]),
                "replacement_nodes has 0 items, but it needs 1, the failed shards",
            ),
            (
                "/data_shards",
                json!(3),
                "data_shards is 3, but only 2 shards did not fail",
            ),
        ],
    );
}

#[test]
fn rules_cert_names_the_part_of_the_program_that_is_wrong() {
    let atom = |name: &str, terms: &[&str]| {
        let terms: Vec<_> = terms.iter().map(|name| json!({"variable": name})).collect();
        json!({"relation": name, "terms": terms})
    };
    // p(x) :- e(x), over the labels 0 and 1.
    let good = json!({
        "schema": "finite-min-plus-rules.v1", "semiring": "bounded-min-plus-u32",
        "stability": 0, "domain": 2, "symmetries": [],
        "relations": [{"name": "p", "arity": 1, "input": false}, {"name": "e", "arity": 1, "input": true}],
        "facts": [{"relation": "e", "tuple": [0], "cost": 2}],
        "rules": [{"head": atom("p", &["x"]), "body": [atom("e", &["x"])]}],
    });
    check(
        "rules-cert",
        &good,
        &[
            (
                "",
                json!({}),
                "the rule program is not valid: missing field `schema` at line 1 column 2",
            ),
            (
                "/schema",
                json!("rules"),
                "schema is \"rules\", but it must be \"finite-min-plus-rules.v1\"",
            ),
            (
                "/semiring",
                json!("max"),
                "semiring is \"max\", but it must be \"bounded-min-plus-u32\" or \"boolean\"",
            ),
            (
                "/semiring",
                json!("boolean"),
                "facts[0].cost is 2, but with \"boolean\" it must be 0 or 1",
            ),
            (
                "/domain",
                json!(1025),
                "domain is 1025, but it must be from 1 to 1024",
            ),
            (
                "/relations/1/name",
                json!("p"),
                "relations[1] declares \"p\" a second time",
            ),
            (
                "/facts/0/relation",
                json!("f"),
                "facts[0] uses \"f\", which relations does not declare",
            ),
            (
                "/facts/0/tuple",
                json!([0, 1]),
                "facts[0] has 2 arguments, but \"e\" has arity 1",
            ),
            (
                "/facts/0/tuple",
                json!([2]),
                "facts[0].tuple has the label 2, but a label must be below domain, which is 2",
            ),
            (
                "/rules/0/body",
                json!([]),
                "rules[0].body has 0 conditions, but a rule has 1 or 2",
            ),
            (
                "/rules/0/head",
                atom("e", &["x"]),
                "rules[0].head is \"e\", which has \"input\": true, so only facts can give it",
            ),
            (
                "/rules/0/head",
                atom("p", &["y"]),
                "rules[0].head has \"y\", but no condition gives it a value",
            ),
        ],
    );
    // What the JSON parser refuses is told without the names of Rust types.
    for (pointer, value, message) in [
        ("", json!([]), "invalid type: list, expected an object at line 1 column 2"),
        ("/relations/0", json!(3), "invalid type: integer `3`, expected an object at line 1 column "),
        ("/relations/0/arity", json!(300),
         "invalid value: integer `300`, expected an integer from 0 to 3 at line 1 column "),
        ("/facts/0/cost", json!(-1),
         "invalid value: integer `-1`, expected an integer from 0 to 4294967295 at line 1 column "),
        ("/facts", json!({}), "invalid type: map, expected a list at line 1 column "),
    ] {
        let document = with(&good, pointer, value);
        let (code, _, stderr) = run_with_input(&["rules-cert"], document.to_string());
        assert_eq!(code, Some(1), "{document}");
        let message = format!("Error: the rule program is not valid: {message}");
        assert!(stderr.starts_with(&message), "{document}: {stderr}");
    }
}

/// `p(x) :- e(x).` over `domain` labels, padded to at least `bytes` bytes.
fn copy_program(domain: u32, symmetries: &str, bytes: usize) -> String {
    let atom = |name: &str| json!({"relation": name, "terms": [{"variable": "x"}]});
    let program = json!({
        "schema": "finite-min-plus-rules.v1", "semiring": "boolean", "stability": 0,
        "domain": domain, "symmetries": "HERE", "facts": [],
        "relations": [{"name": "p", "arity": 1, "input": false}, {"name": "e", "arity": 1, "input": true}],
        "rules": [{"head": atom("p"), "body": [atom("e")]}],
    });
    let program = program.to_string().replace("\"HERE\"", symmetries);
    let padding = " ".repeat(bytes.saturating_sub(program.len()));
    program + &padding
}

#[test]
fn rules_cert_says_which_size_is_too_large() {
    let refused = |document: String, expected: &str| {
        let (code, stdout, stderr) = run_with_input(&["rules-cert"], document);
        assert_eq!((code, stdout.as_str()), (Some(1), ""));
        assert!(
            stderr.starts_with(&format!("Error: {expected}")),
            "{stderr}"
        );
    };
    // The identity on the 40 + 40 slots and the unit is a symmetry.
    let identity = json!([(0..81).collect::<Vec<_>>()]).to_string();
    assert_eq!(
        run_with_input(&["rules-cert"], copy_program(40, "[]", 0)).0,
        Some(0)
    );
    refused(
        copy_program(40, &identity, 0),
        "symmetries is not empty, but only a small program can declare them: at most 32 labels, \
         4095 possible tuples and 65536 choices of labels for the variables of its rules; larger \
         programs need an empty list\n",
    );
    let small = json!([(0..9).collect::<Vec<_>>()]).to_string();
    assert_eq!(
        run_with_input(&["rules-cert"], copy_program(4, &small, 0)).0,
        Some(0)
    );
    let nine = format!("[{}]", ["[0,1,2,3,4,5,6,7,8]"; 9].join(","));
    refused(
        copy_program(4, &nine, 0),
        "symmetries has 9 permutations, but it can have at most 8\n",
    );
    refused(
        copy_program(4, &small, 1_048_577),
        "the rule program is not valid: symmetries must be empty in a document of more than \
         1048576 bytes at line 1 column ",
    );
    refused(
        copy_program(4, "[]", 33_554_433),
        "the rule program has 33554433 bytes, but it can have at most 33554432\n",
    );
}
