//! Offline verification for transferred stratified Rel evidence.
//!
//! This module intentionally has no dependency on the demand evaluator. It
//! re-lowers the recorded source, re-admits every prepared layer, checks both
//! independent core certificates, then rebuilds the non-monotone materialized
//! relations from the checked closures with set-based code.

use std::collections::{BTreeMap, BTreeSet};

use ergodis_contract::datalog::{self, Admitted};
use ergodis_contract::datalog::{AdmittedRule, AtomRef, Slot};
use ergodis_contract::derivation::decode_derivation_certificate;
use ergodis_contract::ranked::decode_ranked_certificate;
use ergodis_verify::{datalog_record::Source, derivation, ranked};

use crate::rel_evidence_common::{
    body_policy, canonical_rows, evidence_digest, input_digest, record_digest,
};
use crate::rel_stratified::{
    AggregateRecord, ColumnDomain, ComplementRecord, DomainSource, EvidenceArtifact,
    EvidenceLimits, EvidenceRelationReadout, EvidenceValueReadout, FilterRecord, MaterializedKind,
};
use ergodis_rel_frontend::lower::{
    BodyPolicy, Rir, AGG_COUNT, AGG_MAX, AGG_MIN, AGG_SUM, ARITH_ADD, ARITH_MULTIPLY,
    ARITH_SUBTRACT, CMP_EQ, CMP_GE, CMP_GT, CMP_LE, CMP_LT, CMP_NE, RELATION_WITNESS,
    REL_AUXILIARY, REL_INPUT, SIGN_AGGREGATE, SIGN_COMPARISON, SIGN_COST_DEFINITION, SIGN_NEGATIVE,
    SIGN_POSITIVE, TERM_CONSTANT, TERM_VARIABLE, TYPE_BOOL, TYPE_ENTITY, TYPE_INT, TYPE_TEXT,
    TYPE_UNKNOWN, VALUE_BOOL, VALUE_ENTITY, VALUE_INT, VALUE_TEXT,
};
use ergodis_rel_frontend::Workspace;

const FORMAT_VERSION: u16 = 1;
pub const DEFAULT_WORKSPACE_BUDGET_BYTES: u64 = 512 * 1024 * 1024;

/// Offline evidence verification error. The kind, index and field are kept
/// explicit so a transferred artifact failure names the exact damaged record.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VerifyError {
    #[error("{kind}[{index}].{field}: {detail}")]
    Record {
        kind: &'static str,
        index: usize,
        field: String,
        detail: String,
    },
    #[error("{stage}.{field}: {detail}")]
    Stage {
        stage: &'static str,
        field: String,
        detail: String,
    },
}

/// Summary returned only after all source, layer, construction and readout
/// checks pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifiedSummary {
    pub layers: u32,
    pub source_relations: usize,
    pub complements: usize,
    pub comparisons: usize,
    pub aggregates: usize,
}

fn record_error(
    kind: &'static str,
    index: usize,
    field: impl Into<String>,
    detail: impl Into<String>,
) -> VerifyError {
    VerifyError::Record {
        kind,
        index,
        field: field.into(),
        detail: detail.into(),
    }
}

fn stage_error(
    stage: &'static str,
    field: impl Into<String>,
    detail: impl Into<String>,
) -> VerifyError {
    VerifyError::Stage {
        stage,
        field: field.into(),
        detail: detail.into(),
    }
}

fn estimated_workspace_bytes(limits: EvidenceLimits) -> u128 {
    // Conservative upper envelope for the pre-reserved parser/admission and RIR
    // pools. The per-unit estimates exceed the corresponding record strides and
    // the RIR multipliers (fact-value, variable, staging and index pools).
    u128::from(limits.source_bytes) * 2
        + u128::from(limits.tokens) * 32
        + u128::from(limits.nodes) * 64
        + u128::from(limits.depth) * 128
        + u128::from(limits.symbols) * 128
        + u128::from(limits.binders) * 64
        + u128::from(limits.relations) * 256
        + u128::from(limits.rules) * 256
        + u128::from(limits.literals) * 192
        + u128::from(limits.terms) * 64
        + u128::from(limits.values) * 160
        + u128::from(limits.disjuncts) * 4096
}

fn lower_source(
    artifact: &EvidenceArtifact,
    workspace_budget_bytes: u64,
) -> Result<(Workspace, BodyPolicy), VerifyError> {
    if artifact.chain.format_version != FORMAT_VERSION {
        return Err(stage_error(
            "Source",
            "FormatVersion",
            format!(
                "expected {FORMAT_VERSION}, found {}",
                artifact.chain.format_version
            ),
        ));
    }
    if evidence_digest(b"source", &artifact.chain.source_bytes) != artifact.chain.source_digest {
        return Err(stage_error("Source", "Digest", "source digest mismatch"));
    }
    if artifact.chain.source_bytes.len() > artifact.chain.limits.source_bytes as usize {
        return Err(stage_error(
            "Source",
            "Limits.SourceBytes",
            "recorded source exceeds its recorded byte limit",
        ));
    }
    let estimated = estimated_workspace_bytes(artifact.chain.limits);
    if estimated > u128::from(workspace_budget_bytes) {
        return Err(stage_error(
            "Source",
            "WorkspaceBudget",
            format!("recorded limits reserve about {estimated} bytes, budget is {workspace_budget_bytes}"),
        ));
    }
    let policy = body_policy(artifact.chain.body_policy).ok_or_else(|| {
        stage_error(
            "Source",
            "BodyPolicy",
            format!("unknown wire code {}", artifact.chain.body_policy),
        )
    })?;
    let mut workspace = Workspace::new(artifact.chain.limits.to_limits())
        .map_err(|error| stage_error("Source", "Limits", error.to_string()))?;
    let mut parsed = workspace
        .parse(&artifact.chain.source_bytes)
        .map_err(|error| stage_error("Source", "Parse", format!("{error:?}")))?;
    parsed
        .admit()
        .map_err(|error| stage_error("Source", "Admission", format!("{error:?}")))?;
    parsed
        .lower_boolean_with(policy)
        .map_err(|error| stage_error("Source", "Lowering", format!("{error:?}")))?;
    if workspace.rir().fingerprint() != artifact.chain.rir_fingerprint {
        return Err(stage_error(
            "Source",
            "RirFingerprint",
            format!(
                "re-lowered {}, recorded {}",
                workspace.rir().fingerprint(),
                artifact.chain.rir_fingerprint
            ),
        ));
    }
    Ok((workspace, policy))
}

struct CheckedLayer {
    admitted: Admitted,
    closure: Vec<Vec<u32>>,
    derivations: u32,
}

struct SourceModel {
    layer_of: Vec<u32>,
    source_closure: Vec<Vec<u32>>,
    prepared_names: Vec<String>,
    base_values: Vec<EvidenceValueReadout>,
    layer_count: usize,
}

struct ConstructionSummary {
    values: Vec<EvidenceValueReadout>,
    dictionary_base: u32,
    dictionary: u32,
    filter_facts: u64,
    aggregate_facts: u64,
    complement_facts: u64,
    complement_bytes: u64,
}

fn source_relation_name(rir: &Rir, source: &[u8], relation: u32) -> String {
    let record = rir.relations()[relation as usize];
    if record.kind == REL_AUXILIARY || record.flags & RELATION_WITNESS != 0 {
        return String::from_utf8_lossy(rir.name(relation)).into_owned();
    }
    rir.parts(relation)
        .iter()
        .map(|part| String::from_utf8_lossy(&source[part.start as usize..part.end as usize]))
        .collect::<Vec<_>>()
        .join(":")
}

fn mangled_relation_name(rir: &Rir, relation: u32) -> String {
    String::from_utf8_lossy(rir.name(relation)).into_owned()
}

fn verify_readout_inventory(
    artifact: &EvidenceArtifact,
    rir: &Rir,
    source_names: &[String],
) -> Result<(), VerifyError> {
    let expected_relations: Vec<EvidenceRelationReadout> = rir
        .relations()
        .iter()
        .enumerate()
        .map(|(index, relation)| {
            let name = mangled_relation_name(rir, index as u32);
            EvidenceRelationReadout {
                name: name.clone(),
                source: if relation.kind == REL_AUXILIARY || relation.flags & RELATION_WITNESS != 0
                {
                    name
                } else {
                    source_names[index].clone()
                },
                arity: relation.arity,
                auxiliary: (relation.kind == REL_AUXILIARY
                    || relation.flags & RELATION_WITNESS != 0),
                input: relation.kind == REL_INPUT,
                stratum: relation.stratum,
                columns: rir.column_types(index as u32).to_vec(),
            }
        })
        .collect();
    if artifact.result.readout.relations.len() != expected_relations.len() {
        return Err(record_error(
            "Readout",
            0,
            "Relations.Count",
            "relation readout length differs from re-lowered source",
        ));
    }
    for (index, (actual, expected)) in artifact
        .result
        .readout
        .relations
        .iter()
        .zip(&expected_relations)
        .enumerate()
    {
        if actual != expected {
            let field = if actual.name != expected.name {
                "Name"
            } else if actual.source != expected.source {
                "Source"
            } else if actual.arity != expected.arity {
                "Arity"
            } else if actual.auxiliary != expected.auxiliary {
                "Auxiliary"
            } else if actual.input != expected.input {
                "Input"
            } else if actual.stratum != expected.stratum {
                "Stratum"
            } else {
                "Columns"
            };
            return Err(record_error(
                "Readout",
                index,
                format!("Relations.{field}"),
                "readout differs from re-lowered source",
            ));
        }
    }
    let expected_values = base_readout_values(artifact, rir);
    if artifact.result.readout.values.len() < expected_values.len() {
        return Err(record_error(
            "Readout",
            0,
            "Values.Count",
            "base value dictionary is incomplete",
        ));
    }
    for (index, expected) in expected_values.iter().enumerate() {
        if artifact.result.readout.values[index] != *expected {
            return Err(record_error(
                "Readout",
                index,
                "Values.Entry",
                "base value differs from re-lowered source",
            ));
        }
    }
    if artifact.result.dictionary_base as usize != expected_values.len() {
        return Err(record_error(
            "Totals",
            0,
            "DictionaryBase",
            "base dictionary size differs from re-lowered source",
        ));
    }
    Ok(())
}

fn base_readout_values(artifact: &EvidenceArtifact, rir: &Rir) -> Vec<EvidenceValueReadout> {
    rir.values()
        .iter()
        .map(|value| EvidenceValueReadout {
            id: value.id,
            kind: value.kind,
            text: match value.kind {
                VALUE_INT => value.int.to_string(),
                VALUE_BOOL => (value.int != 0).to_string(),
                VALUE_TEXT | VALUE_ENTITY => String::from_utf8_lossy(
                    &artifact.chain.source_bytes[value.start as usize..value.end as usize],
                )
                .into_owned(),
                _ => String::new(),
            },
        })
        .collect()
}

