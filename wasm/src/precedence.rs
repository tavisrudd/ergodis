//! Cold JSON boundary for the precedence schedule surface. Up to
//! `MAX_PRECEDENCE_TASKS` tasks the kernel searches for every cell's
//! shortest schedule; above that, up to `MAX_BOUNDED_TASKS`, it answers each
//! cell with its incumbent schedule and lower bound without a search.
use ergodis::precedence_surface::{
    PrecedenceBounds, PrecedencePlan, PrecedenceSurface, MAX_BOUNDED_TASKS, MAX_PRECEDENCE_TASKS,
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    /// Predecessor task indices of each task.
    predecessors: Vec<Vec<u16>>,
    /// Resource loads of each task, one entry per dimension.
    loads: Vec<Vec<u16>>,
    maxima: Vec<u16>,
    state_capacity: u32,
}

#[derive(Serialize)]
struct Counters {
    /// `search` up to the surface's task limit, `bounds` above it.
    mode: &'static str,
    built: bool,
    /// The search stopped at the state capacity.
    exhausted: bool,
    states: u64,
    expanded: u64,
    batches: u64,
    relaxations: u64,
    pruned: u64,
    open_cells: u64,
    workspace_bytes: usize,
    priority_evaluations: u32,
    beam_attempts: u64,
}

#[derive(Serialize)]
struct Answer {
    slots: Option<u16>,
    /// Proved lower bound on the shortest schedule; equal to `slots` when the
    /// schedule is shortest.
    lower: Option<u16>,
    /// Task indices of each slot, in slot order.
    batches: Vec<Vec<u16>>,
}

fn error(value: impl std::fmt::Debug) -> JsValue {
    JsValue::from_str(&format!("Precedence surface: {value:?}"))
}

enum Prepared {
    Surface(Box<PrecedenceSurface>),
    Bounds(PrecedenceBounds),
}

/// A prepared surface. Construction validates and presizes; the search runs
/// in `advance` steps so a caller can report progress between them.
#[wasm_bindgen]
pub struct PrecedenceSurfaceKernel {
    prepared: Prepared,
    tasks: usize,
    /// Batch masks from the surface, or the slot of each task from the bounds.
    batches: Vec<u64>,
    slots: Vec<u16>,
}

pub(crate) fn prepare(input: &str) -> Result<PrecedenceSurfaceKernel, String> {
    if input.len() > 1 << 20 {
        return Err("source byte limit".into());
    }
    let input: Input = serde_json::from_str(input).map_err(|e| e.to_string())?;
    let tasks = input.predecessors.len();
    if tasks > MAX_BOUNDED_TASKS || input.loads.len() != tasks {
        return Err("task count".into());
    }
    if input
        .predecessors
        .iter()
        .flatten()
        .any(|&task| usize::from(task) >= tasks)
    {
        return Err("predecessor out of range".into());
    }
    if input
        .loads
        .iter()
        .any(|row| row.len() != input.maxima.len())
    {
        return Err("load width".into());
    }
    let loads: Vec<u16> = input.loads.concat();
    let prepared = if tasks <= MAX_PRECEDENCE_TASKS {
        let predecessors: Vec<u64> = input
            .predecessors
            .iter()
            .map(|list| list.iter().fold(0u64, |mask, &task| mask | 1u64 << task))
            .collect();
        Prepared::Surface(Box::new(
            PrecedenceSurface::new(&predecessors, &loads, &input.maxima, input.state_capacity)
                .map_err(|e| format!("{e:?}"))?,
        ))
    } else {
        let lists: Vec<Vec<u32>> = input
            .predecessors
            .iter()
            .map(|list| list.iter().map(|&task| u32::from(task)).collect())
            .collect();
        Prepared::Bounds(
            PrecedenceBounds::new(&lists, &loads, &input.maxima).map_err(|e| format!("{e:?}"))?,
        )
    };
    Ok(PrecedenceSurfaceKernel {
        prepared,
        tasks,
        batches: vec![0; tasks],
        slots: vec![0; tasks],
    })
}

