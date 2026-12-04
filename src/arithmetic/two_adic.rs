//! Allocation-free 2-adic lifting for cyclic autocorrelation.
//!
//! If `c = a + 2^k x`, with every coordinate of `x` binary, then
//!
//! `A_s(c) = A_s(a) + 2^k sum_i(a_i x_{i+s} + x_i a_{i+s}) (mod 2^(k+1))`.
//!
//! The omitted term is `2^(2k) A_s(x)`, which is divisible by `2^(k+1)` for
//! `k >= 1`. Every one-bit lift is therefore an affine map over `F_2`, and no
//! search tree or certificate transcript is needed to replay it.
//!
//! The carrier length is a free parameter: the const-generic entry points take
//! the length as `N`, and the slice entry points take it at run time. Nothing
//! here assumes a particular family of lengths or moduli.

use thiserror::Error;

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum TwoAdicError {
    #[error("the lift exponent must lie in 1..=15")]
    InvalidExponent,
    #[error("a base coefficient is not reduced modulo 2^k")]
    BaseOutOfRange,
    #[error("a lift coordinate is not binary")]
    NonBinaryLift,
    #[error("the cyclic carrier must be nonempty")]
    EmptyCarrier,
    #[error("the base and lift vectors have different lengths")]
    LengthMismatch,
    #[error("the orbit-class count must lie in 1..=64")]
    InvalidClassCount,
    #[error("an orbit class or shift is outside the canonical carrier")]
    InvalidOrbitSemantics,
}

/// The exact quadratic form over `F_2` behind a weighted binary orbit
/// autocorrelation expression, on at most 64 orbit classes.
///
/// The record is plain inline data, so it can be carried through a hot loop
/// and replayed without allocation.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BinaryOrbitQuadraticForm {
    /// Coefficients of `x_i^2 = x_i`.
    pub diagonal: u64,
    /// Row `i` stores coefficients of `x_i x_j`; only bits `j > i` are used.
    pub mixed_upper: [u64; MAX_ORBIT_CLASSES],
    /// The number of orbit classes the form was synthesized for.
    pub class_count: u8,
}

/// The largest orbit-class count representable in one machine word.
pub const MAX_ORBIT_CLASSES: usize = 64;

const _: () = assert!(std::mem::size_of::<BinaryOrbitQuadraticForm>() == 528);
const _: () = assert!(std::mem::align_of::<BinaryOrbitQuadraticForm>() == 8);

impl BinaryOrbitQuadraticForm {
    /// Whether the form is identically zero.
    pub fn is_zero(&self) -> bool {
        self.diagonal == 0 && self.mixed_upper.iter().all(|&row| row == 0)
    }

    /// Evaluate the form on the indicator word of a set of orbit classes.
    pub fn evaluate(&self, class_bits: u64) -> u8 {
        let mut value = ((self.diagonal & class_bits).count_ones() & 1) as u8;
        let mut first_bits = class_bits;
        while first_bits != 0 {
            let first = first_bits.trailing_zeros() as usize;
            first_bits &= first_bits - 1;
            value ^= ((self.mixed_upper[first] & class_bits).count_ones() & 1) as u8;
        }
        value
    }
}

/// Prove that a weighted binary autocorrelation expression vanishes for every
/// coefficient vector constant on the supplied orbit classes.
///
/// The expression is quadratic over `F_2`, so it is identically zero exactly
/// when it vanishes on every basis vector and every sum of two basis vectors.
/// This checks that structural criterion directly, from canonical
/// point-to-class semantics rather than a truth-table certificate. The fixed
/// loops allocate nothing and do not recurse.
pub fn prove_binary_orbit_autocorrelation_invariant<
    const N: usize,
    const CLASSES: usize,
    const SHIFTS: usize,
>(
    point_classes: &[u8; N],
    shifts: &[u16; SHIFTS],
    weights: &[u8; SHIFTS],
) -> Result<bool, TwoAdicError> {
    Ok(
        synthesize_binary_orbit_autocorrelation_form::<N, CLASSES, SHIFTS>(
            point_classes,
            shifts,
            weights,
        )?
        .is_zero(),
    )
}

/// Synthesize the exact quadratic form behind a weighted binary orbit
/// autocorrelation expression.
///
/// The output is a fixed-size record regardless of the search domain and is
/// independently replayable from canonical orbit semantics.
pub fn synthesize_binary_orbit_autocorrelation_form<
    const N: usize,
    const CLASSES: usize,
    const SHIFTS: usize,
>(
    point_classes: &[u8; N],
    shifts: &[u16; SHIFTS],
    weights: &[u8; SHIFTS],
) -> Result<BinaryOrbitQuadraticForm, TwoAdicError> {
    if N == 0 {
        return Err(TwoAdicError::EmptyCarrier);
    }
    if CLASSES == 0 || CLASSES > MAX_ORBIT_CLASSES {
        return Err(TwoAdicError::InvalidClassCount);
    }
    if point_classes
        .iter()
        .any(|&class| usize::from(class) >= CLASSES)
        || shifts.iter().any(|&shift| usize::from(shift) >= N)
    {
        return Err(TwoAdicError::InvalidOrbitSemantics);
    }

    let mut form = BinaryOrbitQuadraticForm {
        diagonal: 0,
        mixed_upper: [0; MAX_ORBIT_CLASSES],
        class_count: CLASSES as u8,
    };
    for first in 0..CLASSES {
        let first_value = binary_orbit_quadratic(point_classes, shifts, weights, 1_u64 << first);
        form.diagonal |= u64::from(first_value) << first;
        for second in first + 1..CLASSES {
            let input = (1_u64 << first) | (1_u64 << second);
            let mixed = binary_orbit_quadratic(point_classes, shifts, weights, input)
                ^ first_value
                ^ binary_orbit_quadratic(point_classes, shifts, weights, 1_u64 << second);
            form.mixed_upper[first] |= u64::from(mixed) << second;
        }
    }
    Ok(form)
}

