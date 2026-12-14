//! Series and subproduct-tree arithmetic modulo one prime at a time.
//!
//! A [`PrimeContext`] owns everything one prime needs for series of up to a
//! fixed number of terms: transform tables, product buffers, series and tree
//! scratch, and tables of small integers, reciprocals and factorials. Every
//! length is derived from the term count, so no operation takes sizing
//! arguments. [`PrimeContext::rebind`] refills the tables for another prime
//! without allocating, so one context per thread can walk a whole
//! [`crate::crt::CrtBasis`].
//!
//! Values are residues in Montgomery form for the current prime, lowest
//! degree first. Every operation is allocation-free.

use thiserror::Error;

use crate::montgomery::Montgomery;
use crate::ntt::{Multiplier, NttError, NttPrime};
use crate::series::{self, ExpBuffers, Integers, LogBuffers};
use crate::tree::{self, TreeStorage};

#[cfg(test)]
mod tests;

/// The largest supported term count: `2^40` on 64-bit targets and `2^20` on
/// 32-bit ones. Every buffer derived from it, including the subproduct
/// tree's levels and the doubled transform length, fits in the address
/// space in bytes.
pub const MAX_TERMS: usize = 1 << (usize::BITS * 5 / 8);

/// Why a context could not be built or rebound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ContextError {
    /// The term count is zero or exceeds [`MAX_TERMS`].
    #[error("the term count must lie between 1 and MAX_TERMS")]
    TermCount,
    /// The prime does not exceed the term count, so a small integer has no
    /// inverse.
    #[error("the prime must exceed the term count")]
    PrimeTooSmall,
    /// The prime is unsuitable for the transforms.
    #[error(transparent)]
    Transform(#[from] NttError),
}

/// The series has no inverse: its constant term is zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error("the series has no inverse: its constant term is zero")]
pub struct NotInvertible;

/// Everything one prime needs for series of up to a fixed number of terms.
#[derive(Clone, Debug)]
pub struct PrimeContext {
    terms: usize,
    tables: NttPrime,
    multiplier: Multiplier,
    log_buffers: LogBuffers,
    exp_buffers: ExpBuffers,
    tree: TreeStorage,
    /// The series `1 + z tail` handed to the logarithm.
    unit_series: Box<[u64]>,
    integers: Box<[u64]>,
    reciprocals: Box<[u64]>,
    factorials: Box<[u64]>,
    inverse_factorials: Box<[u64]>,
}

impl PrimeContext {
    /// The two-adicity every prime must have for `terms` terms; pass it to
    /// [`crate::ntt::ntt_primes`] or [`crate::crt::CrtBasis::for_unsigned`].
    pub fn two_adicity(terms: usize) -> Result<u32, ContextError> {
        Ok(Self::transform_len(terms)?.trailing_zeros())
    }

    fn transform_len(terms: usize) -> Result<usize, ContextError> {
        if terms == 0 || terms > MAX_TERMS {
            return Err(ContextError::TermCount);
        }
        Ok(2 * terms.next_power_of_two())
    }

    /// A context for series of up to `terms` terms modulo `prime`.
    pub fn new(prime: u64, terms: usize) -> Result<Self, ContextError> {
        let transform_len = Self::transform_len(terms)?;
        if prime <= terms as u64 {
            return Err(ContextError::PrimeTooSmall);
        }
        let tables = NttPrime::new(prime, transform_len)?;
        let table = || vec![0u64; terms + 1].into_boxed_slice();
        let mut context = Self {
            terms,
            tables,
            multiplier: Multiplier::new(transform_len),
            log_buffers: LogBuffers::new(terms),
            exp_buffers: ExpBuffers::new(terms),
            tree: TreeStorage::new(terms.next_power_of_two(), terms),
            unit_series: vec![0u64; terms].into_boxed_slice(),
            integers: table(),
            reciprocals: table(),
            factorials: table(),
            inverse_factorials: table(),
        };
        context.fill_integer_tables();
        Ok(context)
    }

    /// Refill every table for another prime, without allocating. On error
    /// the context is unchanged.
    pub fn rebind(&mut self, prime: u64) -> Result<(), ContextError> {
        #[cfg(test)]
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        if prime <= self.terms as u64 {
            return Err(ContextError::PrimeTooSmall);
        }
        self.tables.rebind(prime)?;
        self.fill_integer_tables();
        Ok(())
    }

    fn fill_integer_tables(&mut self) {
        let field = *self.tables.field();
        let terms = self.terms;
        self.factorials[0] = field.one();
        for k in 1..=terms {
            self.integers[k] = field.to_montgomery(k as u64);
            self.factorials[k] = field.mul(self.factorials[k - 1], self.integers[k]);
        }
        self.inverse_factorials[terms] = field.inverse_prime(self.factorials[terms]);
        for k in (1..=terms).rev() {
            self.inverse_factorials[k - 1] =
                field.mul(self.inverse_factorials[k], self.integers[k]);
            self.reciprocals[k] = field.mul(self.inverse_factorials[k], self.factorials[k - 1]);
        }
    }

    /// The current prime field.
    pub fn field(&self) -> &Montgomery {
        self.tables.field()
    }

    /// The series precision: the longest series any operation produces,
    /// and the longest multiplication factor, middle-product weight list or
    /// evaluated polynomial. Point counts are unbounded, and a middle product
    /// may read up to `weights.len() + out.len() - 1` series terms.
    pub fn terms(&self) -> usize {
        self.terms
    }

