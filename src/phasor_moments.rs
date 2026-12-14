//! Exact moments of a planar walk with uniform phases, their loss gradients
//! and their inverse.
//!
//! Take nonnegative integer step lengths `b_i` with positive total `B` and
//! independent uniform phases `t_i`. The moments of the squared length,
//!
//! ```text
//! A_j = E |sum_i b_i exp(i t_i)|^(2j),
//! ```
//!
//! are integers with `0 <= A_j <= B^(2j)`, and `A_j / B^(2j)` are the moments
//! of the walk with normalized weights `b_i / B`. Their exponential
//! generating series factors over the steps:
//!
//! ```text
//! sum_j A_j z^j / (j!)^2 = prod_i U(b_i^2 z),   U(z) = sum_j z^j / (j!)^2,
//! ```
//!
//! so `log` of it is `sum_k c_k s_k z^k` with `c_k = [z^k] log U` and the
//! power sums `s_k = sum_i b_i^(2k)`. The moments through order `M`
//! therefore cost one subproduct tree for the power sums, one logarithm and
//! one exponential per prime, instead of the `n M^2` operations of adding one
//! step at a time. Every answer is computed modulo enough word-size primes
//! to recover it exactly.
//!
//! The gradient of a signed linear loss reverses that pipeline: one middle
//! product and one evaluation at the squared lengths, with no Jacobian. The
//! inverse recovers `prod_i (t - b_i^2)`, whose roots are the squared step
//! lengths, from `A_0..A_n`; it divides the logarithm's coefficients by the
//! integers `C_j = (j!)^2 c_j` over the integers, never modulo a prime,
//! because a prime can divide some `C_j`.
//!
//! # Examples
//!
//! ```
//! use ergodis::phasor_moments::{phasor_inverse, PhasorWalk};
//! use num_bigint::{BigInt, BigUint};
//!
//! let mut walk = PhasorWalk::new(&[1, 3], 2)?;
//! let prefix = walk.moments();
//! assert_eq!(prefix.moments(), [1u32, 10, 118].map(BigUint::from));
//!
//! // L = (m_2 - 2 m_1) / 2, with m_j = A_j / B^(2j).
//! let loss = [0, -2, 1].map(BigInt::from);
//! let gradient = walk.loss_gradient(&loss, &BigUint::from(2u32))?;
//! assert_eq!(gradient.fixed_total(), [12, -60].map(BigInt::from));
//! assert_eq!(*gradient.fixed_total_denominator(), BigUint::from(2u32 * 64));
//!
//! // prod (t - b_i^2) = (t - 1)(t - 9).
//! let polynomial = phasor_inverse(prefix.total(), 2, prefix.moments())?;
//! assert_eq!(polynomial.coefficients(), [9, -10, 1].map(BigInt::from));
//! # Ok::<(), ergodis::phasor_moments::PhasorError>(())
//! ```

use num_bigint::{BigInt, BigUint, Sign};
use num_integer::Integer;
use num_traits::One;
use thiserror::Error;

use ergodis_modular::context::{ContextError, PrimeContext, MAX_TERMS};
use ergodis_modular::crt::{CrtBasis, CrtError};
use ergodis_modular::montgomery::Montgomery;
use ergodis_modular::primality::factor_u64;

#[cfg(test)]
mod tests;

/// Why a phasor computation was refused.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum PhasorError {
    /// There are no steps.
    #[error("at least one step is required")]
    Empty,
    /// The step lengths sum to zero.
    #[error("the total step length must be positive")]
    ZeroTotal,
    /// The total step length does not fit in 128 bits.
    #[error("the total step length must fit in 128 bits")]
    TotalTooLarge,
    /// The order, the step count or the size of an answer exceeds the
    /// supported arithmetic.
    #[error("the order, step count or answer size exceeds the supported arithmetic")]
    TooLarge,
    /// The loss has a coefficient count other than `order + 1`, or a zero
    /// scale.
    #[error("the loss needs one coefficient per moment and a positive scale")]
    LossShape,
    /// The inverse was given fewer than `steps + 1` moments.
    #[error("the inverse needs the moments A_0 through A_n")]
    MissingMoments,
    /// The moments are not an exact prefix of any phasor walk with the
    /// given total and number of steps.
    #[error("the moments are not an exact phasor prefix for this total and step count")]
    NotAPrefix,
}

/// The exact moments `A_0..A_M` of a phasor walk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhasorPrefix {
    total: u128,
    moments: Vec<BigUint>,
}

impl PhasorPrefix {
    /// The total step length `B`.
    pub fn total(&self) -> u128 {
        self.total
    }

    /// The integers `A_0..A_M`; the normalized moments are `A_j / B^(2j)`.
    pub fn moments(&self) -> &[BigUint] {
        &self.moments
    }

    /// The normalized moments `A_j / B^(2j)` in lowest terms, as numerator
    /// and denominator pairs.
    ///
    /// Only primes of `B` can divide both terms, so when the odd part of `B`
    /// fits a word the common divisor comes from capped valuations at those
    /// primes, in a linear pass per prime; otherwise from a general gcd.
    pub fn reduced(&self) -> Vec<(BigUint, BigUint)> {
        match TotalPrimes::new(self.total) {
            Some(primes) => {
                // Quotient digits for valuations of a word-size prime power or
                // more; no moment has more digits than this.
                let longest = self.moments.iter().map(|m| m.iter_u64_digits().len());
                let mut digits = Vec::with_capacity(longest.max().unwrap_or(0));
                self.reduce_with(|j, moment, _| primes.divisor(moment, 2 * j, &mut digits))
            }
            None => self.reduce_with(|_, moment, scale| {
                let divisor = moment.gcd(scale);
                (!divisor.is_one()).then_some(divisor)
            }),
        }
    }

    /// Divide each `A_j` and `B^(2j)` by `common_divisor(j, A_j, B^(2j))`,
    /// where `None` stands for one. Each pair owns two new integers.
    fn reduce_with(
        &self,
        mut common_divisor: impl FnMut(u64, &BigUint, &BigUint) -> Option<BigUint>,
    ) -> Vec<(BigUint, BigUint)> {
        let total_squared = BigUint::from(self.total) * self.total;
        let mut scale = BigUint::from(1u32);
        let mut pairs = Vec::with_capacity(self.moments.len());
        for (j, moment) in (0u64..).zip(&self.moments) {
            pairs.push(match common_divisor(j, moment, &scale) {
                Some(divisor) => (moment / &divisor, &scale / &divisor),
                None => (moment.clone(), scale.clone()),
            });
            scale *= &total_squared;
        }
        pairs
    }
}