fn independent_layers(rir: &Rir) -> Result<Vec<u32>, VerifyError> {
    let strata = (rir.strata() as usize).max(1);
    let mut per_stratum = vec![0u32; strata];
    for stratum in 0..strata {
        let mut layer = 0u32;
        for rule in rir.rules() {
            let head = rir.literals()[rule.head as usize].relation;
            if usize::from(rir.relations()[head as usize].stratum) != stratum {
                continue;
            }
            for literal_index in rule.first..rule.last {
                let literal = rir.literals()[literal_index as usize];
                if literal.sign == SIGN_COST_DEFINITION {
                    return Err(record_error(
                        "Source",
                        literal_index as usize,
                        "CostDefinition",
                        "weighted cost definitions are outside this verifier",
                    ));
                }
                if literal.relation == u32::MAX {
                    continue;
                }
                let other = usize::from(rir.relations()[literal.relation as usize].stratum);
                if other >= strata {
                    return Err(record_error(
                        "Source",
                        literal_index as usize,
                        "Stratum",
                        "body relation has invalid stratum",
                    ));
                }
                if other != stratum && literal.sign != SIGN_POSITIVE {
                    layer = layer.max(per_stratum[other].saturating_add(1));
                } else if other != stratum {
                    layer = layer.max(per_stratum[other]);
                }
            }
        }
        per_stratum[stratum] = layer;
    }
    Ok(rir
        .relations()
        .iter()
        .map(|relation| per_stratum[usize::from(relation.stratum)])
        .collect())
}

type SourceLayerShapes = (Vec<Vec<usize>>, Vec<Vec<bool>>, Vec<Vec<bool>>);

fn source_layer_shapes(
    rir: &Rir,
    layer_of: &[u32],
    layer_count: usize,
) -> Result<SourceLayerShapes, VerifyError> {
    let relation_count = rir.relations().len();
    let derived_somewhere: Vec<bool> = (0..relation_count)
        .map(|relation| {
            rir.rules()
                .iter()
                .any(|rule| rir.literals()[rule.head as usize].relation as usize == relation)
        })
        .collect();
    let mut rules_by_layer = vec![Vec::new(); layer_count];
    let mut derived_by_layer = vec![vec![false; relation_count]; layer_count];
    for (index, rule) in rir.rules().iter().enumerate() {
        let head = rir.literals()[rule.head as usize].relation as usize;
        let layer = layer_of[head] as usize;
        rules_by_layer[layer].push(index);
        derived_by_layer[layer][head] = true;
    }
    let mut needed_by_layer = derived_by_layer.clone();
    for layer in 0..layer_count {
        for relation in 0..relation_count {
            needed_by_layer[layer][relation] |= layer_of[relation] as usize == layer;
        }
        for &rule_index in &rules_by_layer[layer] {
            let rule = rir.rules()[rule_index];
            for literal_index in rule.first..rule.last {
                let literal = rir.literals()[literal_index as usize];
                match literal.sign {
                    SIGN_POSITIVE => {
                        let relation = literal.relation as usize;
                        if layer_of[relation] as usize > layer {
                            return Err(record_error(
                                "Source",
                                literal_index as usize,
                                "PositiveLayer",
                                "positive body relation is in a later layer",
                            ));
                        }
                        needed_by_layer[layer][relation] = true;
                    }
                    SIGN_NEGATIVE => {
                        let relation = literal.relation as usize;
                        if derived_somewhere[relation] && layer_of[relation] as usize >= layer {
                            return Err(record_error(
                                "Source",
                                literal_index as usize,
                                "NegativeLayer",
                                "negated relation is not closed before its use",
                            ));
                        }
                    }
                    SIGN_COMPARISON => {}
                    SIGN_AGGREGATE => {
                        let relation = literal.relation as usize;
                        if derived_somewhere[relation] && layer_of[relation] as usize >= layer {
                            return Err(record_error(
                                "Source",
                                literal_index as usize,
                                "AggregateLayer",
                                "aggregated relation is not closed before its use",
                            ));
                        }
                    }
                    SIGN_COST_DEFINITION => {
                        return Err(record_error(
                            "Source",
                            literal_index as usize,
                            "CostDefinition",
                            "weighted cost definitions are outside this verifier",
                        ));
                    }
                    _ => {
                        return Err(record_error(
                            "Source",
                            literal_index as usize,
                            "LiteralSign",
                            "unknown literal sign",
                        ))
                    }
                }
            }
        }
    }
    Ok((rules_by_layer, derived_by_layer, needed_by_layer))
}

fn rows_set(flat: &[u32], arity: usize) -> BTreeSet<Vec<u32>> {
    let width = arity.max(1);
    flat.chunks(width).map(<[u32]>::to_vec).collect()
}

fn is_subset_rows(left: &[u32], right: &[u32], arity: usize) -> bool {
    rows_set(left, arity).is_subset(&rows_set(right, arity))
}

fn source_fact_rows(rir: &Rir, relation: u32) -> Vec<u32> {
    let mut flat = Vec::new();
    for fact in rir.facts().iter().filter(|fact| fact.relation == relation) {
        flat.extend_from_slice(&rir.fact_values()[fact.first as usize..fact.last as usize]);
    }
    canonical_rows(&flat, usize::from(rir.relations()[relation as usize].arity))
}

fn ensure_exact_source_facts(
    layer_index: usize,
    relation_index: usize,
    relation_name: &str,
    arity: u8,
    expected_source_facts: &[u32],
    prepared_facts: &[u32],
) -> Result<(), VerifyError> {
    if prepared_facts == expected_source_facts {
        return Ok(());
    }
    let (row, expected, found) = first_tuple_difference(
        expected_source_facts,
        &canonical_rows(prepared_facts, usize::from(arity)),
        usize::from(arity),
    );
    Err(record_error(
        "Layer",
        layer_index,
        "SourceFacts",
        format!(
            "{relation_name} (RIR relation {relation_index}) row {row}: expected source fact {expected:?}, prepared {found:?}"
        ),
    ))
}

#[allow(
    clippy::too_many_arguments,
    reason = "Verification compares independent source, result and certificate bindings."
)]
fn verify_external_seed(
    seed_index: usize,
    seed: &crate::rel_stratified::ExternalSeed,
    layer: &crate::rel_stratified::LayerEvidence,
    relation_id: u32,
    source_name: &str,
    prepared_name: &str,
    arity: u8,
    tuples: &[u32],
) -> Result<(), VerifyError> {
    if seed.source_name != source_name {
        return Err(record_error(
            "ExternalSeed",
            seed_index,
            "SourceName",
            format!("expected {source_name}, found {}", seed.source_name),
        ));
    }
    if seed.prepared_relation != prepared_name {
        return Err(record_error(
            "ExternalSeed",
            seed_index,
            "PreparedRelation",
            format!("expected {prepared_name}, found {}", seed.prepared_relation),
        ));
    }
    if seed.arity != arity {
        return Err(record_error(
            "ExternalSeed",
            seed_index,
            "Arity",
            format!("{} expected arity {arity}", seed.source_name),
        ));
    }
    let width = usize::from(arity).max(1);
    let rows = u32::try_from(tuples.len() / width)
        .map_err(|_| record_error("ExternalSeed", seed_index, "Rows", "row count exceeds u32"))?;
    if seed.rows != rows {
        return Err(record_error(
            "ExternalSeed",
            seed_index,
            "Rows",
            format!("{} expected {rows}", seed.source_name),
        ));
    }
    let Some(input) = layer
        .input_digests
        .iter()
        .find(|input| input.relation == prepared_name)
    else {
        return Err(record_error(
            "ExternalSeed",
            seed_index,
            "InputDigest",
            format!("missing input digest for {prepared_name}"),
        ));
    };
    if input.arity != arity || input.rows != seed.rows || input.digest != seed.digest {
        return Err(record_error(
            "ExternalSeed",
            seed_index,
            "Digest",
            format!(
                "{} does not match layer-zero effective input digest",
                seed.source_name
            ),
        ));
    }
    if input_digest(prepared_name, arity, rows, tuples) != seed.digest {
        return Err(record_error(
            "ExternalSeed",
            seed_index,
            "Digest",
            format!("{} digest mismatch", seed.source_name),
        ));
    }
    if !layer.relations.iter().any(|relation| {
        relation.rir_relation == Some(relation_id)
            && relation.name == prepared_name
            && relation.input
    }) {
        return Err(record_error(
            "ExternalSeed",
            seed_index,
            "Relation",
            "seed does not name a layer-zero prepared input",
        ));
    }
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "Verification compares independent source, result and certificate bindings."
)]
fn verify_layer_relation_inventory(
    layer_index: usize,
    artifact: &EvidenceArtifact,
    rir: &Rir,
    source_names: &[String],
    layer: &crate::rel_stratified::LayerEvidence,
    admitted: &Admitted,
    rules: &[usize],
    derived: &[bool],
    needed: &[bool],
) -> Result<(), VerifyError> {
    let expected_source_ids: Vec<usize> = needed
        .iter()
        .enumerate()
        .filter_map(|(relation, &is_needed)| is_needed.then_some(relation))
        .collect();
    let actual_source_ids: Vec<usize> = layer
        .relations
        .iter()
        .filter_map(|relation| relation.rir_relation.map(|id| id as usize))
        .collect();
    if actual_source_ids != expected_source_ids {
        return Err(record_error(
            "Layer",
            layer_index,
            "SourceRelations",
            format!("recorded {actual_source_ids:?}, expected {expected_source_ids:?}"),
        ));
    }
    for (index, relation_id) in expected_source_ids.iter().copied().enumerate() {
        let declared = &layer.relations[index];
        let expected_name = mangled_relation_name(rir, relation_id as u32);
        if declared.name != expected_name
            || declared.source.as_deref() != Some(&source_names[relation_id])
        {
            return Err(record_error(
                "Layer",
                layer_index,
                "SourceRelation.Name",
                format!("index {index}, RIR relation {relation_id}"),
            ));
        }
        if declared.arity != rir.relations()[relation_id].arity {
            return Err(record_error(
                "Layer",
                layer_index,
                "SourceRelation.Arity",
                declared.name.to_string(),
            ));
        }
        if declared.input == derived[relation_id] {
            return Err(record_error(
                "Layer",
                layer_index,
                "SourceRelation.Input",
                declared.name.to_string(),
            ));
        }
    }

    let mut mapped = BTreeMap::<u32, &crate::rel_stratified::MaterializedRelation>::new();
    for (index, item) in layer.materializations.iter().enumerate() {
        if mapped.insert(item.literal, item).is_some() {
            return Err(record_error(
                "Materialization",
                index,
                "Literal",
                format!("duplicate source literal {}", item.literal),
            ));
        }
        let Some(literal) = rir.literals().get(item.literal as usize) else {
            return Err(record_error(
                "Materialization",
                index,
                "Literal",
                "literal index is outside re-lowered RIR",
            ));
        };
        let expected_kind = match literal.sign {
            SIGN_NEGATIVE => MaterializedKind::Complement,
            SIGN_COMPARISON => MaterializedKind::Comparison,
            SIGN_AGGREGATE => MaterializedKind::Aggregate,
            _ => {
                return Err(record_error(
                    "Materialization",
                    index,
                    "Literal",
                    "materialization does not name a non-monotone body literal",
                ))
            }
        };
        if item.kind != expected_kind {
            return Err(record_error(
                "Materialization",
                index,
                "Kind",
                format!(
                    "literal {} has sign {}, got {:?}",
                    item.literal, literal.sign, item.kind
                ),
            ));
        }
        let expected_arity = if literal.sign == SIGN_COMPARISON {
            2
        } else {
            literal.arity
        };
        if item.arity != expected_arity {
            return Err(record_error(
                "Materialization",
                index,
                "Arity",
                format!("literal {} expected arity {expected_arity}", item.literal),
            ));
        }
    }
    let mut expected_literals = BTreeSet::new();
    for &rule_index in rules {
        let rule = rir.rules()[rule_index];
        for literal_index in rule.first..rule.last {
            let literal = rir.literals()[literal_index as usize];
            if matches!(
                literal.sign,
                SIGN_NEGATIVE | SIGN_COMPARISON | SIGN_AGGREGATE
            ) {
                expected_literals.insert(literal_index);
                if !mapped.contains_key(&literal_index) {
                    return Err(record_error(
                        "Materialization",
                        literal_index as usize,
                        "Missing",
                        "non-monotone literal has no materialized relation mapping",
                    ));
                }
            }
        }
    }
    if mapped.keys().copied().collect::<BTreeSet<_>>() != expected_literals {
        return Err(record_error(
            "Materialization",
            0,
            "Inventory",
            "literal mapping contains missing or unrelated entries",
        ));
    }

    let mut output_records: Vec<(u32, MaterializedKind, String, u8, u32)> = Vec::new();
    for record in artifact
        .result
        .aggregates
        .iter()
        .filter(|record| record.layer as usize == layer_index)
    {
        output_records.push((
            record.declared,
            MaterializedKind::Aggregate,
            record.result.clone(),
            record.arity,
            record.uses,
        ));
    }
    for record in artifact
        .result
        .complements
        .iter()
        .filter(|record| record.layer as usize == layer_index)
    {
        output_records.push((
            record.declared,
            MaterializedKind::Complement,
            record.complement.clone(),
            record.arity,
            record.uses,
        ));
    }
    for record in artifact
        .result
        .filters
        .iter()
        .filter(|record| record.layer as usize == layer_index)
    {
        output_records.push((
            record.declared,
            MaterializedKind::Comparison,
            record.filter.clone(),
            2,
            record.uses,
        ));
    }
    output_records.sort_by_key(|entry| entry.0);
    let expected_total = expected_source_ids.len() + output_records.len();
    if layer.relations.len() != expected_total {
        return Err(record_error(
            "Layer",
            layer_index,
            "DeclaredRelations.Count",
            format!("expected {expected_total}, found {}", layer.relations.len()),
        ));
    }
    let mut previous_kind = 0u8;
    let mut output_names = BTreeSet::new();
    for (offset, (declared_index, kind, name, arity, uses)) in output_records.iter().enumerate() {
        let expected_declared = (expected_source_ids.len() + offset) as u32;
        if *declared_index != expected_declared {
            return Err(record_error(
                kind_name(*kind),
                offset,
                "Declared",
                format!("expected {expected_declared}, found {declared_index}"),
            ));
        }
        let kind_order = kind_order(*kind);
        if kind_order < previous_kind {
            return Err(record_error(
                "Layer",
                layer_index,
                "MaterializationOrder",
                "aggregate, complement, comparison declaration order is not canonical",
            ));
        }
        previous_kind = kind_order;
        if !output_names.insert(name.as_str()) {
            return Err(record_error(
                kind_name(*kind),
                offset,
                "Relation",
                format!("duplicate materialized relation {name}"),
            ));
        }
        let Some(declaration) = layer.relations.get(*declared_index as usize) else {
            return Err(record_error(
                kind_name(*kind),
                offset,
                "Declared",
                "outside layer declarations",
            ));
        };
        if declaration.name != *name
            || declaration.rir_relation.is_some()
            || declaration.source.is_some()
        {
            return Err(record_error(
                kind_name(*kind),
                offset,
                "Relation",
                "materialization declaration metadata mismatch",
            ));
        }
        if declaration.arity != *arity || !declaration.input || *uses == 0 {
            return Err(record_error(
                kind_name(*kind),
                offset,
                "DeclarationShape",
                "arity, input flag, or use count is invalid",
            ));
        }
        if admitted.relations()[*declared_index as usize].name != *name {
            return Err(record_error(
                kind_name(*kind),
                offset,
                "PreparedRelation",
                "declared relation does not match prepared source",
            ));
        }
    }
    let mut mapped_uses = BTreeMap::<(u8, String), Vec<u32>>::new();
    for item in &layer.materializations {
        let category = kind_order(item.kind);
        mapped_uses
            .entry((category, item.relation.clone()))
            .or_default()
            .push(item.literal);
    }
    for (record_index, (declared, kind, name, _, uses)) in output_records.iter().enumerate() {
        let category = kind_order(*kind);
        let mapped_literals = mapped_uses.get(&(category, name.clone())).ok_or_else(|| {
            record_error(
                kind_name(*kind),
                record_index,
                "Uses",
                format!("no literal maps to {name}"),
            )
        })?;
        if mapped_literals.len() != *uses as usize {
            return Err(record_error(
                kind_name(*kind),
                record_index,
                "Uses",
                format!("record says {uses}, map has {}", mapped_literals.len()),
            ));
        }
        if *kind == MaterializedKind::Comparison {
            let first = mapped_literals.iter().copied().min().unwrap_or(u32::MAX);
            let filter = artifact
                .result
                .filters
                .iter()
                .find(|r| r.layer as usize == layer_index && r.declared == *declared)
                .expect("filter output record");
            if filter.literal != first {
                return Err(record_error(
                    "Filter",
                    record_index,
                    "Literal",
                    format!(
                        "expected first mapped use {first}, found {}",
                        filter.literal
                    ),
                ));
            }
        }
    }
    for item in &layer.materializations {
        let has_output = output_records.iter().any(|(_, kind, name, arity, _)| {
            *kind == item.kind && name == &item.relation && *arity == item.arity
        });
        if !has_output {
            return Err(record_error(
                "Materialization",
                item.literal as usize,
                "Relation",
                format!("{} has no construction record", item.relation),
            ));
        }
    }
    for (item_index, item) in layer.materializations.iter().enumerate() {
        let Some(declared) = layer
            .relations
            .iter()
            .position(|relation| relation.name == item.relation)
        else {
            return Err(record_error(
                "Materialization",
                item_index,
                "Relation",
                format!("unknown prepared relation {}", item.relation),
            ));
        };
        if declared < expected_source_ids.len() || !layer.relations[declared].input {
            return Err(record_error(
                "Materialization",
                item_index,
                "Declared",
                "materialized relation must be a synthetic input",
            ));
        }
    }
    Ok(())
}

