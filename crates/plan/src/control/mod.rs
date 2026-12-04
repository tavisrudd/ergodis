//! Optional, experimental control plane for long theorem-search campaigns.
//!
//! This module is feature-gated so ordinary solves retain no controller state,
//! filesystem traffic, atomics, or hot-loop branches.

use crate::multiset::{MultisetBounds, MultisetStatistic};
pub use crate::scalar::ScalarError as ControlError;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

mod client;
mod evolution;
mod execution;
pub use execution::{ExecutionCommands, ExecutionControl};
mod proposal_artifact;
mod proposal_daemon;
mod proposal_policy;
mod proposal_rate_store;
mod proposal_request_schema;
mod proposal_session;
mod proposal_session_store;
mod proposal_submission_store;
mod proposal_ticket;
mod proposal_ticket_store;
mod synthesis;

pub use crate::scalar::{
    evaluate_plan, feature_term_program, format_expression_plan, format_plan_expression,
    format_plan_name, lex_plan_text, parse_and_lower_plan, parse_expression_plan,
    parse_plan_expression, parse_plan_i64_literal, parse_plan_u64_literal, validate_plan_name,
    CompiledPlan, Evaluation, ExpressionPlanSpec, FeatureBatch, FeatureBatchReadLimits,
    FeatureGeneratorProvenance, PlanDocument, PlanExpr, PlanOp, PlanOutput, PlanRole, PlanScope,
    PlanSpec, PlanTextToken, PlanTextTokenKind, MAX_PLAN_TEXT_BYTES, MAX_PLAN_TEXT_TOKENS,
};
pub use client::PlanArena;
use evolution::{
    load_evolution_archive, run_evolution, EvolutionBounds, EvolutionIdentity, EvolutionProgress,
    EvolutionSeed, EvolutionTargetAccumulator, EvolutionTargetProfile, EvolutionTargetStrategy,
    MAX_EVOLUTION_TARGET_FIELDS,
};
pub use proposal_artifact::{ProposalArtifact, ProposalArtifactError, ProposalArtifactStore};
pub use proposal_daemon::{
    ProposalArtifactView, ProposalClaimed, ProposalCompleteRequest, ProposalDaemon,
    ProposalFailureAccepted, ProposalFailureRequest, ProposalRevisionRequest,
    ProposalSessionOpenRequest, ProposalSessionOpened, ProposalSubmitRequest, ProposalSubmitted,
    ProposalTicketRequest, ProposalTicketView, MAX_EXTERNAL_OPERATION_TTL_MS,
    MAX_EXTERNAL_PROPOSAL_SESSIONS, MAX_EXTERNAL_REQUEST_BYTES, MAX_EXTERNAL_SESSION_OUTSTANDING,
    MAX_EXTERNAL_SESSION_QUERIES, MAX_EXTERNAL_SESSION_RETURN_BYTES,
    MAX_EXTERNAL_SESSION_REVISIONS, MAX_EXTERNAL_SESSION_TTL_MS, MAX_EXTERNAL_SESSION_WORK_UNITS,
};
pub use proposal_policy::{
    charge_token_buckets, select_proposer, CircuitBreaker, CircuitBreakerConfig,
    CircuitBreakerSnapshot, CircuitPermit, DeadlineExceeded, DeadlineStage,
    HierarchicalTokenBucketError, ProposalCandidate, ProposalDeadlines, ProposalFailureClass,
    ProposalIdempotencyKey, ProposalRole, ProposalSelection, ProposalSelectionContext, RateLimit,
    RetryAction, RetryPolicy, TokenBucket, TokenBucketConfig, TokenBucketError,
    TokenBucketSnapshot,
};
pub use proposal_rate_store::{ProposalRateStore, ProposalRateStoreConfig, ProposalRateStoreError};
pub use proposal_request_schema::{
    ProposalRequestEncoding, ProposalRequestSchemaError, ProposalRequestSchemaId,
    ProposalRequestSchemaRegistry, ProposalRequestSchemaSpec, ProposalRequestSchemaView,
    DEFAULT_PROPOSAL_REQUEST_SCHEMA_NAME, DEFAULT_PROPOSAL_REQUEST_SCHEMA_VERSION,
    MAX_PROPOSAL_REQUEST_SCHEMAS, MAX_PROPOSAL_REQUEST_SCHEMA_NAME_BYTES,
    MAX_PROPOSAL_SCHEMA_REQUEST_BYTES,
};
pub use proposal_session::{
    ProposalRevisionReservation, ProposalSession, ProposalSessionError, ProposalSessionLimits,
    ProposalSessionQuery, ProposalSessionQueryStatus, ProposalSessionReservation,
    ProposalSessionRevision, ProposalSessionSnapshot, ProposalSessionUsage,
    MAX_PROPOSAL_SESSION_QUERIES, PROPOSAL_SESSION_SCHEMA,
};
pub use proposal_session_store::{ProposalSessionStore, ProposalSessionStoreError};
pub use proposal_submission_store::{ProposalSubmissionStore, ProposalSubmissionStoreError};
pub use proposal_ticket::{
    ProposalFailureReport, ProposalReadyResult, ProposalTicketClaim, ProposalTicketError,
    ProposalTicketLedger, ProposalTicketLedgerSnapshot, ProposalTicketSnapshot, ProposalTicketSpec,
    ProposalTicketStatus, ProposalTicketSubmission, MAX_PROPOSAL_TICKETS,
    PROPOSAL_TICKET_LEDGER_SCHEMA,
};
pub use proposal_ticket_store::{
    ProposalTicketStore, ProposalTicketStoreError, PROPOSAL_TICKET_STORE_SCHEMA,
};
use synthesis::learn_decision_tree;

pub const SCHEMA: &str = "ergodis-control-experimental-v0";
pub use crate::scalar::{DATA_SCHEMA, MAX_PLAN_OPS, MAX_PLAN_STACK, PLAN_SCHEMA};
pub const MAX_FRAME_BYTES: usize = 64 * 1024;
pub const MAX_ACTIVE_PLANS: usize = 64;
pub const MAX_ARCHIVE_CLASSES: usize = 4096;
pub const MAX_CANDIDATE_BATCH: usize = 4096;
pub const SOCKET_IO_TIMEOUT: Duration = Duration::from_secs(10);
const EVENT_RING: usize = 256;
const MAX_WATCHERS: usize = 64;
static NEXT_CLIENT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);

impl FeatureBatch {
    /// Legacy native path wrapper for the portable bounded stream decoder.
    pub fn read_jsonl(
        path: &Path,
        max_rows: usize,
        max_cells: usize,
    ) -> Result<Self, ControlError> {
        // This compatibility entry point bounds rows and cells only. New
        // portable callers must select finite byte and line limits.
        Self::read_jsonl_from(
            BufReader::new(File::open(path)?),
            FeatureBatchReadLimits {
                max_rows,
                max_cells,
                max_bytes: usize::MAX,
                max_line_bytes: usize::MAX,
            },
        )
    }
}

/// Exact bounded decision-tree synthesis result for one frozen feature batch.
#[derive(Clone, Debug)]
pub struct DecisionTreeSynthesis {
    pub plan: PlanSpec,
    pub nodes: usize,
    pub depth: usize,
    pub training_rows: usize,
}

/// Learn and type-check one bounded predicate tree outside every solve path.
pub fn synthesize_decision_tree(
    batch: &FeatureBatch,
    max_nodes: usize,
    max_depth: usize,
    training_stratum: Option<(&str, i64)>,
) -> Result<DecisionTreeSynthesis, ControlError> {
    if !(1..=41).contains(&max_nodes) || !(1..=16).contains(&max_depth) {
        return Err(ControlError::Invalid(
            "tree synthesis bounds are outside the public limits".into(),
        ));
    }
    let training_filter = training_stratum
        .map(|(name, value)| {
            batch
                .fields
                .iter()
                .position(|field| field == name)
                .map(|field| (field, value))
                .ok_or_else(|| ControlError::Invalid("unknown training field".into()))
        })
        .transpose()?;
    let training_rows = training_filter.map_or(batch.rows(), |(field, value)| {
        (0..batch.rows())
            .filter(|&row| batch.row(row)[field] == value)
            .count()
    });
    let (plan, nodes, depth) = learn_decision_tree(batch, max_nodes, max_depth, training_filter)?;
    CompiledPlan::compile(&plan, &batch.fields)?;
    Ok(DecisionTreeSynthesis {
        plan,
        nodes,
        depth,
        training_rows,
    })
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: String,
    pub run_id: String,
    pub nonce: String,
    pub socket: PathBuf,
    pub run_dir: PathBuf,
    pub pid: u32,
    pub code_commit: String,
    pub presentation_hash: String,
    pub problem: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature_generator: Option<FeatureGeneratorProvenance>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema: String,
    pub request_id: u64,
    pub run_id: String,
    pub nonce: String,
    pub max_bytes: usize,
    pub op: String,
    #[serde(default)]
    pub args: Value,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Response {
    pub schema: String,
    pub request_id: u64,
    pub run_id: String,
    pub epoch: u64,
    pub ok: bool,
    pub result: Value,
}

#[derive(Clone, Debug, Serialize)]
struct Event {
    seq: u64,
    epoch: u64,
    kind: String,
    synopsis: String,
    plan: Option<String>,
}

struct Ledger {
    writer: BufWriter<File>,
    bytes: u64,
    max_bytes: u64,
    truncated: bool,
}

impl Ledger {
    fn create(path: &Path, max_bytes: u64) -> Result<Self, ControlError> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        Ok(Self {
            writer: BufWriter::new(file),
            bytes: 0,
            max_bytes,
            truncated: false,
        })
    }

    fn append(&mut self, event: &Event) -> Result<bool, ControlError> {
        let mut encoded = serde_json::to_vec(event)?;
        encoded.push(b'\n');
        if self.bytes.saturating_add(encoded.len() as u64) > self.max_bytes {
            self.truncated = true;
            return Ok(false);
        }
        self.writer.write_all(&encoded)?;
        self.writer.flush()?;
        self.bytes += encoded.len() as u64;
        Ok(true)
    }
}

