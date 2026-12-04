//! Cold result boundaries for source-derived allocation specializations.
use ergodis::allocation_surface::{AllocationSource, AllocationSurface};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    dimensions: usize,
    families: Vec<Vec<Vec<u32>>>,
    maxima: Option<Vec<u32>>,
}

enum Prepared {
    Independent(AllocationSource),
    Surface(AllocationSurface),
}

/// Prepared source and presized workspace. Construction performs no optimization.
#[wasm_bindgen]
pub struct AllocationKernel {
    prepared: Prepared,
    choices: Vec<u32>,
}

#[derive(Serialize)]
struct Answer<'a> {
    scheduled: Option<u32>,
    cost: Option<u64>,
    choices: &'a [u32],
    work_units: u64,
    workspace_bytes: usize,
}

fn error(value: impl std::fmt::Debug) -> JsValue {
    JsValue::from_str(&format!("Allocation specialization: {value:?}"))
}

#[wasm_bindgen]
impl AllocationKernel {
    #[wasm_bindgen(constructor)]
    pub fn new(input: &str) -> Result<AllocationKernel, JsValue> {
        if input.len() > 16 << 20 {
            return Err(error("source byte limit"));
        }
        let input: Input = serde_json::from_str(input).map_err(error)?;
        let source = AllocationSource::new(&input.families, input.dimensions).map_err(error)?;
        let choices = vec![u32::MAX; source.jobs()];
        let prepared = match input.maxima {
            Some(maxima) => Prepared::Surface(source.surface(&maxima).map_err(error)?),
            None => Prepared::Independent(source),
        };
        Ok(Self { prepared, choices })
    }

    /// Timed execution. Surface construction must be included in solve clocks.
    #[wasm_bindgen(js_name = buildSurface)]
    pub fn build_surface(&mut self) -> Result<(), JsValue> {
        match &mut self.prepared {
            Prepared::Surface(surface) => {
                surface.build();
                Ok(())
            }
            Prepared::Independent(_) => Err(error("not a capacity surface")),
        }
    }

    /// Scalar boundary without a wasm-bindgen Result tuple. False means wrong plan.
    #[wasm_bindgen(js_name = resetSurface)]
    pub fn reset_surface(&mut self) -> bool {
        let Prepared::Surface(surface) = &mut self.prepared else {
            return false;
        };
        surface.reset_build();
        true
    }

    #[wasm_bindgen(js_name = advanceSurface)]
    pub fn advance_surface(&mut self, max_jobs: u32) -> i32 {
        let Prepared::Surface(surface) = &mut self.prepared else {
            return -1;
        };
        surface.advance_build(max_jobs as usize);
        surface.completed_jobs() as i32
    }

    /// Source/workspace limits keep this exact below 2^53; avoid JS BigInt allocation.
    #[wasm_bindgen(js_name = surfaceTransitions)]
    pub fn surface_transitions(&self) -> f64 {
        let Prepared::Surface(surface) = &self.prepared else {
            return f64::NAN;
        };
        surface.transitions() as f64
    }

    /// Required independent families, additive unit resource costs, no capacities.
    #[wasm_bindgen(js_name = independentMinimumJson)]
    pub fn independent_minimum_json(&mut self) -> Result<String, JsValue> {
        let Prepared::Independent(source) = &self.prepared else {
            return Err(error("not an independent-choice plan"));
        };
        let cost = source
            .independent_minimum(&mut self.choices)
            .map_err(error)?;
        serde_json::to_string(&Answer {
            scheduled: None,
            cost: Some(cost),
            choices: &self.choices,
            work_units: source.options() as u64,
            workspace_bytes: self.choices.len() * 4,
        })
        .map_err(error)
    }

    /// Exact maximum cardinality and source-local option IDs; MAX means skipped.
    #[wasm_bindgen(js_name = queryJson)]
    pub fn query_json(&mut self, capacities: &[u32]) -> Result<String, JsValue> {
        serde_json::to_string(&self.query_answer(capacities)?).map_err(error)
    }

    /// Version, scheduled count, choice count, reserved zero, transitions u64,
    /// workspace bytes u64, then original-family choices (MAX means skipped).
    /// Uint32Array elements cross the boundary without JSON or integer rounding.
    #[wasm_bindgen(js_name = queryDense)]
    pub fn query_dense(&mut self, capacities: &[u32]) -> Result<Vec<u32>, JsValue> {
        let answer = self.query_answer(capacities)?;
        let mut words = Vec::with_capacity(8 + answer.choices.len());
        words.extend_from_slice(&[
            1,
            answer.scheduled.unwrap(),
            answer.choices.len() as u32,
            0,
            answer.work_units as u32,
            (answer.work_units >> 32) as u32,
            answer.workspace_bytes as u32,
            ((answer.workspace_bytes as u64) >> 32) as u32,
        ]);
        words.extend_from_slice(answer.choices);
        Ok(words)
    }
    fn query_answer(&mut self, capacities: &[u32]) -> Result<Answer<'_>, JsValue> {
        let Prepared::Surface(surface) = &self.prepared else {
            return Err(error("not a capacity surface"));
        };
        let scheduled = surface
            .query(capacities, &mut self.choices)
            .map_err(error)?;
        Ok(Answer {
            scheduled: Some(scheduled),
            cost: None,
            choices: &self.choices,
            work_units: surface.transitions(),
            workspace_bytes: surface.workspace_bytes() + self.choices.len() * 4,
        })
    }
}

#[cfg(test)]
mod tests;