fn kind_order(kind: MaterializedKind) -> u8 {
    match kind {
        MaterializedKind::Aggregate => 1,
        MaterializedKind::Complement => 2,
        MaterializedKind::Comparison => 3,
    }
}

fn kind_name(kind: MaterializedKind) -> &'static str {
    match kind {
        MaterializedKind::Aggregate => "Aggregate",
        MaterializedKind::Complement => "Complement",
        MaterializedKind::Comparison => "Filter",
    }
}

fn verify_layer_rule_shapes(
    layer_index: usize,
    rir: &Rir,
    layer: &crate::rel_stratified::LayerEvidence,
    admitted: &Admitted,
    rule_indices: &[usize],
) -> Result<(), VerifyError> {
    if rule_indices.len() != admitted.rules().len() {
        return Err(record_error(
            "LayerRule",
            layer_index,
            "Count",
            format!(
                "source {}, prepared {}",
                rule_indices.len(),
                admitted.rules().len()
            ),
        ));
    }
    let mut source_relation = vec![None; rir.relations().len()];
    let mut prepared_by_name = BTreeMap::<&str, u32>::new();
    for (index, declared) in layer.relations.iter().enumerate() {
        prepared_by_name.insert(declared.name.as_str(), index as u32);
        if let Some(relation) = declared.rir_relation {
            source_relation[relation as usize] = Some(index as u32);
        }
    }
    let materialized_by_literal: BTreeMap<u32, &crate::rel_stratified::MaterializedRelation> =
        layer
            .materializations
            .iter()
            .map(|item| (item.literal, item))
            .collect();
    for (prepared_rule_index, &source_rule_index) in rule_indices.iter().enumerate() {
        let source_rule = rir.rules()[source_rule_index];
        let mut variable_of: Vec<u16> = Vec::with_capacity(8);
        let mut body = Vec::new();
        for &literal_index in rir.join_order(source_rule_index as u32) {
            let literal = rir.literals()[literal_index as usize];
            let relation = if literal.sign == SIGN_POSITIVE {
                source_relation
                    .get(literal.relation as usize)
                    .copied()
                    .flatten()
            } else {
                materialized_by_literal
                    .get(&literal_index)
                    .and_then(|item| prepared_by_name.get(item.relation.as_str()).copied())
            }
            .ok_or_else(|| {
                record_error(
                    "LayerRule",
                    prepared_rule_index,
                    "BodyRelation",
                    format!("source literal {literal_index} has no prepared relation"),
                )
            })?;
            let slots =
                source_slots(rir, literal_index, &mut variable_of, true).map_err(|detail| {
                    record_error("LayerRule", prepared_rule_index, "BodySlots", detail)
                })?;
            body.push(AtomRef { relation, slots });
        }
        let head = rir.literals()[source_rule.head as usize];
        let relation = source_relation
            .get(head.relation as usize)
            .copied()
            .flatten()
            .ok_or_else(|| {
                record_error(
                    "LayerRule",
                    prepared_rule_index,
                    "HeadRelation",
                    "source head relation is absent",
                )
            })?;
        let slots =
            source_slots(rir, source_rule.head, &mut variable_of, false).map_err(|detail| {
                record_error("LayerRule", prepared_rule_index, "HeadSlots", detail)
            })?;
        let expected = AdmittedRule {
            head: AtomRef { relation, slots },
            body,
            variables: variable_of.len() as u8,
        };
        if admitted.rules()[prepared_rule_index] != expected {
            return Err(record_error(
                "LayerRule",
                prepared_rule_index,
                "Shape",
                format!("prepared rule differs from source RIR rule {source_rule_index}: expected {expected:?}, got {:?}", admitted.rules()[prepared_rule_index]),
            ));
        }
    }
    Ok(())
}

fn source_slots(
    rir: &Rir,
    literal: u32,
    variables: &mut Vec<u16>,
    bind: bool,
) -> Result<Vec<Slot>, String> {
    let mut slots = Vec::new();
    for term in rir.literal_terms(literal) {
        if term.kind == TERM_CONSTANT {
            slots.push(Slot::Constant(term.value));
        } else if term.kind == TERM_VARIABLE {
            let index = match variables.iter().position(|value| *value == term.var) {
                Some(index) => index,
                None if bind => {
                    variables.push(term.var);
                    variables.len() - 1
                }
                None => {
                    return Err(format!(
                        "head literal {literal} contains an unbound variable"
                    ))
                }
            };
            slots.push(Slot::Variable(index as u8));
        } else {
            return Err(format!(
                "literal {literal} retains unsupported term kind {}",
                term.kind
            ));
        }
    }
    Ok(slots)
}

fn first_tuple_difference(
    left: &[u32],
    right: &[u32],
    width: usize,
) -> (usize, Option<Vec<u32>>, Option<Vec<u32>>) {
    let width = width.max(1);
    let left_rows = left.len() / width;
    let right_rows = right.len() / width;
    for row in 0..left_rows.max(right_rows) {
        let a = (row < left_rows).then(|| &left[row * width..(row + 1) * width]);
        let b = (row < right_rows).then(|| &right[row * width..(row + 1) * width]);
        if a != b {
            return (row, a.map(<[u32]>::to_vec), b.map(<[u32]>::to_vec));
        }
    }
    (left_rows.min(right_rows), None, None)
}

