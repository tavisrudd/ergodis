use ergodis::group_histogram::{
    GroupHistogramBounds, GroupHistogramError, GroupHistogramPlan, GroupHistogramSummary,
};

#[test]
fn unused_domain_value_does_not_overflow_the_observed_histogram() {
    let plan = GroupHistogramPlan::compile(
        1,
        &[0],
        &[0, i64::MAX],
        GroupHistogramBounds {
            maximum_members: 1,
            maximum_values: 2,
        },
    )
    .unwrap();
    let summary = plan.evaluate(&[0], &mut [0; 2]);
    assert_eq!(
        summary,
        Ok(GroupHistogramSummary {
            sum: 0,
            sum_squares: 0,
            equal_pair_count: 0,
            member_count: 1,
            distinct_count: 1,
        }),
        "zero multiplicity must contribute zero without squaring an unused value"
    );
}

#[test]
fn absent_extremes_are_ignored_but_observed_extremes_still_refuse() {
    let plan = GroupHistogramPlan::compile(
        1,
        &[0],
        &[i64::MIN, 0, i64::MAX],
        GroupHistogramBounds {
            maximum_members: 1,
            maximum_values: 3,
        },
    )
    .unwrap();
    let mut counts = [0; 3];
    let expected = GroupHistogramSummary {
        sum: 0,
        sum_squares: 0,
        equal_pair_count: 0,
        member_count: 1,
        distinct_count: 1,
    };
    assert_eq!(plan.evaluate(&[0], &mut counts), Ok(expected));
    assert_eq!(counts, [0, 1, 0]);
    let certificate = plan.certificate(&[0]).unwrap();
    plan.verify_certificate(&[0], &mut counts, &certificate)
        .unwrap();
    for value in [i64::MIN, i64::MAX] {
        assert_eq!(
            plan.evaluate(&[value], &mut counts),
            Err(GroupHistogramError::ArithmeticOverflow)
        );
    }
}
