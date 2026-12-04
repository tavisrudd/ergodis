//! Negative-control benchmark tier.
//!
//! Six deterministic instances on the two sides of the compiler's current
//! frontier, three predicted to lose and three predicted to win against the
//! incumbent control, chosen by the predeclared classifier in
//! `docs/ergodis-shape-classifier.md`. This driver both emits an instance as
//! canonical JSON, so the control solves exactly the same instance, and runs
//! the ergodis side of the paired comparison.
//!
//! usage:
//!   negative_control_tier emit  <row>
//!   negative_control_tier solve <row> [repetitions]
//!   negative_control_tier count <row>
//!   negative_control_tier solve-file[-warm] <input.json> [repetitions] [method]
//!
//! `<row>` is one of L1 L2 L3 W1 W2 W3, or one of the crossover-ladder rows
//! C1..C8, which walk the bounded subset-sum width towards and past its cap.

#[path = "negative_control_tier/record.rs"]
mod record;

use ergodis::{
    scheduler_dense::{PartitionPayload, RootPayload},
    scheduler_dominance_dense::{DominancePayload, DominanceSource},
    subset_dense::{SubsetPayload, SubsetQuery, SubsetSource},
};
use ergodis_certificate_codec::{
    completion::OutputWindow, DecodeLimits, DecoderRegistration, DenseReader, Registry,
};
use std::process::ExitCode;

fn dense_projection(bytes: &[u8], decoders: &[DecoderRegistration<'_>]) -> serde_json::Value {
    let mut json = Vec::new();
    DenseReader::new(bytes)
        .decode_json(
            &Registry::new(decoders).expect("unique dense formats"),
            DecodeLimits {
                input_bytes: 256 << 20,
                records: 4_194_304,
                nesting: 64,
                json_bytes: 256 << 20,
            },
            None,
            &mut json,
        )
        .expect("closed dense result projects");
    serde_json::from_slice(&json).expect("common reader emits JSON")
}

use ergodis::bounded_subset_sum::{
    BoundedSubsetSumBounds, BoundedSubsetSumPlan, MAX_SUBSET_SUM_ITEMS,
    MAX_SUBSET_SUM_REACHABILITY_WORDS, MAX_SUBSET_SUM_TRANSITIONS, MAX_SUBSET_SUM_WIDTH,
};
use ergodis::scheduler::WeightedRepairProblem;
use ergodis::scheduler_bound::{
    solve_certified_with_workspace, verify_certificate, BoundWorkspace,
};
use ergodis::scheduler_dominance::DominanceMode;
use ergodis::subset_sum_feasibility::{
    SubsetSumFeasibilityBounds, SubsetSumFeasibilityPlan, SubsetSumMethod,
};

/// Dense-output timing metadata surrounds the unchanged legacy result fields.
#[derive(serde::Serialize)]
struct DenseSolveRecord<'a> {
    #[serde(flatten)]
    solve: record::SolveRecord<'a>,
    clock: &'a str,
    result_format: &'a str,
    dense_bytes: u64,
    dense_projection: &'a serde_json::Value,
}

