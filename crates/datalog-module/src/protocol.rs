use crate::refusal::{Fault, RefusalRecord, REFUSAL_SCHEMA};
use crate::{Instance, DEFAULT_MAX_ROWS, MAX_WORKSPACE_RESERVATION_BYTES};
use crate::{
    CERTIFICATE_ENVELOPE_HEADROOM_BYTES, MAX_JSON_CERTIFICATE_BYTES, MAX_PREPARED_SOURCE_BYTES,
    MAX_REQUESTED_ROWS, MAX_ROUND_BLOCK_CERTIFICATE_BYTES, MAX_VERIFY_INPUT_BYTES,
    PREPARED_REQUEST_SCHEMA, PREPARE_REQUEST_HEADROOM_BYTES, PREPARE_REQUEST_SCHEMA,
};
use ergodis_contract::{
    datalog::{BudgetBound, BudgetKnob, BudgetObject, BudgetRefusal, BudgetUnit, SourceForm},
    derivation::{DerivationCertificate, DERIVATION_SCHEMA},
    ranked::{
        RankedCertificate, RankedRunsCertificate, RANKED_ROUND_BLOCKS_SCHEMA, RANKED_RUNS_SCHEMA,
        RANKED_SCHEMA,
    },
    rule_contract::{self, Error},
};
use ergodis_modules::{DESCRIBE, EXECUTE, PREPARE, RELEASE, WORKSPACE};
use ergodis_rules::demand::{Demand, DemandWorkspace, Evaluation};
use ergodis_verify::{datalog_record, derivation, ranked};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io::{self, Write};
use std::sync::Arc;

const EVALUATE_SUMMARY: u32 = 0;
const RELATION_PAGE: u32 = 1;
const DERIVATION_CERTIFICATE: u32 = 2;
const RANKED_CERTIFICATE: u32 = 3;
const RANKED_RUNS_CERTIFICATE: u32 = 4;
const RANKED_ROUND_BLOCKS: u32 = 5;
const CHECK_CERTIFICATE: u32 = 6;
pub(crate) const LAST_REFUSAL: u32 = 7;
const REPLAY_RECORD: u32 = 8;
pub(crate) const LAST_DIAGNOSTIC: u32 = 9;
const CHECKED_REPAIR: u32 = 10;

const MAX_PAGE_ROWS: u32 = 256;
const MAX_CHECK_DIRECT_ENTRIES: u64 = 1 << 16;

/// A prepared plan and what its checker re-admits: the wire program the
/// plan holds, or the prepared encoding the plan was built from.
pub(crate) struct ProgramPlan {
    pub demand: Demand,
    pub encoding: Option<Box<[u8]>>,
}

impl ProgramPlan {
    fn source(&self) -> Result<datalog_record::Source<'_>, Fault> {
        match (self.demand.source(), self.encoding.as_deref()) {
            (SourceForm::Wire(program), None) => Ok(datalog_record::Source::Wire(program)),
            (SourceForm::Prepared, Some(bytes)) => Ok(datalog_record::Source::Prepared(bytes)),
            _ => Err(Fault::protocol("plan_source_form")),
        }
    }
}

pub(crate) struct WorkspaceHandle {
    pub plan: Arc<ProgramPlan>,
    pub workspace: DemandWorkspace,
    pub evaluation: Option<Evaluation>,
    pub reserved_bytes: u64,
}

pub(crate) enum Object {
    Plan(Arc<ProgramPlan>),
    Workspace(WorkspaceHandle),
}

pub(crate) struct CallOutput {
    pub bytes: Vec<u8>,
    pub consume_last_refusal: bool,
    pub diagnostic_effect: DiagnosticEffect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiagnosticEffect {
    Clear,
    Preserve,
    Consume,
}

impl CallOutput {
    fn bytes(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            consume_last_refusal: false,
            diagnostic_effect: DiagnosticEffect::Clear,
        }
    }

    fn empty() -> Self {
        Self::bytes(Vec::new())
    }

    fn consuming_refusal(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            consume_last_refusal: true,
            diagnostic_effect: DiagnosticEffect::Preserve,
        }
    }

    fn consuming_diagnostic(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            consume_last_refusal: false,
            diagnostic_effect: DiagnosticEffect::Consume,
        }
    }
}

