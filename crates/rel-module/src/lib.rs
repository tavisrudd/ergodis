//! Private coarse native/WASM provider for bounded Rel source evaluation.
//!
//! This crate is an adapter around the owned Rel frontend and driver. Its ABI
//! calls happen at source, workspace, result and release boundaries; it is not
//! a per-rule or per-tuple interface.

use ergodis_contract::{
    datalog::{BudgetBound, BudgetKnob, BudgetObject, BudgetRefusal, BudgetUnit},
    rule_contract::Error as CoreError,
};
use ergodis_diagnostic::Diagnostic;
use ergodis_modules::{
    BUSY, CAPACITY, DESCRIBE, DIAGNOSTIC_READOUT_MAX_BYTES, EXECUTE, INVALID, PREPARE, RELEASE,
    STALE, UNSUPPORTED, WORKSPACE,
};
use ergodis_rel_driver::{
    rel_diagnostic, rel_evidence_verify, rel_lowering,
    rel_stratified::{self, EvaluateOptions, ExternalSeed, Stratified},
};
use ergodis_rel_frontend::{ErrorCode, Limits, Workspace as FrontendWorkspace};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    mem::size_of,
};

const MAX_SOURCE_BYTES: usize = 64 * 1024;
const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
const MAX_ARTIFACT_BYTES: usize = 16 * 1024 * 1024;
const MAX_INPUT_BYTES: usize = MAX_ARTIFACT_BYTES + size_of::<u32>();
const MAX_WORKSPACE_REQUEST_BYTES: usize = 1024 * 1024;
const MAX_EXTERNAL_RELATIONS: usize = 256;
const MAX_EXTERNAL_ROWS: usize = 4096;
const MAX_OUTPUT_PAGE_BYTES: usize = 1024 * 1024;
const MAX_REFUSAL_BYTES: usize = 4096;
const DEFAULT_MAX_ROWS: u32 = 256;
const MAX_ROWS: u32 = 4096;
const MAX_PAGE_ROWS: u32 = 256;
const MAX_PROVIDER_RESERVED_BYTES: u64 = 64 * 1024 * 1024;
const MAX_VERIFY_WORKSPACE_BYTES: u64 = 64 * 1024 * 1024;
const REL_VERIFIER_LABEL: &str = "ergodis-rel-evidence-verifier/v1";

const EVALUATE: u32 = 0;
const EVALUATE_CERTIFIED: u32 = 1;
const VERIFY_EVIDENCE: u32 = 2;
const LAST_REFUSAL: u32 = 3;
const RELATION_PAGE: u32 = 4;
const VALUE_PAGE: u32 = 5;
const LAST_DIAGNOSTIC: u32 = 6;

const DESCRIPTION: &[u8] = br#"{
  "capability": "private.rel-evaluation",
  "schema": "rel-source.utf8.v1",
  "implementation_revision": 1,
  "source": {
    "format": "rel-source.utf8.v1",
    "encoding": "utf-8",
    "max_bytes": 65536,
    "invalid_utf8": "InvalidUtf8"
  },
  "workspace": {
    "default_max_rows": 256,
    "max_rows": 4096,
    "max_layer_workspace_bytes": 67108864,
    "external_seed_format": "rel-workspace.json.v1"
  },
  "limits": {
    "execute_input_bytes": 16777220,
    "evidence_artifact_bytes": 16777216,
    "workspace_request_bytes": 1048576,
    "output_bytes": 16777216
  },
  "status_policy": {
    "statuses": {
      "ok": 0,
      "invalid": 1,
      "stale": 2,
      "capacity": 3,
      "unsupported": 4,
      "busy": 5
    },
    "unknown_selector_status": 4,
    "malformed_known_selector_status": 1
  },
  "execution_contract": {
    "version": 1,
    "selector": "u32-le-prefix",
    "readouts": [
      {"id": 0, "name": "evaluate-summary", "input_format": "empty.v1", "output_format": "rel-evaluation-summary.v1", "output_max_bytes": 65536, "effect": "solve"},
      {"id": 1, "name": "evaluate-certified", "input_format": "empty.v1", "output_format": "rel-evidence.json.v1", "output_max_bytes": 16777216, "effect": "solve"},
      {"id": 2, "name": "verify-evidence", "input_format": "evidence-artifact-json.v1", "output_format": "rel-verification.v1", "output_max_bytes": 65536, "effect": "readout"},
      {"id": 3, "name": "last-refusal", "input_format": "empty.v1", "output_format": "rel-refusal-readout.v1", "output_max_bytes": 4096, "effect": "readout"},
      {"id": 4, "name": "relation-page", "input_format": "u32le-relation-offset-count", "output_format": "rel-relation-page.v1", "output_max_bytes": 1048576, "effect": "readout"},
      {"id": 5, "name": "value-page", "input_format": "u32le-offset-count", "output_format": "rel-value-page.v1", "output_max_bytes": 1048576, "effect": "readout"},
      {"id": 6, "name": "last-diagnostic", "input_format": "empty.v1", "output_format": "ergodis-diagnostic.v1", "output_max_bytes": 4096, "effect": "readout"}
    ]
  }
}"#;

/// Fixed provider capacities. There is deliberately no caller-controlled
/// frontend reservation in ABI v1; the source and every pool are bounded
/// before the frontend workspace is constructed.
const FRONTEND_LIMITS: Limits = Limits {
    source_bytes: MAX_SOURCE_BYTES as u32,
    tokens: 65_536,
    nodes: 65_536,
    depth: 128,
    symbols: 2_048,
    binders: 128,
    relations: 256,
    rules: 2_048,
    literals: 8_192,
    terms: 16_384,
    values: 2_048,
    disjuncts: 16,
};

struct PreparedPlan {
    source: Vec<u8>,
    source_sha256: [u8; 32],
    rir_fingerprint: u64,
    frontend_reserved_bytes: u64,
    frontend: FrontendWorkspace,
}

struct EvaluationCache {
    result: Stratified,
    result_sha256: [u8; 32],
    max_layer_workspace_bytes: u64,
    frontend_reserved_bytes: u64,
}

struct WorkspaceRecord {
    handle: u64,
    plan: std::sync::Arc<PreparedPlan>,
    max_rows: u32,
    externals: ExternalSeeds,
    expected_external_seeds: Vec<ExternalSeed>,
    evaluated: Option<EvaluationCache>,
    pending_evidence: Option<Vec<u8>>,
}