/// The primes of a total `B = 2^t D` whose odd part `D` fits a word.
struct TotalPrimes {
    twos: u64,
    odd: Vec<OddPrime>,
}

/// An odd prime `p` of `B`, its exponent `v_p(B)`, and arithmetic modulo
/// `p^batch`, the largest power of `p` that fits a word.
#[derive(Clone, Copy, Debug)]
#[repr(C, align(64))]
struct OddPrime {
    field: Montgomery,
    prime: u64,
    exponent: u32,
    batch: u32,
}

const _: () =
    assert!(core::mem::size_of::<OddPrime>() == 64 && core::mem::align_of::<OddPrime>() == 64);

impl TotalPrimes {
    /// `None` when the odd part of `total > 0` exceeds 64 bits.
    fn new(total: u128) -> Option<Self> {
        debug_assert!(total > 0);
        let twos = total.trailing_zeros();
        let factors = factor_u64(u64::try_from(total >> twos).ok()?);
        let odd = factors
            .primes()
            .iter()
            .zip(factors.exponents())
            .map(|(&prime, &exponent)| {
                let batch = u64::MAX.ilog(prime);
                OddPrime {
                    field: Montgomery::new(prime.pow(batch)),
                    prime,
                    exponent,
                    batch,
                }
            })
            .collect();
        Some(Self {
            twos: u64::from(twos),
            odd,
        })
    }

    /// `gcd(moment, B^power)`, or `None` when it is one. `digits` has room
    /// for the digits of `moment`.
    fn divisor(&self, moment: &BigUint, power: u64, digits: &mut Vec<u64>) -> Option<BigUint> {
        let mut divisor: Option<BigUint> = None;
        for prime in &self.odd {
            let cap = power * u64::from(prime.exponent);
            let found = prime.valuation(moment, cap, digits);
            if found > 0 {
                let factor = num_traits::Pow::pow(BigUint::from(prime.prime), found);
                *divisor.get_or_insert_with(|| BigUint::from(1u32)) *= factor;
            }
        }
        let cap = power * self.twos;
        let twos = moment.trailing_zeros().map_or(cap, |zeros| zeros.min(cap));
        if twos > 0 {
            divisor = Some(divisor.unwrap_or_else(|| BigUint::from(1u32)) << twos);
        }
        divisor
    }
}

impl OddPrime {
    /// `min(v_p(moment), cap)`. Each pass reads the value modulo `p^batch`
    /// without division. Only a zero remainder, meaning `p^batch` divides
    /// it, copies the moment into `digits`, which must have room for it,
    /// and divides there in place before the next pass.
    fn valuation(&self, moment: &BigUint, cap: u64, digits: &mut Vec<u64>) -> u64 {
        if cap == 0 {
            return 0;
        }
        let mut residue = self.field.from_digits(moment.iter_u64_digits().rev());
        let mut found = 0u64;
        if residue == 0 {
            digits.clear();
            digits.extend(moment.iter_u64_digits());
            while residue == 0 {
                found += u64::from(self.batch);
                if found >= cap {
                    return cap;
                }
                divide_exactly(digits, &self.field);
                residue = self.field.from_digits(digits.iter().rev().copied());
            }
        }
        let mut rest = self.field.from_montgomery(residue);
        while rest % self.prime == 0 {
            rest /= self.prime;
            found += 1;
        }
        found.min(cap)
    }
}

/// Replace the little-endian digits of a multiple of the modulus of `field`
/// by those of the quotient, without leading zero digits. The division is
/// exact and the modulus odd, so each quotient digit is the running
/// difference times the modulus's inverse modulo `2^64`, from the low digit
/// up, with no division instruction.
fn divide_exactly(digits: &mut Vec<u64>, field: &Montgomery) {
    let (divisor, inverse) = (field.modulus(), field.modulus_inverse());
    let mut borrow = 0u64;
    for digit in digits.iter_mut() {
        let (difference, under) = digit.overflowing_sub(borrow);
        let quotient = difference.wrapping_mul(inverse);
        *digit = quotient;
        let high = ((u128::from(quotient) * u128::from(divisor)) >> 64) as u64;
        borrow = high + u64::from(under);
    }
    debug_assert_eq!(borrow, 0);
    while digits.last() == Some(&0) {
        digits.pop();
    }
}

/// The value and gradient of `L = sum_j loss_j m_j / scale`, where
/// `m_j = A_j / B^(2j)`, as integer numerators over common denominators.
/// Gradient entries follow the input order of the steps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LossGradient {
    loss: BigInt,
    loss_denominator: BigUint,
    fixed_total: Vec<BigInt>,
    fixed_total_denominator: BigUint,
    projected: Vec<BigInt>,
    projected_denominator: BigUint,
}

impl LossGradient {
    /// The numerator `sum_j loss_j B^(2(M-j)) A_j` of `L`.
    pub fn loss(&self) -> &BigInt {
        &self.loss
    }

    /// The denominator of [`Self::loss`]: `scale * B^(2M)`.
    pub fn loss_denominator(&self) -> &BigUint {
        &self.loss_denominator
    }

    /// `g*_i`, the derivative of [`Self::loss`] in `b_i` with `B` held
    /// fixed. Zero when `M = 0`.
    pub fn fixed_total(&self) -> &[BigInt] {
        &self.fixed_total
    }

    /// The denominator turning [`Self::fixed_total`] into `dL / dw_i` for the
    /// ambient weights `w_i = b_i / B`: `scale * B^(2M-1)`, or `scale` when
    /// `M = 0`.
    pub fn fixed_total_denominator(&self) -> &BigUint {
        &self.fixed_total_denominator
    }

    /// Numerators of `dL / db_i` through the normalization: `B g*_i - sum_h
    /// b_h g*_h`. Their sum against the steps is zero, because rescaling
    /// every step leaves `L` unchanged.
    pub fn projected(&self) -> &[BigInt] {
        &self.projected
    }

    /// The denominator of [`Self::projected`]: `scale * B^(2M+1)`.
    pub fn projected_denominator(&self) -> &BigUint {
        &self.projected_denominator
    }
}

/// The polynomial `prod_i (t - b_i^2)` recovered by [`phasor_inverse`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SquaredLengthPolynomial {
    coefficients: Vec<BigInt>,
}

impl SquaredLengthPolynomial {
    /// The coefficients, lowest degree first; the last is one. Its roots,
    /// with multiplicity, are the squared step lengths.
    pub fn coefficients(&self) -> &[BigInt] {
        &self.coefficients
    }

