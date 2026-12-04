//! Deterministic scalar VM workload. Arguments: fast|general [repetitions] [rows] [seed].
#[path = "../../../examples/driver_support/rng.rs"]
mod rng;
#[path = "../../../examples/driver_support/rss.rs"]
mod rss;
use ergodis_plan::control::{CompiledPlan, PlanOp, PlanOutput, PlanRole, PlanSpec, PLAN_SCHEMA};
use std::{hint::black_box, time::Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let variant = args.first().map(String::as_str).unwrap_or("fast");
    let repetitions: u32 = args.get(1).map(|v| v.parse().unwrap()).unwrap_or(256);
    let row_count: usize = args.get(2).map(|v| v.parse().unwrap()).unwrap_or(65_536);
    let seed = args.get(3).map(|v| v.parse().unwrap()).unwrap_or(7);
    let fields = vec!["surplus".to_owned(), "drop".to_owned(), "debt".to_owned()];
    let mut spec = PlanSpec {
        schema: PLAN_SCHEMA.to_owned(),
        name: "bench-predicate".to_owned(),
        role: PlanRole::Diagnostic,
        output: PlanOutput::Predicate,
        scope: None,
        program: vec![
            PlanOp::Field {
                name: "surplus".to_owned(),
            },
            PlanOp::Const { value: 0 },
            PlanOp::Gt,
            PlanOp::Field {
                name: "drop".to_owned(),
            },
            PlanOp::Const { value: 0 },
            PlanOp::Gt,
            PlanOp::And,
            PlanOp::Field {
                name: "debt".to_owned(),
            },
            PlanOp::Const { value: 0 },
            PlanOp::Lt,
            PlanOp::Or,
        ],
    };

    match variant {
        "fast" => {}
        "general" => {
            spec.program = vec![
                PlanOp::Field {
                    name: "surplus".into(),
                },
                PlanOp::Const { value: 17 },
                PlanOp::Gcd,
                PlanOp::Field {
                    name: "drop".into(),
                },
                PlanOp::Const { value: 13 },
                PlanOp::Mod,
                PlanOp::Mul,
                PlanOp::Field {
                    name: "debt".into(),
                },
                PlanOp::Add,
                PlanOp::Const { value: 0 },
                PlanOp::Gt,
            ]
        }
        _ => panic!("unknown VM variant"),
    }
    let plan = CompiledPlan::compile(&spec, &fields).unwrap();
    let mut state = seed;
    let rows = (0..row_count)
        .map(|_| std::array::from_fn(|_| i64::from(rng::next_u32(&mut state) % 257) - 128))
        .collect::<Vec<[i64; 3]>>();
    let mut checksum = 0_u64;
    let mut work = 0_u64;
    let started = Instant::now();
    for _ in 0..repetitions {
        for row in &rows {
            let value = plan.evaluate_row(row).unwrap();
            work += 1;
            checksum = checksum.wrapping_add(value as u64);
            black_box(value);
        }
    }
    let elapsed_ns = started.elapsed().as_nanos();
    println!("{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":0,\"peak_rss_kib\":{},\"checksum\":{checksum}}}", rss::peak_rss_kib());
}
