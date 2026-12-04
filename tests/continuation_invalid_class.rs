use ergodis::continuation::compile_continuation_hierarchy;
use ergodis::observational::{CertificatePolicy, FinitePresentation};

#[test]
fn identity_projection_refuses_an_unknown_class() {
    let presentation = FinitePresentation::new([1], [0], []).unwrap();
    let hierarchy =
        compile_continuation_hierarchy(&presentation, &[&[]], CertificatePolicy::QuotientOnly)
            .unwrap();
    assert_eq!(hierarchy.project_class(0, 0, 0), Some(0));
    assert_eq!(hierarchy.project_class(0, 1, 0), None);
    assert_eq!(hierarchy.project_class(1, 0, 0), None);
    assert_eq!(hierarchy.project_class(0, 0, 1), None);
    assert_eq!(
        hierarchy.project_class(0, u32::MAX, 0),
        None,
        "the identity projection must still validate membership in its source level"
    );
}