#[derive(Serialize)]
struct EvaluationSummary<'a> {
    schema: &'static str,
    source_id: [u8; 32],
    rounds: u32,
    derived: u32,
    probes: u64,
    lookups: u64,
    candidates: u64,
    relations: Vec<RelationSummary<'a>>,
}

#[derive(Serialize)]
struct RelationSummary<'a> {
    index: u32,
    name: &'a str,
    arity: u8,
    input: bool,
    tuples: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PageRequest {
    relation: u32,
    start: u32,
    count: u32,
}

#[derive(Serialize)]
struct RelationPage {
    schema: &'static str,
    relation: u32,
    arity: u8,
    start: u32,
    total: u32,
    tuples: Vec<Vec<u32>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckRequest {
    format: String,
    certificate: serde_json::Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplayRequest {
    format: String,
    record: datalog_record::VerificationRecord,
    certificate: serde_json::Value,
}

#[derive(Serialize)]
struct LastRefusalReadout<'a> {
    schema: &'static str,
    refusal: Option<&'a RefusalRecord>,
}

#[derive(Serialize)]
struct ReplayReadout<'a> {
    schema: &'static str,
    confirmed: bool,
    record: &'a datalog_record::VerificationRecord,
}

pub(crate) fn dispatch(
    instance: &mut Instance,
    operation: u32,
    handle: u64,
    input: &[u8],
) -> Result<CallOutput, Fault> {
    match operation {
        DESCRIBE => describe(handle, input),
        PREPARE => prepare(instance, handle, input),
        WORKSPACE => workspace(instance, handle, input),
        EXECUTE => execute(instance, handle, input),
        RELEASE => release(instance, handle, input),
        _ => Err(Fault::unsupported("unsupported_operation")),
    }
}

fn describe(handle: u64, input: &[u8]) -> Result<CallOutput, Fault> {
    require_zero_handle(handle)?;
    require_empty(input)?;
    Ok(CallOutput::bytes(crate::DESCRIPTOR.to_vec()))
}

/// Only the `schema` member, read to tell a prepare request from a program.
#[derive(Deserialize)]
struct SchemaPeek<'a> {
    #[serde(borrow, default)]
    schema: Option<std::borrow::Cow<'a, str>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrepareRequest<'a> {
    #[serde(borrow)]
    schema: std::borrow::Cow<'a, str>,
    max_rows: u32,
    #[serde(borrow)]
    program: &'a serde_json::value::RawValue,
}

fn program_bytes_fault(observed: usize) -> Fault {
    Fault::capacity(
        "program_json_bytes",
        rule_contract::MAX_BYTES as u64,
        observed as u64,
    )
}

