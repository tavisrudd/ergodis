use super::*;

const PROGRAM: &[u8] = include_bytes!("../../tests/distance.json");

#[test]
fn the_certificate_is_the_recorded_one() {
    let expected: Value =
        serde_json::from_str(include_str!("../../tests/distance.certificate.json")).unwrap();
    assert_eq!(certify_json(PROGRAM, false).unwrap(), expected);
}

#[test]
fn support_names_a_rule_for_each_value() {
    let certificate = certify_json(PROGRAM, true).unwrap();
    let count = |field: &str| certificate[field].as_array().unwrap().len();
    assert_eq!(count("witnesses"), count("values"));
}

#[test]
fn an_error_names_the_failed_step() {
    let error = certify_json(b"{}", false).unwrap_err().to_string();
    assert!(
        error.starts_with("invalid finite weighted-rule program: "),
        "{error}"
    );
}
