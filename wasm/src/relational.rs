//! Bounded cold browser adapters over canonical relational producers and checkers.
use ergodis_contract::{datalog, derivation::DerivationCertificate, weighted};
use ergodis_rules::{family::Workspace, weighted_route, WeightedPlan};
use ergodis_verify::{
    datalog_record::Source,
    derivation::{self, Matches},
};
use wasm_bindgen::prelude::*;

const SOURCE_BYTES: usize = 256 << 10;
const RESULT_BYTES: usize = 64 << 10;
const TRANSFER_BYTES: usize = 32 << 20;
const SHARED_BYTES: usize = 64 << 20;

use crate::repository::error as js;
fn reason(error: impl std::fmt::Debug) -> String {
    format!("{error:?}")
}

/// Read bounded fact assets with the shared canonical text parser.
#[wasm_bindgen(js_name = parseFactColumns)]
pub fn parse_facts(bytes: &[u8], arity: u32) -> Result<Vec<u32>, JsValue> {
    if bytes.len() > SOURCE_BYTES || !(1..=4).contains(&arity) {
        return Err(js("Fact input bound"));
    }
    ergodis_rules::fact_text::parse(bytes, arity as usize, 1).map_err(js)
}

/// Build canonical route bytes; the caller binds the supplied graph and gates.
#[wasm_bindgen(js_name = weightedRouteSource)]
pub fn route_source(domain: u32, links: &[u8], sources: &[u8]) -> Result<Vec<u8>, JsValue> {
    build_route(domain, links, sources).map_err(js)
}
fn build_route(domain: u32, links: &[u8], sources: &[u8]) -> Result<Vec<u8>, String> {
    if links.len() + sources.len() > SOURCE_BYTES {
        return Err("Route input bound".into());
    }
    let links = ergodis_rules::fact_text::parse(links, 3, 1).map_err(reason)?;
    let sources = ergodis_rules::fact_text::parse(sources, 1, 1).map_err(reason)?;
    let bytes =
        weighted_route::with_source(domain, &links, &sources, weighted::encode_weighted_prepared)
            .map_err(|e: ergodis_contract::rule_contract::Error| e.to_string())?;
    if bytes.len() > SOURCE_BYTES {
        return Err("Route source bound".into());
    }
    Ok(bytes)
}

#[derive(serde::Serialize)]
struct WeightedEvidence {
    result: Vec<u8>,
    envelope: Vec<u8>,
}
fn evaluate(source: &[u8], rows: u32, work: u64) -> Result<WeightedEvidence, String> {
    if source.len() > SOURCE_BYTES || rows == 0 || rows > 6144 || work == 0 || work > 16_777_216 {
        return Err("Weighted evaluation bound".into());
    }
    let admitted = weighted::decode_weighted_prepared(source).map_err(reason)?;
    let plan = WeightedPlan::new(admitted, rows, work).map_err(reason)?;
    let mut workspace = plan.workspace().map_err(reason)?;
    let result = plan.evaluate(&mut workspace).map_err(reason)?;
    let result =
        weighted::encode_weighted_result_for_source(&result, plan.source()).map_err(reason)?;
    if result.len() > RESULT_BYTES {
        return Err("Weighted result bound".into());
    }
    let envelope = weighted::encode_weighted_envelope(weighted::WeightedEnvelope {
        source_id: weighted::weighted_identity(source),
        result_id: weighted::weighted_result_identity(&result),
    });
    Ok(WeightedEvidence { result, envelope })
}
/// Fresh producer evaluation; this operation makes no checked-cost claim.
#[wasm_bindgen(js_name = evaluateWeightedJson)]
pub fn evaluate_weighted(source: &[u8], rows: u32, work: u32) -> Result<String, JsValue> {
    serde_json::to_string(&evaluate(source, rows, u64::from(work)).map_err(js)?).map_err(js)
}
fn verify_route(source: &[u8], result: &[u8], envelope: &[u8]) -> Result<Vec<u32>, String> {
    if source.len() > SOURCE_BYTES || result.len() > RESULT_BYTES || envelope.len() > 256 {
        return Err("Weighted evidence bound".into());
    }
    ergodis_verify::weighted::verify(source, result, envelope).map_err(reason)?;
    let admitted = weighted::decode_weighted_prepared(source).map_err(reason)?;
    if admitted.relations.len() != 2
        || admitted.relations[0].key_arity != 1
        || admitted.relations[0].kind != weighted::RelationKind::Weighted
    {
        return Err("Expected unary route cost relation".into());
    }
    let result = weighted::decode_weighted_result_for_source(result, &admitted).map_err(reason)?;
    let mut costs = vec![u32::MAX; admitted.domain as usize];
    for i in 0..result.relation_counts[0] as usize {
        costs[result.tuples[i] as usize] = result.costs[i];
    }
    Ok(costs)
}
/// Re-admit source and independently check complete support and closure.
#[wasm_bindgen(js_name = verifyWeightedRoute)]
pub fn verify_weighted(source: &[u8], result: &[u8], envelope: &[u8]) -> Result<Vec<u32>, JsValue> {
    verify_route(source, result, envelope).map_err(js)
}