/// The source a PREPARE input carries, in the form its checker re-admits.
enum PrepareSource<'a> {
    /// Program JSON under the Datalog schema.
    Wire(&'a [u8]),
    /// The canonical encoding of a prepared source.
    Prepared(&'a [u8]),
}

fn max_rows_fault(max_rows: u32) -> Option<Fault> {
    if max_rows != 0 && max_rows <= MAX_REQUESTED_ROWS {
        return None;
    }
    Some(Fault::from_contract(Error::DatalogBudget(BudgetRefusal {
        bound: BudgetBound::MaxRows,
        object: BudgetObject::Program,
        limit: Some(u64::from(if max_rows == 0 {
            1
        } else {
            MAX_REQUESTED_ROWS
        })),
        observed: u64::from(max_rows),
        unit: BudgetUnit::Rows,
        round: None,
        knob: Some(BudgetKnob::MaxRows),
    })))
}

/// The encoding and row bound of a prepared request, which is the
/// [`PREPARED_REQUEST_SCHEMA`] tag, a zero byte, `max_rows` as a
/// little-endian `u32`, then the canonical encoding of a prepared source.
/// `None` when the input does not start with the tag.
fn prepared_request(input: &[u8]) -> Option<Result<(&[u8], u32), Fault>> {
    let rest = input.strip_prefix(PREPARED_REQUEST_SCHEMA.as_bytes())?;
    let parsed = (|| {
        let Some((&0, rest)) = rest.split_first() else {
            return Err(Fault::protocol("prepared_request"));
        };
        let Some((max_rows, encoding)) = rest.split_first_chunk::<4>() else {
            return Err(Fault::protocol("prepared_request"));
        };
        if encoding.len() > MAX_PREPARED_SOURCE_BYTES {
            return Err(Fault::capacity(
                "prepared_source_bytes",
                MAX_PREPARED_SOURCE_BYTES as u64,
                encoding.len() as u64,
            ));
        }
        let max_rows = u32::from_le_bytes(*max_rows);
        if let Some(fault) = max_rows_fault(max_rows) {
            return Err(fault);
        }
        Ok((encoding, max_rows))
    })();
    Some(parsed)
}

/// The source and per-relation row bound of a PREPARE input: a prepared
/// request; a bare program, bound to [`DEFAULT_MAX_ROWS`]; or a prepare
/// request whose embedded program meets the same byte limit.
fn prepare_input(input: &[u8]) -> Result<(PrepareSource<'_>, u32), Fault> {
    if let Some(prepared) = prepared_request(input) {
        let (encoding, max_rows) = prepared?;
        return Ok((PrepareSource::Prepared(encoding), max_rows));
    }
    let (program, max_rows) = wire_prepare_input(input)?;
    Ok((PrepareSource::Wire(program), max_rows))
}

fn wire_prepare_input(input: &[u8]) -> Result<(&[u8], u32), Fault> {
    if input.len() > rule_contract::MAX_BYTES + PREPARE_REQUEST_HEADROOM_BYTES {
        return Err(program_bytes_fault(input.len()));
    }
    let envelope = serde_json::from_slice::<SchemaPeek>(input)
        .ok()
        .and_then(|peek| peek.schema)
        .is_some_and(|schema| schema == PREPARE_REQUEST_SCHEMA);
    if !envelope {
        if input.len() > rule_contract::MAX_BYTES {
            return Err(program_bytes_fault(input.len()));
        }
        return Ok((input, DEFAULT_MAX_ROWS));
    }
    let request: PrepareRequest =
        serde_json::from_slice(input).map_err(|_| Fault::protocol("prepare_request"))?;
    if request.schema != PREPARE_REQUEST_SCHEMA {
        return Err(Fault::protocol("prepare_request"));
    }
    let program = request.program.get().as_bytes();
    if program.len() > rule_contract::MAX_BYTES {
        return Err(program_bytes_fault(program.len()));
    }
    if let Some(fault) = max_rows_fault(request.max_rows) {
        return Err(fault);
    }
    Ok((program, request.max_rows))
}

fn prepare(instance: &mut Instance, handle: u64, input: &[u8]) -> Result<CallOutput, Fault> {
    require_zero_handle(handle)?;
    let (source, max_rows) = prepare_input(input)?;
    let plan = match source {
        PrepareSource::Wire(program) => {
            let program = rule_contract::decode_program(program).map_err(Fault::from_contract)?;
            let demand = Demand::builder(program)
                .max_rows(max_rows)
                .build()
                .map_err(Fault::from_contract)?;
            ProgramPlan {
                demand,
                encoding: None,
            }
        }
        PrepareSource::Prepared(bytes) => {
            let demand = Demand::encoded_builder(bytes)
                .max_rows(max_rows)
                .build()
                .map_err(Fault::from_contract)?;
            let mut encoding = Vec::new();
            encoding.try_reserve_exact(bytes.len()).map_err(|_| {
                Fault::capacity_unknown("prepared_source_reservation_bytes", bytes.len() as u64)
            })?;
            encoding.extend_from_slice(bytes);
            ProgramPlan {
                demand,
                encoding: Some(encoding.into_boxed_slice()),
            }
        }
    };
    let plan = Arc::new(plan);
    let handle = instance.insert(Object::Plan(plan))?;
    Ok(CallOutput::bytes(handle.to_le_bytes().to_vec()))
}

fn workspace(instance: &mut Instance, handle: u64, input: &[u8]) -> Result<CallOutput, Fault> {
    require_empty(input)?;
    let index = instance.slot_index(handle)?;
    let plan = match instance.entries[index].object.as_ref() {
        Some(Object::Plan(plan)) => Arc::clone(plan),
        Some(Object::Workspace(_)) => {
            return Err(Fault::protocol("workspace_requires_plan_handle"))
        }
        None => return Err(Fault::stale_handle(handle)),
    };
    let requested = plan.demand.workspace_bytes();
    let projected = instance
        .workspace_reservation_bytes
        .checked_add(requested)
        .ok_or_else(|| workspace_budget(u64::MAX))?;
    if projected > MAX_WORKSPACE_RESERVATION_BYTES {
        return Err(workspace_budget(projected));
    }
    let workspace = plan.demand.workspace().map_err(Fault::from_contract)?;
    let object = Object::Workspace(WorkspaceHandle {
        plan,
        workspace,
        evaluation: None,
        reserved_bytes: requested,
    });
    let workspace_handle = instance.insert(object)?;
    instance.workspace_reservation_bytes = projected;
    Ok(CallOutput::bytes(workspace_handle.to_le_bytes().to_vec()))
}

fn workspace_budget(observed: u64) -> Fault {
    Fault::datalog_budget(
        BudgetBound::WorkspaceBytes,
        observed,
        MAX_WORKSPACE_RESERVATION_BYTES,
        BudgetUnit::Bytes,
        Some(BudgetKnob::MaxRows),
    )
}

fn release(instance: &mut Instance, handle: u64, input: &[u8]) -> Result<CallOutput, Fault> {
    require_empty(input)?;
    instance.release(handle)?;
    Ok(CallOutput::empty())
}

fn execute(instance: &mut Instance, handle: u64, input: &[u8]) -> Result<CallOutput, Fault> {
    if input.len() < 4 {
        return Err(Fault::protocol("missing_execute_selector"));
    }
    let selector = u32::from_le_bytes([input[0], input[1], input[2], input[3]]);
    let body = &input[4..];
    if matches!(selector, CHECK_CERTIFICATE | REPLAY_RECORD | CHECKED_REPAIR) {
        enforce_verification_body_cap(body.len())?;
    }
    match selector {
        EVALUATE_SUMMARY => evaluate(instance, handle, body),
        RELATION_PAGE => relation_page(instance, handle, body),
        DERIVATION_CERTIFICATE => derivation_certificate(instance, handle, body),
        RANKED_CERTIFICATE => ranked_certificate(instance, handle, body),
        RANKED_RUNS_CERTIFICATE => ranked_runs_certificate(instance, handle, body),
        RANKED_ROUND_BLOCKS => ranked_round_blocks(instance, handle, body),
        CHECK_CERTIFICATE => check_certificate(instance, handle, body),
        LAST_REFUSAL => last_refusal(instance, handle, body),
        REPLAY_RECORD => replay_record(instance, handle, body),
        LAST_DIAGNOSTIC => last_diagnostic(instance, handle, body),
        CHECKED_REPAIR => checked_repair(instance, handle, body),
        _ => Err(Fault::unsupported("unsupported_execute_selector")),
    }
}

fn evaluate(instance: &mut Instance, handle: u64, body: &[u8]) -> Result<CallOutput, Fault> {
    require_empty(body)?;
    let index = instance.slot_index(handle)?;
    let (plan, evaluation) = match instance.entries[index].object.as_mut() {
        Some(Object::Workspace(workspace)) => {
            let evaluation = match workspace.evaluation {
                Some(evaluation) => evaluation,
                None => {
                    let evaluation = workspace
                        .plan
                        .demand
                        .evaluate_into(&mut workspace.workspace)
                        .map_err(Fault::from_contract)?;
                    workspace.evaluation = Some(evaluation);
                    evaluation
                }
            };
            (Arc::clone(&workspace.plan), evaluation)
        }
        Some(Object::Plan(_)) => return Err(Fault::protocol("evaluation_requires_workspace")),
        None => return Err(Fault::stale_handle(handle)),
    };
    let workspace_index = instance.slot_index(handle)?;
    let workspace = match instance.entries[workspace_index].object.as_ref() {
        Some(Object::Workspace(workspace)) => workspace,
        _ => return Err(Fault::stale_handle(handle)),
    };
    let declared = plan.demand.relations();
    let mut relations = Vec::with_capacity(declared.len());
    for (index, relation) in declared.iter().enumerate() {
        let rows = plan
            .demand
            .rows(&workspace.workspace, index as u32)
            .map_err(Fault::from_contract)?;
        let arity = usize::from(relation.arity);
        if arity == 0 || rows.len() % arity != 0 {
            return Err(Fault::protocol("result_relation_shape"));
        }
        relations.push(RelationSummary {
            index: index as u32,
            name: &relation.name,
            arity: relation.arity,
            input: relation.input,
            tuples: (rows.len() / arity) as u32,
        });
    }
    let summary = EvaluationSummary {
        schema: "datalog-result-summary.v1",
        source_id: plan.demand.source_id(),
        rounds: evaluation.rounds,
        derived: evaluation.derived,
        probes: evaluation.probes,
        lookups: evaluation.lookups,
        candidates: evaluation.candidates,
        relations,
    };
    encode_json(
        &summary,
        crate::MAX_SUMMARY_OUTPUT_BYTES,
        "result_summary_output_bytes",
        "result_summary_serialization",
    )
}

fn relation_page(instance: &Instance, handle: u64, body: &[u8]) -> Result<CallOutput, Fault> {
    let request: PageRequest = parse_json(body, "relation_page_request")?;
    if request.count == 0 || request.count > MAX_PAGE_ROWS {
        return Err(Fault::capacity(
            "relation_page_rows",
            u64::from(MAX_PAGE_ROWS),
            u64::from(request.count),
        ));
    }
    let index = instance.slot_index(handle)?;
    let workspace = match instance.entries[index].object.as_ref() {
        Some(Object::Workspace(workspace)) => workspace,
        Some(Object::Plan(_)) => return Err(Fault::protocol("relation_page_requires_workspace")),
        None => return Err(Fault::stale_handle(handle)),
    };
    if workspace.evaluation.is_none() {
        return Err(Fault::protocol("relation_page_requires_evaluation"));
    }
    let relation = workspace
        .plan
        .demand
        .relations()
        .get(request.relation as usize)
        .ok_or_else(|| Fault::protocol("relation_index_out_of_range"))?;
    let flat = workspace
        .plan
        .demand
        .rows(&workspace.workspace, request.relation)
        .map_err(Fault::from_contract)?;
    let arity = usize::from(relation.arity);
    if arity == 0 || flat.len() % arity != 0 {
        return Err(Fault::protocol("result_relation_shape"));
    }
    let total = (flat.len() / arity) as u32;
    if request.start > total {
        return Err(Fault::protocol("relation_page_start_out_of_range"));
    }
    let count = request.count.min(total - request.start);
    let start = request.start as usize;
    let end = start + count as usize;
    let cell_start = start * arity;
    let cell_end = end * arity;
    let mut tuples = Vec::with_capacity(count as usize);
    for tuple in flat[cell_start..cell_end].chunks_exact(arity) {
        tuples.push(tuple.to_vec());
    }
    encode_json(
        &RelationPage {
            schema: "datalog-relation-page.v1",
            relation: request.relation,
            arity: relation.arity,
            start: request.start,
            total,
            tuples,
        },
        crate::MAX_RELATION_PAGE_OUTPUT_BYTES,
        "relation_page_output_bytes",
        "relation_page_serialization",
    )
}

fn derivation_certificate(
    instance: &Instance,
    handle: u64,
    body: &[u8],
) -> Result<CallOutput, Fault> {
    require_empty(body)?;
    let workspace = evaluated_workspace(instance, handle)?;
    let certificate = workspace
        .plan
        .demand
        .certificate(&workspace.workspace)
        .map_err(Fault::from_contract)?;
    encode_certificate_json(&certificate, "derivation_certificate_serialization")
}

fn ranked_certificate(instance: &Instance, handle: u64, body: &[u8]) -> Result<CallOutput, Fault> {
    require_empty(body)?;
    let workspace = evaluated_workspace(instance, handle)?;
    let certificate = workspace
        .plan
        .demand
        .ranked_certificate(&workspace.workspace)
        .map_err(Fault::from_contract)?;
    encode_certificate_json(&certificate, "ranked_certificate_serialization")
}

fn ranked_runs_certificate(
    instance: &Instance,
    handle: u64,
    body: &[u8],
) -> Result<CallOutput, Fault> {
    require_empty(body)?;
    let workspace = evaluated_workspace(instance, handle)?;
    let certificate = workspace
        .plan
        .demand
        .ranked_runs_certificate(&workspace.workspace)
        .map_err(Fault::from_contract)?;
    encode_certificate_json(&certificate, "ranked_runs_certificate_serialization")
}

fn ranked_round_blocks(instance: &Instance, handle: u64, body: &[u8]) -> Result<CallOutput, Fault> {
    require_empty(body)?;
    let workspace = evaluated_workspace(instance, handle)?;
    let bytes = workspace
        .plan
        .demand
        .ranked_round_blocks_bounded(&workspace.workspace, MAX_ROUND_BLOCK_CERTIFICATE_BYTES)
        .map_err(Fault::from_contract)?;
    let Some(bytes) = bytes else {
        return Err(Fault::capacity_unknown(
            "ranked_round_blocks_output_bytes",
            MAX_ROUND_BLOCK_CERTIFICATE_BYTES as u64,
        ));
    };
    Ok(CallOutput::bytes(bytes))
}

fn check_certificate(instance: &Instance, handle: u64, body: &[u8]) -> Result<CallOutput, Fault> {
    let request: CheckRequest = parse_json(body, "certificate_check_request")?;
    let plan = instance.plan_for_handle(handle)?;
    let source = plan.source()?;
    let record = match request.format.as_str() {
        DERIVATION_SCHEMA => {
            let certificate: DerivationCertificate = parse_value(request.certificate)?;
            derivation::check_recorded(source, &certificate, MAX_CHECK_DIRECT_ENTRIES)
                .map_err(|rejection| {
                    Fault::checker_rejected(format!("{rejection:?}"), Error::Derivation(rejection))
                })?
                .record()
                .clone()
        }
        RANKED_SCHEMA => {
            let certificate: RankedCertificate = parse_value(request.certificate)?;
            ranked::check_recorded(source, &certificate, MAX_CHECK_DIRECT_ENTRIES)
                .map_err(|rejection| {
                    Fault::checker_rejected(format!("{rejection:?}"), Error::Ranked(rejection))
                })?
                .record()
                .clone()
        }
        RANKED_RUNS_SCHEMA => {
            let certificate: RankedRunsCertificate = parse_value(request.certificate)?;
            ranked::check_runs_recorded(source, &certificate, MAX_CHECK_DIRECT_ENTRIES)
                .map_err(|rejection| {
                    Fault::checker_rejected(format!("{rejection:?}"), Error::Ranked(rejection))
                })?
                .record()
                .clone()
        }
        RANKED_ROUND_BLOCKS_SCHEMA => {
            let bytes: Vec<u8> = parse_value(request.certificate)?;
            ranked::check_round_blocks_recorded(source, &bytes, MAX_CHECK_DIRECT_ENTRIES)
                .map_err(|rejection| {
                    Fault::checker_rejected(format!("{rejection:?}"), Error::Ranked(rejection))
                })?
                .record()
                .clone()
        }
        _ => return Err(Fault::protocol("unsupported_certificate_format")),
    };
    encode_json(
        &record,
        crate::MAX_VERIFICATION_OUTPUT_BYTES,
        "verification_record_output_bytes",
        "verification_record_serialization",
    )
}

#[derive(Serialize)]
struct CheckedRepair<'a> {
    schema: &'static str,
    accepted: bool,
    source_id: [u8; 32],
    fact_count: u32,
    unit_cost: u32,
    deletions: &'a [u32],
    required_count: usize,
    lower_budgets: usize,
}

