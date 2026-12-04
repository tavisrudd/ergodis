use std::collections::HashSet;

use super::*;
use ergodis_test_alloc::measure_current_thread_allocations;

/// Every margin pair realised by some binary matrix of these dimensions,
/// obtained by enumerating all `2^(ROWS * COLUMNS)` matrices.
fn reachable_margin_pairs(row_count: usize, column_count: usize) -> HashSet<(Vec<u8>, Vec<u8>)> {
    let mut reachable = HashSet::new();
    for matrix in 0_u32..(1_u32 << (row_count * column_count)) {
        let mut realised_rows = vec![0_u8; row_count];
        let mut realised_columns = vec![0_u8; column_count];
        for (row, realised_row) in realised_rows.iter_mut().enumerate() {
            for (column, realised_column) in realised_columns.iter_mut().enumerate() {
                if matrix & (1 << (row * column_count + column)) != 0 {
                    *realised_row += 1;
                    *realised_column += 1;
                }
            }
        }
        reachable.insert((realised_rows, realised_columns));
    }
    reachable
}

fn decide<const ROWS: usize, const COLUMNS: usize>(rows: &[u8], columns: &[u8]) -> bool {
    let mut row_degrees = [0_u8; ROWS];
    row_degrees.copy_from_slice(rows);
    let mut column_degrees = [0_u8; COLUMNS];
    column_degrees.copy_from_slice(columns);
    let margins = MarginPair::<ROWS, COLUMNS>::new(row_degrees, column_degrees);
    let mut workspace = MarginLiftWorkspace::<ROWS, COLUMNS>::new();
    binary_margin_lift_exists(&margins, &mut workspace).unwrap()
}

fn realised_margins<const ROWS: usize, const COLUMNS: usize>(matrix: &[u64]) -> (Vec<u8>, Vec<u8>) {
    let words_per_row = COLUMNS.div_ceil(64);
    let mut rows = vec![0_u8; ROWS];
    let mut columns = vec![0_u8; COLUMNS];
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let word = matrix[row * words_per_row + column / 64];
            if word & (1_u64 << (column % 64)) != 0 {
                rows[row] += 1;
                columns[column] += 1;
            }
        }
    }
    (rows, columns)
}

fn check_all_margin_pairs<const ROWS: usize, const COLUMNS: usize>() {
    let row_states = (COLUMNS + 1).pow(ROWS as u32);
    let column_states = (ROWS + 1).pow(COLUMNS as u32);
    let reachable = reachable_margin_pairs(ROWS, COLUMNS);
    let mut liftable_pairs = HashSet::new();
    for mut row_code in 0..row_states {
        let mut rows = vec![0_u8; ROWS];
        for degree in rows.iter_mut() {
            *degree = (row_code % (COLUMNS + 1)) as u8;
            row_code /= COLUMNS + 1;
        }
        for mut column_code in 0..column_states {
            let mut columns = vec![0_u8; COLUMNS];
            for degree in columns.iter_mut() {
                *degree = (column_code % (ROWS + 1)) as u8;
                column_code /= ROWS + 1;
            }
            let decided = decide::<ROWS, COLUMNS>(&rows, &columns);
            assert_eq!(
                decided,
                reachable.contains(&(rows.clone(), columns.clone())),
                "rows {rows:?} columns {columns:?}"
            );
            if decided {
                liftable_pairs.insert((rows.clone(), columns.clone()));
            }
        }
    }

    // Every accepted pair is also constructively realised.
    let mut workspace = MarginLiftWorkspace::<ROWS, COLUMNS>::new();
    let mut matrix = vec![0_u64; margin_lift_matrix_words(ROWS, COLUMNS)];
    for (rows, columns) in &liftable_pairs {
        let mut row_degrees = [0_u8; ROWS];
        row_degrees.copy_from_slice(rows);
        let mut column_degrees = [0_u8; COLUMNS];
        column_degrees.copy_from_slice(columns);
        let margins = MarginPair::<ROWS, COLUMNS>::new(row_degrees, column_degrees);
        assert!(
            construct_binary_margin_lift(&margins, &mut workspace, &mut matrix).unwrap(),
            "rows {rows:?} columns {columns:?}"
        );
        let (realised_rows, realised_columns) = realised_margins::<ROWS, COLUMNS>(&matrix);
        assert_eq!(&realised_rows, rows);
        assert_eq!(&realised_columns, columns);
    }
}

