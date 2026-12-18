//! `admit` states the bounds of `ground` again, so each bound is tried at its
//! largest accepted program and at the next one, on both.
use super::*;
use ergodis_contract::rule_contract::{ground, parse_rules, Fact, Relation, SCHEMA};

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
    admit(&written(program), program).unwrap();
    ground(program).unwrap();
}

#[track_caller]
fn refused(program: &Program, code: &str, message: &str) {
    let report = admit(&written(program), program).unwrap_err();
    let found = &report.diagnostics[0];
    assert_eq!((found.code, found.message.as_str()), (code, message));
    assert!(ground(program).is_err());
}

/// The help of the refusal of a program.
fn help(program: &Program) -> Option<String> {
    let report = admit(&written(program), program).unwrap_err();
    report.diagnostics[0]
        .help
        .as_ref()
        .map(|help| help.text.clone())
}

#[test]
fn labels() {
    let unary = |labels| program(labels, &[1, 1], "r0(x) :- r1(x).");
    accepted(&unary(32));
    let message = "there are 33 labels, but a program can have at most 32";
    refused(&unary(33), "labels", message);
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
    assert!(ground(&more).is_err());
}

#[test]
fn tuples() {
    // 13 ** 3 + 11 * 13 ** 2 + 3 * 13 = 4095
    let mut most = arities(1, 11, 3, 0);
    accepted(&program(13, &most, "r12(x) :- r13(x)."));
    most.push(0);
    refused(
        &program(13, &most, "r12(x) :- r13(x)."),
        "fact-space",
        "these relations could hold 4096 tuples, but the solver allows 4095",
    );
}

#[test]
fn choices_of_labels() {
    // 19 * 15 ** 3 + 6 * 15 ** 2 + 4 * 15 + 1 = 65536
    let rules = [
        "r1(x) :- r0(x, y), r1(z). ".repeat(19),
        "r1(x) :- r0(x, y). ".repeat(6),
        "r1(x) :- r1(x). ".repeat(4),
        "r1(0) :- r1(0). ".to_owned(),
    ]
    .concat();
    accepted(&program(15, &[2, 1], &rules));
    refused(
        &program(15, &[2, 1], &(rules + "r1(0) :- r1(0).")),
        "rule-work",
        "these rules apply to 65537 choices of labels, but the solver allows 65536",
    );
}

#[test]
fn steps() {
    // 3 * 16 ** 2 + 15 * 16 + 14 = 1022 tuples, so 1024 steps for each choice
    // of labels, and 4 * 16 ** 3 * 1024 = 16777216.
    let relations = arities(0, 3, 15, 14);
    let rules = "r0(x, y) :- r1(x, y), r3(z). ".repeat(4);
    accepted(&program(16, &relations, &rules));
    refused(
        &program(16, &relations, &(rules + "r3(0) :- r3(0).")),
        "rule-work",
        "these rules need up to 16778240 steps, but the solver allows 16777216",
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
    // This many facts already pass the limit on bytes, in both.
    most.facts = vec![fact.clone(); 65536];
    assert_eq!(
        admit(&written(&most), &most).unwrap_err().diagnostics[0].code,
        "program-size"
    );
    assert!(ground(&most).is_err());
    most.facts.push(fact);
    let message = "there are 65537 facts, but a program can have at most 65536";
    refused(&most, "facts", message);
    assert_eq!(
        help(&most).unwrap(),
        "give each fact once, which leaves 1 fact"
    );
    // 32 ** 3 = 32768 different facts of each relation, of which none repeats.
    let mut different = program(32, &[3, 3, 3], "r0(x, y, z) :- r1(x, y, z), r2(x, y, z).");
    different.facts = (0..65537)
        .map(|index| Fact {
            relation: format!("r{}", index >> 15),
            tuple: vec![index >> 10 & 31, index >> 5 & 31, index & 31],
            cost: 0,
        })
        .collect();
    refused(&different, "facts", message);
    assert_eq!(help(&different), None);
}

#[test]
fn bytes() {
    let mut most = program(1, &[0, 0], "r0() :- r1().");
    let fact = |cost| Fact {
        relation: "r1".to_owned(),
        tuple: Vec::new(),
        cost,
    };
    let length = |program: &Program| encode_source(program).unwrap().len();
    most.facts.push(fact(0));
    let first = length(&most);
    most.facts.push(fact(0));
    let each = length(&most) - first;
    most.facts = vec![fact(0); 1 + (MAX_BYTES - first) / each];
    // A longer cost fills the rest, at most 9 bytes a fact.
    let mut rest = MAX_BYTES - length(&most);
    for fact in &mut most.facts {
        let digits = rest.min(9);
        fact.cost = if digits == 0 {
            0
        } else {
            10_u32.pow(digits as u32)
        };
        rest -= digits;
    }
    assert_eq!(length(&most), 1_048_576);
    accepted(&most);
    most.facts.last_mut().unwrap().cost = 10;
    refused(
        &most,
        "program-size",
        "the program document has 1048577 bytes, but the solver reads at most 1048576",
    );
    // The costs differ, but it is the same fact.
    assert_eq!(
        help(&most).unwrap(),
        "give each fact once, which leaves 1 fact"
    );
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
        assert!(ground(&program(fitting + 1, arities, rules)).is_err());
    }
    (found.found, found.help.map(|help| help.text))
}