    /// The degree, which is the number of steps.
    pub fn degree(&self) -> usize {
        self.coefficients.len() - 1
    }
}

/// A walk and order `M` with the per-prime results of its forward pass,
/// reused by [`Self::moments`] and every [`Self::loss_gradient`] call.
///
/// Construction groups equal steps and runs the forward pass modulo every
/// prime the moments need. A gradient whose bound needs more primes extends
/// the same prime sequence, so earlier forward results are kept.
#[derive(Clone, Debug)]
pub struct PhasorWalk {
    walk: Walk,
    /// The primes that recover every moment.
    basis: CrtBasis,
    scratch: PrimeScratch,
    /// Created by the first gradient.
    reverse: Option<ReverseScratch>,
    /// `A_0..A_M` modulo prime `i` at `i * terms..`, in Montgomery form.
    moment_columns: Vec<u64>,
    /// `c_0..c_M = log U` modulo prime `i` at `i * terms..`.
    log_u_columns: Vec<u64>,
}

impl PhasorWalk {
    /// The walk with these step lengths, ready for moments through `order`.
    ///
    /// # Errors
    ///
    /// [`PhasorError::Empty`] without steps, [`PhasorError::ZeroTotal`]
    /// when every step is zero, [`PhasorError::TotalTooLarge`] when the
    /// total exceeds 128 bits and [`PhasorError::TooLarge`] when the order
    /// or the moments exceed the supported arithmetic.
    pub fn new(steps: &[u64], order: usize) -> Result<Self, PhasorError> {
        let mut this = Self::prepare(steps, order)?;
        this.forward_primes::<false>()?;
        Ok(this)
    }

    /// Group the steps, choose the primes and size the forward columns,
    /// without running any per-prime pass.
    fn prepare(steps: &[u64], order: usize) -> Result<Self, PhasorError> {
        let walk = Walk::new(steps, order)?;
        let total = BigUint::from(walk.total);
        let moment_bound = total.pow(walk.exponent - 1);
        let basis = CrtBasis::for_unsigned(&moment_bound, walk.two_adicity).map_err(size_error)?;
        let mut this = Self {
            scratch: PrimeScratch::new(&walk, basis.fields()[0].modulus())?,
            reverse: None,
            moment_columns: Vec::new(),
            log_u_columns: Vec::new(),
            walk,
            basis,
        };
        this.reserve_forward(this.basis.len())?;
        Ok(this)
    }

    /// Fill the moment columns modulo every basis prime: by adding one step
    /// at a time when `RECURRENCE`, otherwise by the transforms. Only the
    /// transform pass fills the `log U` columns a gradient reads.
    fn forward_primes<const RECURRENCE: bool>(&mut self) -> Result<(), PhasorError> {
        if riccati_route(self.walk.terms) {
            self.forward_loop::<RECURRENCE, true>()
        } else {
            self.forward_loop::<RECURRENCE, false>()
        }
    }

    /// [`Self::forward_primes`] with the `log U` route fixed.
    fn forward_loop<const RECURRENCE: bool, const RICCATI: bool>(
        &mut self,
    ) -> Result<(), PhasorError> {
        let terms = self.walk.terms;
        for index in 0..self.basis.len() {
            #[cfg(test)]
            let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
            let field = self.basis.fields()[index];
            self.rebind(&field)?;
            if RECURRENCE {
                let columns = index * terms..(index + 1) * terms;
                self.scratch
                    .recurrence(&self.walk, &mut self.moment_columns[columns]);
            } else {
                self.forward_pass::<RICCATI>(index);
            }
        }
        Ok(())
    }

    /// The total step length `B`.
    pub fn total(&self) -> u128 {
        self.walk.total
    }

    /// The highest moment order `M`.
    pub fn order(&self) -> usize {
        self.walk.terms - 1
    }

    /// The exact moments `A_0..A_M`. Each `A_j` is reconstructed from only
    /// the primes that cover `B^(2j)`.
    pub fn moments(&self) -> PhasorPrefix {
        let terms = self.walk.terms;
        let total_bits = u64::from(u128::BITS - self.walk.total.leading_zeros());
        let mut digits = vec![0u64; self.basis.len()];
        let moments = (0..terms)
            .map(|j| {
                // B^(2j) < 2^(2j bits(B)); the whole basis covers B^(2M).
                let count = self
                    .basis
                    .prefix_for_bits(2 * j as u64 * total_bits)
                    .unwrap_or(self.basis.len());
                self.basis
                    .reconstruct_unsigned_prefix(
                        count,
                        |i| self.moment_columns[i * terms + j],
                        &mut digits,
                    )
                    .expect("the prefix and the digits fit the basis")
            })
            .collect();
        PhasorPrefix {
            total: self.walk.total,
            moments,
        }
    }

