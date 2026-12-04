use ergodis::group_aggregation::{
    GroupAggregateOp, GroupAggregateSpec, GroupAggregationBounds, GroupAggregationError,
    GroupAggregationPlan,
};

#[test]
fn grouped_sum_refusal_is_permutation_invariant() {
    let plan = GroupAggregationPlan::compile(
        3,
        &[GroupAggregateSpec {
            members: vec![0, 1, 2].into_boxed_slice(),
            operations: vec![GroupAggregateOp::Sum].into_boxed_slice(),
        }],
        GroupAggregationBounds {
            maximum_groups: 1,
            maximum_members_per_group: 3,
            maximum_outputs: 1,
        },
    )
    .unwrap();
    let mut left = [0];
    let first = plan
        .evaluate(&[i64::MAX, 1, -1], &mut left)
        .map(|out| out[0]);
    let mut right = [0];
    let reordered = plan
        .evaluate(&[i64::MAX, -1, 1], &mut right)
        .map(|out| out[0]);
    assert_eq!(
        first, reordered,
        "permuting group values must preserve result and refusal"
    );
}

#[test]
fn grouped_sum_final_range_check_covers_every_permutation() {
    let plan = GroupAggregationPlan::compile(
        3,
        &[GroupAggregateSpec {
            members: vec![0, 1, 2].into_boxed_slice(),
            operations: vec![GroupAggregateOp::Sum].into_boxed_slice(),
        }],
        GroupAggregationBounds {
            maximum_groups: 1,
            maximum_members_per_group: 3,
            maximum_outputs: 1,
        },
    )
    .unwrap();
    for (values, expected) in [
        ([i64::MAX, 1, -1], Ok(i64::MAX)),
        ([i64::MIN, -1, 1], Ok(i64::MIN)),
        (
            [i64::MAX, 2, -1],
            Err(GroupAggregationError::ArithmeticOverflow),
        ),
        (
            [i64::MIN, -2, 1],
            Err(GroupAggregationError::ArithmeticOverflow),
        ),
    ] {
        for [a, b, c] in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let mut output = [0];
            let input = [values[a], values[b], values[c]];
            assert_eq!(
                plan.evaluate(&input, &mut output).map(|out| out[0]),
                expected
            );
            assert_eq!(
                plan.evaluate_rows(&input, 1, &mut output)
                    .map(|()| output[0]),
                expected
            );
        }
    }
}
