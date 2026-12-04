//! Opt-in replay of Rel source through weighted projection and detached checking.
//!
//! The source parser, admission, and lowering are the same implementation used
//! to create the projection. This boundary checks consistency and weighted
//! result correctness independently after projection; it does not provide an
//! independent proof of the Rel-to-weighted lowering itself.

use ergodis_contract::weighted::{self, WeightedResult};
use ergodis_verify::weighted::{self as detached, VerificationRecord};
use thiserror::Error;

use crate::rel_weighted_run::RelWeightedPipelineResult;
use ergodis_rel_frontend::{Limits, Workspace};

/// Failure stage while replaying source text and checking its weighted result.
#[derive(Debug, Error)]
pub enum RelWeightedSourceCheckError {
    #[error("could not allocate bounded Rel workspace: {0}")]
    Workspace(#[source] std::collections::TryReserveError),
    #[error("Rel source did not parse: {0:?}")]
    Parse(ergodis_rel_frontend::Failure),
    #[error("Rel source admission failed: {0:?}")]
    Admission(ergodis_rel_frontend::SemanticFailure),
    #[error("Rel source lowering failed: {0:?}")]
    Lowering(ergodis_rel_frontend::LowerFailure),
    #[error("Rel weighted projection failed: {0:?}")]
    Projection(ergodis_rel_frontend::LowerFailure),
    #[error("weighted source or result binding failed: {0}")]
    Binding(#[source] ergodis_contract::rule_contract::Error),
    #[error("detached weighted checker refused the result: {0}")]
    Checker(#[source] ergodis_verify::weighted::CheckError),
    #[error("seeded downstream replay failed: {0:?}")]
    Downstream(crate::rel_stratified::Error),
    #[error("caller downstream closure, readout, or dictionary differs from checked replay")]
    DownstreamMismatch,
}

/// Reparse source, check its weighted result, then replay and compare the
/// downstream Boolean closure from the checked weighted seed.
pub fn verify_pipeline_source_result(
    source_text: &[u8],
    limits: Limits,
    result: &RelWeightedPipelineResult,
) -> Result<VerificationRecord, RelWeightedSourceCheckError> {
    let mut workspace = Workspace::new(limits).map_err(RelWeightedSourceCheckError::Workspace)?;
    let mut parsed = workspace
        .parse(source_text)
        .map_err(RelWeightedSourceCheckError::Parse)?;
    parsed
        .admit()
        .map_err(RelWeightedSourceCheckError::Admission)?;
    parsed
        .lower()
        .map_err(RelWeightedSourceCheckError::Lowering)?;
    let projection =
        crate::rel_weighted::project_checked_for_pipeline(workspace.rir(), source_text)
            .map_err(RelWeightedSourceCheckError::Projection)?;
    let source_bytes = weighted::encode_weighted_admitted(&projection.source)
        .map_err(RelWeightedSourceCheckError::Binding)?;
    let result_bytes =
        weighted::encode_weighted_result_for_source(&result.weighted, &projection.source)
            .map_err(RelWeightedSourceCheckError::Binding)?;
    let envelope = weighted::encode_weighted_envelope(weighted::WeightedEnvelope {
        source_id: weighted::weighted_identity(&source_bytes),
        result_id: weighted::weighted_result_identity(&result_bytes),
    });
    let record = detached::verify(&source_bytes, &result_bytes, &envelope)
        .map_err(RelWeightedSourceCheckError::Checker)?;

    verify_pipeline_downstream(
        workspace.rir(),
        source_text,
        &projection,
        &result.weighted,
        result.downstream(),
    )?;
    Ok(record)
}

/// Verify a caller-supplied weighted result claim and its seeded downstream
/// closure against replayed Rel source. The supplied envelope is checked
/// unchanged, so its prepared-source identity remains part of the claim.
pub fn verify_pipeline_source_claim(
    source_text: &[u8],
    limits: Limits,
    result_bytes: &[u8],
    envelope_bytes: &[u8],
    downstream: &crate::rel_stratified::Stratified,
) -> Result<VerificationRecord, RelWeightedSourceCheckError> {
    let mut workspace = Workspace::new(limits).map_err(RelWeightedSourceCheckError::Workspace)?;
    let mut parsed = workspace
        .parse(source_text)
        .map_err(RelWeightedSourceCheckError::Parse)?;
    parsed
        .admit()
        .map_err(RelWeightedSourceCheckError::Admission)?;
    parsed
        .lower()
        .map_err(RelWeightedSourceCheckError::Lowering)?;
    let projection =
        crate::rel_weighted::project_checked_for_pipeline(workspace.rir(), source_text)
            .map_err(RelWeightedSourceCheckError::Projection)?;
    let source_bytes = weighted::encode_weighted_admitted(&projection.source)
        .map_err(RelWeightedSourceCheckError::Binding)?;
    let record = detached::verify(&source_bytes, result_bytes, envelope_bytes)
        .map_err(RelWeightedSourceCheckError::Checker)?;
    let weighted_result =
        weighted::decode_weighted_result_for_source(result_bytes, &projection.source)
            .map_err(RelWeightedSourceCheckError::Binding)?;
    verify_pipeline_downstream(
        workspace.rir(),
        source_text,
        &projection,
        &weighted_result,
        downstream,
    )?;
    Ok(record)
}

fn verify_pipeline_downstream(
    rir: &ergodis_rel_frontend::lower::Rir,
    source_text: &[u8],
    projection: &crate::rel_weighted::WeightedProjection,
    weighted_result: &WeightedResult,
    downstream: &crate::rel_stratified::Stratified,
) -> Result<(), RelWeightedSourceCheckError> {
    let downstream_rir = crate::rel_weighted::filtered_downstream_rir(rir, &projection.pair);
    crate::rel_stratified::verify_records(downstream)
        .map_err(RelWeightedSourceCheckError::Downstream)?;
    let replayed = crate::rel_stratified::evaluate_seeded(
        &downstream_rir,
        source_text,
        &[],
        crate::rel_stratified::EvaluateOptions::default(),
        projection.pair.min_relation,
        weighted_result,
    )
    .map_err(RelWeightedSourceCheckError::Downstream)?;
    crate::rel_stratified::verify_records(&replayed)
        .map_err(RelWeightedSourceCheckError::Downstream)?;
    if downstream.closure() != replayed.closure()
        || downstream.readout() != replayed.readout()
        || downstream.dictionary() != replayed.dictionary()
        || downstream.dictionary_base() != replayed.dictionary_base()
    {
        return Err(RelWeightedSourceCheckError::DownstreamMismatch);
    }
    Ok(())
}

/// Reparse and lower source text, project its admitted weighted program, and
/// check `result` using canonical detached bytes and a fresh binding envelope.
///
/// `limits` controls all parser, admission, and lowering workspace capacities.
/// Source replay shares the Rel frontend and weighted projection implementation
/// with the producer, so the independent trust boundary begins at the admitted
/// weighted source bytes and covers weighted result support and closure.
pub fn verify_source_result(
    source_text: &[u8],
    limits: Limits,
    result: &WeightedResult,
) -> Result<VerificationRecord, RelWeightedSourceCheckError> {
    let (source, source_bytes) = replay_source(source_text, limits)?;
    let result_bytes = weighted::encode_weighted_result_for_source(result, &source)
        .map_err(RelWeightedSourceCheckError::Binding)?;
    let envelope = weighted::encode_weighted_envelope(weighted::WeightedEnvelope {
        source_id: weighted::weighted_identity(&source_bytes),
        result_id: weighted::weighted_result_identity(&result_bytes),
    });
    detached::verify(&source_bytes, &result_bytes, &envelope)
        .map_err(RelWeightedSourceCheckError::Checker)
}

/// Replay Rel source and check caller-supplied canonical weighted result and
/// envelope bytes unchanged. This boundary verifies that the caller's binding
/// names the source produced by replay, even when the claimed optimum happens
/// to remain valid for another source.
pub fn verify_source_claim(
    source_text: &[u8],
    limits: Limits,
    result_bytes: &[u8],
    envelope_bytes: &[u8],
) -> Result<VerificationRecord, RelWeightedSourceCheckError> {
    let (_, source_bytes) = replay_source(source_text, limits)?;
    detached::verify(&source_bytes, result_bytes, envelope_bytes)
        .map_err(RelWeightedSourceCheckError::Checker)
}

fn replay_source(
    source_text: &[u8],
    limits: Limits,
) -> Result<(weighted::AdmittedWeighted, Vec<u8>), RelWeightedSourceCheckError> {
    let mut workspace = Workspace::new(limits).map_err(RelWeightedSourceCheckError::Workspace)?;
    let mut parsed = workspace
        .parse(source_text)
        .map_err(RelWeightedSourceCheckError::Parse)?;
    parsed
        .admit()
        .map_err(RelWeightedSourceCheckError::Admission)?;
    parsed
        .lower()
        .map_err(RelWeightedSourceCheckError::Lowering)?;
    let projection = crate::rel_weighted::project_checked(workspace.rir(), source_text)
        .map_err(RelWeightedSourceCheckError::Projection)?;
    let bytes = weighted::encode_weighted_admitted(&projection.source)
        .map_err(RelWeightedSourceCheckError::Binding)?;
    Ok((projection.source, bytes))
}
