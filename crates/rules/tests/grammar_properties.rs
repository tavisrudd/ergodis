//! Totality and round-trip properties of the adapter rule grammar.
//!
//! The existing round trip in `properties.rs` only ever feeds the parser text it
//! rendered from an already admitted program, so it never sees a malformed byte.
//! Here the parser is driven by arbitrary strings, by near-Datalog fragment
//! soup, by well-formed sources with arbitrary padding and leading zeros, and by
//! single-fragment corruptions of those. It must terminate with a status on
//! every input, and every source it accepts must survive rendering and
//! re-parsing unchanged.

use ergodis_contract::rule_contract::{self as contract, Atom, Rule, Term};
use proptest::prelude::*;

/// Render one atom in the adapter grammar.
fn render_atom(atom: &Atom) -> String {
    let terms: Vec<String> = atom
        .terms
        .iter()
        .map(|term| match term {
            Term::Variable(name) => name.clone(),
            Term::Constant(value) => value.to_string(),
        })
        .collect();
    format!("{}({})", atom.relation, terms.join(", "))
}

/// Render a rule list back into the grammar `parse_rules` accepts.
fn render(rules: &[Rule]) -> String {
    rules
        .iter()
        .map(|rule| {
            let body: Vec<String> = rule.body.iter().map(render_atom).collect();
            format!("{} :- {}.\n", render_atom(&rule.head), body.join(", "))
        })
        .collect()
}

/// One lexical fragment of a near-Datalog source: identifiers, unsigned
/// decimals, the grammar's punctuation, and occasional multi-byte UTF-8 that
/// must not be able to split a byte index inside the parser.
fn fragment() -> impl Strategy<Value = String> {
    prop_oneof![
        8 => "[a-zA-Z][a-zA-Z0-9_]{0,5}",
        5 => "[0-9]{1,6}",
        4 => Just("(".to_owned()),
        4 => Just(")".to_owned()),
        4 => Just(",".to_owned()),
        5 => Just(":-".to_owned()),
        5 => Just(".".to_owned()),
        3 => Just(" ".to_owned()),
        2 => Just("\n".to_owned()),
        1 => Just("-".to_owned()),
        1 => Just(":".to_owned()),
        1 => prop_oneof![Just("é"), Just("λ"), Just("→"), Just("𝔽")].prop_map(str::to_owned),
    ]
}

/// Padding that the grammar must ignore: the parser trims around every token.
fn gap() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => Just(String::new()),
        4 => Just(" ".to_owned()),
        1 => Just("  ".to_owned()),
        1 => Just("\n".to_owned()),
        1 => Just("\t".to_owned()),
    ]
}

/// One well-formed atom with arbitrary internal padding. Leading zeros and
/// padded arguments are deliberate: they are accepted but not fixed points of
/// the renderer, so the round trip has to normalize them on the first parse.
fn atom_text() -> impl Strategy<Value = String> {
    (
        "[a-zA-Z][a-zA-Z0-9_]{0,4}",
        proptest::collection::vec(
            prop_oneof![
                3 => "[a-zA-Z][a-zA-Z0-9_]{0,3}",
                2 => "0{0,2}[0-9]{1,3}",
            ],
            0..4,
        ),
        gap(),
        gap(),
    )
        .prop_map(|(name, args, before, after)| {
            let padded: Vec<String> = args
                .iter()
                .map(|arg| format!("{before}{arg}{after}"))
                .collect();
            format!("{name}({})", padded.join(","))
        })
}

/// A syntactically well-formed rule list in the adapter grammar.
fn well_formed() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        (
            atom_text(),
            proptest::collection::vec(atom_text(), 1..3),
            gap(),
        )
            .prop_map(|(head, body, pad)| {
                format!("{head}{pad}:-{}{pad}.", body.join(&format!("{pad},")))
            }),
        0..4,
    )
    .prop_map(|rules| rules.join("\n"))
}

/// One single-character corruption of an otherwise well-formed source.
fn corrupted() -> impl Strategy<Value = String> {
    (well_formed(), any::<prop::sample::Index>(), fragment()).prop_map(|(text, at, patch)| {
        if text.is_empty() {
            return patch;
        }
        let mut cut = at.index(text.len());
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}{patch}{}", &text[..cut], &text[cut..])
    })
}

/// Arbitrary bytes, fragment soup near the grammar, well-formed sources, and
/// well-formed sources with one fragment spliced in at a random position.
fn source() -> impl Strategy<Value = String> {
    prop_oneof![
        2 => any::<String>(),
        3 => proptest::collection::vec(fragment(), 0..24).prop_map(|parts| parts.concat()),
        3 => well_formed(),
        3 => corrupted(),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    /// `parse_rules` is total on `&str`, and `render` is a right inverse of it:
    /// re-parsing the rendered form of an accepted source yields the same rules,
    /// and rendering those again is a fixed point.
    #[test]
    fn parse_rules_is_total_and_idempotent(source in source()) {
        // A panic here fails the property: totality is the first half of it.
        let Ok(rules) = contract::parse_rules(&source) else {
            return Ok(());
        };
        let text = render(&rules);
        match contract::parse_rules(&text) {
            Ok(again) => {
                prop_assert_eq!(&again, &rules);
                prop_assert_eq!(render(&again), text);
            }
            Err(error) => {
                prop_assert!(false, "rendered form {text:?} was rejected: {error:?}");
            }
        }
    }
}
