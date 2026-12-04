//! Versioned, bounded logical documents for necessary-coordinate reductions.
//!
//! Parsing, validation and admission are cold. Execution lowers to the existing
//! composition solver; this module is neither a general IR nor an authority
//! deserializer. See `docs/language-semantics.md` for the observable contract.

use crate::admission::{
    check_reduction, solve_reduction, AdmissionError, AdmissionOutcome, AdmissionReceipt,
    CheckBudget, CompositionProblem, Coverage, ReductionCandidate, SearchMode,
};
use crate::{CostTable, Matrix};
use serde::{Deserialize, Serialize};
use thiserror::Error;

const MAX_JSON_BYTES: usize = 1 << 20;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    pub values: Vec<u8>,
    pub cost: u32,
}

/// Matrices are flat, row-major GF(2) arrays. Blocks have shape
/// output_rows × inner_rows; labels inner_rows × inner_cols.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Problem {
    pub inner_rows: u32,
    pub inner_cols: u32,
    pub output_rows: u32,
    pub labels: Vec<Label>,
    pub blocks: Vec<Vec<u8>>,
    pub target: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Validation {
    Check,
    Skip,
}

/// Fixed-width wire integers have the same range on native and WASM hosts.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub max_assignments: u32,
    pub max_cell_updates: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub schema: u32,
    pub problem: Problem,
    pub candidate: ReductionCandidate,
    pub mode: SearchMode,
    pub validation: Validation,
    pub budget: Budget,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub cost: u32,
    pub local_labels: Vec<Vec<u8>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "status", deny_unknown_fields)]
pub enum Execution {
    Refuted {
        schema: u32,
        mode: SearchMode,
        choices: Vec<u32>,
        rejected_block: u32,
        local_labels: Vec<Vec<u8>>,
    },
    Solved {
        schema: u32,
        mode: SearchMode,
        /// "Admitted" or "Unchecked"; never inferred from origin or mode.
        validation: String,
        coverage: String,
        receipt: Option<AdmissionReceipt>,
        answer: Option<Answer>,
        retained_labels: u32,
        transitions: u64,
    },
}

