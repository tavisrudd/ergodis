//! Exact integers from their residues modulo several word-size primes.
//!
//! Garner's algorithm turns the residues into mixed-radix digits with word
//! arithmetic only, and one Horner pass assembles the integer. Each value
//! costs a number of word operations quadratic in the number of primes, plus
//! one big-integer assembly. A basis built by [`CrtBasis::for_unsigned`]
//! recovers every integer in `[0, bound]`; one built by
//! [`CrtBasis::for_signed`] recovers every integer of magnitude at most
//! `bound`.

use num_bigint::{BigInt, BigUint, Sign};
use thiserror::Error;

use crate::montgomery::Montgomery;
use crate::ntt::ntt_primes;
use crate::primality::is_prime_u64;

#[cfg(test)]
mod tests;

/// Why a basis could not be built, or a value could not be processed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CrtError {
    /// The primes with the requested two-adicity do not reach the bound.
    #[error("the primes with the requested two-adicity do not exceed the bound")]
    PrimesExhausted,
    /// A modulus is not an odd prime, or appears twice.
    #[error("CRT moduli must be distinct odd primes; {0} is not")]
    InvalidModulus(u64),
    /// The two-adicity lies outside `1..=61`.
    #[error("the two-adicity must lie in 1..=61")]
    InvalidTwoAdicity,
    /// The basis has no primes.
    #[error("a CRT basis needs at least one prime")]
    Empty,
    /// The scratch or output slice is shorter than the basis or the
    /// requested prefix, or the prefix is longer than the basis.
    #[error("the slice or the basis is shorter than the number of primes used")]
    ShortSlice,
}

/// Distinct odd primes with the constants Garner's algorithm needs.
#[derive(Clone, Debug)]
pub struct CrtBasis {
    fields: Box<[Montgomery]>,
    /// Entry `i` is the Montgomery form, modulo prime `i`, of the inverse of
    /// the product of the earlier primes.
    garner: Box<[u64]>,
    product: BigUint,
    half_product: BigUint,
}

impl CrtBasis {
    /// The basis of the given distinct odd primes, in order.
    pub fn new(primes: &[u64]) -> Result<Self, CrtError> {
        if primes.is_empty() {
            return Err(CrtError::Empty);
        }
        if let Some(&bad) = primes.iter().find(|&&p| p < 3 || !is_prime_u64(p)) {
            return Err(CrtError::InvalidModulus(bad));
        }
        let mut sorted = primes.to_vec();
        sorted.sort_unstable();
        if let Some(pair) = sorted.windows(2).find(|pair| pair[0] == pair[1]) {
            return Err(CrtError::InvalidModulus(pair[0]));
        }
        Ok(Self::from_valid(primes))
    }

    /// The shortest prefix of [`ntt_primes`]`(two_adicity)` that recovers
    /// every integer in `[0, bound]`.
    pub fn for_unsigned(bound: &BigUint, two_adicity: u32) -> Result<Self, CrtError> {
        if !(1..=61).contains(&two_adicity) {
            return Err(CrtError::InvalidTwoAdicity);
        }
        let mut primes = Vec::new();
        let mut product = BigUint::from(1u32);
        for prime in ntt_primes(two_adicity) {
            primes.push(prime);
            product *= prime;
            if product > *bound {
                return Ok(Self::from_valid(&primes));
            }
        }
        Err(CrtError::PrimesExhausted)
    }

    /// The shortest prefix of [`ntt_primes`]`(two_adicity)` that recovers
    /// every integer of magnitude at most `magnitude` by the centered lift.
    pub fn for_signed(magnitude: &BigUint, two_adicity: u32) -> Result<Self, CrtError> {
        Self::for_unsigned(&(magnitude << 1u32), two_adicity)
    }

    fn from_valid(primes: &[u64]) -> Self {
        let fields: Box<[Montgomery]> = primes.iter().map(|&p| Montgomery::new(p)).collect();
        let garner = fields
            .iter()
            .enumerate()
            .map(|(i, field)| {
                let earlier = primes[..i].iter().fold(field.one(), |acc, &p| {
                    field.mul(acc, field.to_montgomery(p))
                });
                field.inverse_prime(earlier)
            })
            .collect();
        let product: BigUint = primes.iter().map(|&p| BigUint::from(p)).product();
        let half_product = &product >> 1u32;
        Self {
            fields,
            garner,
            product,
            half_product,
        }
    }

    /// The primes' fields, in basis order.
    pub fn fields(&self) -> &[Montgomery] {
        &self.fields
    }

