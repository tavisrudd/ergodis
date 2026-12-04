use ergodis_plan::scalar::{
    evaluate_plan, CompiledPlan, FeatureBatch, FeatureBatchReadLimits, PlanOp, PlanOutput,
    PlanRole, PlanSpec, ScalarError, DATA_SCHEMA, PLAN_SCHEMA,
};
use std::io::{self, BufRead, BufReader, Cursor, Read};

const HEADER: &str = r#"{"schema":"ergodis-campaign-data-v0","presentation":"p","problem":"q","fields":["x","y"],"rows":2}"#;
const ROWS: &str = concat!(
    r#"{"id":7,"weight":2,"expected":true,"values":[1,2]}"#,
    "\n",
    r#"{"id":8,"expected":false,"values":[0,-2]}"#,
);

fn corpus() -> String {
    format!("{HEADER}\n{ROWS}\n")
}

fn predicate_plan() -> PlanSpec {
    PlanSpec {
        schema: PLAN_SCHEMA.to_owned(),
        name: "positive-x".to_owned(),
        role: PlanRole::Diagnostic,
        output: PlanOutput::Predicate,
        scope: None,
        program: vec![
            PlanOp::Field {
                name: "x".to_owned(),
            },
            PlanOp::Const { value: 0 },
            PlanOp::Gt,
        ],
    }
}

fn limits() -> FeatureBatchReadLimits {
    FeatureBatchReadLimits {
        max_rows: 8,
        max_cells: 32,
        max_bytes: 4_096,
        max_line_bytes: 2_048,
    }
}

fn read(input: impl BufRead) -> Result<FeatureBatch, ScalarError> {
    FeatureBatch::read_jsonl_from(input, limits())
}

fn assert_limit(error: ScalarError, expected: &str) {
    assert!(matches!(
        error,
        ScalarError::Invalid(message) if message == expected
    ));
}

#[test]
fn reader_writer_round_trip_preserves_bounded_plan_evaluation() {
    let batch = read(Cursor::new(corpus())).unwrap();
    let plan = CompiledPlan::compile(&predicate_plan(), &["x".to_owned(), "y".to_owned()]).unwrap();
    let evaluation = evaluate_plan(&batch, &plan).unwrap();
    assert_eq!(evaluation.rows, 2);
    assert_eq!(evaluation.weighted_rows, 3);
    assert_eq!(evaluation.weighted_correct, 3);
    assert_eq!(evaluation.weighted_true, 2);

    let mut encoded = Vec::new();
    batch.write_jsonl(&mut encoded).unwrap();
    let restored = read(Cursor::new(&encoded)).unwrap();
    let restored_evaluation = evaluate_plan(&restored, &plan).unwrap();
    assert_eq!(restored_evaluation.outcome_hash, evaluation.outcome_hash);
    assert_eq!(
        restored_evaluation.weighted_correct,
        evaluation.weighted_correct
    );

    let mut reencoded = Vec::new();
    restored.write_jsonl(&mut reencoded).unwrap();
    assert_eq!(reencoded, encoded);
}

#[test]
fn reader_rejects_declared_limits_malformed_rows_and_truncation() {
    let rows_limit = format!(
        "{}\n{}\n{}\n",
        HEADER.replace("\"rows\":2", "\"rows\":9"),
        ROWS.lines().next().unwrap(),
        ROWS.lines().nth(1).unwrap(),
    );
    assert!(read(Cursor::new(rows_limit)).is_err());

    let cells_limit = format!("{}\n{}", HEADER, ROWS);
    assert!(FeatureBatch::read_jsonl_from(
        Cursor::new(cells_limit),
        FeatureBatchReadLimits {
            max_cells: 3,
            ..limits()
        },
    )
    .is_err());

    let zero_weight = corpus().replace("\"weight\":2", "\"weight\":0");
    assert!(read(Cursor::new(zero_weight)).is_err());

    let truncated = format!("{HEADER}\n{}\n", ROWS.lines().next().unwrap());
    assert!(read(Cursor::new(truncated)).is_err());

    let trailing = format!("{}{}\n", corpus(), ROWS.lines().next().unwrap());
    assert!(read(Cursor::new(trailing)).is_err());
}

#[test]
fn reader_rejects_schema_mismatch_and_propagates_reader_io_failure() {
    let wrong_schema = corpus().replace(DATA_SCHEMA, "unknown-schema");
    assert!(read(Cursor::new(wrong_schema)).is_err());
    assert!(read(FailingReader).is_err());
}

#[test]
fn reader_enforces_byte_line_and_overflow_dimensions_before_decode_or_append() {
    let input = corpus();
    let longest_line = HEADER.len().max(ROWS.lines().map(str::len).max().unwrap()) + 1;
    let boundary = FeatureBatchReadLimits {
        max_rows: 2,
        max_cells: 4,
        max_bytes: input.len(),
        max_line_bytes: longest_line,
    };
    assert!(FeatureBatch::read_jsonl_from(Cursor::new(&input), boundary).is_ok());
    assert_limit(
        FeatureBatch::read_jsonl_from(
            Cursor::new(&input),
            FeatureBatchReadLimits {
                max_bytes: input.len() - 1,
                ..boundary
            },
        )
        .unwrap_err(),
        "campaign data exceeds byte limit",
    );

    let oversized_header = format!("{}\n", "x".repeat(boundary.max_line_bytes));
    assert_limit(
        FeatureBatch::read_jsonl_from(Cursor::new(oversized_header), boundary).unwrap_err(),
        "campaign data line exceeds configured limit",
    );
    let oversized_trailing = format!("{}{}\n", input, "x".repeat(boundary.max_line_bytes));
    assert_limit(
        FeatureBatch::read_jsonl_from(Cursor::new(oversized_trailing), boundary).unwrap_err(),
        "campaign data line exceeds configured limit",
    );

    let overflowing_dimensions = HEADER.replace("\"rows\":2", &format!("\"rows\":{}", usize::MAX));
    assert!(read(Cursor::new(overflowing_dimensions)).is_err());
}

#[test]
fn reader_counts_raw_crlf_bytes_accepts_final_eof_line_and_rejects_invalid_utf8() {
    let crlf = corpus().replace('\n', "\r\n");
    let crlf_boundary = FeatureBatchReadLimits {
        max_rows: 2,
        max_cells: 4,
        max_bytes: crlf.len(),
        max_line_bytes: HEADER.len() + 2,
    };
    assert!(FeatureBatch::read_jsonl_from(
        BufReader::with_capacity(3, Cursor::new(crlf)),
        crlf_boundary,
    )
    .is_ok());

    let final_eof_line = corpus().trim_end_matches('\n').to_owned();
    let eof_boundary = FeatureBatchReadLimits {
        max_rows: 2,
        max_cells: 4,
        max_bytes: final_eof_line.len(),
        max_line_bytes: HEADER.len() + 1,
    };
    assert!(FeatureBatch::read_jsonl_from(Cursor::new(final_eof_line), eof_boundary).is_ok());

    let mut invalid_utf8 = HEADER.replace("\"rows\":2", "\"rows\":1").into_bytes();
    invalid_utf8.extend_from_slice(b"\n\xff");
    assert!(matches!(
        read(Cursor::new(invalid_utf8)),
        Err(ScalarError::Io(error)) if error.kind() == io::ErrorKind::InvalidData
    ));
}

struct FailingReader;

impl Read for FailingReader {
    fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("injected reader failure"))
    }
}

impl BufRead for FailingReader {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        Err(io::Error::other("injected reader failure"))
    }

    fn consume(&mut self, _amount: usize) {}
}
