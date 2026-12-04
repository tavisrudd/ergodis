use ergodis::span::SpanError;
use ergodis::{GeneratedSpanTable, Matrix, MatrixError};

#[test]
fn compiled_span_cannot_be_reinterpreted_over_another_prime() {
    let generator = Matrix::new::<2>(1, 1, vec![1]).unwrap();
    let table = GeneratedSpanTable::build::<2>(&generator).unwrap();
    let target = Matrix::new::<3>(1, 1, vec![1]).unwrap();
    assert!(matches!(
        table.query::<3>(&target),
        Err(SpanError::Matrix(MatrixError::FieldMismatch))
    ));
    assert!(matches!(
        table.canonical_target_image::<3>(&target),
        Err(SpanError::Matrix(MatrixError::FieldMismatch))
    ));
    let ternary_table = GeneratedSpanTable::build::<3>(&target).unwrap();
    let image = ternary_table.canonical_target_image::<3>(&target).unwrap();
    assert!(matches!(
        table.query_canonical_target_image::<3>(&image),
        Err(SpanError::Matrix(MatrixError::FieldMismatch))
    ));
    assert_eq!(table.query::<2>(&generator).unwrap().unwrap().cost, 1);
}