/// Produce and independently check against the caller's prepared source and
/// immutable policy. The readout is a live check result, not replayable evidence.
fn checked_repair(instance: &Instance, handle: u64, body: &[u8]) -> Result<CallOutput, Fault> {
    let policy: crate::repair::Policy = parse_json(body, "repair_policy_request")?;
    let plan = instance.plan_for_handle(handle)?;
    let bytes = plan
        .encoding
        .as_deref()
        .ok_or_else(|| Fault::protocol("repair_requires_prepared_source"))?;
    let proof = crate::repair::produce(bytes, plan.demand.row_bound(), &policy)
        .map_err(|_| Fault::protocol("repair_production_refused"))?;
    crate::repair::check(bytes, &policy, &proof)
        .map_err(|_| Fault::protocol("repair_certificate_rejected"))?;
    encode_json(
        &CheckedRepair {
            schema: "datalog-checked-repair.v1",
            accepted: true,
            source_id: proof.source_id,
            fact_count: proof.original.fact_count,
            unit_cost: 1,
            deletions: &proof.deletions,
            required_count: policy.required.len(),
            lower_budgets: proof.lower_bounds.len(),
        },
        crate::MAX_VERIFICATION_OUTPUT_BYTES,
        "checked_repair_output_bytes",
        "checked_repair_serialization",
    )
}

