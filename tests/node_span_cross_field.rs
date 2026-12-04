use ergodis::applications::{minimum_node_span_repair, ApplicationError};
use ergodis::{Matrix, MatrixError, Prime};

#[test]
fn node_span_repair_refuses_a_generator_over_another_field() {
    let generator = Matrix::new::<3>(1, 1, vec![1]).unwrap();
    let target = Matrix::new::<2>(1, 1, vec![1]).unwrap();
    let result = minimum_node_span_repair::<Prime<2>>(&generator, &[0], &target, 4);
    assert!(matches!(
        result,
        Err(ApplicationError::Matrix(MatrixError::FieldMismatch))
    ));
}

#[test]
fn node_span_repair_refuses_a_target_over_another_field() {
    let generator = Matrix::new::<2>(1, 1, vec![1]).unwrap();
    let target = Matrix::new::<3>(1, 1, vec![1]).unwrap();
    let result = minimum_node_span_repair::<Prime<2>>(&generator, &[0], &target, 4);
    assert!(matches!(
        result,
        Err(ApplicationError::Matrix(MatrixError::FieldMismatch))
    ));
}