fn check_layer_certificate(
    layer_index: usize,
    layer: &crate::rel_stratified::LayerEvidence,
) -> Result<CheckedLayer, VerifyError> {
    if layer.layer as usize != layer_index {
        return Err(record_error(
            "Layer",
            layer_index,
            "Index",
            "layer index is out of sequence",
        ));
    }
    let prepared_identity = datalog::prepared_identity(&layer.prepared_source);
    if prepared_identity != layer.prepared_identity {
        return Err(record_error(
            "Layer",
            layer_index,
            "PreparedIdentity",
            "prepared identity mismatch",
        ));
    }
    let admitted = datalog::decode_prepared(&layer.prepared_source).map_err(|error| {
        record_error("Layer", layer_index, "PreparedSource", format!("{error:?}"))
    })?;
    if admitted.source_id() != layer.prepared_identity {
        return Err(record_error(
            "Layer",
            layer_index,
            "PreparedIdentity",
            "decoded identity mismatch",
        ));
    }
    if layer.relations.len() != admitted.relations().len() {
        return Err(record_error(
            "Layer",
            layer_index,
            "DeclaredRelations.Count",
            format!(
                "recorded {}, prepared {}",
                layer.relations.len(),
                admitted.relations().len()
            ),
        ));
    }
    for (index, (declared, prepared)) in
        layer.relations.iter().zip(admitted.relations()).enumerate()
    {
        if declared.name != prepared.name {
            return Err(record_error(
                "Layer",
                layer_index,
                "DeclaredRelations.Name",
                format!(
                    "index {index}: recorded {}, prepared {}",
                    declared.name, prepared.name
                ),
            ));
        }
        if declared.arity != prepared.arity {
            return Err(record_error(
                "Layer",
                layer_index,
                "DeclaredRelations.Arity",
                format!("relation {}", prepared.name),
            ));
        }
        if declared.input != prepared.input {
            return Err(record_error(
                "Layer",
                layer_index,
                "DeclaredRelations.Input",
                format!("relation {}", prepared.name),
            ));
        }
    }
    verify_input_digests(layer_index, layer, &admitted)?;
    if evidence_digest(b"trace", &layer.trace_certificate) != layer.trace_digest {
        return Err(record_error(
            "Layer",
            layer_index,
            "TraceDigest",
            "trace certificate digest mismatch",
        ));
    }
    if evidence_digest(b"ranked", &layer.ranked_certificate) != layer.ranked_digest {
        return Err(record_error(
            "Layer",
            layer_index,
            "RankedDigest",
            "ranked certificate digest mismatch",
        ));
    }
    let trace = decode_derivation_certificate(&layer.trace_certificate).map_err(|error| {
        record_error(
            "Layer",
            layer_index,
            "TraceCertificate",
            format!("{error:?}"),
        )
    })?;
    let ranked_cert = decode_ranked_certificate(&layer.ranked_certificate).map_err(|error| {
        record_error(
            "Layer",
            layer_index,
            "RankedCertificate",
            format!("{error:?}"),
        )
    })?;
    let trace_closure = derivation::check(Source::Prepared(&layer.prepared_source), &trace)
        .map_err(|error| record_error("Layer", layer_index, "TraceCheck", format!("{error:?}")))?;
    let ranked_closure = ranked::check(Source::Prepared(&layer.prepared_source), &ranked_cert)
        .map_err(|error| record_error("Layer", layer_index, "RankedCheck", format!("{error:?}")))?;
    if trace_closure.len() != ranked_closure.len() {
        return Err(record_error(
            "Layer",
            layer_index,
            "CheckerRelationCount",
            "trace and ranked relation counts differ",
        ));
    }
    for relation in 0..trace_closure.len() {
        if trace_closure[relation] != ranked_closure[relation] {
            let width = usize::from(admitted.relations()[relation].arity);
            let relation_name = admitted.relations()[relation].name.as_str();
            let (row, trace_row, ranked_row) =
                first_tuple_difference(&trace_closure[relation], &ranked_closure[relation], width);
            return Err(record_error(
                "Layer",
                layer_index,
                "CheckerClosure",
                format!("relation {relation_name}, row {row}: trace {trace_row:?}, ranked {ranked_row:?}"),
            ));
        }
    }
    Ok(CheckedLayer {
        admitted,
        closure: trace_closure,
        derivations: u32::try_from(trace.rules.len()).unwrap_or(u32::MAX),
    })
}

fn rows_of(admitted: &Admitted, relation: usize) -> Vec<u32> {
    let mut tuples = Vec::new();
    for fact in admitted
        .facts()
        .iter()
        .filter(|fact| fact.relation as usize == relation)
    {
        tuples.extend_from_slice(admitted.tuple(fact));
    }
    tuples
}

fn verify_input_digests(
    layer_index: usize,
    layer: &crate::rel_stratified::LayerEvidence,
    admitted: &Admitted,
) -> Result<(), VerifyError> {
    let expected_count = admitted
        .relations()
        .iter()
        .filter(|relation| relation.input)
        .count();
    if layer.input_digests.len() != expected_count {
        return Err(record_error(
            "Layer",
            layer_index,
            "InputDigests.Count",
            format!(
                "recorded {}, prepared inputs {expected_count}",
                layer.input_digests.len()
            ),
        ));
    }
    let mut seen = BTreeSet::new();
    for (index, digest) in layer.input_digests.iter().enumerate() {
        if !seen.insert(digest.relation.as_str()) {
            return Err(record_error(
                "Input",
                index,
                "Relation",
                format!("duplicate {}", digest.relation),
            ));
        }
        let Some(relation) = admitted
            .relations()
            .iter()
            .position(|r| r.name == digest.relation)
        else {
            return Err(record_error(
                "Input",
                index,
                "Relation",
                format!("unknown {}", digest.relation),
            ));
        };
        let prepared = &admitted.relations()[relation];
        if !prepared.input {
            return Err(record_error(
                "Input",
                index,
                "Relation",
                format!("{} is not an input", digest.relation),
            ));
        }
        if digest.arity != prepared.arity {
            return Err(record_error(
                "Input",
                index,
                "Arity",
                format!("{} has arity {}", digest.relation, prepared.arity),
            ));
        }
        let tuples = rows_of(admitted, relation);
        let width = usize::from(prepared.arity).max(1);
        let rows = tuples.len() / width;
        if !tuples.len().is_multiple_of(width) || u32::try_from(rows).ok() != Some(digest.rows) {
            return Err(record_error(
                "Input",
                index,
                "Rows",
                format!("{} tuple count mismatch", digest.relation),
            ));
        }
        if input_digest(&digest.relation, digest.arity, digest.rows, &tuples) != digest.digest {
            return Err(record_error(
                "Input",
                index,
                "Digest",
                format!("{} digest mismatch", digest.relation),
            ));
        }
    }
    for relation in admitted
        .relations()
        .iter()
        .filter(|relation| relation.input)
    {
        if !seen.contains(relation.name.as_str()) {
            return Err(record_error(
                "Input",
                0,
                "Relation",
                format!("missing {}", relation.name),
            ));
        }
    }
    Ok(())
}

/// Recheck a transferred evidence artifact without constructing or calling a
/// `Demand` evaluator. The remaining source/layer/construction checks are
/// performed below after all certificate closures are admitted.
pub fn verify_artifact(artifact: &EvidenceArtifact) -> Result<VerifiedSummary, VerifyError> {
    verify_artifact_with_budget(artifact, DEFAULT_WORKSPACE_BUDGET_BYTES)
}

/// Verify with an explicit cap on the workspace reconstructed from artifact
/// limits. This check runs before `Workspace::new` reserves any capacity.
pub fn verify_artifact_with_budget(
    artifact: &EvidenceArtifact,
    workspace_budget_bytes: u64,
) -> Result<VerifiedSummary, VerifyError> {
    let (workspace, policy) = lower_source(artifact, workspace_budget_bytes)?;
    let rir = workspace.rir();
    if artifact.chain.layers.len() != artifact.result.layers as usize {
        return Err(stage_error(
            "Chain",
            "LayerCount",
            "result and evidence layer counts differ",
        ));
    }
    if artifact.chain.layers.is_empty() {
        return Err(stage_error("Chain", "Layers", "empty layer chain"));
    }
    let mut checked = Vec::with_capacity(artifact.chain.layers.len());
    for (index, layer) in artifact.chain.layers.iter().enumerate() {
        checked.push(check_layer_certificate(index, layer)?);
    }
    let source_model = verify_source_inventory(artifact, rir, policy, &checked)?;
    let constructions = verify_constructions(artifact, rir, &checked, &source_model)?;
    verify_final_readout(artifact, rir, &checked, &source_model, &constructions)?;
    Ok(VerifiedSummary {
        layers: artifact.result.layers,
        source_relations: rir.relations().len(),
        complements: artifact.result.complements.len(),
        comparisons: artifact.result.filters.len(),
        aggregates: artifact.result.aggregates.len(),
    })
}

/// Parse the JSON transfer format with a structured error. The tier-2 command
/// owns file-size policy before it allocates the serialized artifact.
pub fn decode_artifact(bytes: &[u8]) -> Result<EvidenceArtifact, VerifyError> {
    serde_json::from_slice(bytes)
        .map_err(|error| stage_error("Artifact", "Json", error.to_string()))
}

