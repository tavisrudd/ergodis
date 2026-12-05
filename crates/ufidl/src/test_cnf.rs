//! Deterministic random inputs for tests: small CNFs for the Boolean core
//! and certificate replay, and the generator behind them.

use crate::cnf::{lit_neg, lit_pos, Lit};

/// Deterministic xorshift generator.
pub(crate) struct XorShift(pub(crate) u64);

impl XorShift {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A CNF over 2 to 8 variables of one- to three-literal clauses, so units
/// and binaries are common; returns the variable count and the clauses.
pub(crate) fn random_cnf(rng: &mut XorShift) -> (u32, Vec<Vec<Lit>>) {
    let n = 2 + rng.below(7) as u32;
    let m = 1 + rng.below(4 * n as u64) as usize;
    let clauses = (0..m)
        .map(|_| {
            let len = 1 + rng.below(3) as usize;
            (0..len)
                .map(|_| {
                    let v = rng.below(n as u64) as u32;
                    if rng.below(2) == 0 {
                        lit_pos(v)
                    } else {
                        lit_neg(v)
                    }
                })
                .collect()
        })
        .collect();
    (n, clauses)
}