/// SplitMix64: a deterministic, seed-reproducible generator so that the ergodis
/// side and the control side construct byte-identical instances.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform on `0..bound`, by rejection, so the stream is width-independent.
    fn below(&mut self, bound: u64) -> u64 {
        assert!(bound > 0);
        let zone = u64::MAX - (u64::MAX % bound);
        loop {
            let draw = self.next();
            if draw < zone {
                return draw % bound;
            }
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Instance {
    SubsetSum {
        weights: Vec<i64>,
        target: i64,
    },
    Scheduler {
        capacities: Vec<u32>,
        families: Vec<Vec<Vec<u32>>>,
        #[serde(default)]
        grading: Option<Vec<u32>>,
    },
}

/// L1: generic weights with a dynamic-programming width near one million. On
/// the not-yet-compiled side: the exact state is the arithmetic range of the
/// data rather than its structure.
fn instance_l1() -> Instance {
    let mut rng = SplitMix64(0x0C10_3801);
    let mut weights: Vec<i64> = (0..60).map(|_| 1 + rng.below(32_000) as i64).collect();
    weights.sort_unstable();
    // A target that is attainable by construction: the sum of every third item.
    let target = weights.iter().step_by(3).sum();
    Instance::SubsetSum { weights, target }
}

/// L3: the same kernel one magnitude further out, past the compiled width cap.
/// The predicted outcome is a declared-bounds refusal, which is the boundary
/// this tier exists to publish.
fn instance_l3() -> Instance {
    let mut rng = SplitMix64(0x0C10_3803);
    let mut weights: Vec<i64> = (0..40).map(|_| 1 + rng.below(200_000) as i64).collect();
    weights.sort_unstable();
    let target = weights.iter().step_by(3).sum();
    Instance::SubsetSum { weights, target }
}

/// W1: the same kernel on the compiles-today side. Items drawn from six distinct
/// small weights: a repeated interface, so the compiled width is set by the
/// structure rather than by the magnitude of the data.
fn instance_w1() -> Instance {
    let alphabet = [3_i64, 5, 7, 11, 13, 17];
    let mut rng = SplitMix64(0x0C10_3811);
    // Sixty items keeps the exact subset count inside `u64`; the win comes from
    // the six-symbol alphabet, not from the item count.
    let mut weights: Vec<i64> = (0..60)
        .map(|_| alphabet[rng.below(alphabet.len() as u64) as usize])
        .collect();
    weights.sort_unstable();
    let target = weights.iter().step_by(2).sum();
    Instance::SubsetSum { weights, target }
}

/// L2: six independent resources with generic wide loads and no grading. The
/// Pareto frontier is the state, and it grows with the load range.
fn instance_l2() -> Instance {
    let mut rng = SplitMix64(0x0C10_3802);
    let resources = 6_usize;
    let demands = 18_usize;
    let options = 4_usize;
    let families: Vec<Vec<Vec<u32>>> = (0..demands)
        .map(|_| {
            (0..options)
                .map(|_| (0..resources).map(|_| 1 + rng.below(9) as u32).collect())
                .collect()
        })
        .collect();
    // Capacities admit roughly two thirds of the demands, so the optimum is
    // interior rather than "repair everything".
    let capacities = vec![40_u32; resources];
    Instance::Scheduler {
        capacities,
        families,
        grading: None,
    }
}

/// W2: the balanced graded profile. Every option carries the same weighted
/// mass, so the positive-grading certificate applies and dominance pruning is
/// provably unnecessary: a linear conservation law in the sense of the
/// classifier.
fn instance_w2() -> Instance {
    let mut rng = SplitMix64(0x0C10_3812);
    let weights = vec![1_u32, 2];
    let mass = 6_u32;
    let demands = 400_usize;
    let families: Vec<Vec<Vec<u32>>> = (0..demands)
        .map(|_| {
            (0..4)
                .map(|_| graded_option(&mut rng, &weights, mass))
                .collect()
        })
        .collect();
    Instance::Scheduler {
        capacities: vec![120, 120],
        families,
        grading: Some(weights),
    }
}

/// Draws a load vector whose weighted mass is exactly `mass`.
fn graded_option(rng: &mut SplitMix64, weights: &[u32], mass: u32) -> Vec<u32> {
    loop {
        let a = rng.below(u64::from(mass) + 1) as u32;
        let remaining = mass - a * weights[0];
        if a * weights[0] > mass {
            continue;
        }
        if !remaining.is_multiple_of(weights[1]) {
            continue;
        }
        return vec![a, remaining / weights[1]];
    }
}

/// W3: a repeated interface at scale. Four thousand demands over six distinct
/// demand types and two resources; the compiled model has six option types.
fn instance_w3() -> Instance {
    let types: [[[u32; 2]; 3]; 6] = [
        [[1, 0], [0, 2], [2, 1]],
        [[2, 0], [0, 1], [1, 1]],
        [[0, 3], [3, 0], [1, 2]],
        [[1, 1], [2, 2], [0, 1]],
        [[3, 1], [1, 0], [0, 2]],
        [[2, 2], [0, 3], [1, 1]],
    ];
    let mut rng = SplitMix64(0x0C10_3813);
    let families: Vec<Vec<Vec<u32>>> = (0..4_000)
        .map(|_| {
            let chosen = &types[rng.below(6) as usize];
            chosen.iter().map(|load| load.to_vec()).collect()
        })
        .collect();
    Instance::Scheduler {
        capacities: vec![150, 150],
        families,
        grading: None,
    }
}

/// Crossover ladder: the L1 shape with the weight magnitude, and therefore the
/// compiled dynamic-programming width, increased step by step towards and past
/// the bounded subset-sum width cap. This is what turns the L1/L3 bracket into a
/// measured phase transition.
fn instance_crossover(maximum_weight: u64) -> Instance {
    let mut rng = SplitMix64(0x0C10_3820 ^ maximum_weight);
    let mut weights: Vec<i64> = (0..60)
        .map(|_| 1 + rng.below(maximum_weight) as i64)
        .collect();
    weights.sort_unstable();
    let target = weights.iter().step_by(3).sum();
    Instance::SubsetSum { weights, target }
}

fn instance(row: &str) -> Instance {
    match row {
        "C1" => instance_crossover(2_000),
        "C2" => instance_crossover(6_000),
        "C3" => instance_crossover(12_000),
        "C4" => instance_crossover(20_000),
        "C5" => instance_crossover(28_000),
        "C6" => instance_crossover(34_000),
        "C7" => instance_crossover(40_000),
        "C8" => instance_crossover(60_000),
        "L1" => instance_l1(),
        "L2" => instance_l2(),
        "L3" => instance_l3(),
        "W1" => instance_w1(),
        "W2" => instance_w2(),
        "W3" => instance_w3(),
        other => panic!("unknown negative-control row: {other}"),
    }
}

fn emit(row: &str) {
    let value = match instance(row) {
        Instance::SubsetSum { weights, target } => serde_json::json!({
            "row": row,
            "kind": "subset_sum",
            "weights": weights,
            "target": target,
        }),
        Instance::Scheduler {
            capacities,
            families,
            grading,
        } => serde_json::json!({
            "row": row,
            "kind": "scheduler",
            "capacities": capacities,
            "families": families,
            "grading": grading,
        }),
    };
    println!("{value}");
}

fn peak_rss_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|line| line.strip_prefix("VmHWM:"))
                .and_then(|value| value.split_whitespace().next().map(str::to_owned))
        })
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

