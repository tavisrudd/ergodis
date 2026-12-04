//! Browser bindings for portable Ergodis execution and runtime workflows.

use ergodis::composition_io::{
    compose, ComposeInput, ComposeOutput, CostEntrySpec, CostTableSpec, FieldSpec, MatrixSpec,
    MAX_JSON_BYTES,
};
use ergodis::reduction_language;
use ergodis_session::service::{ServiceLimits, SessionId, SessionService};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

mod allocation;
mod bundle;
mod composition_dense;
mod evolution;
mod precedence;
mod relational;
mod ufidl;

/// Propose bounded parameter mutations using observed scores. No proof admission.
#[wasm_bindgen(js_name = proposeEvolutionJson)]
pub fn propose_evolution_json(input: &str) -> Result<String, JsValue> {
    evolution::propose(input).map_err(|e| JsValue::from_str(&e))
}

/// Dense ranked proposal boundary: row-major points, one score per row.
#[wasm_bindgen(js_name = proposeEvolutionDense)]
pub fn propose_evolution_dense(
    bounds: &[u16],
    points: &[u16],
    scores: &[f64],
    beam: u32,
) -> Result<Vec<u16>, JsValue> {
    evolution::propose_dense(bounds, points, scores, beam as usize)
        .map_err(|e| JsValue::from_str(&e))
}

mod repository;

/// Record supplied host data with the shared portable codec; no execution or verification.
#[wasm_bindgen(js_name = captureRunBundle)]
pub fn capture_run_bundle(metadata: &str, payload: &[u8]) -> Result<Vec<u8>, JsValue> {
    ergodis_runtime::run_capture::capture_json(metadata.as_bytes(), payload)
        .map_err(|e| JsValue::from_str(&e))
}

/// Record a fresh child state at an explicitly selected included boundary.
/// The parent bundle remains a read-only input and is retained in the output.
#[wasm_bindgen(js_name = captureChildRunBundle)]
pub fn capture_child_run_bundle(
    parent_bundle: &[u8],
    parent_record: &str,
    metadata: &str,
    payload: &[u8],
) -> Result<Vec<u8>, JsValue> {
    if metadata.len() > ergodis_runtime::run_capture::MAX_METADATA_BYTES {
        return Err(JsValue::from_str("Capture metadata exceeds 64 KiB"));
    }
    let parent_record = parse_content_id(parent_record).map_err(|e| JsValue::from_str(&e))?;
    ergodis_runtime::run_capture::capture_child_json(
        parent_bundle,
        parent_record,
        metadata.as_bytes(),
        payload,
    )
    .map_err(|e| JsValue::from_str(&e))
}

fn parse_content_id(value: &str) -> Result<ergodis_runtime::run_record::ContentId, String> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Expected a 64-digit content identity".into());
    }
    let mut bytes = [0; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16)
            .map_err(|error| error.to_string())?;
    }
    Ok(ergodis_runtime::run_record::ContentId::from_bytes(bytes))
}

/// Inspect bounded offline data without executing or verifying mathematics.
#[wasm_bindgen(js_name = inspectBundleJson)]
pub fn inspect_bundle_json(input: &[u8]) -> Result<String, JsValue> {
    bundle::inspect(input).map_err(|error| JsValue::from_str(&error))
}

/// Retrieve included, integrity-checked bytes; no execution or proof authority.
#[wasm_bindgen(js_name = readBundleContent)]
pub fn read_bundle_content(input: &[u8], id: &str) -> Result<Vec<u8>, JsValue> {
    bundle::content(input, id).map_err(|e| JsValue::from_str(&e))
}

/// Retrieve 1–32 included blobs after one bundle parse.
///
/// `ids_json` is limited to 4096 UTF-8 bytes. The packed result is a little-endian
/// u32 count followed by each little-endian u32 byte length and payload in request
/// order; the complete response, including headers, is limited to 16 MiB.
#[wasm_bindgen(js_name = readBundleContents)]
pub fn read_bundle_contents(input: &[u8], ids_json: &str) -> Result<Vec<u8>, JsValue> {
    bundle::contents(input, ids_json).map_err(|e| JsValue::from_str(&e))
}

