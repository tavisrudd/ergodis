use super::copy_bytes_inline;

#[test]
fn copy_preserves_every_tail_and_adjacent_byte() {
    let source: Vec<u8> = (0..97).collect();
    for length in 0..=source.len() {
        let mut destination = [u8::MAX; 99];
        copy_bytes_inline(&mut destination[1..length + 1], &source[..length]);
        assert_eq!(&destination[1..length + 1], &source[..length]);
        assert_eq!(destination[0], u8::MAX);
        assert!(destination[length + 1..]
            .iter()
            .all(|&entry| entry == u8::MAX));
    }
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "copy lengths must match")]
fn unequal_lengths_are_rejected() {
    copy_bytes_inline(&mut [0; 2], &[1]);
}
