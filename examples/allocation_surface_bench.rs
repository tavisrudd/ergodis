//! Counter harness for the allocation surface kernels.
//!
//! Usage: `allocation_surface_bench <surface|count> <iterations>`,
//! `allocation_surface_bench score <pairs|ladder> <priority> <witness|certificate> <iterations>`
//! or `allocation_surface_bench file <path> <maximum> <budget> <retention> <stop> <queries>`, where
//! the retention may also be `checkpoints`.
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
//!
//! `file` reads one instance (`k n`, then per family its option count and
//! each option's load and k scores, whitespace separated) and stops after a
//! cumulative stage: `load` (read and validate), `new` (admit and allocate
//! the surface for every budget up to `maximum`), `build` (one full build),
//! `query` (`queries` answers for `budget`, each with its witness; a surface
//! that keeps checkpoints builds its choices again for each) or `emit`
//! (one query, then its dense certificate into a presized buffer), `record`
//! (one query, then `queries` certificates as records in memory), `check` (one
//! such record, then `queries` checks of it by the verifier) or `prove`
//! (one query, then a second build that the verifier checks). Comparing
//! the user-space instructions of two stops or query counts gives a stage's
//! cost. Clocks stop at the in-memory result; the JSON line printed after the
//! last stage carries the answer, the witness (`u32::MAX` for no option) and
//! the peak resident set.

#[path = "driver_support/rng.rs"]
mod rng;
#[path = "driver_support/rss.rs"]
mod rss;
use rng::next_u32;

use std::hint::black_box;
use std::time::Instant;

use ergodis::allocation_surface::{AllocationSource, ScoreRetention, ScoreSurface};
use ergodis::selection_dense::Payload;
use ergodis_certificate_codec::SliceSink;
use ergodis_contract::capacity_selection::Instance;
use ergodis_verify::capacity_selection::{check, Claim};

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

fn retention(name: Option<String>) -> ScoreRetention {
    match name.as_deref() {
        Some("witness") => ScoreRetention::Witness,
        Some("certificate") => ScoreRetention::Certificate,
        Some("checkpoints") => ScoreRetention::Checkpoints,
        _ => panic!("unknown retention"),
    }
}

fn file(mut args: impl Iterator<Item = String>) {
    let mut arg = || args.next().expect("missing argument");
    let path = arg();
    let maximum = arg().parse().expect("maximum");
    let budget = arg().parse().expect("budget");
    let retention = retention(Some(arg()));
    let stop = arg();
    let queries: u32 = arg().parse().expect("queries");
    let text = std::fs::read_to_string(path).expect("instance file");
    let clock = Instant::now();
    let mut words = text
        .split_ascii_whitespace()
        .map(|w| w.parse::<i64>().expect("integer"));
    let mut word = || words.next().expect("truncated instance");
    let (k, n) = (word() as u32, word() as usize);
    let (mut offsets, mut loads, mut scores) = (vec![0u32], Vec::new(), Vec::new());
    for _ in 0..n {
        let count = word() as u32;
        for _ in 0..count {
            loads.push(u32::try_from(word()).expect("load"));
            scores.extend((0..k).map(|_| word()));
        }
        offsets.push(offsets[offsets.len() - 1] + count);
    }
    let instance = Instance::new(k, &offsets, &loads, &scores).expect("instance");
    let mut out = format!(
        "{{\"stop\":\"{stop}\",\"load_ns\":{}",
        clock.elapsed().as_nanos()
    );
    let (mut score, mut choices) = (vec![0i64; k as usize], vec![0u32; n]);
    let mut stage = |name: &str, clock: Instant| {
        out += &format!(",\"{name}_ns\":{}", clock.elapsed().as_nanos())
    };
    let clock = Instant::now();
    let surface = (stop != "load").then(|| ScoreSurface::new(&instance, maximum, retention));
    let mut extra = match &surface {
        Some(Err(refusal)) => format!(",\"refused\":\"{refusal:?}\""),
        _ => String::new(),
    };
    if let Some(Ok(mut surface)) = surface {
        stage("new", clock);
        let shape = surface.shape();
        extra = format!(
            ",\"cells\":{},\"workspace_bytes\":{}",
            shape.cells, shape.workspace_bytes
        );
        if stop != "new" {
            let clock = Instant::now();
            surface.build();
            stage("build", clock);
            extra += &format!(",\"transitions\":{}", surface.transitions());
        }
        let mut load = [0];
        if ["query", "emit", "record", "check", "prove"].contains(&stop.as_str()) {
            let mut query = || {
                let budgets = [black_box(budget)];
                let repeated =
                    surface.answers(&budgets, &mut score, &mut load, &mut choices, |_| true);
                black_box(repeated.expect("query"))
            };
            let clock = Instant::now();
            let repeated = query();
            stage("query", clock);
            let clock = Instant::now();
            for _ in 1..if ["record", "check"].contains(&stop.as_str()) {
                1
            } else {
                queries
            } {
                query();
            }
            stage("query_repeat", clock);
            extra += &format!(",\"repeated\":{repeated},\"score\":{score:?}");
            extra += &format!(",\"load\":{},\"witness\":{choices:?}", load[0]);
        }
        if stop == "record" {
            let payload = Payload::new(&surface, &instance, budget).expect("certificate");
            let clock = Instant::now();
            for _ in 0..queries {
                black_box(payload.certificate()).expect("record");
            }
            stage("record", clock);
        }
        if stop == "check" {
            let payload = Payload::new(&surface, &instance, budget).expect("certificate");
            let certificate = payload.certificate().expect("record");
            let clock = Instant::now();
            for _ in 0..queries {
                black_box(check(&instance, black_box(&certificate))).expect("proof");
            }
            stage("check", clock);
        }
        if stop == "prove" {
            let claim = Claim {
                budget,
                score: &score,
                load: load[0].into(),
                witness: &choices,
            };
            let clock = Instant::now();
            let proved = surface.prove(&instance, &[claim], |_| true).expect("proof");
            stage("prove", clock);
            extra += &format!(",\"proved\":{}", proved.len());
        }
        if stop == "emit" {
            let mut buffer = vec![0u8; shape.certificate_bytes];
            let clock = Instant::now();
            let payload = Payload::new(&surface, &instance, budget).expect("certificate");
            let (_, bytes) = SliceSink::new(&mut buffer).finish(&payload).expect("emit");
            stage("emit", clock);
            extra += &format!(",\"certificate_bytes\":{}", bytes.len());
        }
    }
    println!("{out}{extra},\"peak_rss_kib\":{}}}", rss::peak_rss_kib());
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mode = args.next().expect("mode");
    if mode == "file" {
        file(args);
        return;
    }
    if mode == "score" {
        let ladder = match args.next().as_deref() {
            Some("pairs") => false,
            Some("ladder") => true,
            _ => panic!("unknown score instance"),
        };
        let priority: u32 = args.next().and_then(|v| v.parse().ok()).expect("priority");
        let retention = retention(args.next());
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