    /// The value and gradient of `sum_j loss[j] m_j / scale`, where
    /// `m_j = A_j / B^(2j)` and `loss` has `M + 1` integer coefficients.
    ///
    /// # Errors
    ///
    /// [`PhasorError::LossShape`] when the loss length is not `M + 1` or the
    /// scale is zero, and [`PhasorError::TooLarge`] when the gradient
    /// exceeds the supported arithmetic.
    pub fn loss_gradient(
        &mut self,
        loss: &[BigInt],
        scale: &BigUint,
    ) -> Result<LossGradient, PhasorError> {
        let terms = self.walk.terms;
        if loss.len() != terms || *scale == BigUint::ZERO {
            return Err(PhasorError::LossShape);
        }
        let total = BigUint::from(self.walk.total);
        let moment_exponent = self.walk.exponent - 1;
        let loss_denominator = scale * total.pow(moment_exponent);
        if terms == 1 {
            return Ok(self.gradient_from(
                &total,
                loss[0].clone(),
                loss_denominator,
                vec![BigInt::ZERO; self.walk.distinct.len()],
                scale.clone(),
                scale * &total,
            ));
        }
        let magnitude = gradient_magnitude_bound(&total, moment_exponent, loss);
        let basis = CrtBasis::for_signed(&magnitude, self.walk.two_adicity).map_err(size_error)?;
        let width = basis.len();
        // Loss residues in one column per prime.
        let mut loss_columns = vec![0u64; terms * width];
        let mut residues = vec![0u64; width];
        for (j, coefficient) in loss.iter().enumerate() {
            basis
                .residues(coefficient, &mut residues)
                .map_err(size_error)?;
            for (i, &residue) in residues.iter().enumerate() {
                loss_columns[i * terms + j] = residue;
            }
        }
        // Column `i` holds the loss value, then `g*` at each distinct step.
        let out_width = self.walk.distinct.len() + 1;
        let mut out_columns = vec![0u64; out_width * width];
        // Primes below `known` have forward results; later ones, which the
        // moments did not need, run the forward pass first.
        let known = (self.moment_columns.len() / terms).min(width);
        self.reserve_forward(width)?;
        let mut reverse = self
            .reverse
            .take()
            .unwrap_or_else(|| ReverseScratch::new(&self.walk));
        let (forwarded, extension) = basis.fields().split_at(known);
        for (index, field) in forwarded.iter().enumerate() {
            #[cfg(test)]
            let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
            debug_assert!(
                self.basis
                    .fields()
                    .get(index)
                    .is_none_or(|moment_field| moment_field == field),
                "every basis is a prefix of one prime sequence"
            );
            self.rebind(field)?;
            self.reverse_pass(&mut reverse, index, &loss_columns, &mut out_columns);
        }
        if riccati_route(terms) {
            self.extend::<true>(
                extension,
                known,
                &mut reverse,
                &loss_columns,
                &mut out_columns,
            )?;
        } else {
            self.extend::<false>(
                extension,
                known,
                &mut reverse,
                &loss_columns,
                &mut out_columns,
            )?;
        }
        self.reverse = Some(reverse);
        let mut digits = vec![0u64; width];
        let mut lift = |slot: usize| {
            basis
                .reconstruct_signed(|i| out_columns[i * out_width + slot], &mut digits)
                .map_err(size_error)
        };
        let value = lift(0)?;
        let distinct_gradient = (1..out_width).map(&mut lift).collect::<Result<_, _>>()?;
        Ok(self.gradient_from(
            &total,
            value,
            loss_denominator,
            distinct_gradient,
            scale * total.pow(moment_exponent - 1),
            scale * total.pow(moment_exponent + 1),
        ))
    }

    /// The forward and reverse passes for the gradient primes from index
    /// `known` on, which the moments did not need, with the `log U` route
    /// fixed.
    fn extend<const RICCATI: bool>(
        &mut self,
        extension: &[Montgomery],
        known: usize,
        reverse: &mut ReverseScratch,
        loss_columns: &[u64],
        out_columns: &mut [u64],
    ) -> Result<(), PhasorError> {
        for (offset, field) in extension.iter().enumerate() {
            #[cfg(test)]
            let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
            let index = known + offset;
            self.rebind(field)?;
            self.forward_pass::<RICCATI>(index);
            self.reverse_pass(reverse, index, loss_columns, out_columns);
        }
        Ok(())
    }

    /// Grow the forward columns to `primes` primes, before any per-prime
    /// pass writes them.
    fn reserve_forward(&mut self, primes: usize) -> Result<(), PhasorError> {
        let len = primes
            .checked_mul(self.walk.terms)
            .ok_or(PhasorError::TooLarge)?;
        if len > self.moment_columns.len() {
            self.moment_columns.resize(len, 0);
            self.log_u_columns.resize(len, 0);
        }
        Ok(())
    }

    fn rebind(&mut self, field: &Montgomery) -> Result<(), PhasorError> {
        self.scratch
            .context
            .rebind(field.modulus())
            .map_err(context_error)
    }

    /// The forward pass for prime `index` of the shared prime sequence, to
    /// which the context is bound, into columns [`Self::reserve_forward`]
    /// sized.
    fn forward_pass<const RICCATI: bool>(&mut self, index: usize) {
        let columns = index * self.walk.terms..(index + 1) * self.walk.terms;
        self.scratch.forward::<RICCATI>(
            &self.walk,
            &mut self.moment_columns[columns.clone()],
            &mut self.log_u_columns[columns],
        );
    }

    /// The reverse pass for prime `index`, to which the context is bound,
    /// from its forward and loss columns into its output column.
    fn reverse_pass(
        &mut self,
        reverse: &mut ReverseScratch,
        index: usize,
        loss_columns: &[u64],
        out_columns: &mut [u64],
    ) {
        let terms = self.walk.terms;
        let out_width = self.walk.distinct.len() + 1;
        let columns = index * terms..(index + 1) * terms;
        self.scratch.reverse(
            reverse,
            &self.walk,
            &self.moment_columns[columns.clone()],
            &self.log_u_columns[columns.clone()],
            &loss_columns[columns],
            &mut out_columns[index * out_width..(index + 1) * out_width],
        );
    }

    /// Assemble the result from `g*` at the distinct steps.
    fn gradient_from(
        &self,
        total: &BigUint,
        loss: BigInt,
        loss_denominator: BigUint,
        distinct_gradient: Vec<BigInt>,
        fixed_total_denominator: BigUint,
        projected_denominator: BigUint,
    ) -> LossGradient {
        let walk = &self.walk;
        let weighted: BigInt = walk
            .distinct
            .iter()
            .zip(&walk.multiplicities)
            .zip(&distinct_gradient)
            .map(|((&b, &count), g)| BigInt::from(u128::from(b) * u128::from(count)) * g)
            .sum();
        let total = BigInt::from(total.clone());
        let fixed_total: Vec<BigInt> = walk
            .positions
            .iter()
            .map(|&position| distinct_gradient[position].clone())
            .collect();
        let projected = fixed_total.iter().map(|g| &total * g - &weighted).collect();
        LossGradient {
            loss,
            loss_denominator,
            fixed_total,
            fixed_total_denominator,
            projected,
            projected_denominator,
        }
    }
}

/// The exact moments `A_0..A_order` of the walk with these step lengths.
///
/// # Errors
///
/// As [`PhasorWalk::new`].
pub fn phasor_prefix(steps: &[u64], order: usize) -> Result<PhasorPrefix, PhasorError> {
    Ok(PhasorWalk::new(steps, order)?.moments())
}

/// The value and gradient of `sum_j loss[j] m_j / scale`, where
/// `m_j = A_j / B^(2j)` and `loss` has `order + 1` integer coefficients.
///
/// # Errors
///
/// As [`PhasorWalk::new`] and [`PhasorWalk::loss_gradient`].
pub fn phasor_loss_gradient(
    steps: &[u64],
    order: usize,
    loss: &[BigInt],
    scale: &BigUint,
) -> Result<LossGradient, PhasorError> {
    PhasorWalk::new(steps, order)?.loss_gradient(loss, scale)
}

/// The per-prime pass that computes the moments.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MomentRoute {
    /// Power sums, `log U` and one exponential, quasi-linear in the order.
    Transform,
    /// One step at a time, about `n M^2 / 2` multiply-adds.
    Recurrence,
}

