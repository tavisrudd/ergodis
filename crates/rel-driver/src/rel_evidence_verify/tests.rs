use super::{ensure_exact_source_facts, VerifyError};

#[test]
fn derived_source_relation_rejects_added_prepared_facts() {
    let expected = [3, 8];
    assert!(ensure_exact_source_facts(0, 2, "derived", 1, &expected, &expected).is_ok());

    let forged = [3, 8, 21];
    let error = ensure_exact_source_facts(0, 2, "derived", 1, &expected, &forged)
        .expect_err("a re-certified added fact must still fail source binding");
    assert!(matches!(
        &error,
        VerifyError::Record {
            kind: "Layer",
            index: 0,
            field,
            ..
        } if field == "SourceFacts"
    ));
    assert!(error.to_string().contains("derived"));
}