#[test]
fn exhaustive_small_margins_match_brute_force_enumeration() {
    check_all_margin_pairs::<1, 1>();
    check_all_margin_pairs::<1, 2>();
    check_all_margin_pairs::<1, 3>();
    check_all_margin_pairs::<1, 4>();
    check_all_margin_pairs::<2, 1>();
    check_all_margin_pairs::<2, 2>();
    check_all_margin_pairs::<2, 3>();
    check_all_margin_pairs::<2, 4>();
    check_all_margin_pairs::<3, 1>();
    check_all_margin_pairs::<3, 2>();
    check_all_margin_pairs::<3, 3>();
    check_all_margin_pairs::<3, 4>();
    check_all_margin_pairs::<4, 1>();
    check_all_margin_pairs::<4, 2>();
    check_all_margin_pairs::<4, 3>();
    check_all_margin_pairs::<4, 4>();
}

#[test]
fn wide_margins_span_multiple_matrix_words() {
    const ROWS: usize = 12;
    const COLUMNS: usize = 100;
    let mut row_degrees = [0_u8; ROWS];
    let mut column_degrees = [0_u8; COLUMNS];
    for (row, row_degree) in row_degrees.iter_mut().enumerate() {
        for (column, column_degree) in column_degrees.iter_mut().enumerate() {
            if (7 * row + 3 * column) % 5 < 2 {
                *row_degree += 1;
                *column_degree += 1;
            }
        }
    }
    let margins = MarginPair::<ROWS, COLUMNS>::new(row_degrees, column_degrees);
    let mut workspace = MarginLiftWorkspace::<ROWS, COLUMNS>::new();
    let mut matrix = vec![0_u64; margin_lift_matrix_words(ROWS, COLUMNS)];
    assert_eq!(matrix.len(), ROWS * 2);
    assert!(construct_binary_margin_lift(&margins, &mut workspace, &mut matrix).unwrap());
    let (realised_rows, realised_columns) = realised_margins::<ROWS, COLUMNS>(&matrix);
    assert_eq!(realised_rows, row_degrees.to_vec());
    assert_eq!(realised_columns, column_degrees.to_vec());
}

#[test]
fn dominating_rows_without_column_capacity_are_rejected() {
    // Two rows demand every column, but only three columns can carry more
    // than one incidence, so the prefix inequality fails at k = 2.
    const ROWS: usize = 18;
    const COLUMNS: usize = 29;
    let mut row_degrees = [0_u8; ROWS];
    row_degrees[0] = 29;
    row_degrees[1] = 29;
    let mut column_degrees = [0_u8; COLUMNS];
    column_degrees[0] = 18;
    column_degrees[1] = 18;
    column_degrees[2] = 18;
    column_degrees[3..7].fill(1);
    let margins = MarginPair::<ROWS, COLUMNS>::new(row_degrees, column_degrees);
    let mut workspace = MarginLiftWorkspace::<ROWS, COLUMNS>::new();
    assert!(!binary_margin_lift_exists(&margins, &mut workspace).unwrap());
}

#[test]
fn unequal_totals_are_unliftable_rather_than_malformed() {
    let margins = MarginPair::<3, 3>::new([1, 1, 1], [1, 1, 0]);
    let mut workspace = MarginLiftWorkspace::<3, 3>::new();
    assert!(!binary_margin_lift_exists(&margins, &mut workspace).unwrap());
}

