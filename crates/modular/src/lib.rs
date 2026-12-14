//! Exact arithmetic modulo word-size primes.
//!
//! [`montgomery`] multiplies modulo any odd 64-bit number without division.
//! [`primality`] proves primality and factors 64-bit integers
//! deterministically. [`ntt`] transforms polynomials modulo primes with large
//! power-of-two roots of unity. [`context::PrimeContext`] computes products,
//! series inverses, logarithms and exponentials, weighted power sums and
//! multipoint evaluations modulo one prime at a time, and [`crt`] recovers
//! exact integers from residues modulo many primes.

pub mod context;
pub mod crt;
pub mod montgomery;
pub mod ntt;
pub mod primality;
mod series;
mod tree;

#[cfg(test)]
mod test_support;