/// The stages of [`phasor_prefix`] run one at a time, so that each can be
/// timed and either route chosen. Both routes share the primes and the
/// reconstruction, so they return identical moments. Not a stable
/// interface.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct MomentStages {
    walk: PhasorWalk,
}

impl MomentStages {
    /// Group the steps, choose the primes and size the workspace.
    ///
    /// # Errors
    ///
    /// As [`PhasorWalk::new`].
    pub fn prepare(steps: &[u64], order: usize) -> Result<Self, PhasorError> {
        Ok(Self {
            walk: PhasorWalk::prepare(steps, order)?,
        })
    }

    /// The number of primes.
    pub fn primes(&self) -> usize {
        self.walk.basis.len()
    }

    /// The bit length of the product of the primes.
    pub fn modulus_bits(&self) -> u64 {
        self.walk.basis.product().bits()
    }

    /// Run the chosen per-prime pass modulo every prime.
    ///
    /// # Errors
    ///
    /// [`PhasorError::TooLarge`] when a prime cannot be bound, which the
    /// validation in [`Self::prepare`] excludes.
    pub fn forward(&mut self, route: MomentRoute) -> Result<(), PhasorError> {
        match route {
            MomentRoute::Transform => self.walk.forward_primes::<false>(),
            MomentRoute::Recurrence => self.walk.forward_primes::<true>(),
        }
    }

    /// The moments reconstructed from the forward results; meaningful only
    /// after [`Self::forward`].
    pub fn moments(&self) -> PhasorPrefix {
        self.walk.moments()
    }
}

/// The polynomial `prod_i (t - b_i^2)` of the walk with total `B = total`
/// and `n = step_count` steps, from its moments `A_0..A_n`, the first
/// `n + 1` entries of `moments`; later entries are not read.
///
/// The input is refused unless `A_0 = 1`, `A_1 <= B^2 <= n A_1`,
/// `A_j <= B^(2j)`, every power sum `s_j = H_j / C_j` is an integer with
/// `0 <= s_j <= B^(2j)` and every coefficient of `t^(n-k)` has sign
/// `(-1)^k` and magnitude at most `B^(2k)`. A refusal is certain. An
/// accepted answer is the unique monic polynomial of degree `n` whose roots
/// `x_i` satisfy `A_j = (j!)^2 [z^j] prod_i U(x_i z)` for every `j <= n`, so
/// it is exact whenever the moments are an exact prefix of a walk with this
/// total and step count. Acceptance does not prove that the roots are squares
/// of nonnegative integers summing to `B`: `A = (1, 3, 9)` with `B = 2` and
/// two steps is accepted as `t^2 - 3t`. Recovering the step lengths from the
/// roots is left to the caller.
///
/// # Errors
///
/// [`PhasorError::Empty`] when `step_count` is zero,
/// [`PhasorError::ZeroTotal`], [`PhasorError::MissingMoments`],
/// [`PhasorError::NotAPrefix`] when a check fails and
/// [`PhasorError::TooLarge`] when the step count exceeds the supported
/// arithmetic.
pub fn phasor_inverse(
    total: u128,
    step_count: usize,
    moments: &[BigUint],
) -> Result<SquaredLengthPolynomial, PhasorError> {
    if step_count == 0 {
        return Err(PhasorError::Empty);
    }
    if total == 0 {
        return Err(PhasorError::ZeroTotal);
    }
    if step_count >= MAX_TERMS {
        return Err(PhasorError::TooLarge);
    }
    order_exponent(step_count)?;
    let moments = moments
        .get(..=step_count)
        .ok_or(PhasorError::MissingMoments)?;
    let total_squared = BigUint::from(total) * total;
    // powers[j] = B^(2j) bounds A_j, s_j and e_j.
    let powers: Vec<BigUint> = std::iter::successors(Some(BigUint::from(1u32)), |power| {
        Some(power * &total_squared)
    })
    .take(step_count + 1)
    .collect();
    // A_1 = sum b_i^2 <= B^2 <= n sum b_i^2 by Cauchy-Schwarz.
    if moments[0] != BigUint::from(1u32)
        || moments[1] > total_squared
        || total_squared > &moments[1] * step_count
        || moments
            .iter()
            .zip(&powers)
            .any(|(moment, power)| moment > power)
    {
        return Err(PhasorError::NotAPrefix);
    }
    let two_adicity = PrimeContext::two_adicity(step_count + 1).map_err(context_error)?;
    let (logarithm_bound, coefficient_bound) = inverse_bounds(step_count, &powers[step_count]);
    let logarithm_basis =
        CrtBasis::for_signed(&logarithm_bound, two_adicity).map_err(size_error)?;
    let mut context = PrimeContext::new(logarithm_basis.fields()[0].modulus(), step_count + 1)
        .map_err(context_error)?;
    let (harmonics, multipliers) = if riccati_route(step_count + 1) {
        logarithm_lifts::<true>(&mut context, &logarithm_basis, moments)?
    } else {
        logarithm_lifts::<false>(&mut context, &logarithm_basis, moments)?
    };
    let mut power_sums = Vec::with_capacity(step_count);
    for ((h, c), bound) in harmonics.iter().zip(&multipliers).zip(&powers[1..]) {
        let (quotient, remainder) = h.div_rem(c);
        if remainder != BigInt::ZERO
            || quotient.sign() == Sign::Minus
            || quotient.magnitude() > bound
        {
            return Err(PhasorError::NotAPrefix);
        }
        power_sums.push(quotient);
    }
    let coefficient_basis =
        CrtBasis::for_signed(&coefficient_bound, two_adicity).map_err(size_error)?;
    let coefficients = elementary_lifts(&mut context, &coefficient_basis, &power_sums)?;
    for (k, (coefficient, bound)) in coefficients.iter().zip(&powers).enumerate() {
        let sign_ok = match coefficient.sign() {
            Sign::NoSign => true,
            Sign::Plus => k % 2 == 0,
            Sign::Minus => k % 2 == 1,
        };
        if !sign_ok || coefficient.magnitude() > bound {
            return Err(PhasorError::NotAPrefix);
        }
    }
    Ok(SquaredLengthPolynomial {
        coefficients: coefficients.into_iter().rev().collect(),
    })
}

