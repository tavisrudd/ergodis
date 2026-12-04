use super::*;

#[test]
fn reservation_failures_report_the_callers_bound() {
    let bound = Refusal::capacity(Resource::Work, 7);
    // The byte size overflows usize.
    assert_eq!(reserve::<u64>(usize::MAX, bound).err(), Some(bound));
    // The size fits a layout, but no allocator can supply 2^62 bytes.
    assert_eq!(reserve::<u8>(1 << 62, bound).err(), Some(bound));
    assert_eq!(reserve::<u32>(3, bound).map(|v| v.capacity()), Ok(3));
}