fn subset_sum_bounds() -> BoundedSubsetSumBounds {
    BoundedSubsetSumBounds {
        maximum_items: MAX_SUBSET_SUM_ITEMS,
        maximum_sum_width: MAX_SUBSET_SUM_WIDTH,
        maximum_reachability_words: MAX_SUBSET_SUM_REACHABILITY_WORDS,
        maximum_transitions: MAX_SUBSET_SUM_TRANSITIONS,
    }
}

fn count_ladder(row: &str) -> ExitCode {
    let Instance::SubsetSum { weights, target } = instance(row) else {
        panic!("count requires a subset-sum row");
    };
    let width = usize::try_from(weights.iter().sum::<i64>() + 1).expect("positive ladder width");
    let mut bounds = subset_sum_bounds();
    bounds.maximum_sum_width = 2_000_000;
    let source = SubsetSource::new(&weights, target, SubsetQuery::Count).expect("subset source");
    let result = BoundedSubsetSumPlan::compile(&weights, target, bounds).and_then(|plan| {
        let transitions = plan.transition_bound();
        let mut workspace = plan.workspace();
        plan.certificate(&mut workspace)
            .map(|certificate| (certificate, transitions))
    });
    let mut bytes = Vec::new();
    let transitions = match &result {
        Ok((certificate, transitions)) => {
            ergodis_certificate_codec::write_dense(
                &mut bytes,
                &SubsetPayload::count(&source, certificate),
            )
            .expect("count output");
            Some(*transitions)
        }
        Err(error) => {
            ergodis_certificate_codec::write_dense(
                &mut bytes,
                &SubsetPayload::refused(&source, *error),
            )
            .expect("refusal output");
            None
        }
    };
    println!(
        "{}",
        serde_json::json!({
            "row": row,
            "width": width,
            "workspace_bytes": width * 16 + width.div_ceil(64) * (weights.len() + 1) * 8,
            "transitions": transitions,
            "dense_projection": dense_projection(&bytes, ergodis::subset_dense::DECODERS),
        })
    );
    ExitCode::SUCCESS
}

fn solve(row: &str, repetitions: u32) -> ExitCode {
    let started = std::time::Instant::now();
    solve_instance(row, instance(row), repetitions, None, started)
}

