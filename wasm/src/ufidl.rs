//! Browser WebAssembly bindings for `QF_UFIDL` refinement-type checking and
//! independent solver-free certificate verification.

use ergodis_ufidl::{check_vc, verify_result, CheckResult, RefinementVc, SolveLimits};
use wasm_bindgen::prelude::*;

const MAX_VC_JSON_BYTES: usize = 256 << 10;

/// Decide a bounded `QF_UFIDL` refinement verification condition (`assumptions => goal`)
/// and return a `CheckResult` JSON carrying either an independently checkable UNSAT proof
/// or a concrete counterexample model.
#[wasm_bindgen(js_name = checkUfidlJson)]
pub fn check_ufidl_json(vc_json: &str) -> Result<String, JsValue> {
    if vc_json.len() > MAX_VC_JSON_BYTES {
        return Err(JsValue::from_str("UFIDL VC JSON exceeds 256 KiB bound"));
    }
    let vc: RefinementVc = serde_json::from_str(vc_json)
        .map_err(|e| JsValue::from_str(&format!("Invalid UFIDL VC JSON: {e}")))?;
    let result =
        check_vc(&vc, SolveLimits::default()).map_err(|e| JsValue::from_str(&e.to_string()))?;
    serde_json::to_string(&result)
        .map_err(|e| JsValue::from_str(&format!("Failed to serialize UFIDL result: {e}")))
}

/// Independently verify a `CheckResult` JSON against its `RefinementVc` JSON
/// without invoking the solver.
#[wasm_bindgen(js_name = verifyUfidlJson)]
pub fn verify_ufidl_json(vc_json: &str, result_json: &str) -> Result<String, JsValue> {
    if vc_json.len() > MAX_VC_JSON_BYTES || result_json.len() > MAX_VC_JSON_BYTES {
        return Err(JsValue::from_str(
            "UFIDL verification input exceeds 256 KiB bound",
        ));
    }
    let vc: RefinementVc = serde_json::from_str(vc_json)
        .map_err(|e| JsValue::from_str(&format!("Invalid UFIDL VC JSON: {e}")))?;
    let result: CheckResult = serde_json::from_str(result_json)
        .map_err(|e| JsValue::from_str(&format!("Invalid UFIDL result JSON: {e}")))?;
    verify_result(&vc, &result).map_err(|e| JsValue::from_str(&e.to_string()))?;
    Ok(r#"{"verified":true}"#.to_string())
}