fn last_refusal(instance: &Instance, handle: u64, body: &[u8]) -> Result<CallOutput, Fault> {
    require_zero_handle(handle)?;
    require_empty(body)?;
    let readout = LastRefusalReadout {
        schema: REFUSAL_SCHEMA,
        refusal: instance.last_refusal.as_ref(),
    };
    encode_json_consuming_refusal(&readout)
}

fn last_diagnostic(instance: &Instance, handle: u64, body: &[u8]) -> Result<CallOutput, Fault> {
    require_zero_handle(handle)?;
    require_empty(body)?;
    let diagnostic = instance
        .last_diagnostic
        .as_ref()
        .ok_or_else(|| Fault::stale("last_diagnostic_unavailable"))?;
    let bytes = diagnostic
        .encode()
        .map_err(|_| Fault::stale("last_diagnostic_unavailable"))?;
    if bytes.len() > crate::MAX_DIAGNOSTIC_OUTPUT_BYTES {
        return Err(Fault::stale("last_diagnostic_unavailable"));
    }
    Ok(CallOutput::consuming_diagnostic(bytes))
}

fn replay_record(instance: &Instance, handle: u64, body: &[u8]) -> Result<CallOutput, Fault> {
    let request: ReplayRequest = parse_json(body, "verification_replay_request")?;
    let plan = instance.plan_for_handle(handle)?;
    let source = plan.source()?;
    let verified = match request.format.as_str() {
        DERIVATION_SCHEMA => {
            let certificate: DerivationCertificate = parse_value(request.certificate)?;
            datalog_record::replay_derivation(
                source,
                &certificate,
                &request.record,
                MAX_CHECK_DIRECT_ENTRIES,
            )
        }
        RANKED_SCHEMA => {
            let certificate: RankedCertificate = parse_value(request.certificate)?;
            datalog_record::replay_ranked(
                source,
                &certificate,
                &request.record,
                MAX_CHECK_DIRECT_ENTRIES,
            )
        }
        RANKED_RUNS_SCHEMA => {
            let certificate: RankedRunsCertificate = parse_value(request.certificate)?;
            datalog_record::replay_ranked_runs(
                source,
                &certificate,
                &request.record,
                MAX_CHECK_DIRECT_ENTRIES,
            )
        }
        RANKED_ROUND_BLOCKS_SCHEMA => {
            let bytes: Vec<u8> = parse_value(request.certificate)?;
            datalog_record::replay_round_blocks(
                source,
                &bytes,
                &request.record,
                MAX_CHECK_DIRECT_ENTRIES,
            )
        }
        _ => return Err(Fault::protocol("unsupported_certificate_format")),
    }
    .map_err(replay_fault)?;
    encode_json(
        &ReplayReadout {
            schema: "datalog-replay-result.v1",
            confirmed: true,
            record: verified.record(),
        },
        crate::MAX_VERIFICATION_OUTPUT_BYTES,
        "replay_result_output_bytes",
        "replay_result_serialization",
    )
}

