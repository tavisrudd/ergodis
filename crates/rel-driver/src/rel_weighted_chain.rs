//! Ordinary execution of exactly two sequential recursive weighted pairs.
//!
//! Stage B is projected only after stage A has produced its ordinary minimum
//! result, because that result is frozen into B's structural source. The final
//! Boolean stage receives both minima as seeds and runs without certificates.

use ergodis_contract::weighted::WeightedResult;
use ergodis_rules::{WeightedPlan, WeightedWorkspace};

use crate::rel_stratified::{EvaluateOptions, Stratified};
use crate::rel_weighted_run::RelWeightedError;
use ergodis_rel_frontend::lower::{recognize_pairs, Rir, WeightedPair};
use ergodis_rel_frontend::{ErrorCode, LowerFailure};

/// Reusable workspace for stage A. Stage B's workspace is allocated after its
/// source is prepared from the current stage-A result.
#[derive(Debug)]
pub struct RelWeightedChainWorkspace {
    first: WeightedWorkspace,
}

/// Compiled ordinary evaluator for exactly two upstream-first weighted pairs.
#[derive(Clone, Debug)]
pub struct RelWeightedChainPlan {
    first_plan: WeightedPlan,
    first_pair: WeightedPair,
    second_pair: WeightedPair,
    rir: Rir,
    downstream_rir: Rir,
    source_text: Vec<u8>,
    row_capacity: u32,
    work_limit: u64,
}

impl RelWeightedChainPlan {
    /// Recognize and compile stage A, retaining source and Boolean RIR for the
    /// result-dependent stage-B projection and final closure.
    pub fn new(
        rir: &Rir,
        source_text: &[u8],
        row_capacity: u32,
        work_limit: u64,
    ) -> Result<Self, RelWeightedError> {
        let pairs = recognize_pairs(rir).map_err(RelWeightedError::Lowering)?;
        if pairs.len() != 2 {
            let failure = if let Some(pair) = pairs.first() {
                LowerFailure::at(
                    ErrorCode::CostExpression,
                    pair.min_span.start,
                    pair.min_span.end,
                    u32::MAX,
                )
            } else {
                LowerFailure::at(
                    ErrorCode::CostExpression,
                    0,
                    u32::try_from(source_text.len()).unwrap_or(u32::MAX),
                    u32::MAX,
                )
            };
            return Err(RelWeightedError::Lowering(failure));
        }

        let first_pair = pairs[0].clone();
        let second_pair = pairs[1].clone();
        let first_projection =
            crate::rel_weighted::project_pair_for_pipeline(rir, source_text, &first_pair)
                .map_err(RelWeightedError::Lowering)?;
        let first_plan = WeightedPlan::new(first_projection.source, row_capacity, work_limit)
            .map_err(RelWeightedError::Core)?;

        let mut keep_rules = Vec::with_capacity(rir.rules().len());
        for rule in rir.rules() {
            let relation = rir.literals()[rule.head as usize].relation;
            keep_rules.push(
                relation != first_pair.candidate_relation
                    && relation != first_pair.min_relation
                    && relation != second_pair.candidate_relation
                    && relation != second_pair.min_relation,
            );
        }
        let mut keep_facts = Vec::with_capacity(rir.facts().len());
        for fact in rir.facts() {
            keep_facts.push(
                fact.relation != first_pair.candidate_relation
                    && fact.relation != first_pair.min_relation
                    && fact.relation != second_pair.candidate_relation
                    && fact.relation != second_pair.min_relation,
            );
        }

        Ok(Self {
            first_plan,
            first_pair,
            second_pair,
            rir: rir.clone(),
            downstream_rir: rir.clone_filtered(&keep_rules, &keep_facts),
            source_text: source_text.to_vec(),
            row_capacity,
            work_limit,
        })
    }

    /// Allocate the reusable stage-A bounded workspace.
    pub fn workspace(&self) -> Result<RelWeightedChainWorkspace, RelWeightedError> {
        let first = self
            .first_plan
            .workspace()
            .map_err(RelWeightedError::Core)?;
        Ok(RelWeightedChainWorkspace { first })
    }

    /// Run A, cold-project and run B, then evaluate only the remaining Boolean
    /// closure from both weighted minima. The temporary weighted results are
    /// dropped before the final closure is returned.
    pub fn evaluate(
        &self,
        workspace: &mut RelWeightedChainWorkspace,
    ) -> Result<Stratified, RelWeightedError> {
        let first: WeightedResult = self
            .first_plan
            .evaluate(&mut workspace.first)
            .map_err(RelWeightedError::Core)?;
        let second_projection = crate::rel_weighted::project_second_stage(
            &self.rir,
            &self.source_text,
            &self.second_pair,
            self.first_pair.min_relation,
            &first,
        )
        .map_err(RelWeightedError::Lowering)?;
        let second_plan =
            WeightedPlan::new(second_projection.source, self.row_capacity, self.work_limit)
                .map_err(RelWeightedError::Core)?;
        let mut second_workspace = second_plan.workspace().map_err(RelWeightedError::Core)?;
        let second = second_plan
            .evaluate(&mut second_workspace)
            .map_err(RelWeightedError::Core)?;

        crate::rel_stratified::evaluate_two_seeded_closure_only(
            &self.downstream_rir,
            &self.source_text,
            &[],
            EvaluateOptions::default(),
            self.first_pair.min_relation,
            &first,
            self.second_pair.min_relation,
            &second,
        )
        .map_err(RelWeightedError::Stratified)
    }
}