fn binary_orbit_quadratic<const N: usize, const SHIFTS: usize>(
    point_classes: &[u8; N],
    shifts: &[u16; SHIFTS],
    weights: &[u8; SHIFTS],
    class_bits: u64,
) -> u8 {
    let mut value = 0_u8;
    for shift_index in 0..SHIFTS {
        if weights[shift_index] & 1 == 0 {
            continue;
        }
        let shift = usize::from(shifts[shift_index]);
        for point in 0..N {
            let left = (class_bits >> point_classes[point]) as u8 & 1;
            let right = (class_bits >> point_classes[(point + shift) % N]) as u8 & 1;
            value ^= left & right;
        }
    }
    value
}

/// Evaluate the theorem-derived autocorrelation lift without allocation, for a
/// carrier length fixed at compile time.
///
/// The returned value is reduced modulo `2^(k + 1)`. `base` and `lift` are
/// canonical semantic inputs, not trusted derived feature columns.
///
/// Both vectors are validated in full before any accumulation, so a call with
/// an out-of-range base coordinate reports [`TwoAdicError::BaseOutOfRange`]
/// even when a lift coordinate is also nonbinary; the accept/reject decision
/// does not depend on that precedence.
///
/// This is the hot-loop entry point and is monomorphized on the carrier
/// length, so the compiler sees the trip count and the index bounds. The
/// run-time-length sibling [`lift_autocorrelation_slices`] is deliberately a
/// separate body: routing this one through it hides the trip count, so the
/// loop keeps a bounds check and a run-time trip count on every iteration.
#[inline(always)]
pub fn lift_autocorrelation<const N: usize>(
    base: &[u16; N],
    lift: &[u8; N],
    shift: usize,
    exponent: u8,
) -> Result<u16, TwoAdicError> {
    if N == 0 {
        return Err(TwoAdicError::EmptyCarrier);
    }
    if !(1..=15).contains(&exponent) {
        return Err(TwoAdicError::InvalidExponent);
    }
    let half_modulus = 1_u16 << exponent;
    let modulus = u32::from(half_modulus) << 1;
    // Validate the semantic inputs once, before the accumulation loop: every
    // coordinate is read twice there, so the checks are redundant per element
    // and cost measurable instructions inside the hot body.
    if base.iter().any(|&value| value >= half_modulus) {
        return Err(TwoAdicError::BaseOutOfRange);
    }
    if lift.iter().any(|&value| value > 1) {
        return Err(TwoAdicError::NonBinaryLift);
    }
    let mut base_correlation = 0_u64;
    let mut cross_parity = 0_u8;
    let shift = shift % N;
    for index in 0..N {
        let other = if index + shift < N {
            index + shift
        } else {
            index + shift - N
        };
        let left = base[index];
        let right = base[other];
        let left_lift = lift[index];
        let right_lift = lift[other];
        base_correlation += u64::from(left) * u64::from(right);
        cross_parity ^= ((left as u8 & right_lift) ^ (left_lift & right as u8)) & 1;
    }
    let lifted = base_correlation + u64::from(half_modulus) * u64::from(cross_parity);
    Ok((lifted % u64::from(modulus)) as u16)
}

/// Evaluate the autocorrelation lift for a carrier length supplied at run time.
///
/// Semantics are identical to [`lift_autocorrelation`], which the parity tests
/// check on shared fixtures; prefer that entry point inside a hot loop.
pub fn lift_autocorrelation_slices(
    base: &[u16],
    lift: &[u8],
    shift: usize,
    exponent: u8,
) -> Result<u16, TwoAdicError> {
    if base.is_empty() {
        return Err(TwoAdicError::EmptyCarrier);
    }
    if base.len() != lift.len() {
        return Err(TwoAdicError::LengthMismatch);
    }
    if !(1..=15).contains(&exponent) {
        return Err(TwoAdicError::InvalidExponent);
    }
    let length = base.len();
    let half_modulus = 1_u16 << exponent;
    let modulus = u32::from(half_modulus) << 1;
    if base.iter().any(|&value| value >= half_modulus) {
        return Err(TwoAdicError::BaseOutOfRange);
    }
    if lift.iter().any(|&value| value > 1) {
        return Err(TwoAdicError::NonBinaryLift);
    }
    let mut base_correlation = 0_u64;
    let mut cross_parity = 0_u8;
    let shift = shift % length;
    for index in 0..length {
        let other = if index + shift < length {
            index + shift
        } else {
            index + shift - length
        };
        let left = base[index];
        let right = base[other];
        let left_lift = lift[index];
        let right_lift = lift[other];
        base_correlation += u64::from(left) * u64::from(right);
        cross_parity ^= ((left as u8 & right_lift) ^ (left_lift & right as u8)) & 1;
    }
    let lifted = base_correlation + u64::from(half_modulus) * u64::from(cross_parity);
    Ok((lifted % u64::from(modulus)) as u16)
}

/// Return the total cyclic autocorrelation modulo `2^k` from the row sum.
///
/// This is the structural identity `sum_s A_s(c) = (sum_i c_i)^2`, obtained by
/// reindexing the double sum.
pub fn autocorrelation_total_from_row_sum(row_sum: u64, exponent: u8) -> Result<u16, TwoAdicError> {
    if !(1..=15).contains(&exponent) {
        return Err(TwoAdicError::InvalidExponent);
    }
    let mask = (1_u128 << exponent) - 1;
    Ok((u128::from(row_sum).pow(2) & mask) as u16)
}

#[cfg(test)]
mod tests;