    /// Montgomery form of `k`, for `k <= terms`.
    pub fn integer(&self, k: usize) -> u64 {
        self.integers[k]
    }

    /// Montgomery form of `1/k`, for `1 <= k <= terms`.
    pub fn reciprocal(&self, k: usize) -> u64 {
        self.reciprocals[k]
    }

    /// Montgomery forms of `1/k` at index `k`, for `1 <= k <= terms`;
    /// index 0 holds no reciprocal.
    pub fn reciprocals(&self) -> &[u64] {
        &self.reciprocals
    }

    /// Montgomery form of `k!`, for `k <= terms`.
    pub fn factorial(&self, k: usize) -> u64 {
        self.factorials[k]
    }

    /// Montgomery form of `1/k!`, for `k <= terms`.
    pub fn inverse_factorial(&self, k: usize) -> u64 {
        self.inverse_factorials[k]
    }

    /// Write the first `out.len()` coefficients of `left * right` into `out`.
    ///
    /// # Panics
    ///
    /// Panics when a slice is longer than [`Self::terms`].
    pub fn multiply(&mut self, left: &[u64], right: &[u64], out: &mut [u64]) {
        self.check(&[left.len(), right.len(), out.len()]);
        self.multiplier.multiply(&self.tables, left, right, out);
    }

    /// Write `out[j] = sum_i weights[i] * series[i + j]` for every `j`, the
    /// transpose of multiplication by `weights`. Missing terms of `series`
    /// count as zero.
    ///
    /// # Panics
    ///
    /// Panics when `weights` or `out` is longer than [`Self::terms`].
    pub fn middle_product(&mut self, weights: &[u64], series: &[u64], out: &mut [u64]) {
        self.check(&[weights.len(), out.len()]);
        self.multiplier
            .middle_product(&self.tables, weights, series, out);
    }

    /// Write the first `out.len()` terms of `1/series` into `out`.
    ///
    /// # Panics
    ///
    /// Panics when `out` is longer than [`Self::terms`].
    pub fn inverse(&mut self, series: &[u64], out: &mut [u64]) -> Result<(), NotInvertible> {
        #[cfg(test)]
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        self.check(&[out.len()]);
        if out.is_empty() {
            return Ok(());
        }
        if series.first().is_none_or(|&c| c == 0) {
            return Err(NotInvertible);
        }
        series::inverse(
            &self.tables,
            &mut self.multiplier,
            &mut self.log_buffers.inverse,
            series,
            out,
        );
        Ok(())
    }

    /// Write the first `out.len()` terms of `log(1 + sum_k tail[k-1] z^k)`
    /// into `out`.
    ///
    /// # Panics
    ///
    /// Panics when `out` is longer than [`Self::terms`].
    pub fn log_unit(&mut self, tail: &[u64], out: &mut [u64]) {
        #[cfg(test)]
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        self.check(&[out.len()]);
        let terms = out.len();
        if terms == 0 {
            return;
        }
        let unit = &mut self.unit_series[..terms];
        unit[0] = self.tables.field().one();
        let used = tail.len().min(terms - 1);
        unit[1..=used].copy_from_slice(&tail[..used]);
        unit[used + 1..].fill(0);
        series::log(
            &self.tables,
            &mut self.multiplier,
            Integers {
                values: &self.integers,
                reciprocals: &self.reciprocals,
            },
            &mut self.log_buffers,
            unit,
            out,
        );
    }

    /// Write the first `out.len()` terms of `exp(sum_k tail[k-1] z^k)` into
    /// `out`.
    ///
    /// # Panics
    ///
    /// Panics when `out` is longer than [`Self::terms`].
    pub fn exp(&mut self, tail: &[u64], out: &mut [u64]) {
        #[cfg(test)]
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        self.check(&[out.len()]);
        series::exp(
            &self.tables,
            &mut self.multiplier,
            Integers {
                values: &self.integers,
                reciprocals: &self.reciprocals,
            },
            &mut self.log_buffers,
            &mut self.exp_buffers,
            tail,
            out,
        );
    }

    /// Write `sum_i weights[i] * points[i]^k` into `out[k]` for every `k`.
    /// Points may repeat and may be zero.
    ///
    /// # Panics
    ///
    /// Panics when `out` is longer than [`Self::terms`] or the point and
    /// weight slices differ in length.
    pub fn power_sums(&mut self, points: &[u64], weights: &[u64], out: &mut [u64]) {
        self.check(&[out.len()]);
        assert_eq!(points.len(), weights.len(), "one weight per point");
        tree::power_sums(
            &self.tables,
            &mut self.multiplier,
            &mut self.log_buffers.inverse,
            &mut self.tree,
            points,
            weights,
            out,
        );
    }

    /// Write `polynomial(points[i])` into `out[i]` for every point. Points
    /// may repeat and may be zero.
    ///
    /// # Panics
    ///
    /// Panics when `polynomial` is longer than [`Self::terms`] or the point
    /// and output slices differ in length.
    pub fn evaluate(&mut self, polynomial: &[u64], points: &[u64], out: &mut [u64]) {
        self.check(&[polynomial.len()]);
        assert_eq!(points.len(), out.len(), "one value per point");
        tree::evaluate(
            &self.tables,
            &mut self.multiplier,
            &mut self.log_buffers.inverse,
            &mut self.tree,
            polynomial,
            points,
            out,
        );
    }

    fn check(&self, lengths: &[usize]) {
        assert!(
            lengths.iter().all(|&len| len <= self.terms),
            "a series is longer than the context's term count"
        );
    }
}
