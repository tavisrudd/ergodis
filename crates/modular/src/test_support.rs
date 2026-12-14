//! Deterministic inputs and schoolbook references shared by the unit tests.

use crate::montgomery::Montgomery;
use crate::ntt::{ntt_primes, NttPrime};

pub(crate) struct XorShift(pub(crate) u64);

impl XorShift {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// Tables for the largest transform prime with two-adicity at least 20.
pub(crate) fn test_prime(max_len: usize) -> NttPrime {
    let prime = ntt_primes(20).next().unwrap();
    NttPrime::new(prime, max_len).unwrap()
}

pub(crate) fn random_residues(field: &Montgomery, rng: &mut XorShift, len: usize) -> Vec<u64> {
    (0..len)
        .map(|_| field.to_montgomery(rng.next() % field.modulus()))
        .collect()
}

/// The first `out_len` coefficients of `left * right`.
pub(crate) fn reference_product(
    field: &Montgomery,
    left: &[u64],
    right: &[u64],
    out_len: usize,
) -> Vec<u64> {
    let mut out = vec![0u64; out_len];
    for (i, &a) in left.iter().enumerate() {
        for (j, &b) in right.iter().enumerate() {
            if i + j < out_len {
                out[i + j] = field.add(out[i + j], field.mul(a, b));
            }
        }
    }
    out
}