#[wasm_bindgen(js_name = verifyBundleJson)]
pub fn verify_bundle_json(input: &[u8], record: &str, evidence: &str) -> Result<String, JsValue> {
    bundle::verify(input, record, evidence).map_err(|e| JsValue::from_str(&e))
}

#[wasm_bindgen(js_name = forkBundle)]
pub fn fork_bundle(
    input: &[u8],
    parent: &str,
    run_id: &str,
    spec: &str,
    mode: &str,
) -> Result<Vec<u8>, JsValue> {
    bundle::fork(input, parent, run_id, spec, mode).map_err(|e| JsValue::from_str(&e))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CostEntry {
    label: Vec<u8>,
    cost: u32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompositionRequest {
    field_order: u8,
    rows: usize,
    cols: usize,
    inner: Vec<CostEntry>,
    outer_blocks: Vec<Vec<u8>>,
    query: Vec<u8>,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Serialize)]
struct CompositionResponse {
    reachable: bool,
    cost: Option<u32>,
    local_labels: Vec<Vec<u8>>,
    transitions_examined: u64,
}

fn bounded_compose(request: ComposeInput) -> Result<ComposeOutput, String> {
    ergodis::composition_io::check_bounded(&request)?;
    compose(request, false).map_err(|error| format!("{error:#}"))
}

fn solve(request: CompositionRequest) -> Result<CompositionResponse, String> {
    let matrix = |data| MatrixSpec {
        rows: request.rows,
        cols: request.cols,
        data,
    };
    let field = if request.field_order == 4 {
        FieldSpec::BinaryExtension {
            degree: 2,
            modulus: vec![1, 1, 1],
        }
    } else {
        FieldSpec::Prime {
            order: request.field_order,
        }
    };
    let answer = bounded_compose(ComposeInput {
        prime: None,
        field: Some(field),
        inner: CostTableSpec {
            rows: request.rows,
            cols: request.cols,
            entries: request
                .inner
                .into_iter()
                .map(|entry| CostEntrySpec {
                    label: matrix(entry.label),
                    cost: entry.cost,
                })
                .collect(),
        },
        target_inner: None,
        target_block: None,
        outer_blocks: request.outer_blocks.into_iter().map(matrix).collect(),
        target: matrix(request.query),
    })?;
    Ok(CompositionResponse {
        reachable: answer.feasible,
        cost: answer.cost,
        local_labels: answer
            .local_labels
            .into_iter()
            .map(|label| label.data)
            .collect(),
        transitions_examined: answer.transitions_examined,
    })
}

/// Accept the same composition document and return the same result schema as native `compose`.
/// Browser input limits are applied before mathematical compilation.
#[wasm_bindgen(js_name = composeJson)]
pub fn compose_json(input: &str) -> Result<String, JsValue> {
    compose_native_json(input).map_err(|error| JsValue::from_str(&error))
}

fn compose_native_json(input: &str) -> Result<String, String> {
    let request = ergodis::composition_io::parse_bounded(input)?;
    let response = bounded_compose(request)?;
    serde_json::to_string(&response).map_err(|error| error.to_string())
}

fn solve_json(input: &str) -> Result<String, String> {
    if input.len() > MAX_JSON_BYTES {
        return Err(format!("request exceeds {MAX_JSON_BYTES} bytes"));
    }
    let request = serde_json::from_str(input).map_err(|error| error.to_string())?;
    let response = solve(request)?;
    serde_json::to_string(&response).map_err(|error| error.to_string())
}

/// Compile and query the legacy flat-label composition format.
/// Prime orders 2 through 251 and GF(4) (order 4, modulus x²+x+1) are supported.
/// Use `composeJson` for rectangular geometry and a distinct target table.
///
/// The string boundary keeps JavaScript number and ownership semantics explicit.
#[wasm_bindgen(js_name = solveCompositionJson)]
pub fn solve_composition_json(input: &str) -> Result<String, JsValue> {
    solve_json(input).map_err(|error| JsValue::from_str(&error))
}

/// Execute one bounded reduction-language document through the core-owned cold
/// parser, checker, and solver boundary.
#[wasm_bindgen(js_name = executeReductionJson)]
pub fn execute_reduction_json(input: &str) -> Result<String, JsValue> {
    reduction_language::execute_json(input).map_err(|error| JsValue::from_str(&error.to_string()))
}

/// Tab-bound, in-process portable runtime session. Its caller supplies a
/// unique host session generation; persistence and transport remain outside
/// this WASM binding.
#[wasm_bindgen]
pub struct CampaignSession {
    service: SessionService,
}

#[wasm_bindgen]
impl CampaignSession {
    #[wasm_bindgen(constructor)]
    pub fn new(unique_session_id: String) -> Result<Self, JsValue> {
        SessionService::new(SessionId(unique_session_id), ServiceLimits::default())
            .map(|service| Self { service })
            .map_err(|error| JsValue::from_str(&error.to_string()))
    }

    #[wasm_bindgen(js_name = dispatchJson)]
    pub fn dispatch_json(&mut self, input: &str) -> Result<String, JsValue> {
        self.service
            .dispatch_json(input.as_bytes())
            .map_err(|error| JsValue::from_str(&error.to_string()))
    }
}

/// Checked finite recursive query. A Worker should own each mutable session.
#[wasm_bindgen]
pub struct RecursiveSession {
    query: ergodis_runtime::recursive::RecursiveQuery,
}

#[wasm_bindgen]
impl RecursiveSession {
    #[wasm_bindgen(constructor)]
    pub fn new(source_json: &str, max_updates: u32) -> Result<Self, JsValue> {
        ergodis_runtime::recursive::RecursiveQuery::from_json(source_json.as_bytes(), max_updates)
            .map(|query| Self { query })
            .map_err(|error| JsValue::from_str(&error.to_string()))
    }

    #[wasm_bindgen(js_name = snapshotJson)]
    pub fn snapshot_json(&self) -> Result<String, JsValue> {
        self.query
            .snapshot_json()
            .map_err(|error| JsValue::from_str(&error.to_string()))
    }

    #[wasm_bindgen(js_name = replaceJson)]
    pub fn replace_json(&mut self, input: &str) -> Result<String, JsValue> {
        self.query
            .replace_json(input.as_bytes())
            .map_err(|error| JsValue::from_str(&error.to_string()))
    }
}

/// Minimum fork-depth readout over a supplied, parent-complete run catalogue.
#[wasm_bindgen]
pub struct LineageSession {
    query: ergodis_runtime::lineage::LineageReadout,
}

#[wasm_bindgen]
impl LineageSession {
    #[wasm_bindgen(constructor)]
    pub fn new(input: &str) -> Result<Self, JsValue> {
        ergodis_runtime::lineage::LineageReadout::from_json(input.as_bytes())
            .map(|query| Self { query })
            .map_err(|error| JsValue::from_str(&error.to_string()))
    }

    #[wasm_bindgen(js_name = readoutJson)]
    pub fn readout_json(&self) -> Result<String, JsValue> {
        self.query
            .readout_json()
            .map_err(|error| JsValue::from_str(&error.to_string()))
    }

    #[wasm_bindgen(js_name = setOriginJson)]
    pub fn set_origin_json(&mut self, input: &str) -> Result<String, JsValue> {
        self.query
            .set_origin_json(input.as_bytes())
            .map_err(|error| JsValue::from_str(&error.to_string()))
    }
}

#[cfg(test)]
mod tests;