impl PrecedenceSurfaceKernel {
    pub(crate) fn step(&mut self, max_states: u32) -> Result<bool, String> {
        match &mut self.prepared {
            Prepared::Surface(surface) => surface
                .advance_build(max_states)
                .map_err(|e| format!("{e:?}")),
            Prepared::Bounds(_) => Ok(true),
        }
    }

    pub(crate) fn counters(&self) -> String {
        let counters = match &self.prepared {
            Prepared::Surface(surface) => {
                let c = surface.counters();
                Counters {
                    mode: "search",
                    built: surface.is_built(),
                    exhausted: surface.is_exhausted(),
                    states: c.states,
                    expanded: c.expanded,
                    batches: c.batches,
                    relaxations: c.relaxations,
                    pruned: c.pruned,
                    open_cells: c.open_cells,
                    workspace_bytes: surface.workspace_bytes(),
                    priority_evaluations: 0,
                    beam_attempts: surface.beam_attempts(),
                }
            }
            Prepared::Bounds(bounds) => Counters {
                mode: "bounds",
                built: false,
                exhausted: false,
                states: 0,
                expanded: 0,
                batches: 0,
                relaxations: 0,
                pruned: 0,
                open_cells: 0,
                workspace_bytes: 0,
                priority_evaluations: bounds.priority_evaluations(),
                beam_attempts: bounds.beam_attempts(),
            },
        };
        serde_json::to_string(&counters).expect("counters serialize")
    }

    pub(crate) fn answer(&mut self, capacity: &[u16]) -> Result<String, String> {
        let tasks = self.tasks;
        let (plan, batches): (Option<PrecedencePlan>, Vec<Vec<u16>>) = match &self.prepared {
            Prepared::Surface(surface) => {
                let plan = surface
                    .plan(capacity, &mut self.batches)
                    .map_err(|e| format!("{e:?}"))?;
                let slots = plan.map_or(0, |p| usize::from(p.slots));
                let batches = self.batches[..slots]
                    .iter()
                    .map(|&mask| {
                        (0..tasks as u16)
                            .filter(|&task| mask & (1u64 << task) != 0)
                            .collect()
                    })
                    .collect();
                (plan, batches)
            }
            Prepared::Bounds(bounds) => {
                let plan = bounds
                    .plan(capacity, &mut self.slots)
                    .map_err(|e| format!("{e:?}"))?;
                let mut batches = vec![Vec::new(); plan.map_or(0, |p| usize::from(p.slots))];
                if plan.is_some() {
                    for (task, &slot) in self.slots.iter().enumerate() {
                        batches[usize::from(slot)].push(task as u16);
                    }
                }
                (plan, batches)
            }
        };
        Ok(serde_json::to_string(&Answer {
            slots: plan.map(|p| p.slots),
            lower: plan.map(|p| p.lower),
            batches,
        })
        .expect("answer serializes"))
    }
}

#[wasm_bindgen]
impl PrecedenceSurfaceKernel {
    #[wasm_bindgen(constructor)]
    pub fn new(input: &str) -> Result<PrecedenceSurfaceKernel, JsValue> {
        prepare(input).map_err(error)
    }

    /// Expand at most `max_states` finished-task sets; true once built.
    pub fn advance(&mut self, max_states: u32) -> Result<bool, JsValue> {
        self.step(max_states).map_err(error)
    }

    /// Restart the search from no task finished.
    pub fn reset(&mut self) {
        if let Prepared::Surface(surface) = &mut self.prepared {
            surface.reset_build();
        }
    }

    /// Search counters and the presized workspace, as JSON.
    #[wasm_bindgen(js_name = countersJson)]
    pub fn counters_json(&self) -> String {
        self.counters()
    }