fn solve_instance(
    row: &str,
    source: Instance,
    repetitions: u32,
    method: Option<SubsetSumMethod>,
    started: std::time::Instant,
) -> ExitCode {
    let mut status = "ok";
    let mut answer = 0_i64;
    let mut work = 0_u64;
    let mut representation = 0_u64;
    let mut detail = String::new();
    let mut certificate_bytes = 0_u64;
    let mut replay_ns = 0_u128;
    let mut elapsed_ns = 0_u128;
    let result_format;
    let mut dense_bytes = 0_u64;
    let mut projection = serde_json::Value::Null;
    // Certified dominance pruning counters, null for non-scheduler rows.
    let mut dominance = serde_json::Value::Null;

    // Wide resource frontiers on modest independent demand sets suit the
    // closing Lagrangian bound. Graded and repeated-type inputs retain their
    // existing exact frontier and counted routes.
    if let Instance::Scheduler {
        capacities,
        families,
        grading: None,
    } = &source
    {
        if capacities.len() >= 4 && (12..=64).contains(&families.len()) {
            return certify_instance(row, source, repetitions, started);
        }
    }

    match source {
        Instance::SubsetSum { weights, target } => {
            if method.is_some() || weights.len() >= 64 {
                return feasibility(
                    row,
                    &weights,
                    target,
                    repetitions,
                    method.unwrap_or(SubsetSumMethod::Automatic),
                    started,
                );
            }
            // The compiled width is the arithmetic range of the data; it is the
            // quantity the width cap bounds, so report it whether or not the
            // instance compiles.
            let span: i128 = weights
                .iter()
                .filter(|&&weight| weight > 0)
                .map(|&weight| i128::from(weight))
                .sum::<i128>()
                - weights
                    .iter()
                    .filter(|&&weight| weight < 0)
                    .map(|&weight| i128::from(weight))
                    .sum::<i128>();
            detail = format!("width={}", span + 1);
            let binding = SubsetSource::new(&weights, target, SubsetQuery::Feasibility)
                .expect("subset source binding");
            let started = std::time::Instant::now();
            let mut output = OutputWindow::new(Vec::new()).expect("one native operation");
            match BoundedSubsetSumPlan::compile(&weights, target, subset_sum_bounds()) {
                Ok(plan) => {
                    representation = plan.transition_bound();
                    let mut workspace = plan.workspace();
                    let mut witness = vec![0_u64; plan.witness_words()];
                    for _ in 0..repetitions {
                        let count = plan
                            .solve_into(&mut workspace, &mut witness)
                            .expect("compiled bounded subset-sum plan solves");
                        answer = i64::from(count > 0);
                        work = work.wrapping_add(count.min(1));
                        output.sink_mut().clear();
                        output
                            .publish(&SubsetPayload::feasibility(&binding, count != 0, &witness))
                            .expect("bounded subset output");
                    }
                    let closed = output
                        .finish(|| started.elapsed().as_nanos())
                        .expect("subset output flushed");
                    elapsed_ns = closed.stopped;
                    dense_bytes = closed.publication.total_bytes;
                    result_format = ergodis::subset_dense::FORMAT;
                    projection = dense_projection(&closed.sink, ergodis::subset_dense::DECODERS);
                    // The certificate is the selected-item bitmask; the
                    // independent replay adds the selected weights and compares
                    // the sum with the target, touching neither the plan nor the
                    // dynamic-programming state.
                    certificate_bytes = 8 * witness.len() as u64;
                    let replay_started = std::time::Instant::now();
                    let mut sum = 0_i64;
                    for (item, &weight) in weights.iter().enumerate() {
                        if witness[item / 64] >> (item % 64) & 1 == 1 {
                            sum += weight;
                        }
                    }
                    if answer != 0 {
                        assert_eq!(sum, target, "independent subset-sum replay disagrees");
                    }
                    replay_ns = replay_started.elapsed().as_nanos();
                }
                Err(_) => {
                    drop(output);
                    return feasibility_prepared(
                        row,
                        &weights,
                        target,
                        repetitions,
                        SubsetSumMethod::Automatic,
                        PreparedSubset {
                            binding: &binding,
                            started,
                        },
                    );
                }
            }
        }
        Instance::Scheduler {
            capacities,
            families,
            grading,
        } => {
            let binding =
                DominanceSource::new(&capacities, &families).expect("ordered scheduling binding");
            result_format = ergodis::scheduler_dominance_dense::FORMAT;
            let started = std::time::Instant::now();
            let mut output = OutputWindow::new(Vec::new()).expect("one native operation");
            let problem = match &grading {
                Some(weights) => WeightedRepairProblem::from_families_with_positive_grading(
                    &capacities,
                    &families,
                    weights,
                ),
                None => WeightedRepairProblem::from_families(&capacities, &families),
            };
            match problem {
                Ok(mut problem) => {
                    // The dominance relation is selectable so one binary
                    // can serve both sides of an in-process A/B.
                    problem.set_dominance_mode(
                        match std::env::var("ERGODIS_DOMINANCE_MODE").as_deref() {
                            Ok("legacy") => DominanceMode::Legacy,
                            Ok("clamped") => DominanceMode::ClampedSuffix,
                            _ => DominanceMode::Exact,
                        },
                    );
                    let mut last = None;
                    for _ in 0..repetitions {
                        let result = problem
                            .solve_adaptive()
                            .expect("compiled weighted repair problem solves");
                        answer = result.repaired_count() as i64;
                        work = work.wrapping_add(result.transitions_examined);
                        representation = representation.max(u64::from(result.peak_pareto_states));
                        output.sink_mut().clear();
                        output
                            .publish(
                                &DominancePayload::new(&binding, &result, problem.dominance_mode())
                                    .expect("complete dominance result"),
                            )
                            .expect("bounded dominance output");
                        last = Some(result);
                    }
                    let closed = output
                        .finish(|| started.elapsed().as_nanos())
                        .expect("dominance output flushed");
                    elapsed_ns = closed.stopped;
                    dense_bytes = closed.publication.total_bytes;
                    projection = dense_projection(
                        &closed.sink,
                        &ergodis::scheduler_dominance_dense::DECODERS,
                    );
                    // The certificate is the assignment: one demand index and
                    // one load vector per repaired demand. The independent
                    // replay re-adds the loads, checks every capacity, and
                    // checks that each load vector is an option of its demand.
                    if let Some(result) = last {
                        certificate_bytes = result
                            .assignment
                            .iter()
                            .map(|choice| 4 + 4 * choice.loads.len() as u64)
                            .sum();
                        let replay_started = std::time::Instant::now();
                        let mut totals = vec![0_u64; capacities.len()];
                        for choice in result.assignment.iter() {
                            let options = &families[choice.demand as usize];
                            assert!(
                                options.iter().any(|option| option[..] == choice.loads[..]),
                                "replayed choice is not an option of its demand"
                            );
                            for (total, &load) in totals.iter_mut().zip(choice.loads.iter()) {
                                *total += u64::from(load);
                            }
                        }
                        for (total, &capacity) in totals.iter().zip(capacities.iter()) {
                            assert!(
                                *total <= u64::from(capacity),
                                "replayed loads exceed capacity"
                            );
                        }
                        // The dominance certificate is replayed here too.
                        // The checker re-evaluates every recorded comparison
                        // from the records alone; it never re-solves.
                        let dominance_started = std::time::Instant::now();
                        let verified = result
                            .replay_dominance()
                            .expect("every dominance witness replays");
                        let dominance_replay_ns = dominance_started.elapsed().as_nanos();
                        assert_eq!(
                            verified, result.dominance.pruned_states,
                            "the certificate must account for every pruned state"
                        );
                        certificate_bytes += result.dominance_witness_bytes();
                        dominance = serde_json::json!({
                            "pruned_states": result.dominance.pruned_states,
                            "comparisons": result.dominance.comparisons,
                            "budget_exhausted": result.dominance.budget_exhausted,
                            "witness_capacity_exhausted":
                                result.dominance.witness_capacity_exhausted,
                            "witnesses": result.dominance_witnesses.len(),
                            "witness_bytes": result.dominance_witness_bytes(),
                            "verified": verified,
                            "replay_ns": dominance_replay_ns.to_string(),
                        });
                        replay_ns = replay_started.elapsed().as_nanos();
                    }
                }
                Err(error) => {
                    drop(output);
                    status = "declined";
                    detail = error.to_string();
                }
            }
        }
    }

    let record = record::SolveRecord {
        row,
        side: "ergodis",
        status,
        detail: &detail,
        repetitions,
        elapsed_ns: elapsed_ns.to_string(),
        answer,
        work,
        representation,
        certificate_bytes,
        replay_ns: replay_ns.to_string(),
        peak_rss_kib: peak_rss_kib(),
        dominance: &dominance,
    };
    let record = DenseSolveRecord {
        solve: record,
        clock: if dense_bytes == 0 {
            "dense-output-refused"
        } else {
            "dense-output-v1"
        },
        result_format,
        dense_bytes,
        dense_projection: &projection,
    };
    let record = serde_json::to_value(record).expect("solve record is JSON");
    println!("{record}");
    ExitCode::SUCCESS
}

