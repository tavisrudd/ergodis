use super::*;
use std::alloc::Layout;

#[test]
fn allocation_zeroing_and_reallocation_count_but_deallocation_does_not() {
    let layout = Layout::from_size_align(8, 8).unwrap();
    let (value, events) = counted(|| {
        // SAFETY: the requested layout is valid and the pointer is checked before use.
        let pointer = unsafe { std::alloc::alloc(layout) };
        assert!(!pointer.is_null());
        std::hint::black_box(pointer);
        // SAFETY: this is the live allocation's original pointer and layout.
        let pointer = unsafe { std::alloc::realloc(pointer, layout, 16) };
        assert!(!pointer.is_null());
        let larger = Layout::from_size_align(16, 8).unwrap();
        // SAFETY: the resized pointer and its current layout match.
        unsafe { std::alloc::dealloc(pointer, larger) };
        // SAFETY: the requested layout is valid; successful allocation is checked.
        let zeroed = unsafe { std::alloc::alloc_zeroed(layout) };
        assert!(!zeroed.is_null());
        // SAFETY: the allocation contains at least one initialized zero byte.
        assert_eq!(unsafe { zeroed.read() }, 0);
        std::hint::black_box(zeroed);
        // SAFETY: the pointer and layout describe the live zeroed allocation.
        unsafe { std::alloc::dealloc(zeroed, layout) };
        37
    });
    assert_eq!((value, events), (37, 3));
}

#[test]
fn counted_unwinding_restores_the_shared_measurement() {
    let panic = std::panic::catch_unwind(|| counted(|| panic!("operation")));
    assert!(panic.is_err());
    assert_eq!(counted(|| 19), (19, 0));
}

#[test]
fn separate_boundaries_share_events_and_survive_thread_exit() {
    std::thread::spawn(|| {
        begin_tracking();
        std::hint::black_box(Box::new(7_u64));
        assert_eq!(end_tracking(), 1);
        begin_tracking();
    })
    .join()
    .unwrap();
}