    /// One schedule under `capacity` and a lower bound, as JSON; `slots` and
    /// `lower` are null when no schedule fits. After a finished search the
    /// schedule is shortest and `lower` equals `slots`; after a search
    /// stopped at the state capacity, or above the search's task limit, the
    /// schedule is shortest only when they agree.
    #[wasm_bindgen(js_name = queryJson)]
    pub fn query_json(&mut self, capacity: &[u16]) -> Result<String, JsValue> {
        self.answer(capacity).map_err(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Case {
        input: serde_json::Value,
        /// The search stops at the state capacity.
        #[serde(default)]
        refused: bool,
        /// Expected answers, one per capacity vector, first dimension fastest.
        answers: Vec<serde_json::Value>,
    }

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

    /// The native answer for one capacity vector.
    type NativePlan = Box<dyn Fn(&[u16]) -> Option<PrecedencePlan>>;

    /// Run the boundary's search in steps; true when it stopped at the
    /// state capacity.
    fn search(kernel: &mut PrecedenceSurfaceKernel) -> bool {
        loop {
            match kernel.step(5) {
                Ok(true) => return false,
                Ok(false) => {}
                Err(error) => {
                    assert_eq!(error, "WorkspaceLimit");
                    return true;
                }
            }
        }
    }

    /// The boundary reproduces the native surface or bounds, and both
    /// reproduce the fixture that the browser package is checked against:
    /// searched, stopped at the state capacity, and above the search's task
    /// limit.
    #[test]
    fn boundary_matches_the_native_surface_and_the_fixture() {
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../tests/fixtures/precedence_parity.json")).unwrap();
        let mut modes = std::collections::BTreeSet::new();
        for case in cases {
            let text = case.input.to_string();
            let mut kernel = prepare(&text).unwrap();
            assert_eq!(search(&mut kernel), case.refused);
            let input: Input = serde_json::from_str(&text).unwrap();
            let loads = input.loads.concat();
            let cells = grid(&input.maxima);
            assert_eq!(cells.len(), case.answers.len());
            let counters: serde_json::Value = serde_json::from_str(&kernel.counters()).unwrap();
            let native: NativePlan = if input.predecessors.len() <= MAX_PRECEDENCE_TASKS {
                let predecessors: Vec<u64> = input
                    .predecessors
                    .iter()
                    .map(|list| list.iter().fold(0u64, |mask, &t| mask | 1u64 << t))
                    .collect();
                let mut surface = PrecedenceSurface::new(
                    &predecessors,
                    &loads,
                    &input.maxima,
                    input.state_capacity,
                )
                .unwrap();
                assert_eq!(surface.build().is_err(), case.refused);
                assert_eq!(counters["mode"], "search");
                assert_eq!(counters["exhausted"].as_bool(), Some(case.refused));
                assert_eq!(counters["states"].as_u64(), Some(surface.counters().states));
                assert_eq!(
                    counters["batches"].as_u64(),
                    Some(surface.counters().batches)
                );
                assert_eq!(counters["pruned"].as_u64(), Some(surface.counters().pruned));
                let tasks = predecessors.len();
                Box::new(move |capacity| surface.plan(capacity, &mut vec![0u64; tasks]).unwrap())
            } else {
                let lists: Vec<Vec<u32>> = input
                    .predecessors
                    .iter()
                    .map(|list| list.iter().map(|&t| u32::from(t)).collect())
                    .collect();
                let bounds = PrecedenceBounds::new(&lists, &loads, &input.maxima).unwrap();
                assert_eq!(counters["mode"], "bounds");
                let tasks = lists.len();
                Box::new(move |capacity| bounds.plan(capacity, &mut vec![0u16; tasks]).unwrap())
            };
            modes.insert((counters["mode"].to_string(), case.refused));
            for (capacity, expected) in cells.iter().zip(&case.answers) {
                let answer: serde_json::Value =
                    serde_json::from_str(&kernel.answer(capacity).unwrap()).unwrap();
                assert_eq!(&answer, expected, "capacity {capacity:?}");
                let plan = native(capacity);
                assert_eq!(answer["slots"].as_u64(), plan.map(|p| u64::from(p.slots)));
                assert_eq!(answer["lower"].as_u64(), plan.map(|p| u64::from(p.lower)));
            }
        }
        assert_eq!(modes.len(), 3, "{modes:?}");
    }
}
