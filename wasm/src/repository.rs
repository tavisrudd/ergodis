//! Thin cold WASM replay boundary. Storage transactions remain host-owned.
use ergodis_runtime::{repository::ProjectionOptions, repository_journal::Journal};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct RepositoryImage {
    journal: Journal,
}
pub(super) fn error(e: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&e.to_string())
}

#[wasm_bindgen]
impl RepositoryImage {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8]) -> Result<RepositoryImage, JsValue> {
        Ok(Self {
            journal: Journal::from_bytes(bytes).map_err(error)?,
        })
    }
    #[wasm_bindgen(js_name = create)]
    pub fn create(id: &str) -> Result<RepositoryImage, JsValue> {
        Ok(Self {
            journal: Journal::new(id.parse().map_err(error)?),
        })
    }
    pub fn bytes(&self) -> Vec<u8> {
        self.journal.as_bytes().to_vec()
    }
    pub fn publish(&mut self, bundle: &[u8]) -> Result<(), JsValue> {
        self.journal.publish_bundle(bundle).map_err(error)
    }
    pub fn apply(&mut self, request: &str) -> Result<String, JsValue> {
        serde_json::to_string(&self.journal.apply_json(request).map_err(error)?).map_err(error)
    }
    pub fn snapshot(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.journal.snapshot(ProjectionOptions::default())).map_err(error)
    }
    #[wasm_bindgen(js_name = exportBundle)]
    pub fn export_bundle(&self) -> Result<Vec<u8>, JsValue> {
        self.journal.export_bundle().map_err(error)
    }
}
