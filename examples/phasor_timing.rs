//! Time the two routes to exact phasor moments, stage by stage, and the
//! marginal cost of a loss gradient.
//!
//! Usage: `phasor_timing <route> <stop> <steps> <order> <bits> <rounds>`.
//!
//! - `route` is `transform`, `recurrence`, or `check`. `check` runs both
//!   routes once through fraction reduction and asserts identical results.
//! - `stop` is the last stage each round runs, of `setup` (grouping, prime
//!   search and workspace), `forward` (the per-prime passes), `lift` (the
//!   moments reconstructed from their residues) and `reduce` (the normalized
//!   moments in lowest terms). Instruction counts per stage come from the
//!   difference of two runs that stop at adjacent stages.
//! - `stop` may instead be `gradient`, with the `transform` route: the walk
//!   is built once before the rounds, and each round computes one loss
//!   gradient, which runs the reverse pass modulo every prime the gradient
//!   needs. The difference of two round counts gives the cost of one
//!   gradient.
//! - The steps are distinct lengths of exactly `bits` bits; `rounds` is at
//!   least one.
//!
//! The program prints the prime count, the modulus bits, the median wall
//! time of each stage it ran, digests of the last round's results and the
//! peak resident set. The digests are FNV-1a over each integer's
//! little-endian byte length (eight bytes) followed by its little-endian
//! magnitude, zero as one zero byte: `moments_digest` covers `A_0..A_M`,
//! `reduced_digest` each reduced numerator then denominator, and
//! `gradient_digest` each fixed-total gradient entry as a sign byte (one
//! for negative) then its magnitude. External controls print the same
//! digests, so their outputs can be compared with the timed binary.

use std::time::{Duration, Instant};

use ergodis::phasor_moments::{MomentRoute, MomentStages, PhasorPrefix, PhasorWalk};
use num_bigint::{BigInt, BigUint, Sign};

#[path = "driver_support/rss.rs"]
mod rss;

const STAGES: [&str; 5] = ["setup", "forward", "lift", "reduce", "gradient"];
const GRADIENT: usize = 4;

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    let usage = "usage: phasor_timing <transform|recurrence|check> \
                 <setup|forward|lift|reduce|gradient> <steps> <order> <bits> <rounds>, \
                 with rounds >= 1 and gradient only for transform";
    let number = |index: usize| -> usize {
        arguments
            .get(index)
            .and_then(|a| a.parse().ok())
            .expect(usage)
    };
    let route = arguments.get(1).expect(usage).as_str();
    let stop = arguments.get(2).expect(usage).as_str();
    let stop = STAGES.iter().position(|&s| s == stop).expect(usage);
    let (count, order, bits, rounds) = (number(3), number(4), number(5), number(6));
    assert!(rounds >= 1, "{usage}");
    let steps = distinct_steps(count, bits);
    if route == "check" {
        let transform = full(&steps, order, MomentRoute::Transform);
        let recurrence = full(&steps, order, MomentRoute::Recurrence);
        assert_eq!(transform, recurrence, "the routes disagree");
        println!("parity ok: {} moments", transform.0.moments().len());
        println!("peak_rss_kib {}", rss::peak_rss_kib());
        return;
    }
    let route = match route {
        "transform" => MomentRoute::Transform,
        "recurrence" if stop != GRADIENT => MomentRoute::Recurrence,
        _ => panic!("{usage}"),
    };
    let stages = MomentStages::prepare(&steps, order).expect("valid steps");
    println!(
        "primes {} modulus_bits {}",
        stages.primes(),
        stages.modulus_bits()
    );
    let (digests, mut times) = if stop == GRADIENT {
        gradient_rounds(&steps, order, rounds)
    } else {
        stage_rounds(&steps, order, route, stop, rounds)
    };
    for (stage, samples) in times.iter_mut().enumerate() {
        if samples.is_empty() {
            continue;
        }
        samples.sort_unstable();
        let median = samples[samples.len() / 2];
        println!("{} {:.6} s", STAGES[stage], median.as_secs_f64());
    }
    for (name, digest) in digests {
        println!("{name} {digest:016x}");
    }
    println!("peak_rss_kib {}", rss::peak_rss_kib());
}

/// Wall time per stage of each round, indexed like [`STAGES`].
type Times = Vec<Vec<Duration>>;

