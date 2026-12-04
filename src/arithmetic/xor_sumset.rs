//! Fixed-width allocation-free `XOR` sumsets on membership bitmaps.
//!
//! For two subsets `L` and `R` of the elementary abelian group of order
//! `64 * WORDS` and a fixed `offset`, the kernel accumulates
//! `{ l ^ r ^ offset : l in L, r in R }` into an output bitmap. The universe
//! must be closed under `XOR`, so `WORDS` is required to be a power of two;
//! that is asserted at compile time in every entry point.
//!
//! The kernel iterates set bits with `trailing_zeros`, writes only into the
//! caller's bitmap, and allocates nothing.

use super::bitmap::FixedBitmap;

#[inline]
const fn assert_power_of_two_words<const WORDS: usize>() {
    assert!(
        WORDS != 0 && WORDS.count_ones() == 1,
        "the sumset universe must be closed under XOR, so WORDS must be a power of two"
    );
}

/// Accumulate `left ^ right ^ offset` into `output`.
///
/// `offset` is reduced modulo the universe width. The two saturation fast
/// paths are exact: an already full output cannot grow, and a full nonempty
/// operand makes the result the whole universe because `XOR` by a fixed value
/// is a bijection.
pub fn xor_sumset_into<const WORDS: usize>(
    output: &mut FixedBitmap<WORDS>,
    left: &FixedBitmap<WORDS>,
    right: &FixedBitmap<WORDS>,
    offset: u32,
) {
    const { assert_power_of_two_words::<WORDS>() };
    if output.is_full() || left.is_empty() || right.is_empty() {
        return;
    }
    if left.is_full() || right.is_full() {
        *output = FixedBitmap::full();
        return;
    }
    let offset = offset & (FixedBitmap::<WORDS>::WIDTH as u32 - 1);
    let left_words = *left.words();
    let right_words = *right.words();
    let output_words = output.words_mut();
    for (left_word_index, &left_word) in left_words.iter().enumerate() {
        let mut left_bits = left_word;
        while left_bits != 0 {
            let left_value = (left_word_index * 64) as u32 + left_bits.trailing_zeros();
            left_bits &= left_bits - 1;
            let partial = left_value ^ offset;
            for (right_word_index, &right_word) in right_words.iter().enumerate() {
                let mut right_bits = right_word;
                while right_bits != 0 {
                    let right_value = (right_word_index * 64) as u32 + right_bits.trailing_zeros();
                    right_bits &= right_bits - 1;
                    let value = (partial ^ right_value) as usize;
                    output_words[value / 64] |= 1_u64 << (value % 64);
                }
            }
        }
    }
}

/// The 256-element instantiation, over a four-word bitmap.
#[inline]
pub fn xor_sumset_256_into(
    output: &mut FixedBitmap<4>,
    left: &FixedBitmap<4>,
    right: &FixedBitmap<4>,
    offset: u8,
) {
    xor_sumset_into(output, left, right, u32::from(offset));
}

#[cfg(test)]
mod tests;
