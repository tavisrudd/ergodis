//! Inline operations on prepared slices.

/// Copy byte slices whose lengths must be equal.
///
/// Fixed-width operations avoid an out-of-line runtime-length `memcpy` call
/// on short incumbent copies. Debug builds assert the equal-length invariant.
#[inline]
pub(crate) fn copy_bytes_inline(mut destination: &mut [u8], mut source: &[u8]) {
    debug_assert_eq!(destination.len(), source.len(), "copy lengths must match");
    while source.len() >= 8 {
        destination[..8].copy_from_slice(&source[..8]);
        source = &source[8..];
        destination = &mut destination[8..];
    }
    if source.len() >= 4 {
        destination[..4].copy_from_slice(&source[..4]);
        source = &source[4..];
        destination = &mut destination[4..];
    }
    if source.len() >= 2 {
        destination[..2].copy_from_slice(&source[..2]);
        source = &source[2..];
        destination = &mut destination[2..];
    }
    if let Some(&last) = source.first() {
        destination[0] = last;
    }
}

#[cfg(test)]
mod tests;
