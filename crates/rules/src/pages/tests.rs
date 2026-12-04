use super::*;

#[test]
fn every_nonempty_reservation_starts_on_a_cache_line() {
    for len in 1..=128 {
        let words = Pages::<u32>::zeroed(len).unwrap();
        assert_eq!(words.as_ptr() as usize % STAGGER_STEP, 0);
        let words = Pages::<u64>::zeroed(len).unwrap();
        assert_eq!(words.as_ptr() as usize % STAGGER_STEP, 0);
    }
}

#[test]
fn portable_reservations_obey_cache_line_alignment_and_release_layout() {
    for bytes in [1, 4, 8, 63, 64, 65, 4097] {
        let ptr = portable::reserve(bytes, STAGGER_STEP).unwrap();
        assert_eq!(ptr as usize % STAGGER_STEP, 0);
        // SAFETY: the fresh allocation contains exactly `bytes` initialized
        // bytes. No reference survives the matching release below.
        unsafe {
            let values = std::slice::from_raw_parts_mut(ptr, bytes);
            assert!(values.iter().all(|&value| value == 0));
            values[bytes - 1] = 7;
            assert_eq!(values[bytes - 1], 7);
            portable::advise_huge(ptr, bytes);
            portable::release(ptr, bytes, STAGGER_STEP);
        }
    }
}

#[test]
fn a_reservation_reads_as_zero_and_writes_back() {
    let mut pages: Pages<u32> = Pages::zeroed(4096).unwrap();
    assert_eq!(pages.len(), 4096);
    assert!(pages.iter().all(|&value| value == 0));
    pages[0] = 7;
    pages[4095] = 9;
    assert_eq!(pages[0], 7);
    assert_eq!(pages[4095], 9);
    assert_eq!(pages[2048], 0);
}

#[test]
fn an_empty_reservation_maps_nothing() {
    let pages: Pages<u64> = Pages::zeroed(0).unwrap();
    assert!(pages.is_empty());
    let pages: Pages<u64> = Pages::empty();
    assert!(pages.is_empty());
}

#[test]
fn a_reservation_far_larger_than_memory_is_refused_rather_than_committed() {
    // Address space this host cannot back at all: the reservation must come
    // back as `Budget` on the ordinary result path, never as a panic.
    let huge = usize::MAX / 8;
    assert!(Pages::<u32>::zeroed(huge).is_err());
}

#[test]
fn a_reservation_of_many_gibibytes_is_accepted_and_costs_nothing_until_touched() {
    // Four gibibytes of `u32`, which `MAP_NORESERVE` grants on a host with
    // far less free memory because nothing is committed until a write.
    let Ok(mut pages) = Pages::<u32>::zeroed(1 << 30) else {
        // A host without overcommit refuses this, and that refusal is the
        // designed bounded path rather than a failure of the test.
        return;
    };
    assert_eq!(pages[1 << 29], 0);
    pages[1 << 29] = 1;
    assert_eq!(pages[1 << 29], 1);
    assert_eq!(pages[(1 << 29) + 1], 0);
}

/// This process's mapped address space in kibibytes, from the kernel's own
/// counter. `VmSize` and not `VmRSS`: a leaked `MAP_NORESERVE` reservation
/// costs address space and commits nothing, so a resident-set counter would
/// not see it at all.
#[cfg(target_os = "linux")]
fn virtual_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmSize:"))
        .and_then(|value| value.split_whitespace().next())
        .and_then(|value| value.parse().ok())
        .unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn a_dropped_reservation_releases_the_whole_mapping_and_not_the_staggered_slice() {
    // The mapping is `unsafe` code, and the single most likely way to get
    // it wrong is to release `ptr` — the staggered pointer the
    // caller sees — rather than `base`. `munmap` on an address that is not
    // page aligned fails with `EINVAL`, so every reservation whose stagger
    // is non-zero would leak its whole length while every other test in the
    // crate still passed. A correct `Drop` leaves `VmSize` where it
    // started; releasing `ptr` leaks every reservation whose stagger is
    // non-zero, which is about fifty gibibytes over this loop.
    //
    // Two hundred reservations rather than one, because the stagger rotates
    // over sixty-four offsets and only the zero offset survives the wrong
    // release. The slack is generous against the leak it catches: a sibling
    // test in this binary reserves four gibibytes, and the leak is fifty.
    const RESERVATIONS: usize = 200;
    const VALUES: usize = 64 << 20; // 256 MiB of `u32`.
    const SLACK_KIB: u64 = 8 << 20; // Eight gibibytes.

    let before = virtual_kib();
    for _ in 0..RESERVATIONS {
        let mut pages: Pages<u32> = Pages::zeroed(VALUES).unwrap();
        // Touch it, so the reservation is one the kernel really made.
        pages[VALUES - 1] = 3;
        assert_eq!(pages[VALUES - 1], 3);
    }
    let after = virtual_kib();
    assert!(
        after <= before + SLACK_KIB,
        "address space grew from {before} KiB to {after} KiB over {RESERVATIONS} \
             reservations, so a dropped reservation is not being released"
    );
}

#[test]
fn the_huge_page_hint_is_accepted_and_changes_no_value() {
    let mut pages: Pages<u64> = Pages::zeroed(1 << 20).unwrap();
    pages.advise_huge();
    pages[7] = 11;
    assert_eq!(pages[7], 11);
    assert_eq!(pages[8], 0);
}