/// The certified branch-and-bound route.
///
/// Solves a scheduler row by depth-first search under the certified Lagrangian
/// bound and emits the same record shape as `solve`, so the two routes are
/// directly comparable on one row. The certificate here is the dual multiplier
/// vector plus the assignment; the replay is `verify_certificate`, which
/// rebuilds the dual slacks from the multipliers and never re-solves.
fn certify(row: &str, repetitions: u32) -> ExitCode {
    let started = std::time::Instant::now();
    certify_instance(row, instance(row), repetitions, started)
}

fn certify_instance(
    row: &str,
    source: Instance,
    repetitions: u32,
    _started: std::time::Instant,
) -> ExitCode {
    let Instance::Scheduler {
        capacities,
        families,
        ..
    } = source
    else {
        eprintln!("certify only applies to scheduler rows");
        return ExitCode::from(2);
    };

    // Cold, once-per-process: the dual-fit budget is a tuning knob, read here
    // and never inside the search.
    let iterations = std::env::var("ERGODIS_DUAL_FIT_ITERATIONS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DUAL_FIT_ITERATIONS);

    let binding = ergodis::scheduler_dense::root_source_identity(&capacities, &families)
        .expect("bounded root source");
    let started = std::time::Instant::now();
    let mut output = OutputWindow::new(Vec::new()).expect("one native operation");
    let mut workspace = BoundWorkspace::new();
    let mut answer = None;
    for _ in 0..repetitions {
        answer = Some(
            solve_certified_with_workspace(&capacities, &families, iterations, &mut workspace)
                .expect("L2-shaped instances are inside the declared bounds"),
        );
        output.sink_mut().clear();
        output
            .publish(&RootPayload::new(binding, answer.as_ref().unwrap()))
            .expect("bounded root output");
    }
    let answer = answer.expect("at least one repetition");
    let closed = output
        .finish(|| started.elapsed().as_nanos())
        .expect("root output flushed");
    let elapsed_ns = closed.stopped;
    let projection = dense_projection(&closed.sink, ergodis::scheduler_dense::DECODERS);

    let replay_started = std::time::Instant::now();
    let verified = verify_certificate(
        &capacities,
        &families,
        &answer.multipliers,
        &answer.assignment,
    );
    let replay_ns = replay_started.elapsed().as_nanos();
    let record = serde_json::json!({
        "row": row,
        "side": "ergodis",
        "route": "certified-bound",
        "clock": "dense-output-v1",
        "result_format": closed.publication.format_id,
        "dense_bytes": closed.publication.total_bytes,
        "dense_projection": projection,
        "status": if answer.certified { "ok" } else { "uncertified" },
        "detail": match &verified {
            Ok(_) => String::new(),
            Err(error) => error.to_string(),
        },
        "repetitions": repetitions,
        "elapsed_ns": elapsed_ns.to_string(),
        "answer": answer.repaired_count(),
        "work": answer.nodes,
        "representation": answer.multipliers.len(),
        "certificate_bytes": answer.certificate_bytes(),
        "replay_ns": replay_ns.to_string(),
        "peak_rss_kib": peak_rss_kib(),
        "root_bound": answer.root_bound,
        "certified": answer.certified,
        "verified": verified.ok(),
        "multipliers": answer.multipliers,
        "assignment": answer.assignment.iter().map(|choice| serde_json::json!({"demand": choice.demand, "option": choice.option})).collect::<Vec<_>>(),
    });
    println!("{record}");
    ExitCode::SUCCESS
}

/// Initial subgradient budget for the dual fit. The solve doubles it when the
/// root bound fails to close, so this is a starting point rather than a tuned
/// constant: it is small enough to stay well inside the control's solve time
/// and large enough that a well-conditioned instance certifies in one round.
const DUAL_FIT_ITERATIONS: u32 = 500;

fn feasibility(
    row: &str,
    weights: &[i64],
    target: i64,
    repetitions: u32,
    method: SubsetSumMethod,
    _started: std::time::Instant,
) -> ExitCode {
    let binding = SubsetSource::new(weights, target, SubsetQuery::Feasibility)
        .expect("subset source binding");
    feasibility_prepared(
        row,
        weights,
        target,
        repetitions,
        method,
        PreparedSubset {
            binding: &binding,
            started: std::time::Instant::now(),
        },
    )
}

struct PreparedSubset<'a> {
    binding: &'a SubsetSource,
    started: std::time::Instant,
}