/// The signed magnitudes the inverse's two bases cover for `n` steps, given
/// `power = B^(2n)`.
///
/// - Logarithms, `(n!)^2 2^n B^(2n)`. With `0 <= A_j <= B^(2j)`,
///   `|H_j| <= (j!)^2 B^(2j) L_j` for `L_j = [w^j] -log(2 - U(w))`, and
///   `L_j <= 2^j` because `U(1/2) < 2`; so every `H_j` that passes the
///   moment checks lifts exactly, valid or not. For exact input
///   `|C_j| <= (j!)^2` and `|H_j| <= (j!)^2 B^(2j)`.
/// - Coefficients, `n B^(2n)`. The lifted `e_k` satisfy Newton's identities
///   `k e_k = sum_i (-1)^(i-1) e_(k-i) s_i` modulo the basis product `P`,
///   which exceeds `2 n B^(2n)`. Once every accepted `e_k` and `s_i` is
///   at most `B^(2k)` and `B^(2i)`, the two sides differ by a multiple of `P`
///   of magnitude at most `2 n B^(2n) < P`, so the identities hold over the
///   integers.
fn inverse_bounds(step_count: usize, power: &BigUint) -> (BigUint, BigUint) {
    let factorial: BigUint = (1..=step_count).map(BigUint::from).product();
    let logarithm = (&factorial * &factorial * power) << step_count;
    let coefficient = power * step_count;
    (logarithm, coefficient)
}

/// `H_j = (j!)^2 [z^j] log F` and `C_j = (j!)^2 [z^j] log U` for
/// `1 <= j <= n`, lifted to signed integers, where
/// `F = sum_j A_j z^j / (j!)^2` and `moments` holds `A_0..A_n`.
fn logarithm_lifts<const RICCATI: bool>(
    context: &mut PrimeContext,
    basis: &CrtBasis,
    moments: &[BigUint],
) -> Result<(Vec<BigInt>, Vec<BigInt>), PhasorError> {
    let steps = moments.len() - 1;
    let width = basis.len();
    // Moment residues, one row per moment.
    let mut moment_rows = vec![0u64; steps * width];
    for (row, moment) in moment_rows.chunks_exact_mut(width).zip(&moments[1..]) {
        basis.residues_unsigned(moment, row).map_err(size_error)?;
    }
    let mut harmonic_columns = vec![0u64; steps * width];
    let mut multiplier_columns = vec![0u64; steps * width];
    let mut tail = vec![0u64; steps];
    let mut logarithm = vec![0u64; steps + 1];
    for (index, field) in basis.fields().iter().enumerate() {
        #[cfg(test)]
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        context.rebind(field.modulus()).map_err(context_error)?;
        let field = *context.field();
        let columns = index * steps..(index + 1) * steps;
        log_bessel::<RICCATI>(context, &mut tail, &mut logarithm);
        for (j, slot) in multiplier_columns[columns.clone()].iter_mut().enumerate() {
            *slot = field.mul(factorial_square(context, j + 1), logarithm[j + 1]);
        }
        for (j, slot) in tail.iter_mut().enumerate() {
            let moment = moment_rows[j * width + index];
            *slot = field.mul(moment, field.square(context.inverse_factorial(j + 1)));
        }
        context.log_unit(&tail, &mut logarithm);
        for (j, slot) in harmonic_columns[columns].iter_mut().enumerate() {
            *slot = field.mul(factorial_square(context, j + 1), logarithm[j + 1]);
        }
    }
    let mut digits = vec![0u64; width];
    let mut lift = |columns: &[u64], j: usize| {
        basis
            .reconstruct_signed(|i| columns[i * steps + j], &mut digits)
            .map_err(size_error)
    };
    let harmonics = (0..steps)
        .map(|j| lift(&harmonic_columns, j))
        .collect::<Result<_, _>>()?;
    let multipliers = (0..steps)
        .map(|j| lift(&multiplier_columns, j))
        .collect::<Result<_, _>>()?;
    Ok((harmonics, multipliers))
}

/// The coefficients of `exp(-sum_j s_j z^j / j) = prod_i (1 - x_i z)`
/// through `z^n`, lifted to signed integers, from the power sums
/// `s_1..s_n` of the `x_i`.
fn elementary_lifts(
    context: &mut PrimeContext,
    basis: &CrtBasis,
    power_sums: &[BigInt],
) -> Result<Vec<BigInt>, PhasorError> {
    let steps = power_sums.len();
    let terms = steps + 1;
    let width = basis.len();
    let mut sum_rows = vec![0u64; steps * width];
    for (row, sum) in sum_rows.chunks_exact_mut(width).zip(power_sums) {
        basis.residues(sum, row).map_err(size_error)?;
    }
    let mut series_columns = vec![0u64; terms * width];
    let mut tail = vec![0u64; steps];
    for (index, field) in basis.fields().iter().enumerate() {
        #[cfg(test)]
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        context.rebind(field.modulus()).map_err(context_error)?;
        let field = *context.field();
        for (j, slot) in tail.iter_mut().enumerate() {
            let sum = sum_rows[j * width + index];
            *slot = field.neg(field.mul(sum, context.reciprocal(j + 1)));
        }
        context.exp(
            &tail,
            &mut series_columns[index * terms..(index + 1) * terms],
        );
    }
    let mut digits = vec![0u64; width];
    (0..terms)
        .map(|k| {
            basis
                .reconstruct_signed(|i| series_columns[i * terms + k], &mut digits)
                .map_err(size_error)
        })
        .collect()
}

/// The largest magnitude of the loss value and of each `g*_i`, for
/// `M >= 1` and `moment_exponent = 2M`. `A_j <= B^(2j)` gives
/// `|sum_j loss_j B^(2(M-j)) A_j| <= B^(2M) sum_j |loss_j|`, and every
/// derivative of `A_j` is at most `2j B^(2j-1)` in magnitude, so
/// `|g*_i| <= 2 B^(2M-1) sum_j j |loss_j|`.
fn gradient_magnitude_bound(total: &BigUint, moment_exponent: u32, loss: &[BigInt]) -> BigUint {
    let plain: BigUint = loss.iter().map(BigInt::magnitude).sum();
    let weighted: BigUint = loss
        .iter()
        .enumerate()
        .map(|(j, coefficient)| coefficient.magnitude() * j)
        .sum();
    let power = total.pow(moment_exponent - 1);
    let gradient = &power * weighted * 2u32;
    let value = power * total * plain;
    gradient.max(value)
}

/// `2 order + 1`, the largest power of `B` any bound uses, or
/// [`PhasorError::TooLarge`] when it does not fit in a `u32`.
fn order_exponent(order: usize) -> Result<u32, PhasorError> {
    u32::try_from(order)
        .ok()
        .and_then(|order| order.checked_mul(2))
        .and_then(|twice| twice.checked_add(1))
        .ok_or(PhasorError::TooLarge)
}

