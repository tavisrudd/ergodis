//! Portable bounded scalar-plan language and feature-batch evaluation.
//!
//! This module owns logical plan syntax, text lowering, compilation and the
//! allocation-free row evaluator. Hosts supply bytes/readers; they own paths,
//! sockets, persistence and scheduling.

use std::io;

pub const DATA_SCHEMA: &str = "ergodis-campaign-data-v0";
pub const PLAN_SCHEMA: &str = "ergodis-attack-plan-v0";
pub const MAX_PLAN_OPS: usize = 128;
pub const MAX_PLAN_STACK: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum ScalarError {
    #[error("cannot evaluate an empty feature batch")]
    EmptyBatch,
    #[error("batch field schema differs from the compiled plan")]
    FieldSchemaMismatch,
    #[error("I/O failure: {0}")]
    Io(#[from] io::Error),
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Invalid(String),
}

mod text;
mod vm;

pub use text::{
    format_expression_plan, format_plan_expression, format_plan_name, lex_plan_text,
    parse_and_lower_plan, parse_expression_plan, parse_plan_expression, parse_plan_i64_literal,
    parse_plan_u64_literal, validate_plan_name, PlanTextToken, PlanTextTokenKind,
    MAX_PLAN_TEXT_BYTES, MAX_PLAN_TEXT_TOKENS,
};
pub use vm::{
    evaluate_plan, feature_term_program, CompiledPlan, Evaluation, ExpressionPlanSpec,
    FeatureBatch, FeatureBatchReadLimits, FeatureGeneratorProvenance, PlanDocument, PlanExpr,
    PlanOp, PlanOutput, PlanRole, PlanScope, PlanSpec,
};
#[cfg(feature = "native")]
pub(crate) use vm::{evaluate_plan_cascaded, PreparedEvaluation};
