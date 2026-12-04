//! One side of the budget-grid comparison of the precedence schedule surface.
//!
//! Reads a JSON array of instances, each with `name`, `maxima`,
//! `predecessors` (task indices per task) and `loads` (one row per task), and
//! answers the shortest unit-slot schedule of the named instance under every
//! capacity vector from all ones to the maxima, first dimension fastest.
//!
//! Usage: `precedence_grid_bench <instances.json> <name> <arm> [state-capacity]`
//!
//! - `surface`: one `PrecedenceSurface` preparation and build answers every
//!   cell; a search stopped at the state capacity keeps each cell's incumbent
//!   and lower bound. Above 63 tasks, `PrecedenceBounds` gives the incumbent
//!   and lower bound of every cell.
//! - `repair-dag`: one `schedule_repair_dag` solve per cell, each limited to
//!   `state-capacity` examined states.
//!
//! Emits one JSON object on stdout: per cell the capacity, the lower bound and
//! schedule length (equal when proved shortest; `null` when the arm gave no
//! answer), extracted starts and work. After source loading the clock pays
//! preparation, solving and extraction; JSON output and replay are separate.

use std::time::Instant;

use ergodis::applications::{schedule_repair_dag, ApplicationError, RepairTask};
use ergodis::precedence_surface::{
    PrecedenceBounds, PrecedenceSurface, PrecedenceSurfaceError, MAX_PRECEDENCE_TASKS,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
struct Instance {
    name: String,
    maxima: Vec<u16>,
    predecessors: Vec<Vec<u32>>,
    loads: Vec<Vec<u16>>,
}

/// Every capacity vector of the grid, first dimension fastest.
fn grid(maxima: &[u16]) -> Vec<Vec<u16>> {
    let mut cells = vec![vec![]];
    for &maximum in maxima {
        cells = (1..=maximum)
            .flat_map(|value| {
                cells.iter().map(move |cell: &Vec<u16>| {
                    let mut next = cell.clone();
                    next.push(value);
                    next
                })
            })
            .collect();
    }
    cells.sort_by(|a, b| a.iter().rev().cmp(b.iter().rev()));
    cells
}

fn masks(predecessors: &[Vec<u32>]) -> Vec<u64> {
    predecessors
        .iter()
        .map(|list| list.iter().fold(0u64, |mask, &task| mask | 1u64 << task))
        .collect()
}

fn surface(instance: &Instance, cells: &[Vec<u16>], state_capacity: u32) -> Value {
    let loads: Vec<u16> = instance.loads.concat();
    let tasks = instance.predecessors.len();
    if tasks > MAX_PRECEDENCE_TASKS {
        let bounds = PrecedenceBounds::new(&instance.predecessors, &loads, &instance.maxima)
            .expect("a valid instance");
        let mut slots = vec![0u16; tasks];
        let mut schedules = Vec::with_capacity(cells.len());
        let answers: Vec<Value> = cells
            .iter()
            .map(|capacity| {
                let plan = bounds.plan(capacity, &mut slots).unwrap();
                schedules.push(plan.map(|_| slots.clone()));
                json!(plan.map(|p| [p.lower, p.slots]))
            })
            .collect();
        return json!({ "mode": "bounds", "answers": answers, "schedules": schedules,
            "priority_evaluations": bounds.priority_evaluations(),
            "beam_attempts": bounds.beam_attempts() });
    }
    let predecessors = masks(&instance.predecessors);
    let mut surface =
        PrecedenceSurface::new(&predecessors, &loads, &instance.maxima, state_capacity)
            .expect("a valid instance");
    let stopped = match surface.build() {
        Ok(()) => false,
        Err(PrecedenceSurfaceError::WorkspaceLimit) => true,
        Err(error) => panic!("build failed: {error:?}"),
    };
    let mut batches = vec![0u64; tasks];
    let mut schedules = Vec::with_capacity(cells.len());
    let answers: Vec<Value> = cells
        .iter()
        .map(|capacity| {
            let plan = surface.plan(capacity, &mut batches).unwrap();
            schedules.push(plan.map(|plan| {
                let mut starts = vec![0u16; tasks];
                for (slot, &batch) in batches.iter().take(usize::from(plan.slots)).enumerate() {
                    let mut remaining = batch;
                    while remaining != 0 {
                        let task = remaining.trailing_zeros() as usize;
                        starts[task] = slot as u16;
                        remaining &= remaining - 1;
                    }
                }
                starts
            }));
            json!(plan.map(|p| [p.lower, p.slots]))
        })
        .collect();
    let counters = surface.counters();
    json!({
        "mode": if stopped { "stopped" } else { "searched" },
        "answers": answers,
        "schedules": schedules,
        "states": counters.states,
        "batches": counters.batches,
        "relaxations": counters.relaxations,
        "pruned": counters.pruned,
        "open_cells": counters.open_cells,
        "workspace_bytes": surface.workspace_bytes(),
        "beam_attempts": surface.beam_attempts(),
    })
}

fn repair_dag(instance: &Instance, cells: &[Vec<u16>], state_capacity: u32) -> Value {
    if instance.predecessors.len() > 63 {
        return json!({ "mode": "too-large", "answers": vec![Value::Null; cells.len()] });
    }
    let tasks: Vec<RepairTask> = masks(&instance.predecessors)
        .into_iter()
        .zip(&instance.loads)
        .map(|(predecessors, loads)| RepairTask {
            predecessors,
            loads: loads.clone().into_boxed_slice(),
        })
        .collect();
    let mut schedules = Vec::with_capacity(cells.len());
    let mut states = Vec::with_capacity(cells.len());
    let mut cell_ns = Vec::with_capacity(cells.len());
    let answers: Vec<Value> = cells
        .iter()
        .map(|capacity| {
            let started = Instant::now();
            let answer = schedule_repair_dag(capacity, &tasks, u64::from(state_capacity));
            cell_ns.push(started.elapsed().as_nanos() as u64);
            match answer {
                Ok(answer) => {
                    let mut starts = vec![0u16; tasks.len()];
                    for (slot, batch) in answer.task_batches.iter().enumerate() {
                        for &task in batch {
                            starts[usize::from(task)] = slot as u16;
                        }
                    }
                    schedules.push(Some(starts));
                    states.push(json!(answer.states_examined));
                    json!([answer.slots, answer.slots])
                }
                Err(ApplicationError::Budget { .. }) => {
                    schedules.push(None);
                    states.push(json!("budget"));
                    Value::Null
                }
                Err(error) => panic!("solve failed: {error:?}"),
            }
        })
        .collect();
    json!({
        "mode": "per-cell",
        "answers": answers,
        "schedules": schedules,
        "states": states,
        "cell_ns": cell_ns,
    })
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [path, name, arm, ..] = arguments.as_slice() else {
        panic!("usage: precedence_grid_bench <instances.json> <name> <arm> [state-capacity]");
    };
    let state_capacity: u32 = arguments
        .get(3)
        .map_or(1 << 22, |value| value.parse().unwrap());
    let instances: Vec<Instance> =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let instance = instances
        .into_iter()
        .find(|instance| &instance.name == name)
        .expect("an instance of that name");
    let started = Instant::now();
    let cells = grid(&instance.maxima);
    let mut report = match arm.as_str() {
        "surface" => surface(&instance, &cells, state_capacity),
        "repair-dag" => repair_dag(&instance, &cells, state_capacity),
        _ => panic!("unknown arm {arm}"),
    };
    let elapsed_ns = started.elapsed().as_nanos() as u64;
    report["elapsed_ns"] = json!(elapsed_ns);
    report["name"] = json!(instance.name);
    report["arm"] = json!(arm);
    report["tasks"] = json!(instance.predecessors.len());
    report["cells"] = json!(cells);
    report["state_capacity"] = json!(state_capacity);
    println!("{report}");
}