/// Prime sequences run out only when an answer is too large; the other
/// errors cannot occur for validated sizes.
fn size_error(error: CrtError) -> PhasorError {
    debug_assert_eq!(error, CrtError::PrimesExhausted);
    PhasorError::TooLarge
}

/// Contexts fail only for term counts or primes the validation excludes.
fn context_error(_: ContextError) -> PhasorError {
    PhasorError::TooLarge
}

/// Validated steps, grouped by length.
#[derive(Clone, Debug)]
struct Walk {
    total: u128,
    terms: usize,
    /// `2M + 1`, the largest power of `B` any bound uses.
    exponent: u32,
    two_adicity: u32,
    /// Distinct step lengths in increasing order, with multiplicities.
    distinct: Vec<u64>,
    multiplicities: Vec<u64>,
    /// The index in `distinct` of each input step.
    positions: Vec<usize>,
}

impl Walk {
    fn new(steps: &[u64], order: usize) -> Result<Self, PhasorError> {
        if steps.is_empty() {
            return Err(PhasorError::Empty);
        }
        let total = steps
            .iter()
            .try_fold(0u128, |acc, &b| acc.checked_add(u128::from(b)))
            .ok_or(PhasorError::TotalTooLarge)?;
        if total == 0 {
            return Err(PhasorError::ZeroTotal);
        }
        if order >= MAX_TERMS {
            return Err(PhasorError::TooLarge);
        }
        let exponent = order_exponent(order)?;
        let terms = order + 1;
        let two_adicity = PrimeContext::two_adicity(terms).map_err(context_error)?;
        let mut distinct = steps.to_vec();
        distinct.sort_unstable();
        distinct.dedup();
        let positions: Vec<usize> = steps
            .iter()
            .map(|b| distinct.partition_point(|d| d < b))
            .collect();
        let mut multiplicities = vec![0u64; distinct.len()];
        for &position in &positions {
            multiplicities[position] += 1;
        }
        Ok(Self {
            total,
            terms,
            exponent,
            two_adicity,
            distinct,
            multiplicities,
            positions,
        })
    }
}

/// One prime's context and the scratch of its forward pass.
#[derive(Clone, Debug)]
struct PrimeScratch {
    context: PrimeContext,
    /// `b^2` at each distinct step.
    points: Vec<u64>,
    weights: Vec<u64>,
    power_sums: Vec<u64>,
    tail: Vec<u64>,
    /// `f_j = A_j / (j!)^2`.
    series: Vec<u64>,
}

/// The scratch only a gradient needs.
#[derive(Clone, Debug)]
struct ReverseScratch {
    adjoint: Vec<u64>,
    reversed: Vec<u64>,
    derivative: Vec<u64>,
    values: Vec<u64>,
}

impl ReverseScratch {
    fn new(walk: &Walk) -> Self {
        Self {
            adjoint: vec![0; walk.terms],
            reversed: vec![0; walk.terms],
            derivative: vec![0; walk.terms],
            values: vec![0; walk.distinct.len()],
        }
    }
}

impl PrimeScratch {
    fn new(walk: &Walk, prime: u64) -> Result<Self, PhasorError> {
        let terms = walk.terms;
        let distinct = walk.distinct.len();
        Ok(Self {
            context: PrimeContext::new(prime, terms).map_err(context_error)?,
            points: vec![0; distinct],
            weights: vec![0; distinct],
            power_sums: vec![0; terms],
            tail: vec![0; terms],
            series: vec![0; terms],
        })
    }

    /// `A_0..A_M` and `log U` modulo the bound prime: power sums, `log U`
    /// and one exponential.
    fn forward<const RICCATI: bool>(
        &mut self,
        walk: &Walk,
        moments: &mut [u64],
        log_u: &mut [u64],
    ) {
        let terms = walk.terms;
        let context = &mut self.context;
        let field = *context.field();
        for ((point, weight), (&b, &count)) in self
            .points
            .iter_mut()
            .zip(&mut self.weights)
            .zip(walk.distinct.iter().zip(&walk.multiplicities))
        {
            *point = field.square(field.to_montgomery(b));
            *weight = field.to_montgomery(count);
        }
        context.power_sums(&self.points, &self.weights, &mut self.power_sums);
        log_bessel::<RICCATI>(context, &mut self.tail, log_u);
        for ((slot, &c), &s) in self
            .tail
            .iter_mut()
            .zip(&log_u[1..])
            .zip(&self.power_sums[1..])
        {
            *slot = field.mul(c, s);
        }
        context.exp(&self.tail[..terms - 1], &mut self.series);
        for (j, (slot, &coefficient)) in moments.iter_mut().zip(&self.series).enumerate() {
            *slot = field.mul(factorial_square(context, j), coefficient);
        }
    }

    /// `A_0..A_M` modulo the bound prime by adding one step at a time. With
    /// `f_j = A_j / (j!)^2`, a step `b` multiplies `f` by the truncated
    /// `U(b^2 z) = sum_k t_k z^k`, `t_k = b^(2k) / (k!)^2`: this is the
    /// recurrence `A_j <- sum_k C(j, k)^2 b^(2k) A_(j-k)` divided by `(j!)^2`.
    fn recurrence(&mut self, walk: &Walk, moments: &mut [u64]) {
        let context = &self.context;
        let field = *context.field();
        let series = &mut self.series[..walk.terms];
        let factor = &mut self.tail[..walk.terms];
        series.fill(0);
        series[0] = field.one();
        for (&b, &count) in walk.distinct.iter().zip(&walk.multiplicities) {
            // A zero step multiplies the series by one.
            if b == 0 {
                continue;
            }
            let square = field.square(field.to_montgomery(b));
            let mut power = field.one();
            for (k, slot) in factor.iter_mut().enumerate() {
                *slot = field.mul(power, field.square(context.inverse_factorial(k)));
                power = field.mul(power, square);
            }
            let shifted = &factor[1..];
            for _ in 0..count {
                // Top degree first, so every `f_(j-k)` read is the old row.
                // `f_j` pairs `t_1..t_j` with `f_(j-1)..f_0`; the zip ends
                // with the lower slice, so no index is checked.
                let mut rest = &mut *series;
                while let Some((top, lower)) = std::mem::take(&mut rest).split_last_mut() {
                    *top = shifted
                        .iter()
                        .zip(lower.iter().rev())
                        .fold(*top, |sum, (&t, &f)| field.add(sum, field.mul(t, f)));
                    rest = lower;
                }
            }
        }
        for (j, (slot, &f)) in moments.iter_mut().zip(series.iter()).enumerate() {
            *slot = field.mul(factorial_square(context, j), f);
        }
    }

