//! Differential agreement between the binary margin-lift kernel and the
//! standalone Python oracle in `python/binary_margin_lift_oracle.py`.
//!
//! Regenerate or verify the fixture with
//! `python3 python/binary_margin_lift_oracle.py [--check]`.

use ergodis::binary_margin_lift::{
    binary_margin_lift_exists, construct_binary_margin_lift, decode_centered_margins,
    margin_lift_matrix_words, MarginLiftWorkspace, MarginPair,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    schema: String,
    exhaustive: Vec<ExhaustiveCase>,
    structured: Vec<MarginCase>,
    obstructions: Vec<MarginCase>,
}

#[derive(Deserialize)]
struct ExhaustiveCase {
    rows: usize,
    columns: usize,
    verdicts: String,
}

#[derive(Deserialize)]
struct MarginCase {
    #[serde(default)]
    name: Option<String>,
    rows: usize,
    columns: usize,
    row_degrees: Vec<u8>,
    column_degrees: Vec<u8>,
    #[serde(default)]
    centered_row_degrees: Option<Vec<i16>>,
    #[serde(default)]
    centered_column_degrees: Option<Vec<i16>>,
    liftable: bool,
    matrix_rows: Option<Vec<String>>,
}

fn fixture() -> Fixture {
    let parsed: Fixture =
        serde_json::from_str(include_str!("fixtures/binary_margin_lift_cases.json")).unwrap();
    assert_eq!(parsed.schema, "binary-margin-lift-cases-v1");
    parsed
}

/// Replay the oracle's odometer over every margin pair of these dimensions,
/// with the last coordinate of each vector varying fastest.
fn check_exhaustive<const ROWS: usize, const COLUMNS: usize>(case: &ExhaustiveCase) {
    assert_eq!((case.rows, case.columns), (ROWS, COLUMNS));
    let row_states = (COLUMNS + 1).pow(ROWS as u32);
    let column_states = (ROWS + 1).pow(COLUMNS as u32);
    assert_eq!(case.verdicts.len(), row_states * column_states);

    let mut workspace = MarginLiftWorkspace::<ROWS, COLUMNS>::new();
    let mut verdicts = case.verdicts.bytes();
    for row_code in 0..row_states {
        let mut row_degrees = [0_u8; ROWS];
        let mut remainder = row_code;
        for degree in row_degrees.iter_mut().rev() {
            *degree = (remainder % (COLUMNS + 1)) as u8;
            remainder /= COLUMNS + 1;
        }
        for column_code in 0..column_states {
            let mut column_degrees = [0_u8; COLUMNS];
            let mut remainder = column_code;
            for degree in column_degrees.iter_mut().rev() {
                *degree = (remainder % (ROWS + 1)) as u8;
                remainder /= ROWS + 1;
            }
            let margins = MarginPair::<ROWS, COLUMNS>::new(row_degrees, column_degrees);
            let decided = binary_margin_lift_exists(&margins, &mut workspace).unwrap();
            let expected = verdicts.next().unwrap() == b'1';
            assert_eq!(
                decided, expected,
                "{ROWS}x{COLUMNS} rows {row_degrees:?} columns {column_degrees:?}"
            );
        }
    }
    assert!(verdicts.next().is_none());
}

fn check_case<const ROWS: usize, const COLUMNS: usize>(case: &MarginCase) {
    let label = case.name.as_deref().unwrap_or("structured");
    assert_eq!((case.rows, case.columns), (ROWS, COLUMNS));

    let mut row_degrees = [0_u8; ROWS];
    row_degrees.copy_from_slice(&case.row_degrees);
    let mut column_degrees = [0_u8; COLUMNS];
    column_degrees.copy_from_slice(&case.column_degrees);
    let margins = MarginPair::<ROWS, COLUMNS>::new(row_degrees, column_degrees);

    // The centred transmission decodes back to the same degrees.
    if let (Some(centered_rows), Some(centered_columns)) = (
        case.centered_row_degrees.as_ref(),
        case.centered_column_degrees.as_ref(),
    ) {
        let mut rows = [0_i16; ROWS];
        rows.copy_from_slice(centered_rows);
        let mut columns = [0_i16; COLUMNS];
        columns.copy_from_slice(centered_columns);
        assert_eq!(
            decode_centered_margins::<ROWS, COLUMNS>(&rows, &columns).unwrap(),
            margins,
            "{label}: centred decode"
        );
    }

    let mut workspace = MarginLiftWorkspace::<ROWS, COLUMNS>::new();
    assert_eq!(
        binary_margin_lift_exists(&margins, &mut workspace).unwrap(),
        case.liftable,
        "{label}: liftability verdict"
    );

    let mut matrix = vec![0_u64; margin_lift_matrix_words(ROWS, COLUMNS)];
    let constructed = construct_binary_margin_lift(&margins, &mut workspace, &mut matrix).unwrap();
    assert_eq!(constructed, case.liftable, "{label}: construction verdict");

    match (&case.matrix_rows, constructed) {
        (Some(expected), true) => {
            assert_eq!(expected.len(), ROWS);
            let words_per_row = COLUMNS.div_ceil(64);
            for (row, hex) in expected.iter().enumerate() {
                let oracle = u128::from_str_radix(hex, 16).unwrap();
                let mut actual = 0_u128;
                for word in 0..words_per_row {
                    actual |= u128::from(matrix[row * words_per_row + word]) << (64 * word);
                }
                assert_eq!(actual, oracle, "{label}: row {row}");
            }
        }
        (None, false) => {}
        (expected, constructed) => panic!(
            "{label}: oracle matrix presence {} disagrees with construction {constructed}",
            expected.is_some()
        ),
    }
}

macro_rules! dispatch {
    ($case:expr, $check:ident, [$(($rows:literal, $columns:literal)),* $(,)?]) => {{
        let case = $case;
        match (case.rows, case.columns) {
            $(($rows, $columns) => $check::<$rows, $columns>(case),)*
            other => panic!("fixture shape {other:?} has no compiled instantiation"),
        }
    }};
}

#[test]
fn exhaustive_small_margin_pairs_match_the_python_oracle() {
    let fixture = fixture();
    assert_eq!(fixture.exhaustive.len(), 9);
    for case in &fixture.exhaustive {
        dispatch!(
            case,
            check_exhaustive,
            [
                (1, 1),
                (1, 2),
                (1, 3),
                (2, 1),
                (2, 2),
                (2, 3),
                (3, 1),
                (3, 2),
                (3, 3),
            ]
        );
    }
}

#[test]
fn structured_and_obstruction_cases_match_the_python_oracle() {
    let fixture = fixture();
    assert!(!fixture.structured.is_empty());
    assert!(!fixture.obstructions.is_empty());
    for case in fixture.structured.iter().chain(fixture.obstructions.iter()) {
        dispatch!(
            case,
            check_case,
            [(5, 64), (5, 65), (7, 7), (12, 100), (18, 29), (33, 4)]
        );
    }
}
