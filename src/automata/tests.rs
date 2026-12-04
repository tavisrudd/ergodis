use super::*;
use crate::observational::{compile_observational_with_policy, CertificatePolicy};
use std::io::Cursor;

#[test]
fn explicit_partial_dfa_compiles_to_myhill_nerode_quotient() {
    let source = b"@NFA-explicit\n%Alphabet-auto\n%Initial q0\n%Final q2\nq0 a q1\nq1 a q2\nq2 a q2\nq0 b q0\nq1 b q0\n";
    let dfa = ExplicitMataDfa::parse(Cursor::new(source)).unwrap();
    assert_eq!(dfa.original_state_count(), 3);
    assert_eq!(dfa.state_count(), 4);
    assert!(dfa.added_rejecting_sink());
    assert_eq!(dfa.symbols().len(), 2);
    let compiled =
        compile_observational_with_policy(dfa.presentation(), CertificatePolicy::SplitTranscript)
            .unwrap();
    assert_eq!(compiled.class_ranges()[0].len, 4);
}

#[test]
fn explicit_parser_rejects_nondeterminism() {
    let source = b"@NFA-explicit\n%Initial q0\nq0 a q0\nq0 a q1\n";
    assert!(matches!(
        ExplicitMataDfa::parse(Cursor::new(source)),
        Err(ExplicitMataError::Nondeterministic)
    ));
}