// Construction and result checks are below; keeping these separate from the
// core-certificate pass makes the two verification layers explicit.
fn verify_source_inventory(
    artifact: &EvidenceArtifact,
    rir: &Rir,
    _policy: BodyPolicy,
    checked: &[CheckedLayer],
) -> Result<SourceModel, VerifyError> {
    let relation_names: Vec<String> = (0..rir.relations().len())
        .map(|relation| source_relation_name(rir, &artifact.chain.source_bytes, relation as u32))
        .collect();
    verify_readout_inventory(artifact, rir, &relation_names)?;
    let layer_of = independent_layers(rir)?;
    let layer_count = layer_of.iter().copied().max().unwrap_or(0) as usize + 1;
    if artifact.chain.layers.len() != layer_count || checked.len() != layer_count {
        return Err(stage_error(
            "Source",
            "LayerCount",
            format!("re-lowered source has {layer_count} layers"),
        ));
    }
    if artifact.result.closure.len() != rir.relations().len() {
        return Err(record_error(
            "Readout",
            0,
            "Closure.Count",
            format!(
                "recorded {}, source has {}",
                artifact.result.closure.len(),
                rir.relations().len()
            ),
        ));
    }

    let mut source_closure = vec![Vec::<u32>::new(); rir.relations().len()];
    for (fact_index, fact) in rir.facts().iter().enumerate() {
        let relation = fact.relation as usize;
        let width = usize::from(rir.relations()[relation].arity).max(1);
        let row = &rir.fact_values()[fact.first as usize..fact.last as usize];
        if row.len() != width {
            return Err(record_error(
                "Source",
                fact_index,
                "Fact.Arity",
                "re-lowered fact has inconsistent stride",
            ));
        }
        source_closure[relation].extend_from_slice(row);
    }
    for (relation, rows) in source_closure.iter_mut().enumerate() {
        *rows = canonical_rows(rows, usize::from(rir.relations()[relation].arity));
    }

    let (rules_by_layer, derived_by_layer, needed_by_layer) =
        source_layer_shapes(rir, &layer_of, layer_count)?;
    let mut seed_by_relation = BTreeMap::<u32, usize>::new();
    for (index, seed) in artifact.chain.external_seeds.iter().enumerate() {
        // Lowering makes these names unique, but the binding does not rely
        // on it: a name matching more than one relation is refused, never
        // resolved to the first.
        let mut matches = relation_names
            .iter()
            .enumerate()
            .filter(|(_, name)| **name == seed.source_name);
        let Some((relation, _)) = matches.next() else {
            return Err(record_error(
                "ExternalSeed",
                index,
                "SourceName",
                format!("unknown source relation {}", seed.source_name),
            ));
        };
        if matches.next().is_some() {
            return Err(record_error(
                "ExternalSeed",
                index,
                "SourceName",
                format!("ambiguous source relation {}", seed.source_name),
            ));
        }
        let relation = relation as u32;
        if seed_by_relation.insert(relation, index).is_some() {
            return Err(record_error(
                "ExternalSeed",
                index,
                "SourceName",
                format!("duplicate {}", seed.source_name),
            ));
        }
        if rir.relations()[relation as usize].kind != REL_INPUT
            || rir.relations()[relation as usize].flags & RELATION_WITNESS != 0
            || !rules_by_layer.iter().all(|rules| {
                !rules.iter().any(|&rule| {
                    rir.literals()[rir.rules()[rule].head as usize].relation == relation
                })
            })
        {
            return Err(record_error(
                "ExternalSeed",
                index,
                "SourceName",
                format!("{} is not a free input relation", seed.source_name),
            ));
        }
        if layer_of[relation as usize] != 0 {
            return Err(record_error(
                "ExternalSeed",
                index,
                "Layer",
                "external source input must be present in layer zero",
            ));
        }
    }

    for layer_index in 0..layer_count {
        let layer = &artifact.chain.layers[layer_index];
        let checked_layer = &checked[layer_index];
        let admitted = &checked_layer.admitted;
        verify_layer_relation_inventory(
            layer_index,
            artifact,
            rir,
            &relation_names,
            layer,
            admitted,
            &rules_by_layer[layer_index],
            &derived_by_layer[layer_index],
            &needed_by_layer[layer_index],
        )?;
        verify_layer_rule_shapes(
            layer_index,
            rir,
            layer,
            admitted,
            &rules_by_layer[layer_index],
        )?;

        for (relation, record) in rir.relations().iter().enumerate() {
            if !needed_by_layer[layer_index][relation] {
                continue;
            }
            let Some(prepared_index) = layer
                .relations
                .iter()
                .position(|prepared| prepared.rir_relation == Some(relation as u32))
            else {
                return Err(record_error(
                    "Layer",
                    layer_index,
                    "SourceRelation",
                    format!("missing {}", relation_names[relation]),
                ));
            };
            if derived_by_layer[layer_index][relation] {
                let actual = rows_of(admitted, prepared_index);
                let expected_source_facts = source_fact_rows(rir, relation as u32);
                ensure_exact_source_facts(
                    layer_index,
                    relation,
                    &relation_names[relation],
                    record.arity,
                    &expected_source_facts,
                    &actual,
                )?;
                continue;
            }
            let actual = rows_of(admitted, prepared_index);
            if layer_index == 0 {
                let source_rows = rows_set(&source_closure[relation], usize::from(record.arity));
                let actual_rows = rows_set(&actual, usize::from(record.arity));
                if !source_rows.is_subset(&actual_rows) {
                    return Err(record_error(
                        "Layer",
                        layer_index,
                        "SourceFacts",
                        format!("{} source facts are absent", relation_names[relation]),
                    ));
                }
                let has_external_rows = !actual_rows.is_subset(&source_rows);
                let seed_index = seed_by_relation.get(&(relation as u32)).copied();
                if has_external_rows && seed_index.is_none() {
                    return Err(record_error(
                        "ExternalSeed",
                        relation,
                        "Missing",
                        format!(
                            "{} has effective input rows but no seed record",
                            relation_names[relation]
                        ),
                    ));
                }
                if let Some(seed_index) = seed_index {
                    // Source facts are already bound to the RIR. Added external
                    // rows must use the original dictionary, before aggregates.
                    if let Some(&value) = actual_rows
                        .difference(&source_rows)
                        .flat_map(|row| row.iter())
                        .find(|&&value| value >= rir.domain())
                    {
                        return Err(record_error(
                            "ExternalSeed",
                            seed_index,
                            "Value",
                            format!(
                                "{} value {value} is outside source dictionary {}",
                                relation_names[relation],
                                rir.domain()
                            ),
                        ));
                    }
                    verify_external_seed(
                        seed_index,
                        &artifact.chain.external_seeds[seed_index],
                        layer,
                        relation as u32,
                        &relation_names[relation],
                        &layer.relations[prepared_index].name,
                        record.arity,
                        &actual,
                    )?;
                }
                source_closure[relation] = actual;
            } else if actual != source_closure[relation] {
                return Err(record_error(
                    "Layer",
                    layer_index,
                    "PriorLayerInput",
                    format!(
                        "{} input differs from prior checked closure",
                        relation_names[relation]
                    ),
                ));
            }
        }

        // Each derived source relation becomes available to subsequent layers
        // only through this layer's independently checked prepared closure.
        for (relation, derived) in derived_by_layer[layer_index].iter().enumerate() {
            if !derived {
                continue;
            }
            let Some(prepared) = layer
                .relations
                .iter()
                .position(|item| item.rir_relation == Some(relation as u32))
            else {
                return Err(record_error(
                    "Layer",
                    layer_index,
                    "DerivedRelation",
                    format!("missing source relation {}", relation_names[relation]),
                ));
            };
            source_closure[relation] = canonical_rows(
                &checked_layer.closure[prepared],
                usize::from(rir.relations()[relation].arity),
            );
            let source_facts = source_fact_rows(rir, relation as u32);
            if !is_subset_rows(
                &source_facts,
                &source_closure[relation],
                usize::from(rir.relations()[relation].arity),
            ) {
                return Err(record_error(
                    "Layer",
                    layer_index,
                    "DerivedClosure",
                    format!("{} omitted source facts", relation_names[relation]),
                ));
            }
        }
    }
    Ok(SourceModel {
        layer_of,
        source_closure,
        prepared_names: rir
            .relations()
            .iter()
            .enumerate()
            .map(|(relation, _)| mangled_relation_name(rir, relation as u32))
            .collect(),
        base_values: base_readout_values(artifact, rir),
        layer_count,
    })
}

fn verify_constructions(
    artifact: &EvidenceArtifact,
    rir: &Rir,
    checked: &[CheckedLayer],
    model: &SourceModel,
) -> Result<ConstructionSummary, VerifyError> {
    verify_all_constructions(artifact, rir, checked, model)
}

fn verify_final_readout(
    artifact: &EvidenceArtifact,
    rir: &Rir,
    checked: &[CheckedLayer],
    model: &SourceModel,
    constructions: &ConstructionSummary,
) -> Result<(), VerifyError> {
    verify_final_result(artifact, rir, checked, model, constructions)
}

#[derive(Clone)]
struct ValueDictionary {
    entries: Vec<(u8, i64)>,
    integer_ids: BTreeMap<i64, u32>,
    values: Vec<EvidenceValueReadout>,
    base: u32,
}

impl ValueDictionary {
    fn new(rir: &Rir, base_values: &[EvidenceValueReadout]) -> Self {
        let mut integer_ids = BTreeMap::new();
        let entries = rir
            .values()
            .iter()
            .enumerate()
            .map(|(id, value)| {
                if value.kind == VALUE_INT {
                    integer_ids.entry(value.int).or_insert(id as u32);
                }
                (value.kind, value.int)
            })
            .collect();
        Self {
            entries,
            integer_ids,
            values: base_values.to_vec(),
            base: base_values.len() as u32,
        }
    }

    fn intern_integer(&mut self, value: i64, limit: u32) -> Result<(u32, bool), String> {
        if let Some(&id) = self.integer_ids.get(&value) {
            return Ok((id, false));
        }
        if self.entries.len() >= limit as usize || self.entries.len() >= u32::MAX as usize {
            return Err(format!(
                "aggregate value {value} exceeds dictionary limit {limit}"
            ));
        }
        let id = self.entries.len() as u32;
        self.entries.push((VALUE_INT, value));
        self.integer_ids.insert(value, id);
        self.values.push(EvidenceValueReadout {
            id,
            kind: VALUE_INT,
            text: value.to_string(),
        });
        Ok((id, true))
    }

    fn integer(&self, id: u32) -> Option<i64> {
        self.entries
            .get(id as usize)
            .filter(|entry| entry.0 == VALUE_INT)
            .map(|entry| entry.1)
    }
}

fn compare_values(dictionary: &ValueDictionary, operator: u8, left: u32, right: u32) -> bool {
    match operator {
        CMP_EQ => left == right,
        CMP_NE => left != right,
        CMP_LT | CMP_LE | CMP_GT | CMP_GE => {
            let (Some(a), Some(b)) = (dictionary.integer(left), dictionary.integer(right)) else {
                return false;
            };
            match operator {
                CMP_LT => a < b,
                CMP_LE => a <= b,
                CMP_GT => a > b,
                _ => a >= b,
            }
        }
        _ => false,
    }
}

fn type_range(rir: &Rir, column_type: u8) -> (u32, u32) {
    let kind = match column_type {
        TYPE_INT => VALUE_INT,
        TYPE_TEXT => VALUE_TEXT,
        TYPE_ENTITY => VALUE_ENTITY,
        TYPE_BOOL => VALUE_BOOL,
        _ => return (0, rir.values().len() as u32),
    };
    let span = rir.type_range(kind);
    (span.start, span.end)
}

fn independent_column_domains(
    rir: &Rir,
    model: &SourceModel,
    rule_index: usize,
    literal_index: u32,
    layer: u32,
    dictionary_len: u32,
) -> Result<(Vec<Vec<u32>>, Vec<ColumnDomain>), VerifyError> {
    let literal = rir.literals()[literal_index as usize];
    let column_types = if literal.relation == u32::MAX {
        &[][..]
    } else {
        rir.column_types(literal.relation)
    };
    let mut domains = Vec::with_capacity(usize::from(literal.arity));
    let mut descriptions = Vec::with_capacity(usize::from(literal.arity));
    for (column, term) in rir.literal_terms(literal_index).iter().enumerate() {
        let column_type = column_types.get(column).copied().unwrap_or(TYPE_UNKNOWN);
        let (type_start, type_end) = type_range(rir, column_type);
        let (source, values) = if term.kind == TERM_CONSTANT {
            (DomainSource::Constant(term.value), vec![term.value])
        } else if term.kind == TERM_VARIABLE {
            let sites = rir.binding_sites(rule_index as u32, term.var);
            let named: Vec<(String, u8)> = sites
                .iter()
                .map(|site| {
                    (
                        model.prepared_names[site.relation as usize].clone(),
                        site.column,
                    )
                })
                .collect();
            let established = !sites.is_empty()
                && sites.iter().all(|site| {
                    let relation = site.relation as usize;
                    let derived_somewhere = rir
                        .rules()
                        .iter()
                        .any(|rule| rir.literals()[rule.head as usize].relation == site.relation);
                    !derived_somewhere || model.layer_of[relation] < layer
                });
            if !established {
                (
                    DomainSource::Dictionary(named),
                    (0..dictionary_len).collect(),
                )
            } else {
                let mut values = BTreeSet::new();
                for site in sites {
                    let relation = site.relation as usize;
                    let arity = usize::from(rir.relations()[relation].arity).max(1);
                    let rows = &model.source_closure[relation];
                    for row in rows.chunks(arity) {
                        let Some(&value) = row.get(usize::from(site.column)) else {
                            return Err(record_error(
                                "Domain",
                                literal_index as usize,
                                format!("ColumnDomains.{column}.Sites"),
                                "binding site column exceeds its relation arity",
                            ));
                        };
                        if value >= dictionary_len {
                            return Err(record_error(
                                "Domain",
                                literal_index as usize,
                                format!("ColumnDomains.{column}.Values"),
                                format!(
                                    "binding value {value} is outside dictionary {dictionary_len}"
                                ),
                            ));
                        }
                        values.insert(value);
                    }
                }
                (DomainSource::Bound(named), values.into_iter().collect())
            }
        } else {
            return Err(record_error(
                "Domain",
                literal_index as usize,
                format!("ColumnDomains.{column}.Term"),
                format!("unsupported term kind {}", term.kind),
            ));
        };
        descriptions.push(ColumnDomain {
            column: column as u8,
            column_type,
            type_start,
            type_end,
            source,
            values: values.clone(),
        });
        domains.push(values);
    }
    Ok((domains, descriptions))
}

