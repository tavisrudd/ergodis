use ergodis_rules::fact_text::{parse, FactErrorKind};

#[test]
fn excessive_arity_is_refused_without_panicking() {
    for arity in [usize::MAX / 2, usize::MAX / 2 + 1, usize::MAX] {
        for threads in [1, 4] {
            let result = std::panic::catch_unwind(|| parse(b"1\n", arity, threads));
            assert!(
                result.is_ok(),
                "oversized arity must not panic during tuple-bound arithmetic"
            );
            let error = result.unwrap().unwrap_err();
            assert_eq!(error.kind, FactErrorKind::Columns);
            assert_eq!(error.line, 1);
            assert_eq!(error.arity, arity);
        }
    }
}

#[test]
fn supported_fact_arities_keep_flat_tuples_and_empty_input() {
    assert_eq!(parse(b"1\t2\n3\t4", 2, 1).unwrap(), [1, 2, 3, 4]);
    assert!(parse(b"", 0, 1).unwrap().is_empty());
    assert_eq!(
        parse(b"1\n", 0, 1).unwrap_err().kind,
        FactErrorKind::Columns
    );
}
