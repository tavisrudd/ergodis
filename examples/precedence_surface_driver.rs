//! Native driver for the precedence schedule surface.
//!
//! Reads a JSON array of cases, each with `name`, `maxima`, `predecessors`
//! (task indices per task) and `loads` (one row per task), prepares the
//! surface for the named case once, then rebuilds it `repetitions` times.
//! Construction is timed once; each build is timed separately.
//!
//! Usage: `precedence_surface_driver <cases.json> <name> [repetitions] [state-capacity]`
//!
//! Emits one JSON object on stdout with the search counters, the slot count
//! of every cell (first dimension fastest; empty when the search was
//! refused), the lower bound and schedule length of every cell (`bounds`,
//! also past the state capacity), the median build time and the
//! construction time.

use std::hint::black_box;
use std::time::Instant;

use ergodis::precedence_surface::PrecedenceSurface;
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    name: String,
    maxima: Vec<u16>,
    predecessors: Vec<Vec<u16>>,
    loads: Vec<Vec<u16>>,
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let path = &arguments[0];
    let name = &arguments[1];
    let repetitions: usize = arguments.get(2).map_or(1, |value| value.parse().unwrap());
    let state_capacity: u32 = arguments
        .get(3)
        .map_or(1 << 22, |value| value.parse().unwrap());
    let cases: Vec<Case> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let case = cases
        .into_iter()
        .find(|case| &case.name == name)
        .expect("a case of that name");
    let predecessors: Vec<u64> = case
        .predecessors
        .iter()
        .map(|list| list.iter().fold(0u64, |mask, &task| mask | 1u64 << task))
        .collect();
    let loads: Vec<u16> = case.loads.concat();

    let started = Instant::now();
    let mut surface =
        PrecedenceSurface::new(&predecessors, &loads, &case.maxima, state_capacity).unwrap();
    let construct_ns = started.elapsed().as_nanos();
    let mut build_ns = Vec::with_capacity(repetitions);
    let mut refused = false;
    for _ in 0..repetitions.max(1) {
        surface.reset_build();
        let started = Instant::now();
        refused = black_box(surface.build()).is_err();
        build_ns.push(started.elapsed().as_nanos());
    }
    build_ns.sort_unstable();
    let counters = surface.counters();

    let mut cells = vec![vec![]];
    for &maximum in &case.maxima {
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
    let mut batches = vec![0u64; predecessors.len()];
    let plans: Vec<Option<_>> = cells
        .iter()
        .map(|capacity| surface.plan(capacity, &mut batches).unwrap())
        .collect();
    let slots: Vec<Option<u16>> = if refused {
        Vec::new()
    } else {
        plans.iter().map(|plan| plan.map(|p| p.slots)).collect()
    };
    let bounds: Vec<Option<[u16; 2]>> = plans
        .iter()
        .map(|plan| plan.map(|p| [p.lower, p.slots]))
        .collect();
    let report = serde_json::json!({
        "name": case.name,
        "tasks": predecessors.len(),
        "refused": refused,
        "states": counters.states,
        "expanded": counters.expanded,
        "batches": counters.batches,
        "relaxations": counters.relaxations,
        "pruned": counters.pruned,
        "open_cells": counters.open_cells,
        "workspace_bytes": surface.workspace_bytes(),
        "slots": slots,
        "bounds": bounds,
        "repetitions": build_ns.len(),
        "build_ns_median": build_ns[build_ns.len() / 2],
        "construct_ns": construct_ns,
    });
    println!("{report}");
}