    /// The loss value and `g*` at each distinct step modulo the bound prime,
    /// from that prime's forward results. With `v_j = loss_j B^(2(M-j))
    /// (j!)^2` and `f_j = A_j / (j!)^2`, `r_k = sum_(j>=k) v_j f_(j-k)`,
    /// the value is `r_0`, `q_k = c_k r_k` and `g*_i = 2 b_i sum_k k q_k
    /// (b_i^2)^(k-1)`. `out` receives the value, then `g*` per distinct step.
    fn reverse(
        &mut self,
        scratch: &mut ReverseScratch,
        walk: &Walk,
        moments: &[u64],
        log_u: &[u64],
        loss: &[u64],
        out: &mut [u64],
    ) {
        let terms = walk.terms;
        let context = &mut self.context;
        let field = *context.field();
        for (j, (slot, &moment)) in self.series.iter_mut().zip(moments).enumerate() {
            let inverse = context.inverse_factorial(j);
            *slot = field.mul(moment, field.square(inverse));
        }
        let total = field.from_digits([(walk.total >> 64) as u64, walk.total as u64]);
        let total_squared = field.square(total);
        let mut total_power = field.one();
        for j in (0..terms).rev() {
            let weight = field.mul(loss[j], total_power);
            scratch.adjoint[j] = field.mul(weight, factorial_square(context, j));
            total_power = field.mul(total_power, total_squared);
        }
        context.middle_product(&self.series, &scratch.adjoint, &mut scratch.reversed);
        out[0] = scratch.reversed[0];
        for (k, ((slot, &c), &r)) in scratch
            .derivative
            .iter_mut()
            .zip(&log_u[1..])
            .zip(&scratch.reversed[1..])
            .enumerate()
        {
            *slot = field.mul(context.integer(k + 1), field.mul(c, r));
        }
        for (point, &b) in self.points.iter_mut().zip(&walk.distinct) {
            *point = field.square(field.to_montgomery(b));
        }
        context.evaluate(
            &scratch.derivative[..terms - 1],
            &self.points,
            &mut scratch.values,
        );
        for ((slot, &b), &value) in out[1..].iter_mut().zip(&walk.distinct).zip(&scratch.values) {
            let b = field.to_montgomery(b);
            *slot = field.mul(field.add(b, b), value);
        }
    }
}

/// The most terms for which `log U` is computed by its quadratic Riccati
/// recurrence; longer series use the quasi-linear series logarithm.
const RICCATI_MAX_TERMS: usize = 1664;

/// Whether `log U` through `terms` terms uses the Riccati recurrence.
fn riccati_route(terms: usize) -> bool {
    terms <= RICCATI_MAX_TERMS
}

/// `log U` through `out.len()` terms modulo the bound prime, by the route
/// [`riccati_route`] chose for that length; `tail` is scratch of at least
/// `out.len() - 1` words for the series route.
fn log_bessel<const RICCATI: bool>(context: &mut PrimeContext, tail: &mut [u64], out: &mut [u64]) {
    if RICCATI {
        riccati_log_bessel(context, out);
    } else {
        series_log_bessel(context, tail, out);
    }
}

/// `log U` modulo the bound prime as a series logarithm.
fn series_log_bessel(context: &mut PrimeContext, tail: &mut [u64], out: &mut [u64]) {
    let field = *context.field();
    let used = out.len().saturating_sub(1);
    for (j, slot) in tail[..used].iter_mut().enumerate() {
        *slot = field.square(context.inverse_factorial(j + 1));
    }
    context.log_unit(&tail[..used], out);
}

/// `log U` modulo the bound prime by a quadratic recurrence. With
/// `theta = z d/dz`, `U` satisfies `theta^2 U = z U`, so `w = theta log U`
/// satisfies `theta w + w^2 = z`: `w_1 = 1`, `k w_k = -sum_(i=1..k-1) w_i
/// w_(k-i)` for `k >= 2`, and `[z^k] log U = w_k / k`.
fn riccati_log_bessel(context: &PrimeContext, out: &mut [u64]) {
    let field = *context.field();
    // The fold leaves the plain sum `sum w_i w_(k-i)`; a Montgomery product
    // with `R^2` returns it to Montgomery form.
    let radix = field.r_squared();
    let Some((constant, w)) = out.split_first_mut() else {
        return;
    };
    *constant = 0;
    let len = w.len();
    // `reciprocals[k]` is `1/k`, so entry `a` of this slice divides by `a + 1`.
    let reciprocals = &context.reciprocals()[1..=len];
    let Some((first, _)) = w.split_first_mut() else {
        return;
    };
    *first = field.one();
    // `w[a]` holds `w_(a+1)`; each `w_(k+1)` pairs `w[a]` with
    // `w[k-1-a]`, each unordered pair once and a square when `k` is odd.
    for (k, &reciprocal) in (1..len).zip(&reciprocals[1..]) {
        // The checked splits cannot fail for `k < len`; they leave a
        // never-taken exit where an unchecked split leaves a panic path.
        let Some((done, rest)) = w.split_at_mut_checked(k) else {
            break;
        };
        let Some(slot) = rest.first_mut() else {
            break;
        };
        // `low` and `high` both hold `k / 2` terms, and the reversal of
        // `high` pairs with `low`; an odd `k` adds the middle term squared.
        let half = k / 2;
        let (Some(low), Some(high)) = (done.get(..half), done.get(k - half..)) else {
            break;
        };
        let (mut sum, mut top) = (0u128, 0u64);
        for (&low, &high) in low.iter().zip(high.iter().rev()) {
            let (next, carry) = sum.overflowing_add(u128::from(low) * u128::from(high));
            sum = next;
            top += u64::from(carry);
        }
        let folded = [sum as u64, (sum >> 64) as u64, top]
            .into_iter()
            .fold(0, |acc, digit| field.reduce_wide(acc, digit));
        let pairs = field.mul(folded, radix);
        let mut total = field.add(pairs, pairs);
        if let (1, Some(&term)) = (k % 2, done.get(half)) {
            total = field.add(total, field.square(term));
        }
        *slot = field.neg(field.mul(total, reciprocal));
    }
    for (slot, &reciprocal) in w.iter_mut().zip(reciprocals) {
        *slot = field.mul(*slot, reciprocal);
    }
}

/// Montgomery form of `(j!)^2` modulo the bound prime.
fn factorial_square(context: &PrimeContext, j: usize) -> u64 {
    context.field().square(context.factorial(j))
}