struct StoredPlan {
    spec: PlanSpec,
    plan: CompiledPlan,
    evaluation: Evaluation,
}

struct EvolutionJob {
    id: String,
    relative_path: PathBuf,
    progress: Arc<EvolutionProgress>,
    handle: JoinHandle<Result<Value, ControlError>>,
    target_profile_mailbox: Arc<Mutex<Option<EvolutionTargetProfile>>>,
    target_fields: Box<[String]>,
}

fn request_i64_array(value: Option<&Value>, label: &'static str) -> Result<Vec<i64>, ControlError> {
    value
        .and_then(Value::as_array)
        .ok_or_else(|| ControlError::Invalid(format!("{label} must be an array")))?
        .iter()
        .map(|value| {
            value
                .as_i64()
                .ok_or_else(|| ControlError::Invalid(format!("{label} must contain integers")))
        })
        .collect()
}

fn decode_args<T: DeserializeOwned>(args: &Value) -> Result<T, ControlError> {
    Ok(serde_json::from_value(args.clone())?)
}

pub struct Campaign {
    executions: BTreeMap<String, ExecutionControl>,
    manifest: Manifest,
    batch: Arc<FeatureBatch>,
    epoch: AtomicU64,
    seq: u64,
    plans: Vec<StoredPlan>,
    archive: BTreeMap<String, String>,
    events: VecDeque<Event>,
    solver_status: Option<Value>,
    live_scope_masks: BTreeMap<String, u64>,
    watchers: Vec<PathBuf>,
    ledger: Ledger,
    response_limit: usize,
    trace_limit: u64,
    evolution: Option<EvolutionJob>,
    last_evolution: Option<Value>,
    target_profile: Option<EvolutionTargetAccumulator>,
    proposal_daemon: ProposalDaemon,
}