fn enforce_verification_body_cap(body_bytes: usize) -> Result<(), Fault> {
    if body_bytes > MAX_VERIFY_INPUT_BYTES {
        return Err(Fault::capacity(
            "verification_request_body_bytes",
            MAX_VERIFY_INPUT_BYTES as u64,
            body_bytes as u64,
        ));
    }
    Ok(())
}

fn evaluated_workspace(instance: &Instance, handle: u64) -> Result<&WorkspaceHandle, Fault> {
    let index = instance.slot_index(handle)?;
    match instance.entries[index].object.as_ref() {
        Some(Object::Workspace(workspace)) if workspace.evaluation.is_some() => Ok(workspace),
        Some(Object::Workspace(_)) => Err(Fault::protocol("certificate_requires_evaluation")),
        Some(Object::Plan(_)) => Err(Fault::protocol("certificate_requires_workspace")),
        None => Err(Fault::stale_handle(handle)),
    }
}

fn parse_json<T: DeserializeOwned>(bytes: &[u8], reason: &'static str) -> Result<T, Fault> {
    serde_json::from_slice(bytes).map_err(|_| Fault::protocol(reason))
}

fn parse_value<T: DeserializeOwned>(value: serde_json::Value) -> Result<T, Fault> {
    serde_json::from_value(value).map_err(|_| Fault::protocol("certificate_payload_shape"))
}

