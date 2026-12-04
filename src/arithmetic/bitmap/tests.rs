use super::*;

#[test]
fn fixed_bitmap_round_trips_membership() {
    let mut bitmap = FixedBitmap::<4>::empty();
    assert!(bitmap.is_empty());
    for value in [0_u32, 3, 64, 129, 255] {
        bitmap.insert(value);
    }
    bitmap.insert(256);
    assert_eq!(bitmap.len(), 5);
    for value in 0..256_u32 {
        assert_eq!(
            bitmap.contains(value),
            [0, 3, 64, 129, 255].contains(&value)
        );
    }
    assert!(!bitmap.contains(256));
    assert!(FixedBitmap::<4>::full().is_full());
    bitmap.clear();
    assert!(bitmap.is_empty());
}

#[test]
fn word_helpers_agree_with_the_fixed_wrapper() {
    let mut words = [0_u64; 8];
    set_bit(&mut words, 100);
    assert!(get_bit(&words, 100));
    assert!(!get_bit(&words, 101));
    assert!(FixedBitmap::from_words(words).contains(100));
}
