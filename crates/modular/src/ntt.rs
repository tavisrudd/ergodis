//! Number-theoretic transforms modulo word-size primes.
//!
//! A prime `p = c 2^k + 1` has roots of unity of every order `2^j <= 2^k`,
//! so cyclic convolution of length `2^j` reduces to two forward transforms,
//! a pointwise product and one inverse transform. Every value is a reduced
//! residue in Montgomery form; the transforms are linear, so they commute
//! with that encoding.
//!
//! The forward transform is decimation in frequency and leaves its output in
//! bit-reversed order. The inverse is decimation in time from bit-reversed
//! input. Convolution never needs the permutation itself.

use thiserror::Error;

use crate::montgomery::Montgomery;
use crate::primality::{factor_u64, is_prime_u64};

#[cfg(test)]
mod tests;

/// Every prime from [`ntt_primes`] lies below this bound, which leaves two
/// spare bits in a `u64` residue.
pub const NTT_PRIME_BOUND: u64 = 1 << 62;

/// Products with at most this many coefficients in the shorter factor use
/// schoolbook multiplication.
const SCHOOLBOOK_LIMIT: usize = 32;

/// Why transform tables could not be built for a prime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum NttError {
    /// The modulus is not an odd prime below [`NTT_PRIME_BOUND`].
    #[error("the transform modulus must be an odd prime below 2^62")]
    NotPrime,
    /// The requested length is not a power of two of at least 2.
    #[error("the transform length must be a power of two of at least 2")]
    LengthNotPowerOfTwo,
    /// The prime has no root of unity of the requested order.
    #[error("the prime has no root of unity of the requested transform length")]
    LengthExceedsTwoAdicity,
    /// A table of the requested length does not fit in the address space.
    #[error("the transform tables do not fit in the address space")]
    LengthTooLarge,
}

/// Primes `c 2^k + 1` below [`NTT_PRIME_BOUND`] with `k >= two_adicity`,
/// largest first. The sequence is deterministic, and it is empty when no
/// such prime exists.
///
/// # Panics
///
/// Panics unless `1 <= two_adicity <= 61`.
pub fn ntt_primes(two_adicity: u32) -> impl Iterator<Item = u64> {
    assert!(
        (1..=61).contains(&two_adicity),
        "two-adicity must lie in 1..=61"
    );
    let step = 1u64 << two_adicity;
    let largest_multiplier = (NTT_PRIME_BOUND - 2) >> two_adicity;
    (1..=largest_multiplier)
        .rev()
        .map(move |multiplier| multiplier * step + 1)
        .filter(|&candidate| is_prime_u64(candidate))
}

/// Transform tables for one prime and every power-of-two length up to a
/// fixed maximum.
#[derive(Clone, Debug)]
pub struct NttPrime {
    field: Montgomery,
    /// Entry `half + j` holds `w^j` for a primitive root `w` of order
    /// `2 half`; entry 0 is unused.
    forward_roots: Box<[u64]>,
    /// The inverses of the entries of `forward_roots`.
    inverse_roots: Box<[u64]>,
    /// Entry `j` holds the Montgomery form of `2^{-j}`.
    inverse_lengths: [u64; 64],
}

impl NttPrime {
    /// Tables for transforms of every power-of-two length up to `max_len`.
    /// The prime and length are checked before anything is allocated.
    pub fn new(prime: u64, max_len: usize) -> Result<Self, NttError> {
        admit(prime, max_len)?;
        let mut tables = Self {
            field: Montgomery::new(prime),
            forward_roots: vec![0u64; max_len].into_boxed_slice(),
            inverse_roots: vec![0u64; max_len].into_boxed_slice(),
            inverse_lengths: [0u64; 64],
        };
        tables.fill();
        Ok(tables)
    }

    /// Refill the tables in place for another prime with the same maximum
    /// length. On error the tables are left unchanged.
    pub fn rebind(&mut self, prime: u64) -> Result<(), NttError> {
        admit(prime, self.forward_roots.len())?;
        self.field = Montgomery::new(prime);
        self.fill();
        Ok(())
    }

    /// Fill every table for the admitted prime in `self.field`.
    fn fill(&mut self) {
        let max_len = self.forward_roots.len();
        let field = self.field;
        let prime = field.modulus();
        let generator = multiplicative_generator(&field);
        let mut half = 1usize;
        while half < max_len {
            let root = field.pow(generator, (prime - 1) / (2 * half as u64));
            let root_inverse = field.inverse_prime(root);
            let mut power = field.one();
            let mut power_inverse = field.one();
            for j in 0..half {
                self.forward_roots[half + j] = power;
                self.inverse_roots[half + j] = power_inverse;
                power = field.mul(power, root);
                power_inverse = field.mul(power_inverse, root_inverse);
            }
            half *= 2;
        }
        let inverse_two = field.inverse_prime(field.to_montgomery(2));
        let mut scale = field.one();
        for entry in &mut self.inverse_lengths {
            *entry = scale;
            scale = field.mul(scale, inverse_two);
        }
    }