fn independent_aggregate(
    rows: &[u32],
    arity: u8,
    column: u8,
    operator: u8,
    dictionary: &mut ValueDictionary,
    domain_limit: u32,
    literal_index: u32,
) -> Result<(Vec<u32>, u32), VerifyError> {
    let width = usize::from(arity);
    let column = usize::from(column);
    if width == 0 || column >= width || !rows.len().is_multiple_of(width) {
        return Err(record_error(
            "Aggregate",
            literal_index as usize,
            "Column",
            "aggregate shape is invalid",
        ));
    }
    if !matches!(
        operator,
        AGG_COUNT | AGG_MIN | AGG_MAX | AGG_SUM | ARITH_ADD | ARITH_SUBTRACT | ARITH_MULTIPLY
    ) {
        return Err(record_error(
            "Aggregate",
            literal_index as usize,
            "Operator",
            format!("unknown aggregate operator {operator}"),
        ));
    }
    if matches!(operator, ARITH_ADD | ARITH_SUBTRACT | ARITH_MULTIPLY) {
        if width != 3 || column != 2 {
            return Err(record_error(
                "Aggregate",
                literal_index as usize,
                "Column",
                "arithmetic shape is invalid",
            ));
        }
        let mut output = Vec::with_capacity(rows.len());
        let mut interned = 0;
        for row in rows_set(rows, width) {
            let integer = |id| {
                dictionary.integer(id).map(i128::from).ok_or_else(|| {
                    record_error(
                        "Aggregate",
                        literal_index as usize,
                        "InputValue",
                        "arithmetic operand is not an integer",
                    )
                })
            };
            let left = integer(row[0])?;
            let right = integer(row[1])?;
            if integer(row[2])? != 0 {
                return Err(record_error(
                    "Aggregate",
                    literal_index as usize,
                    "InputValue",
                    "arithmetic placeholder is not zero",
                ));
            }
            let result = match operator {
                ARITH_ADD => left + right,
                ARITH_SUBTRACT => left - right,
                _ => left * right,
            };
            let result = i64::try_from(result).map_err(|_| {
                record_error(
                    "Aggregate",
                    literal_index as usize,
                    "Result",
                    "arithmetic result is outside i64",
                )
            })?;
            let (id, added) =
                dictionary
                    .intern_integer(result, domain_limit)
                    .map_err(|detail| {
                        record_error("Aggregate", literal_index as usize, "Dictionary", detail)
                    })?;
            interned += u32::from(added);
            output.extend_from_slice(&row[..2]);
            output.push(id);
        }
        return Ok((output, interned));
    }
    let distinct_rows = rows_set(rows, width);
    let mut groups = BTreeMap::<Vec<u32>, i128>::new();
    for tuple in &distinct_rows {
        let value = tuple[column];
        let payload = dictionary.integer(value);
        if operator != AGG_COUNT && payload.is_none() {
            return Err(record_error(
                "Aggregate",
                literal_index as usize,
                "InputValue",
                format!("value id {value} is not an integer"),
            ));
        }
        let mut key = Vec::with_capacity(width.saturating_sub(1));
        key.extend_from_slice(&tuple[..column]);
        key.extend_from_slice(&tuple[column + 1..]);
        let payload = i128::from(payload.unwrap_or(0));
        groups
            .entry(key)
            .and_modify(|accumulator| {
                *accumulator = match operator {
                    AGG_COUNT => *accumulator + 1,
                    AGG_MIN => (*accumulator).min(payload),
                    AGG_MAX => (*accumulator).max(payload),
                    _ => *accumulator + payload,
                }
            })
            .or_insert(if operator == AGG_COUNT { 1 } else { payload });
    }
    let mut output = Vec::with_capacity(groups.len().saturating_mul(width));
    let mut interned = 0u32;
    for (key, accumulator) in groups {
        let result = i64::try_from(accumulator).map_err(|_| {
            record_error(
                "Aggregate",
                literal_index as usize,
                "Result",
                "aggregate result is outside i64",
            )
        })?;
        let (id, added) = dictionary
            .intern_integer(result, domain_limit)
            .map_err(|detail| {
                record_error("Aggregate", literal_index as usize, "Dictionary", detail)
            })?;
        interned += u32::from(added);
        output.extend_from_slice(&key);
        output.push(id);
    }
    Ok((output, interned))
}

fn checked_domain_product(
    domains: &[Vec<u32>],
    limit: u64,
    kind: &'static str,
    index: usize,
) -> Result<u64, VerifyError> {
    let mut product = 1u64;
    for domain in domains {
        product = product
            .checked_mul(domain.len() as u64)
            .ok_or_else(|| record_error(kind, index, "Universe", "domain product overflows u64"))?;
        if product > limit {
            return Err(record_error(
                kind,
                index,
                "Universe",
                format!("rebuilt {product} exceeds safe construction bound {limit}"),
            ));
        }
    }
    Ok(product)
}

fn independent_complement(
    domains: &[Vec<u32>],
    closure: &[u32],
    domain: u32,
    universe: u64,
) -> (u64, u32, Vec<u32>) {
    let width = domains.len();
    if width == 0 || domains.iter().any(Vec::is_empty) {
        return (universe, 0, Vec::new());
    }
    let mut present = BTreeSet::<u64>::new();
    for row in closure.chunks(width) {
        let key = row.iter().fold(0u64, |key, &value| {
            key * u64::from(domain) + u64::from(value)
        });
        present.insert(key);
    }
    let reserve = usize::try_from(universe).unwrap_or(0).saturating_mul(width);
    let mut complement = Vec::<u32>::with_capacity(reserve.min(16 * 1024 * 1024));
    let mut tuple = vec![0usize; width];
    loop {
        let row: Vec<u32> = tuple
            .iter()
            .enumerate()
            .map(|(column, &position)| domains[column][position])
            .collect();
        let key = row.iter().fold(0u64, |key, &value| {
            key * u64::from(domain) + u64::from(value)
        });
        if !present.contains(&key) {
            complement.extend_from_slice(&row);
        }
        let mut column = width;
        while column > 0 {
            column -= 1;
            tuple[column] += 1;
            if tuple[column] < domains[column].len() {
                break;
            }
            tuple[column] = 0;
        }
        if column == 0 && tuple[0] == 0 {
            break;
        }
    }
    let inside = closure
        .chunks(width)
        .filter(|row| {
            row.iter()
                .enumerate()
                .all(|(index, value)| domains[index].binary_search(value).is_ok())
        })
        .count() as u32;
    (universe, inside, complement)
}

fn independent_filter(
    dictionary: &ValueDictionary,
    operator: u8,
    domains: &[Vec<u32>],
    universe: u64,
    literal_index: u32,
) -> Result<(u64, Vec<u32>), VerifyError> {
    if domains.len() != 2 {
        return Err(record_error(
            "Filter",
            literal_index as usize,
            "ColumnDomains",
            "comparison requires two domains",
        ));
    }
    let mut pairs = Vec::<u32>::new();
    for &left in &domains[0] {
        for &right in &domains[1] {
            if compare_values(dictionary, operator, left, right) {
                pairs.push(left);
                pairs.push(right);
            }
        }
    }
    Ok((universe, pairs))
}

fn verify_materialized_facts(
    layer_index: usize,
    declared: usize,
    name: &str,
    expected: &[u32],
    checked: &CheckedLayer,
    kind: &'static str,
    record_index: usize,
) -> Result<(), VerifyError> {
    let arity = usize::from(checked.admitted.relations()[declared].arity);
    let actual = rows_of(&checked.admitted, declared);
    if actual != expected {
        let (row, a, b) = first_tuple_difference(expected, &canonical_rows(&actual, arity), arity);
        return Err(record_error(
            kind,
            record_index,
            "Facts",
            format!(
                "layer {layer_index}, relation {name}, row {row}: rebuilt {a:?}, prepared {b:?}"
            ),
        ));
    }
    let closure = &checked.closure[declared];
    if canonical_rows(closure, arity) != expected {
        let (row, a, b) = first_tuple_difference(expected, &canonical_rows(closure, arity), arity);
        return Err(record_error(
            kind,
            record_index,
            "Closure",
            format!(
                "layer {layer_index}, relation {name}, row {row}: rebuilt {a:?}, checked {b:?}"
            ),
        ));
    }
    Ok(())
}

fn compare_aggregate_record(
    index: usize,
    actual: &AggregateRecord,
    expected: &AggregateRecord,
) -> Result<(), VerifyError> {
    macro_rules! field {
        ($name:ident) => {
            if actual.$name != expected.$name {
                return Err(record_error(
                    "Aggregate",
                    index,
                    stringify!($name),
                    format!("expected {:?}, found {:?}", expected.$name, actual.$name),
                ));
            }
        };
    }
    field!(relation);
    field!(source);
    field!(result);
    field!(declared);
    field!(operator);
    field!(column);
    field!(group_columns);
    field!(arity);
    field!(closure_tuples);
    field!(facts);
    field!(interned);
    field!(dictionary_before);
    field!(layer);
    field!(uses);
    field!(digest);
    Ok(())
}

fn compare_complement_record(
    index: usize,
    actual: &ComplementRecord,
    expected: &ComplementRecord,
) -> Result<(), VerifyError> {
    macro_rules! field {
        ($name:ident) => {
            if actual.$name != expected.$name {
                return Err(record_error(
                    "Complement",
                    index,
                    stringify!($name),
                    format!("expected {:?}, found {:?}", expected.$name, actual.$name),
                ));
            }
        };
    }
    field!(relation);
    field!(source);
    field!(complement);
    field!(declared);
    field!(arity);
    field!(column_domains);
    field!(universe);
    field!(closure_tuples);
    field!(closure_inside);
    field!(facts);
    field!(dictionary);
    field!(layer);
    field!(uses);
    field!(digest);
    Ok(())
}

fn compare_filter_record(
    index: usize,
    actual: &FilterRecord,
    expected: &FilterRecord,
) -> Result<(), VerifyError> {
    macro_rules! field {
        ($name:ident) => {
            if actual.$name != expected.$name {
                return Err(record_error(
                    "Filter",
                    index,
                    stringify!($name),
                    format!("expected {:?}, found {:?}", expected.$name, actual.$name),
                ));
            }
        };
    }
    field!(literal);
    field!(operator);
    field!(filter);
    field!(declared);
    field!(column_domains);
    field!(dictionary);
    field!(universe);
    field!(facts);
    field!(layer);
    field!(uses);
    field!(digest);
    Ok(())
}

