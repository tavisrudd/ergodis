//! Bounded, synchronous campaign transitions over the portable reduction pilot.
//!
//! State is private. Checkpoints contain replay requests and observed reports,
//! never serialized authority. Restoring reruns every bounded check and solve.

use ergodis::admission::{
    check_reduction, solve_reduction, Admission, AdmissionError, AdmissionOutcome,
    AdmissionReceipt, CheckBudget, CompositionProblem, ContentId, Coverage, ReductionCandidate,
    SearchMode,
};
use ergodis::reduction_language::{compile_problem, Budget, LanguageError, Problem};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use thiserror::Error;

const MAX_EVENTS: u32 = 128;
const MAX_CHECKPOINT_BYTES: usize = 4 << 20;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub max_events: u32,
    pub max_check_assignments: u32,
    pub max_check_cell_updates: u32,
    pub max_executions: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CampaignSpec {
    pub schema: u32,
    pub problem: Problem,
    pub initial_candidate: ReductionCandidate,
    pub mode: SearchMode,
    pub limits: Limits,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "command", deny_unknown_fields)]
pub enum Command {
    Propose { candidate: ReductionCandidate },
    Check { budget: Budget },
    Execute,
    Cancel,
    Resume,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Active,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Evidence {
    Unchecked,
    Admitted,
    Refuted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunCoverage {
    CompleteFiniteProblem,
    RestrictedOnly,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refutation {
    pub choices: Vec<u32>,
    pub rejected_block: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunReport {
    pub candidate_revision: u32,
    pub coverage: RunCoverage,
    pub cost: Option<u32>,
    pub local_labels: Vec<Vec<u8>>,
    pub retained_labels: u32,
    pub transitions: u64,
}

/// Observed state only. Deserializing this report cannot construct a Campaign.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub candidate_revision: u32,
    pub candidate: ContentId,
    pub problem: ContentId,
    pub mode: SearchMode,
    pub phase: Phase,
    pub evidence: Evidence,
    pub receipt: Option<AdmissionReceipt>,
    pub refutation: Option<Refutation>,
    pub result: Option<RunReport>,
    pub spent_assignments: u32,
    pub spent_cell_updates: u32,
    pub executions: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Proposed,
    Admitted,
    Refuted,
    CheckIncomplete,
    BudgetExhausted,
    Executed,
    MissingAdmission,
    Paused,
    Cancelled,
    Resumed,
    Failed { message: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub sequence: u32,
    pub outcome: Outcome,
    pub snapshot: Snapshot,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    command: Command,
    transition: Transition,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Checkpoint {
    schema: u32,
    spec: CampaignSpec,
    records: Vec<Record>,
    digest: ContentId,
}

#[derive(Debug, Error)]
pub enum CampaignError {
    #[error("unsupported campaign schema or bounded limits")]
    Specification,
    #[error("campaign event limit reached")]
    EventLimit,
    #[error("checkpoint exceeds byte or event limits")]
    CheckpointLimit,
    #[error("checkpoint digest or replayed transitions differ")]
    Replay,
    #[error(transparent)]
    Language(#[from] LanguageError),
    #[error(transparent)]
    Admission(#[from] AdmissionError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub struct Campaign {
    spec: CampaignSpec,
    problem: CompositionProblem,
    candidate: ReductionCandidate,
    candidate_id: ContentId,
    revision: u32,
    phase: Phase,
    admission: Option<Admission>,
    refutation: Option<Refutation>,
    result: Option<RunReport>,
    spent_assignments: u32,
    spent_cells: u32,
    executions: u32,
    records: Vec<Record>,
}

impl Campaign {
    pub fn new(spec: CampaignSpec) -> Result<Self, CampaignError> {
        if spec.schema != 1
            || !(1..=MAX_EVENTS).contains(&spec.limits.max_events)
            || spec.limits.max_executions > MAX_EVENTS
        {
            return Err(CampaignError::Specification);
        }
        let problem = compile_problem(&spec.problem)?;
        let candidate_id = validate_candidate(&spec.problem, &spec.initial_candidate)?;
        Ok(Self {
            candidate: spec.initial_candidate.clone(),
            candidate_id,
            problem,
            revision: 0,
            phase: Phase::Active,
            admission: None,
            refutation: None,
            result: None,
            spent_assignments: 0,
            spent_cells: 0,
            executions: 0,
            records: Vec::with_capacity(spec.limits.max_events as usize),
            spec,
        })
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            candidate_revision: self.revision,
            candidate: self.candidate_id,
            problem: self.problem.identity(),
            mode: self.spec.mode,
            phase: self.phase,
            evidence: if self.admission.is_some() {
                Evidence::Admitted
            } else if self.refutation.is_some() {
                Evidence::Refuted
            } else {
                Evidence::Unchecked
            },
            receipt: self.admission.as_ref().map(|a| a.receipt().clone()),
            refutation: self.refutation.clone(),
            result: self.result.clone(),
            spent_assignments: self.spent_assignments,
            spent_cell_updates: self.spent_cells,
            executions: self.executions,
        }
    }

    /// Commands are atomic and synchronous. Cancel gates later commands; it
    /// cannot interrupt a checker/solver already running in this call.
    pub fn apply(&mut self, command: Command) -> Result<Transition, CampaignError> {
        if self.records.len() >= self.spec.limits.max_events as usize {
            return Err(CampaignError::EventLimit);
        }
        // Paused commands are still logged. Validate proposal size/shape before
        // that gate so cancellation cannot bypass bounded log construction.
        if let Command::Propose { candidate } = &command {
            validate_candidate(&self.spec.problem, candidate)?;
        }
        let outcome = match &command {
            Command::Cancel => {
                self.phase = Phase::Cancelled;
                Outcome::Cancelled
            }
            Command::Resume => {
                self.phase = Phase::Active;
                Outcome::Resumed
            }
            _ if self.phase == Phase::Cancelled => Outcome::Paused,
            Command::Propose { candidate } => {
                // Validate before mutation so a malformed proposal is atomic.
                let id = validate_candidate(&self.spec.problem, candidate)?;
                self.candidate = candidate.clone();
                self.candidate_id = id;
                self.revision += 1; // At most MAX_EVENTS accepted commands.
                self.admission = None;
                self.refutation = None;
                self.result = None;
                Outcome::Proposed
            }
            Command::Check { budget } => self.check(*budget),
            Command::Execute => self.execute(),
        };
        let transition = Transition {
            sequence: self.records.len() as u32 + 1,
            outcome,
            snapshot: self.snapshot(),
        };
        self.records.push(Record {
            command,
            transition: transition.clone(),
        });
        Ok(transition)
    }

    fn check(&mut self, budget: Budget) -> Outcome {
        let limits = &self.spec.limits;
        if budget.max_assignments > limits.max_check_assignments - self.spent_assignments
            || budget.max_cell_updates > limits.max_check_cell_updates - self.spent_cells
        {
            return Outcome::BudgetExhausted;
        }
        // Conservative reservation: no refund for early refutation or a budget
        // too small for the full checker. Resume/proposals do not reset spend.
        self.spent_assignments += budget.max_assignments;
        self.spent_cells += budget.max_cell_updates;
        match check_reduction(
            &self.problem,
            &self.candidate,
            CheckBudget {
                max_assignments: u64::from(budget.max_assignments),
                max_cell_updates: u64::from(budget.max_cell_updates),
            },
        ) {
            Ok(AdmissionOutcome::Admitted(admission)) => {
                self.admission = Some(admission);
                self.refutation = None;
                // Existing unchecked results are NOT retroactively upgraded.
                Outcome::Admitted
            }
            Ok(AdmissionOutcome::Refuted(counterexample)) => {
                self.admission = None;
                self.refutation = Some(Refutation {
                    choices: counterexample.choices,
                    rejected_block: counterexample.rejected_block,
                });
                Outcome::Refuted
            }
            Err(AdmissionError::Budget) => Outcome::CheckIncomplete,
            Err(error) => Outcome::Failed {
                message: error.to_string(),
            },
        }
    }

    fn execute(&mut self) -> Outcome {
        if self.spec.mode == SearchMode::ProofGenerating && self.admission.is_none() {
            return Outcome::MissingAdmission;
        }
        if self.executions >= self.spec.limits.max_executions {
            return Outcome::BudgetExhausted;
        }
        self.executions += 1;
        match solve_reduction(
            &self.problem,
            &self.candidate,
            self.spec.mode,
            self.admission.as_ref(),
        ) {
            Ok(run) => {
                self.result = Some(RunReport {
                    candidate_revision: self.revision,
                    coverage: match run.coverage {
                        Coverage::CompleteFiniteProblem => RunCoverage::CompleteFiniteProblem,
                        Coverage::RestrictedOnly => RunCoverage::RestrictedOnly,
                    },
                    cost: run.answer.as_ref().map(|answer| answer.cost),
                    local_labels: run
                        .answer
                        .map(|answer| {
                            answer
                                .local_labels
                                .iter()
                                .map(|label| label.as_slice().to_vec())
                                .collect()
                        })
                        .unwrap_or_default(),
                    retained_labels: run.retained_labels as u32,
                    transitions: run.transitions,
                });
                Outcome::Executed
            }
            Err(error) => Outcome::Failed {
                message: error.to_string(),
            },
        }
    }

    pub fn checkpoint_json(&self) -> Result<String, CampaignError> {
        let checkpoint = Checkpoint {
            schema: 1,
            spec: self.spec.clone(),
            records: self.records.clone(),
            digest: checkpoint_digest(&self.spec, &self.records)?,
        };
        let output = serde_json::to_string(&checkpoint)?;
        if output.len() > MAX_CHECKPOINT_BYTES {
            return Err(CampaignError::CheckpointLimit);
        }
        Ok(output)
    }

    /// Replay all commands and compare every observed transition. Digest is
    /// corruption detection, not authenticity; changing it cannot bypass checks.
    /// Replay spends the saved campaign's logical budgets again, not fresh ones.
    pub fn restore_json(input: &str) -> Result<Self, CampaignError> {
        if input.len() > MAX_CHECKPOINT_BYTES {
            return Err(CampaignError::CheckpointLimit);
        }
        let checkpoint: Checkpoint = serde_json::from_str(input)?;
        if checkpoint.schema != 1
            || checkpoint.records.len() > MAX_EVENTS as usize
            || checkpoint.records.len() > checkpoint.spec.limits.max_events as usize
        {
            return Err(CampaignError::CheckpointLimit);
        }
        let mut campaign = Self::new(checkpoint.spec)?;
        if checkpoint.digest != checkpoint_digest(&campaign.spec, &checkpoint.records)? {
            return Err(CampaignError::Replay);
        }
        for record in checkpoint.records {
            let actual = campaign.apply(record.command)?;
            if actual != record.transition {
                return Err(CampaignError::Replay);
            }
        }
        Ok(campaign)
    }
}

fn validate_candidate(
    problem: &Problem,
    candidate: &ReductionCandidate,
) -> Result<ContentId, CampaignError> {
    let identity = candidate.identity()?;
    if candidate.parameters.coordinate >= problem.inner_rows * problem.inner_cols {
        return Err(AdmissionError::Parameter.into());
    }
    Ok(identity)
}

fn checkpoint_digest(spec: &CampaignSpec, records: &[Record]) -> Result<ContentId, CampaignError> {
    let mut hash = Sha256::new();
    hash.update(b"ergodis/campaign-replay/v1");
    hash.update(serde_json::to_vec(&(spec, records))?);
    Ok(hash.finalize().into())
}
