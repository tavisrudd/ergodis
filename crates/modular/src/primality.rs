//! Deterministic primality, factorisation and the Jacobi symbol for 64-bit
//! integers.
//!
//! Miller-Rabin with the seven bases of Jim Sinclair is a proof of primality
//! for every `n < 2^64`. Composite cofactors are split by Brent's variant of
//! Pollard's rho. Factorisations go into a fixed array: a 64-bit integer has
//! at most fifteen distinct prime factors.

use num_integer::Integer;

use crate::montgomery::Montgomery;

#[cfg(test)]
mod tests;

const SINCLAIR_BASES: [u64; 7] = [2, 325, 9375, 28178, 450775, 9780504, 1795265022];
const SMALL_PRIMES: [u64; 15] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47];

/// True exactly when `n` is prime.
pub fn is_prime_u64(n: u64) -> bool {
    if n < 2 {
        return false;
    }
    for q in SMALL_PRIMES {
        if n == q {
            return true;
        }
        if n.is_multiple_of(q) {
            return false;
        }
    }
    if n < 53 * 53 {
        return true;
    }
    let f = Montgomery::new(n);
    let d = (n - 1) >> (n - 1).trailing_zeros();
    let s = (n - 1).trailing_zeros();
    let one = f.one();
    let minus_one = f.neg(one);
    'bases: for base in SINCLAIR_BASES {
        let a = base % n;
        if a == 0 {
            continue;
        }
        let mut x = f.pow(f.to_montgomery(a), d);
        if x == one || x == minus_one {
            continue;
        }
        for _ in 1..s {
            x = f.square(x);
            if x == minus_one {
                continue 'bases;
            }
        }
        return false;
    }
    true
}

/// A nontrivial factor of an odd composite `n` that is not a prime power of a
/// small prime, by Brent's rho with batched gcds.
fn rho_factor(n: u64) -> u64 {
    let f = Montgomery::new(n);
    let mut c = 1u64;
    loop {
        let cm = f.to_montgomery(c);
        let mut y = f.to_montgomery(2);
        let mut x;
        let mut q = f.one();
        let mut g;
        let mut r = 1u64;
        let mut ys;
        const BATCH: u64 = 64;
        'outer: loop {
            x = y;
            for _ in 0..r {
                y = f.add(f.square(y), cm);
            }
            let mut k = 0;
            while k < r {
                ys = y;
                let lim = BATCH.min(r - k);
                for _ in 0..lim {
                    y = f.add(f.square(y), cm);
                    q = f.mul(q, f.sub(x, y));
                }
                g = Integer::gcd(&f.from_montgomery(q), &n);
                k += lim;
                if g != 1 {
                    if g == n {
                        // Backtrack one step at a time.
                        loop {
                            ys = f.add(f.square(ys), cm);
                            g = Integer::gcd(&f.from_montgomery(f.sub(x, ys)), &n);
                            if g != 1 {
                                break;
                            }
                        }
                    }
                    break 'outer;
                }
            }
            r <<= 1;
        }
        if g != n {
            return g;
        }
        c += 1;
    }
}

/// Prime factorisation of `n >= 1` into a fixed array.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Factorisation {
    /// Distinct primes in increasing order, then unused zero entries.
    primes: [u64; 16],
    exponents: [u32; 16],
    len: usize,
}

impl Factorisation {
    /// Distinct prime factors in increasing order.
    pub fn primes(&self) -> &[u64] {
        &self.primes[..self.len]
    }

    /// Exponent of each prime in [`Self::primes`], in the same order.
    pub fn exponents(&self) -> &[u32] {
        &self.exponents[..self.len]
    }

    fn push(&mut self, p: u64) {
        for i in 0..self.len {
            if self.primes[i] == p {
                self.exponents[i] += 1;
                return;
            }
        }
        self.primes[self.len] = p;
        self.exponents[self.len] = 1;
        self.len += 1;
    }

    fn sort(&mut self) {
        let len = self.len;
        for i in 1..len {
            let mut j = i;
            while j > 0 && self.primes[j - 1] > self.primes[j] {
                self.primes.swap(j - 1, j);
                self.exponents.swap(j - 1, j);
                j -= 1;
            }
        }
    }
}

/// Factor `n >= 1` completely. Every returned prime passes `is_prime_u64`.
pub fn factor_u64(mut n: u64) -> Factorisation {
    assert!(n >= 1);
    let mut out = Factorisation::default();
    for q in SMALL_PRIMES {
        while n.is_multiple_of(q) {
            out.push(q);
            n /= q;
        }
    }
    // Explicit stack of composite cofactors; depth is at most 64.
    let mut stack = [0u64; 64];
    let mut top = 0;
    if n > 1 {
        stack[0] = n;
        top = 1;
    }
    while top > 0 {
        top -= 1;
        let m = stack[top];
        if is_prime_u64(m) {
            out.push(m);
            continue;
        }
        let d = rho_factor(m);
        stack[top] = d;
        stack[top + 1] = m / d;
        top += 2;
    }
    out.sort();
    out
}

/// Jacobi symbol `(a / n)` for odd `n`, by the binary algorithm.
pub fn jacobi_symbol(mut a: u64, mut n: u64) -> i32 {
    debug_assert!(n & 1 == 1);
    a %= n;
    let mut sign = 1i32;
    while a != 0 {
        let twos = a.trailing_zeros();
        a >>= twos;
        // (2/n) = -1 exactly when n = 3 or 5 mod 8.
        if twos & 1 == 1 && matches!(n & 7, 3 | 5) {
            sign = -sign;
        }
        // Quadratic reciprocity for odd a and n.
        if a & n & 2 != 0 {
            sign = -sign;
        }
        core::mem::swap(&mut a, &mut n);
        a %= n;
    }
    if n == 1 {
        sign
    } else {
        0
    }
}