#[test]
fn out_of_range_degrees_fail_closed() {
    let mut workspace = MarginLiftWorkspace::<3, 3>::new();
    assert_eq!(
        binary_margin_lift_exists(
            &MarginPair::<3, 3>::new([4, 0, 0], [1, 1, 1]),
            &mut workspace
        ),
        Err(BinaryMarginLiftError::RowDegreeOutOfRange)
    );
    assert_eq!(
        binary_margin_lift_exists(
            &MarginPair::<3, 3>::new([1, 1, 1], [4, 0, 0]),
            &mut workspace
        ),
        Err(BinaryMarginLiftError::ColumnDegreeOutOfRange)
    );
}

#[test]
fn a_short_matrix_buffer_is_rejected() {
    let margins = MarginPair::<3, 3>::new([1, 1, 1], [1, 1, 1]);
    let mut workspace = MarginLiftWorkspace::<3, 3>::new();
    let mut matrix = [0_u64; 2];
    assert_eq!(
        construct_binary_margin_lift(&margins, &mut workspace, &mut matrix),
        Err(BinaryMarginLiftError::MatrixBufferLength)
    );
}

#[test]
fn centered_margins_round_trip_and_fail_closed() {
    const ROWS: usize = 18;
    const COLUMNS: usize = 29;
    let mut centered_rows = [-(COLUMNS as i16); ROWS];
    let mut centered_columns = [-(ROWS as i16); COLUMNS];
    for (row, centered_row) in centered_rows.iter_mut().enumerate() {
        for (column, centered_column) in centered_columns.iter_mut().enumerate() {
            if (3 * row + 5 * column) % 7 < 3 {
                *centered_row += 2;
                *centered_column += 2;
            }
        }
    }
    let margins = decode_centered_margins(&centered_rows, &centered_columns).unwrap();
    for (degree, &centered) in margins.row_degrees().iter().zip(centered_rows.iter()) {
        assert_eq!(2 * i16::from(*degree) - COLUMNS as i16, centered);
    }
    let mut workspace = MarginLiftWorkspace::<ROWS, COLUMNS>::new();
    assert!(binary_margin_lift_exists(&margins, &mut workspace).unwrap());

    // Wrong parity: rows are odd against an odd column count.
    let mut bad_rows = centered_rows;
    bad_rows[0] += 1;
    assert_eq!(
        decode_centered_margins::<ROWS, COLUMNS>(&bad_rows, &centered_columns),
        Err(BinaryMarginLiftError::CenteredRowCoefficient)
    );
    let mut bad_columns = centered_columns;
    bad_columns[0] += 1;
    assert_eq!(
        decode_centered_margins::<ROWS, COLUMNS>(&centered_rows, &bad_columns),
        Err(BinaryMarginLiftError::CenteredColumnCoefficient)
    );
    // Out of range.
    bad_columns = centered_columns;
    bad_columns[0] = ROWS as i16 + 2;
    assert_eq!(
        decode_centered_margins::<ROWS, COLUMNS>(&centered_rows, &bad_columns),
        Err(BinaryMarginLiftError::CenteredColumnCoefficient)
    );
}

#[test]
fn repeated_decisions_and_constructions_allocate_nothing() {
    const ROWS: usize = 18;
    const COLUMNS: usize = 29;
    let mut row_degrees = [0_u8; ROWS];
    let mut column_degrees = [0_u8; COLUMNS];
    for (row, row_degree) in row_degrees.iter_mut().enumerate() {
        for (column, column_degree) in column_degrees.iter_mut().enumerate() {
            if (5 * row + 7 * column) % 11 < 4 {
                *row_degree += 1;
                *column_degree += 1;
            }
        }
    }
    let margins = MarginPair::<ROWS, COLUMNS>::new(row_degrees, column_degrees);
    let mut workspace = MarginLiftWorkspace::<ROWS, COLUMNS>::new();
    let mut matrix = [0_u64; margin_lift_matrix_words(ROWS, COLUMNS)];

    let (_, events) = measure_current_thread_allocations(|| {
        for _ in 0..4_096 {
            assert!(binary_margin_lift_exists(&margins, &mut workspace).unwrap());
            assert!(construct_binary_margin_lift(&margins, &mut workspace, &mut matrix).unwrap());
        }
    });
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
    assert_eq!(events.deallocations, 0);
}
