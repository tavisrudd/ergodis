//! Reproducible evaluator/checker timing driver for the relational weighted kernel.
//!
//! Run with `cargo run -p ergodis-rules --example weighted_bench --release -- ITERATIONS eval|checked`.
//! Separate runs at N and 2N iterations support two-point differencing under `perf stat`.

use ergodis_contract::weighted::{
    self, Addend, PreparedWeightedAtom, PreparedWeightedFacts, PreparedWeightedRule,
    PreparedWeightedSource, RelationKind, TypedValue, WeightedEnvelope, WeightedRelation,
};
use ergodis_rules::WeightedPlan;
use std::error::Error;
use std::hint::black_box;
use std::time::Instant;

const VERTICES: u32 = 64;
const DOMAIN: u32 = 128;
const ROW_CAPACITY: u32 = 128;
const WORK_LIMIT: u64 = 1_000_000;
const DENSE_VERTICES: u32 = 16;
const DENSE_ROW_CAPACITY: u32 = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FixtureKind {
    SparsePath,
    DenseZero,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Eval,
    Checked,
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 && args.len() != 4 {
        return Err(
            "usage: weighted_bench ITERATIONS eval|checked [sparse-path|dense-zero]".into(),
        );
    }
    let iterations: u64 = args[1].parse()?;
    if iterations == 0 {
        return Err("ITERATIONS must be positive".into());
    }
    let mode = match args[2].as_str() {
        "eval" => Mode::Eval,
        "checked" => Mode::Checked,
        _ => return Err("mode must be eval or checked".into()),
    };
    let fixture_kind = match args.get(3).map(String::as_str).unwrap_or("sparse-path") {
        "sparse-path" => FixtureKind::SparsePath,
        "dense-zero" => FixtureKind::DenseZero,
        _ => return Err("fixture must be sparse-path or dense-zero".into()),
    };

    let (prepared, vertices, edges, row_capacity) = fixture(fixture_kind);
    let source_bytes = weighted::encode_weighted_prepared(&prepared)
        .map_err(|error| format!("prepared-source encoding failed: {error}"))?;
    let admitted = weighted::admit_weighted_prepared(&prepared)
        .map_err(|error| format!("prepared-source admission failed: {error}"))?;
    let source_for_encoding = admitted.clone();
    let source_id = weighted::weighted_identity(&source_bytes);
    let plan = WeightedPlan::new(admitted, row_capacity, WORK_LIMIT)
        .map_err(|error| format!("weighted plan construction failed: {error}"))?;
    let mut workspace = plan
        .workspace()
        .map_err(|error| format!("weighted workspace construction failed: {error}"))?;

    let mut checksum = 0u64;
    let mut row_count = 0usize;
    let mut result_byte_len = 0usize;
    let mut eval_ns = 0u128;
    let mut check_ns = 0u128;
    match mode {
        Mode::Eval => {
            for _ in 0..iterations {
                let start = Instant::now();
                let result = plan
                    .evaluate(black_box(&mut workspace))
                    .map_err(|error| format!("weighted evaluation failed: {error}"))?;
                eval_ns += start.elapsed().as_nanos();
                black_box(&result);
                row_count = result.costs.len();
                checksum = checksum.rotate_left(7)
                    ^ row_count as u64
                    ^ u64::from(result.costs.last().copied().unwrap_or(0))
                    ^ u64::from(result.tuples.last().copied().unwrap_or(0));
                result_byte_len = result_bytes_len(&result);
            }
        }
        Mode::Checked => {
            for _ in 0..iterations {
                let start = Instant::now();
                let result = plan
                    .evaluate(black_box(&mut workspace))
                    .map_err(|error| format!("weighted evaluation failed: {error}"))?;
                eval_ns += start.elapsed().as_nanos();
                black_box(&result);
                row_count = result.costs.len();
                checksum = checksum.rotate_left(7)
                    ^ row_count as u64
                    ^ u64::from(result.costs.last().copied().unwrap_or(0))
                    ^ u64::from(result.tuples.last().copied().unwrap_or(0));
                let start = Instant::now();
                let result_bytes =
                    weighted::encode_weighted_result_for_source(&result, &source_for_encoding)
                        .map_err(|error| format!("result encoding failed: {error}"))?;
                let envelope = WeightedEnvelope {
                    source_id,
                    result_id: weighted::weighted_result_identity(&result_bytes),
                };
                let envelope_bytes = weighted::encode_weighted_envelope(envelope);
                let record =
                    ergodis_verify::weighted::verify(&source_bytes, &result_bytes, &envelope_bytes)
                        .map_err(|error| format!("weighted verification failed: {error}"))?;
                checksum =
                    checksum.rotate_left(3) ^ u64::from_le_bytes(record.result_id[..8].try_into()?);
                result_byte_len = result_bytes.len();
                check_ns += start.elapsed().as_nanos();
            }
        }
    }

    let fixture_name = match fixture_kind {
        FixtureKind::SparsePath => "weighted_sparse_path",
        FixtureKind::DenseZero => "weighted_dense_zero",
    };
    println!("fixture={fixture_name} vertices={vertices} edges={edges} weighted_facts=1 rules=1 body_atoms=2");
    println!("mode={} iterations={iterations} row_capacity_per_relation={row_capacity} work_limit={WORK_LIMIT}", if mode == Mode::Eval { "eval" } else { "checked" });
    println!(
        "rows={row_count} checksum={checksum} eval_ns={eval_ns} check_ns={check_ns} result_bytes={result_byte_len}"
    );
    Ok(())
}

