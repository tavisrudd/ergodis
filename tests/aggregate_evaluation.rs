//! Fixed bounded aggregate evaluations for instruction-counter checks.
use ergodis::group_aggregation::{
    GroupAggregateOp, GroupAggregateSpec, GroupAggregationBounds, GroupAggregationPlan,
};
use ergodis::group_histogram::{GroupHistogramBounds, GroupHistogramPlan};
use std::hint::black_box;

fn repetitions() -> usize {
    std::env::var("ERGODIS_AGGREGATE_REPEATS")
        .unwrap_or_else(|_| "1000".to_owned())
        .parse()
        .unwrap()
}

#[test]
#[ignore = "instruction-counter driver"]
fn grouped() {
    let plan = GroupAggregationPlan::compile(
        7,
        &[GroupAggregateSpec {
            members: (0_u16..7).collect::<Vec<_>>().into_boxed_slice(),
            operations: vec![
                GroupAggregateOp::Sum,
                GroupAggregateOp::SumSquares,
                GroupAggregateOp::Minimum,
                GroupAggregateOp::Maximum,
                GroupAggregateOp::CountEqual { value: 2 },
                GroupAggregateOp::EqualPairCount,
                GroupAggregateOp::DistinctCount,
            ]
            .into_boxed_slice(),
        }],
        GroupAggregationBounds {
            maximum_groups: 1,
            maximum_members_per_group: 7,
            maximum_outputs: 7,
        },
    )
    .unwrap();
    let input = [2, -1, 2, 4, 0, -1, 3];
    let mut output = [0_i64; 7];
    let repeats = repetitions();
    for _ in 0..repeats {
        black_box(
            plan.evaluate(black_box(&input), black_box(&mut output))
                .unwrap(),
        );
    }
    assert_eq!(output, [9, 35, -1, 4, 2, 2, 5]);
    println!("READOUT {:?}", output);
}

#[test]
#[ignore = "instruction-counter driver"]
fn histogram() {
    let plan = GroupHistogramPlan::compile(
        7,
        &[0, 1, 2, 3, 4, 5, 6],
        &[-1, 0, 2, 3, 4],
        GroupHistogramBounds {
            maximum_members: 16,
            maximum_values: 16,
        },
    )
    .unwrap();
    let inputs = [2, -1, 2, 4, 0, -1, 3];
    let mut counts = [0_u16; 5];
    let repeats = repetitions();
    for _ in 0..repeats {
        black_box(
            plan.evaluate(black_box(&inputs), black_box(&mut counts))
                .unwrap(),
        );
    }
    assert_eq!(counts, [2, 1, 2, 1, 1]);
    println!(
        "READOUT {:?} {:?}",
        counts,
        plan.evaluate(&inputs, &mut [0; 5]).unwrap()
    );
}