    /// The prime field the transforms work in.
    #[inline(always)]
    pub fn field(&self) -> &Montgomery {
        &self.field
    }

    /// The longest supported transform.
    #[inline(always)]
    pub fn max_len(&self) -> usize {
        self.forward_roots.len()
    }

    /// Forward transform in place, from natural to bit-reversed order.
    ///
    /// # Panics
    ///
    /// Panics unless the length is a power of two between 2 and
    /// [`Self::max_len`].
    pub fn forward(&self, values: &mut [u64]) {
        let len = self.checked_len(values);
        let field = self.field;
        let mut half = len / 2;
        while half >= 1 {
            let roots = &self.forward_roots[half..2 * half];
            for block in values.chunks_exact_mut(2 * half) {
                let (low, high) = block.split_at_mut(half);
                for ((x, y), &root) in low.iter_mut().zip(high.iter_mut()).zip(roots) {
                    let (u, v) = (*x, *y);
                    *x = field.add(u, v);
                    *y = field.mul(field.sub(u, v), root);
                }
            }
            half /= 2;
        }
    }

    /// Inverse transform in place, from bit-reversed to natural order,
    /// including the division by the length.
    ///
    /// # Panics
    ///
    /// Panics unless the length is a power of two between 2 and
    /// [`Self::max_len`].
    pub fn inverse(&self, values: &mut [u64]) {
        let len = self.checked_len(values);
        let field = self.field;
        let mut half = 1;
        while half < len {
            let roots = &self.inverse_roots[half..2 * half];
            for block in values.chunks_exact_mut(2 * half) {
                let (low, high) = block.split_at_mut(half);
                for ((x, y), &root) in low.iter_mut().zip(high.iter_mut()).zip(roots) {
                    let u = *x;
                    let v = field.mul(*y, root);
                    *x = field.add(u, v);
                    *y = field.sub(u, v);
                }
            }
            half *= 2;
        }
        let scale = self.inverse_lengths[len.trailing_zeros() as usize];
        for value in values.iter_mut() {
            *value = field.mul(*value, scale);
        }
    }

    fn checked_len(&self, values: &[u64]) -> usize {
        let len = values.len();
        assert!(
            len >= 2 && len.is_power_of_two() && len <= self.max_len(),
            "transform length must be a power of two between 2 and the table length"
        );
        len
    }
}

/// Check that `prime` is an odd prime below [`NTT_PRIME_BOUND`] with a root
/// of unity of order `max_len`, a power of two of at least 2 whose tables
/// fit in the address space.
fn admit(prime: u64, max_len: usize) -> Result<(), NttError> {
    if max_len < 2 || !max_len.is_power_of_two() {
        return Err(NttError::LengthNotPowerOfTwo);
    }
    if core::alloc::Layout::array::<u64>(max_len).is_err() {
        return Err(NttError::LengthTooLarge);
    }
    if !(3..NTT_PRIME_BOUND).contains(&prime) || !is_prime_u64(prime) {
        return Err(NttError::NotPrime);
    }
    if !(prime - 1).is_multiple_of(max_len as u64) {
        return Err(NttError::LengthExceedsTwoAdicity);
    }
    Ok(())
}

/// The least generator of the multiplicative group of a prime field, in
/// Montgomery form.
fn multiplicative_generator(field: &Montgomery) -> u64 {
    let group_order = field.modulus() - 1;
    let factorisation = factor_u64(group_order);
    (2..)
        .map(|candidate| field.to_montgomery(candidate))
        .find(|&candidate| {
            factorisation
                .primes()
                .iter()
                .all(|&q| field.pow(candidate, group_order / q) != field.one())
        })
        .expect("a prime field has a multiplicative generator")
}

/// Presized buffers for truncated products modulo one prime.
#[derive(Clone, Debug)]
pub(crate) struct Multiplier {
    left: Box<[u64]>,
    right: Box<[u64]>,
}

impl Multiplier {
    /// Buffers for products whose transform length is at most `max_len`.
    pub(crate) fn new(max_len: usize) -> Self {
        Self {
            left: vec![0u64; max_len].into_boxed_slice(),
            right: vec![0u64; max_len].into_boxed_slice(),
        }
    }

    /// The transform length needed for every product of factors with these
    /// coefficient counts, truncated to `out_len` coefficients.
    fn required_len(left_len: usize, right_len: usize, out_len: usize) -> usize {
        let left_len = left_len.min(out_len);
        let right_len = right_len.min(out_len);
        if left_len == 0 || right_len == 0 {
            return 0;
        }
        (left_len + right_len - 1).next_power_of_two().max(2)
    }

