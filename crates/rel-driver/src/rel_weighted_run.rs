//! Opt-in execution bridge from normalized Rel weighted pairs to the core
//! min-plus evaluator and independent detached checker.

use ergodis_contract::weighted::{self, WeightedResult};
use ergodis_rules::{WeightedPlan, WeightedWorkspace};
use thiserror::Error;

use ergodis_rel_frontend::lower::Rir;
use ergodis_rel_frontend::LowerFailure;

/// Failure stages for the private Rel weighted bridge.
#[derive(Debug, Error)]
pub enum RelWeightedError {
    #[error("Rel weighted projection failed: {0:?}")]
    Lowering(LowerFailure),
    #[error("weighted plan, workspace, or encoding failed: {0}")]
    Core(#[source] ergodis_contract::rule_contract::Error),
    #[error("detached weighted checker refused the result: {0}")]
    Checker(#[source] ergodis_verify::weighted::CheckError),
    #[error("downstream Rel stratified evaluation failed: {0:?}")]
    Stratified(crate::rel_stratified::Error),
}

/// Encoded sizes produced for a detached weighted-result claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeightedClaimSizes {
    pub source_bytes: usize,
    pub result_bytes: usize,
    pub envelope_bytes: usize,
}

type EncodedClaimParts = (Vec<u8>, Vec<u8>, Vec<u8>);

fn encode_claim_parts(
    plan: &WeightedPlan,
    result: &WeightedResult,
) -> Result<EncodedClaimParts, RelWeightedError> {
    let source = plan.source();
    let source_bytes =
        weighted::encode_weighted_admitted(source).map_err(RelWeightedError::Core)?;
    let result_bytes = weighted::encode_weighted_result_for_source(result, source)
        .map_err(RelWeightedError::Core)?;
    let envelope = weighted::encode_weighted_envelope(weighted::WeightedEnvelope {
        source_id: weighted::weighted_identity(&source_bytes),
        result_id: weighted::weighted_result_identity(&result_bytes),
    });
    Ok((source_bytes, result_bytes, envelope))
}

/// The ordinary weighted answer and the Boolean closure seeded by that answer.
///
/// ```compile_fail,E0616
/// use ergodis_rel_driver::rel_weighted_run::RelWeightedPipelineResult;
/// fn replace(result: &mut RelWeightedPipelineResult) { let _ = &mut result.downstream; }
/// ```
#[derive(Clone, Debug)]
pub struct RelWeightedPipelineResult {
    pub weighted: WeightedResult,
    downstream: crate::rel_stratified::Stratified,
}

impl RelWeightedPipelineResult {
    #[inline]
    pub fn downstream(&self) -> &crate::rel_stratified::Stratified {
        &self.downstream
    }

    /// Construct raw pipeline state for negative tests without validation.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn from_parts_unchecked(
        weighted: WeightedResult,
        downstream: crate::rel_stratified::Stratified,
    ) -> Self {
        Self {
            weighted,
            downstream,
        }
    }
}

/// Opt-in weighted-plus-Boolean execution plan for a Rel min/candidate pair.
#[derive(Clone, Debug)]
pub struct RelWeightedPipelinePlan {
    plan: WeightedPlan,
    min_relation: u32,
    downstream_rir: Rir,
    source_text: Vec<u8>,
}

impl RelWeightedPipelinePlan {
    /// Project the weighted pair and retain the filtered Boolean stage.
    pub fn new(
        rir: &Rir,
        source_text: &[u8],
        row_capacity: u32,
        work_limit: u64,
    ) -> Result<Self, RelWeightedError> {
        let projection = crate::rel_weighted::project_for_pipeline(rir, source_text)
            .map_err(RelWeightedError::Lowering)?;
        let min_relation = projection.pair.min_relation;
        let downstream_rir = crate::rel_weighted::filtered_downstream_rir(rir, &projection.pair);
        let plan = WeightedPlan::new(projection.source, row_capacity, work_limit)
            .map_err(RelWeightedError::Core)?;
        Ok(Self {
            plan,
            min_relation,
            downstream_rir,
            source_text: source_text.to_vec(),
        })
    }

    /// Allocate the reusable bounded weighted evaluator workspace.
    pub fn workspace(&self) -> Result<WeightedWorkspace, RelWeightedError> {
        self.plan.workspace().map_err(RelWeightedError::Core)
    }

