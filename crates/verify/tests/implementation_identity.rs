use ergodis_test_alloc as test_alloc;

#[test]
fn repeated_identity_lookups_allocate_nothing() {
    let contract = ergodis_contract::implementation_identity();
    let checker = ergodis_verify::implementation_identity();
    let (_, events) = test_alloc::measure_current_thread_allocations(|| {
        let guard = test_alloc::HotLoopAllocationGuard::enter();
        for _ in 0..10_000 {
            assert_eq!(
                std::hint::black_box(ergodis_contract::implementation_identity()),
                contract
            );
            assert_eq!(
                std::hint::black_box(ergodis_verify::implementation_identity()),
                checker
            );
        }
        drop(guard);
    });
    assert_eq!(events, test_alloc::AllocationEvents::default());
}