fn fixture(kind: FixtureKind) -> (PreparedWeightedSource<'static>, u32, u32, u32) {
    let (vertices, domain, row_capacity) = match kind {
        FixtureKind::SparsePath => (VERTICES, DOMAIN, ROW_CAPACITY),
        FixtureKind::DenseZero => (DENSE_VERTICES, DENSE_VERTICES, DENSE_ROW_CAPACITY),
    };
    let values: &'static [TypedValue] = Box::leak(
        (0..domain)
            .map(|value| TypedValue::Integer(i64::from(value)))
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    );
    let edges = match kind {
        FixtureKind::SparsePath => {
            let mut tuples = Vec::with_capacity((vertices as usize) * 3);
            // This direct route is admitted first, so the path later lowers the same key.
            tuples.extend_from_slice(&[0, vertices - 1, 100]);
            for vertex in 0..vertices - 1 {
                tuples.extend_from_slice(&[vertex, vertex + 1, 1]);
            }
            tuples
        }
        FixtureKind::DenseZero => {
            let mut tuples = Vec::with_capacity((vertices as usize) * (vertices as usize - 1) * 3);
            for from in 0..vertices {
                for to in 0..vertices {
                    if from != to {
                        tuples.extend_from_slice(&[from, to, 0]);
                    }
                }
            }
            tuples
        }
    };
    let edge_count = (edges.len() / 3) as u32;
    let edge_tuples: &'static [u32] = Box::leak(edges.into_boxed_slice());
    let dist_tuples: &'static [u32] = &[0];
    let dist_costs: &'static [u32] = &[0];
    let relations: &'static [WeightedRelation<'static>] = Box::leak(
        vec![
            WeightedRelation {
                name: "dist",
                key_arity: 1,
                kind: RelationKind::Weighted,
                input: false,
            },
            WeightedRelation {
                name: "edge",
                key_arity: 3,
                kind: RelationKind::Structural,
                input: true,
            },
        ]
        .into_boxed_slice(),
    );
    let head_slots: &'static [ergodis_contract::datalog::Slot] =
        Box::leak(Box::new([ergodis_contract::datalog::Slot::Variable(1)]));
    let from_slots: &'static [ergodis_contract::datalog::Slot] =
        Box::leak(Box::new([ergodis_contract::datalog::Slot::Variable(0)]));
    let edge_slots: &'static [ergodis_contract::datalog::Slot] = Box::leak(Box::new([
        ergodis_contract::datalog::Slot::Variable(0),
        ergodis_contract::datalog::Slot::Variable(1),
        ergodis_contract::datalog::Slot::Variable(2),
    ]));
    let head = PreparedWeightedAtom {
        relation: 0,
        slots: head_slots,
    };
    let body_atoms: &'static [PreparedWeightedAtom<'static>] = Box::leak(
        vec![
            PreparedWeightedAtom {
                relation: 0,
                slots: from_slots,
            },
            PreparedWeightedAtom {
                relation: 1,
                slots: edge_slots,
            },
        ]
        .into_boxed_slice(),
    );
    let addends: &'static [Addend] = Box::leak(Box::new([Addend::BodyField {
        body_atom: 1,
        column: 2,
    }]));
    let rules: &'static [PreparedWeightedRule<'static>] = Box::leak(
        vec![PreparedWeightedRule {
            head,
            body: body_atoms,
            variables: 3,
            addends,
        }]
        .into_boxed_slice(),
    );
    let facts: &'static [PreparedWeightedFacts<'static>] = Box::leak(
        vec![
            PreparedWeightedFacts {
                tuples: dist_tuples,
                costs: Some(dist_costs),
            },
            PreparedWeightedFacts {
                tuples: edge_tuples,
                costs: None,
            },
        ]
        .into_boxed_slice(),
    );
    (
        PreparedWeightedSource {
            domain,
            values,
            relations,
            rules,
            facts,
        },
        vertices,
        edge_count,
        row_capacity,
    )
}

fn result_bytes_len(result: &weighted::WeightedResult) -> usize {
    4 + 4 * result.relation_counts.len() + 4 * (result.tuples.len() + result.costs.len())
}