#[test]
fn the_help_gives_the_most_labels_that_fit() {
    let text = |text: &str| Some(text.to_owned());
    let closure = "r0(x, y) :- r1(x, y).\nr0(x, z) :- r0(x, y), r1(y, z).";
    let found = "32 labels, and the rule on line 2 has 3 variables";
    // 24 ** 2 * 25 * (2 * 24 ** 2 + 2) = 16617600
    let expected = (text(found), text("24 labels fit these rules"));
    assert_eq!(advice(32, &[2, 2], closure), expected);
    // Above the limit on labels the same number fits, however many there are.
    let expected = (None, text("24 labels fit these rules"));
    assert_eq!(advice(33, &[2, 2], closure), expected);
    assert_eq!(advice(u32::MAX, &[2, 2], closure), expected);
    // The message already gives 32, which fits a rule of one variable.
    assert_eq!(advice(33, &[1, 1], "r0(x) :- r1(x)."), (None, None));
    // 15 ** 3 + 15 = 3390 tuples
    let found = "\"r1\" has 3 arguments, and 20 labels give 20 x 20 x 20 tuples";
    let expected = (text(found), text("15 labels fit these rules"));
    assert_eq!(advice(20, &[1, 3], "r0(x) :- r1(x, y, z)."), expected);
    // 128 rules on one line: 8 ** 3 * 128 = 65536
    let many = "r1(x) :- r0(x, y), r1(z). ".repeat(128);
    let found = "9 labels, and a rule on line 1 has 3 variables";
    let expected = (text(found), text("8 labels fit these rules"));
    assert_eq!(advice(9, &[2, 1], &many), expected);
}

#[test]
fn no_number_is_advised_below_the_labels_that_the_rules_name() {
    let named: String = (0..20)
        .map(|label| format!("r0({label}) :- r0({label}). "))
        .collect();
    let rules = format!("{named}r0(x) :- r1(x, y, z).");
    assert_eq!(advice(20, &[1, 3], &rules).1, None);
}

/// Fewer labels would not make the document smaller.
#[test]
fn no_number_is_advised_for_a_document_that_is_too_large() {
    let closure = "r0(x, y) :- r1(x, y).\nr0(x, z) :- r0(x, y), r1(y, z).";
    let mut large = program(25, &[2, 2], closure);
    let fact = Fact {
        relation: "r1".to_owned(),
        tuple: vec![0, 1],
        cost: 0,
    };
    large.facts = vec![fact; 33_000];
    let found = admit(closure, &large).unwrap_err().diagnostics[0].clone();
    assert_eq!((found.code, found.help), ("rule-work", None));
}
