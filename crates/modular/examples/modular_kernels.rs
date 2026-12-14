//! Run one modular kernel repeatedly, for profiling.
//!
//! Usage: `modular_kernels <mode> <log2-size> <rounds>`, where the mode is
//! one of:
//!
//! - `transform`: one forward and one inverse transform of twice the size;
//! - `multiply`: one product of two series of the given size;
//! - `exp`: the exponential of a series of the given size;
//! - `power-sums`: power sums of as many points as terms;
//! - `evaluate`: a polynomial with as many terms as points.
//!
//! The program prints a checksum so the work cannot be optimized away.

use ergodis_modular::context::{PrimeContext, MAX_TERMS};
use ergodis_modular::montgomery::Montgomery;
use ergodis_modular::ntt::{ntt_primes, NttPrime};

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    let usage =
        "usage: modular_kernels <transform|multiply|exp|power-sums|evaluate> <log2-size> <rounds>";
    let mode = arguments.get(1).expect(usage).as_str();
    let bits: u32 = arguments.get(2).and_then(|a| a.parse().ok()).expect(usage);
    let rounds: u64 = arguments.get(3).and_then(|a| a.parse().ok()).expect(usage);
    let size = 1usize
        .checked_shl(bits)
        .filter(|&size| size <= MAX_TERMS)
        .expect("the size must be a power of two at most MAX_TERMS");
    let two_adicity = PrimeContext::two_adicity(size).expect("a supported size");
    let prime = ntt_primes(two_adicity).next().expect("a transform prime");
    let mut out = vec![0u64; size];
    if mode == "transform" {
        // Only the tables, so counters exclude series and tree setup.
        let tables = NttPrime::new(prime, 2 * size).expect("transform tables");
        let mut buffer = powers(tables.field(), 2 * size);
        for _ in 0..rounds {
            tables.forward(&mut buffer);
            tables.inverse(&mut buffer);
        }
        out.copy_from_slice(&buffer[..size]);
        print_checksum(&out);
        return;
    }
    let mut context = PrimeContext::new(prime, size).expect("a context");
    let field = *context.field();
    let values = powers(&field, size);
    match mode {
        "multiply" => {
            for _ in 0..rounds {
                context.multiply(&values, &values, &mut out);
            }
        }
        "exp" => {
            for _ in 0..rounds {
                context.exp(&values[1..], &mut out);
            }
        }
        "power-sums" => {
            let weights = vec![field.one(); size];
            for _ in 0..rounds {
                context.power_sums(&values, &weights, &mut out);
            }
        }
        "evaluate" => {
            for _ in 0..rounds {
                context.evaluate(&values, &values, &mut out);
            }
        }
        _ => panic!("{usage}"),
    }
    print_checksum(&out);
}

/// Consecutive powers of a fixed element: distinct, unstructured residues.
fn powers(field: &Montgomery, len: usize) -> Vec<u64> {
    let base = field.to_montgomery(0x9e37_79b9_7f4a_7c15);
    (0..len)
        .scan(field.one(), |power, _| {
            *power = field.mul(*power, base);
            Some(*power)
        })
        .collect()
}

fn print_checksum(out: &[u64]) {
    let checksum = out.iter().fold(0u64, |acc, &v| acc.rotate_left(7) ^ v);
    println!("{checksum:016x}");
}
