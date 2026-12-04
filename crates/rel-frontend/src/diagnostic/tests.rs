use super::*;
use crate::{Limits, Workspace};

#[test]
fn semantic_arity_diagnostic_keeps_observed_and_expected_counts() {
    let source = b"def path(x, y) = edge(x, y)\ndef bad(x) = path(x)\n";
    let mut workspace = Workspace::new(Limits::default()).unwrap();
    let mut parsed = workspace.parse(source).unwrap();
    let failure = parsed.admit().unwrap_err();
    assert_eq!(failure.code, ErrorCode::ArityMismatch);
    assert_eq!((failure.found, failure.expected), (1, 2));
    let rendered = enrich_semantic(source, failure).render();
    assert!(rendered.contains("error[REL0402]"));
    assert!(rendered.contains("found 1 argument, expected 2"));
    assert_eq!(rendered.matches("the arity is fixed here").count(), 2);
}