impl Campaign {
    pub fn create(
        data: &Path,
        run_dir: &Path,
        socket: Option<PathBuf>,
        ledger_limit: u64,
        response_limit: usize,
        trace_limit: u64,
    ) -> Result<Self, ControlError> {
        let run_dir = absolute_path(run_dir)?;
        if run_dir.exists() {
            return Err(ControlError::Invalid("run directory already exists".into()));
        }
        fs::create_dir(&run_dir)?;
        fs::set_permissions(&run_dir, fs::Permissions::from_mode(0o700))?;
        fs::create_dir(run_dir.join("evidence"))?;
        fs::set_permissions(run_dir.join("evidence"), fs::Permissions::from_mode(0o700))?;
        let batch = FeatureBatch::read_jsonl(data, 10_000_000, 200_000_000)?;
        let batch = Arc::new(batch);
        let run_id = random_hex(16)?;
        let nonce = random_hex(16)?;
        let socket = match socket {
            Some(path) => absolute_path(&path)?,
            None => default_socket(&run_id, &nonce)?,
        };
        if socket.exists() {
            return Err(ControlError::Invalid(
                "socket endpoint already exists".into(),
            ));
        }
        let data_hash = hash_file(data)?;
        let manifest = Manifest {
            schema: SCHEMA.into(),
            run_id,
            nonce,
            socket,
            run_dir: run_dir.clone(),
            pid: std::process::id(),
            code_commit: option_env!("ERGODIS_GIT_COMMIT")
                .unwrap_or("unknown")
                .into(),
            presentation_hash: data_hash,
            problem: batch.problem.clone(),
            feature_generator: batch.generator.clone(),
        };
        write_create_json(&run_dir.join("manifest.json"), &manifest)?;
        let ledger = Ledger::create(&run_dir.join("ledger.jsonl"), ledger_limit)?;
        let proposal_daemon = ProposalDaemon::create(
            &run_dir.join("proposals"),
            &manifest.run_id,
            &manifest.nonce,
            &manifest.presentation_hash,
        )?;
        Ok(Self {
            executions: BTreeMap::new(),
            manifest,
            batch,
            epoch: AtomicU64::new(0),
            seq: 0,
            plans: Vec::with_capacity(MAX_ACTIVE_PLANS),
            archive: BTreeMap::new(),
            events: VecDeque::with_capacity(EVENT_RING),
            solver_status: None,
            live_scope_masks: BTreeMap::new(),
            watchers: Vec::with_capacity(MAX_WATCHERS),
            ledger,
            response_limit: response_limit.min(MAX_FRAME_BYTES),
            trace_limit,
            evolution: None,
            last_evolution: None,
            target_profile: None,
            proposal_daemon,
        })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn serve(mut self) -> Result<(), ControlError> {
        if let Some(parent) = self.manifest.socket.parent() {
            fs::create_dir_all(parent)?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
        let listener = UnixListener::bind(&self.manifest.socket)?;
        fs::set_permissions(&self.manifest.socket, fs::Permissions::from_mode(0o600))?;
        self.record("started", "campaign ready", None)?;
        let mut shutdown = false;
        while !shutdown {
            let (mut stream, _) = listener.accept()?;
            stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT))?;
            stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT))?;
            match read_frame(&mut stream) {
                Ok(bytes) => {
                    let request = serde_json::from_slice::<Request>(&bytes);
                    let (response, limit) = match request {
                        Ok(request) => {
                            let limit = request.max_bytes.min(self.response_limit);
                            let (response, stop) = self.handle(request);
                            shutdown |= stop;
                            (response, limit)
                        }
                        Err(error) => (
                            self.error_response(0, format!("invalid request: {error}")),
                            self.response_limit,
                        ),
                    };
                    let _ = write_response(&mut stream, response, limit);
                }
                Err(error) => {
                    let response = self.error_response(0, error.to_string());
                    let _ = write_response(&mut stream, response, self.response_limit);
                }
            }
        }
        drop(listener);
        if let Some(job) = self.evolution.take() {
            job.progress.cancel();
            let _ = job.handle.join();
        }
        fs::remove_file(&self.manifest.socket)?;
        Ok(())
    }

    fn handle(&mut self, request: Request) -> (Response, bool) {
        if request.schema != SCHEMA
            || request.run_id != self.manifest.run_id
            || request.nonce != self.manifest.nonce
        {
            return (
                self.error_response(request.request_id, "run handshake rejected"),
                false,
            );
        }
        let request_limit = request.max_bytes.min(self.response_limit);
        let result = match request.op.as_str() {
            "breakpoint-attach" => self.execution_control("attach", &request.args),
            "breakpoint-detach" => self.execution_control("detach", &request.args),
            "breakpoint-rearm" => self.execution_control("rearm", &request.args),
            "breakpoint-resume" => self.execution_control("resume", &request.args),
            "breakpoint-status" => self.execution_control("status", &request.args),
            "capabilities" => self.capabilities(),
            "status" => self.status(),
            "pulse" => self.pulse(&request.args),
            "watch-register" => self.watch_register(&request.args),
            "watch-unregister" => self.watch_unregister(&request.args),
            "plan-get" => self.plan_get(&request.args),
            "agent-brief" => self.agent_brief(&request.args),
            "feature-ceiling" => self.feature_ceiling(),
            "group-compile" => self.group_compile(&request.args),
            "scope-profile" => self.scope_profile(&request.args),
            "synthesize-tree" => self.synthesize_tree(&request.args),
            "candidate-try" => self.candidate_try(&request.args, false),
            "candidate-batch" => self.candidate_batch(&request.args),
            "target-profile-reset" => self.target_profile_reset(&request.args),
            "target-profile-observe" => self.target_profile_observe(&request.args),
            "target-profile-edge" => self.target_profile_edge(&request.args),
            "target-profile-status" => self.target_profile_status(),
            "evolve-start" => self.evolution_start(&request.args),
            "evolve-profile-refresh" => self.evolution_profile_refresh(),
            "evolve-status" => self.evolution_status(),
            "evolve-cancel" => self.evolution_cancel(),
            "proposal-session-open" => self.proposal_session_open(&request.args),
            "proposal-submit" => self.proposal_submit(&request.args),
            "proposal-status" => self.proposal_status(&request.args),
            "proposal-worker-claim" => self.proposal_worker_claim(&request.args),
            "proposal-worker-failure" => self.proposal_worker_failure(&request.args),
            "proposal-worker-complete" => self.proposal_worker_complete(&request.args),
            "proposal-cancel" => self.proposal_cancel(&request.args),
            "proposal-result" => self.proposal_result(&request.args),
            "proposal-revision-reserve" => self.proposal_revision_reserve(&request.args),
            "candidate-apply" => self.candidate_try(&request.args, true),
            "candidate-deactivate" => self.candidate_deactivate(&request.args),
            "obstruction-first" => self.obstruction(&request.args),
            "exceptional" => self.exceptional(&request.args),
            "trace" => self.trace(&request.args),
            "note" => self.note(&request.args),
            "noop" => Ok(json!({"noop": true})),
            "shutdown" => Ok(json!({"stopping": true})),
            _ => Err(ControlError::Invalid(format!(
                "unknown operation {:?}",
                request.op
            ))),
        };
        let stop = request.op == "shutdown" && result.is_ok();
        let mut response = match result {
            Ok(value) => self.success_response(request.request_id, value),
            Err(error) => self.error_response(request.request_id, error.to_string()),
        };
        if serde_json::to_vec(&response).map_or(true, |bytes| bytes.len() > request_limit) {
            response =
                self.error_response(request.request_id, "response exceeds requested max_bytes");
        }
        (response, stop)
    }

    fn proposal_session_open(&mut self, args: &Value) -> Result<Value, ControlError> {
        let request = decode_args::<ProposalSessionOpenRequest>(args)?;
        Ok(serde_json::to_value(
            self.proposal_daemon.open_session(request)?,
        )?)
    }

    fn proposal_submit(&mut self, args: &Value) -> Result<Value, ControlError> {
        let request = decode_args::<ProposalSubmitRequest>(args)?;
        Ok(serde_json::to_value(self.proposal_daemon.submit(request)?)?)
    }

    fn proposal_status(&mut self, args: &Value) -> Result<Value, ControlError> {
        let request = decode_args::<ProposalTicketRequest>(args)?;
        Ok(serde_json::to_value(self.proposal_daemon.status(request)?)?)
    }

    fn proposal_worker_claim(&mut self, args: &Value) -> Result<Value, ControlError> {
        let request = decode_args::<ProposalTicketRequest>(args)?;
        Ok(serde_json::to_value(self.proposal_daemon.claim(request)?)?)
    }

    fn proposal_worker_failure(&mut self, args: &Value) -> Result<Value, ControlError> {
        let request = decode_args::<ProposalFailureRequest>(args)?;
        Ok(serde_json::to_value(
            self.proposal_daemon.report_failure(request)?,
        )?)
    }

    fn proposal_worker_complete(&mut self, args: &Value) -> Result<Value, ControlError> {
        let request = decode_args::<ProposalCompleteRequest>(args)?;
        Ok(serde_json::to_value(
            self.proposal_daemon.complete(request)?,
        )?)
    }

    fn proposal_cancel(&mut self, args: &Value) -> Result<Value, ControlError> {
        let request = decode_args::<ProposalTicketRequest>(args)?;
        Ok(serde_json::to_value(self.proposal_daemon.cancel(request)?)?)
    }

    fn proposal_result(&mut self, args: &Value) -> Result<Value, ControlError> {
        let request = decode_args::<ProposalTicketRequest>(args)?;
        Ok(serde_json::to_value(self.proposal_daemon.result(request)?)?)
    }

    fn proposal_revision_reserve(&mut self, args: &Value) -> Result<Value, ControlError> {
        let request = decode_args::<ProposalRevisionRequest>(args)?;
        Ok(serde_json::to_value(
            self.proposal_daemon.reserve_revision(request)?,
        )?)
    }

    fn capabilities(&self) -> Result<Value, ControlError> {
        Ok(json!({
            "schema": SCHEMA,
            "framing": "u32-le-length-prefixed-json",
            "max_frame_bytes": MAX_FRAME_BYTES,
            "socket_io_timeout_ms": SOCKET_IO_TIMEOUT.as_millis() as u64,
            "large_results": "run-relative-create-only-files",
            "proof_authority": false,
            "operations": [
                "breakpoint-attach", "breakpoint-detach", "breakpoint-rearm",
                "breakpoint-resume", "breakpoint-status",
                "capabilities", "status", "pulse", "watch-register",
                "watch-unregister", "plan-get", "agent-brief",
                "feature-ceiling", "scope-profile", "synthesize-tree",
                "group-compile",
                "candidate-try", "candidate-apply", "candidate-deactivate",
                "candidate-batch",
                "target-profile-reset", "target-profile-observe",
                "target-profile-edge", "target-profile-status",
                "evolve-start", "evolve-profile-refresh",
                "evolve-status", "evolve-cancel",
                "proposal-session-open", "proposal-submit", "proposal-status",
                "proposal-worker-claim", "proposal-worker-failure",
                "proposal-worker-complete", "proposal-cancel", "proposal-result",
                "proposal-revision-reserve",
                "obstruction-first", "exceptional", "trace", "note", "noop",
                "shutdown"
            ],
        }))
    }

    fn status(&self) -> Result<Value, ControlError> {
        Ok(json!({
            "problem": self.batch.problem,
            "presentation": self.batch.presentation,
            "presentation_hash": self.manifest.presentation_hash,
            "proposal_sessions": self.proposal_daemon.session_count(),
            "feature_generator": self.manifest.feature_generator,
            "rows": self.batch.rows(),
            "fields": self.batch.fields,
            "plans": self.plans.len(),
            "outcome_classes": self.archive.len(),
            "ledger_bytes": self.ledger.bytes,
            "ledger_limit": self.ledger.max_bytes,
            "ledger_truncated": self.ledger.truncated,
            "health": "ready",
            "solver": self.solver_status,
            "watchers": self.watchers.len(),
            "target_profile": self.target_profile.as_ref().map(|profile| json!({
                "fields": profile.fields(),
                "nodes": profile.nodes(),
                "edges": profile.edges(),
            })),
            "evolution": self.evolution.as_ref().map(|job| json!({
                "id": job.id,
                "path": job.relative_path,
                "progress": job.progress.snapshot(),
            })).or_else(|| self.last_evolution.clone()),
        }))
    }

    fn watch_register(&mut self, args: &Value) -> Result<Value, ControlError> {
        let path = PathBuf::from(
            args.get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| ControlError::Invalid("watch-register requires path".into()))?,
        );
        if path.parent() != Some(self.manifest.run_dir.as_path())
            || !path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("watch-"))
            || !fs::metadata(&path)?.file_type().is_socket()
        {
            return Err(ControlError::Invalid("invalid watcher endpoint".into()));
        }
        if !self.watchers.contains(&path) {
            if self.watchers.len() == MAX_WATCHERS {
                return Err(ControlError::Invalid("watcher arena full".into()));
            }
            self.watchers.push(path.clone());
        }
        Ok(json!({
            "path": path,
            "epoch": self.epoch.load(Ordering::Acquire),
        }))
    }

    fn watch_unregister(&mut self, args: &Value) -> Result<Value, ControlError> {
        let path = PathBuf::from(
            args.get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| ControlError::Invalid("watch-unregister requires path".into()))?,
        );
        let before = self.watchers.len();
        self.watchers.retain(|candidate| candidate != &path);
        Ok(json!({"removed": before != self.watchers.len()}))
    }

    fn notify_watchers(&mut self, epoch: u64) {
        let Ok(socket) = UnixDatagram::unbound() else {
            return;
        };
        let message = epoch.to_le_bytes();
        self.watchers
            .retain(|path| socket.send_to(&message, path).is_ok());
    }

    /// Safe-point query for a live solver. The unchanged response is constant
    /// size; changed epochs return only bounded plan identities.
    fn pulse(&mut self, args: &Value) -> Result<Value, ControlError> {
        let since_epoch = args
            .get("since_epoch")
            .and_then(Value::as_u64)
            .ok_or_else(|| ControlError::Invalid("pulse requires since_epoch".into()))?;
        let epoch = self.epoch.load(Ordering::Acquire);
        if since_epoch > epoch {
            return Err(ControlError::Invalid(format!(
                "pulse epoch {since_epoch} is ahead of current epoch {epoch}"
            )));
        }
        if let Some(status) = args.get("solver").filter(|status| !status.is_null()) {
            let number = |name: &str| {
                status
                    .get(name)
                    .and_then(Value::as_u64)
                    .ok_or_else(|| ControlError::Invalid("invalid solver pulse".into()))
            };
            let optional_number = |name: &str| match status.get(name) {
                None | Some(Value::Null) => Ok(None),
                Some(value) => value
                    .as_u64()
                    .map(Some)
                    .ok_or_else(|| ControlError::Invalid("invalid solver pulse".into())),
            };
            let optional_bool = |name: &str| match status.get(name) {
                None | Some(Value::Null) => Ok(None),
                Some(value) => value
                    .as_bool()
                    .map(Some)
                    .ok_or_else(|| ControlError::Invalid("invalid solver pulse".into())),
            };
            let root_candidate = optional_number("root_candidate")?;
            let root_orbit = optional_number("root_orbit")?;
            let solver_status = json!({
                "states": number("states")?,
                "duplicates": number("duplicates")?,
                "infeasible": number("infeasible")?,
                "depth": number("depth")?,
                "selected_count": number("selected_count")?,
                "unresolved_count": number("unresolved_count")?,
                "root_done": optional_number("root_done")?,
                "root_total": optional_number("root_total")?,
                "root_candidate": root_candidate,
                "root_orbit": root_orbit,
                "root_states": optional_number("root_states")?,
                "root_duplicates": optional_number("root_duplicates")?,
                "root_infeasible": optional_number("root_infeasible")?,
                "root_ordinal": optional_number("root_ordinal")?,
                "root_sized": optional_bool("root_sized")?,
                "root_initial_unresolved": optional_number("root_initial_unresolved")?,
                "root_initial_packing": optional_number("root_initial_packing")?,
                "root_initial_branches": optional_number("root_initial_branches")?,
                "active_root_mask": optional_number("active_root_mask")?,
                "completed_root_mask": optional_number("completed_root_mask")?,
            });
            for (field, value) in [
                ("root_candidate", root_candidate),
                ("root_orbit", root_orbit),
            ] {
                if let Some(value) = value.filter(|&value| value < 64) {
                    *self.live_scope_masks.entry(field.into()).or_default() |= 1_u64 << value;
                }
            }
            self.solver_status = Some(solver_status);
        }
        if since_epoch == epoch {
            return Ok(json!({"changed": false, "epoch": epoch}));
        }
        let plans: Vec<_> = self
            .plans
            .iter()
            .map(|stored| {
                json!({
                    "name": stored.plan.name,
                    "hash": stored.plan.hash,
                    "role": stored.plan.role,
                    "output": stored.plan.output,
                })
            })
            .collect();
        Ok(json!({"changed": true, "epoch": epoch, "plans": plans}))
    }

    /// Fetch one lowered plan from a stable epoch. Callers retry the pulse if
    /// the epoch changes between discovery and fetch.
    fn plan_get(&self, args: &Value) -> Result<Value, ControlError> {
        let expected_epoch = args
            .get("expect_epoch")
            .and_then(Value::as_u64)
            .ok_or_else(|| ControlError::Invalid("plan-get requires expect_epoch".into()))?;
        let epoch = self.epoch.load(Ordering::Acquire);
        if expected_epoch != epoch {
            return Err(ControlError::Invalid(format!(
                "stale epoch: expected {expected_epoch}, current {epoch}"
            )));
        }
        let name = args
            .get("plan")
            .and_then(Value::as_str)
            .ok_or_else(|| ControlError::Invalid("plan-get requires plan".into()))?;
        let stored = self
            .plans
            .iter()
            .find(|stored| stored.plan.name == name)
            .ok_or_else(|| ControlError::Invalid("unknown active plan".into()))?;
        Ok(json!({
            "epoch": epoch,
            "plan": stored.spec,
            "hash": stored.plan.hash,
        }))
    }

    fn agent_brief(&self, args: &Value) -> Result<Value, ControlError> {
        let since = args.get("since").and_then(Value::as_u64).unwrap_or(0);
        let top = args.get("top").and_then(Value::as_u64).unwrap_or(8).min(16) as usize;
        let selected: Vec<_> = self
            .events
            .iter()
            .filter(|event| event.seq > since)
            .take(top)
            .collect();
        let total = self.events.iter().filter(|event| event.seq > since).count();
        Ok(json!({
            "health": "ready",
            "changes": selected,
            "omitted": total.saturating_sub(selected.len()),
            "plans": self.plans.len(),
            "rows": self.batch.rows(),
            "ledger_headroom": self.ledger.max_bytes.saturating_sub(self.ledger.bytes),
            "recommended": if self.plans.is_empty() { "submit a diagnostic candidate" } else { "inspect the first obstruction or submit a sharper child" },
            "next_cursor": self.seq,
        }))
    }

    fn feature_ceiling(&self) -> Result<Value, ControlError> {
        if self.batch.rows() > u32::MAX as usize {
            return Err(ControlError::Invalid(
                "feature ceiling requires at most u32::MAX rows".into(),
            ));
        }
        let mut order: Vec<u32> = (0..self.batch.rows() as u32).collect();
        order.sort_unstable_by(|&left, &right| {
            self.batch
                .row(left as usize)
                .cmp(self.batch.row(right as usize))
                .then_with(|| left.cmp(&right))
        });
        let mut weighted_rows = 0u64;
        let mut optimal_correct = 0u64;
        let mut ambiguous_weight = 0u64;
        let mut ambiguous_groups = 0usize;
        let mut distinct_vectors = 0usize;
        let mut first_collision = None;
        let mut start = 0usize;
        while start < order.len() {
            let first = order[start] as usize;
            let mut end = start + 1;
            let mut positive = 0u64;
            let mut negative = 0u64;
            let mut positive_row = None;
            let mut negative_row = None;
            while end <= order.len() {
                if end == order.len()
                    || self.batch.row(order[end] as usize) != self.batch.row(first)
                {
                    break;
                }
                end += 1;
            }
            for &row in &order[start..end] {
                let row = row as usize;
                if self.batch.expected(row) {
                    positive += self.batch.weights[row];
                    positive_row.get_or_insert(row);
                } else {
                    negative += self.batch.weights[row];
                    negative_row.get_or_insert(row);
                }
            }
            distinct_vectors += 1;
            weighted_rows = weighted_rows.saturating_add(positive.saturating_add(negative));
            optimal_correct = optimal_correct.saturating_add(positive.max(negative));
            if positive != 0 && negative != 0 {
                ambiguous_groups += 1;
                ambiguous_weight = ambiguous_weight.saturating_add(positive + negative);
                if first_collision.is_none() {
                    first_collision = Some(json!({
                        "positive": self.batch.row_json(positive_row.unwrap()),
                        "negative": self.batch.row_json(negative_row.unwrap()),
                    }));
                }
            }
            start = end;
        }
        Ok(json!({
            "rows": self.batch.rows(),
            "weighted_rows": weighted_rows,
            "distinct_feature_vectors": distinct_vectors,
            "ambiguous_groups": ambiguous_groups,
            "ambiguous_weight": ambiguous_weight,
            "optimal_weighted_correct": optimal_correct,
            "unavoidable_weighted_errors": weighted_rows.saturating_sub(optimal_correct),
            "first_collision": first_collision,
        }))
    }

    fn group_compile(&mut self, args: &Value) -> Result<Value, ControlError> {
        let group_name = required_str(args, "group_by")?;
        let group_field = self
            .batch
            .fields
            .iter()
            .position(|field| field == group_name)
            .ok_or_else(|| ControlError::Invalid("unknown group_by field".into()))?;
        let evidence_name = required_str(args, "evidence_name")?;
        if evidence_name.is_empty()
            || evidence_name.len() > 64
            || !evidence_name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        {
            return Err(ControlError::Invalid(
                "group-compile evidence_name is not a safe slug".into(),
            ));
        }
        let mut statistics = Vec::new();
        if args.get("count").and_then(Value::as_bool).unwrap_or(true) {
            statistics.push(MultisetStatistic::Count);
        }
        for argument in ["sum", "minimum", "maximum"] {
            let names = args
                .get(argument)
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            for name in names {
                let name = name.as_str().ok_or_else(|| {
                    ControlError::Invalid(format!("{argument} fields must be strings"))
                })?;
                let field = self
                    .batch
                    .fields
                    .iter()
                    .position(|candidate| candidate == name)
                    .ok_or_else(|| {
                        ControlError::Invalid(format!("unknown aggregate field {name:?}"))
                    })?;
                statistics.push(match argument {
                    "sum" => MultisetStatistic::Sum { field },
                    "minimum" => MultisetStatistic::Minimum { field },
                    "maximum" => MultisetStatistic::Maximum { field },
                    _ => unreachable!(),
                });
            }
        }
        if statistics.is_empty() {
            return Err(ControlError::Invalid(
                "group-compile requires at least one statistic".into(),
            ));
        }
        let max_groups = args
            .get("max_groups")
            .and_then(Value::as_u64)
            .unwrap_or(1_000_000)
            .clamp(1, 1_000_000) as usize;
        let max_output_cells = args
            .get("max_output_cells")
            .and_then(Value::as_u64)
            .unwrap_or(200_000_000)
            .clamp(1, 200_000_000) as usize;
        let grouped = self.batch.aggregate_uniform_groups(
            group_field,
            &statistics,
            MultisetBounds {
                max_rows: self.batch.rows().max(1),
                max_groups,
                max_output_cells,
            },
        )?;
        let relative = PathBuf::from("evidence").join(format!("{evidence_name}.data.jsonl"));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(self.manifest.run_dir.join(&relative))?;
        let mut writer = BufWriter::new(file);
        grouped.write_jsonl(&mut writer)?;
        writer.flush()?;
        let synopsis = format!(
            "compiled {} child rows into {} parent groups",
            self.batch.rows(),
            grouped.rows()
        );
        self.record("group-compiled", &synopsis, None)?;
        Ok(json!({
            "path": relative,
            "child_rows": self.batch.rows(),
            "groups": grouped.rows(),
            "fields": grouped.fields,
            "generator": grouped.generator,
        }))
    }

    fn scope_profile(&self, args: &Value) -> Result<Value, ControlError> {
        let field = required_str(args, "field")?;
        let field_index = self
            .batch
            .fields
            .iter()
            .position(|candidate| candidate == field)
            .ok_or_else(|| ControlError::Invalid(format!("unknown scope field {field:?}")))?;
        let mut bins = [(0_u64, 0_u64, 0_u64, 0_u64); 64];
        let mut batch_observed_mask = 0_u64;
        let mut omitted_rows = 0_u64;
        for row in 0..self.batch.rows() {
            let value = self.batch.row(row)[field_index];
            let Ok(value) = u32::try_from(value) else {
                omitted_rows = omitted_rows.saturating_add(1);
                continue;
            };
            if value >= 64 {
                omitted_rows = omitted_rows.saturating_add(1);
                continue;
            }
            let weight = self.batch.weights[row];
            let bin = &mut bins[value as usize];
            bin.0 = bin.0.saturating_add(1);
            bin.1 = bin.1.saturating_add(weight);
            if self.batch.expected(row) {
                bin.2 = bin.2.saturating_add(weight);
            } else {
                bin.3 = bin.3.saturating_add(weight);
            }
            batch_observed_mask |= 1_u64 << value;
        }
        let strata: Vec<Value> = bins
            .iter()
            .enumerate()
            .filter(|(_, bin)| bin.0 != 0)
            .map(
                |(value, &(rows, weight, positive_weight, negative_weight))| {
                    json!({
                        "value": value,
                        "rows": rows,
                        "weight": weight,
                        "positive_weight": positive_weight,
                        "negative_weight": negative_weight,
                    })
                },
            )
            .collect();
        let live_observed_mask = self.live_scope_masks.get(field).copied().unwrap_or(0);
        Ok(json!({
            "field": field,
            "observed_mask": batch_observed_mask | live_observed_mask,
            "batch_observed_mask": batch_observed_mask,
            "live_observed_mask": live_observed_mask,
            "omitted_rows": omitted_rows,
            "strata": strata,
        }))
    }

    fn synthesize_tree(&mut self, args: &Value) -> Result<Value, ControlError> {
        let max_nodes = args
            .get("max_nodes")
            .and_then(Value::as_u64)
            .unwrap_or(31)
            .clamp(1, 41) as usize;
        let max_depth = args
            .get("max_depth")
            .and_then(Value::as_u64)
            .unwrap_or(8)
            .clamp(1, 16) as usize;
        let training_stratum = match (
            args.get("train_field").and_then(Value::as_str),
            args.get("train_value").and_then(Value::as_i64),
        ) {
            (None, None) => None,
            (Some(name), Some(value)) => Some((name, value)),
            _ => {
                return Err(ControlError::Invalid(
                    "train_field and train_value must be supplied together".into(),
                ))
            }
        };
        let synthesis =
            synthesize_decision_tree(&self.batch, max_nodes, max_depth, training_stratum)?;
        let plan = CompiledPlan::compile(&synthesis.plan, &self.batch.fields)?;
        let evaluation = evaluate_plan(&self.batch, &plan)?;
        let synopsis = format!(
            "tree {} nodes, {} unavoidable errors",
            synthesis.nodes,
            evaluation
                .weighted_rows
                .saturating_sub(evaluation.weighted_correct)
        );
        self.record(
            "tree-synthesized",
            &synopsis,
            Some(synthesis.plan.name.clone()),
        )?;
        Ok(
            json!({"plan": synthesis.plan, "nodes": synthesis.nodes, "depth": synthesis.depth, "training_rows": synthesis.training_rows, "evaluation": evaluation}),
        )
    }

    fn candidate_try(&mut self, args: &Value, apply: bool) -> Result<Value, ControlError> {
        let spec_value = args
            .get("plan")
            .ok_or_else(|| ControlError::Invalid("missing plan".into()))?;
        let spec: PlanSpec = serde_json::from_value(spec_value.clone())?;
        let plan = CompiledPlan::compile(&spec, &self.batch.fields)?;
        let evaluation = evaluate_plan(&self.batch, &plan)?;
        let groups = args
            .get("group_by")
            .and_then(Value::as_str)
            .map(|field| self.grouped_evaluation(&plan, field))
            .transpose()?;
        let old_epoch = self.epoch.load(Ordering::Acquire);
        if apply {
            let expected_epoch = args
                .get("expect_epoch")
                .and_then(Value::as_u64)
                .ok_or_else(|| {
                    ControlError::Invalid("candidate-apply requires expect_epoch".into())
                })?;
            if expected_epoch != old_epoch {
                return Err(ControlError::Invalid(format!(
                    "stale epoch: expected {expected_epoch}, current {old_epoch}"
                )));
            }
            if self.plans.len() >= MAX_ACTIVE_PLANS
                || self
                    .plans
                    .iter()
                    .any(|stored| stored.plan.name == plan.name)
            {
                return Err(ControlError::Invalid(
                    "plan arena full or name already active".into(),
                ));
            }
        }
        let equivalent_to = self.archive.get(&evaluation.outcome_hash).cloned();
        if equivalent_to.is_none() && self.archive.len() < MAX_ARCHIVE_CLASSES {
            self.archive
                .insert(evaluation.outcome_hash.clone(), plan.name.clone());
        }
        let first = evaluation.first_mismatch;
        let obstruction = first.map(|row| self.batch.row_json(row));
        if !apply {
            let synopsis = match first {
                Some(row) => format!("first obstruction row {row}"),
                None => "no obstruction in frozen batch".into(),
            };
            self.record("candidate-tested", &synopsis, Some(plan.name.clone()))?;
            return Ok(
                json!({"plan": plan.name, "hash": plan.hash, "equivalent_to": equivalent_to, "evaluation": evaluation, "groups": groups, "first_obstruction": obstruction}),
            );
        }
        let name = plan.name.clone();
        let hash = plan.hash.clone();
        self.plans.push(StoredPlan {
            spec,
            plan,
            evaluation: evaluation.clone(),
        });
        let new_epoch = old_epoch + 1;
        self.epoch.store(new_epoch, Ordering::Release);
        self.notify_watchers(new_epoch);
        self.record(
            "candidate-applied",
            "diagnostic plan activated",
            Some(name.clone()),
        )?;
        Ok(
            json!({"plan": name, "hash": hash, "equivalent_to": equivalent_to, "old_epoch": old_epoch, "new_epoch": new_epoch, "evaluation": evaluation, "groups": groups, "first_obstruction": obstruction}),
        )
    }

    fn candidate_batch(&mut self, args: &Value) -> Result<Value, ControlError> {
        let plans = args
            .get("plans")
            .and_then(Value::as_array)
            .ok_or_else(|| ControlError::Invalid("candidate-batch requires plans".into()))?;
        if plans.is_empty() || plans.len() > MAX_CANDIDATE_BATCH {
            return Err(ControlError::Invalid(format!(
                "candidate-batch requires 1..={MAX_CANDIDATE_BATCH} plans"
            )));
        }
        let evidence_name = required_str(args, "evidence_name")?;
        if evidence_name.is_empty()
            || evidence_name.len() > 64
            || !evidence_name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        {
            return Err(ControlError::Invalid(
                "candidate-batch evidence_name is not a safe slug".into(),
            ));
        }
        let retain = args
            .get("retain")
            .and_then(Value::as_u64)
            .unwrap_or(32)
            .clamp(1, 128) as usize;
        let byte_limit = args
            .get("max_evidence_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(self.trace_limit)
            .min(self.trace_limit);
        let relative = PathBuf::from("evidence").join(format!("{evidence_name}.jsonl"));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(self.manifest.run_dir.join(&relative))?;
        let mut writer = BufWriter::new(file);
        let mut bytes = 0_u64;
        let mut tested = 0_usize;
        let mut perfect = 0_usize;
        let mut truncated = false;
        let mut top: Vec<(u64, u64, String, Value)> = Vec::with_capacity(retain);
        for spec_value in plans {
            let spec: PlanSpec = serde_json::from_value(spec_value.clone())?;
            let plan = CompiledPlan::compile(&spec, &self.batch.fields)?;
            let evaluation = evaluate_plan(&self.batch, &plan)?;
            let equivalent_to = self.archive.get(&evaluation.outcome_hash).cloned();
            if equivalent_to.is_none() && self.archive.len() < MAX_ARCHIVE_CLASSES {
                self.archive
                    .insert(evaluation.outcome_hash.clone(), plan.name.clone());
            }
            let record = json!({
                "plan": &spec,
                "hash": &plan.hash,
                "equivalent_to": &equivalent_to,
                "evaluation": &evaluation,
            });
            let mut encoded = serde_json::to_vec(&record)?;
            encoded.push(b'\n');
            if bytes.saturating_add(encoded.len() as u64) > byte_limit {
                truncated = true;
                break;
            }
            writer.write_all(&encoded)?;
            bytes += encoded.len() as u64;
            tested += 1;
            if evaluation.weighted_correct == evaluation.weighted_rows {
                perfect += 1;
            }
            let compact = json!({
                "plan": &plan.name,
                "hash": &plan.hash,
                "weighted_correct": evaluation.weighted_correct,
                "weighted_rows": evaluation.weighted_rows,
                "false_positive": evaluation.weighted_false_positive,
                "false_negative": evaluation.weighted_false_negative,
                "outcome_hash": &evaluation.outcome_hash,
            });
            top.push((
                evaluation.weighted_correct,
                evaluation.weighted_false_positive,
                plan.name,
                compact,
            ));
            top.sort_unstable_by(|left, right| {
                right
                    .0
                    .cmp(&left.0)
                    .then_with(|| left.1.cmp(&right.1))
                    .then_with(|| left.2.cmp(&right.2))
            });
            top.truncate(retain);
        }
        writer.flush()?;
        let summaries: Vec<_> = top.into_iter().map(|entry| entry.3).collect();
        self.record(
            "candidate-batch-tested",
            &format!("tested {tested} candidates, retained {}", summaries.len()),
            None,
        )?;
        Ok(json!({
            "requested": plans.len(),
            "tested": tested,
            "perfect": perfect,
            "truncated": truncated,
            "path": relative,
            "bytes": bytes,
            "top": summaries,
        }))
    }

    fn reap_evolution(&mut self) -> Result<(), ControlError> {
        if !self
            .evolution
            .as_ref()
            .is_some_and(|job| job.handle.is_finished())
        {
            return Ok(());
        }
        let job = self.evolution.take().unwrap();
        let id = job.id;
        let path = job.relative_path;
        let completed = match job.handle.join() {
            Ok(Ok(summary)) => {
                json!({"id": id, "path": path, "state": "complete", "summary": summary})
            }
            Ok(Err(error)) => {
                json!({"id": id, "path": path, "state": "failed", "error": error.to_string()})
            }
            Err(_) => json!({
                "id": id,
                "path": path,
                "state": "failed",
                "error": "evolution worker panicked",
            }),
        };
        let synopsis = format!(
            "evolution {}",
            completed["state"].as_str().unwrap_or("failed")
        );
        self.last_evolution = Some(completed);
        self.record("evolution-finished", &synopsis, None)?;
        Ok(())
    }

    fn target_profile_reset(&mut self, args: &Value) -> Result<Value, ControlError> {
        let fields = args
            .get("fields")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                ControlError::Invalid("target-profile-reset fields must be an array".into())
            })?
            .iter()
            .map(|value| {
                value.as_str().map(str::to_owned).ok_or_else(|| {
                    ControlError::Invalid("target-profile-reset fields must contain strings".into())
                })
            })
            .collect::<Result<Box<[_]>, _>>()?;
        if fields
            .iter()
            .any(|field| !self.batch.fields.iter().any(|candidate| candidate == field))
        {
            return Err(ControlError::Invalid(
                "target-profile-reset names an unknown field".into(),
            ));
        }
        self.target_profile = Some(EvolutionTargetAccumulator::new(fields)?);
        self.record(
            "target-profile-reset",
            "operational target profile reset",
            None,
        )?;
        self.target_profile_status()
    }

    fn target_profile_observe(&mut self, args: &Value) -> Result<Value, ControlError> {
        let values = request_i64_array(args.get("values"), "target-profile-observe values")?;
        let mass = args
            .get("mass")
            .and_then(Value::as_u64)
            .ok_or_else(|| ControlError::Invalid("target-profile-observe requires mass".into()))?;
        let unit_cost = args
            .get("unit_cost")
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                ControlError::Invalid("target-profile-observe requires unit_cost".into())
            })?;
        let strategy = match args.get("strategy") {
            None => EvolutionTargetStrategy::Balanced,
            Some(Value::String(strategy)) => EvolutionTargetStrategy::parse(strategy)?,
            Some(_) => {
                return Err(ControlError::Invalid(
                    "target-profile-observe strategy must be a string".into(),
                ));
            }
        };
        let profile = self
            .target_profile
            .as_ref()
            .ok_or_else(|| ControlError::Invalid("target profile has not been reset".into()))?;
        if !profile.contains(&values)? {
            let field_indices = profile
                .fields()
                .iter()
                .map(|field| {
                    self.batch
                        .fields
                        .iter()
                        .position(|candidate| candidate == field)
                        .ok_or_else(|| {
                            ControlError::Invalid("target profile lost a frozen field".into())
                        })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let present = (0..self.batch.rows()).any(|row| {
                field_indices
                    .iter()
                    .zip(&values)
                    .all(|(&field, &value)| self.batch.row(row)[field] == value)
            });
            if !present {
                return Err(ControlError::Invalid(
                    "target-profile-observe tuple is absent from the frozen batch".into(),
                ));
            }
        }
        let profile = self
            .target_profile
            .as_mut()
            .ok_or_else(|| ControlError::Invalid("target profile has not been reset".into()))?;
        let changed = profile.observe(&values, mass, unit_cost, strategy)?;
        Ok(json!({
            "changed": changed,
            "nodes": profile.nodes(),
            "edges": profile.edges(),
        }))
    }

    fn target_profile_edge(&mut self, args: &Value) -> Result<Value, ControlError> {
        let from = request_i64_array(args.get("from"), "target-profile-edge from")?;
        let to = request_i64_array(args.get("to"), "target-profile-edge to")?;
        let kind = args
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| ControlError::Invalid("target-profile-edge requires kind".into()))?;
        let profile = self
            .target_profile
            .as_mut()
            .ok_or_else(|| ControlError::Invalid("target profile has not been reset".into()))?;
        let changed = profile.connect(&from, &to, kind)?;
        Ok(json!({
            "changed": changed,
            "nodes": profile.nodes(),
            "edges": profile.edges(),
        }))
    }

    fn target_profile_status(&self) -> Result<Value, ControlError> {
        Ok(self.target_profile.as_ref().map_or_else(
            || json!({"configured": false}),
            |profile| {
                json!({
                    "configured": true,
                    "fields": profile.fields(),
                    "nodes": profile.nodes(),
                    "edges": profile.edges(),
                })
            },
        ))
    }

    fn evolution_start(&mut self, args: &Value) -> Result<Value, ControlError> {
        self.reap_evolution()?;
        if self.evolution.is_some() {
            return Err(ControlError::Invalid(
                "an evolution job is already active".into(),
            ));
        }
        let seeds = match args.get("seeds") {
            None | Some(Value::Null) => None,
            Some(value) => Some(value.as_array().ok_or_else(|| {
                ControlError::Invalid("evolve-start seeds must be an array".into())
            })?),
        };
        if seeds.is_some_and(|seeds| seeds.len() > 32) {
            return Err(ControlError::Invalid(
                "evolve-start accepts at most 32 direct seeds".into(),
            ));
        }
        let mut lowered = Vec::with_capacity(32);
        let mut seed_hashes = BTreeSet::new();
        for seed in seeds.into_iter().flatten() {
            let spec: PlanSpec = serde_json::from_value(seed.clone())?;
            if spec.output != PlanOutput::Predicate {
                return Err(ControlError::Invalid(
                    "evolve-start accepts predicate seeds only".into(),
                ));
            }
            let compiled = CompiledPlan::compile(&spec, &self.batch.fields)?;
            if !seed_hashes.insert(compiled.hash) {
                return Err(ControlError::Invalid(
                    "evolve-start contains duplicate direct seeds".into(),
                ));
            }
            lowered.push(EvolutionSeed {
                plan: spec,
                parent_hash: None,
                source_hash: None,
                source_evidence: None,
                operator: "seed",
            });
        }
        let direct_seeds = lowered.len();
        let mut target_field_names = Vec::<String>::new();
        match args.get("target_field") {
            None | Some(Value::Null) => {}
            Some(value) => target_field_names.push(
                value
                    .as_str()
                    .ok_or_else(|| {
                        ControlError::Invalid("evolve-start target_field must be a string".into())
                    })?
                    .to_owned(),
            ),
        }
        match args.get("target_fields") {
            None | Some(Value::Null) => {}
            Some(Value::Array(values)) => {
                for value in values {
                    target_field_names.push(
                        value
                            .as_str()
                            .ok_or_else(|| {
                                ControlError::Invalid(
                                    "evolve-start target_fields must contain strings".into(),
                                )
                            })?
                            .to_owned(),
                    );
                }
            }
            Some(_) => {
                return Err(ControlError::Invalid(
                    "evolve-start target_fields must be an array".into(),
                ));
            }
        }
        if target_field_names.len() > MAX_EVOLUTION_TARGET_FIELDS {
            return Err(ControlError::Invalid(format!(
                "evolve-start accepts at most {MAX_EVOLUTION_TARGET_FIELDS} target fields"
            )));
        }
        if target_field_names.iter().collect::<BTreeSet<_>>().len() != target_field_names.len() {
            return Err(ControlError::Invalid(
                "evolve-start target fields must be distinct".into(),
            ));
        }
        let target_fields = target_field_names
            .iter()
            .map(|name| {
                self.batch
                    .fields
                    .iter()
                    .position(|field| field == name)
                    .ok_or_else(|| {
                        ControlError::Invalid(format!(
                            "evolve-start target_field {name:?} is unknown"
                        ))
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let target_field_name =
            (target_field_names.len() == 1).then(|| target_field_names[0].clone());
        let target_profile = match args.get("target_profile") {
            None | Some(Value::Null) => None,
            Some(Value::String(mode)) if mode == "current" => {
                let profile = self.target_profile.as_ref().ok_or_else(|| {
                    ControlError::Invalid("target profile has not been reset".into())
                })?;
                if profile.fields() != target_field_names {
                    return Err(ControlError::Invalid(
                        "current target profile fields do not match target_fields".into(),
                    ));
                }
                Some(profile.snapshot()?)
            }
            Some(Value::String(_)) => {
                return Err(ControlError::Invalid(
                    "evolve-start target_profile string must be \"current\"".into(),
                ));
            }
            Some(value) => Some(
                serde_json::from_value::<EvolutionTargetProfile>(value.clone()).map_err(
                    |error| {
                        ControlError::Invalid(format!(
                            "evolve-start target_profile is invalid: {error}"
                        ))
                    },
                )?,
            ),
        };
        let identity = EvolutionIdentity {
            code_commit: self.manifest.code_commit.clone(),
            presentation_hash: self.manifest.presentation_hash.clone(),
            presentation: self.batch.presentation.clone(),
            problem: self.batch.problem.clone(),
            fields: self.batch.fields.clone(),
            generator: self.batch.generator.clone(),
        };
        let resume = match args.get("resume_evidence") {
            None | Some(Value::Null) => None,
            Some(value) => Some(value.as_array().ok_or_else(|| {
                ControlError::Invalid("evolve-start resume_evidence must be an array".into())
            })?),
        };
        if resume.is_some_and(|paths| paths.len() > 8) {
            return Err(ControlError::Invalid(
                "evolve-start accepts at most eight replay archives".into(),
            ));
        }
        let resume_paths = resume
            .into_iter()
            .flatten()
            .map(|path| {
                path.as_str()
                    .ok_or_else(|| {
                        ControlError::Invalid("resume_evidence entries must be paths".into())
                    })
                    .and_then(|path| absolute_path(Path::new(path)))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let replay_capacity = 32_usize.saturating_sub(lowered.len());
        let mut loaded_archives = resume_paths
            .iter()
            .map(|path| load_evolution_archive(path, &identity, replay_capacity, 64))
            .collect::<Result<Vec<_>, _>>()?;
        let mut fragment_hashes = BTreeSet::new();
        let mut replay_fragments = Vec::with_capacity(64);
        for archive in &mut loaded_archives {
            for fragment in archive.fragments.drain(..) {
                if replay_fragments.len() == 64 {
                    break;
                }
                if fragment_hashes.insert(fragment.semantic_hash.clone()) {
                    replay_fragments.push(fragment);
                }
            }
        }
        let replayed_fragments = replay_fragments.len();
        let mut replay_archives = loaded_archives
            .into_iter()
            .map(|archive| archive.seeds.into_iter())
            .collect::<Vec<_>>();
        while lowered.len() < 32 {
            let mut observed = false;
            for archive in &mut replay_archives {
                for seed in archive.by_ref() {
                    observed = true;
                    let hash = seed.source_hash.as_ref().ok_or_else(|| {
                        ControlError::Invalid(
                            "replayed evolution seed omits its verified plan hash".into(),
                        )
                    })?;
                    if seed_hashes.insert(hash.clone()) {
                        lowered.push(seed);
                        break;
                    }
                }
                if lowered.len() == 32 {
                    break;
                }
            }
            if !observed {
                break;
            }
        }
        let replayed_seeds = lowered.len() - direct_seeds;
        if lowered.is_empty() {
            return Err(ControlError::Invalid(
                "evolve-start requires a direct or replayed seed".into(),
            ));
        }
        for seed in &lowered[direct_seeds..] {
            if seed.plan.output != PlanOutput::Predicate {
                return Err(ControlError::Invalid(
                    "replayed evolution evidence contains a non-predicate plan".into(),
                ));
            }
            CompiledPlan::compile(&seed.plan, &self.batch.fields)?;
        }
        let generations = request_usize(
            args.get("generations").and_then(Value::as_u64).unwrap_or(3),
            "generations",
        )?;
        let beam = request_usize(
            args.get("beam").and_then(Value::as_u64).unwrap_or(16),
            "beam",
        )?;
        let max_candidates = request_usize(
            args.get("max_candidates")
                .and_then(Value::as_u64)
                .unwrap_or(1_000),
            "max_candidates",
        )?;
        if !(1..=32).contains(&generations)
            || !(1..=256).contains(&beam)
            || !(1..=100_000).contains(&max_candidates)
        {
            return Err(ControlError::Invalid(
                "invalid evolution generations, beam, or candidate bound".into(),
            ));
        }
        let evidence_name = required_str(args, "evidence_name")?;
        if evidence_name.is_empty()
            || evidence_name.len() > 64
            || !evidence_name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        {
            return Err(ControlError::Invalid(
                "evolve-start evidence_name is not a safe slug".into(),
            ));
        }
        let byte_limit = args
            .get("max_evidence_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(self.trace_limit)
            .min(self.trace_limit);
        if byte_limit == 0 {
            return Err(ControlError::Invalid(
                "evolution evidence limit must be positive".into(),
            ));
        }
        let id = random_hex(12)?;
        let relative_path = PathBuf::from("evidence").join(format!("{evidence_name}-{id}.jsonl"));
        let output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(self.manifest.run_dir.join(&relative_path))?;
        let progress = Arc::new(EvolutionProgress::new());
        let worker_progress = Arc::clone(&progress);
        let batch = Arc::clone(&self.batch);
        let target_profile_mailbox = Arc::new(Mutex::new(None));
        let bounds = EvolutionBounds {
            generations,
            beam,
            max_candidates,
            byte_limit,
            target_fields: target_fields.into_boxed_slice(),
            target_profile,
            target_profile_mailbox: Arc::clone(&target_profile_mailbox),
        };
        let handle = thread::Builder::new()
            .name(format!("ergodis-evolve-{}", &id[..8]))
            .spawn(move || {
                run_evolution(
                    batch,
                    identity,
                    lowered,
                    replay_fragments,
                    output,
                    bounds,
                    worker_progress,
                )
            })?;
        self.evolution = Some(EvolutionJob {
            id: id.clone(),
            relative_path: relative_path.clone(),
            progress,
            handle,
            target_profile_mailbox,
            target_fields: target_field_names.clone().into_boxed_slice(),
        });
        self.last_evolution = None;
        self.record("evolution-started", "low-priority evolution started", None)?;
        Ok(json!({
            "id": id,
            "path": relative_path,
            "state": "running",
            "generations": generations,
            "beam": beam,
            "max_candidates": max_candidates,
            "max_evidence_bytes": byte_limit,
            "direct_seeds": direct_seeds,
            "replayed_seeds": replayed_seeds,
            "replayed_fragments": replayed_fragments,
            "target_field": target_field_name,
            "target_fields": target_field_names,
        }))
    }

    fn evolution_profile_refresh(&mut self) -> Result<Value, ControlError> {
        self.reap_evolution()?;
        let job = self
            .evolution
            .as_ref()
            .ok_or_else(|| ControlError::Invalid("no evolution job is running".into()))?;
        let profile = self
            .target_profile
            .as_ref()
            .ok_or_else(|| ControlError::Invalid("target profile has not been reset".into()))?;
        if profile.fields() != job.target_fields.as_ref() {
            return Err(ControlError::Invalid(
                "current target profile fields do not match the evolution job".into(),
            ));
        }
        let snapshot = profile.snapshot()?;
        let mailbox = Arc::clone(&job.target_profile_mailbox);
        let replaced = mailbox
            .lock()
            .map_err(|_| ControlError::Invalid("target profile mailbox is poisoned".into()))?
            .replace(snapshot)
            .is_some();
        self.record(
            "evolution-profile-refresh",
            "operational target profile refresh queued",
            None,
        )?;
        Ok(json!({"queued": true, "replaced_pending": replaced}))
    }

    fn evolution_status(&mut self) -> Result<Value, ControlError> {
        self.reap_evolution()?;
        if let Some(job) = &self.evolution {
            let profile_refresh_pending = job
                .target_profile_mailbox
                .lock()
                .map_err(|_| ControlError::Invalid("target profile mailbox is poisoned".into()))?
                .is_some();
            return Ok(json!({
                "id": job.id,
                "path": job.relative_path,
                "state": "running",
                "progress": job.progress.snapshot(),
                "profile_refresh_pending": profile_refresh_pending,
            }));
        }
        Ok(self
            .last_evolution
            .clone()
            .unwrap_or_else(|| json!({"state": "idle"})))
    }

    fn evolution_cancel(&mut self) -> Result<Value, ControlError> {
        self.reap_evolution()?;
        let Some(job) = &self.evolution else {
            return Ok(json!({"state": "idle", "cancel_requested": false}));
        };
        job.progress.cancel();
        Ok(json!({
            "id": job.id,
            "state": "running",
            "cancel_requested": true,
        }))
    }

    fn candidate_deactivate(&mut self, args: &Value) -> Result<Value, ControlError> {
        let expected_epoch = args
            .get("expect_epoch")
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                ControlError::Invalid("candidate-deactivate requires expect_epoch".into())
            })?;
        let old_epoch = self.epoch.load(Ordering::Acquire);
        if expected_epoch != old_epoch {
            return Err(ControlError::Invalid(format!(
                "stale epoch: expected {expected_epoch}, current {old_epoch}"
            )));
        }
        let name = args
            .get("plan")
            .and_then(Value::as_str)
            .ok_or_else(|| ControlError::Invalid("candidate-deactivate requires plan".into()))?;
        let index = self
            .plans
            .iter()
            .position(|stored| stored.plan.name == name)
            .ok_or_else(|| ControlError::Invalid("unknown active plan".into()))?;
        self.plans.remove(index);
        let new_epoch = old_epoch + 1;
        self.epoch.store(new_epoch, Ordering::Release);
        self.notify_watchers(new_epoch);
        self.record(
            "candidate-deactivated",
            "diagnostic plan deactivated",
            Some(name.into()),
        )?;
        Ok(json!({"plan": name, "old_epoch": old_epoch, "new_epoch": new_epoch}))
    }

    fn grouped_evaluation(
        &self,
        plan: &CompiledPlan,
        field_name: &str,
    ) -> Result<Value, ControlError> {
        let field = self
            .batch
            .fields
            .iter()
            .position(|field| field == field_name)
            .ok_or_else(|| ControlError::Invalid("unknown group_by field".into()))?;
        let mut groups: BTreeMap<i64, [u64; 6]> = BTreeMap::new();
        for row in 0..self.batch.rows() {
            let value = self.batch.row(row)[field];
            if !groups.contains_key(&value) && groups.len() == 256 {
                return Err(ControlError::Invalid(
                    "group_by produces more than 256 groups".into(),
                ));
            }
            let counts = groups.entry(value).or_default();
            let observed = plan.evaluate_value_untraced(self.batch.row(row))? != 0;
            let expected = self.batch.expected(row);
            let weight = self.batch.weights[row];
            counts[0] += 1;
            counts[1] = counts[1].saturating_add(weight);
            if observed == expected {
                counts[2] = counts[2].saturating_add(weight);
            } else if observed {
                counts[3] = counts[3].saturating_add(weight);
            } else {
                counts[4] = counts[4].saturating_add(weight);
            }
            if observed {
                counts[5] = counts[5].saturating_add(weight);
            }
        }
        let groups: Vec<_> = groups
            .into_iter()
            .map(|(value, counts)| {
                json!({
                    "value": value,
                    "rows": counts[0],
                    "weighted_rows": counts[1],
                    "weighted_correct": counts[2],
                    "weighted_false_positive": counts[3],
                    "weighted_false_negative": counts[4],
                    "weighted_true": counts[5],
                })
            })
            .collect();
        Ok(json!({"field": field_name, "groups": groups}))
    }

    fn obstruction(&self, args: &Value) -> Result<Value, ControlError> {
        let name = required_str(args, "plan")?;
        let stored = self
            .plans
            .iter()
            .find(|stored| stored.plan.name == name)
            .ok_or_else(|| ControlError::Invalid("unknown active plan".into()))?;
        let row = stored.evaluation.first_mismatch;
        Ok(match row {
            Some(row) => json!({"plan": name, "obstruction": self.batch.row_json(row)}),
            None => json!({"plan": name, "obstruction": null}),
        })
    }

    fn exceptional(&mut self, args: &Value) -> Result<Value, ControlError> {
        let name = required_str(args, "plan")?;
        let top = args
            .get("top")
            .and_then(Value::as_u64)
            .unwrap_or(8)
            .clamp(1, 32) as usize;
        let high = match args
            .get("direction")
            .and_then(Value::as_str)
            .unwrap_or("high")
        {
            "high" => true,
            "low" => false,
            _ => {
                return Err(ControlError::Invalid(
                    "exceptional direction must be high or low".into(),
                ))
            }
        };
        let stored = self
            .plans
            .iter()
            .find(|stored| stored.plan.name == name)
            .ok_or_else(|| ControlError::Invalid("unknown active plan".into()))?;
        let mut selected: Vec<(i64, usize)> = Vec::with_capacity(top);
        for row in 0..self.batch.rows() {
            let score = stored.plan.evaluate_value_untraced(self.batch.row(row))?;
            let position = selected
                .iter()
                .position(|&(other, other_row)| {
                    if high {
                        score > other || (score == other && row < other_row)
                    } else {
                        score < other || (score == other && row < other_row)
                    }
                })
                .unwrap_or(selected.len());
            if position < top {
                selected.insert(position, (score, row));
                if selected.len() > top {
                    selected.pop();
                }
            }
        }
        let rows: Vec<_> = selected
            .iter()
            .map(|&(score, row)| json!({"score": score, "state": self.batch.row_json(row)}))
            .collect();
        let synopsis = selected.first().map_or_else(
            || "no exceptional state".into(),
            |&(score, row)| format!("top exceptional row {row}, score {score}"),
        );
        self.record("exceptional-query", &synopsis, Some(name.into()))?;
        Ok(json!({
            "plan": name,
            "direction": if high { "high" } else { "low" },
            "top": rows,
            "examined": self.batch.rows(),
        }))
    }

    fn trace(&mut self, args: &Value) -> Result<Value, ControlError> {
        let name = required_str(args, "plan")?;
        let row = request_usize(
            args.get("row")
                .and_then(Value::as_u64)
                .ok_or_else(|| ControlError::Invalid("missing row".into()))?,
            "row",
        )?;
        let max_records = args
            .get("max_records")
            .and_then(Value::as_u64)
            .unwrap_or(128)
            .min(MAX_PLAN_OPS as u64) as usize;
        if row >= self.batch.rows() {
            return Err(ControlError::Invalid("trace row out of range".into()));
        }
        let stored = self
            .plans
            .iter()
            .find(|stored| stored.plan.name == name)
            .ok_or_else(|| ControlError::Invalid("unknown active plan".into()))?;
        let mut values = Vec::with_capacity(stored.plan.op_count().min(max_records));
        let observed = stored
            .plan
            .evaluate_value(self.batch.row(row), Some(&mut values))?;
        let truncated = stored.plan.op_count() > max_records;
        values.truncate(max_records);
        let trace = json!({
            "schema": SCHEMA,
            "run_id": self.manifest.run_id,
            "plan": name,
            "plan_hash": stored.plan.hash,
            "row": self.batch.row_json(row),
            "observed": observed,
            "op_results": values,
            "truncated": truncated,
        });
        let (hash, bytes) = json_hash_and_len(&trace)?;
        if bytes > self.trace_limit {
            return Err(ControlError::Invalid(
                "trace exceeds configured file limit".into(),
            ));
        }
        let hash = hash.to_hex().to_string();
        let relative = PathBuf::from("evidence").join(format!("trace-{}.json", &hash[..20]));
        write_create_json_compact(&self.manifest.run_dir.join(&relative), &trace)?;
        self.record(
            "trace-written",
            "localized trace captured",
            Some(name.into()),
        )?;
        Ok(
            json!({"path": relative, "hash": hash, "bytes": bytes, "records": values.len(), "truncated": truncated}),
        )
    }

    fn note(&mut self, args: &Value) -> Result<Value, ControlError> {
        let text = required_str(args, "text")?;
        if text.len() > 512 || text.contains('\n') {
            return Err(ControlError::Invalid(
                "note must be one line of at most 512 bytes".into(),
            ));
        }
        self.record("note", text, None)?;
        Ok(json!({"event": self.seq}))
    }

    fn record(
        &mut self,
        kind: &str,
        synopsis: &str,
        plan: Option<String>,
    ) -> Result<(), ControlError> {
        self.seq += 1;
        let event = Event {
            seq: self.seq,
            epoch: self.epoch.load(Ordering::Relaxed),
            kind: kind.into(),
            synopsis: synopsis.into(),
            plan,
        };
        self.ledger.append(&event)?;
        if self.events.len() == EVENT_RING {
            self.events.pop_front();
        }
        self.events.push_back(event);
        Ok(())
    }

    fn success_response(&self, request_id: u64, result: Value) -> Response {
        Response {
            schema: SCHEMA.into(),
            request_id,
            run_id: self.manifest.run_id.clone(),
            epoch: self.epoch.load(Ordering::Acquire),
            ok: true,
            result,
        }
    }

    fn error_response(&self, request_id: u64, message: impl Into<String>) -> Response {
        Response {
            schema: SCHEMA.into(),
            request_id,
            run_id: self.manifest.run_id.clone(),
            epoch: self.epoch.load(Ordering::Acquire),
            ok: false,
            result: json!({"error": message.into()}),
        }
    }
}

pub fn send_request(
    manifest: &Manifest,
    op: &str,
    args: Value,
    max_bytes: usize,
) -> Result<Response, ControlError> {
    let request = Request {
        schema: SCHEMA.into(),
        request_id: next_client_request_id(),
        run_id: manifest.run_id.clone(),
        nonce: manifest.nonce.clone(),
        max_bytes: max_bytes.min(MAX_FRAME_BYTES),
        op: op.into(),
        args,
    };
    let encoded = serde_json::to_vec(&request)?;
    let mut stream = UnixStream::connect(&manifest.socket)?;
    stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT))?;
    stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT))?;
    write_frame(&mut stream, &encoded)?;
    let response = read_frame(&mut stream)?;
    let response: Response = serde_json::from_slice(&response)?;
    if response.schema != SCHEMA
        || response.request_id != request.request_id
        || response.run_id != manifest.run_id
    {
        return Err(ControlError::Invalid("response handshake rejected".into()));
    }
    Ok(response)
}

