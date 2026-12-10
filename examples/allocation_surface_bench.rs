//! Counter harness for the allocation surface kernels.
//!
//! Usage: `allocation_surface_bench <surface|count> <iterations>` or
//! `allocation_surface_bench score <pairs|ladder> <priority> <witness|certificate> <iterations>`
//!
//! Prepares one deterministic instance outside the measured loop, then runs
//! `iterations` rounds of a full `reset_build` and `advance_build` followed by
//! a sweep of queries. Both score instances have 1000 families and a maximum
//! of 10000. `pairs` gives each family two random options, many of which
//! pruning drops. `ladder` gives each family four options whose first score
//! rises with the load, so every option is kept and later-option passes
//! dominate the work. Comparing two iteration counts under `perf stat`
//! removes process startup and preparation from the per-round cost. Prints the
//! transitions per build and a checksum of every answer and witness.

#[path = "driver_support/rng.rs"]
mod rng;
use rng::next_u32;

use std::hint::black_box;

use ergodis::allocation_surface::{AllocationSource, ScoreRetention, ScoreSurface};
use ergodis_contract::capacity_selection::Instance;

const FAMILIES: usize = 64;
const OPTIONS: usize = 3;
const MAXIMUM: u32 = 60;

fn source() -> AllocationSource {
    let mut state = 0x5eed_u64;
    let families: Vec<Vec<Vec<u32>>> = (0..FAMILIES)
        .map(|_| {
            (0..OPTIONS)
                .map(|_| vec![next_u32(&mut state) % 12, next_u32(&mut state) % 12])
                .collect()
        })
        .collect();
    AllocationSource::new(&families, 2).expect("valid source")
}

fn fold(checksum: u64, value: u64) -> u64 {
    checksum.rotate_left(5) ^ value
}

fn score(
    ladder: bool,
    priority: u32,
    retention: ScoreRetention,
    iterations: usize,
    checksum: &mut u64,
) -> u64 {
    const SCORE_FAMILIES: usize = 1000;
    const SCORE_MAXIMUM: u32 = 10_000;
    let mut state = 0x5c0e_u64;
    let options = if ladder { 4 } else { 2 };
    let offsets: Vec<u32> = (0..=SCORE_FAMILIES as u32).map(|j| options * j).collect();
    let mut loads = Vec::new();
    let mut scores = Vec::new();
    for _ in 0..SCORE_FAMILIES {
        let mut load = 0;
        for _ in 0..options {
            load = if ladder {
                load + 1 + next_u32(&mut state) % 6
            } else {
                1 + next_u32(&mut state) % 20
            };
            loads.push(load);
            for r in 0..priority {
                let noise = i64::from(next_u32(&mut state) % 64) - 8;
                scores.push(if ladder && r == 0 {
                    3 * i64::from(load) + noise.rem_euclid(3)
                } else {
                    noise
                });
            }
        }
    }
    let instance = Instance::new(priority, &offsets, &loads, &scores).expect("instance");
    let mut surface = ScoreSurface::new(&instance, SCORE_MAXIMUM, retention).expect("surface");
    let mut score = vec![0i64; priority as usize];
    let mut choices = vec![0u32; SCORE_FAMILIES];
    for _ in 0..iterations {
        surface.reset_build();
        surface.advance_build(black_box(SCORE_FAMILIES));
        for budget in (0..=SCORE_MAXIMUM).step_by(250) {
            let load = surface.query(budget, &mut score, &mut choices);
            *checksum = fold(*checksum, u64::from(load.expect("built")));
            *checksum = score.iter().fold(*checksum, |c, &x| fold(c, x as u64));
            *checksum = choices.iter().fold(*checksum, |c, &x| fold(c, x.into()));
        }
    }
    surface.transitions()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mode = args.next().expect("mode");
    if mode == "score" {
        let ladder = match args.next().as_deref() {
            Some("pairs") => false,
            Some("ladder") => true,
            _ => panic!("unknown score instance"),
        };
        let priority: u32 = args.next().and_then(|v| v.parse().ok()).expect("priority");
        let retention = match args.next().as_deref() {
            Some("witness") => ScoreRetention::Witness,
            Some("certificate") => ScoreRetention::Certificate,
            _ => panic!("unknown retention"),
        };
        let iterations: usize = args
            .next()
            .and_then(|v| v.parse().ok())
            .expect("iterations");
        let mut checksum = 0;
        let transitions = score(ladder, priority, retention, iterations, &mut checksum);
        println!("{{\"mode\":\"score\",\"priority\":{priority},\"iterations\":{iterations},\"transitions\":{transitions},\"checksum\":{checksum}}}");
        return;
    }
    let iterations: usize = args
        .next()
        .and_then(|value| value.parse().ok())
        .expect("iterations");
    let maxima = [MAXIMUM, MAXIMUM];
    let mut choices = vec![0u32; FAMILIES];
    let mut checksum = 0u64;
    let transitions = match mode.as_str() {
        "surface" => {
            let mut surface = source().surface(&maxima).expect("surface");
            for _ in 0..iterations {
                surface.reset_build();
                surface.advance_build(black_box(FAMILIES));
                for capacity in (0..=MAXIMUM).step_by(3) {
                    let answer = surface.query(&[capacity, MAXIMUM - capacity], &mut choices);
                    checksum = fold(checksum, u64::from(answer.expect("built")));
                    checksum = choices.iter().fold(checksum, |c, &x| fold(c, x.into()));
                }
            }
            surface.transitions()
        }
        "count" => {
            let mut surface = source().count_surface(&maxima).expect("count surface");
            for _ in 0..iterations {
                surface.reset_build();
                surface.advance_build(black_box(FAMILIES));
                for capacity in (0..=MAXIMUM).step_by(3) {
                    let answer = surface.query(&[capacity, MAXIMUM - capacity], &mut choices);
                    checksum = fold(checksum, u64::from(answer.expect("built")));
                    checksum = choices.iter().fold(checksum, |c, &x| fold(c, x.into()));
                }
            }
            surface.transitions()
        }
        _ => panic!("unknown mode"),
    };
    println!("{{\"mode\":\"{mode}\",\"iterations\":{iterations},\"transitions\":{transitions},\"checksum\":{checksum}}}");
}