fn model(bytes: &[u8]) -> Result<DerivationCertificate, String> {
    if bytes.len() > TRANSFER_BYTES {
        return Err("Boolean model byte bound".into());
    }
    let model = serde_json::from_slice(bytes).map_err(reason)?;
    ergodis_verify::family::model_bounds(&model).map_err(reason)?;
    Ok(model)
}
fn checked_rows(
    source: &[u8],
    model: &DerivationCertificate,
) -> Result<derivation::Relations, String> {
    if source.len() > TRANSFER_BYTES {
        return Err("Boolean source byte bound".into());
    }
    derivation::check(Source::Prepared(source), model).map_err(reason)
}
/// Complete support-family producer over an independently checked least model.
#[wasm_bindgen(js_name = produceAccessFamilies)]
pub fn produce_families(source: &[u8], model_bytes: &[u8]) -> Result<Vec<u8>, JsValue> {
    produce(source, model_bytes).map_err(js)
}
fn produce(source: &[u8], model_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let model = model(model_bytes)?;
    let relations = checked_rows(source, &model)?;
    let admitted = datalog::decode_prepared(source).map_err(reason)?;
    let matches = Matches::new(&admitted, &relations).map_err(reason)?;
    let mut workspace = Workspace::new(matches.count()).map_err(reason)?;
    workspace.derive(&admitted, &matches).map_err(reason)?;
    let certificate = workspace.certificate(admitted.source_id());
    let bytes = ergodis::family_dense::to_bytes(&certificate).map_err(reason)?;
    if bytes.len() > TRANSFER_BYTES || bytes.len() + source.len() + model_bytes.len() > SHARED_BYTES
    {
        return Err("Shared support evidence byte bound".into());
    }
    Ok(bytes)
}

