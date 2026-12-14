//! Truncated power series kernels modulo one prime.
//!
//! A series is a slice of residues in Montgomery form, lowest degree first;
//! the output slice length is the number of terms computed. Inverse,
//! logarithm and exponential use Newton iteration, which doubles the number
//! of correct terms per step, so each costs a sum of products whose sizes
//! double up to the requested length. The logarithm divides by `1..terms`,
//! so the prime must exceed the number of terms. Callers size every buffer;
//! [`crate::context::PrimeContext`] does so once.

use crate::ntt::{Multiplier, NttPrime};

/// The tables of `k` and `1/k` the logarithm needs, for `k <= terms`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Integers<'a> {
    pub(crate) values: &'a [u64],
    pub(crate) reciprocals: &'a [u64],
}

/// Scratch for the inverse, of the context's term count.
#[derive(Clone, Debug)]
pub(crate) struct InverseBuffers {
    product: Box<[u64]>,
    correction: Box<[u64]>,
}

/// Scratch for the logarithm, of the context's term count.
#[derive(Clone, Debug)]
pub(crate) struct LogBuffers {
    pub(crate) inverse: InverseBuffers,
    derivative: Box<[u64]>,
    reciprocal: Box<[u64]>,
    quotient: Box<[u64]>,
}

/// Scratch the exponential keeps across its calls to the logarithm.
#[derive(Clone, Debug)]
pub(crate) struct ExpBuffers {
    logarithm: Box<[u64]>,
    difference: Box<[u64]>,
}

impl InverseBuffers {
    fn new(terms: usize) -> Self {
        Self {
            product: vec![0u64; terms].into_boxed_slice(),
            correction: vec![0u64; terms].into_boxed_slice(),
        }
    }
}

impl LogBuffers {
    pub(crate) fn new(terms: usize) -> Self {
        let buffer = || vec![0u64; terms].into_boxed_slice();
        Self {
            inverse: InverseBuffers::new(terms),
            derivative: buffer(),
            reciprocal: buffer(),
            quotient: buffer(),
        }
    }
}

impl ExpBuffers {
    pub(crate) fn new(terms: usize) -> Self {
        Self {
            logarithm: vec![0u64; terms].into_boxed_slice(),
            difference: vec![0u64; terms].into_boxed_slice(),
        }
    }
}

/// Write the first `out.len()` terms of `1/series` into `out`; the
/// constant term must be nonzero.
pub(crate) fn inverse(
    prime: &NttPrime,
    multiplier: &mut Multiplier,
    buffers: &mut InverseBuffers,
    series: &[u64],
    out: &mut [u64],
) {
    let terms = out.len();
    if terms == 0 {
        return;
    }
    let field = *prime.field();
    debug_assert!(series.first().is_some_and(|&c| c != 0));
    out[0] = field.inverse_prime(series[0]);
    let mut known = 1;
    while known < terms {
        let next = (2 * known).min(terms);
        // With e = series * g = 1 + O(z^m), the next terms are -g e.
        let series_part = &series[..series.len().min(next)];
        let product = &mut buffers.product[..next];
        multiplier.multiply(prime, series_part, &out[..known], product);
        let width = next - known;
        let correction = &mut buffers.correction[..width];
        multiplier.multiply(prime, &out[..known], &product[known..next], correction);
        for (slot, &c) in out[known..next].iter_mut().zip(correction.iter()) {
            *slot = field.neg(c);
        }
        known = next;
    }
}

/// Write the first `out.len()` terms of `log(series)` into `out`; the
/// constant term must be one.
pub(crate) fn log(
    prime: &NttPrime,
    multiplier: &mut Multiplier,
    integers: Integers<'_>,
    buffers: &mut LogBuffers,
    series: &[u64],
    out: &mut [u64],
) {
    let terms = out.len();
    if terms == 0 {
        return;
    }
    let field = *prime.field();
    debug_assert_eq!(series.first().copied(), Some(field.one()));
    out[0] = 0;
    if terms == 1 {
        return;
    }
    // log(f) is the integral of f'/f.
    let width = terms - 1;
    for (k, slot) in buffers.derivative[..width].iter_mut().enumerate() {
        *slot = series
            .get(k + 1)
            .map_or(0, |&c| field.mul(c, integers.values[k + 1]));
    }
    let reciprocal = &mut buffers.reciprocal[..width];
    inverse(prime, multiplier, &mut buffers.inverse, series, reciprocal);
    multiplier.multiply(
        prime,
        &buffers.derivative[..width],
        reciprocal,
        &mut buffers.quotient[..width],
    );
    for (k, slot) in out[1..].iter_mut().enumerate() {
        *slot = field.mul(buffers.quotient[k], integers.reciprocals[k + 1]);
    }
}

/// Write the first `out.len()` terms of `exp(sum_k tail[k-1] z^k)` into
/// `out`.
pub(crate) fn exp(
    prime: &NttPrime,
    multiplier: &mut Multiplier,
    integers: Integers<'_>,
    log_buffers: &mut LogBuffers,
    buffers: &mut ExpBuffers,
    tail: &[u64],
    out: &mut [u64],
) {
    let terms = out.len();
    if terms == 0 {
        return;
    }
    let field = *prime.field();
    out.fill(0);
    out[0] = field.one();
    let mut known = 1;
    while known < terms {
        let next = (2 * known).min(terms);
        // exp_{2m} = exp_m (1 + f - log exp_m), and the bracket vanishes
        // below degree m, so only its upper part is needed.
        let logarithm = &mut buffers.logarithm[..next];
        log(
            prime,
            multiplier,
            integers,
            log_buffers,
            &out[..known],
            logarithm,
        );
        let difference = &mut buffers.difference[..next - known];
        for (k, slot) in difference.iter_mut().enumerate() {
            let target = tail.get(known + k - 1).copied().unwrap_or(0);
            *slot = field.sub(target, logarithm[known + k]);
        }
        let (low, high) = out.split_at_mut(known);
        multiplier.multiply(prime, low, difference, &mut high[..next - known]);
        known = next;
    }
}
