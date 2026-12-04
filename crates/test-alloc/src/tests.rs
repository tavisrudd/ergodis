use super::*;

#[test]
fn worker_events_require_and_obey_explicit_measurement_propagation() {
    let (_, unpropagated) = measure_allocations(|| {
        // The caller's guard covers no event; only the worker allocates.
        drop(HotLoopAllocationGuard::enter());
        std::thread::scope(|scope| {
            scope
                .spawn(|| std::hint::black_box(Box::new(7_u64)))
                .join()
                .unwrap();
        });
    });
    assert_eq!(unpropagated, AllocationEvents::default());

    let (_, propagated) = measure_allocations(|| {
        let measurement = current_measurement();
        std::thread::scope(|scope| {
            scope
                .spawn(move || {
                    let _guard = HotLoopAllocationGuard::enter_for(&measurement);
                    std::hint::black_box(Box::new(7_u64));
                })
                .join()
                .unwrap();
        });
    });
    assert!(propagated.allocations > 0);
    assert!(propagated.deallocations > 0);
}

#[test]
#[should_panic(expected = "no hot-loop allocation guard was entered")]
fn measuring_without_a_guard_refuses_to_report_zero() {
    measure_allocations(|| std::hint::black_box(Box::new(7_u64)));
}

#[test]
fn panicking_measurement_restores_the_allocator_state() {
    let failure = std::panic::catch_unwind(|| {
        measure_current_thread_allocations(|| panic!("intentional measurement failure"));
    });
    assert!(failure.is_err());
    let (_, events) = measure_current_thread_allocations(|| {});
    assert_eq!(events, AllocationEvents::default());
}

mod legacy;

#[test]
fn heap_peak_includes_setup_retention_and_reallocation() {
    let (retained, peak) = peak_bytes(|| {
        let mut retained = Vec::<u8>::with_capacity(128);
        retained.resize(128, 7);
        retained.reserve_exact(128);
        let (_, events) = measure_current_thread_allocations(|| {
            assert_eq!(retained[0], 7);
        });
        assert_eq!(events, AllocationEvents::default());
        let scratch = vec![0_u8; 64];
        std::hint::black_box(&scratch);
        retained
    });
    assert_eq!(peak, 128 + retained.capacity());
    assert_eq!(retained.len(), 128);
    drop(retained);
    assert_eq!(peak_bytes(|| ()).1, 0);
}

#[test]
fn relocating_growth_includes_old_and_new_allocations() {
    // A large alignment forces System to allocate a replacement on growth.
    let old = Layout::from_size_align(128, 4096).unwrap();
    let (_, peak) = peak_bytes(|| {
        // SAFETY: layouts are nonzero and the live pointer retains its original layout.
        unsafe {
            let initial = std::alloc::alloc(old);
            assert!(!initial.is_null());
            initial.write(7);
            let replacement = std::alloc::realloc(initial, old, 256);
            assert!(!replacement.is_null());
            assert_ne!(initial, replacement);
            assert_eq!(replacement.read(), 7);
            std::alloc::dealloc(replacement, Layout::from_size_align(256, 4096).unwrap());
        }
    });
    assert_eq!(peak, 128 + 256);
}
