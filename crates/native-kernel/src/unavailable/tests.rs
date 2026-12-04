use super::*;
#[test]
fn unsupported_backends_have_no_capability() {
    assert!(Supported::detect().is_none());
}

#[test]
fn unavailable_compile_and_scan_do_no_work() {
    let lanes = [[0; 16]; 4];
    let deltas = [0; 32];
    let program = crate::Program::new(&[], &[], &lanes, &deltas).unwrap();
    let result = compile(Supported(()), &program, |_| -> Result<(), ()> {
        panic!("unavailable backend charged work")
    });
    assert!(result.unwrap().is_none());
    assert!(Kernel(()).scan(0, 1).is_none());
}
