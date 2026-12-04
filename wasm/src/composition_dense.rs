use wasm_bindgen::prelude::*;

/// One composition document, prepared before execution and consumed once.
#[wasm_bindgen]
pub struct CompositionDenseRequest {
    prepared: ergodis::composition_dense::PreparedComposition,
}
#[wasm_bindgen]
impl CompositionDenseRequest {
    #[wasm_bindgen(constructor)]
    pub fn new(document: &str) -> Result<Self, JsValue> {
        ergodis::composition_dense::PreparedComposition::new(document)
            .map(|prepared| Self { prepared })
            .map_err(|error| JsValue::from_str(&error))
    }
    #[wasm_bindgen(js_name = solveDense)]
    pub fn solve_dense(&mut self) -> Result<Vec<u8>, JsValue> {
        self.prepared
            .solve_dense()
            .map_err(|error| JsValue::from_str(&error))
    }
    #[wasm_bindgen(js_name = resultJson)]
    pub fn result_json(&self, bytes: &[u8]) -> Result<String, JsValue> {
        self.prepared
            .result_json(bytes)
            .map_err(|error| JsValue::from_str(&error.to_string()))
    }
}