fn feasibility_prepared(
    row: &str,
    weights: &[i64],
    target: i64,
    repetitions: u32,
    method: SubsetSumMethod,
    prepared: PreparedSubset<'_>,
) -> ExitCode {
    let PreparedSubset { binding, started } = prepared;
    let mut output = OutputWindow::new(Vec::new()).expect("one native operation");
    let plan = match SubsetSumFeasibilityPlan::compile(
        weights,
        target,
        SubsetSumFeasibilityBounds::default(),
        method,
    ) {
        Ok(plan) => plan,
        Err(error) => {
            output
                .publish(&SubsetPayload::refused(binding, error))
                .expect("bounded subset refusal output");
            let closed = output
                .finish(|| started.elapsed().as_nanos())
                .expect("refusal output flushed");
            let projection = dense_projection(&closed.sink, ergodis::subset_dense::DECODERS);
            println!(
                "{}",
                serde_json::json!({"row":row,"side":"ergodis","status":"declined","detail":error.to_string(),"elapsed_ns":closed.stopped.to_string(),"clock":"dense-output-v1","result_format":closed.publication.format_id,"dense_bytes":closed.publication.total_bytes,"dense_projection":projection,"answer":null,"work":0,"representation":0,"certificate_bytes":0,"replay_ns":"0","peak_rss_kib":peak_rss_kib()})
            );
            return ExitCode::SUCCESS;
        }
    };
    let mut workspace = plan.workspace();
    let mut witness = vec![0; plan.witness_words()];
    let mut feasible = false;
    let mut work = 0_u64;
    for _ in 0..repetitions {
        feasible = plan
            .solve_into(&mut workspace, &mut witness)
            .expect("compiled feasibility plan solves");
        work += workspace.work_items();
        output.sink_mut().clear();
        output
            .publish(&SubsetPayload::feasibility(binding, feasible, &witness))
            .expect("bounded subset output");
    }
    let closed = output
        .finish(|| started.elapsed().as_nanos())
        .expect("subset output flushed");
    let projection = dense_projection(&closed.sink, ergodis::subset_dense::DECODERS);
    let replay_started = std::time::Instant::now();
    if feasible {
        plan.verify_witness(&witness)
            .expect("selected-item certificate replays");
    }
    let replay_ns = replay_started.elapsed().as_nanos();
    println!(
        "{}",
        serde_json::json!({"row":row,"side":"ergodis","status":"ok","detail":format!("{:?}",plan.method()),"repetitions":repetitions,"elapsed_ns":closed.stopped.to_string(),"clock":"dense-output-v1","result_format":closed.publication.format_id,"dense_bytes":closed.publication.total_bytes,"dense_projection":projection,"answer":i64::from(feasible),"work":work,"representation":plan.work_bound(),"certificate_bytes":8*witness.len(),"replay_ns":replay_ns.to_string(),"peak_rss_kib":peak_rss_kib(),"witness_words":witness,"witness_checked":feasible})
    );
    ExitCode::SUCCESS
}

