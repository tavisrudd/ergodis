use super::{lower::Rir, Limits, Workspace};

fn check_maximum_depth_reservation() {
    let limits = Limits {
        source_bytes: 0,
        tokens: 0,
        nodes: 0,
        depth: u32::MAX,
        symbols: 0,
        binders: 0,
        relations: 0,
        rules: 0,
        literals: 0,
        terms: 0,
        values: 0,
        disjuncts: 0,
    };
    assert!(Rir::new(limits).is_err());
    assert!(Workspace::new(limits).is_err());
}

#[test]
fn constructors_refuse_unrepresentable_depth() {
    check_maximum_depth_reservation();
}

// Test-only entry for the standalone WASM cdylib runner, which has no libtest
// host. It executes the same assertions as the registered unit test.
#[unsafe(no_mangle)]
pub extern "C" fn rel_frontend_reservation_audit() {
    check_maximum_depth_reservation();
}