/// Named digests of the last round's results.
type Digests = Vec<(&'static str, u64)>;

/// Run the stages through `stop` from scratch, `rounds` times.
fn stage_rounds(
    steps: &[u64],
    order: usize,
    route: MomentRoute,
    stop: usize,
    rounds: usize,
) -> (Digests, Times) {
    let mut times: Times = (0..=stop).map(|_| Vec::with_capacity(rounds)).collect();
    let mut last_prefix = None;
    let mut last_reduced = None;
    for _ in 0..rounds {
        let mut clock = Instant::now();
        // The push is not charged to the next stage.
        let mut lap = |stage: usize, times: &mut Times| {
            times[stage].push(clock.elapsed());
            clock = Instant::now();
        };
        let mut stages = MomentStages::prepare(steps, order).expect("valid steps");
        lap(0, &mut times);
        if stop >= 1 {
            stages.forward(route).expect("bound primes");
            lap(1, &mut times);
        }
        if stop >= 2 {
            let prefix = stages.moments();
            lap(2, &mut times);
            if stop >= 3 {
                last_reduced = Some(prefix.reduced());
                lap(3, &mut times);
            }
            last_prefix = Some(prefix);
        }
        std::hint::black_box(&stages);
    }
    let mut digests = Digests::new();
    if let Some(prefix) = &last_prefix {
        let moments = prefix.moments().iter().fold(FNV_OFFSET, digest);
        digests.push(("moments_digest", moments));
    }
    if let Some(reduced) = &last_reduced {
        let reduced = reduced
            .iter()
            .fold(FNV_OFFSET, |hash, (numerator, denominator)| {
                digest(digest(hash, numerator), denominator)
            });
        digests.push(("reduced_digest", reduced));
    }
    (digests, times)
}

/// Build the walk once, then compute one loss gradient per round.
fn gradient_rounds(steps: &[u64], order: usize, rounds: usize) -> (Digests, Times) {
    let mut times: Times = (0..STAGES.len()).map(|_| Vec::new()).collect();
    times[GRADIENT].reserve_exact(rounds);
    let mut walk = PhasorWalk::new(steps, order).expect("valid steps");
    let loss: Vec<BigInt> = (0..=order)
        .map(|j| BigInt::from(j as i64 % 7 - 3))
        .collect();
    let scale = BigUint::from(1u32);
    let mut last = None;
    for _ in 0..rounds {
        let clock = Instant::now();
        let gradient = walk.loss_gradient(&loss, &scale).expect("valid loss");
        times[GRADIENT].push(clock.elapsed());
        last = Some(gradient);
    }
    let gradient = last.expect("at least one round");
    let hash = gradient
        .fixed_total()
        .iter()
        .fold(FNV_OFFSET, |hash, entry| {
            let sign = u8::from(entry.sign() == Sign::Minus);
            digest(
                (hash ^ u64::from(sign)).wrapping_mul(FNV_PRIME),
                entry.magnitude(),
            )
        });
    (vec![("gradient_digest", hash)], times)
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// FNV-1a over the little-endian byte length and magnitude of `value`.
fn digest(hash: u64, value: &BigUint) -> u64 {
    let bytes = value.to_bytes_le();
    let length = (bytes.len() as u64).to_le_bytes();
    length.iter().chain(&bytes).fold(hash, |h, &byte| {
        (h ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
    })
}

/// `count` distinct lengths of exactly `bits` bits, spread by an odd stride.
fn distinct_steps(count: usize, bits: usize) -> Vec<u64> {
    assert!((2..=63).contains(&bits), "bits must lie in 2..=63");
    let half = 1u64 << (bits - 1);
    assert!(count as u64 <= half, "too many distinct steps for the bits");
    let stride = 0x9e37_79b9_7f4a_7c15u64 & (half - 1) | 1;
    (0..count as u64)
        .map(|i| half + (i.wrapping_mul(stride) & (half - 1)))
        .collect()
}

/// The moments and their reduced fractions by one route.
fn full(
    steps: &[u64],
    order: usize,
    route: MomentRoute,
) -> (PhasorPrefix, Vec<(BigUint, BigUint)>) {
    let mut stages = MomentStages::prepare(steps, order).expect("valid steps");
    stages.forward(route).expect("bound primes");
    let prefix = stages.moments();
    let reduced = prefix.reduced();
    (prefix, reduced)
}