/// Pay for source compilation, bounded proof construction and detached checking
/// after finding the assignment once. Root-only certificate semantics stay intact.
fn partition_instance(
    row: &str,
    source: Instance,
    repetitions: u32,
    _started: std::time::Instant,
) -> ExitCode {
    use ergodis::scheduler_partition::{
        produce_partition, verify_partition, PartitionLimits, PartitionSource, PartitionWorkspace,
    };
    let Instance::Scheduler {
        capacities,
        families,
        ..
    } = source
    else {
        eprintln!("partition requires a scheduling source");
        return ExitCode::from(2);
    };
    let source_prepare = std::time::Instant::now();
    let compiled =
        PartitionSource::new(&capacities, &families).expect("source inside partition envelope");
    let root_binding = ergodis::scheduler_dense::root_source_identity(&capacities, &families)
        .expect("bounded root source");
    let source_prepare_ns = source_prepare.elapsed().as_nanos();
    let started = std::time::Instant::now();
    let mut output = OutputWindow::new(Vec::new()).expect("one native operation");
    let solve_started = std::time::Instant::now();
    let mut solve_workspace = BoundWorkspace::new();
    let mut answer = None;
    for _ in 0..repetitions {
        answer = Some(
            solve_certified_with_workspace(
                &capacities,
                &families,
                DUAL_FIT_ITERATIONS,
                &mut solve_workspace,
            )
            .expect("admitted scheduler source"),
        );
    }
    let answer = answer.expect("at least one repetition");
    let solve_ns = solve_started.elapsed().as_nanos();
    let prepare_start = std::time::Instant::now();
    let limits = PartitionLimits {
        nodes: 4095,
        depth: 4096,
        bytes: 4 * 1024 * 1024,
        fitting_passes: 50,
    };
    let mut producer = PartitionWorkspace::new(limits).expect("bounded producer workspace");
    let prepare_ns = prepare_start.elapsed().as_nanos();
    let produce_start = std::time::Instant::now();
    let outcome = produce_partition(&compiled, &answer.assignment, &mut producer)
        .expect("valid original assignment");
    let produce_ns = produce_start.elapsed().as_nanos();
    output
        .publish(&RootPayload::new(root_binding, &answer))
        .expect("bounded root output");
    let root_bytes = output.sink_mut().len();
    if let Some(proof) = producer.certificate(&compiled, &answer.assignment) {
        output
            .publish(&PartitionPayload::complete(&proof))
            .expect("bounded complete partition output");
    } else {
        output
            .publish(&PartitionPayload::exhausted(
                &compiled,
                &answer.assignment,
                u32::try_from(producer.nodes()).expect("bounded partition node count"),
            ))
            .expect("bounded exhausted partition output");
    }
    let closed = output
        .finish(|| started.elapsed().as_nanos())
        .expect("partition output flushed");
    let root_projection = dense_projection(
        &closed.sink[..root_bytes],
        ergodis::scheduler_dense::DECODERS,
    );
    let projection = dense_projection(
        &closed.sink[root_bytes..],
        ergodis::scheduler_dense::DECODERS,
    );
    let root_check = std::time::Instant::now();
    let root_verified = if answer.certified {
        Some(
            verify_certificate(
                &capacities,
                &families,
                &answer.multipliers,
                &answer.assignment,
            )
            .expect("independent root replay"),
        )
    } else {
        None
    };
    let root_check_ns = root_check.elapsed().as_nanos();
    let mut records = Vec::new();
    let mut check_ns = 0;
    let mut partition_certified = false;
    if let Some(proof) = producer.certificate(&compiled, &answer.assignment) {
        let check_start = std::time::Instant::now();
        let mut checker = PartitionWorkspace::new(limits).expect("bounded checker workspace");
        let checked = verify_partition(&compiled, &proof, &mut checker)
            .expect("independent partition replay");
        assert_eq!(checked, answer.repaired_count());
        check_ns = check_start.elapsed().as_nanos();
        partition_certified = true;
        for (node, prices) in proof.nodes.iter().zip(proof.prices) {
            records.push(serde_json::json!({"parent":node.parent,"side":node.side,"kind":node.kind,"demand":node.demand,"option":node.option,"prices":prices}));
        }
    }
    let mut record = serde_json::json!({
        "row":row,"side":"ergodis","route":"partition-bound",
        "clock":"dense-output-v1","result_format":closed.publication.format_id,"result_formats":[ergodis::scheduler_dense::ROOT_FORMAT,ergodis::scheduler_dense::PARTITION_FORMAT],"dense_bytes":closed.sink.len(),"artifact_bytes":[root_bytes,closed.publication.total_bytes],"dense_projection":projection,"root_dense_projection":root_projection,"root_verified":root_verified,"root_check_ns":root_check_ns.to_string(),"source_preparation_ns":source_prepare_ns.to_string(),
        "status":if partition_certified { "ok" } else { "uncertified" },
        "repetitions":repetitions,"elapsed_ns":"0","solve_ns":solve_ns.to_string(),
        "answer":answer.repaired_count(),"work":answer.nodes,"root_bound":answer.root_bound,
        "certified":answer.certified,"partition_certified":partition_certified,
        "partition_outcome":format!("{outcome:?}"),"partition_nodes":producer.nodes(),
        "partition_prepare_ns":prepare_ns.to_string(),"partition_produce_ns":produce_ns.to_string(),
        "replay_ns":check_ns.to_string(),"peak_rss_kib":peak_rss_kib(),
        "certificate_bytes":32 + producer.nodes() * 96 + answer.assignment.len() * 8,
        "source":compiled.fingerprint(),"records":records,
        "multipliers":answer.multipliers,
        "assignment":answer.assignment.iter().map(|choice| serde_json::json!({"demand":choice.demand,"option":choice.option})).collect::<Vec<_>>(),
    });
    record["elapsed_ns"] = closed.stopped.to_string().into();
    println!("{record}");
    ExitCode::SUCCESS
}

