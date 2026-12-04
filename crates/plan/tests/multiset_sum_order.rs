use ergodis_plan::multiset::{
    compile_bounded_multiset_aggregates, MultisetAggregateError, MultisetBounds, MultisetStatistic,
};

#[test]
fn summation_refusal_does_not_depend_on_multiset_row_order() {
    let bounds = MultisetBounds {
        max_rows: 3,
        max_groups: 1,
        max_output_cells: 1,
    };
    let statistics = [MultisetStatistic::Sum { field: 0 }];
    let first =
        compile_bounded_multiset_aggregates(&[0, 0, 0], &[i64::MAX, 1, -1], 1, &statistics, bounds);
    let reordered =
        compile_bounded_multiset_aggregates(&[0, 0, 0], &[i64::MAX, -1, 1], 1, &statistics, bounds);
    assert_eq!(
        first, reordered,
        "permuting one multiset must preserve its sum and refusal"
    );
}

#[test]
fn every_permutation_checks_only_the_final_sum() {
    let bounds = MultisetBounds {
        max_rows: 3,
        max_groups: 1,
        max_output_cells: 1,
    };
    for (values, expected) in [
        ([i64::MAX, 1, -1], Ok(i64::MAX)),
        ([i64::MIN, -1, 1], Ok(i64::MIN)),
        ([i64::MAX, 2, -1], Err(MultisetAggregateError::Overflow)),
        ([i64::MIN, -2, 1], Err(MultisetAggregateError::Overflow)),
    ] {
        for [a, b, c] in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let actual = compile_bounded_multiset_aggregates(
                &[0; 3],
                &[values[a], values[b], values[c]],
                1,
                &[MultisetStatistic::Sum { field: 0 }],
                bounds,
            )
            .map(|table| table.values()[0]);
            assert_eq!(actual, expected);
        }
    }
}
