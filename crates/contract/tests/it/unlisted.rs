//! Admission of programs with more labels than `rule_contract::ground` takes,
//! where no other admission sees a mistake first.

use ergodis_contract::datalog::Slot;
use ergodis_contract::rule_contract::{
    decode_program as decode_small, parse_rules, Error, Fact, Program, Relation, SCHEMA,
};
use ergodis_contract::unlisted::{
    admit, decode_certificate, decode_program, decode_support_certificate, parse_program,
    PlacedAtom, MAX_BYTES, MAX_CERTIFICATE_BYTES,
};

/// Forty labels, with p of one argument, e of two and the input q of one.
fn program(rules: &str) -> Program {
    let relation = |(name, arity, input): (&str, u8, bool)| Relation {
        name: name.to_owned(),
        arity,
        input,
    };
    let relations = [("p", 1, false), ("e", 2, false), ("q", 1, true)];
    Program {
        schema: SCHEMA.to_owned(),
        semiring: "bounded-min-plus-u32".to_owned(),
        stability: 0,
        domain: 40,
        relations: relations.map(relation).to_vec(),
        facts: Vec::new(),
        rules: parse_rules(rules).unwrap(),
        symmetries: Vec::new(),
    }
}

#[track_caller]
fn refused(program: &Program, error: Error) {
    assert_eq!(admit(program).unwrap_err(), error);
}

/// p takes the slots 0 to 39, e 40 to 1639, q 1640 to 1679, and the unit 1680.
#[test]
fn atoms_are_placed_in_the_order_of_the_relations() {
    let equations = admit(&program("p(x) :- q(x). p(b) :- e(b, 39), q(a).")).unwrap();
    assert_eq!(equations.inputs().len(), 1681);
    // 40 products of the first rule and 40 * 40 of the second.
    assert_eq!(equations.products(), 1640);
    let [first, second] = equations.rules() else {
        panic!("two rules");
    };
    assert_eq!((first.first, first.variables), (0, 1));
    let unit = PlacedAtom {
        start: 1680,
        arity: 0,
        terms: [Slot::Constant(0); 3],
    };
    assert_eq!(first.right, unit);
    // The variables are ordered by name, so b is number 1.
    assert_eq!((second.first, second.variables), (40, 2));
    assert_eq!(
        (second.head.start, second.left.start, second.right.start),
        (0, 40, 1640)
    );
    assert_eq!(second.head.terms[0], Slot::Variable(1));
    assert_eq!(
        second.left.terms[..2],
        [Slot::Variable(1), Slot::Constant(39)]
    );
    assert_eq!(second.right.terms[0], Slot::Variable(0));
}

#[test]
fn a_constant_that_is_no_label_is_refused() {
    admit(&program("p(39) :- e(39, x), q(39).")).unwrap();
    for rule in [
        "p(40) :- q(x).",
        "p(x) :- e(x, 40).",
        "p(x) :- q(x), e(40, x).",
        "p(x) :- q(x), q(4294967295).",
    ] {
        refused(&program(rule), Error::Source);
    }
}

#[test]
fn a_wrong_number_of_arguments_is_refused() {
    for rule in [
        "p(x, x) :- q(x).",
        "p() :- q(x).",
        "p(x) :- e(x).",
        "p(x) :- q(x), e(x, x, x).",
        "p(x) :- q(x), q().",
    ] {
        refused(&program(rule), Error::Source);
    }
}

#[test]
fn a_fact_outside_its_relation_is_refused() {
    let with = |relation: &str, tuple: &[u32]| {
        let mut program = program("p(x) :- q(x).");
        program.facts.push(Fact {
            relation: relation.to_owned(),
            tuple: tuple.to_vec(),
            cost: 0,
        });
        program
    };
    // 1640 slots before q, and label 39.
    assert_eq!(admit(&with("q", &[39])).unwrap().inputs()[1679], 0);
    refused(&with("q", &[40]), Error::Source);
    refused(&with("q", &[0, 0]), Error::Source);
    refused(&with("e", &[0]), Error::Source);
    refused(&with("r", &[0]), Error::Source);
}

#[test]
fn a_rule_that_the_format_does_not_allow_is_refused() {
    refused(&program("q(x) :- p(x)."), Error::Source);
    refused(&program("p(y) :- q(x)."), Error::Source);
    refused(&program("p(x) :- r(x)."), Error::Source);
    refused(&program("p(x) :- e(x, y), e(z, w)."), Error::Budget);
}

/// The identity is a symmetry, but only a list of products could show that.
#[test]
fn a_declared_symmetry_is_refused() {
    let mut program = program("p(x) :- q(x).");
    program.symmetries = vec![(0..1681).collect()];
    refused(&program, Error::Budget);
}

/// White space is no document, so only the size gives the other error.
#[test]
fn a_document_one_byte_over_the_limit_is_refused_unread() {
    let blank = |length: usize| vec![b' '; length];
    assert_eq!(decode_program(&blank(MAX_BYTES)), Err(Error::Source));
    assert_eq!(decode_program(&blank(MAX_BYTES + 1)), Err(Error::Budget));
    let most = MAX_CERTIFICATE_BYTES;
    assert_eq!(decode_certificate(&blank(most)), Err(Error::Source));
    assert_eq!(decode_certificate(&blank(most + 1)), Err(Error::Budget));
    assert_eq!(
        decode_support_certificate(&blank(most + 1)),
        Err(Error::Budget)
    );
}

/// A document of more than 1048576 bytes, with this JSON for its symmetries.
fn large(symmetries: &str) -> Vec<u8> {
    let text = serde_json::to_string(&program("p(x) :- q(x).")).unwrap();
    let text = text.replace("\"symmetries\":[]", &format!("\"symmetries\":{symmetries}"));
    let mut bytes = text.into_bytes();
    bytes.resize(1_048_577, b' ');
    bytes
}

#[test]
fn a_large_document_is_read_like_a_small_one_but_for_its_bounds() {
    let small = &large("[]")[..1_048_576];
    assert_eq!(decode_small(small), decode_program(&large("[]")));
    // The rest is no JSON, so the reader stopped at the first item.
    let error = parse_program(&large("[[0], not JSON"))
        .unwrap_err()
        .to_string();
    let expected = "symmetries must be empty in a document of more than 1048576 bytes";
    assert!(error.starts_with(expected), "{error}");
}
