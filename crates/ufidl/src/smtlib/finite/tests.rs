use super::*;

#[test]
fn a_sum_past_128_bits_is_noted_as_overflow() {
    // Coefficients past the input's validated limits, which only a direct
    // call can give, make the sum overflow rather than read undetermined.
    let entries = [(1, i64::MAX); 4];
    let (val, known) = ([0, i64::MAX], [true, true]);
    let mut flags = Flags::default();
    assert_eq!(weighted_sum(&entries, 0, &val, &known, &mut flags), None);
    assert!(flags.overflow);
    let mut flags = Flags::default();
    assert_eq!(
        weighted_sum(&entries[..1], 0, &val, &known, &mut flags),
        Some(i128::from(i64::MAX) * i128::from(i64::MAX))
    );
    assert!(!flags.overflow);
}
