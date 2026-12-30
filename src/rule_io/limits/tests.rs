//! `facts` and `admit` state the bounds of `unlisted::admit` again, so each is tried
//! at its largest accepted program and at the next one, on both.
use super::super::Carrier;
use super::*;
use ergodis_contract::rule_contract::{encode_source, parse_rules, Fact, Relation, SCHEMA};
use ergodis_contract::unlisted::MAX_BYTES;

/// A program over `labels` labels with the relations `r0`, `r1` and so on of
/// these numbers of arguments.
fn program(labels: u32, arities: &[u8], rules: &str) -> Program {
    let relation = |(index, &arity): (usize, &u8)| Relation {
        name: format!("r{index}"),
        arity,
        input: false,
    };
    Program {
        schema: SCHEMA.to_owned(),
        semiring: "bounded-min-plus-u32".to_owned(),
        stability: 0,
        domain: labels,
        relations: arities.iter().enumerate().map(relation).collect(),
        facts: Vec::new(),
        rules: parse_rules(rules).unwrap(),
        symmetries: Vec::new(),
    }
}

fn arities(ternary: usize, binary: usize, unary: usize, nullary: usize) -> Vec<u8> {
    let counted = [(3, ternary), (2, binary), (1, unary), (0, nullary)];
    let each = counted.map(|(arity, count)| vec![arity; count]);
    each.concat()
}

/// The rules of a program in which each has the same length, as text.
fn written(program: &Program) -> String {
    "r0() :- r1().\n".repeat(program.rules.len())
}

#[track_caller]
fn accepted(program: &Program) {
    checked(program).unwrap();
    unlisted::admit(program).unwrap();
}

#[track_caller]
fn refused(program: &Program, code: &str, message: &str) {
    let report = checked(program).unwrap_err();
    let found = &report.diagnostics[0];
    assert_eq!((found.code, found.message.as_str()), (code, message));
    assert!(unlisted::admit(program).is_err());
}

/// Both checks of the limits, with the facts as the document gives them.
fn checked(program: &Program) -> Result<(), Report> {
    let given = program.relations.iter().map(|relation| {
        let facts = program.facts.iter();
        let own = facts.filter(|fact| fact.relation == relation.name);
        let rows = own.map(|fact| Row {
            tuple: fact
                .tuple
                .iter()
                .map(|&n| Label::Integer(n.into()))
                .collect(),
            cost: Some(fact.cost),
        });
        (relation.name.clone(), rows.collect())
    });
    super::facts(program.facts.len() as u64, &given.collect::<Vec<_>>())?;
    admit(&written(program), program)
}

/// The help of the refusal of a program.
fn help(program: &Program) -> Option<String> {
    let report = checked(program).unwrap_err();
    report.diagnostics[0]
        .help
        .as_ref()
        .map(|help| help.text.clone())
}

#[test]
fn labels() {
    let unary = |labels| program(labels, &[1, 1], "r0(x) :- r1(x).");
    accepted(&unary(1024));
    let message = "there are 1025 labels, but a program can have at most 1024";
    refused(&unary(1025), "labels", message);
}

#[test]
fn relations() {
    let nullary = |count| program(1, &arities(0, 0, 0, count), "r0() :- r1().");
    accepted(&nullary(32));
    let message = "there are 33 relations, but a program can have at most 32";
    refused(&nullary(33), "relations", message);
}

#[test]
fn rules() {
    let text = |count| "r0() :- r1(). ".repeat(count);
    super::super::text::rules(&text(128), true, &[]).unwrap();
    accepted(&program(1, &[0, 0], &text(128)));
    assert!(super::super::text::rules(&text(129), true, &[]).is_err());
    let mut more = program(1, &[0, 0], &text(128));
    more.rules.push(more.rules[0].clone());
    assert!(unlisted::admit(&more).is_err());
}

#[test]
fn tuples() {
    // 1023 ** 2 + 2 * 1023 = 1048575
    let mut most = arities(0, 1, 2, 0);
    accepted(&program(1023, &most, "r1(x) :- r2(x)."));
    most.push(0);
    refused(
        &program(1023, &most, "r1(x) :- r2(x)."),
        "fact-space",
        "these relations could hold 1048576 tuples, but the solver allows 1048575",
    );
}

#[test]
fn choices_of_labels() {
    // 2 * 512 ** 3 = 268435456
    let rules = "r1(x) :- r0(x, y), r1(z). ".repeat(2);
    accepted(&program(512, &[2, 1], &rules));
    refused(
        &program(512, &[2, 1], &(rules + "r1(0) :- r1(0).")),
        "rule-work",
        "these rules apply to 268435457 choices of labels, but the solver allows 268435456",
    );
}

#[test]
fn facts() {
    let mut most = program(1, &[0, 0], "r0() :- r1().");
    let fact = Fact {
        relation: "r1".to_owned(),
        tuple: Vec::new(),
        cost: 0,
    };
    most.facts = vec![fact.clone(); 262_144];
    accepted(&most);
    most.facts.push(fact);
    let message = "there are 262145 facts, but a program can have at most 262144";
    refused(&most, "facts", message);
    assert_eq!(help(&most).unwrap(), "give each fact once");
    // 64 ** 3 = 262144 different facts of one relation, and one of the other.
    let mut different = program(64, &[3, 3], "r0(x, y, z) :- r1(x, y, z).");
    different.facts = (0..262_145)
        .map(|index| Fact {
            relation: format!("r{}", index >> 18),
            tuple: vec![index >> 12 & 63, index >> 6 & 63, index & 63],
            cost: 0,
        })
        .collect();
    refused(&different, "facts", message);
    assert_eq!(help(&different), None);
}