fn mapped_materialization(
    layer: &crate::rel_stratified::LayerEvidence,
    literal: u32,
    expected_kind: MaterializedKind,
) -> Result<&crate::rel_stratified::MaterializedRelation, VerifyError> {
    let item = layer
        .materializations
        .iter()
        .find(|item| item.literal == literal)
        .ok_or_else(|| {
            record_error(
                "Materialization",
                literal as usize,
                "Missing",
                "source literal has no mapping",
            )
        })?;
    if item.kind != expected_kind {
        return Err(record_error(
            "Materialization",
            literal as usize,
            "Kind",
            format!("expected {expected_kind:?}, found {:?}", item.kind),
        ));
    }
    Ok(item)
}

fn prepared_declared(
    layer: &crate::rel_stratified::LayerEvidence,
    name: &str,
) -> Result<usize, VerifyError> {
    layer
        .relations
        .iter()
        .position(|relation| relation.name == name)
        .ok_or_else(|| {
            record_error(
                "Materialization",
                0,
                "Relation",
                format!("unknown prepared relation {name}"),
            )
        })
}

fn verify_all_constructions(
    artifact: &EvidenceArtifact,
    rir: &Rir,
    checked: &[CheckedLayer],
    model: &SourceModel,
) -> Result<ConstructionSummary, VerifyError> {
    for (index, record) in artifact.result.complements.iter().enumerate() {
        if record.layer as usize >= model.layer_count {
            return Err(record_error(
                "Complement",
                index,
                "Layer",
                "outside the checked chain",
            ));
        }
    }
    for (index, record) in artifact.result.filters.iter().enumerate() {
        if record.layer as usize >= model.layer_count {
            return Err(record_error(
                "Filter",
                index,
                "Layer",
                "outside the checked chain",
            ));
        }
    }
    for (index, record) in artifact.result.aggregates.iter().enumerate() {
        if record.layer as usize >= model.layer_count {
            return Err(record_error(
                "Aggregate",
                index,
                "Layer",
                "outside the checked chain",
            ));
        }
    }
    let widest = rir
        .relations()
        .iter()
        .map(|relation| relation.arity)
        .max()
        .unwrap_or(1);
    let domain_limit = ergodis_rel_frontend::lower::max_domain_for_arity(widest);
    let mut dictionary = ValueDictionary::new(rir, &model.base_values);
    let mut filter_facts = 0u64;
    let mut aggregate_facts = 0u64;
    let mut complement_facts = 0u64;
    let mut complement_bytes = 0u64;

    #[allow(
        clippy::needless_range_loop,
        reason = "The admitted layer count bounds several parallel evidence arrays."
    )]
    for layer_index in 0..model.layer_count {
        let layer = &artifact.chain.layers[layer_index];
        let checked_layer = &checked[layer_index];
        let layer_number = layer_index as u32;
        let rule_indices: Vec<usize> = rir
            .rules()
            .iter()
            .enumerate()
            .filter_map(|(index, rule)| {
                let head_relation = rir.literals()[rule.head as usize].relation as usize;
                (model.layer_of[head_relation] == layer_number).then_some(index)
            })
            .collect();
        let source_relation_count = layer
            .relations
            .iter()
            .take_while(|relation| relation.rir_relation.is_some())
            .count();
        let mut layer_rows: u64 = layer.relations[..source_relation_count]
            .iter()
            .enumerate()
            .filter(|(_, relation)| relation.input)
            .map(|(index, relation)| {
                let width = usize::from(relation.arity).max(1);
                rows_of(&checked_layer.admitted, index).len() as u64 / width as u64
            })
            .sum();
        if layer_rows > crate::rel_stratified::MAX_LAYER_TUPLES {
            return Err(record_error(
                "Layer",
                layer_index,
                "Facts",
                format!("source inputs exceed layer tuple bound: {layer_rows}"),
            ));
        }

        let mut expected_aggregates = Vec::<AggregateRecord>::new();
        let mut aggregate_by_signature = BTreeMap::<(u32, u8, u8), usize>::new();
        for &rule_index in &rule_indices {
            let rule = rir.rules()[rule_index];
            for literal_index in rule.first..rule.last {
                let literal = rir.literals()[literal_index as usize];
                if literal.sign != SIGN_AGGREGATE {
                    continue;
                }
                let signature = (
                    literal.relation,
                    literal.op,
                    u8::try_from(literal.aggregate_column_or_guard_first).map_err(|_| {
                        record_error(
                            "Aggregate",
                            literal_index as usize,
                            "Column",
                            "column does not fit u8",
                        )
                    })?,
                );
                let item =
                    mapped_materialization(layer, literal_index, MaterializedKind::Aggregate)?;
                let declared = prepared_declared(layer, &item.relation)?;
                if let Some(&record_index) = aggregate_by_signature.get(&signature) {
                    let previous = &mut expected_aggregates[record_index];
                    if previous.result != item.relation || previous.declared as usize != declared {
                        return Err(record_error(
                            "Aggregate",
                            record_index,
                            "SharedRelation",
                            "same aggregate signature maps to different relations",
                        ));
                    }
                    previous.uses = previous.uses.saturating_add(1);
                    continue;
                }

                let target = literal.relation as usize;
                let relation = rir.relations()[target];
                let source_rows = &model.source_closure[target];
                let closure_tuples = rows_set(source_rows, usize::from(relation.arity)).len();
                let projected = u64::try_from(closure_tuples).unwrap_or(u64::MAX);
                if layer_rows.saturating_add(projected) > crate::rel_stratified::MAX_LAYER_TUPLES {
                    return Err(record_error(
                        "Aggregate",
                        literal_index as usize,
                        "LayerTupleBound",
                        "aggregate projection exceeds layer tuple bound",
                    ));
                }
                let dictionary_before = dictionary.entries.len() as u32;
                let (tuples, interned) = independent_aggregate(
                    source_rows,
                    relation.arity,
                    signature.2,
                    literal.op,
                    &mut dictionary,
                    domain_limit,
                    literal_index,
                )?;
                let facts = u32::try_from(tuples.len() / usize::from(relation.arity).max(1))
                    .map_err(|_| {
                        record_error(
                            "Aggregate",
                            literal_index as usize,
                            "Facts",
                            "aggregate fact count exceeds u32",
                        )
                    })?;
                let expected = AggregateRecord {
                    relation: literal.relation,
                    source: model.prepared_names[target].clone(),
                    result: item.relation.clone(),
                    declared: u32::try_from(declared).map_err(|_| {
                        record_error(
                            "Aggregate",
                            literal_index as usize,
                            "Declared",
                            "relation index exceeds u32",
                        )
                    })?,
                    operator: literal.op,
                    column: signature.2,
                    group_columns: (0..relation.arity)
                        .filter(|column| *column != signature.2)
                        .collect(),
                    arity: relation.arity,
                    closure_tuples: u32::try_from(closure_tuples).map_err(|_| {
                        record_error(
                            "Aggregate",
                            literal_index as usize,
                            "ClosureTuples",
                            "tuple count exceeds u32",
                        )
                    })?,
                    facts,
                    interned,
                    dictionary_before,
                    layer: layer_number,
                    uses: 1,
                    digest: record_digest(b"aggregate", &item.relation, relation.arity, &tuples),
                };
                verify_materialized_facts(
                    layer_index,
                    declared,
                    &item.relation,
                    &tuples,
                    checked_layer,
                    "Aggregate",
                    expected_aggregates.len(),
                )?;
                aggregate_facts += u64::from(facts);
                layer_rows += u64::from(facts);
                aggregate_by_signature.insert(signature, expected_aggregates.len());
                expected_aggregates.push(expected);
            }
        }

        let actual_aggregates: Vec<(usize, &AggregateRecord)> = artifact
            .result
            .aggregates
            .iter()
            .enumerate()
            .filter(|(_, record)| record.layer == layer_number)
            .collect();
        if actual_aggregates.len() != expected_aggregates.len() {
            return Err(record_error(
                "Aggregate",
                expected_aggregates.len().min(actual_aggregates.len()),
                "Count",
                format!(
                    "rebuilt {}, recorded {} in layer {layer_number}",
                    expected_aggregates.len(),
                    actual_aggregates.len()
                ),
            ));
        }
        for (expected, (global_index, actual)) in expected_aggregates.iter().zip(actual_aggregates)
        {
            compare_aggregate_record(global_index, actual, expected)?;
        }

        // The prepared contract floors an empty domain at one. Its actual
        // dictionary includes this layer's independently rebuilt aggregates.
        let expected_domain = (dictionary.entries.len() as u32).max(1);
        if checked_layer.admitted.domain() != expected_domain {
            return Err(record_error(
                "Layer",
                layer_index,
                "Domain",
                format!(
                    "rebuilt dictionary requires domain {expected_domain}, prepared {}",
                    checked_layer.admitted.domain()
                ),
            ));
        }

        let mut expected_complements = Vec::<ComplementRecord>::new();
        let mut complement_by_signature = BTreeMap::<(u32, Vec<Vec<u32>>), usize>::new();
        for &rule_index in &rule_indices {
            let rule = rir.rules()[rule_index];
            for literal_index in rule.first..rule.last {
                let literal = rir.literals()[literal_index as usize];
                if literal.sign != SIGN_NEGATIVE {
                    continue;
                }
                let item =
                    mapped_materialization(layer, literal_index, MaterializedKind::Complement)?;
                let declared = prepared_declared(layer, &item.relation)?;
                let (domains, descriptions) = independent_column_domains(
                    rir,
                    model,
                    rule_index,
                    literal_index,
                    layer_number,
                    dictionary.entries.len() as u32,
                )?;
                let target = literal.relation as usize;
                let signature = (literal.relation, domains.clone());
                if let Some(&record_index) = complement_by_signature.get(&signature) {
                    let previous = &mut expected_complements[record_index];
                    if previous.complement != item.relation
                        || previous.declared as usize != declared
                    {
                        return Err(record_error(
                            "Complement",
                            record_index,
                            "SharedRelation",
                            "same complement signature maps to different relations",
                        ));
                    }
                    previous.uses = previous.uses.saturating_add(1);
                    continue;
                }
                let product_limit = crate::rel_stratified::MAX_COMPLEMENT
                    .min(crate::rel_stratified::MAX_LAYER_TUPLES.saturating_sub(layer_rows));
                let universe = checked_domain_product(
                    &domains,
                    product_limit,
                    "Complement",
                    literal_index as usize,
                )?;
                let (universe, closure_inside, tuples) = independent_complement(
                    &domains,
                    &model.source_closure[target],
                    checked_layer.admitted.domain(),
                    universe,
                );
                let arity = rir.relations()[target].arity;
                let width = usize::from(arity).max(1);
                let closure_tuples = rows_set(&model.source_closure[target], width).len();
                let facts = u32::try_from(tuples.len() / width).map_err(|_| {
                    record_error(
                        "Complement",
                        literal_index as usize,
                        "Facts",
                        "complement fact count exceeds u32",
                    )
                })?;
                let expected = ComplementRecord {
                    relation: literal.relation,
                    source: model.prepared_names[target].clone(),
                    complement: item.relation.clone(),
                    declared: u32::try_from(declared).map_err(|_| {
                        record_error(
                            "Complement",
                            literal_index as usize,
                            "Declared",
                            "relation index exceeds u32",
                        )
                    })?,
                    arity,
                    column_domains: descriptions,
                    universe,
                    closure_tuples: u32::try_from(closure_tuples).map_err(|_| {
                        record_error(
                            "Complement",
                            literal_index as usize,
                            "ClosureTuples",
                            "tuple count exceeds u32",
                        )
                    })?,
                    closure_inside,
                    facts,
                    dictionary: dictionary.entries.len() as u32,
                    layer: layer_number,
                    uses: 1,
                    digest: record_digest(b"complement", &item.relation, arity, &tuples),
                };
                verify_materialized_facts(
                    layer_index,
                    declared,
                    &item.relation,
                    &tuples,
                    checked_layer,
                    "Complement",
                    expected_complements.len(),
                )?;
                complement_facts += u64::from(facts);
                complement_bytes += u64::from(facts) * u64::from(arity) * 4;
                layer_rows += u64::from(facts);
                complement_by_signature.insert(signature, expected_complements.len());
                expected_complements.push(expected);
            }
        }
        let actual_complements: Vec<(usize, &ComplementRecord)> = artifact
            .result
            .complements
            .iter()
            .enumerate()
            .filter(|(_, record)| record.layer == layer_number)
            .collect();
        if actual_complements.len() != expected_complements.len() {
            return Err(record_error(
                "Complement",
                expected_complements.len().min(actual_complements.len()),
                "Count",
                format!(
                    "rebuilt {}, recorded {} in layer {layer_number}",
                    expected_complements.len(),
                    actual_complements.len()
                ),
            ));
        }
        for (expected, (global_index, actual)) in
            expected_complements.iter().zip(actual_complements)
        {
            compare_complement_record(global_index, actual, expected)?;
        }

        let mut expected_filters = Vec::<FilterRecord>::new();
        let mut filter_by_signature = BTreeMap::<(u8, Vec<Vec<u32>>), usize>::new();
        for &rule_index in &rule_indices {
            let rule = rir.rules()[rule_index];
            for literal_index in rule.first..rule.last {
                let literal = rir.literals()[literal_index as usize];
                if literal.sign != SIGN_COMPARISON {
                    continue;
                }
                let item =
                    mapped_materialization(layer, literal_index, MaterializedKind::Comparison)?;
                let declared = prepared_declared(layer, &item.relation)?;
                let (domains, descriptions) = independent_column_domains(
                    rir,
                    model,
                    rule_index,
                    literal_index,
                    layer_number,
                    dictionary.entries.len() as u32,
                )?;
                let signature = (literal.op, domains.clone());
                if let Some(&record_index) = filter_by_signature.get(&signature) {
                    let previous = &mut expected_filters[record_index];
                    if previous.filter != item.relation || previous.declared as usize != declared {
                        return Err(record_error(
                            "Filter",
                            record_index,
                            "SharedRelation",
                            "same comparison signature maps to different relations",
                        ));
                    }
                    previous.uses = previous.uses.saturating_add(1);
                    continue;
                }
                let product_limit = crate::rel_stratified::MAX_FILTER
                    .min(crate::rel_stratified::MAX_LAYER_TUPLES.saturating_sub(layer_rows));
                let universe = checked_domain_product(
                    &domains,
                    product_limit,
                    "Filter",
                    literal_index as usize,
                )?;
                let (universe, tuples) =
                    independent_filter(&dictionary, literal.op, &domains, universe, literal_index)?;
                let facts = u32::try_from(tuples.len() / 2).map_err(|_| {
                    record_error(
                        "Filter",
                        literal_index as usize,
                        "Facts",
                        "filter fact count exceeds u32",
                    )
                })?;
                let expected = FilterRecord {
                    literal: literal_index,
                    operator: literal.op,
                    filter: item.relation.clone(),
                    declared: u32::try_from(declared).map_err(|_| {
                        record_error(
                            "Filter",
                            literal_index as usize,
                            "Declared",
                            "relation index exceeds u32",
                        )
                    })?,
                    column_domains: descriptions,
                    dictionary: dictionary.entries.len() as u32,
                    universe,
                    facts,
                    layer: layer_number,
                    uses: 1,
                    digest: record_digest(b"comparison", &item.relation, 2, &tuples),
                };
                verify_materialized_facts(
                    layer_index,
                    declared,
                    &item.relation,
                    &tuples,
                    checked_layer,
                    "Filter",
                    expected_filters.len(),
                )?;
                filter_facts += u64::from(facts);
                layer_rows += u64::from(facts);
                filter_by_signature.insert(signature, expected_filters.len());
                expected_filters.push(expected);
            }
        }
        let actual_filters: Vec<(usize, &FilterRecord)> = artifact
            .result
            .filters
            .iter()
            .enumerate()
            .filter(|(_, record)| record.layer == layer_number)
            .collect();
        if actual_filters.len() != expected_filters.len() {
            return Err(record_error(
                "Filter",
                expected_filters.len().min(actual_filters.len()),
                "Count",
                format!(
                    "rebuilt {}, recorded {} in layer {layer_number}",
                    expected_filters.len(),
                    actual_filters.len()
                ),
            ));
        }
        for (expected, (global_index, actual)) in expected_filters.iter().zip(actual_filters) {
            compare_filter_record(global_index, actual, expected)?;
        }

        verify_layer_report(artifact, layer_index, checked_layer, rule_indices.len())?;
    }

    Ok(ConstructionSummary {
        values: dictionary.values,
        dictionary_base: dictionary.base,
        dictionary: dictionary.entries.len() as u32,
        filter_facts,
        aggregate_facts,
        complement_facts,
        complement_bytes,
    })
}