#[derive(Debug, Error)]
pub enum LanguageError {
    #[error("document exceeds the 1048576-byte input limit")]
    InputLimit,
    #[error("unsupported reduction document schema")]
    Schema,
    #[error("invalid matrix shape, field element or bounded domain")]
    Domain,
    #[error("maximum canonical local cost times block count exceeds u32")]
    CostRange,
    #[error("proof-generating documents require Check validation")]
    MissingCheck,
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Admission(#[from] AdmissionError),
}

fn checked_matrix(rows: usize, cols: usize, values: &[u8]) -> Result<Matrix, LanguageError> {
    if values.len() != rows * cols || values.iter().any(|value| *value > 1) {
        return Err(LanguageError::Domain);
    }
    Matrix::new::<2>(rows, cols, values.to_vec()).map_err(|_| LanguageError::Domain)
}

/// Validate and compile a bounded problem for independent checking and solving.
/// This cold boundary applies the same canonicalization and cost-range checks
/// as one-shot reduction documents; it grants no reduction authority.
pub fn compile_problem(input: &Problem) -> Result<CompositionProblem, LanguageError> {
    prepare_problem(input).map(|prepared| prepared.problem)
}

pub(crate) struct PreparedProblem {
    pub problem: CompositionProblem,
    pub canonical: Vec<(Matrix, u32)>,
}

// Shared cold construction boundary for one-shot documents and campaigns.
pub(crate) fn prepare_problem(input: &Problem) -> Result<PreparedProblem, LanguageError> {
    // Cap each dimension BEFORE converting/multiplying, including on wasm32.
    if !(1..=64).contains(&input.inner_rows)
        || !(1..=64).contains(&input.inner_cols)
        || !(1..=64).contains(&input.output_rows)
        || input.inner_rows * input.inner_cols > 64
        || input.output_rows * input.inner_cols > 64
        || input.labels.is_empty()
        || input.labels.len() > 64
        || input.blocks.is_empty()
        || input.blocks.len() > 8
    {
        return Err(LanguageError::Domain);
    }
    let rows = input.inner_rows as usize;
    let cols = input.inner_cols as usize;
    let output_rows = input.output_rows as usize;
    let labels = input
        .labels
        .iter()
        .map(|label| Ok((checked_matrix(rows, cols, &label.values)?, label.cost)))
        .collect::<Result<Vec<_>, LanguageError>>()?;
    let inner =
        CostTable::from_entries::<2>(rows, cols, labels).map_err(|_| LanguageError::Domain)?;
    let canonical = inner.entries::<2>().map_err(|_| LanguageError::Domain)?;
    let maximum_cost = canonical.iter().map(|(_, cost)| *cost).max().unwrap_or(0);
    // A conservative, target-independent bound avoids backend-dependent overflow
    // on intermediate states, even if the queried optimum would fit in u32.
    if u64::from(maximum_cost) * input.blocks.len() as u64 > u64::from(u32::MAX) {
        return Err(LanguageError::CostRange);
    }
    let blocks = input
        .blocks
        .iter()
        .map(|block| checked_matrix(output_rows, rows, block))
        .collect::<Result<Vec<_>, _>>()?;
    let target = checked_matrix(output_rows, cols, &input.target)?;
    let problem = CompositionProblem::new(blocks, &inner, target)?;
    Ok(PreparedProblem { problem, canonical })
}

/// Evaluate a validated bounded document. A refutation stops before compilation;
/// skipping validation is permitted only with explicitly restricted coverage.
/// Tied optima may return any optimal witness; witness bytes are not semantics.
pub fn execute(document: &Document) -> Result<Execution, LanguageError> {
    if document.schema != 1 {
        return Err(LanguageError::Schema);
    }
    if document.validation == Validation::Skip && document.mode == SearchMode::ProofGenerating {
        return Err(LanguageError::MissingCheck);
    }
    let PreparedProblem { problem, canonical } = prepare_problem(&document.problem)?;
    let admission = match document.validation {
        Validation::Skip => None,
        Validation::Check => match check_reduction(
            &problem,
            &document.candidate,
            CheckBudget {
                max_assignments: u64::from(document.budget.max_assignments),
                max_cell_updates: u64::from(document.budget.max_cell_updates),
            },
        )? {
            AdmissionOutcome::Admitted(admission) => Some(admission),
            AdmissionOutcome::Refuted(counterexample) => {
                let local_labels = counterexample
                    .choices
                    .iter()
                    .map(|choice| canonical[*choice as usize].0.as_slice().to_vec())
                    .collect();
                return Ok(Execution::Refuted {
                    schema: 1,
                    mode: document.mode,
                    choices: counterexample.choices,
                    rejected_block: counterexample.rejected_block,
                    local_labels,
                });
            }
        },
    };
    let run = solve_reduction(
        &problem,
        &document.candidate,
        document.mode,
        admission.as_ref(),
    )?;
    Ok(Execution::Solved {
        schema: 1,
        mode: run.mode,
        validation: if admission.is_some() {
            "Admitted"
        } else {
            "Unchecked"
        }
        .into(),
        coverage: match run.coverage {
            Coverage::CompleteFiniteProblem => "CompleteFiniteProblem",
            Coverage::RestrictedOnly => "RestrictedOnly",
        }
        .into(),
        receipt: admission.map(|admission| admission.receipt().clone()),
        answer: run.answer.map(|answer| Answer {
            cost: answer.cost,
            local_labels: answer
                .local_labels
                .iter()
                .map(|label| label.as_slice().to_vec())
                .collect(),
        }),
        retained_labels: run.retained_labels as u32,
        transitions: run.transitions,
    })
}

/// Bounded UTF-8 JSON boundary shared by native and browser hosts. Unknown and
/// duplicate struct fields fail decoding; serialized receipts cannot be inputs.
pub fn execute_json(input: &str) -> Result<String, LanguageError> {
    if input.len() > MAX_JSON_BYTES {
        return Err(LanguageError::InputLimit);
    }
    let document: Document = serde_json::from_str(input)?;
    Ok(serde_json::to_string(&execute(&document)?)?)
}
