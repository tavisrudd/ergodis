//! Word-packed membership bitmaps shared by the arithmetic kernels.
//!
//! One representation serves both the dynamically sized reachability rows of
//! the bounded subset-sum plan and the fixed-width sumset kernel: a flat
//! little-endian `u64` word array indexed by bit position. The dynamic callers
//! borrow a `&mut [u64]` row out of a presized workspace; the fixed-width
//! callers use [`FixedBitmap`], which is a `#[repr(transparent)]` wrapper over
//! `[u64; WORDS]` and therefore carries no owned container into a hot record.

/// Set the bit at `index` in a word-packed bitmap.
///
/// # Panics
///
/// Panics when `index` is outside `words`.
#[inline]
pub fn set_bit(words: &mut [u64], index: usize) {
    words[index / 64] |= 1_u64 << (index % 64);
}

/// Read the bit at `index` from a word-packed bitmap.
///
/// # Panics
///
/// Panics when `index` is outside `words`.
#[inline]
pub fn get_bit(words: &[u64], index: usize) -> bool {
    words[index / 64] & (1_u64 << (index % 64)) != 0
}

/// A fixed-width membership bitmap over `0..64 * WORDS`.
///
/// The width is a compile-time constant so the kernels that consume it stay
/// branch-free on size and allocate nothing. `WORDS` must be a power of two
/// wherever the universe is required to be closed under `XOR`; the sumset
/// kernel asserts that at compile time.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FixedBitmap<const WORDS: usize> {
    words: [u64; WORDS],
}

impl<const WORDS: usize> Default for FixedBitmap<WORDS> {
    fn default() -> Self {
        Self::empty()
    }
}

impl<const WORDS: usize> FixedBitmap<WORDS> {
    /// The number of representable values.
    pub const WIDTH: usize = 64 * WORDS;

    /// An empty bitmap.
    pub const fn empty() -> Self {
        Self { words: [0; WORDS] }
    }

    /// The bitmap containing every representable value.
    pub const fn full() -> Self {
        Self {
            words: [u64::MAX; WORDS],
        }
    }

    /// Wrap raw words.
    pub const fn from_words(words: [u64; WORDS]) -> Self {
        Self { words }
    }

    /// The raw words.
    pub const fn words(&self) -> &[u64; WORDS] {
        &self.words
    }

    /// The raw words, mutably.
    pub fn words_mut(&mut self) -> &mut [u64; WORDS] {
        &mut self.words
    }

    /// Clear every bit.
    pub fn clear(&mut self) {
        self.words = [0; WORDS];
    }

    /// Whether `value` is a member. Values at or above [`Self::WIDTH`] are not
    /// members.
    #[inline]
    pub fn contains(&self, value: u32) -> bool {
        let index = value as usize;
        index < Self::WIDTH && get_bit(&self.words, index)
    }

    /// Insert `value`, ignoring values at or above [`Self::WIDTH`].
    #[inline]
    pub fn insert(&mut self, value: u32) {
        let index = value as usize;
        if index < Self::WIDTH {
            set_bit(&mut self.words, index);
        }
    }

    /// Whether every representable value is a member.
    #[inline]
    pub fn is_full(&self) -> bool {
        self.words.iter().all(|&word| word == u64::MAX)
    }

    /// Whether no value is a member.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.words.iter().all(|&word| word == 0)
    }

    /// The number of members.
    pub fn len(&self) -> u32 {
        self.words.iter().map(|word| word.count_ones()).sum()
    }
}

#[cfg(test)]
mod tests;
