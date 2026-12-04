use ergodis_contract::{composition_graph::ProductRule, support, weight::Boolean};

#[test]
fn malformed_product_endpoint_is_refused_without_panicking() {
    for rule in [
        ProductRule::new(99, 0, 0),
        ProductRule::new(0, 99, 0),
        ProductRule::new(0, 0, 99),
    ] {
        for value in [Boolean(false), Boolean(true)] {
            let result =
                std::panic::catch_unwind(|| support::derive(&[Boolean(false)], &[rule], &[value]));
            assert!(
                result.is_ok(),
                "public derive must refuse malformed endpoints rather than panic"
            );
            assert!(result.unwrap().is_none());
        }
    }
    assert!(support::derive::<Boolean>(&[], &[ProductRule::new(0, 0, 0)], &[]).is_none());
}

#[test]
fn valid_product_endpoints_preserve_support_ranks_and_witnesses() {
    assert_eq!(
        support::derive(
            &[Boolean(true), Boolean(false)],
            &[ProductRule::new(1, 0, 0)],
            &[Boolean(true), Boolean(true)]
        ),
        Some((vec![0, 1], vec![0, 1]))
    );
    assert_eq!(
        support::derive::<Boolean>(&[], &[], &[]),
        Some((vec![], vec![]))
    );
}
