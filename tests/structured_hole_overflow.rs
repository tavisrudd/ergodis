use ergodis::structured_integer_set::{StructuredIntegerSet, StructuredSetBounds};

#[test]
fn hole_cancellation_does_not_overflow_the_exact_pair_count() {
    let set = StructuredIntegerSet::compile(
        -i64::MAX,
        i64::MAX,
        1,
        &[0],
        &[0],
        StructuredSetBounds {
            maximum_modulus: 1,
            maximum_holes: 1,
            maximum_span: u64::MAX,
        },
    )
    .unwrap();
    let attempt = std::panic::catch_unwind(|| set.sum_certificate(&set, 0));
    assert!(
        attempt.is_ok(),
        "inclusion-exclusion must not overflow before subtracting holes"
    );
    let certificate = attempt.unwrap();
    assert_eq!(certificate.pair_count, u64::MAX - 1);
    set.verify_sum_certificate(&set, certificate).unwrap();
}