fn solve_file(arguments: &[String]) -> ExitCode {
    let file = arguments.get(1).expect("solve-file needs an instance file");
    let bytes = std::fs::read(file).expect("instance file is readable");
    let value: serde_json::Value = serde_json::from_slice(&bytes).expect("instance is JSON");
    let row = value["row"].as_str().unwrap_or("instance").to_owned();
    let source: Instance = serde_json::from_value(value).expect("instance has a known shape");
    let repetitions = arguments
        .get(2)
        .map(|s| s.parse().expect("repetitions must be an integer"))
        .unwrap_or(1);
    assert!(repetitions > 0, "at least one repetition is required");
    let started = std::time::Instant::now();
    match arguments.get(3).map(String::as_str).unwrap_or("auto") {
        "certify" => certify_instance(&row, source, repetitions, started),
        "partition" => partition_instance(&row, source, repetitions, started),
        "bitmap" => solve_instance(
            &row,
            source,
            repetitions,
            Some(SubsetSumMethod::Bitmap),
            started,
        ),
        "halves" => solve_instance(
            &row,
            source,
            repetitions,
            Some(SubsetSumMethod::MeetInTheMiddle),
            started,
        ),
        "feasibility" => solve_instance(
            &row,
            source,
            repetitions,
            Some(SubsetSumMethod::Automatic),
            started,
        ),
        "auto" => solve_instance(&row, source, repetitions, None, started),
        _ => panic!("unknown solve method"),
    }
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.first().map(String::as_str) {
        Some("solve-file") => solve_file(&arguments),
        Some("solve-file-warm") => {
            // Each call pays complete preparation, solving, extraction and
            // replay. File loading remains outside each operation clock.
            let first = solve_file(&arguments);
            if first == ExitCode::SUCCESS {
                solve_file(&arguments)
            } else {
                first
            }
        }
        Some("emit") => {
            let row = arguments.get(1).expect("emit needs a row");
            emit(row);
            ExitCode::SUCCESS
        }
        Some("count") => {
            let row = arguments.get(1).expect("count needs a row");
            assert!(matches!(
                row.as_str(),
                "C1" | "C2" | "C3" | "C4" | "C5" | "C6" | "C7" | "C8"
            ));
            count_ladder(row)
        }
        Some("solve") => {
            let row = arguments.get(1).expect("solve needs a row");
            let repetitions = arguments
                .get(2)
                .map(|value| value.parse().expect("repetitions must be an integer"))
                .unwrap_or(1);
            solve(row, repetitions)
        }
        Some("certify") => {
            let row = arguments.get(1).expect("certify needs a row");
            let repetitions = arguments
                .get(2)
                .map(|value| value.parse().expect("repetitions must be an integer"))
                .unwrap_or(1);
            certify(row, repetitions)
        }
        _ => {
            eprintln!("usage: negative_control_tier (emit|solve|certify) <row> [repetitions]");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migrated_routes_emit_complete_dense_results_before_presentation() {
        let subset = || Instance::SubsetSum {
            weights: vec![1, 2, 5],
            target: 3,
        };
        assert_eq!(
            solve_instance("subset", subset(), 2, None, std::time::Instant::now()),
            ExitCode::SUCCESS
        );
        assert_eq!(
            solve_instance(
                "subset",
                subset(),
                2,
                Some(SubsetSumMethod::Bitmap),
                std::time::Instant::now()
            ),
            ExitCode::SUCCESS
        );
        let schedule = || Instance::Scheduler {
            capacities: vec![1, 1],
            families: vec![vec![vec![1, 0], vec![0, 1]]; 3],
            grading: None,
        };
        assert_eq!(
            solve_instance("schedule", schedule(), 2, None, std::time::Instant::now()),
            ExitCode::SUCCESS
        );
        assert_eq!(
            certify_instance("root", schedule(), 2, std::time::Instant::now()),
            ExitCode::SUCCESS
        );
        assert_eq!(
            partition_instance("partition", schedule(), 2, std::time::Instant::now()),
            ExitCode::SUCCESS
        );
        assert_eq!(
            feasibility(
                "refused",
                &[],
                0,
                1,
                SubsetSumMethod::Automatic,
                std::time::Instant::now()
            ),
            ExitCode::SUCCESS
        );
    }
}