/// The most facts in their longest form, and the most rules and relations.
#[test]
fn every_program_within_the_limits_has_a_document_that_the_solver_reads() {
    let name = |index: usize| format!("r{index:063}");
    // 101 is the most labels with three arguments, so none has more digits.
    let mut longest = program(101, &arities(1, 0, 0, 31), "");
    for (index, relation) in longest.relations.iter_mut().enumerate() {
        relation.name = name(index);
    }
    let [x, y, z] = ["x", "y", "z"].map(|name| name.repeat(64));
    let wide = name(0);
    let rule = format!("{wide}({x}, {y}, {z}) :- {wide}({x}, {y}, {z}), {wide}({x}, {y}, {z}). ");
    longest.rules = parse_rules(&rule.repeat(128)).unwrap();
    longest.facts = vec![
        Fact {
            relation: wide,
            tuple: vec![100; 3],
            cost: u32::MAX - 1,
        };
        262_144
    ];
    accepted(&longest);
    assert!(encode_source(&longest).unwrap().len() <= MAX_BYTES);
}

/// The note and the help of a refusal. A program with one label fewer than
/// the help says fits too, and one more does not.
#[track_caller]
fn advice(labels: u32, arities: &[u8], rules: &str) -> (Option<String>, Option<String>) {
    let report = admit(rules, &program(labels, arities, rules)).unwrap_err();
    let found = report.diagnostics[0].clone();
    if let Some(help) = &found.help {
        let fitting: u32 = help.text.split(' ').next().unwrap().parse().unwrap();
        accepted(&program(fitting, arities, rules));
        assert!(unlisted::admit(&program(fitting + 1, arities, rules)).is_err());
    }
    (found.found, found.help.map(|help| help.text))
}

#[test]
fn the_help_gives_the_most_labels_that_fit() {
    let text = |text: &str| Some(text.to_owned());
    let closure = "r0(x, y) :- r1(x, y).\nr0(x, z) :- r0(x, y), r1(y, z).";
    let found = "700 labels, and the rule on line 2 has 3 variables";
    // 644 ** 3 + 644 ** 2 = 267504720, and 645 labels give 268752150.
    let expected = (text(found), text("644 labels fit these rules"));
    assert_eq!(advice(700, &[2, 2], closure), expected);
    // Above the limit on labels the same number fits, however many there are.
    let expected = (None, text("644 labels fit these rules"));
    assert_eq!(advice(1025, &[2, 2], closure), expected);
    assert_eq!(advice(u32::MAX, &[2, 2], closure), expected);
    // The message already gives 1024, which fits a rule of one variable.
    assert_eq!(advice(1025, &[1, 1], "r0(x) :- r1(x)."), (None, None));
    // 101 ** 3 + 101 = 1030402 tuples, and 102 ** 3 = 1061208
    let found = "\"r1\" has 3 arguments, and 200 labels give 200 x 200 x 200 tuples";
    let expected = (text(found), text("101 labels fit these rules"));
    assert_eq!(advice(200, &[1, 3], "r0(x) :- r1(x, y, z)."), expected);
    // 128 rules on one line: 128 ** 3 * 128 = 268435456
    let many = "r1(x) :- r0(x, y), r1(z). ".repeat(128);
    let found = "129 labels, and a rule on line 1 has 3 variables";
    let expected = (text(found), text("128 labels fit these rules"));
    assert_eq!(advice(129, &[2, 1], &many), expected);
}

#[test]
fn no_number_is_advised_below_the_labels_that_the_rules_name() {
    let named: String = (0..110)
        .map(|label| format!("r0({label}) :- r0({label}). "))
        .collect();
    let rules = format!("{named}r0(x) :- r1(x, y, z).");
    assert_eq!(advice(110, &[1, 3], &rules).1, None);
}

/// The size is counted before the rows are built, and is that of the rows.
#[test]
fn the_size_of_an_answer_is_that_of_its_json() {
    let labels = [1, 2, 3].map(|size| Label::Text("\"é".repeat(size)));
    let sizes = labels.each_ref().map(json_length);
    let relation = Relation {
        name: "r".to_owned(),
        arity: 2,
        input: false,
    };
    let none = u32::MAX;
    for (carrier, values) in [
        (Carrier::Boolean, [0, 0, 0, 0, 0, 0, 0, 0, 0]),
        (Carrier::Boolean, [0, 1, 0, 1, 1, 0, 0, 0, 1]),
        (Carrier::BoundedMinPlus, [none; 9]),
        (
            Carrier::BoundedMinPlus,
            [0, 9, none, 10, 99, 100, none, 1_000_000_000, none - 1],
        ),
    ] {
        let held = Held {
            relation: &relation,
            values: &values,
            domain: 3,
            carrier,
        };
        let rows = held.facts().map(|(position, cost)| Row {
            tuple: held
                .tuple(position)
                .map(|label| labels[label].clone())
                .collect(),
            cost,
        });
        let rows: Vec<Row> = rows.collect();
        assert_eq!(row_bytes(&held, &sizes), json_length(&rows));
    }
}

fn json_length(value: &impl serde::Serialize) -> u64 {
    serde_json::to_string(value).unwrap().len() as u64
}