    /// Write the first `out.len()` coefficients of `left * right` into `out`.
    /// Coefficients are residues in Montgomery form, lowest degree first.
    ///
    /// # Panics
    ///
    /// Panics when the product needs a longer transform than the prime's
    /// tables or this workspace hold.
    pub(crate) fn multiply(
        &mut self,
        prime: &NttPrime,
        left: &[u64],
        right: &[u64],
        out: &mut [u64],
    ) {
        #[cfg(test)]
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        let out_len = out.len();
        let left = &left[..left.len().min(out_len)];
        let right = &right[..right.len().min(out_len)];
        if left.is_empty() || right.is_empty() {
            out.fill(0);
            return;
        }
        if left.len().min(right.len()) <= SCHOOLBOOK_LIMIT {
            schoolbook(prime.field(), left, right, out);
            return;
        }
        let len = Self::required_len(left.len(), right.len(), out_len);
        self.check_len(prime, len);
        let (buffer_left, buffer_right) = (&mut self.left[..len], &mut self.right[..len]);
        buffer_left[..left.len()].copy_from_slice(left);
        buffer_left[left.len()..].fill(0);
        buffer_right[..right.len()].copy_from_slice(right);
        buffer_right[right.len()..].fill(0);
        self.convolve(prime, len);
        let product_len = (left.len() + right.len() - 1).min(out_len);
        out[..product_len].copy_from_slice(&self.left[..product_len]);
        out[product_len..].fill(0);
    }

    /// The transform length [`Self::middle_product`] needs for these sizes.
    fn middle_product_len(weights_len: usize, out_len: usize) -> usize {
        if weights_len == 0 || out_len == 0 {
            return 0;
        }
        (weights_len + out_len - 1).next_power_of_two().max(2)
    }

    /// Write `out[j] = sum_i weights[i] * series[i + j]` for every `j`, the
    /// transpose of multiplication by `weights`. Missing terms of `series`
    /// count as zero.
    ///
    /// # Panics
    ///
    /// Panics when the product needs a longer transform than the prime's
    /// tables or this workspace hold.
    pub(crate) fn middle_product(
        &mut self,
        prime: &NttPrime,
        weights: &[u64],
        series: &[u64],
        out: &mut [u64],
    ) {
        #[cfg(test)]
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        let out_len = out.len();
        if weights.is_empty() {
            out.fill(0);
            return;
        }
        let series = &series[..series.len().min(weights.len() - 1 + out_len)];
        if weights.len().min(out_len) <= SCHOOLBOOK_LIMIT {
            let field = prime.field();
            for (j, slot) in out.iter_mut().enumerate() {
                let tail = series.get(j..).unwrap_or(&[]);
                *slot = weights
                    .iter()
                    .zip(tail)
                    .fold(0, |acc, (&w, &c)| field.add(acc, field.mul(w, c)));
            }
            return;
        }
        // A cyclic product of this length wraps only the coefficients below
        // weights.len() - 1, which the middle product discards.
        let len = Self::middle_product_len(weights.len(), out_len);
        self.check_len(prime, len);
        let (buffer_left, buffer_right) = (&mut self.left[..len], &mut self.right[..len]);
        for (slot, &w) in buffer_left.iter_mut().zip(weights.iter().rev()) {
            *slot = w;
        }
        buffer_left[weights.len()..].fill(0);
        buffer_right[..series.len()].copy_from_slice(series);
        buffer_right[series.len()..].fill(0);
        self.convolve(prime, len);
        let start = weights.len() - 1;
        out.copy_from_slice(&self.left[start..start + out_len]);
    }

    fn check_len(&self, prime: &NttPrime, len: usize) {
        assert!(
            len <= prime.max_len() && len <= self.left.len(),
            "product exceeds the transform length"
        );
    }

    /// Cyclic convolution of the first `len` entries of both buffers, left
    /// in `self.left`.
    fn convolve(&mut self, prime: &NttPrime, len: usize) {
        let field = *prime.field();
        let (buffer_left, buffer_right) = (&mut self.left[..len], &mut self.right[..len]);
        prime.forward(buffer_left);
        prime.forward(buffer_right);
        for (x, &y) in buffer_left.iter_mut().zip(buffer_right.iter()) {
            *x = field.mul(*x, y);
        }
        prime.inverse(buffer_left);
    }
}

/// Truncated schoolbook product; `out` may be longer than the product.
fn schoolbook(field: &Montgomery, left: &[u64], right: &[u64], out: &mut [u64]) {
    out.fill(0);
    let out_len = out.len();
    for (i, &a) in left.iter().enumerate() {
        let width = right.len().min(out_len - i);
        for (slot, &b) in out[i..i + width].iter_mut().zip(&right[..width]) {
            *slot = field.add(*slot, field.mul(a, b));
        }
    }
}
