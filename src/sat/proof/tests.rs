//! The expected proofs come from an independent script, and CakePB accepted each of them.
use super::*;
use crate::sat::coloring;
use crate::sat::xor::{certify_parity, tests::cnf, tests::encode_xor, verify_parity, ParityLimits};
use ergodis_sat::cnf::Cnf;
use sha2::{Digest, Sha256};

fn proof(formula: &[u8]) -> String {
    let limits = ParityLimits::default();
    let formula = Cnf::parse(formula, limits.input_bytes).unwrap();
    let certificate = certify_parity(&formula, limits).unwrap().unwrap();
    verify_parity(&formula, &certificate, limits).unwrap();
    let mut text = Vec::new();
    write_parity(&certificate, &mut text).unwrap();
    String::from_utf8(text).unwrap()
}

/// All clauses over `width` variables: an even and an odd number of them is true.
fn both_parities(width: usize) -> Vec<u8> {
    let support: Vec<_> = (1..=width as u32).collect();
    let mut clauses = Vec::new();
    for odd in 0..2 {
        encode_xor(&support, odd, &mut clauses);
    }
    cnf(width, &clauses)
}

#[test]
fn a_constraint_of_each_width_and_parity_has_the_accepted_proof() {
    for (width, expected) in (1..).zip([
        include_str!("tests/width-1.pbp"),
        include_str!("tests/width-2.pbp"),
        include_str!("tests/width-3.pbp"),
        include_str!("tests/width-4.pbp"),
    ]) {
        assert_eq!(proof(&both_parities(width)), expected, "width {width}");
    }
    // The SHA-256 of the longer ones.
    for (width, expected) in (5..).zip([
        "7a35924986b93c963e8fb5320866ae71d3ff7a9cfd574dcd43dccb5b23d719ad",
        "9bc4e60345ee958da0c53ff28d0ef6368c3bdc25c0232dc43d6689c4f47999b5",
        "1f30a752d53af5e4e2fbb75a73440878d6429d594ead07b3f11f2fe819eacf34",
        "d06bfc294d04faf97af2ef16817957983ba7a74e3791a944a552ae6533561078",
    ]) {
        let found = format!("{:x}", Sha256::digest(proof(&both_parities(width))));
        assert_eq!(found, expected, "width {width}");
    }
}

/// Four constraints of different widths, whose clauses stand in no order among a tautology, a
/// repeated clause and a clause with a repeated literal.
#[test]
fn a_sum_of_several_constraints_has_the_accepted_proof() {
    let expected = include_str!("tests/mixed.pbp");
    assert_eq!(proof(include_bytes!("tests/mixed.cnf")), expected);
}

/// Three pigeons in two holes; and four clauses of up to three literals, in no order and of both
/// signs, where one colour has a single literal.
#[test]
fn a_clique_has_the_accepted_proof() {
    for (formula, expected) in [
        (
            include_bytes!("tests/pigeons.cnf").as_slice(),
            include_str!("tests/pigeons.pbp"),
        ),
        (
            include_bytes!("tests/clique.cnf"),
            include_str!("tests/clique.pbp"),
        ),
    ] {
        let formula = Cnf::parse(formula, formula.len()).unwrap();
        let certificate = pigeonhole::certify(&formula, coloring::Limits::default());
        let certificate = certificate.unwrap().unwrap();
        pigeonhole::verify(&formula, &certificate).unwrap();
        let mut text = Vec::new();
        write_clique(&certificate, &mut text).unwrap();
        assert_eq!(String::from_utf8(text).unwrap(), expected);
    }
}

#[test]
fn an_empty_clause_and_a_model_are_conclusions_without_steps() {
    for (formula, count, conclusion) in [
        ("p cnf 2 2\n1 0\n0\n", 2, "UNSAT : 2"),
        ("p cnf 2 2\n-1 0\n2 0\n", 2, "SAT : ~x1 x2"),
        ("p cnf 0 0\n", 0, "SAT :"),
    ] {
        let expected = format!(
            "pseudo-Boolean proof version 3.0\nf {count} ;\noutput NONE ;\n\
             conclusion {conclusion} ;\nend pseudo-Boolean proof ;\n"
        );
        assert_eq!(proof(formula.as_bytes()), expected);
    }
    // Values beyond the first 64 variables, all fixed by unit clauses.
    let sign = |variable: i32| if variable % 3 == 0 { 1 } else { -1 };
    let units: Vec<_> = (1..=130).map(|v| vec![v * sign(v)]).collect();
    let model: String = (1..=130)
        .map(|v| format!(" {}x{v}", if sign(v) == 1 { "" } else { "~" }))
        .collect();
    assert!(proof(&cnf(130, &units)).contains(&format!("\nconclusion SAT :{model} ;\n")));
}