fn next_client_request_id() -> u64 {
    loop {
        let sequence = NEXT_CLIENT_REQUEST_ID.fetch_add(1, Ordering::Relaxed) as u32;
        if sequence != 0 {
            return (u64::from(std::process::id()) << 32) | u64::from(sequence);
        }
    }
}

pub fn read_manifest(run_dir: &Path) -> Result<Manifest, ControlError> {
    let file = File::open(run_dir.join("manifest.json"))?;
    let capacity = file.metadata()?.len().min(MAX_FRAME_BYTES as u64) as usize;
    let mut encoded = Vec::with_capacity(capacity);
    file.take(MAX_FRAME_BYTES as u64 + 1)
        .read_to_end(&mut encoded)?;
    if encoded.len() > MAX_FRAME_BYTES {
        return Err(ControlError::Invalid(
            "manifest exceeds protocol frame bound".into(),
        ));
    }
    let manifest: Manifest = serde_json::from_slice(&encoded)?;
    if manifest.schema != SCHEMA {
        return Err(ControlError::Invalid("unsupported manifest schema".into()));
    }
    Ok(manifest)
}

fn required_str<'a>(value: &'a Value, key: &str) -> Result<&'a str, ControlError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ControlError::Invalid(format!("missing {key}")))
}

fn request_usize(value: u64, name: &str) -> Result<usize, ControlError> {
    usize::try_from(value)
        .map_err(|_| ControlError::Invalid(format!("{name} exceeds the platform index range")))
}