fn verify_layer_report(
    artifact: &EvidenceArtifact,
    layer_index: usize,
    checked: &CheckedLayer,
    expected_rules: usize,
) -> Result<(), VerifyError> {
    let Some(report) = artifact.result.reports.get(layer_index) else {
        return Err(record_error(
            "LayerReport",
            layer_index,
            "Missing",
            "layer report is absent",
        ));
    };
    let layer_number = layer_index as u32;
    if report.layer != layer_number {
        return Err(record_error(
            "LayerReport",
            layer_index,
            "Layer",
            format!("expected {layer_number}, found {}", report.layer),
        ));
    }
    if report.body_policy != artifact.chain.body_policy {
        return Err(record_error(
            "LayerReport",
            layer_index,
            "BodyPolicy",
            "report differs from source-bound body policy",
        ));
    }
    let admitted = &checked.admitted;
    let expected_relations = u32::try_from(admitted.relations().len()).unwrap_or(u32::MAX);
    let expected_inputs = u32::try_from(
        admitted
            .relations()
            .iter()
            .filter(|relation| relation.input)
            .count(),
    )
    .unwrap_or(u32::MAX);
    let expected_facts: u64 = admitted
        .relations()
        .iter()
        .enumerate()
        .filter(|(_, relation)| relation.input)
        .map(|(relation, record)| {
            let width = usize::from(record.arity).max(1);
            rows_of(admitted, relation).len() as u64 / width as u64
        })
        .sum();
    let expected_values: u64 = admitted
        .relations()
        .iter()
        .enumerate()
        .filter(|(_, relation)| relation.input)
        .map(|(relation, _)| rows_of(admitted, relation).len() as u64)
        .sum();
    let expected_derived: u64 = checked
        .closure
        .iter()
        .zip(admitted.relations())
        .filter(|(_, relation)| !relation.input)
        .map(|(tuples, relation)| tuples.len() as u64 / usize::from(relation.arity).max(1) as u64)
        .sum();
    for (field_name, actual, expected) in [
        (
            "Relations",
            report.relations as u64,
            u64::from(expected_relations),
        ),
        ("Inputs", report.inputs as u64, u64::from(expected_inputs)),
        ("Rules", report.rules as u64, expected_rules as u64),
        ("Facts", report.facts as u64, expected_facts),
        ("LayerValues", report.layer_values, expected_values),
        ("Derived", report.derived as u64, expected_derived),
        (
            "Derivations",
            report.derivations as u64,
            u64::from(checked.derivations),
        ),
    ] {
        if actual != expected {
            return Err(record_error(
                "LayerReport",
                layer_index,
                field_name,
                format!("expected {expected}, found {actual}"),
            ));
        }
    }
    Ok(())
}

fn verify_final_result(
    artifact: &EvidenceArtifact,
    rir: &Rir,
    checked: &[CheckedLayer],
    model: &SourceModel,
    constructions: &ConstructionSummary,
) -> Result<(), VerifyError> {
    if artifact.result.layers as usize != model.layer_count || checked.len() != model.layer_count {
        return Err(record_error(
            "Totals",
            0,
            "Layers",
            "final layer count differs from re-lowered source",
        ));
    }
    if artifact.result.reports.len() != model.layer_count {
        return Err(record_error(
            "LayerReport",
            model.layer_count,
            "Count",
            format!(
                "expected {}, found {}",
                model.layer_count,
                artifact.result.reports.len()
            ),
        ));
    }
    if artifact.result.closure.len() != rir.relations().len() {
        return Err(record_error(
            "Closure",
            0,
            "Count",
            "closure relation count differs from source",
        ));
    }
    for relation in 0..rir.relations().len() {
        let arity = usize::from(rir.relations()[relation].arity);
        let expected = &model.source_closure[relation];
        let actual = &artifact.result.closure[relation];
        // Nullary rows carry a presence marker, rather than a dictionary ID.
        if arity != 0 {
            if let Some(&value) = actual
                .iter()
                .find(|&&value| value >= constructions.dictionary)
            {
                return Err(record_error(
                    "Closure",
                    relation,
                    "Value",
                    format!(
                        "{} value {value} is outside final dictionary {}",
                        model.prepared_names[relation], constructions.dictionary
                    ),
                ));
            }
        }
        if actual != expected {
            let (row, a, b) =
                first_tuple_difference(expected, &canonical_rows(actual, arity), arity);
            return Err(record_error(
                "Closure",
                relation,
                format!("{}[{row}]", model.prepared_names[relation]),
                format!("source-bound checked tuple {a:?}, result tuple {b:?}"),
            ));
        }
    }
    if artifact.result.readout.values != constructions.values {
        let mismatch = artifact
            .result
            .readout
            .values
            .iter()
            .zip(&constructions.values)
            .position(|(actual, expected)| actual != expected)
            .unwrap_or(
                artifact
                    .result
                    .readout
                    .values
                    .len()
                    .min(constructions.values.len()),
            );
        return Err(record_error(
            "Readout",
            mismatch,
            "Values.Entry",
            "aggregate-extended dictionary differs from independent intern order",
        ));
    }
    for (field_name, actual, expected) in [
        (
            "DictionaryBase",
            artifact.result.dictionary_base,
            constructions.dictionary_base,
        ),
        (
            "Dictionary",
            artifact.result.dictionary,
            constructions.dictionary,
        ),
    ] {
        if actual != expected {
            return Err(record_error(
                "Totals",
                0,
                field_name,
                format!("expected {expected}, found {actual}"),
            ));
        }
    }
    for (field_name, actual, expected) in [
        (
            "FilterFacts",
            artifact.result.filter_facts,
            constructions.filter_facts,
        ),
        (
            "AggregateFacts",
            artifact.result.aggregate_facts,
            constructions.aggregate_facts,
        ),
        (
            "ComplementFacts",
            artifact.result.complement_facts,
            constructions.complement_facts,
        ),
        (
            "ComplementBytes",
            artifact.result.complement_bytes,
            constructions.complement_bytes,
        ),
    ] {
        if actual != expected {
            return Err(record_error(
                "Totals",
                0,
                field_name,
                format!("expected {expected}, found {actual}"),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