fn encode_json<T: Serialize>(
    value: &T,
    max_bytes: usize,
    cap_reason: &'static str,
    serialization_reason: &'static str,
) -> Result<CallOutput, Fault> {
    serialize_json_bounded(value, max_bytes, cap_reason, serialization_reason)
        .map(CallOutput::bytes)
}

fn encode_certificate_json<T: Serialize>(
    value: &T,
    reason: &'static str,
) -> Result<CallOutput, Fault> {
    let bytes = serialize_json_bounded(
        value,
        MAX_JSON_CERTIFICATE_BYTES,
        "json_certificate_output_bytes",
        reason,
    )?;
    // The fixed 4096-byte headroom covers the JSON format field and the
    // source-bound verification record in selector 8.
    const {
        assert!(
            MAX_JSON_CERTIFICATE_BYTES + 4 + CERTIFICATE_ENVELOPE_HEADROOM_BYTES
                == crate::HOST_IO_MAX_BYTES
        );
    }
    Ok(CallOutput::bytes(bytes))
}

fn encode_json_consuming_refusal<T: Serialize>(value: &T) -> Result<CallOutput, Fault> {
    serialize_json_bounded(
        value,
        crate::MAX_REFUSAL_OUTPUT_BYTES,
        "last_refusal_output_bytes",
        "refusal_serialization",
    )
    .map(CallOutput::consuming_refusal)
}

