//! Montgomery arithmetic modulo an odd 64-bit modulus.
//!
//! Residues are `u64` values in Montgomery form with `R = 2^64`. The
//! reduction uses the subtractive form `hi(t) - hi(m n)`, which never
//! overflows, so every odd modulus below `2^64` is supported. Prime fields
//! and odd composite moduli (for primality tests and factoring) share this
//! type. Reductions select with conditional moves, because their conditions
//! depend on the data and mispredict as branches.

use core::hint::select_unpredictable;

#[cfg(test)]
mod tests;

/// Odd modulus with its Montgomery constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Montgomery {
    /// The modulus `n`, odd and at least 3.
    modulus: u64,
    /// `n^{-1} mod 2^64`.
    modulus_inverse: u64,
    /// `R^2 mod n`.
    r_squared: u64,
    /// `R mod n`, the Montgomery form of 1.
    one: u64,
}

const _: () =
    assert!(core::mem::size_of::<Montgomery>() == 32 && core::mem::align_of::<Montgomery>() == 8);

impl Montgomery {
    /// Constants for an odd modulus `n >= 3`.
    ///
    /// # Panics
    ///
    /// Panics when `n` is even or below 3.
    pub fn new(n: u64) -> Self {
        assert!(
            n >= 3 && n & 1 == 1,
            "Montgomery modulus must be odd and at least 3"
        );
        // Newton iteration doubles the correct low bits; an odd `n` is its
        // own inverse modulo 8, so five steps reach 96 bits.
        let mut inverse = n;
        for _ in 0..5 {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(n.wrapping_mul(inverse)));
        }
        debug_assert_eq!(n.wrapping_mul(inverse), 1);
        let one = ((1u128 << 64) % n as u128) as u64;
        let r_squared = ((one as u128 * one as u128) % n as u128) as u64;
        Self {
            modulus: n,
            modulus_inverse: inverse,
            r_squared,
            one,
        }
    }

    /// The modulus `n`.
    #[inline(always)]
    pub fn modulus(&self) -> u64 {
        self.modulus
    }

    /// `n^{-1} mod 2^64`.
    #[inline(always)]
    pub fn modulus_inverse(&self) -> u64 {
        self.modulus_inverse
    }

    /// `R^2 mod n`, the Montgomery form of `R`.
    #[inline(always)]
    pub fn r_squared(&self) -> u64 {
        self.r_squared
    }

    /// Montgomery form of 1.
    #[inline(always)]
    pub fn one(&self) -> u64 {
        self.one
    }

    /// Montgomery product `a b R^{-1} mod n` for reduced inputs.
    #[inline(always)]
    pub fn mul(&self, a: u64, b: u64) -> u64 {
        let t = a as u128 * b as u128;
        self.reduce_wide(t as u64, (t >> 64) as u64)
    }

    /// Montgomery reduction `(high 2^64 + low) R^{-1} mod n` of any two
    /// words: below `n` when `high < n`, otherwise a congruent word.
    ///
    /// Folding the base-`2^64` digits `d_0..d_(w-1)` of an integer `x`,
    /// least significant first, as `acc = reduce_wide(acc, d_i)` from
    /// `acc = 0` leaves `acc` congruent to `x R^{1-w}`.
    #[inline(always)]
    pub fn reduce_wide(&self, low: u64, high: u64) -> u64 {
        // `m n` agrees with `low` in its low word, so the subtraction is
        // exact in the high word and lies in `(-n, 2^64)`.
        let m = low.wrapping_mul(self.modulus_inverse);
        let mn_high = ((m as u128 * self.modulus as u128) >> 64) as u64;
        let (r, borrow) = high.overflowing_sub(mn_high);
        select_unpredictable(borrow, r.wrapping_add(self.modulus), r)
    }

    /// Montgomery square of a reduced input.
    #[inline(always)]
    pub fn square(&self, a: u64) -> u64 {
        self.mul(a, a)
    }

    /// Sum of reduced inputs.
    #[inline(always)]
    pub fn add(&self, a: u64, b: u64) -> u64 {
        let (s, carry) = a.overflowing_add(b);
        let (d, borrow) = s.overflowing_sub(self.modulus);
        // Keep the unreduced sum exactly when a + b < n.
        select_unpredictable(!carry & borrow, s, d)
    }

    /// Difference of reduced inputs.
    #[inline(always)]
    pub fn sub(&self, a: u64, b: u64) -> u64 {
        let (d, borrow) = a.overflowing_sub(b);
        select_unpredictable(borrow, d.wrapping_add(self.modulus), d)
    }

    /// Negation of a reduced input.
    #[inline(always)]
    pub fn neg(&self, a: u64) -> u64 {
        self.sub(0, a)
    }

    /// Montgomery form of any `u64`, reduced or not. The reduction is
    /// exact because `a * R^2 mod n < n * 2^64` for every `a < 2^64`.
    #[inline(always)]
    pub fn to_montgomery(&self, a: u64) -> u64 {
        self.mul(a, self.r_squared)
    }

    /// Montgomery form of the integer with the given base-`2^64` digits,
    /// most significant first, by Horner's rule without division.
    pub fn from_digits(&self, digits_high_first: impl IntoIterator<Item = u64>) -> u64 {
        digits_high_first
            .into_iter()
            .fold(0, |acc, digit| self.push_digit(acc, digit))
    }

    /// Montgomery form of `a * 2^64 + digit`, given `a` in Montgomery form:
    /// one step of [`Self::from_digits`].
    #[inline(always)]
    pub fn push_digit(&self, a: u64, digit: u64) -> u64 {
        // In Montgomery form, multiplying by `R^2` multiplies the value by
        // the radix `2^64 = R`.
        self.add(self.mul(a, self.r_squared), self.to_montgomery(digit))
    }

    /// Montgomery form of a signed integer.
    pub fn from_signed(&self, a: i128) -> u64 {
        let r = a.rem_euclid(self.modulus as i128) as u64;
        self.to_montgomery(r)
    }

    /// Ordinary residue of a Montgomery value.
    #[inline(always)]
    pub fn from_montgomery(&self, a: u64) -> u64 {
        self.mul(a, 1)
    }

    /// `a^e` in Montgomery form.
    pub fn pow(&self, a: u64, mut e: u64) -> u64 {
        let mut base = a;
        let mut acc = self.one;
        while e != 0 {
            if e & 1 == 1 {
                acc = self.mul(acc, base);
            }
            base = self.square(base);
            e >>= 1;
        }
        acc
    }

    /// Inverse of a nonzero element modulo a prime, by Fermat's little
    /// theorem. The result is meaningless when the modulus is composite.
    #[inline]
    pub fn inverse_prime(&self, a: u64) -> u64 {
        self.pow(a, self.modulus - 2)
    }
}