/// Immutable original-source access supports, independently checked at admission.
#[wasm_bindgen]
pub struct AccessFamilies {
    source_id: [u8; 32],
    required: Vec<u32>,
    offsets: Vec<u32>,
    projected: Vec<u8>,
    candidates: u8,
}
impl AccessFamilies {
    fn admit(
        source: &[u8],
        model_bytes: &[u8],
        families: &[u8],
        relation: u32,
        required: &[u32],
        candidates: &[u32],
    ) -> Result<Self, String> {
        if families.len() > TRANSFER_BYTES
            || source.len() + model_bytes.len() + families.len() > SHARED_BYTES
            || !required.len().is_multiple_of(2)
            || candidates.is_empty()
            || candidates.len() > 8
            || candidates
                .iter()
                .enumerate()
                .any(|(i, id)| candidates[..i].contains(id))
        {
            return Err("Support admission bound".into());
        }
        let model = model(model_bytes)?;
        let admitted = datalog::decode_prepared(source).map_err(reason)?;
        let certificate =
            ergodis::family_dense::from_bytes(families, &admitted.source_id()).map_err(reason)?;
        let checked = ergodis_verify::family::check(Source::Prepared(source), &model, &certificate)
            .map_err(reason)?;
        if candidates
            .iter()
            .any(|&id| id == 0 || id > admitted.fact_count())
        {
            return Err("Original deletion ID outside source".into());
        }
        let matches = Matches::new(&admitted, &checked.relations).map_err(reason)?;
        let mut offsets = Vec::with_capacity(required.len() / 2 + 1);
        let mut projected = Vec::new();
        offsets.push(0);
        for pair in required.chunks_exact(2) {
            let row = matches
                .locate(relation, pair)
                .ok_or("Required access absent in original model")?;
            for support in checked.supports(row) {
                let mut mask = 0u8;
                for (bit, id) in candidates.iter().enumerate() {
                    if support.contains(id) {
                        mask |= 1 << bit;
                    }
                }
                projected.push(mask);
            }
            if projected.len() == *offsets.last().unwrap() as usize {
                return Err("Required access has no support".into());
            }
            offsets.push(projected.len() as u32);
        }
        Ok(Self {
            source_id: admitted.source_id(),
            required: required.to_vec(),
            offsets,
            projected,
            candidates: candidates.len() as u8,
        })
    }
    #[inline(never)]
    fn missing(&self, mask: u32) -> Result<u32, String> {
        if mask >= 1u32 << self.candidates {
            return Err("Deletion mask outside candidates".into());
        }
        for i in 0..self.required.len() / 2 {
            let supports = &self.projected[self.offsets[i] as usize..self.offsets[i + 1] as usize];
            if supports
                .iter()
                .all(|&support| u32::from(support) & mask != 0)
            {
                return Ok(i as u32);
            }
        }
        Ok(u32::MAX)
    }
}
#[wasm_bindgen]
impl AccessFamilies {
    #[wasm_bindgen(constructor)]
    pub fn new(
        source: &[u8],
        model: &[u8],
        families: &[u8],
        relation: u32,
        required: &[u32],
        candidates: &[u32],
    ) -> Result<AccessFamilies, JsValue> {
        Self::admit(source, model, families, relation, required, candidates).map_err(js)
    }
    #[wasm_bindgen(js_name = sourceId)]
    pub fn source_id(&self) -> Vec<u8> {
        self.source_id.to_vec()
    }
    /// Return the original required-pair ordinal whose every support is hit.
    #[wasm_bindgen(js_name = missingRequired)]
    pub fn missing_required(&self, mask: u32) -> Result<u32, JsValue> {
        self.missing(mask).map_err(js)
    }
}

/// Independently check a fresh Boolean certificate and its required access.
#[wasm_bindgen(js_name = verifyRequiredAccess)]
pub fn verify_access(
    source: &[u8],
    model_bytes: &[u8],
    relation: u32,
    required: &[u32],
) -> Result<u32, JsValue> {
    required_access(source, model_bytes, relation, required).map_err(js)
}
fn required_access(
    source: &[u8],
    model_bytes: &[u8],
    relation: u32,
    required: &[u32],
) -> Result<u32, String> {
    if !required.len().is_multiple_of(2) {
        return Err("Required tuple width".into());
    }
    let model = model(model_bytes)?;
    let relations = checked_rows(source, &model)?;
    let admitted = datalog::decode_prepared(source).map_err(reason)?;
    let matches = Matches::new(&admitted, &relations).map_err(reason)?;
    for (i, pair) in required.chunks_exact(2).enumerate() {
        if matches.locate(relation, pair).is_none() {
            return Ok(i as u32);
        }
    }
    Ok(u32::MAX)
}

#[cfg(test)]
#[path = "relational/tests.rs"]
mod tests;