type ExternalSeeds = Vec<(String, Vec<Vec<u32>>)>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkspaceRequest {
    version: u32,
    max_rows: u32,
    #[serde(default)]
    externals: Vec<ExternalInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExternalInput {
    relation: String,
    rows: Vec<Vec<ExternalValue>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExternalValue {
    kind: u8,
    text: String,
}

#[derive(Clone, Serialize)]
struct Refusal {
    schema: &'static str,
    operation: u32,
    selector: Option<u32>,
    status: u32,
    stage: &'static str,
    code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    layer: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    relation: Option<RefusalRelation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    budget: Option<RefusalBudget>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    end: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    related: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    found: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
    #[serde(skip)]
    diagnostic: Option<Diagnostic>,
}

#[derive(Clone, Serialize)]
struct RefusalRelation {
    rir_index: u32,
    name: String,
    name_truncated: bool,
}

#[derive(Clone, Serialize)]
struct RefusalBudget {
    bound: &'static str,
    object: RefusalObject,
    observed: u64,
    limit: Option<u64>,
    unit: &'static str,
    round: Option<u32>,
    knob: Option<&'static str>,
}

#[derive(Clone, Serialize)]
struct RefusalObject {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    index: Option<u32>,
}

impl From<BudgetRefusal> for RefusalBudget {
    fn from(value: BudgetRefusal) -> Self {
        let (kind, index) = match value.object {
            BudgetObject::Program => ("program", None),
            BudgetObject::Relations => ("relations", None),
            BudgetObject::Rules => ("rules", None),
            BudgetObject::Rule { index } => ("rule", Some(index)),
            BudgetObject::Relation { index } => ("relation", Some(index)),
            BudgetObject::Evaluation => ("evaluation", None),
            BudgetObject::Workspace => ("workspace", None),
            BudgetObject::PreparedSource => ("prepared_source", None),
            BudgetObject::PreparedEncoding => ("prepared_encoding", None),
        };
        Self {
            bound: match value.bound {
                BudgetBound::Domain => "domain",
                BudgetBound::RelationCount => "relation_count",
                BudgetBound::RuleCount => "rule_count",
                BudgetBound::Variables => "variables",
                BudgetBound::PreparedBytes => "prepared_bytes",
                BudgetBound::MaxRows => "max_rows",
                BudgetBound::WorkspaceBytes => "workspace_bytes",
                BudgetBound::Reservation => "reservation",
                BudgetBound::Rounds => "rounds",
            },
            object: RefusalObject { kind, index },
            observed: value.observed,
            limit: value.limit,
            unit: match value.unit {
                BudgetUnit::Values => "values",
                BudgetUnit::Items => "items",
                BudgetUnit::Bytes => "bytes",
                BudgetUnit::Rows => "rows",
                BudgetUnit::Rounds => "rounds",
            },
            round: value.round,
            knob: value.knob.map(|knob| match knob {
                BudgetKnob::MaxRows => "max_rows",
            }),
        }
    }
}

impl Refusal {
    fn new(
        operation: u32,
        selector: Option<u32>,
        status: u32,
        stage: &'static str,
        code: impl Into<String>,
    ) -> Self {
        Self {
            schema: "rel-refusal.v1",
            operation,
            selector,
            status,
            stage,
            code: code.into(),
            layer: None,
            relation: None,
            budget: None,
            start: None,
            end: None,
            related: None,
            found: None,
            limit: None,
            detail: None,
            diagnostic: None,
        }
    }

    fn with_span(mut self, start: u32, end: u32, related: u32) -> Self {
        self.start = Some(start);
        self.end = Some(end);
        if related != u32::MAX {
            self.related = Some(related);
        }
        self
    }

    fn with_layer(mut self, layer: u32) -> Self {
        self.layer = Some(layer);
        self
    }

    fn with_relation(mut self, relation: Option<rel_stratified::LayerRelation>) -> Self {
        self.relation = relation.map(|relation| {
            let mut name = relation.name;
            let name_truncated = name.len() > 256;
            if name_truncated {
                let mut boundary = 256;
                while !name.is_char_boundary(boundary) {
                    boundary -= 1;
                }
                name.truncate(boundary);
            }
            RefusalRelation {
                rir_index: relation.rir_index,
                name,
                name_truncated,
            }
        });
        self
    }

    fn with_source_span(mut self, span: Option<ergodis_rel_frontend::lower::Span>) -> Self {
        if let Some(span) = span {
            self.start = Some(span.start);
            self.end = Some(span.end);
        }
        self
    }

    fn with_budget(mut self, budget: BudgetRefusal) -> Self {
        self.found = Some(budget.observed);
        self.limit = budget.limit;
        self.budget = Some(budget.into());
        self
    }

    fn with_bounds(mut self, found: u64, limit: u64) -> Self {
        self.found = Some(found);
        self.limit = Some(limit);
        self
    }

    fn with_detail(mut self, detail: impl Into<String>) -> Self {
        let mut detail = detail.into();
        if detail.len() > 256 {
            let mut boundary = 256;
            while !detail.is_char_boundary(boundary) {
                boundary -= 1;
            }
            detail.truncate(boundary);
        }
        self.detail = Some(detail);
        self
    }

    fn with_diagnostic(mut self, diagnostic: Option<Diagnostic>) -> Self {
        self.diagnostic = diagnostic.filter(|diagnostic| diagnostic.encode().is_ok());
        self
    }
}

#[derive(Serialize)]
struct RefusalReadout<'a> {
    schema: &'static str,
    refusal: Option<&'a Refusal>,
}

#[derive(Serialize)]
struct ResultSummary {
    schema: &'static str,
    source_sha256: String,
    result_sha256: String,
    rir_fingerprint: u64,
    layers: u32,
    relations: u32,
    dictionary: u32,
    total_rows: u64,
    relation_rows: Vec<u32>,
    filter_facts: u64,
    aggregate_facts: u64,
    complement_facts: u64,
    max_layer_workspace_bytes: u64,
    frontend_reserved_bytes: u64,
}

#[derive(Serialize)]
struct RelationPage<'a> {
    schema: &'static str,
    result_sha256: &'a str,
    relation: u32,
    name: &'a str,
    source: &'a str,
    arity: u8,
    auxiliary: bool,
    input: bool,
    stratum: u16,
    columns: &'a [u8],
    offset: u32,
    total_rows: u32,
    tuples: Vec<Vec<u32>>,
}

#[derive(Serialize)]
struct ValueEntry<'a> {
    id: u32,
    kind: u8,
    text: &'a str,
}

#[derive(Serialize)]
struct ValuePage<'a> {
    schema: &'static str,
    result_sha256: &'a str,
    offset: u32,
    total_values: u32,
    values: Vec<ValueEntry<'a>>,
}

#[derive(Serialize)]
struct VerificationReadout {
    schema: &'static str,
    verified: bool,
    artifact_sha256: String,
    source_sha256: String,
    result_sha256: String,
    core_contract_identity: String,
    core_checker_identity: String,
    rel_verifier: &'static str,
    layers: u32,
    source_relations: u32,
    complements: u32,
    comparisons: u32,
    aggregates: u32,
}

/// One coarse host instance. It admits one plan and one workspace at a time;
/// the nonce in every handle prevents reuse across host instances.
pub struct Instance {
    nonce: u32,
    next_id: u32,
    plan: Option<(u64, std::sync::Arc<PreparedPlan>)>,
    workspace: Option<WorkspaceRecord>,
    last_refusal: Option<Refusal>,
    last_diagnostic: Option<Diagnostic>,
}

// Keep the structured refusal inline so rejecting a bounded ABI request does
// not require an additional Box allocation just for its error value.
#[allow(clippy::result_large_err)]
impl Instance {
    pub fn new(nonce: u32) -> Self {
        Self {
            nonce,
            next_id: 1,
            plan: None,
            workspace: None,
            last_refusal: None,
            last_diagnostic: None,
        }
    }