    /// The number of primes; at least one.
    pub fn len(&self) -> usize {
        self.fields.len()
    }

    /// Always false: a basis has at least one prime.
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// The product of the primes.
    pub fn product(&self) -> &BigUint {
        &self.product
    }

    /// Write the Montgomery form of `value` modulo each prime into `out`.
    pub fn residues(&self, value: &BigInt, out: &mut [u64]) -> Result<(), CrtError> {
        self.residues_unsigned(value.magnitude(), out)?;
        if value.sign() == Sign::Minus {
            for (slot, field) in out.iter_mut().zip(&self.fields[..]) {
                *slot = field.neg(*slot);
            }
        }
        Ok(())
    }

    /// Write the Montgomery form of a nonnegative `value` modulo each prime
    /// into `out`.
    pub fn residues_unsigned(&self, value: &BigUint, out: &mut [u64]) -> Result<(), CrtError> {
        #[cfg(test)]
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        let out = out.get_mut(..self.len()).ok_or(CrtError::ShortSlice)?;
        // Digits outside, primes inside: every per-prime loop runs the same
        // straight-line step.
        let mut digits = value.iter_u64_digits().rev();
        let Some(leading) = digits.next() else {
            out.fill(0);
            return Ok(());
        };
        for (slot, field) in out.iter_mut().zip(&self.fields[..]) {
            *slot = field.to_montgomery(leading);
        }
        for digit in digits {
            for (slot, field) in out.iter_mut().zip(&self.fields[..]) {
                *slot = field.push_digit(*slot, digit);
            }
        }
        Ok(())
    }

    /// The length of the shortest prefix of the basis whose primes recover
    /// every integer below `2^bits`, judged from each prime's bit length
    /// alone, or `None` when the whole basis does not pass that test. The
    /// prefix may be one prime longer than the exact shortest one.
    pub fn prefix_for_bits(&self, bits: u64) -> Option<usize> {
        let mut covered = 0u64;
        for (count, field) in self.fields.iter().enumerate() {
            if covered >= bits && count > 0 {
                return Some(count);
            }
            covered += u64::from(field.modulus().ilog2());
        }
        (covered >= bits).then_some(self.len())
    }

    /// The integer in `[0, M)` whose residue modulo prime `i` is the reduced
    /// Montgomery form `residue(i)`. `digits` is scratch of at least
    /// [`Self::len`] words.
    pub fn reconstruct_unsigned(
        &self,
        residue: impl Fn(usize) -> u64,
        digits: &mut [u64],
    ) -> Result<BigUint, CrtError> {
        self.reconstruct_unsigned_prefix(self.len(), residue, digits)
    }

    /// The integer below the product of the first `count` primes whose
    /// residue modulo prime `i < count` is `residue(i)`; `residue` is not
    /// called for later primes. Garner's digits do not depend on later
    /// primes, so this is [`Self::reconstruct_unsigned`] on a shorter basis.
    /// `digits` is scratch of at least `count` words.
    pub fn reconstruct_unsigned_prefix(
        &self,
        count: usize,
        residue: impl Fn(usize) -> u64,
        digits: &mut [u64],
    ) -> Result<BigUint, CrtError> {
        let fields = self.fields.get(..count).ok_or(CrtError::ShortSlice)?;
        let digits = digits.get_mut(..count).ok_or(CrtError::ShortSlice)?;
        for (i, field) in fields.iter().enumerate() {
            // The value of the earlier digits modulo this prime, by Horner.
            let mut earlier = 0u64;
            for (&digit, other) in digits[..i].iter().zip(&fields[..i]).rev() {
                earlier = field.add(
                    field.mul(earlier, field.to_montgomery(other.modulus())),
                    field.to_montgomery(digit),
                );
            }
            let difference = field.sub(residue(i), earlier);
            digits[i] = field.from_montgomery(field.mul(difference, self.garner[i]));
        }
        let mut value = BigUint::from(0u32);
        for (&digit, field) in digits.iter().zip(fields).rev() {
            value *= field.modulus();
            value += digit;
        }
        Ok(value)
    }

    /// The integer in `(-M/2, M/2]` with the given residues; see
    /// [`Self::reconstruct_unsigned`].
    pub fn reconstruct_signed(
        &self,
        residue: impl Fn(usize) -> u64,
        digits: &mut [u64],
    ) -> Result<BigInt, CrtError> {
        let value = self.reconstruct_unsigned(residue, digits)?;
        Ok(if value > self.half_product {
            BigInt::from_biguint(Sign::Minus, &self.product - value)
        } else {
            BigInt::from_biguint(Sign::Plus, value)
        })
    }
}