enum WriterFailure {
    Cap,
    Allocation,
}

struct BoundedJsonWriter {
    bytes: Vec<u8>,
    max_bytes: usize,
    failure: Option<WriterFailure>,
}

impl BoundedJsonWriter {
    fn new(max_bytes: usize) -> Self {
        Self {
            bytes: Vec::new(),
            max_bytes,
            failure: None,
        }
    }
}

impl Write for BoundedJsonWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let accepted = bytes
            .len()
            .min(self.max_bytes.saturating_sub(self.bytes.len()));
        if accepted == 0 && !bytes.is_empty() {
            self.failure = Some(WriterFailure::Cap);
            return Err(io::Error::other("JSON output exceeds its advertised cap"));
        }
        if self.bytes.try_reserve(accepted).is_err() {
            self.failure = Some(WriterFailure::Allocation);
            return Err(io::Error::other("JSON output reservation failed"));
        }
        self.bytes.extend_from_slice(&bytes[..accepted]);
        if accepted < bytes.len() {
            self.failure = Some(WriterFailure::Cap);
        }
        Ok(accepted)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn serialize_json_bounded<T: Serialize>(
    value: &T,
    max_bytes: usize,
    cap_reason: &'static str,
    serialization_reason: &'static str,
) -> Result<Vec<u8>, Fault> {
    let mut writer = BoundedJsonWriter::new(max_bytes);
    if serde_json::to_writer(&mut writer, value).is_err() {
        return Err(match writer.failure {
            Some(WriterFailure::Cap) => Fault::capacity_unknown(cap_reason, max_bytes as u64),
            Some(WriterFailure::Allocation) => {
                Fault::capacity_unknown("response_reservation_bytes", max_bytes as u64)
            }
            None => Fault::protocol(serialization_reason),
        });
    }
    Ok(writer.bytes)
}

fn require_empty(input: &[u8]) -> Result<(), Fault> {
    if input.is_empty() {
        Ok(())
    } else {
        Err(Fault::protocol("unexpected_input_bytes"))
    }
}

fn require_zero_handle(handle: u64) -> Result<(), Fault> {
    if handle == 0 {
        Ok(())
    } else {
        Err(Fault::protocol("operation_requires_zero_handle"))
    }
}

fn replay_fault(error: datalog_record::ReplayError) -> Fault {
    Fault::from_replay(error)
}

#[cfg(test)]
mod tests;