    /// Encode a weighted result and its envelope for an exact source-bound
    /// claim. This is a cold serialization boundary and does not run evaluation.
    pub fn encode_claim(
        &self,
        result: &WeightedResult,
    ) -> Result<(Vec<u8>, Vec<u8>), RelWeightedError> {
        let (_, result_bytes, envelope) = encode_claim_parts(&self.plan, result)?;
        Ok((result_bytes, envelope))
    }

    /// Run the weighted evaluator, then evaluate the Boolean stage from its result.
    pub fn evaluate(
        &self,
        workspace: &mut WeightedWorkspace,
    ) -> Result<RelWeightedPipelineResult, RelWeightedError> {
        let weighted = self
            .plan
            .evaluate(workspace)
            .map_err(RelWeightedError::Core)?;
        let downstream = crate::rel_stratified::evaluate_seeded_closure_only(
            &self.downstream_rir,
            &self.source_text,
            &[],
            crate::rel_stratified::EvaluateOptions::default(),
            self.min_relation,
            &weighted,
        )
        .map_err(RelWeightedError::Stratified)?;
        Ok(RelWeightedPipelineResult {
            weighted,
            downstream,
        })
    }
}

impl From<LowerFailure> for RelWeightedError {
    fn from(value: LowerFailure) -> Self {
        Self::Lowering(value)
    }
}

/// A reusable weighted evaluator for one recognized Rel min/candidate pair.
/// The candidate relation is virtual and only the min relation ID is retained
/// for mapping the weighted readout back to normalized RIR.
#[derive(Clone, Debug)]
pub struct RelWeightedPlan {
    plan: WeightedPlan,
    min_relation: u32,
}

impl RelWeightedPlan {
    /// Project one recursive candidate/min pair and compile its bounded core
    /// evaluator. Source serialization and checking remain opt-in and cold.
    pub fn new(
        rir: &Rir,
        source_text: &[u8],
        row_capacity: u32,
        work_limit: u64,
    ) -> Result<Self, RelWeightedError> {
        let projection =
            crate::rel_weighted::project(rir, source_text).map_err(RelWeightedError::Lowering)?;
        let min_relation = projection.pair.min_relation;
        let plan = WeightedPlan::new(projection.source, row_capacity, work_limit)
            .map_err(RelWeightedError::Core)?;
        Ok(Self { plan, min_relation })
    }

    /// The normalized RIR relation containing the min head.
    pub const fn min_relation(&self) -> u32 {
        self.min_relation
    }

    /// Allocate the reusable bounded evaluator workspace.
    pub fn workspace(&self) -> Result<WeightedWorkspace, RelWeightedError> {
        self.plan.workspace().map_err(RelWeightedError::Core)
    }

    /// Evaluate to closure and return only the ordinary weighted result.
    pub fn evaluate(
        &self,
        workspace: &mut WeightedWorkspace,
    ) -> Result<WeightedResult, RelWeightedError> {
        self.plan
            .evaluate(workspace)
            .map_err(RelWeightedError::Core)
    }

    /// Independently check a prepared result using detached canonical bytes.
    /// This path does not mutate the result or enter ordinary evaluation.
    pub fn verify_prepared_result(
        &self,
        result: &WeightedResult,
    ) -> Result<ergodis_verify::weighted::VerificationRecord, RelWeightedError> {
        self.verify_prepared_result_with_sizes(result)
            .map(|(record, _)| record)
    }

    /// Independently check a prepared result and return the exact canonical
    /// result-claim and envelope byte lengths that the detached checker reads.
    pub fn verify_prepared_result_with_sizes(
        &self,
        result: &WeightedResult,
    ) -> Result<
        (
            ergodis_verify::weighted::VerificationRecord,
            WeightedClaimSizes,
        ),
        RelWeightedError,
    > {
        let (source_bytes, result_bytes, envelope) = encode_claim_parts(&self.plan, result)?;
        let sizes = WeightedClaimSizes {
            source_bytes: source_bytes.len(),
            result_bytes: result_bytes.len(),
            envelope_bytes: envelope.len(),
        };
        let record = ergodis_verify::weighted::verify(&source_bytes, &result_bytes, &envelope)
            .map_err(RelWeightedError::Checker)?;
        Ok((record, sizes))
    }
}
