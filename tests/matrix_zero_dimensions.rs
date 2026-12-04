use ergodis::{Matrix, MatrixError};

#[test]
fn zero_matrix_dimensions_are_checked_before_allocation() {
    let attempt = std::panic::catch_unwind(|| Matrix::zeros::<2>(usize::MAX, 2));
    assert!(
        attempt.is_ok(),
        "unrepresentable dimensions must be refused before allocating"
    );
    assert_eq!(attempt.unwrap(), Err(MatrixError::DimensionOverflow));
}

#[test]
fn zero_matrix_dimension_boundaries_remain_exact() {
    assert_eq!(
        Matrix::zeros::<2>(0, 1 << 16),
        Err(MatrixError::DimensionOverflow)
    );
    assert_eq!(
        Matrix::zeros::<2>(1 << 16, 0),
        Err(MatrixError::DimensionOverflow)
    );
    let empty = Matrix::zeros::<2>(u16::MAX as usize, 0).unwrap();
    assert_eq!(empty.rows(), u16::MAX as usize);
    assert_eq!(empty.cols(), 0);
    assert!(empty.as_slice().is_empty());
}