fn random_hex(bytes: usize) -> Result<String, ControlError> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut random = vec![0u8; bytes];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    let mut encoded = String::with_capacity(bytes.saturating_mul(2));
    for byte in random {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Ok(encoded)
}

fn absolute_path(path: &Path) -> Result<PathBuf, ControlError> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()?.join(path))
    }
}

fn default_socket(run_id: &str, nonce: &str) -> Result<PathBuf, ControlError> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| {
        ControlError::Invalid("XDG_RUNTIME_DIR is unavailable; provide --socket".into())
    })?;
    absolute_path(
        &PathBuf::from(runtime)
            .join("ergodis")
            // SAFETY: libc_uid only calls getuid, which has no preconditions.
            .join(unsafe { libc_uid() }.to_string())
            .join(format!("{}-{}.sock", &run_id[..12], &nonce[..12])),
    )
}

#[cfg(unix)]
unsafe fn libc_uid() -> u32 {
    // SAFETY: getuid has no preconditions and no memory effects.
    unsafe extern "C" {
        fn getuid() -> u32;
    }
    // SAFETY: getuid has no preconditions and does not access caller memory.
    unsafe { getuid() }
}

fn hash_file(path: &Path) -> Result<String, ControlError> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut hasher = blake3::Hasher::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

