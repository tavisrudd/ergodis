use super::*;

const BOUNDS: MultisetBounds = MultisetBounds {
    max_rows: 64,
    max_groups: 16,
    max_output_cells: 128,
};

#[test]
fn compiles_unsorted_multisets_into_canonical_dense_rows() {
    let table = compile_bounded_multiset_aggregates(
        &[9, 3, 9, 3, 9],
        &[4, 8, 2, 7, -1, 6, 5, 0, 3, 9],
        2,
        &[
            MultisetStatistic::Count,
            MultisetStatistic::Sum { field: 0 },
            MultisetStatistic::Minimum { field: 1 },
            MultisetStatistic::Maximum { field: 1 },
            MultisetStatistic::AllNonzero { field: 1 },
            MultisetStatistic::AnyNonzero { field: 1 },
        ],
        BOUNDS,
    )
    .unwrap();
    assert_eq!(table.group_keys(), &[3, 9]);
    assert_eq!(table.row(0), &[2, 7, 0, 7, 0, 1]);
    assert_eq!(table.row(1), &[3, 6, 6, 9, 1, 1]);
}

#[test]
fn permutation_of_children_and_groups_preserves_output() {
    let statistics = [
        MultisetStatistic::Count,
        MultisetStatistic::Sum { field: 0 },
        MultisetStatistic::Minimum { field: 0 },
    ];
    let left =
        compile_bounded_multiset_aggregates(&[2, 1, 2, 1], &[5, 7, 3, 11], 1, &statistics, BOUNDS)
            .unwrap();
    let right =
        compile_bounded_multiset_aggregates(&[1, 2, 1, 2], &[11, 3, 7, 5], 1, &statistics, BOUNDS)
            .unwrap();
    assert_eq!(left, right);
}

#[test]
fn rejects_bounds_and_overflow_before_returning_partial_output() {
    assert_eq!(
        compile_bounded_multiset_aggregates(
            &[0, 1],
            &[1, 2],
            1,
            &[MultisetStatistic::Count],
            MultisetBounds {
                max_rows: 2,
                max_groups: 1,
                max_output_cells: 2,
            },
        ),
        Err(MultisetAggregateError::TooLarge)
    );
    assert_eq!(
        compile_bounded_multiset_aggregates(
            &[0, 0],
            &[i64::MAX, 1],
            1,
            &[MultisetStatistic::Sum { field: 0 }],
            BOUNDS,
        ),
        Err(MultisetAggregateError::Overflow)
    );
}
