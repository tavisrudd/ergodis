//! Detached source-bound claims for the two-stage weighted chain.

use ergodis_contract::weighted::{self, WeightedResult};
use ergodis_verify::weighted::{self as detached, VerificationRecord};
use thiserror::Error;

use crate::rel_stratified::{EvaluateOptions, Stratified};
use ergodis_rel_frontend::lower::{recognize_pairs, Rir, WeightedPair};
use ergodis_rel_frontend::{Limits, Workspace};

/// Ordered detached claims for stages A and B.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainClaim {
    pub first_result: Vec<u8>,
    pub first_envelope: Vec<u8>,
    pub second_result: Vec<u8>,
    pub second_envelope: Vec<u8>,
}

#[derive(Debug, Error)]
pub enum ChainCheckError {
    #[error("could not allocate bounded Rel workspace: {0}")]
    Workspace(#[source] std::collections::TryReserveError),
    #[error("Rel source did not parse: {0:?}")]
    Parse(ergodis_rel_frontend::Failure),
    #[error("Rel source admission failed: {0:?}")]
    Admission(ergodis_rel_frontend::SemanticFailure),
    #[error("Rel source lowering failed: {0:?}")]
    Lowering(ergodis_rel_frontend::LowerFailure),
    #[error("expected exactly two weighted pairs")]
    PairCount,
    #[error("weighted projection failed: {0:?}")]
    Projection(ergodis_rel_frontend::LowerFailure),
    #[error("weighted source or result binding failed: {0}")]
    Binding(#[source] ergodis_contract::rule_contract::Error),
    #[error("detached weighted checker refused a stage claim: {0}")]
    Checker(#[source] ergodis_verify::weighted::CheckError),
    #[error("stage minimum closure is not representable as a weighted result")]
    ClosureShape,
    #[error("two-seed Boolean replay failed: {0:?}")]
    Downstream(crate::rel_stratified::Error),
    #[error("caller final closure, readout, or dictionary differs from replay")]
    DownstreamMismatch,
}

/// Encode a detached claim from the ordinary final closure. This cold path
/// reconstructs both weighted results because the ordinary runner drops them.
pub fn encode_chain_claim(
    source_text: &[u8],
    limits: Limits,
    ordinary_result: &Stratified,
) -> Result<ChainClaim, ChainCheckError> {
    let (workspace, pairs) = replay(source_text, limits)?;
    let rir = workspace.rir();
    let first_projection =
        crate::rel_weighted::project_pair_for_pipeline(rir, source_text, &pairs[0])
            .map_err(ChainCheckError::Projection)?;
    let first = result_from_closure(
        ordinary_result,
        &first_projection.pair,
        first_projection.source.relations.len(),
    )?;
    let (first_result, first_envelope) = encode_result(&first, &first_projection.source)?;
    let second_projection = crate::rel_weighted::project_second_stage(
        rir,
        source_text,
        &pairs[1],
        pairs[0].min_relation,
        &first,
    )
    .map_err(ChainCheckError::Projection)?;
    let second = result_from_closure(
        ordinary_result,
        &second_projection.pair,
        second_projection.source.relations.len(),
    )?;
    let (second_result, second_envelope) = encode_result(&second, &second_projection.source)?;
    Ok(ChainClaim {
        first_result,
        first_envelope,
        second_result,
        second_envelope,
    })
}

/// Verify both caller-supplied weighted stages, then replay the final Boolean
/// closure from the two independently verified minima.
pub fn verify_chain_source_claim(
    source_text: &[u8],
    limits: Limits,
    claim: &ChainClaim,
    ordinary_result: &Stratified,
) -> Result<(VerificationRecord, VerificationRecord), ChainCheckError> {
    let (workspace, pairs) = replay(source_text, limits)?;
    let rir = workspace.rir();
    let first_projection =
        crate::rel_weighted::project_pair_checked_for_pipeline(rir, source_text, &pairs[0])
            .map_err(ChainCheckError::Projection)?;
    let first_source = weighted::encode_weighted_admitted(&first_projection.source)
        .map_err(ChainCheckError::Binding)?;
    let first_record = detached::verify(&first_source, &claim.first_result, &claim.first_envelope)
        .map_err(ChainCheckError::Checker)?;
    let first =
        weighted::decode_weighted_result_for_source(&claim.first_result, &first_projection.source)
            .map_err(ChainCheckError::Binding)?;

    let second_projection = crate::rel_weighted::project_second_stage_checked(
        rir,
        source_text,
        &pairs[1],
        pairs[0].min_relation,
        &first,
    )
    .map_err(ChainCheckError::Projection)?;
    let second_source = weighted::encode_weighted_admitted(&second_projection.source)
        .map_err(ChainCheckError::Binding)?;
    let second_record =
        detached::verify(&second_source, &claim.second_result, &claim.second_envelope)
            .map_err(ChainCheckError::Checker)?;
    let second = weighted::decode_weighted_result_for_source(
        &claim.second_result,
        &second_projection.source,
    )
    .map_err(ChainCheckError::Binding)?;

    let downstream_rir = filter_pairs(rir, &pairs);
    crate::rel_stratified::verify_records(ordinary_result).map_err(ChainCheckError::Downstream)?;
    let replayed = crate::rel_stratified::evaluate_two_seeded(
        &downstream_rir,
        source_text,
        &[],
        EvaluateOptions::default(),
        pairs[0].min_relation,
        &first,
        pairs[1].min_relation,
        &second,
    )
    .map_err(ChainCheckError::Downstream)?;
    crate::rel_stratified::verify_records(&replayed).map_err(ChainCheckError::Downstream)?;
    if ordinary_result.closure() != replayed.closure()
        || ordinary_result.readout() != replayed.readout()
        || ordinary_result.dictionary() != replayed.dictionary()
        || ordinary_result.dictionary_base() != replayed.dictionary_base()
    {
        return Err(ChainCheckError::DownstreamMismatch);
    }
    Ok((first_record, second_record))
}

fn replay(
    source_text: &[u8],
    limits: Limits,
) -> Result<(Workspace, Vec<WeightedPair>), ChainCheckError> {
    let mut workspace = Workspace::new(limits).map_err(ChainCheckError::Workspace)?;
    let mut parsed = workspace
        .parse(source_text)
        .map_err(ChainCheckError::Parse)?;
    parsed.admit().map_err(ChainCheckError::Admission)?;
    parsed.lower().map_err(ChainCheckError::Lowering)?;
    let pairs = recognize_pairs(workspace.rir()).map_err(ChainCheckError::Lowering)?;
    if pairs.len() != 2 {
        return Err(ChainCheckError::PairCount);
    }
    Ok((workspace, pairs))
}

fn encode_result(
    result: &WeightedResult,
    source: &weighted::AdmittedWeighted,
) -> Result<(Vec<u8>, Vec<u8>), ChainCheckError> {
    let source_bytes =
        weighted::encode_weighted_admitted(source).map_err(ChainCheckError::Binding)?;
    let result_bytes = weighted::encode_weighted_result_for_source(result, source)
        .map_err(ChainCheckError::Binding)?;
    let envelope = weighted::encode_weighted_envelope(weighted::WeightedEnvelope {
        source_id: weighted::weighted_identity(&source_bytes),
        result_id: weighted::weighted_result_identity(&result_bytes),
    });
    Ok((result_bytes, envelope))
}

fn result_from_closure(
    result: &Stratified,
    pair: &WeightedPair,
    weighted_relation_count: usize,
) -> Result<WeightedResult, ChainCheckError> {
    let relation = result
        .readout()
        .relations
        .get(pair.min_relation as usize)
        .ok_or(ChainCheckError::ClosureShape)?;
    let arity = usize::from(relation.arity);
    if arity < 2 || relation.auxiliary {
        return Err(ChainCheckError::ClosureShape);
    }
    let rows = result
        .closure()
        .get(pair.min_relation as usize)
        .ok_or(ChainCheckError::ClosureShape)?;
    if rows.len() % arity != 0 {
        return Err(ChainCheckError::ClosureShape);
    }
    let key_arity = arity - 1;
    let count = rows.len() / arity;
    let mut weighted = WeightedResult {
        relation_counts: vec![0; weighted_relation_count],
        tuples: Vec::with_capacity(count * key_arity),
        costs: Vec::with_capacity(count),
    };
    weighted.relation_counts[0] =
        u32::try_from(count).map_err(|_| ChainCheckError::ClosureShape)?;
    for row in rows.chunks_exact(arity) {
        weighted.tuples.extend_from_slice(&row[..key_arity]);
        let value = result
            .readout()
            .values
            .get(row[key_arity] as usize)
            .ok_or(ChainCheckError::ClosureShape)?;
        if value.kind != ergodis_rel_frontend::lower::VALUE_INT {
            return Err(ChainCheckError::ClosureShape);
        }
        let cost = value
            .text
            .parse::<u32>()
            .map_err(|_| ChainCheckError::ClosureShape)?;
        weighted.costs.push(cost);
    }
    Ok(weighted)
}

fn filter_pairs(rir: &Rir, pairs: &[WeightedPair]) -> Rir {
    let is_pair_relation = |relation: u32| {
        pairs
            .iter()
            .any(|pair| relation == pair.candidate_relation || relation == pair.min_relation)
    };
    let keep_rules = rir
        .rules()
        .iter()
        .map(|rule| {
            let relation = rir.literals()[rule.head as usize].relation;
            !is_pair_relation(relation)
        })
        .collect::<Vec<_>>();
    let keep_facts = rir
        .facts()
        .iter()
        .map(|fact| !is_pair_relation(fact.relation))
        .collect::<Vec<_>>();
    rir.clone_filtered(&keep_rules, &keep_facts)
}