fn write_create_json(path: &Path, value: &impl Serialize) -> Result<(), ControlError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    serde_json::to_writer_pretty(&mut file, value)?;
    file.write_all(b"\n")?;
    Ok(())
}

struct HashCounter {
    hasher: blake3::Hasher,
    bytes: u64,
}

impl Write for HashCounter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.hasher.update(buffer);
        self.bytes = self.bytes.saturating_add(buffer.len() as u64);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn json_hash_and_len(
    value: &(impl Serialize + ?Sized),
) -> Result<(blake3::Hash, u64), ControlError> {
    let mut counter = HashCounter {
        hasher: blake3::Hasher::new(),
        bytes: 0,
    };
    serde_json::to_writer(&mut counter, value)?;
    Ok((counter.hasher.finalize(), counter.bytes))
}

fn write_create_json_compact(
    path: &Path,
    value: &(impl Serialize + ?Sized),
) -> Result<(), ControlError> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer(&mut writer, value)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

fn write_frame(stream: &mut UnixStream, bytes: &[u8]) -> Result<(), ControlError> {
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(ControlError::Invalid("frame exceeds limit".into()));
    }
    stream.write_all(&(bytes.len() as u32).to_le_bytes())?;
    stream.write_all(bytes)?;
    Ok(())
}

fn read_frame(stream: &mut UnixStream) -> Result<Vec<u8>, ControlError> {
    let mut prefix = [0u8; 4];
    stream.read_exact(&mut prefix)?;
    let length = u32::from_le_bytes(prefix) as usize;
    if length > MAX_FRAME_BYTES {
        return Err(ControlError::Invalid("frame exceeds limit".into()));
    }
    let mut bytes = vec![0u8; length];
    stream.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn write_response(
    stream: &mut UnixStream,
    response: Response,
    max_bytes: usize,
) -> Result<(), ControlError> {
    let bytes = serde_json::to_vec(&response)?;
    if bytes.len() > max_bytes {
        return Err(ControlError::Invalid("response exceeds limit".into()));
    }
    write_frame(stream, &bytes)
}

#[cfg(test)]
mod tests;