    fn handle(&mut self, operation: u32, selector: Option<u32>) -> Result<u64, Refusal> {
        if self.nonce == 0 {
            return Err(Refusal::new(
                operation,
                selector,
                INVALID,
                "handle",
                "zero-nonce",
            ));
        }
        let id = self.next_id;
        self.next_id = self.next_id.checked_add(1).ok_or_else(|| {
            Refusal::new(
                operation,
                selector,
                CAPACITY,
                "handle",
                "handle-space-exhausted",
            )
        })?;
        Ok((u64::from(self.nonce) << 32) | u64::from(id))
    }

    /// Handle one coarse ABI call. The caller owns nonoverlapping buffers for
    /// this call only. A failed call always returns an error with no written
    /// bytes; the C export initializes `written` before dispatch.
    pub fn call(
        &mut self,
        operation: u32,
        handle: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, u32> {
        let selector = (operation == EXECUTE && input.len() >= 4)
            .then(|| u32::from_le_bytes(input[..4].try_into().unwrap()));
        let refusal_readout = operation == EXECUTE && selector == Some(LAST_REFUSAL);
        let diagnostic_readout = operation == EXECUTE && selector == Some(LAST_DIAGNOSTIC);
        let result = if input.len() > MAX_INPUT_BYTES || output.len() > MAX_OUTPUT_BYTES {
            Err(Refusal::new(
                operation,
                selector,
                CAPACITY,
                "provider-boundary",
                "io-capacity",
            ))
        } else {
            self.dispatch(operation, handle, input, output)
        };
        match result {
            Ok(written) => {
                if refusal_readout {
                    self.last_refusal = None;
                }
                if !refusal_readout {
                    self.last_diagnostic = None;
                }
                Ok(written)
            }
            Err(mut refusal) => {
                let status = refusal.status;
                let diagnostic = refusal.diagnostic.take();
                if !refusal_readout && !diagnostic_readout {
                    self.last_refusal = Some(refusal);
                }
                if !refusal_readout && !diagnostic_readout {
                    self.last_diagnostic = diagnostic;
                }
                Err(status)
            }
        }
    }

    fn dispatch(
        &mut self,
        operation: u32,
        handle: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, Refusal> {
        let selector = (operation == EXECUTE && input.len() >= 4)
            .then(|| u32::from_le_bytes(input[..4].try_into().unwrap()));
        match operation {
            DESCRIBE if handle == 0 && input.is_empty() => copy_output(DESCRIPTION, output)
                .map_err(|status| {
                    Refusal::new(operation, None, status, "describe", "output-capacity")
                }),
            PREPARE if handle == 0 => self.prepare(input, output),
            WORKSPACE => self.create_workspace(handle, input, output),
            EXECUTE => self.execute(handle, input, output),
            RELEASE if input.is_empty() => self.release(handle),
            _ => Err(Refusal::new(
                operation,
                selector,
                INVALID,
                "dispatch",
                "unknown-operation-or-handle",
            )),
        }
    }

    fn prepare(&mut self, input: &[u8], output: &mut [u8]) -> Result<usize, Refusal> {
        if self.plan.is_some() || self.workspace.is_some() {
            return Err(Refusal::new(
                PREPARE,
                None,
                BUSY,
                "prepare",
                "resource-already-live",
            ));
        }
        if output.len() < size_of::<u64>() {
            return Err(Refusal::new(
                PREPARE,
                None,
                CAPACITY,
                "prepare",
                "output-capacity",
            ));
        }
        if input.len() > MAX_SOURCE_BYTES {
            return Err(
                Refusal::new(PREPARE, None, CAPACITY, "parse", "SourceLimit")
                    .with_span(0, u32::try_from(input.len()).unwrap_or(u32::MAX), u32::MAX)
                    .with_bounds(input.len() as u64, MAX_SOURCE_BYTES as u64),
            );
        }
        let mut source = Vec::new();
        source
            .try_reserve_exact(input.len())
            .map_err(|_| Refusal::new(PREPARE, None, CAPACITY, "prepare", "source-reservation"))?;
        source.extend_from_slice(input);
        let mut frontend = FrontendWorkspace::new(FRONTEND_LIMITS).map_err(|_| {
            Refusal::new(PREPARE, None, CAPACITY, "prepare", "frontend-reservation")
        })?;
        let mut parsed = frontend.parse(&source).map_err(|failure| {
            let status = frontend_status(failure.code);
            Refusal::new(
                PREPARE,
                None,
                status,
                "parse",
                format!("{:?}", failure.code),
            )
            .with_span(failure.start, failure.end, failure.related)
            .with_diagnostic(rel_diagnostic::syntax(&source, failure).ok())
        })?;
        parsed.admit().map_err(|failure| {
            let status = frontend_status(failure.code);
            Refusal::new(
                PREPARE,
                None,
                status,
                "admit",
                format!("{:?}", failure.code),
            )
            .with_span(failure.start, failure.end, failure.related)
            .with_bounds(u64::from(failure.found), u64::from(failure.expected))
            .with_diagnostic(rel_diagnostic::semantic(&source, failure).ok())
        })?;
        parsed.lower_boolean().map_err(|failure| {
            let status = frontend_status(failure.code);
            Refusal::new(
                PREPARE,
                None,
                status,
                "lower",
                format!("{:?}", failure.code),
            )
            .with_span(failure.start, failure.end, failure.related)
            .with_bounds(u64::from(failure.found), u64::from(failure.limit))
            .with_diagnostic(rel_diagnostic::lowering(&source, failure).ok())
        })?;
        let rir_fingerprint = frontend.rir().fingerprint();
        let source_sha256: [u8; 32] = Sha256::digest(&source).into();
        let frontend_reserved_bytes = frontend.retained_bytes() as u64;
        let provider_base_bytes = frontend_reserved_bytes.saturating_add(source.len() as u64);
        if provider_base_bytes > MAX_PROVIDER_RESERVED_BYTES {
            return Err(Refusal::new(
                PREPARE,
                None,
                CAPACITY,
                "prepare",
                "frontend-reservation-limit",
            )
            .with_bounds(provider_base_bytes, MAX_PROVIDER_RESERVED_BYTES));
        }
        let plan = std::sync::Arc::new(PreparedPlan {
            source,
            source_sha256,
            rir_fingerprint,
            frontend_reserved_bytes,
            frontend,
        });
        let id = self.handle(PREPARE, None)?;
        self.plan = Some((id, plan));
        copy_output(&id.to_le_bytes(), output)
            .map_err(|status| Refusal::new(PREPARE, None, status, "prepare", "output-capacity"))
    }

    fn create_workspace(
        &mut self,
        plan_handle: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, Refusal> {
        if self.workspace.is_some() {
            return Err(Refusal::new(
                WORKSPACE,
                None,
                BUSY,
                "workspace",
                "workspace-already-live",
            ));
        }
        let (id, plan) = self.plan.as_ref().ok_or_else(|| {
            Refusal::new(WORKSPACE, None, STALE, "workspace", "plan-handle-stale")
        })?;
        if *id != plan_handle {
            return Err(Refusal::new(
                WORKSPACE,
                None,
                STALE,
                "workspace",
                "plan-handle-stale",
            ));
        }
        if output.len() < size_of::<u64>() {
            return Err(Refusal::new(
                WORKSPACE,
                None,
                CAPACITY,
                "workspace",
                "output-capacity",
            ));
        }
        let (max_rows, externals) = parse_workspace_request(input, plan)?;
        if max_rows == 0 || max_rows > MAX_ROWS {
            return Err(
                Refusal::new(WORKSPACE, None, CAPACITY, "workspace", "row-limit")
                    .with_bounds(u64::from(max_rows), u64::from(MAX_ROWS)),
            );
        }
        let expected_external_seeds =
            rel_stratified::external_seed_inventory(plan.frontend.rir(), &plan.source, &externals)
                .map_err(|error| evaluation_refusal(EVALUATE, error, &plan.source))?;
        let plan = std::sync::Arc::clone(plan);
        let id = self.handle(WORKSPACE, None)?;
        self.workspace = Some(WorkspaceRecord {
            handle: id,
            plan,
            max_rows,
            externals,
            expected_external_seeds,
            evaluated: None,
            pending_evidence: None,
        });
        copy_output(&id.to_le_bytes(), output)
            .map_err(|status| Refusal::new(WORKSPACE, None, status, "workspace", "output-capacity"))
    }

    fn execute(&mut self, handle: u64, input: &[u8], output: &mut [u8]) -> Result<usize, Refusal> {
        if input.len() < 4 {
            return Err(Refusal::new(
                EXECUTE,
                None,
                INVALID,
                "execute",
                "missing-selector",
            ));
        }
        let selector = u32::from_le_bytes(input[..4].try_into().unwrap());
        match selector {
            EVALUATE if input.len() == 4 => self.evaluate(handle, output),
            EVALUATE_CERTIFIED if input.len() == 4 => self.evaluate_certified(handle, output),
            VERIFY_EVIDENCE => self.verify(handle, &input[4..], output),
            LAST_REFUSAL if handle == 0 && input.len() == 4 => self.read_refusal(output),
            LAST_DIAGNOSTIC if handle == 0 && input.len() == 4 => self.read_diagnostic(output),
            RELATION_PAGE if input.len() == 16 => self.relation_page(handle, &input[4..], output),
            VALUE_PAGE if input.len() == 12 => self.value_page(handle, &input[4..], output),
            selector
                if matches!(
                    selector,
                    EVALUATE
                        | EVALUATE_CERTIFIED
                        | VERIFY_EVIDENCE
                        | LAST_REFUSAL
                        | LAST_DIAGNOSTIC
                        | RELATION_PAGE
                        | VALUE_PAGE
                ) =>
            {
                Err(Refusal::new(
                    EXECUTE,
                    Some(selector),
                    INVALID,
                    "execute",
                    "malformed-selector-payload-or-handle",
                ))
            }
            selector => Err(Refusal::new(
                EXECUTE,
                Some(selector),
                UNSUPPORTED,
                "execute",
                "unsupported-selector",
            )),
        }
    }

    fn evaluate(&mut self, handle: u64, output: &mut [u8]) -> Result<usize, Refusal> {
        let workspace = self.workspace.as_mut().ok_or_else(|| {
            Refusal::new(
                EXECUTE,
                Some(EVALUATE),
                STALE,
                "evaluate",
                "workspace-handle-stale",
            )
        })?;
        if workspace.handle != handle {
            return Err(Refusal::new(
                EXECUTE,
                Some(EVALUATE),
                STALE,
                "evaluate",
                "workspace-handle-stale",
            ));
        }
        if workspace.evaluated.is_none() {
            let options = EvaluateOptions {
                max_rows: workspace.max_rows,
                ..EvaluateOptions::default()
            };
            let (result, max_layer_workspace_bytes) =
                rel_stratified::evaluate_with_workspace_limit(
                    workspace.plan.frontend.rir(),
                    &workspace.plan.source,
                    &workspace.externals,
                    options,
                    demand_workspace_budget(&workspace.plan),
                )
                .map_err(|error| evaluation_refusal(EVALUATE, error, &workspace.plan.source))?;
            let result_sha256 = result_identity(
                &workspace.plan.source_sha256,
                workspace.plan.rir_fingerprint,
                &result,
            )
            .map_err(|_| {
                Refusal::new(
                    EXECUTE,
                    Some(EVALUATE),
                    INVALID,
                    "readout",
                    "invalid-result-shape",
                )
            })?;
            workspace.evaluated = Some(EvaluationCache {
                result,
                result_sha256,
                max_layer_workspace_bytes,
                frontend_reserved_bytes: workspace.plan.frontend_reserved_bytes,
            });
        }
        let workspace = self.workspace.as_ref().ok_or_else(|| {
            Refusal::new(
                EXECUTE,
                Some(EVALUATE),
                STALE,
                "evaluate",
                "workspace-handle-stale",
            )
        })?;
        let cache = workspace.evaluated.as_ref().ok_or_else(|| {
            Refusal::new(
                EXECUTE,
                Some(EVALUATE),
                STALE,
                "evaluate",
                "result-unavailable",
            )
        })?;
        let summary = make_summary(&workspace.plan, cache).map_err(|_| {
            Refusal::new(
                EXECUTE,
                Some(EVALUATE),
                INVALID,
                "readout",
                "invalid-result-shape",
            )
        })?;
        write_json(&summary, output, 65_536).map_err(|status| {
            Refusal::new(
                EXECUTE,
                Some(EVALUATE),
                status,
                "readout",
                "output-capacity",
            )
        })
    }

    fn evaluate_certified(&mut self, handle: u64, output: &mut [u8]) -> Result<usize, Refusal> {
        let workspace = self.workspace.as_mut().ok_or_else(|| {
            Refusal::new(
                EXECUTE,
                Some(EVALUATE_CERTIFIED),
                STALE,
                "certify",
                "workspace-handle-stale",
            )
        })?;
        if workspace.handle != handle {
            return Err(Refusal::new(
                EXECUTE,
                Some(EVALUATE_CERTIFIED),
                STALE,
                "certify",
                "workspace-handle-stale",
            ));
        }
        if let Some(bytes) = workspace.pending_evidence.as_ref() {
            if bytes.len() > output.len() {
                return Err(Refusal::new(
                    EXECUTE,
                    Some(EVALUATE_CERTIFIED),
                    CAPACITY,
                    "certify-output",
                    "artifact-output-capacity",
                )
                .with_bounds(bytes.len() as u64, output.len() as u64));
            }
            output[..bytes.len()].copy_from_slice(bytes);
            let written = bytes.len();
            workspace.pending_evidence = None;
            return Ok(written);
        }
        let options = EvaluateOptions {
            max_rows: workspace.max_rows,
            ..EvaluateOptions::default()
        };
        let (result, artifact, max_layer_workspace_bytes) =
            rel_stratified::evaluate_with_evidence_workspace_limit(
                workspace.plan.frontend.rir(),
                &workspace.plan.source,
                &workspace.externals,
                options,
                demand_workspace_budget(&workspace.plan),
            )
            .map_err(|error| {
                evaluation_refusal(EVALUATE_CERTIFIED, error, &workspace.plan.source)
            })?;
        if artifact.chain.external_seeds != workspace.expected_external_seeds {
            return Err(Refusal::new(
                EXECUTE,
                Some(EVALUATE_CERTIFIED),
                INVALID,
                "certify-binding",
                "seed-set-mismatch",
            ));
        }
        let result_sha256 = result_identity(
            &workspace.plan.source_sha256,
            workspace.plan.rir_fingerprint,
            &result,
        )
        .map_err(|_| {
            Refusal::new(
                EXECUTE,
                Some(EVALUATE_CERTIFIED),
                INVALID,
                "certify",
                "invalid-result-shape",
            )
        })?;
        workspace.evaluated = Some(EvaluationCache {
            result,
            result_sha256,
            max_layer_workspace_bytes,
            frontend_reserved_bytes: workspace.plan.frontend_reserved_bytes,
        });
        let bytes = encode_json(&artifact, MAX_ARTIFACT_BYTES).map_err(|status| {
            Refusal::new(
                EXECUTE,
                Some(EVALUATE_CERTIFIED),
                status,
                "certify-output",
                "artifact-encoding",
            )
        })?;
        if bytes.len() > output.len() {
            let needed = bytes.len();
            workspace.pending_evidence = Some(bytes);
            return Err(Refusal::new(
                EXECUTE,
                Some(EVALUATE_CERTIFIED),
                CAPACITY,
                "certify-output",
                "artifact-output-capacity",
            )
            .with_bounds(needed as u64, output.len() as u64));
        }
        output[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }

    fn verify(
        &self,
        handle: u64,
        artifact_bytes: &[u8],
        output: &mut [u8],
    ) -> Result<usize, Refusal> {
        if artifact_bytes.is_empty() || artifact_bytes.len() > MAX_ARTIFACT_BYTES {
            return Err(Refusal::new(
                EXECUTE,
                Some(VERIFY_EVIDENCE),
                CAPACITY,
                "verify",
                "artifact-size",
            )
            .with_bounds(artifact_bytes.len() as u64, MAX_ARTIFACT_BYTES as u64));
        }
        let plan = if handle == 0 {
            None
        } else {
            let workspace = self
                .workspace
                .as_ref()
                .filter(|workspace| workspace.handle == handle)
                .ok_or_else(|| {
                    Refusal::new(
                        EXECUTE,
                        Some(VERIFY_EVIDENCE),
                        STALE,
                        "verify",
                        "workspace-handle-stale",
                    )
                })?;
            Some(&workspace.plan)
        };
        let artifact =
            ergodis_rel_driver::rel_evidence_wire::decode(artifact_bytes, MAX_ARTIFACT_BYTES)
                .map_err(|error| {
                    Refusal::new(
                        EXECUTE,
                        Some(VERIFY_EVIDENCE),
                        INVALID,
                        "verify-decode",
                        "invalid-evidence-artifact",
                    )
                    .with_detail(error.to_string())
                })?;
        if let Some(plan) = plan {
            if artifact.chain.source_bytes != plan.source {
                return Err(Refusal::new(
                    EXECUTE,
                    Some(VERIFY_EVIDENCE),
                    INVALID,
                    "verify-source-binding",
                    "source-mismatch",
                ));
            }
            let workspace = self.workspace.as_ref().unwrap();
            if artifact.chain.external_seeds != workspace.expected_external_seeds {
                return Err(Refusal::new(
                    EXECUTE,
                    Some(VERIFY_EVIDENCE),
                    INVALID,
                    "verify-seed-binding",
                    "seed-set-mismatch",
                ));
            }
        }
        let verified =
            rel_evidence_verify::verify_artifact_with_budget(&artifact, MAX_VERIFY_WORKSPACE_BYTES)
                .map_err(|error| {
                    Refusal::new(
                        EXECUTE,
                        Some(VERIFY_EVIDENCE),
                        INVALID,
                        "verify",
                        "evidence-invalid",
                    )
                    .with_detail(error.to_string())
                })?;
        let source_sha256: [u8; 32] = Sha256::digest(&artifact.chain.source_bytes).into();
        let result_sha256 = result_identity_parts(
            &source_sha256,
            artifact.chain.rir_fingerprint,
            artifact.result.layers,
            artifact
                .result
                .readout
                .relations
                .iter()
                .map(|relation| relation.arity),
            &artifact.result.closure,
        )
        .map_err(|_| {
            Refusal::new(
                EXECUTE,
                Some(VERIFY_EVIDENCE),
                INVALID,
                "verify-result-binding",
                "invalid-evidence-result-shape",
            )
        })?;
        let artifact_sha256: [u8; 32] = Sha256::digest(artifact_bytes).into();
        let readout = VerificationReadout {
            schema: "rel-verification.v1",
            verified: true,
            artifact_sha256: hex_digest(&artifact_sha256),
            source_sha256: hex_digest(&source_sha256),
            result_sha256: hex_digest(&result_sha256),
            core_contract_identity: hex_digest(&ergodis_contract::implementation_identity()),
            core_checker_identity: hex_digest(&ergodis_verify::implementation_identity()),
            rel_verifier: REL_VERIFIER_LABEL,
            layers: verified.layers,
            source_relations: u32::try_from(verified.source_relations).unwrap_or(u32::MAX),
            complements: u32::try_from(verified.complements).unwrap_or(u32::MAX),
            comparisons: u32::try_from(verified.comparisons).unwrap_or(u32::MAX),
            aggregates: u32::try_from(verified.aggregates).unwrap_or(u32::MAX),
        };
        write_json(&readout, output, 65_536).map_err(|status| {
            Refusal::new(
                EXECUTE,
                Some(VERIFY_EVIDENCE),
                status,
                "verify-output",
                "output-capacity",
            )
        })
    }

    fn read_refusal(&self, output: &mut [u8]) -> Result<usize, Refusal> {
        let readout = RefusalReadout {
            schema: "rel-refusal-readout.v1",
            refusal: self.last_refusal.as_ref(),
        };
        write_json(&readout, output, MAX_REFUSAL_BYTES).map_err(|status| {
            Refusal::new(
                EXECUTE,
                Some(LAST_REFUSAL),
                status,
                "refusal-readout",
                "output-capacity",
            )
        })
    }

    fn read_diagnostic(&self, output: &mut [u8]) -> Result<usize, Refusal> {
        let diagnostic = self.last_diagnostic.as_ref().ok_or_else(|| {
            Refusal::new(
                EXECUTE,
                Some(LAST_DIAGNOSTIC),
                STALE,
                "diagnostic-readout",
                "diagnostic-unavailable",
            )
        })?;
        let bytes = diagnostic.encode().map_err(|_| {
            Refusal::new(
                EXECUTE,
                Some(LAST_DIAGNOSTIC),
                INVALID,
                "diagnostic-readout",
                "diagnostic-encoding",
            )
        })?;
        if bytes.len() > DIAGNOSTIC_READOUT_MAX_BYTES {
            return Err(Refusal::new(
                EXECUTE,
                Some(LAST_DIAGNOSTIC),
                CAPACITY,
                "diagnostic-readout",
                "diagnostic-capacity",
            ));
        }
        copy_output(&bytes, output).map_err(|status| {
            Refusal::new(
                EXECUTE,
                Some(LAST_DIAGNOSTIC),
                status,
                "diagnostic-readout",
                "output-capacity",
            )
        })
    }

    fn relation_page(
        &self,
        handle: u64,
        request: &[u8],
        output: &mut [u8],
    ) -> Result<usize, Refusal> {
        let workspace = self.checked_result_workspace(handle, RELATION_PAGE)?;
        let relation_id = read_u32(request, 0).unwrap();
        let offset = read_u32(request, 4).unwrap();
        let count = read_u32(request, 8).unwrap();
        if count > MAX_PAGE_ROWS {
            return Err(Refusal::new(
                EXECUTE,
                Some(RELATION_PAGE),
                CAPACITY,
                "relation-page",
                "page-count",
            )
            .with_bounds(u64::from(count), u64::from(MAX_PAGE_ROWS)));
        }
        let cache = workspace.evaluated.as_ref().unwrap();
        let relation = cache
            .result
            .readout()
            .relations
            .get(relation_id as usize)
            .ok_or_else(|| {
                Refusal::new(
                    EXECUTE,
                    Some(RELATION_PAGE),
                    INVALID,
                    "relation-page",
                    "relation-id",
                )
            })?;
        let width = usize::from(relation.arity).max(1);
        let flat = &cache.result.closure()[relation_id as usize];
        if flat.len() % width != 0 {
            return Err(Refusal::new(
                EXECUTE,
                Some(RELATION_PAGE),
                INVALID,
                "relation-page",
                "invalid-result-shape",
            ));
        }
        let row_count = u32::try_from(flat.len() / width).map_err(|_| {
            Refusal::new(
                EXECUTE,
                Some(RELATION_PAGE),
                CAPACITY,
                "relation-page",
                "row-count-range",
            )
        })?;
        let end = offset.checked_add(count).ok_or_else(|| {
            Refusal::new(
                EXECUTE,
                Some(RELATION_PAGE),
                CAPACITY,
                "relation-page",
                "page-range-overflow",
            )
        })?;
        if end > row_count {
            return Err(Refusal::new(
                EXECUTE,
                Some(RELATION_PAGE),
                INVALID,
                "relation-page",
                "page-out-of-range",
            )
            .with_bounds(u64::from(end), u64::from(row_count)));
        }
        let tuple_values = usize::from(relation.arity)
            .checked_mul(count as usize)
            .ok_or_else(|| {
                Refusal::new(
                    EXECUTE,
                    Some(RELATION_PAGE),
                    CAPACITY,
                    "relation-page",
                    "page-shape-overflow",
                )
            })?;
        let tuple_bytes = tuple_values
            .checked_mul(std::mem::size_of::<u32>())
            .ok_or_else(|| {
                Refusal::new(
                    EXECUTE,
                    Some(RELATION_PAGE),
                    CAPACITY,
                    "relation-page",
                    "page-shape-overflow",
                )
            })?;
        if tuple_bytes > MAX_OUTPUT_PAGE_BYTES {
            return Err(Refusal::new(
                EXECUTE,
                Some(RELATION_PAGE),
                CAPACITY,
                "relation-page",
                "page-shape-capacity",
            )
            .with_bounds(tuple_bytes as u64, MAX_OUTPUT_PAGE_BYTES as u64));
        }
        let start = (offset as usize) * width;
        let stop = (end as usize) * width;
        let mut tuples = Vec::new();
        tuples.try_reserve_exact(count as usize).map_err(|_| {
            Refusal::new(
                EXECUTE,
                Some(RELATION_PAGE),
                CAPACITY,
                "relation-page",
                "page-reservation",
            )
        })?;
        for row in flat[start..stop].chunks_exact(width) {
            let mut tuple = Vec::new();
            tuple
                .try_reserve_exact(usize::from(relation.arity))
                .map_err(|_| {
                    Refusal::new(
                        EXECUTE,
                        Some(RELATION_PAGE),
                        CAPACITY,
                        "relation-page",
                        "page-reservation",
                    )
                })?;
            tuple.extend_from_slice(&row[..usize::from(relation.arity)]);
            tuples.push(tuple);
        }
        let result_sha256 = hex_digest(&cache.result_sha256);
        let page = RelationPage {
            schema: "rel-relation-page.v1",
            result_sha256: &result_sha256,
            relation: relation_id,
            name: &relation.name,
            source: &relation.source,
            arity: relation.arity,
            auxiliary: relation.auxiliary,
            input: relation.input,
            stratum: relation.stratum,
            columns: &relation.columns,
            offset,
            total_rows: row_count,
            tuples,
        };
        write_json(&page, output, MAX_OUTPUT_PAGE_BYTES).map_err(|status| {
            Refusal::new(
                EXECUTE,
                Some(RELATION_PAGE),
                status,
                "relation-page",
                "output-capacity",
            )
        })
    }

    fn value_page(&self, handle: u64, request: &[u8], output: &mut [u8]) -> Result<usize, Refusal> {
        let workspace = self.checked_result_workspace(handle, VALUE_PAGE)?;
        let offset = read_u32(request, 0).unwrap();
        let count = read_u32(request, 4).unwrap();
        if count > MAX_PAGE_ROWS {
            return Err(Refusal::new(
                EXECUTE,
                Some(VALUE_PAGE),
                CAPACITY,
                "value-page",
                "page-count",
            )
            .with_bounds(u64::from(count), u64::from(MAX_PAGE_ROWS)));
        }
        let cache = workspace.evaluated.as_ref().unwrap();
        let values = &cache.result.readout().values;
        let total = u32::try_from(values.len()).map_err(|_| {
            Refusal::new(
                EXECUTE,
                Some(VALUE_PAGE),
                CAPACITY,
                "value-page",
                "dictionary-range",
            )
        })?;
        let end = offset.checked_add(count).ok_or_else(|| {
            Refusal::new(
                EXECUTE,
                Some(VALUE_PAGE),
                CAPACITY,
                "value-page",
                "page-range-overflow",
            )
        })?;
        if end > total {
            return Err(Refusal::new(
                EXECUTE,
                Some(VALUE_PAGE),
                INVALID,
                "value-page",
                "page-out-of-range",
            )
            .with_bounds(u64::from(end), u64::from(total)));
        }
        let selected = &values[offset as usize..end as usize];
        let result_sha256 = hex_digest(&cache.result_sha256);
        let page = ValuePage {
            schema: "rel-value-page.v1",
            result_sha256: &result_sha256,
            offset,
            total_values: total,
            values: selected
                .iter()
                .map(|value| ValueEntry {
                    id: value.id,
                    kind: value.kind,
                    text: &value.text,
                })
                .collect(),
        };
        write_json(&page, output, MAX_OUTPUT_PAGE_BYTES).map_err(|status| {
            Refusal::new(
                EXECUTE,
                Some(VALUE_PAGE),
                status,
                "value-page",
                "output-capacity",
            )
        })
    }

    fn checked_result_workspace(
        &self,
        handle: u64,
        selector: u32,
    ) -> Result<&WorkspaceRecord, Refusal> {
        let workspace = self.workspace.as_ref().ok_or_else(|| {
            Refusal::new(
                EXECUTE,
                Some(selector),
                STALE,
                "readout",
                "workspace-handle-stale",
            )
        })?;
        if workspace.handle != handle {
            return Err(Refusal::new(
                EXECUTE,
                Some(selector),
                STALE,
                "readout",
                "workspace-handle-stale",
            ));
        }
        if workspace.evaluated.is_none() {
            return Err(Refusal::new(
                EXECUTE,
                Some(selector),
                STALE,
                "readout",
                "evaluation-not-complete",
            ));
        }
        Ok(workspace)
    }

    fn release(&mut self, handle: u64) -> Result<usize, Refusal> {
        if self
            .workspace
            .as_ref()
            .is_some_and(|workspace| workspace.handle == handle)
        {
            self.workspace = None;
            return Ok(0);
        }
        if self.plan.as_ref().is_some_and(|(id, _)| *id == handle) {
            if self.workspace.is_some() {
                return Err(Refusal::new(
                    RELEASE,
                    None,
                    BUSY,
                    "release",
                    "workspace-still-live",
                ));
            }
            self.plan = None;
            return Ok(0);
        }
        Err(Refusal::new(
            RELEASE,
            None,
            STALE,
            "release",
            "handle-stale",
        ))
    }
}

// Keep workspace-request rejections in the same inline structured form.
#[allow(clippy::result_large_err)]
fn parse_workspace_request(
    input: &[u8],
    plan: &PreparedPlan,
) -> Result<(u32, ExternalSeeds), Refusal> {
    let (max_rows, requested_externals) = if input.is_empty() {
        (DEFAULT_MAX_ROWS, Vec::new())
    } else if input.len() == 4 {
        (u32::from_le_bytes(input.try_into().unwrap()), Vec::new())
    } else {
        if input.len() > MAX_WORKSPACE_REQUEST_BYTES {
            return Err(
                Refusal::new(WORKSPACE, None, CAPACITY, "workspace", "request-size")
                    .with_bounds(input.len() as u64, MAX_WORKSPACE_REQUEST_BYTES as u64),
            );
        }
        let request: WorkspaceRequest = serde_json::from_slice(input).map_err(|error| {
            Refusal::new(
                WORKSPACE,
                None,
                INVALID,
                "workspace",
                "invalid-request-json",
            )
            .with_detail(error.to_string())
        })?;
        if request.version != 1 {
            return Err(Refusal::new(
                WORKSPACE,
                None,
                INVALID,
                "workspace",
                "unsupported-request-version",
            )
            .with_bounds(u64::from(request.version), 1));
        }
        (request.max_rows, request.externals)
    };

    if requested_externals.len() > MAX_EXTERNAL_RELATIONS {
        return Err(Refusal::new(
            WORKSPACE,
            None,
            CAPACITY,
            "workspace-seeds",
            "external-relation-count",
        )
        .with_bounds(
            requested_externals.len() as u64,
            MAX_EXTERNAL_RELATIONS as u64,
        ));
    }
    let readout = rel_lowering::readout_of(plan.frontend.rir(), &plan.source);
    let mut external_map = BTreeMap::<String, Vec<Vec<u32>>>::new();
    let mut total_rows = 0usize;
    for external in requested_externals {
        if external.relation.is_empty() || external.relation.len() > 1024 {
            return Err(Refusal::new(
                WORKSPACE,
                None,
                INVALID,
                "workspace-seeds",
                "external-relation-name",
            ));
        }
        let relation = match unique_source_relation(&readout, &external.relation) {
            Ok(relation) => relation,
            Err(SourceRelationIssue::Unknown) => {
                return Err(Refusal::new(
                    WORKSPACE,
                    None,
                    INVALID,
                    "workspace-seeds",
                    "unknown-external-relation",
                )
                .with_detail(external.relation));
            }
            Err(SourceRelationIssue::Ambiguous) => {
                return Err(Refusal::new(
                    WORKSPACE,
                    None,
                    INVALID,
                    "workspace-seeds",
                    "ambiguous-external-relation",
                )
                .with_detail(external.relation));
            }
        };
        if !relation.input || relation.auxiliary {
            return Err(Refusal::new(
                WORKSPACE,
                None,
                INVALID,
                "workspace-seeds",
                "external-relation-not-input",
            )
            .with_detail(external.relation));
        }
        if external_map.contains_key(&external.relation) {
            return Err(Refusal::new(
                WORKSPACE,
                None,
                INVALID,
                "workspace-seeds",
                "duplicate-external-relation",
            )
            .with_detail(external.relation));
        }
        total_rows = total_rows.checked_add(external.rows.len()).ok_or_else(|| {
            Refusal::new(
                WORKSPACE,
                None,
                CAPACITY,
                "workspace-seeds",
                "external-row-count-overflow",
            )
        })?;
        if total_rows > MAX_EXTERNAL_ROWS {
            return Err(Refusal::new(
                WORKSPACE,
                None,
                CAPACITY,
                "workspace-seeds",
                "external-row-count",
            )
            .with_bounds(total_rows as u64, MAX_EXTERNAL_ROWS as u64));
        }
        let width = usize::from(relation.arity).max(1);
        let mut tuples = Vec::new();
        tuples.try_reserve_exact(external.rows.len()).map_err(|_| {
            Refusal::new(
                WORKSPACE,
                None,
                CAPACITY,
                "workspace-seeds",
                "external-row-reservation",
            )
        })?;
        for (row_index, row) in external.rows.into_iter().enumerate() {
            if row.len() != width {
                return Err(Refusal::new(
                    WORKSPACE,
                    None,
                    INVALID,
                    "workspace-seeds",
                    "external-row-arity",
                )
                .with_span(row_index as u32, row_index as u32, u32::MAX)
                .with_bounds(row.len() as u64, width as u64));
            }
            let mut tuple = Vec::new();
            tuple.try_reserve_exact(width).map_err(|_| {
                Refusal::new(
                    WORKSPACE,
                    None,
                    CAPACITY,
                    "workspace-seeds",
                    "external-tuple-reservation",
                )
            })?;
            for value in row {
                let Some(entry) = readout
                    .values
                    .iter()
                    .find(|entry| entry.kind == value.kind && entry.text == value.text)
                else {
                    return Err(Refusal::new(
                        WORKSPACE,
                        None,
                        INVALID,
                        "workspace-seeds",
                        "unknown-dictionary-value",
                    )
                    .with_detail(format!("kind {} value {}", value.kind, value.text)));
                };
                tuple.push(entry.id);
            }
            tuples.push(tuple);
        }
        external_map.insert(external.relation, tuples);
    }

    Ok((max_rows, external_map.into_iter().collect()))
}

fn frontend_status(code: ErrorCode) -> u32 {
    if matches!(
        code,
        ErrorCode::SourceLimit
            | ErrorCode::TokenCapacity
            | ErrorCode::NodeCapacity
            | ErrorCode::DepthCapacity
            | ErrorCode::SymbolCapacity
            | ErrorCode::BackendBudget
            | ErrorCode::DisjunctionBound
    ) {
        CAPACITY
    } else {
        INVALID
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SourceRelationIssue {
    Unknown,
    Ambiguous,
}

fn unique_source_relation<'a>(
    readout: &'a rel_lowering::Readout,
    source: &str,
) -> Result<&'a rel_lowering::RelationReadout, SourceRelationIssue> {
    let mut matches = readout
        .relations
        .iter()
        .filter(|relation| relation.source == source);
    let Some(relation) = matches.next() else {
        return Err(SourceRelationIssue::Unknown);
    };
    if matches.next().is_some() {
        Err(SourceRelationIssue::Ambiguous)
    } else {
        Ok(relation)
    }
}

fn demand_workspace_budget(plan: &PreparedPlan) -> u64 {
    MAX_PROVIDER_RESERVED_BYTES.saturating_sub(
        plan.frontend_reserved_bytes
            .saturating_add(plan.source.len() as u64),
    )
}

fn evaluation_refusal(selector: u32, error: rel_stratified::Error, source: &[u8]) -> Refusal {
    let diagnostic = rel_diagnostic::stratified(source, &error).ok();
    let refusal = match error {
        rel_stratified::Error::WorkspaceLimit {
            layer,
            requested_bytes,
            limit_bytes,
        } => Refusal::new(
            EXECUTE,
            Some(selector),
            CAPACITY,
            "demand-workspace",
            "workspace-byte-limit",
        )
        .with_layer(layer)
        .with_bounds(requested_bytes, limit_bytes),
        rel_stratified::Error::RouteBudget {
            layer,
            failure,
            projected,
            limit,
        } => Refusal::new(
            EXECUTE,
            Some(selector),
            CAPACITY,
            "layer-materialization",
            "tuple-limit",
        )
        .with_layer(layer)
        .with_span(failure.start, failure.end, failure.related)
        .with_bounds(projected, limit),
        rel_stratified::Error::LayerRefusal {
            layer,
            relation,
            source_span,
            refusal,
            ..
        } => Refusal::new(
            EXECUTE,
            Some(selector),
            CAPACITY,
            "datalog-budget",
            "layer-refusal",
        )
        .with_layer(layer)
        .with_relation(relation)
        .with_source_span(source_span)
        .with_budget(refusal),
        rel_stratified::Error::Core(CoreError::DatalogBudget(refusal)) => Refusal::new(
            EXECUTE,
            Some(selector),
            CAPACITY,
            "datalog-budget",
            "workspace-refusal",
        )
        .with_budget(refusal),
        other => Refusal::new(
            EXECUTE,
            Some(selector),
            INVALID,
            "evaluate",
            "rel-driver-refused",
        )
        .with_detail(format!("{other:?}")),
    };
    refusal.with_diagnostic(diagnostic)
}

fn result_identity(
    source_sha256: &[u8; 32],
    rir_fingerprint: u64,
    result: &Stratified,
) -> Result<[u8; 32], ()> {
    if result.readout().relations.len() != result.closure().len() {
        return Err(());
    }
    result_identity_parts(
        source_sha256,
        rir_fingerprint,
        result.layers(),
        result
            .readout()
            .relations
            .iter()
            .map(|relation| relation.arity),
        result.closure(),
    )
}

fn result_identity_parts(
    source_sha256: &[u8; 32],
    rir_fingerprint: u64,
    layers: u32,
    relation_arities: impl IntoIterator<Item = u8>,
    closure: &[Vec<u32>],
) -> Result<[u8; 32], ()> {
    let mut relation_arities = relation_arities.into_iter();
    let mut digest = Sha256::new();
    digest.update(b"ergodis-rel-result-v1\0");
    digest.update(source_sha256);
    digest.update(rir_fingerprint.to_le_bytes());
    digest.update(layers.to_le_bytes());
    for (index, rows) in closure.iter().enumerate() {
        let arity = relation_arities.next().ok_or(())?;
        let width = usize::from(arity).max(1);
        if rows.len() % width != 0 {
            return Err(());
        }
        digest.update((index as u32).to_le_bytes());
        digest.update([arity]);
        digest.update(((rows.len() / width) as u64).to_le_bytes());
        for value in rows {
            digest.update(value.to_le_bytes());
        }
    }
    if relation_arities.next().is_some() {
        return Err(());
    }
    Ok(digest.finalize().into())
}

fn make_summary(plan: &PreparedPlan, cache: &EvaluationCache) -> Result<ResultSummary, ()> {
    if cache.result.readout().relations.len() != cache.result.closure().len() {
        return Err(());
    }
    let mut relation_rows = Vec::new();
    relation_rows
        .try_reserve_exact(cache.result.readout().relations.len())
        .map_err(|_| ())?;
    let mut total_rows = 0u64;
    for (relation, rows) in cache
        .result
        .readout()
        .relations
        .iter()
        .zip(cache.result.closure())
    {
        let width = usize::from(relation.arity).max(1);
        if rows.len() % width != 0 {
            return Err(());
        }
        let count = u32::try_from(rows.len() / width).map_err(|_| ())?;
        relation_rows.push(count);
        total_rows = total_rows.saturating_add(u64::from(count));
    }
    Ok(ResultSummary {
        schema: "rel-evaluation-summary.v1",
        source_sha256: hex_digest(&plan.source_sha256),
        result_sha256: hex_digest(&cache.result_sha256),
        rir_fingerprint: plan.rir_fingerprint,
        layers: cache.result.layers(),
        relations: u32::try_from(cache.result.readout().relations.len()).map_err(|_| ())?,
        dictionary: cache.result.dictionary(),
        total_rows,
        relation_rows,
        filter_facts: cache.result.filter_facts(),
        aggregate_facts: cache.result.aggregate_facts(),
        complement_facts: cache.result.complement_facts(),
        max_layer_workspace_bytes: cache.max_layer_workspace_bytes,
        frontend_reserved_bytes: cache.frontend_reserved_bytes,
    })
}

fn read_u32(input: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let bytes = input.get(offset..end)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn hex_digest(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(64);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 15) as usize] as char);
    }
    output
}

struct CappedJson {
    bytes: Vec<u8>,
    limit: usize,
    exceeded: bool,
    allocation_failed: bool,
}

impl Write for CappedJson {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let Some(next) = self.bytes.len().checked_add(buffer.len()) else {
            self.exceeded = true;
            return Err(io::Error::other("JSON output limit"));
        };
        if next > self.limit {
            self.exceeded = true;
            return Err(io::Error::other("JSON output limit"));
        }
        if self.bytes.try_reserve(buffer.len()).is_err() {
            self.allocation_failed = true;
            return Err(io::Error::other("JSON allocation"));
        }
        self.bytes.extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn write_json<T: Serialize>(value: &T, output: &mut [u8], limit: usize) -> Result<usize, u32> {
    let bytes = encode_json(value, limit)?;
    if bytes.len() > output.len() {
        return Err(CAPACITY);
    }
    let length = bytes.len();
    output[..length].copy_from_slice(&bytes);
    Ok(length)
}

fn encode_json<T: Serialize>(value: &T, limit: usize) -> Result<Vec<u8>, u32> {
    let mut writer = CappedJson {
        bytes: Vec::new(),
        limit,
        exceeded: false,
        allocation_failed: false,
    };
    if serde_json::to_writer(&mut writer, value).is_err() {
        return Err(if writer.exceeded || writer.allocation_failed {
            CAPACITY
        } else {
            INVALID
        });
    }
    Ok(writer.bytes)
}

fn copy_output(bytes: &[u8], output: &mut [u8]) -> Result<usize, u32> {
    if bytes.len() > output.len() {
        return Err(CAPACITY);
    }
    output[..bytes.len()].copy_from_slice(bytes);
    Ok(bytes.len())
}

impl ergodis_modules::guest::Module for Instance {
    const MAX_INPUT_BYTES: usize = usize::MAX;
    const MAX_OUTPUT_BYTES: usize = usize::MAX;
    const MAX_ALLOCATION_BYTES: usize = MAX_OUTPUT_BYTES;

    fn new(nonce: u32) -> Self {
        Instance::new(nonce)
    }

    fn call(
        &mut self,
        operation: u32,
        handle: u64,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<usize, u32> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Instance::call(self, operation, handle, input, output)
        }))
        .unwrap_or(Err(ergodis_modules::INVALID))
    }
}

ergodis_modules::export_guest!(Instance);

#[cfg(test)]
mod tests;
