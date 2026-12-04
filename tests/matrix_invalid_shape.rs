use ergodis::Matrix;

#[test]
fn deserialized_bad_shape_is_refused_before_transposition() {
    let valid = Matrix::new::<2>(1, 1, vec![1]).unwrap();
    let mut encoded = serde_json::to_value(valid).unwrap();
    encoded["rows"] = 2.into();
    let attempt = std::panic::catch_unwind(|| match serde_json::from_value::<Matrix>(encoded) {
        Err(_) => true,
        Ok(matrix) => matrix.transpose::<2>().is_err(),
    });
    assert!(
        attempt.is_ok(),
        "malformed matrix shape must be refused without panicking"
    );
    assert!(
        attempt.unwrap(),
        "deserialization or transpose must refuse inconsistent dimensions"
    );
}

#[test]
fn matrix_deserialization_validates_entries_and_field_presentation() {
    let matrix = Matrix::new::<2>(1, 1, vec![1]).unwrap();
    let valid = serde_json::to_value(&matrix).unwrap();
    assert_eq!(
        serde_json::from_value::<Matrix>(valid.clone()).unwrap(),
        matrix
    );
    for (key, value) in [
        ("data", serde_json::json!([2])),
        ("field", serde_json::json!(0)),
    ] {
        let mut invalid = valid.clone();
        invalid[key] = value;
        assert!(serde_json::from_value::<Matrix>(invalid).is_err());
    }
    for field in [
        ergodis::SmallField::new(2, 8).unwrap(),
        ergodis::SmallField::from_modulus(2, &[1, 0, 1, 1]).unwrap(),
    ] {
        let matrix = Matrix::new_with_field(&field, 1, 1, vec![1]).unwrap();
        let encoded = serde_json::to_string(&matrix).unwrap();
        assert_eq!(serde_json::from_str::<Matrix>(&encoded).unwrap(), matrix);
    }
}
