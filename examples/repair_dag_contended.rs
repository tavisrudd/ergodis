//! Diagnostic: a repair DAG whose ready sets do not fit.
//!
//! The published repair-DAG benchmark row uses unit capacities and one distinct
//! resource per task, so every ready set fits whole,
//! `applications::schedule_repair_dag` takes its whole-ready fast path at every
//! layer, and the instance visits four BFS states per solve. That row therefore
//! never enters the `batch = (batch - 1) & ready` subset descent where the
//! kernel's cost lives.
//!
//! This fixture keeps the layered precedence structure and contends two shared
//! resource dimensions of capacity `c`: task `j` of every layer loads one unit
//! of dimension `j mod 2`. When `c` is below the per-dimension ready count no
//! initial ready set fits whole. Residual ready sets can fit and take the
//! whole-ready fast path.
//!
//! Usage: `repair_dag_contended <width> <layers> <capacity> [repetitions]`
//! Emits one JSON object on stdout, in the shape `bench_kernels` uses.
//! `--witness` emits the complete input and original-task schedule without a clock.
//! `--published` uses the distinct-resource whole-ready source instead.
//! `--surface` constructs every capacity cell, then extracts the requested schedule.

use std::hint::black_box;
use std::time::Instant;

use ergodis::applications::{schedule_repair_dag, RepairDagAnswer, RepairTask};
use ergodis::precedence_surface::PrecedenceSurface;

fn repair_fixture(width: usize, layers: usize, published: bool) -> Vec<RepairTask> {
    assert!(width * layers <= 63, "the BFS state is a u64 task mask");
    let mut tasks = Vec::with_capacity(width * layers);
    for layer in 0..layers {
        let predecessors = if layer == 0 {
            0
        } else {
            ((1u64 << width) - 1) << ((layer - 1) * width)
        };
        for task in 0..width {
            let mut loads = vec![0u16; if published { width } else { 2 }];
            loads[if published {
                (task + layer) % width
            } else {
                task % 2
            }] = 1;
            tasks.push(RepairTask {
                predecessors,
                loads: loads.into_boxed_slice(),
            });
        }
    }
    tasks
}

/// Closed-form optimum for this fixture: each layer must be finished before the
/// next starts, and within a layer the two dimensions are independent, so the
/// layer needs `max(ceil(n0/c), ceil(n1/c))` unit slots.
fn expected_slots(width: usize, layers: usize, capacity: usize) -> usize {
    let on_zero = width.div_ceil(2);
    let on_one = width / 2;
    layers * on_zero.div_ceil(capacity).max(on_one.div_ceil(capacity))
}

#[derive(serde::Serialize)]
struct SurfaceReport {
    lower: u16,
    cells: usize,
    states: u64,
    expanded: u64,
    batches: u64,
    relaxations: u64,
    open_cells: u64,
    workspace_bytes: usize,
    beam_attempts: u64,
    exhausted: bool,
    built: bool,
    state_capacity: u32,
}

/// Pay preparation and construction of the entire grid on every call.
fn surface_answer(capacities: &[u16], tasks: &[RepairTask]) -> (RepairDagAnswer, SurfaceReport) {
    let predecessors: Vec<_> = tasks.iter().map(|task| task.predecessors).collect();
    let loads: Vec<_> = tasks
        .iter()
        .flat_map(|task| task.loads.iter().copied())
        .collect();
    let mut surface = PrecedenceSurface::new(&predecessors, &loads, capacities, 1 << 16).unwrap();
    surface.build().unwrap();
    let mut batches = vec![0; tasks.len()];
    let plan = surface.plan(capacities, &mut batches).unwrap().unwrap();
    assert_eq!(plan.lower, plan.slots, "the surface must prove the optimum");
    let task_batches = batches[..usize::from(plan.slots)]
        .iter()
        .map(|&batch| {
            (0..tasks.len())
                .filter(|&task| batch & (1u64 << task) != 0)
                .map(|task| task as u8)
                .collect::<Vec<_>>()
                .into_boxed_slice()
        })
        .collect::<Vec<_>>()
        .into_boxed_slice();
    let counters = surface.counters();
    let answer = RepairDagAnswer {
        slots: plan.slots,
        task_batches,
        states_examined: counters.states,
    };
    let report = SurfaceReport {
        lower: plan.lower,
        cells: surface.cells(),
        states: counters.states,
        expanded: counters.expanded,
        batches: counters.batches,
        relaxations: counters.relaxations,
        open_cells: counters.open_cells,
        workspace_bytes: surface.workspace_bytes(),
        beam_attempts: surface.beam_attempts(),
        exhausted: surface.is_exhausted(),
        built: surface.is_built(),
        state_capacity: 1 << 16,
    };
    (answer, report)
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let width: usize = arguments[0].parse().unwrap();
    let layers: usize = arguments[1].parse().unwrap();
    let capacity: usize = arguments[2].parse().unwrap();
    let repetitions: usize = arguments.get(3).map_or(1, |value| value.parse().unwrap());

    let published = arguments.iter().any(|argument| argument == "--published");
    let use_surface = arguments.iter().any(|argument| argument == "--surface");
    assert!(
        !use_surface || !published,
        "surface mode requires at most four dimensions"
    );
    let tasks = repair_fixture(width, layers, published);
    let capacities = if published {
        vec![1; width]
    } else {
        vec![capacity as u16; 2]
    };
    if arguments.iter().any(|argument| argument == "--witness") {
        let (answer, surface) = if use_surface {
            let (answer, report) = surface_answer(&capacities, &tasks);
            (answer, Some(report))
        } else {
            (
                schedule_repair_dag(&capacities, &tasks, 1 << 32).unwrap(),
                None,
            )
        };
        let source: Vec<_> = tasks
            .iter()
            .map(|task| {
                serde_json::json!({
                    "predecessors": task.predecessors, "loads": task.loads,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({"capacities": capacities, "tasks": source,
            "slots": answer.slots, "task_batches": answer.task_batches,
            "states_examined": answer.states_examined, "surface": surface})
        );
        return;
    }

    let mut work = 0u64;
    let mut checksum = 0u64;
    let start = Instant::now();
    if use_surface {
        for _ in 0..repetitions {
            let (answer, report) = surface_answer(black_box(&capacities), black_box(&tasks));
            work += answer.states_examined;
            checksum += u64::from(answer.slots);
            black_box((answer, report));
        }
    } else {
        for _ in 0..repetitions {
            let answer = schedule_repair_dag(
                black_box(&capacities),
                black_box(&tasks),
                black_box(1u64 << 32),
            )
            .unwrap();
            work += answer.states_examined;
            checksum += u64::from(answer.slots);
            black_box(answer);
        }
    }
    let elapsed_ns = start.elapsed().as_nanos();

    assert_eq!(
        checksum as usize,
        repetitions
            * if published {
                layers
            } else {
                expected_slots(width, layers, capacity)
            },
        "makespan disagrees with the closed form"
    );

    println!(
        "{{\"variant\":\"application:rdag-contended:rust:{width}:{layers}:{capacity}\",\
         \"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\
         \"peak_states\":0,\"peak_rss_kib\":0,\"checksum\":{checksum}}}"
    );
}
