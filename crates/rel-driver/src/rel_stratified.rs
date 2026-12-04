//! The stratified projection of a normalized relational IR: one prepared core
//! source and trace/ranked certificate checks per layer, with finite
//! complements, comparison filters and aggregate results materialized at layer
//! boundaries as needed.
//!
//! The core rule contract remains positive Datalog. A negative literal
//! `not R(t)` becomes a positive atom over a complement relation whose facts
//! are the tuples of the finite column domains absent from the established
//! closure of `R`. The complement is an ordinary input of the next prepared
//! source. Core certificates check that positive source; they do not justify
//! the construction of its inputs.
//!
//! **Positive least models.** Each checked layer has both a derivation
//! certificate and a ranked certificate. The trace checker follows supplied
//! premises; the ranked checker searches for lower-rank support. Both check
//! whole-model closure, including relations not displayed by the caller. They
//! share source admission, relation stores, index probing and support-side
//! helpers, but use separate closure implementations. Equal checked closures
//! feed subsequent layers. Ordinary prepared evaluation checks the held admitted
//! source and assumes the caller supplied matching RIR and source bytes.
//!
//! **Construction and transferred evidence.** [`verify_records`] rebuilds
//! recorded complements, filters and aggregates using producer machinery,
//! relative to a supplied closure and dictionary. It does not check positive
//! certificates, re-admit source, establish temporal provenance or detect every
//! missing record. Ordinary [`evaluate`] also checks construction references
//! against the supplied RIR, but returns no transferable certificate envelope.
//! [`evaluate_with_evidence`] captures that envelope; a receiver uses
//! [`crate::rel_evidence_verify::verify_artifact`] to re-lower its recorded
//! source, re-admit prepared layers, check both positive certificates, rebuild
//! nonpositive inputs with set-based code and compare the final readout. The
//! receiver must pin a required source and effective input identities outside
//! the artifact; internal consistency does not authorize its inputs.
//!
//! Changed rules, facts or domains require fresh admission and full replay.
//! Same-signature complement sharing within an evaluation provides no cross-run
//! incremental certificate reuse. ADR 0004 specifies these boundaries and the
//! separate weighted source/chain contracts.
//!
//! **Which domain a complement column ranges over: the values that argument
//! position can actually take.** For a negative literal `not R(t₁ … t_k)` in a
//! rule, argument `i`'s domain `Dᵢ` is the singleton `{c}` when `tᵢ` is the
//! constant `c`, and otherwise the union, over the positive body literals of the
//! same rule that bind `tᵢ`'s variable, of the values that binding column holds
//! in the certified closure of its relation. The complement is built over
//! `∏ᵢ Dᵢ` minus the closure of `R`, and range restriction guarantees each such
//! variable has at least one binding positive literal.
//!
//! This is exact one column at a time: a derivation binds `tᵢ`'s variable
//! through some positive literal of its own rule, so the value it takes is one
//! that literal's column holds, so it lies in `Dᵢ`; no tuple outside `∏ᵢ Dᵢ` is
//! ever asked about, and a tuple that is never asked about cannot change the
//! fixed point whether the complement holds it or not. When some `Dᵢ` is empty
//! the complement is empty and the rule derives nothing — which is right,
//! because an empty binding column means no derivation reaches that literal at
//! all.
//!
//! **A binding relation whose closure is not yet established.** A positive
//! literal may name a relation derived in the *same* layer, whose closure is
//! not complete when the complement is built. Reading a partial closure would
//! shrink `Dᵢ` below the values the variable can take and lose derivations, so
//! such a column falls back to the whole value dictionary. Only a relation
//! with no deriving rule, or one whose layer is strictly earlier, is read.
//!
//! **A complement is identified by its relation and its column-domain
//! signature**, not by its relation alone, and two negative literals with the
//! same signature share one complement relation and one set of facts.
//!
//! **Layers, not strata, are the programs.** The stratifier's strata are a
//! topological order of the dependency graph's strongly connected components,
//! and a purely positive program has as many of them as it has components —
//! the transitive-closure fixture has two. Splitting there would create
//! multiple prepared-source evaluations for every positive source, for no gain:
//! the demand-driven evaluator computes the joint least fixed point of any
//! positive program in one pass. So a boundary is added only where negation or
//! aggregation needs an earlier relation's complete closure. A layer is the set
//! of strata that can be computed together: `layer(s) = max over the rules of
//! stratum s of layer(s') + 1` for a negative or aggregate body relation in
//! stratum `s'`, and `+ 0` for a positive one. A program with no negation or
//! aggregation has one layer and uses the same prepared-source evaluation
//! path.

use ergodis_contract::datalog::{
    prepared_identity, BudgetBound, BudgetObject, BudgetRefusal, PreparedAtom, PreparedRelation,
    PreparedRule, PreparedSource, Slot,
};
use ergodis_contract::rule_contract::Error as CoreError;
use ergodis_rules::demand::{Demand, Policy, MAX_ROWS};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::time::Instant;

use crate::rel_evidence_common::{
    body_policy_code, dedup_rows, evidence_digest, input_digest, record_digest,
};
use crate::rel_lowering::{self, Readout, ValueReadout};
use ergodis_rel_frontend::lower::{
    BindSite, BodyPolicy, Budget, LowerFailure, Rir, Span, AGG_COUNT, AGG_MAX, AGG_MIN, AGG_SUM,
    ARITH_ADD, ARITH_MULTIPLY, ARITH_SUBTRACT, CMP_EQ, CMP_GE, CMP_GT, CMP_LE, CMP_LT, CMP_NE,
    MAX_ARITY, MAX_BODY, SIGN_AGGREGATE, SIGN_COMPARISON, SIGN_COST_DEFINITION, SIGN_NEGATIVE,
    SIGN_POSITIVE, TERM_CONSTANT, TYPE_BOOL, TYPE_ENTITY, TYPE_INT, TYPE_MIXED, TYPE_TEXT,
    TYPE_UNKNOWN, VALUE_BOOL, VALUE_ENTITY, VALUE_INT, VALUE_TEXT,
};
use ergodis_rel_frontend::Limits;
use ergodis_rel_frontend::NONE;

/// Largest number of tuples one layer's program may hold, over every relation
/// it declares: the closures it reads forward, and every complement, filter and
/// aggregate relation it materializes.
///
/// This replaces the serialization bound the route carried while it built each
/// layer as a `rule_contract::Program` and hashed its canonical JSON. That bound
/// was the core's `MAX_BYTES` of one mebibyte against about 45 bytes per
/// materialized fact, so it stopped the route at about 22,000 facts in a layer —
/// a limit set by an encoding rather than by anything the evaluation costs. The
/// prepared constructor hands the core flat tuples and serializes nothing, so
/// the encoding has no say; what is left to bound is the materialization
/// itself, which is what this is.
///
/// It is this route's own declared bound, like [`MAX_COMPLEMENT`] and
/// [`MAX_FILTER`], and it is the same number as those: a layer may materialize
/// as many tuples as one negation may. It is checked against the *projected*
/// total before each construct is enumerated, so the refusal carries its numbers
/// and nothing large is built first: a complement and a filter project their
/// column domains' product, and an aggregate the tuple count of the closure it
/// reads, which bounds its groups. A single negation over whole-dictionary
/// columns therefore reaches it at essentially the same dictionary size
/// `MAX_COMPLEMENT` does, and a layer with several constructs reaches it sooner,
/// which is the point: the bound is on the layer, because the layer is what is
/// held in memory at once.
pub const MAX_LAYER_TUPLES: u64 = 1 << 22;

/// Maximum candidate tuples in one complement or comparison filter.
///
/// The shared 2^22 policy caps a four-column flat `u32` payload at 64 MiB.
/// Complement construction and record verification also each allocate a
/// one-byte-per-entry membership vector, capped at 4 MiB. This route policy
/// bounds each materialization independently of core key representability and
/// evaluator index fallbacks.
pub const MAX_COMPLEMENT: u64 = 1 << 22;
pub const MAX_FILTER: u64 = 1 << 22;

/// What went wrong. A lowering failure carries `REL05xx` and its spans; a core
/// error is the contract, the evaluator or a checker refusing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The projection refused the program, with a span.
    Lowering(LowerFailure),
    /// The core contract, the demand-driven evaluator or a checker refused.
    Core(CoreError),
    /// The derivation checker and the ranked checker disagreed on one layer's
    /// closure. Neither is trusted over the other, so this is a failure rather
    /// than a choice.
    CheckersDisagree(CheckerDisagreement),
    /// A public replay result has malformed shape or a complement, filter or
    /// aggregate record does not rebuild. Index zero denotes a shared-shape
    /// failure that cannot be attributed to one record.
    RecordMismatch {
        kind: RecordKind,
        index: usize,
        field: RecordField,
    },
    /// A stratified materialization ceiling refused a projected tuple count.
    /// The failure preserves REL0503 and its span; these companion values keep
    /// the projection through `u64::MAX` where its legacy `u32` fields saturate.
    /// A projected product saturated at `u64::MAX` is at least that large.
    RouteBudget {
        layer: u32,
        failure: LowerFailure,
        projected: u64,
        limit: u64,
    },
    /// A core budget refusal attributed to the layer whose prepared program
    /// produced it. The complete core record stays intact; a mapped RIR
    /// relation and source span are supplied when the core object identifies
    /// one. Only a per-relation MaxRows refusal carries the additional REL0503
    /// `LowerFailure`; workspace and other bounds retain their own units and
    /// exact core values.
    LayerRefusal {
        layer: u32,
        relation: Option<LayerRelation>,
        source_span: Option<Span>,
        refusal: BudgetRefusal,
        lower_failure: Option<LowerFailure>,
    },
    /// A coarse provider refused one generated layer before reserving its
    /// demand workspace. Native callers keep the core's ordinary workspace
    /// policy; bounded providers opt into this check at the cold boundary.
    WorkspaceLimit {
        layer: u32,
        requested_bytes: u64,
        limit_bytes: u64,
    },
    /// A frozen weighted minimum did not match the target RIR relation shape.
    WeightedSeed,
    /// An external seed did not name a unique source input with tuples in its
    /// declared dictionary and relation shape.
    ExternalInput {
        relation: String,
        issue: ExternalInputIssue,
        tuple: Option<usize>,
        expected: Option<u8>,
        actual: Option<usize>,
        value: Option<u32>,
    },
    /// Evidence could not be bound to the prepared layer or source metadata it
    /// claims to describe.
    EvidenceInvariant { layer: u32, field: EvidenceField },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Lowering(failure) => {
                write!(
                    f,
                    "lowering refusal {} ({:?})",
                    failure.code.id(),
                    failure.budget
                )
            }
            Self::Core(error) => write!(f, "core error: {error}"),
            Self::CheckersDisagree(disagreement) => write!(
                f,
                "checkers disagreed on layer {} relation {}",
                disagreement.layer, disagreement.relation
            ),
            Self::RecordMismatch { kind, index, field } => {
                write!(f, "record mismatch ({kind:?} #{index}, {field:?})")
            }
            Self::RouteBudget {
                layer,
                projected,
                limit,
                ..
            } => write!(
                f,
                "layer {layer} route budget exceeded ({projected} > {limit})"
            ),
            Self::LayerRefusal { layer, refusal, .. } => {
                write!(f, "layer {layer} core budget refusal ({refusal:?})")
            }
            Self::WorkspaceLimit {
                layer,
                requested_bytes,
                limit_bytes,
            } => write!(
                f,
                "layer {layer} workspace limit exceeded ({requested_bytes} > {limit_bytes} bytes)"
            ),
            Self::WeightedSeed => write!(f, "weighted seed did not match target relation shape"),
            Self::ExternalInput {
                relation, issue, ..
            } => write!(f, "external input `{relation}` rejected ({issue:?})"),
            Self::EvidenceInvariant { layer, field } => {
                write!(f, "evidence invariant failed on layer {layer} ({field:?})")
            }
        }
    }
}

impl std::error::Error for Error {}

/// Why an externally supplied input relation was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalInputIssue {
    UnknownRelation,
    DuplicateName,
    NotInput,
    WrongArity,
    ValueOutOfDomain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvidenceField {
    PreparedSource,
    PreparedIdentity,
    RelationMetadata,
    InputDigest,
    Materialization,
    ExternalSeed,
    CertificateEncoding,
}

fn record_mismatch(kind: RecordKind, index: usize, field: RecordField) -> Error {
    Error::RecordMismatch { kind, index, field }
}

fn layer_refusal(
    layer: u32,
    refusal: BudgetRefusal,
    names: &[String],
    index_of: &[u32],
    rir: &Rir,
    fallback_span: Span,
) -> Error {
    let core_index = match refusal.object {
        BudgetObject::Relation { index } => Some(index),
        _ => None,
    };
    let rir_index = core_index.and_then(|index| {
        index_of
            .iter()
            .position(|&mapped| mapped == index)
            .map(|at| at as u32)
    });
    let relation = core_index.zip(rir_index).and_then(|(index, rir_index)| {
        names.get(index as usize).map(|name| LayerRelation {
            rir_index,
            name: name.clone(),
        })
    });
    let source_span = rir_index.map(|index| {
        let relation = rir.relations()[index as usize];
        Span {
            start: relation.start,
            end: relation.end,
        }
    });
    let lower_failure = (refusal.bound == BudgetBound::MaxRows
        && matches!(refusal.object, BudgetObject::Relation { .. }))
    .then(|| {
        let relation_site = rir_index.map_or(NONE, |index| rir.relations()[index as usize].site);
        LowerFailure::budget(
            Budget::RowCapacity,
            refusal.observed.min(u64::from(u32::MAX)) as u32,
            refusal
                .limit
                .unwrap_or(u64::from(u32::MAX))
                .min(u64::from(u32::MAX)) as u32,
            source_span.unwrap_or(fallback_span),
            relation_site,
        )
    });
    Error::LayerRefusal {
        layer,
        relation,
        source_span,
        refusal,
        lower_failure,
    }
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

fn checker_disagreement(
    layer: u32,
    relation_index: u32,
    relation: &str,
    evaluated: &[u32],
    checked: &[u32],
    width: usize,
) -> Error {
    let (row, evaluated, checked) = first_tuple_difference(evaluated, checked, width);
    Error::CheckersDisagree(CheckerDisagreement {
        layer,
        relation_index,
        relation: relation.to_owned(),
        row,
        evaluated,
        checked,
    })
}

fn checker_relation_count_disagreement(layer: u32, index: usize, relation: &str) -> Error {
    Error::CheckersDisagree(CheckerDisagreement {
        layer,
        relation_index: index as u32,
        relation: relation.to_owned(),
        row: 0,
        evaluated: None,
        checked: None,
    })
}

fn route_budget_failure(
    layer: u32,
    budget: Budget,
    found: u64,
    limit: u64,
    span: Span,
    related: u32,
) -> Option<Error> {
    (found > limit).then(|| Error::RouteBudget {
        layer,
        failure: LowerFailure::budget(
            budget,
            found.min(u64::from(u32::MAX)) as u32,
            limit.min(u64::from(u32::MAX)) as u32,
            span,
            related,
        ),
        projected: found,
        limit,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerRelation {
    pub rir_index: u32,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckerDisagreement {
    pub layer: u32,
    /// The relation's per-layer prepared-source index.
    pub relation_index: u32,
    pub relation: String,
    pub row: usize,
    pub evaluated: Option<Vec<u32>>,
    pub checked: Option<Vec<u32>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordKind {
    Shape,
    Complement,
    Filter,
    Aggregate,
    Totals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordField {
    Relation,
    Arity,
    ColumnDomains,
    Source,
    Dictionary,
    Layer,
    Uses,
    ColumnType,
    DomainShape,
    DomainValues,
    Universe,
    Limit,
    Closure,
    FactCount,
    ClosureCount,
    ClosureInside,
    Digest,
    Operator,
    Column,
    GroupColumns,
    DictionaryBefore,
    Interned,
    RelationCount,
    DictionaryShape,
    DictionaryBase,
    Layers,
    Reports,
    Domain,
    ValueIds,
    Values,
    RelationShape,
    RelationNames,
    ComplementFacts,
    ComplementBytes,
    FilterFacts,
    AggregateFacts,
    AggregateValue,
    Literal,
    Materialization,
}

impl From<LowerFailure> for Error {
    fn from(failure: LowerFailure) -> Self {
        Self::Lowering(failure)
    }
}

impl From<CoreError> for Error {
    fn from(error: CoreError) -> Self {
        Self::Core(error)
    }
}

/// Ceiling for the dictionary accepted by core-bound relations in this RIR.
/// Generated comparison filters have arity two, which has the same ceiling as
/// arity one; other generated relations retain a source relation's arity.
fn domain_limit_for_rir(rir: &Rir) -> u32 {
    let widest = rir
        .relations()
        .iter()
        .map(|relation| relation.arity)
        .max()
        .unwrap_or(0);
    ergodis_rel_frontend::lower::max_domain_for_arity(widest)
}

fn replay_domain_limit(result: &Stratified) -> Option<u32> {
    let arities = result
        .readout
        .relations
        .iter()
        .map(|relation| relation.arity)
        .chain(result.filters.iter().map(|_| 2))
        .chain(result.aggregates.iter().map(|record| record.arity))
        .chain(result.complements.iter().map(|record| record.arity));
    let mut widest = 0;
    for arity in arities {
        if arity == 0 || arity > MAX_ARITY {
            return None;
        }
        widest = widest.max(arity);
    }
    (widest != 0).then(|| ergodis_rel_frontend::lower::max_domain_for_arity(widest))
}

/// How one argument position's domain was obtained. This is the provenance a
/// checker rebuilds `Dᵢ` from, so it names relations and columns rather than
/// carrying only the result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum DomainSource {
    /// The argument is the constant of this dictionary id, so the domain is its
    /// singleton.
    Constant(u32),
    /// The argument is a variable, and the domain is the union over these
    /// binding sites — each the mangled name of a positive body literal's
    /// relation and the column of it that holds the variable — of the values
    /// that column holds in the relation's certified closure.
    Bound(Vec<(String, u8)>),
    /// The argument is a variable at least one of whose binding relations had no
    /// established closure when the complement was built, so the domain is the
    /// whole value dictionary. The binding sites are recorded anyway, because
    /// they say why.
    Dictionary(Vec<(String, u8)>),
}

/// One argument position of a materialized complement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnDomain {
    /// The argument position.
    pub column: u8,
    /// The negated relation's column type at this position, as the relational IR
    /// recorded it.
    pub column_type: u8,
    /// The dictionary's dense id range for that type, half-open. Recorded so a
    /// reader sees the sub-range the column's values lie in without re-deriving
    /// it; it is not used to narrow the domain, for the reason the report's
    /// "Semantics adopted" section gives.
    pub type_start: u32,
    pub type_end: u32,
    /// How the domain was obtained.
    pub source: DomainSource,
    /// The domain itself, ascending. `values.len()` is `|Dᵢ|`.
    pub values: Vec<u32>,
}

/// One complement relation the stratified projection materialized, recorded so
/// that a checker can rebuild it from the preceding layer's certified closure.
///
/// A complement is now specific to the column-domain signature of its use sites
/// rather than to the negated relation alone, so the record carries, per column,
/// how that column's domain was obtained and what it came out as. That is what
/// makes `∏ᵢ Dᵢ` independently rebuildable: the sources name only relations
/// whose closure is final, so recomputing them at any later point gives the same
/// sets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComplementRecord {
    /// The relational-IR id of the negated relation.
    pub relation: u32,
    /// The mangled backend name of the negated relation.
    pub source: String,
    /// The complement relation's name in the layer program that reads it.
    pub complement: String,
    /// Its index among the relations that layer declares, which is how the
    /// prepared source addresses it.
    pub declared: u32,
    pub arity: u8,
    /// The domain each column ranges over, with its provenance.
    pub column_domains: Vec<ColumnDomain>,
    /// The product of the column domains, `∏ᵢ |Dᵢ|`.
    pub universe: u64,
    /// Tuples in the certified closure of the negated relation.
    pub closure_tuples: u32,
    /// Tuples of that closure that lie inside `∏ᵢ Dᵢ`. The rest are tuples the
    /// relation holds at values this use site cannot ask about; `facts +
    /// closure_inside` is the universe, and `closure_inside <= closure_tuples`
    /// with equality exactly when every column's domain covers the closure.
    pub closure_inside: u32,
    /// Tuples in the complement, which is `universe - closure_inside`.
    pub facts: u32,
    /// The dictionary size the fallback domain was taken over. An aggregate can
    /// extend the dictionary between layers, so "the whole dictionary" is a
    /// number that moves and the record carries the one it meant.
    pub dictionary: u32,
    /// The layer whose program reads the complement.
    pub layer: u32,
    /// Negative literals of that layer that share this complement, which is one
    /// unless two use sites produced the same signature.
    pub uses: u32,
    /// Domain-separated SHA-256 over the complement kind, relation name,
    /// arity, row count and canonical tuple bytes. Tuple values are little-
    /// endian `u32` in ascending lexicographic tuple order.
    pub digest: [u8; 32],
}

/// One materialized filter relation: the pairs of a comparison literal's two
/// operand domains that satisfy its operator.
///
/// A comparison is projected exactly as a negation is — into a positive atom
/// over a finite relation built at the layer boundary — so it is recorded the
/// same way and rebuilt the same way. The difference is the predicate: a
/// complement keeps the tuples of the product its relation does *not* hold, a
/// filter keeps the tuples of the product the operator accepts, and neither
/// reads anything the other does not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilterRecord {
    /// The comparison literal's relational-IR id.
    pub literal: u32,
    /// The operator, one of the `CMP_*` constants.
    pub operator: u8,
    /// The filter relation's name in the layer program that reads it.
    pub filter: String,
    /// Its index among the relations that layer declares, which is how the
    /// prepared source addresses it.
    pub declared: u32,
    /// The two operand domains, with their provenance, exactly as a complement
    /// records its columns.
    pub column_domains: Vec<ColumnDomain>,
    /// The dictionary size the fallback domain was taken over, recorded because
    /// an aggregate can extend the dictionary between layers.
    pub dictionary: u32,
    /// `|D₀| · |D₁|`, the candidate pairs.
    pub universe: u64,
    /// Pairs the operator accepts, which is the fact count.
    pub facts: u32,
    pub layer: u32,
    /// Comparison literals of that layer that share this filter.
    pub uses: u32,
    /// Domain-separated SHA-256 over the comparison kind, relation name, arity,
    /// row count and canonical pair bytes, little-endian `u32` in ascending
    /// lexicographic order.
    pub digest: [u8; 32],
}

/// One aggregate computed at a layer boundary.
///
/// The aggregate is a function of the certified closure of the relation it
/// aggregates, and of nothing else: the group keys are every argument position
/// but the aggregated one, in order, and the result is the operator applied to
/// the aggregated column's integer payloads over the group. So it rebuilds from
/// the closure the record names exactly as a complement does, and the checker
/// does that rather than trusting the facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AggregateRecord {
    /// The relational-IR id of the relation aggregated.
    pub relation: u32,
    /// Its mangled backend name.
    pub source: String,
    /// The result relation's name in the layer program that reads it.
    pub result: String,
    /// Its index among the relations that layer declares, which is how the
    /// prepared source addresses it.
    pub declared: u32,
    /// The operator, one of the `AGG_*` constants.
    pub operator: u8,
    /// The aggregated argument's position in the aggregated relation.
    pub column: u8,
    /// The group-key positions, every other argument in order.
    pub group_columns: Vec<u8>,
    /// Arity of the result relation: the group keys plus the result.
    pub arity: u8,
    /// Tuples in the certified closure the aggregate was computed over.
    pub closure_tuples: u32,
    /// Groups, which is the result relation's fact count.
    pub facts: u32,
    /// Dictionary entries this aggregate added, which is how many of its results
    /// were not already interned.
    pub interned: u32,
    /// The dictionary size before this aggregate ran. A checker rebuilds against
    /// a dictionary truncated to it, which is what makes `interned` and the
    /// result tuples' value ids reproducible: entries are only ever appended, so
    /// truncating recovers the state exactly.
    pub dictionary_before: u32,
    pub layer: u32,
    /// Aggregate literals of that layer that share this result relation.
    pub uses: u32,
    /// Domain-separated SHA-256 over the aggregate kind, relation name, arity,
    /// row count and canonical result bytes, little-endian `u32` in ascending
    /// lexicographic order.
    pub digest: [u8; 32],
}

/// One layer's accounting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct LayerReport {
    pub layer: u32,
    /// The policy retained by the lowering that produced this layer.
    pub body_policy: BodyPolicy,
    /// The requested index policy; Auto selects representations during preparation.
    pub index_policy: Policy,
    pub relations: u32,
    pub inputs: u32,
    pub rules: u32,
    pub facts: u32,
    pub rounds: u32,
    pub derived: u32,
    pub probes: u64,
    pub candidates: u64,
    pub derivations: u32,
    /// Tuple values the layer hands the core: the sum over its relations of
    /// facts times arity, which is the whole payload of the prepared source.
    ///
    /// This is what the route used to report as `program_bytes`, the length of
    /// the layer program's canonical JSON, and the two are not the same
    /// quantity in different units: the JSON carried the relation name and the
    /// `relation`, `tuple` and `cost` keys once per fact, which the per-column
    /// audit measured at about 96 per cent of it. This counts the tuples and
    /// nothing else.
    pub layer_values: u64,
}

/// The closure of a stratified program, and everything a reader needs to check
/// how it was established.
///
/// ```compile_fail,E0616
/// use ergodis_rel_driver::rel_stratified::Stratified;
/// fn edit(result: &mut Stratified) { result.layers = 0; }
/// ```
///
/// ```compile_fail,E0596
/// use ergodis_rel_driver::rel_stratified::Stratified;
/// fn edit(result: &mut Stratified) { result.closure()[0].clear(); }
/// ```
#[derive(Clone, Debug)]
pub struct Stratified {
    readout: Readout,
    /// How many contract programs were built and certified.
    layers: u32,
    complements: Vec<ComplementRecord>,
    /// Every filter relation a comparison literal was projected into.
    filters: Vec<FilterRecord>,
    /// Every aggregate computed at a layer boundary.
    aggregates: Vec<AggregateRecord>,
    /// The value dictionary as the backend leaves it: the lowering's typed
    /// literals, then one entry per aggregate result that was not already
    /// interned. `readout.values` carries the same list decoded.
    dictionary: u32,
    /// How many entries the lowering supplied, before any aggregate extended it.
    dictionary_base: u32,
    reports: Vec<LayerReport>,
    /// The certified closure of every relational-IR relation, flattened by
    /// arity. An input relation holds the facts it was seeded with.
    closure: Vec<Vec<u32>>,
    /// Filter facts over every layer.
    filter_facts: u64,
    /// Aggregate result tuples over every layer.
    aggregate_facts: u64,
    /// Complement facts over every layer.
    complement_facts: u64,
    /// Tuple payload bytes of every complement, `facts * arity * 4`.
    complement_bytes: u64,
}

/// Raw closure state available only to explicit test builds.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub struct StratifiedParts {
    pub readout: Readout,
    pub layers: u32,
    pub complements: Vec<ComplementRecord>,
    pub filters: Vec<FilterRecord>,
    pub aggregates: Vec<AggregateRecord>,
    pub dictionary: u32,
    pub dictionary_base: u32,
    pub reports: Vec<LayerReport>,
    pub closure: Vec<Vec<u32>>,
    pub filter_facts: u64,
    pub aggregate_facts: u64,
    pub complement_facts: u64,
    pub complement_bytes: u64,
}

impl Stratified {
    #[inline]
    pub fn readout(&self) -> &Readout {
        &self.readout
    }

    #[inline]
    pub fn layers(&self) -> u32 {
        self.layers
    }

    #[inline]
    pub fn complements(&self) -> &[ComplementRecord] {
        &self.complements
    }

    #[inline]
    pub fn filters(&self) -> &[FilterRecord] {
        &self.filters
    }

    #[inline]
    pub fn aggregates(&self) -> &[AggregateRecord] {
        &self.aggregates
    }

    #[inline]
    pub fn dictionary(&self) -> u32 {
        self.dictionary
    }

    #[inline]
    pub fn dictionary_base(&self) -> u32 {
        self.dictionary_base
    }

    #[inline]
    pub fn reports(&self) -> &[LayerReport] {
        &self.reports
    }

    #[inline]
    pub fn closure(&self) -> &[Vec<u32>] {
        &self.closure
    }

    #[inline]
    pub fn filter_facts(&self) -> u64 {
        self.filter_facts
    }

    #[inline]
    pub fn aggregate_facts(&self) -> u64 {
        self.aggregate_facts
    }

    #[inline]
    pub fn complement_facts(&self) -> u64 {
        self.complement_facts
    }

    #[inline]
    pub fn complement_bytes(&self) -> u64 {
        self.complement_bytes
    }

    /// Construct raw closure state for negative tests without validation.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn from_parts_unchecked(parts: StratifiedParts) -> Self {
        Self {
            readout: parts.readout,
            layers: parts.layers,
            complements: parts.complements,
            filters: parts.filters,
            aggregates: parts.aggregates,
            dictionary: parts.dictionary,
            dictionary_base: parts.dictionary_base,
            reports: parts.reports,
            closure: parts.closure,
            filter_facts: parts.filter_facts,
            aggregate_facts: parts.aggregate_facts,
            complement_facts: parts.complement_facts,
            complement_bytes: parts.complement_bytes,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn into_parts(self) -> StratifiedParts {
        StratifiedParts {
            readout: self.readout,
            layers: self.layers,
            complements: self.complements,
            filters: self.filters,
            aggregates: self.aggregates,
            dictionary: self.dictionary,
            dictionary_base: self.dictionary_base,
            reports: self.reports,
            closure: self.closure,
            filter_facts: self.filter_facts,
            aggregate_facts: self.aggregate_facts,
            complement_facts: self.complement_facts,
            complement_bytes: self.complement_bytes,
        }
    }

    /// The certified tuples of one relation, as rows of dictionary ids.
    pub fn rows(&self, relation: u32) -> &[u32] {
        &self.closure[relation as usize]
    }
}

/// JSON transfer envelope emitted only by [`evaluate_with_evidence`]. Its
/// result is a wire DTO so the evidence format does not depend on serde support
/// for core policy enums.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceArtifact {
    pub result: EvidenceResult,
    pub chain: EvidenceChain,
}

/// Serializable copy of the public result carried with a transferable proof.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceResult {
    pub readout: EvidenceReadout,
    pub layers: u32,
    pub complements: Vec<ComplementRecord>,
    pub filters: Vec<FilterRecord>,
    pub aggregates: Vec<AggregateRecord>,
    pub dictionary: u32,
    pub dictionary_base: u32,
    pub reports: Vec<EvidenceLayerReport>,
    pub closure: Vec<Vec<u32>>,
    pub filter_facts: u64,
    pub aggregate_facts: u64,
    pub complement_facts: u64,
    pub complement_bytes: u64,
}

/// Serializable source readout copied from the checked evaluation result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceReadout {
    pub relations: Vec<EvidenceRelationReadout>,
    pub values: Vec<EvidenceValueReadout>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceRelationReadout {
    pub name: String,
    pub source: String,
    pub arity: u8,
    pub auxiliary: bool,
    pub input: bool,
    pub stratum: u16,
    pub columns: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceValueReadout {
    pub id: u32,
    pub kind: u8,
    pub text: String,
}

/// Wire copy of independently checkable per-layer accounting. Evaluator-only
/// diagnostics stay in the ordinary result and are not certified claims.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceLayerReport {
    pub layer: u32,
    pub body_policy: u8,
    pub relations: u32,
    pub inputs: u32,
    pub rules: u32,
    pub facts: u32,
    pub derived: u32,
    pub derivations: u32,
    pub layer_values: u64,
}

/// Versioned evidence for independently re-admitting every prepared layer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceChain {
    pub format_version: u16,
    pub source_bytes: Vec<u8>,
    pub source_digest: [u8; 32],
    pub rir_fingerprint: u64,
    pub body_policy: u8,
    pub limits: EvidenceLimits,
    pub external_seeds: Vec<ExternalSeed>,
    pub layers: Vec<LayerEvidence>,
}

/// Replay capacities copied from the Rel workspace. They affect admission
/// bounds, not the normalized relational program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceLimits {
    pub source_bytes: u32,
    pub tokens: u32,
    pub nodes: u32,
    pub depth: u32,
    pub symbols: u32,
    pub binders: u32,
    pub relations: u32,
    pub rules: u32,
    pub literals: u32,
    pub terms: u32,
    pub values: u32,
    pub disjuncts: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalSeed {
    /// Flattened source spelling used by the caller's `Externals` key.
    pub source_name: String,
    /// Relation name in the layer-zero prepared source.
    pub prepared_relation: String,
    pub arity: u8,
    /// Rows in the effective layer-zero input relation (source facts plus
    /// external facts, after set normalization).
    pub rows: u32,
    /// Equal to that relation's layer-zero `InputRelationDigest`.
    pub digest: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerEvidence {
    pub layer: u32,
    pub prepared_source: Vec<u8>,
    pub prepared_identity: [u8; 32],
    pub relations: Vec<DeclaredRelation>,
    pub input_digests: Vec<InputRelationDigest>,
    pub materializations: Vec<MaterializedRelation>,
    pub trace_certificate: Vec<u8>,
    pub trace_digest: [u8; 32],
    pub ranked_certificate: Vec<u8>,
    pub ranked_digest: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredRelation {
    pub name: String,
    pub source: Option<String>,
    pub rir_relation: Option<u32>,
    pub arity: u8,
    pub input: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputRelationDigest {
    pub relation: String,
    pub arity: u8,
    pub rows: u32,
    pub digest: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterializedKind {
    Complement,
    Comparison,
    Aggregate,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterializedRelation {
    /// Global index of the source literal in the re-lowered RIR.
    pub literal: u32,
    pub kind: MaterializedKind,
    /// Positive relation name inserted into this layer's prepared source.
    pub relation: String,
    pub arity: u8,
}

impl From<&Stratified> for EvidenceResult {
    fn from(result: &Stratified) -> Self {
        Self {
            readout: EvidenceReadout {
                relations: result
                    .readout
                    .relations
                    .iter()
                    .map(|relation| EvidenceRelationReadout {
                        name: relation.name.clone(),
                        source: relation.source.clone(),
                        arity: relation.arity,
                        auxiliary: relation.auxiliary,
                        input: relation.input,
                        stratum: relation.stratum,
                        columns: relation.columns.clone(),
                    })
                    .collect(),
                values: result
                    .readout
                    .values
                    .iter()
                    .map(|value| EvidenceValueReadout {
                        id: value.id,
                        kind: value.kind,
                        text: value.text.clone(),
                    })
                    .collect(),
            },
            layers: result.layers,
            complements: result.complements.clone(),
            filters: result.filters.clone(),
            aggregates: result.aggregates.clone(),
            dictionary: result.dictionary,
            dictionary_base: result.dictionary_base,
            reports: result
                .reports
                .iter()
                .map(EvidenceLayerReport::from)
                .collect(),
            closure: result.closure.clone(),
            filter_facts: result.filter_facts,
            aggregate_facts: result.aggregate_facts,
            complement_facts: result.complement_facts,
            complement_bytes: result.complement_bytes,
        }
    }
}

impl From<&LayerReport> for EvidenceLayerReport {
    fn from(report: &LayerReport) -> Self {
        Self {
            layer: report.layer,
            body_policy: body_policy_code(report.body_policy),
            relations: report.relations,
            inputs: report.inputs,
            rules: report.rules,
            facts: report.facts,
            derived: report.derived,
            derivations: report.derivations,
            layer_values: report.layer_values,
        }
    }
}

impl From<Limits> for EvidenceLimits {
    fn from(limits: Limits) -> Self {
        Self {
            source_bytes: limits.source_bytes,
            tokens: limits.tokens,
            nodes: limits.nodes,
            depth: limits.depth,
            symbols: limits.symbols,
            binders: limits.binders,
            relations: limits.relations,
            rules: limits.rules,
            literals: limits.literals,
            terms: limits.terms,
            values: limits.values,
            disjuncts: limits.disjuncts,
        }
    }
}

impl EvidenceLimits {
    /// Reconstruct the exact parser and lowering capacities recorded with an
    /// evidence artifact.
    pub fn to_limits(self) -> Limits {
        Limits {
            source_bytes: self.source_bytes,
            tokens: self.tokens,
            nodes: self.nodes,
            depth: self.depth,
            symbols: self.symbols,
            binders: self.binders,
            relations: self.relations,
            rules: self.rules,
            literals: self.literals,
            terms: self.terms,
            values: self.values,
            disjuncts: self.disjuncts,
        }
    }
}

/// External facts a caller supplies for a free name, keyed by the relation's
/// flattened source spelling, as dictionary ids.
pub type Externals<'a> = &'a [(String, Vec<Vec<u32>>)];

fn seed_external_inputs<'a>(
    rir: &Rir,
    readout: &Readout,
    external: Externals<'a>,
    closure: &mut [Vec<u32>],
    mut on_relation: impl FnMut(&'a String, usize),
) -> Result<(), Error> {
    for (external_index, (spelling, tuples)) in external.iter().enumerate() {
        if external[..external_index]
            .iter()
            .any(|(previous, _)| previous == spelling)
        {
            return Err(Error::ExternalInput {
                relation: spelling.clone(),
                issue: ExternalInputIssue::DuplicateName,
                tuple: None,
                expected: None,
                actual: None,
                value: None,
            });
        }
        let Some(index) = readout
            .relations
            .iter()
            .position(|record| record.source == *spelling)
        else {
            return Err(Error::ExternalInput {
                relation: spelling.clone(),
                issue: ExternalInputIssue::UnknownRelation,
                tuple: None,
                expected: None,
                actual: None,
                value: None,
            });
        };
        let relation = &readout.relations[index];
        if !relation.input || relation.auxiliary {
            return Err(Error::ExternalInput {
                relation: spelling.clone(),
                issue: ExternalInputIssue::NotInput,
                tuple: None,
                expected: None,
                actual: None,
                value: None,
            });
        }
        let width = usize::from(relation.arity).max(1);
        for (tuple_index, tuple) in tuples.iter().enumerate() {
            if tuple.len() != width {
                return Err(Error::ExternalInput {
                    relation: spelling.clone(),
                    issue: ExternalInputIssue::WrongArity,
                    tuple: Some(tuple_index),
                    expected: Some(relation.arity.max(1)),
                    actual: Some(tuple.len()),
                    value: None,
                });
            }
            if let Some(&value) = tuple.iter().find(|&&value| value >= rir.domain()) {
                return Err(Error::ExternalInput {
                    relation: spelling.clone(),
                    issue: ExternalInputIssue::ValueOutOfDomain,
                    tuple: Some(tuple_index),
                    expected: None,
                    actual: None,
                    value: Some(value),
                });
            }
            closure[index].extend_from_slice(tuple);
        }
        on_relation(spelling, index);
    }
    Ok(())
}

/// Resolve the exact layer-zero input digests contributed by caller-supplied
/// external relations. This mirrors `evaluate_engine`'s admission and set
/// normalization without allocating Demand workspaces, so a provider can bind
/// an offline certificate to a prepared source and seed set before evaluation.
pub fn external_seed_inventory(
    rir: &Rir,
    source: &[u8],
    external: Externals<'_>,
) -> Result<Vec<ExternalSeed>, Error> {
    let readout = rel_lowering::readout_of(rir, source);
    let mut closure: Vec<Vec<u32>> = vec![Vec::new(); rir.relations().len()];
    for fact in rir.facts() {
        let row = &rir.fact_values()[fact.first as usize..fact.last as usize];
        closure[fact.relation as usize].extend_from_slice(row);
    }

    let mut external_relations = Vec::new();
    seed_external_inputs(rir, &readout, external, &mut closure, |spelling, index| {
        external_relations.push((spelling, index));
    })?;

    for (index, relation) in rir.relations().iter().enumerate() {
        dedup_rows(&mut closure[index], usize::from(relation.arity).max(1));
    }

    let mut inventory = Vec::new();
    for (spelling, index) in external_relations {
        let relation = &readout.relations[index];
        let width = usize::from(relation.arity).max(1);
        let rows =
            u32::try_from(closure[index].len() / width).map_err(|_| Error::ExternalInput {
                relation: spelling.clone(),
                issue: ExternalInputIssue::WrongArity,
                tuple: None,
                expected: Some(relation.arity.max(1)),
                actual: None,
                value: None,
            })?;
        inventory.push(ExternalSeed {
            source_name: spelling.clone(),
            prepared_relation: relation.name.clone(),
            arity: relation.arity,
            rows,
            digest: input_digest(&relation.name, relation.arity, rows, &closure[index]),
        });
    }
    Ok(inventory)
}

/// The layer of every relation, from the strata the stratifier assigned.
fn layers_of(rir: &Rir) -> Result<Vec<u32>, LowerFailure> {
    let strata = (rir.strata() as usize).max(1);
    let mut per_stratum = vec![0u32; strata];
    // Strata are a topological order of the condensation, so one ascending
    // sweep suffices: every relation a rule of stratum `s` reads is either in
    // `s` itself, which contributes nothing because a negative edge inside one
    // component is `REL0502`, or in a stratum whose layer is already final.
    for stratum in 0..strata {
        let mut layer = 0u32;
        for rule in rir.rules() {
            let head = rir.literals()[rule.head as usize].relation;
            if usize::from(rir.relations()[head as usize].stratum) != stratum {
                continue;
            }
            for literal in rule.first..rule.last {
                let record = rir.literals()[literal as usize];
                if record.sign == SIGN_COST_DEFINITION {
                    return Err(LowerFailure::at(
                        ergodis_rel_frontend::ErrorCode::CostExpression,
                        record.start,
                        record.end,
                        ergodis_rel_frontend::NONE,
                    ));
                }
                if record.relation == NONE {
                    continue;
                }
                let other = usize::from(rir.relations()[record.relation as usize].stratum);
                if record.sign == SIGN_AGGREGATE && record.op == AGG_MIN && other == stratum {
                    match crate::rel_weighted::recognize(rir)? {
                        Some(pair) if pair.aggregate_literal == literal => {
                            return Err(LowerFailure::at(
                                ergodis_rel_frontend::ErrorCode::CostExpression,
                                record.start,
                                record.end,
                                ergodis_rel_frontend::NONE,
                            ));
                        }
                        Some(_) | None => {
                            return Err(LowerFailure::at(
                                ergodis_rel_frontend::ErrorCode::NotStratifiable,
                                record.start,
                                record.end,
                                ergodis_rel_frontend::NONE,
                            ));
                        }
                    }
                }
                if other == stratum {
                    continue;
                }
                // Every non-monotone body literal is a layer boundary, not
                // only a negation: an aggregate reads the *completed* closure
                // of the relation it aggregates, so that relation's layer must
                // finish first, exactly as a negated relation's must.
                let bump = u32::from(record.sign != SIGN_POSITIVE);
                layer = layer.max(per_stratum[other] + bump);
            }
        }
        per_stratum[stratum] = layer;
    }
    Ok(rir
        .relations()
        .iter()
        .map(|record| per_stratum[usize::from(record.stratum)])
        .collect())
}

/// A name for the `sequence`-th relation of one kind that this layer
/// synthesizes, that no relation of `taken` already uses.
///
/// The three kinds are `nc` for a complement, `ag` for an aggregate's result and
/// `cf` for a comparison's filter. The sequence rather than the relation each is
/// derived from: a complement is per use-site signature, an aggregate is per
/// (relation, operator, column) and a filter per (operator, domains), so none of
/// them can be named for one source relation. The name is also repeated once per
/// materialized fact in the layer program's canonical serialization — the bound
/// that decides how far this route reaches — so a short one is worth having.
///
/// The `while` is not decoration. Relation mangling keeps ASCII alphanumerics
/// and underscores and prefixes `r` only when the first kept byte is not
/// alphabetic, so a source that writes `def ag0 = …` produces a relation named
/// exactly `ag0`. Without the guard the layer would declare two relations of one
/// name and the core would refuse the program with an error that carries no
/// `REL05xx` code and no span — an admitted, in-fragment program refused by a
/// diagnostic the frontend cannot explain.
fn synthetic_name(prefix: &str, sequence: usize, taken: &[String]) -> String {
    let mut name = format!("{prefix}{sequence}");
    while taken.contains(&name) {
        name.push('_');
    }
    name
}

/// One literal's terms as resolved slots, with its variables renumbered into
/// the canonical order the core's admission derives from a wire program: each
/// variable takes the next free index at its first occurrence in body order,
/// and a head variable no body literal mentioned is a range-restriction
/// violation the lowering's own pass should already have refused.
fn slots_of(
    rir: &Rir,
    literal: u32,
    variable_of: &mut Vec<u16>,
    bind: bool,
    origin: u32,
) -> Result<Vec<Slot>, Error> {
    let record = rir.literals()[literal as usize];
    let terms = rir.literal_terms(literal);
    let mut slots = Vec::with_capacity(terms.len());
    for term in terms {
        if term.kind == TERM_CONSTANT {
            slots.push(Slot::Constant(term.value));
            continue;
        }
        let at = match variable_of.iter().position(|v| *v == term.var) {
            Some(at) => at,
            None if bind => {
                variable_of.push(term.var);
                variable_of.len() - 1
            }
            None => {
                return Err(rel_lowering::outside(record.start, record.end, origin).into());
            }
        };
        slots.push(Slot::Variable(at as u8));
    }
    Ok(slots)
}

/// Where one declared relation of a layer gets its tuples. The prepared source
/// takes flat slices, and the driver already owns every tuple it needs, so a
/// layer names its tuples rather than copying them: a certified closure it holds
/// from an earlier layer, or a vector one of the layer's own constructions
/// produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TupleSource {
    /// The certified closure of this relational-IR relation.
    Closure(u32),
    /// The `k`th vector this layer built.
    Built(u32),
    /// A relation the layer derives, which starts with no tuples.
    Empty,
}

/// What the per-column domain construction needs to know about the layer it is
/// building for.
struct LayerContext<'a> {
    /// The certified closure of every relation, as far as it is established.
    closure: &'a [Vec<u32>],
    layer_of: &'a [u32],
    /// Whether some rule derives the relation; one that none does holds the
    /// facts it was seeded with and is established from the start.
    derived_somewhere: &'a [bool],
    layer: u32,
    dictionary: u32,
}

impl LayerContext<'_> {
    /// Whether this relation's closure is final, and so may be read to narrow a
    /// column's domain. A relation derived in this very layer is not: reading a
    /// partial closure would shrink a domain below the values its variable can
    /// take and lose derivations.
    fn established(&self, relation: u32) -> bool {
        !self.derived_somewhere[relation as usize] || self.layer_of[relation as usize] < self.layer
    }
}

/// The dictionary's dense id range for one relational-IR column type. The
/// column-type and typed-literal-kind discriminants are written out rather than
/// relied on to coincide, so that adding either does not silently mismap.
fn type_range_of(rir: &Rir, column_type: u8) -> Span {
    let kind = match column_type {
        TYPE_INT => VALUE_INT,
        TYPE_TEXT => VALUE_TEXT,
        TYPE_ENTITY => VALUE_ENTITY,
        TYPE_BOOL => VALUE_BOOL,
        // Unknown, mixed, or a type this backend does not map: the whole
        // dictionary, which is what the column's values are bounded by anyway.
        _ => {
            return Span {
                start: 0,
                end: rir.values().len() as u32,
            };
        }
    };
    rir.type_range(kind)
}

/// The union, over these binding sites, of the values the named column holds in
/// the named relation's closure, ascending and duplicate-free.
///
/// The inner loop is one strided walk of a closure's rows setting one bit each:
/// no allocation per row, no call, and the bitset is the caller's, reused across
/// every column of every complement of the whole evaluation.
fn union_of_sites(
    rir: &Rir,
    closure: &[Vec<u32>],
    sites: &[BindSite],
    dictionary: u32,
    bits: &mut Vec<u64>,
) -> Vec<u32> {
    let words = (dictionary as usize).div_ceil(64);
    bits.clear();
    bits.resize(words, 0);
    for site in sites {
        let width = usize::from(rir.relations()[site.relation as usize].arity).max(1);
        let rows = &closure[site.relation as usize];
        let mut index = usize::from(site.column);
        while index < rows.len() {
            let value = rows[index] as usize;
            bits[value >> 6] |= 1u64 << (value & 63);
            index += width;
        }
    }
    let mut out = Vec::new();
    for (word, &block) in bits.iter().enumerate() {
        let mut rest = block;
        while rest != 0 {
            let bit = rest.trailing_zeros() as usize;
            out.push((word * 64 + bit) as u32);
            rest &= rest - 1;
        }
    }
    out
}

/// The per-column domains of one negative literal, and their provenance.
///
/// Argument `i` is a constant: the singleton of its dictionary id. Argument `i`
/// is a variable: the union over the positive body literals of the literal's own
/// rule that bind it — which range restriction guarantees is not empty — of the
/// values that binding column holds in the relation's certified closure, unless
/// some binding relation's closure is not yet established, in which case the
/// whole dictionary.
fn column_domains(
    rir: &Rir,
    readout: &Readout,
    context: &LayerContext<'_>,
    rule: u32,
    literal: u32,
    bits: &mut Vec<u64>,
) -> (Vec<Vec<u32>>, Vec<ColumnDomain>) {
    let record = rir.literals()[literal as usize];
    // A comparison literal names no relation, so it has no declared column
    // types; its operands' kinds are whatever their domains hold, which the
    // operator itself checks.
    let types: &[u8] = if record.relation == NONE {
        &[]
    } else {
        rir.column_types(record.relation)
    };
    let mut domains = Vec::with_capacity(usize::from(record.arity));
    let mut described = Vec::with_capacity(usize::from(record.arity));
    for (position, term) in rir.literal_terms(literal).iter().enumerate() {
        let column_type = types.get(position).copied().unwrap_or(TYPE_UNKNOWN);
        let range = type_range_of(rir, column_type);
        let (source, values) = if term.kind == TERM_CONSTANT {
            (DomainSource::Constant(term.value), vec![term.value])
        } else {
            let sites = rir.binding_sites(rule, term.var);
            let named: Vec<(String, u8)> = sites
                .iter()
                .map(|site| {
                    (
                        readout.relations[site.relation as usize].name.clone(),
                        site.column,
                    )
                })
                .collect();
            if sites.is_empty() || sites.iter().any(|site| !context.established(site.relation)) {
                (
                    DomainSource::Dictionary(named),
                    (0..context.dictionary).collect(),
                )
            } else {
                let values = union_of_sites(rir, context.closure, sites, context.dictionary, bits);
                (DomainSource::Bound(named), values)
            }
        };
        described.push(ColumnDomain {
            column: position as u8,
            column_type,
            type_start: range.start,
            type_end: range.end,
            source,
            values: values.clone(),
        });
        domains.push(values);
    }
    (domains, described)
}

/// The backend's view of the value dictionary: the lowering's typed literals,
/// which never move, followed by one entry per aggregate result that was not
/// already interned.
///
/// The lowering closes its dictionary before it knows what any aggregate
/// computes, so the backend owns the extension. Every entry it adds is an
/// integer, because that is what the four aggregate operators produce, and it
/// is appended so no existing id moves — which is what keeps every earlier
/// layer's facts, every complement record and every parity fingerprint valid.
#[derive(Clone)]
struct Dictionary {
    /// `(kind, integer payload)` per id, parallel to `readout.values`.
    entries: Vec<(u8, i64)>,
    /// Integer payload to id, for the values that are integers.
    integers: BTreeMap<i64, u32>,
    /// How many entries the lowering supplied, before any extension.
    base: u32,
}

impl Dictionary {
    fn new(rir: &Rir) -> Self {
        let mut integers = BTreeMap::new();
        let entries: Vec<(u8, i64)> = rir
            .values()
            .iter()
            .enumerate()
            .map(|(id, value)| {
                if value.kind == VALUE_INT {
                    integers.entry(value.int).or_insert(id as u32);
                }
                (value.kind, value.int)
            })
            .collect();
        let base = entries.len() as u32;
        Self {
            entries,
            integers,
            base,
        }
    }

    /// The same dictionary read back from a decoded readout, which is what an
    /// independent checker has: an integer's payload is its decimal text and
    /// every other kind carries no payload the comparison operators read.
    fn from_readout(readout: &Readout) -> Self {
        let mut integers = BTreeMap::new();
        let entries: Vec<(u8, i64)> = readout
            .values
            .iter()
            .enumerate()
            .map(|(id, value)| {
                if value.kind == VALUE_INT {
                    let payload = value.text.parse::<i64>().unwrap_or(0);
                    integers.entry(payload).or_insert(id as u32);
                    (VALUE_INT, payload)
                } else {
                    (value.kind, 0)
                }
            })
            .collect();
        let base = entries.len() as u32;
        Self {
            entries,
            integers,
            base,
        }
    }

    /// This dictionary as it stood at `size` entries. Entries are only ever
    /// appended, so truncation recovers an earlier state exactly.
    fn truncated(&self, size: u32) -> Self {
        let mut entries = self.entries.clone();
        entries.truncate(size as usize);
        let mut integers = BTreeMap::new();
        for (id, (kind, payload)) in entries.iter().enumerate() {
            if *kind == VALUE_INT {
                integers.entry(*payload).or_insert(id as u32);
            }
        }
        Self {
            entries,
            integers,
            base: self.base.min(size),
        }
    }

    fn len(&self) -> u32 {
        self.entries.len() as u32
    }

    /// The id of one integer, interning it if the dictionary does not hold it.
    /// Returns the id and whether it was added.
    fn intern_int(
        &mut self,
        value: i64,
        domain_limit: u32,
        readout: &mut Readout,
    ) -> Option<(u32, bool)> {
        if let Some(&id) = self.integers.get(&value) {
            return Some((id, false));
        }
        // Refuse before pushing: the next dense ID would exceed the current
        // program's arity-derived cardinality ceiling or wrap the u32 field.
        if self.entries.len() >= domain_limit as usize {
            return None;
        }
        let id = self.entries.len() as u32;
        self.entries.push((VALUE_INT, value));
        self.integers.insert(value, id);
        readout.values.push(ValueReadout {
            id,
            kind: VALUE_INT,
            text: value.to_string(),
        });
        Some((id, true))
    }

    fn kind(&self, id: u32) -> u8 {
        self.entries.get(id as usize).map_or(0, |entry| entry.0)
    }

    fn int(&self, id: u32) -> i64 {
        self.entries.get(id as usize).map_or(0, |entry| entry.1)
    }
}

/// Whether two dictionary values satisfy one comparison operator.
///
/// Equality and inequality are decided on the dictionary id, which is exact
/// because interning is by value: two ids are equal exactly when the typed
/// literals they stand for are. The four ordering operators are decided on the
/// integer payload and are **false** when either operand is not an integer.
///
/// That is a total definition rather than a refusal, and it is a deliberate
/// reading the report records. The alternative — refusing a program in which an
/// ordering comparison could meet a non-integer — needs each side of the
/// differential to compute the same operand-domain analysis, which is exactly
/// the kind of mirrored machinery milestone (b) deleted from the oracle because
/// it made the two sides unable to disagree about the class of defect it was
/// there to find. What is refused instead, on both sides and at build time, is
/// the shape a reader can see: an ordering comparison against a constant that is
/// not an integer.
fn satisfies(dictionary: &Dictionary, operator: u8, left: u32, right: u32) -> bool {
    match operator {
        CMP_EQ => left == right,
        CMP_NE => left != right,
        _ => {
            if dictionary.kind(left) != VALUE_INT || dictionary.kind(right) != VALUE_INT {
                return false;
            }
            let (a, b) = (dictionary.int(left), dictionary.int(right));
            match operator {
                CMP_LT => a < b,
                CMP_LE => a <= b,
                CMP_GT => a > b,
                _ => a >= b,
            }
        }
    }
}

/// What an aggregate could not compute, so the caller can refuse with the right
/// code and the literal's span.
enum AggregateRefusal {
    /// An ordering or additive operator met a value that is not an integer.
    NotAnInteger,
    /// A `sum` left the range of the dictionary's integer payload.
    OutOfRange,
    /// Adding the aggregate result would exceed the current program's ceiling.
    Domain { found: u32, limit: u32 },
}

/// Computes one aggregate over a certified closure.
///
/// The group keys are every argument position but the aggregated one, in order,
/// and each group's result is the operator applied to the aggregated column over
/// the group. `count` is the number of tuples in the group, which is a count of
/// *distinct* tuples because a certified closure is a set; `min`, `max` and
/// `sum` are over the integer payloads of the aggregated column's values.
///
/// A group exists exactly when the closure holds a tuple for it, so there is no
/// empty group to give a value to: a key combination the relation does not
/// produce simply has no result tuple, and the rule derives nothing for it. The
/// report's "Semantics adopted" records that reading and why the alternative —
/// `count` of nothing being nought — is not available to a route whose result
/// relation is built from the closure alone.
///
/// The accumulator is an `i128` so a `sum` cannot wrap; a result outside the
/// `i64` the dictionary stores is a refusal rather than a wrong answer.
fn aggregate_over(
    closure: &[u32],
    arity: u8,
    column: usize,
    operator: u8,
    dictionary: &mut Dictionary,
    domain_limit: u32,
    readout: &mut Readout,
) -> Result<(Vec<u32>, u32), AggregateRefusal> {
    if matches!(operator, ARITH_ADD | ARITH_SUBTRACT | ARITH_MULTIPLY) {
        return arithmetic_over(
            closure,
            arity,
            column,
            operator,
            dictionary,
            domain_limit,
            readout,
        );
    }
    let width = usize::from(arity).max(1);
    let mut groups: BTreeMap<Vec<u32>, i128> = BTreeMap::new();
    for tuple in closure.chunks(width) {
        let value = tuple[column.min(tuple.len() - 1)];
        if operator != AGG_COUNT && dictionary.kind(value) != VALUE_INT {
            return Err(AggregateRefusal::NotAnInteger);
        }
        let payload = i128::from(dictionary.int(value));
        let mut key: Vec<u32> = Vec::with_capacity(width - 1);
        for (position, &entry) in tuple.iter().enumerate() {
            if position != column {
                key.push(entry);
            }
        }
        groups
            .entry(key)
            .and_modify(|accumulator| {
                *accumulator = match operator {
                    AGG_COUNT => *accumulator + 1,
                    AGG_MIN => (*accumulator).min(payload),
                    AGG_MAX => (*accumulator).max(payload),
                    _ => *accumulator + payload,
                };
            })
            .or_insert(if operator == AGG_COUNT { 1 } else { payload });
    }
    let mut out: Vec<u32> = Vec::new();
    let mut interned = 0u32;
    for (key, accumulator) in &groups {
        let Ok(result) = i64::try_from(*accumulator) else {
            return Err(AggregateRefusal::OutOfRange);
        };
        let Some((id, added)) = dictionary.intern_int(result, domain_limit, readout) else {
            return Err(AggregateRefusal::Domain {
                // LowerFailure::found is u32, so 2^32 cannot be reported
                // exactly. Saturate instead of wrapping the exceeded count.
                found: domain_limit.saturating_add(1),
                limit: domain_limit,
            });
        };
        interned += u32::from(added);
        out.extend_from_slice(key);
        out.push(id);
    }
    Ok((out, interned))
}

fn arithmetic_over(
    closure: &[u32],
    arity: u8,
    column: usize,
    operator: u8,
    dictionary: &mut Dictionary,
    domain_limit: u32,
    readout: &mut Readout,
) -> Result<(Vec<u32>, u32), AggregateRefusal> {
    if arity != 3 || column != 2 || !closure.len().is_multiple_of(3) {
        return Err(AggregateRefusal::NotAnInteger);
    }
    let mut pairs = Vec::with_capacity(closure.len() / 3);
    for row in closure.chunks_exact(3) {
        if row.iter().any(|&id| dictionary.kind(id) != VALUE_INT) || dictionary.int(row[2]) != 0 {
            return Err(AggregateRefusal::NotAnInteger);
        }
        pairs.push([dictionary.int(row[0]), dictionary.int(row[1])]);
    }
    let mut results = vec![0; pairs.len()];
    use ergodis_rel_frontend::lower::integer_arithmetic::map_pairs;
    let mapped = match operator {
        ARITH_ADD => map_pairs::<ARITH_ADD>(&pairs, &mut results),
        ARITH_SUBTRACT => map_pairs::<ARITH_SUBTRACT>(&pairs, &mut results),
        ARITH_MULTIPLY => map_pairs::<ARITH_MULTIPLY>(&pairs, &mut results),
        _ => unreachable!(),
    };
    mapped.map_err(|_| AggregateRefusal::OutOfRange)?;
    let mut output = Vec::with_capacity(closure.len());
    let mut interned = 0;
    for (row, result) in closure.chunks_exact(3).zip(results) {
        let (id, added) = dictionary.intern_int(result, domain_limit, readout).ok_or(
            AggregateRefusal::Domain {
                found: domain_limit.saturating_add(1),
                limit: domain_limit,
            },
        )?;
        interned += u32::from(added);
        output.extend_from_slice(&row[..2]);
        output.push(id);
    }
    Ok((output, interned))
}

/// Every pair of `D₀ × D₁` the operator accepts, in ascending lexicographic
/// order, flattened.
fn filter_over(dictionary: &Dictionary, operator: u8, domains: &[Vec<u32>]) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    let (left, right) = (&domains[0], &domains[1]);
    for &a in left {
        for &b in right {
            if satisfies(dictionary, operator, a, b) {
                out.push(a);
                out.push(b);
            }
        }
    }
    out
}

/// The product `∏ᵢ |Dᵢ|` of one use site's column domains.
fn product_of(domains: &[Vec<u32>]) -> u64 {
    domains
        .iter()
        .fold(1u64, |acc, values| acc.saturating_mul(values.len() as u64))
}

/// Every tuple of `∏ᵢ Dᵢ` the closure does not hold, in ascending lexicographic
/// order over the columns' own ascending value order, flattened; and how many
/// distinct closure tuples lay inside the product.
///
/// Each `Dᵢ` is ascending and duplicate-free, so enumerating the mixed-radix
/// keys in increasing order with column zero most significant emits the tuples
/// in ascending lexicographic order of their values, which is the order
/// milestone (b) fixed for the digest.
fn complement_over(domains: &[Vec<u32>], closure: &[u32]) -> (Vec<u32>, u32) {
    let width = domains.len().max(1);
    let universe = product_of(domains);
    let mut out: Vec<u32> = Vec::new();
    if universe == 0 {
        // Some column's domain is empty, so no derivation reaches this literal
        // and the complement is empty rather than the whole product.
        return (out, 0);
    }
    let universe = universe as usize;
    let mut strides = vec![1usize; width];
    for index in (0..width.saturating_sub(1)).rev() {
        strides[index] = strides[index + 1] * domains[index + 1].len();
    }
    let mut present = vec![false; universe];
    let mut inside = 0u32;
    'tuple: for tuple in closure.chunks(width) {
        let mut key = 0usize;
        for (index, &value) in tuple.iter().enumerate() {
            let Ok(position) = domains[index].binary_search(&value) else {
                // A tuple the relation holds at a value this use site cannot
                // ask about. It is neither in the complement nor counted
                // against it.
                continue 'tuple;
            };
            key += position * strides[index];
        }
        if !present[key] {
            inside += 1;
        }
        present[key] = true;
    }
    #[allow(
        clippy::needless_range_loop,
        reason = "The declared universe bounds the mixed-radix key used to decode each tuple."
    )]
    for key in 0..universe {
        if present[key] {
            continue;
        }
        let mut remainder = key;
        for index in 0..width {
            out.push(domains[index][remainder / strides[index]]);
            remainder %= strides[index];
        }
    }
    (out, inside)
}

/// Check the mutable public result before replay allocates from recorded sizes
/// or indexes a closure. The certificates and original source are not carried
/// here, so these checks establish record shape, not source authority.
fn replay_shape(result: &Stratified) -> Option<RecordField> {
    let readout = &result.readout;
    if readout.relations.len() != result.closure.len() {
        return Some(RecordField::RelationCount);
    }
    if readout.values.len() != result.dictionary as usize {
        return Some(RecordField::DictionaryShape);
    }
    if result.dictionary_base > result.dictionary {
        return Some(RecordField::DictionaryBase);
    }
    if result.layers == 0 {
        return Some(RecordField::Layers);
    }
    if result.reports.len() != result.layers as usize {
        return Some(RecordField::Reports);
    }
    let Some(domain_limit) = replay_domain_limit(result) else {
        return Some(RecordField::Domain);
    };
    if readout.values.len() > domain_limit as usize {
        return Some(RecordField::Domain);
    }
    let mut value_keys = Vec::with_capacity(readout.values.len());
    for (id, value) in readout.values.iter().enumerate() {
        if value.id as usize != id {
            return Some(RecordField::ValueIds);
        }
        match value.kind {
            VALUE_INT => {
                let digits = value.text.strip_prefix('-').unwrap_or(&value.text);
                // parse checks the digits and i64 range; this prefix rule is
                // exactly decimal to_string's no-plus/no-leading-zero spelling.
                if value.text.parse::<i64>().is_err()
                    || (value.text != "0"
                        && !matches!(digits.as_bytes().first().copied(), Some(b'1'..=b'9')))
                {
                    return Some(RecordField::Values);
                }
            }
            VALUE_BOOL if value.text == "true" || value.text == "false" => {}
            VALUE_TEXT | VALUE_ENTITY => {}
            _ => return Some(RecordField::Values),
        }
        value_keys.push((value.kind, value.text.as_str()));
    }
    // Interning gives one id per typed value; equality filters compare ids.
    value_keys.sort_unstable();
    if value_keys.windows(2).any(|pair| pair[0] == pair[1]) {
        return Some(RecordField::Values);
    }
    let mut relation_names = Vec::with_capacity(readout.relations.len());
    for (id, relation) in readout.relations.iter().enumerate() {
        if relation.columns.len() != relation.arity as usize
            || relation.arity > MAX_ARITY
            || relation.name.is_empty()
            || relation.columns.iter().any(|kind| {
                !matches!(
                    *kind,
                    TYPE_UNKNOWN | TYPE_INT | TYPE_TEXT | TYPE_ENTITY | TYPE_BOOL | TYPE_MIXED
                )
            })
        {
            return Some(RecordField::RelationShape);
        }
        relation_names.push(relation.name.as_str());
        let width = usize::from(relation.arity).max(1);
        let rows = &result.closure[id];
        if !rows.len().is_multiple_of(width)
            || rows.chunks_exact(width).any(|tuple| {
                relation.arity != 0 && tuple.iter().any(|&value| value >= result.dictionary)
            })
            || rows
                .chunks_exact(width)
                .zip(rows.chunks_exact(width).skip(1))
                .any(|(a, b)| a >= b)
        {
            return Some(RecordField::Closure);
        }
    }
    relation_names.sort_unstable();
    if relation_names.windows(2).any(|pair| pair[0] == pair[1]) {
        return Some(RecordField::RelationNames);
    }
    let reports_ok = result
        .reports
        .iter()
        .enumerate()
        .all(|(index, report)| report.layer as usize == index);
    if !reports_ok {
        return Some(RecordField::Reports);
    }
    None
}

fn replay_domain_shape(
    result: &Stratified,
    column: &ColumnDomain,
    position: usize,
    dictionary: u32,
) -> bool {
    if usize::from(column.column) != position
        || column.type_start > column.type_end
        || column.type_end > result.dictionary_base
        || column.values.len() > dictionary as usize
        || column.values.iter().any(|&value| value >= dictionary)
        || column.values.windows(2).any(|pair| pair[0] >= pair[1])
        || !matches!(
            column.column_type,
            TYPE_UNKNOWN | TYPE_INT | TYPE_TEXT | TYPE_ENTITY | TYPE_BOOL | TYPE_MIXED
        )
    {
        return false;
    }
    let sites = match &column.source {
        DomainSource::Constant(value) => return *value < dictionary && column.values == [*value],
        DomainSource::Bound(sites) if sites.is_empty() => return false,
        DomainSource::Bound(sites) | DomainSource::Dictionary(sites) => sites,
    };
    sites.iter().all(|(name, source_column)| {
        result.readout.relations.iter().any(|relation| {
            relation.name == *name && usize::from(*source_column) < usize::from(relation.arity)
        })
    })
}

/// Rebuilds every recorded complement from the closure this result carries and
/// compares the digest. This record replay checks a step the core's checkers
/// cannot see, using the same construction machinery as the producer.
///
/// Two things are checked per record, and the second is what per-column domains
/// added. First, every column's domain is recomputed from its recorded
/// provenance — the singleton of a constant, the union of the named binding
/// columns' values in the named relations' closures, or the whole dictionary —
/// and must equal the recorded values. That is exactly reproducible because a
/// binding site is only ever a relation whose closure was final when the
/// complement was built and is therefore final now. Second, `∏ᵢ Dᵢ` minus the
/// negated relation's closure is rebuilt from those domains and its count and
/// SHA-256 must match. Filters and aggregates are rebuilt as well, with their
/// counts, digests and dictionary extensions checked. This is consistency replay
/// of the supplied result: the original Rel source and layer certificates are absent, so `Ok(())` does not
/// authenticate the closure, the temporal provenance, or record completeness.
/// Malformed shared shape uses the `Shape` record kind; indexed mismatches
/// name their family, index and first field that failed.
pub fn verify_records(result: &Stratified) -> Result<(), Error> {
    if let Some(field) = replay_shape(result) {
        return Err(record_mismatch(RecordKind::Shape, 0, field));
    }
    let Some(domain_limit) = replay_domain_limit(result) else {
        return Err(record_mismatch(RecordKind::Shape, 0, RecordField::Domain));
    };
    // The dictionary as the backend left it, rebuilt from the decoded readout so
    // the checker reads the same payloads the filter predicate was evaluated on.
    let dictionary = Dictionary::from_readout(&result.readout);
    let index_of_name = |name: &str| {
        result
            .readout
            .relations
            .iter()
            .position(|record| record.name == name)
    };
    for (index, record) in result.complements.iter().enumerate() {
        let mismatch = |field| Err(record_mismatch(RecordKind::Complement, index, field));
        let Some(relation) = result.readout.relations.get(record.relation as usize) else {
            return mismatch(RecordField::Relation);
        };
        if record.column_domains.len() != usize::from(record.arity) {
            return mismatch(RecordField::ColumnDomains);
        }
        if record.arity == 0 || relation.arity != record.arity {
            return mismatch(RecordField::Arity);
        }
        if relation.name != record.source {
            return mismatch(RecordField::Source);
        }
        if record.dictionary < result.dictionary_base || record.dictionary > result.dictionary {
            return mismatch(RecordField::Dictionary);
        }
        if record.layer >= result.layers {
            return mismatch(RecordField::Layer);
        }
        if record.uses == 0 {
            return mismatch(RecordField::Uses);
        }
        let mut domains: Vec<Vec<u32>> = Vec::with_capacity(record.column_domains.len());
        for (position, column) in record.column_domains.iter().enumerate() {
            if !replay_domain_shape(result, column, position, record.dictionary) {
                return mismatch(RecordField::DomainShape);
            }
            if column.column_type != relation.columns[position] {
                return mismatch(RecordField::ColumnType);
            }
            // The dictionary the record names, not the one the backend ended
            // with: an aggregate of a later layer may have extended it since,
            // and a fallback domain means the dictionary as it stood.
            let Some(rebuilt) = rebuild_domain(result, column, position, record.dictionary) else {
                return mismatch(RecordField::DomainValues);
            };
            if rebuilt != column.values {
                return mismatch(RecordField::DomainValues);
            }
            domains.push(rebuilt);
        }
        if product_of(&domains) != record.universe {
            return mismatch(RecordField::Universe);
        }
        // The backend checks this bound before it builds; the checker is `pub`
        // and can be handed a record the backend never produced, so it checks it
        // again before reserving a membership vector of the recorded size.
        if record.universe > MAX_COMPLEMENT {
            return mismatch(RecordField::Limit);
        }
        let closure = &result.closure[record.relation as usize];
        if closure.iter().any(|&value| value >= record.dictionary) {
            return mismatch(RecordField::Closure);
        }
        let width = usize::from(record.arity);
        let (rebuilt, inside) = complement_over(&domains, closure);
        if rebuilt.len() / width != record.facts as usize {
            return mismatch(RecordField::FactCount);
        }
        if closure.len() / width != record.closure_tuples as usize {
            return mismatch(RecordField::ClosureCount);
        }
        if inside != record.closure_inside {
            return mismatch(RecordField::ClosureInside);
        }
        if u64::from(record.facts) + u64::from(record.closure_inside) != record.universe {
            return mismatch(RecordField::Universe);
        }
        if record_digest(b"complement", &record.complement, record.arity, &rebuilt) != record.digest
        {
            return mismatch(RecordField::Digest);
        }
    }

    // Filters rebuild from their recorded domains and their operator; the
    // dictionary they name is the one the layer had, which an aggregate may
    // since have extended.
    for (index, record) in result.filters.iter().enumerate() {
        let mismatch = |field| Err(record_mismatch(RecordKind::Filter, index, field));
        if record.column_domains.len() != 2 {
            return mismatch(RecordField::ColumnDomains);
        }
        if !matches!(
            record.operator,
            CMP_EQ | CMP_NE | CMP_LT | CMP_LE | CMP_GT | CMP_GE
        ) {
            return mismatch(RecordField::Operator);
        }
        if record.dictionary < result.dictionary_base || record.dictionary > result.dictionary {
            return mismatch(RecordField::Dictionary);
        }
        if record.layer >= result.layers {
            return mismatch(RecordField::Layer);
        }
        if record.uses == 0 {
            return mismatch(RecordField::Uses);
        }
        let mut domains: Vec<Vec<u32>> = Vec::with_capacity(2);
        for (position, column) in record.column_domains.iter().enumerate() {
            if !replay_domain_shape(result, column, position, record.dictionary) {
                return mismatch(RecordField::DomainShape);
            }
            if column.column_type != TYPE_UNKNOWN {
                return mismatch(RecordField::ColumnType);
            }
            let Some(rebuilt) = rebuild_domain(result, column, position, record.dictionary) else {
                return mismatch(RecordField::DomainValues);
            };
            if rebuilt != column.values {
                return mismatch(RecordField::DomainValues);
            }
            domains.push(rebuilt);
        }
        if product_of(&domains) != record.universe {
            return mismatch(RecordField::Universe);
        }
        if record.universe > MAX_FILTER {
            return mismatch(RecordField::Limit);
        }
        let rebuilt = filter_over(&dictionary, record.operator, &domains);
        if rebuilt.len() / 2 != record.facts as usize {
            return mismatch(RecordField::FactCount);
        }
        if record_digest(b"comparison", &record.filter, 2, &rebuilt) != record.digest {
            return mismatch(RecordField::Digest);
        }
    }

    // Aggregates rebuild from the certified closure of the relation they name,
    // which is the whole of what they are a function of. Rebuilding interns into
    // a scratch dictionary rather than the result's, so the check cannot grow
    // what it is checking.
    let mut dictionary_at = result.dictionary_base;
    for (index, record) in result.aggregates.iter().enumerate() {
        let mismatch = |field| Err(record_mismatch(RecordKind::Aggregate, index, field));
        let Some(relation) = index_of_name(&record.source) else {
            return mismatch(RecordField::Source);
        };
        if relation != record.relation as usize {
            return mismatch(RecordField::Relation);
        }
        if record.arity != result.readout.relations[relation].arity || record.arity == 0 {
            return mismatch(RecordField::Arity);
        }
        if usize::from(record.column) >= usize::from(record.arity) {
            return mismatch(RecordField::Column);
        }
        if !matches!(
            record.operator,
            AGG_COUNT | AGG_MIN | AGG_MAX | AGG_SUM | ARITH_ADD | ARITH_SUBTRACT | ARITH_MULTIPLY
        ) {
            return mismatch(RecordField::Operator);
        }
        if record.layer >= result.layers {
            return mismatch(RecordField::Layer);
        }
        if record.uses == 0 {
            return mismatch(RecordField::Uses);
        }
        if record.dictionary_before != dictionary_at {
            return mismatch(RecordField::DictionaryBefore);
        }
        if record.interned > result.dictionary - dictionary_at {
            return mismatch(RecordField::Interned);
        }
        let expected: Vec<u8> = (0..record.arity)
            .filter(|position| *position != record.column)
            .collect();
        if expected != record.group_columns {
            return mismatch(RecordField::GroupColumns);
        }
        let closure = &result.closure[relation];
        let width = usize::from(record.arity).max(1);
        if closure.len() / width > MAX_LAYER_TUPLES as usize {
            return mismatch(RecordField::Limit);
        }
        if closure.iter().any(|&value| value >= dictionary_at) {
            return mismatch(RecordField::Closure);
        }
        let mut scratch = dictionary.truncated(record.dictionary_before);
        let mut sink = result.readout.clone();
        sink.values.truncate(record.dictionary_before as usize);
        let (rebuilt, interned) = match aggregate_over(
            closure,
            record.arity,
            usize::from(record.column),
            record.operator,
            &mut scratch,
            domain_limit,
            &mut sink,
        ) {
            Ok(result) => result,
            Err(AggregateRefusal::NotAnInteger) => return mismatch(RecordField::AggregateValue),
            Err(AggregateRefusal::OutOfRange) => return mismatch(RecordField::AggregateValue),
            Err(AggregateRefusal::Domain { .. }) => return mismatch(RecordField::Limit),
        };
        if rebuilt.len() / width != record.facts as usize {
            return mismatch(RecordField::FactCount);
        }
        if closure.len() / width != record.closure_tuples as usize {
            return mismatch(RecordField::ClosureCount);
        }
        if interned != record.interned {
            return mismatch(RecordField::Interned);
        }
        if sink.values.len() > result.readout.values.len()
            || sink.values != result.readout.values[..sink.values.len()]
        {
            return mismatch(RecordField::Interned);
        }
        if record_digest(b"aggregate", &record.result, record.arity, &rebuilt) != record.digest {
            return mismatch(RecordField::Digest);
        }
        dictionary_at += interned;
    }
    if dictionary_at != result.dictionary {
        return Err(record_mismatch(
            RecordKind::Totals,
            0,
            RecordField::Dictionary,
        ));
    }
    let totals = result
        .complements
        .iter()
        .try_fold((0u64, 0u64), |(facts, bytes), record| {
            Some((
                facts.checked_add(u64::from(record.facts))?,
                bytes.checked_add(u64::from(record.facts) * u64::from(record.arity) * 4)?,
            ))
        });
    let filter_facts = result.filters.iter().try_fold(0u64, |facts, record| {
        facts.checked_add(u64::from(record.facts))
    });
    let aggregate_facts = result.aggregates.iter().try_fold(0u64, |facts, record| {
        facts.checked_add(u64::from(record.facts))
    });
    let Some((complement_facts, complement_bytes)) = totals else {
        return Err(record_mismatch(
            RecordKind::Totals,
            0,
            RecordField::ComplementFacts,
        ));
    };
    if complement_facts != result.complement_facts {
        return Err(record_mismatch(
            RecordKind::Totals,
            0,
            RecordField::ComplementFacts,
        ));
    }
    if complement_bytes != result.complement_bytes {
        return Err(record_mismatch(
            RecordKind::Totals,
            0,
            RecordField::ComplementBytes,
        ));
    }
    if filter_facts != Some(result.filter_facts) {
        return Err(record_mismatch(
            RecordKind::Totals,
            0,
            RecordField::FilterFacts,
        ));
    }
    if aggregate_facts != Some(result.aggregate_facts) {
        return Err(record_mismatch(
            RecordKind::Totals,
            0,
            RecordField::AggregateFacts,
        ));
    }
    Ok(())
}

fn verify_checked_result(rir: &Rir, result: &Stratified) -> Result<(), Error> {
    if result.complements.is_empty() && result.filters.is_empty() && result.aggregates.is_empty() {
        return Ok(());
    }
    verify_records(result)?;
    let layer_of = layers_of(rir)?;
    verify_source_records(rir, result, &layer_of)
}

fn verify_source_records(rir: &Rir, result: &Stratified, layer_of: &[u32]) -> Result<(), Error> {
    for (index, record) in result.filters.iter().enumerate() {
        let Some(literal) = rir.literals().get(record.literal as usize) else {
            return Err(record_mismatch(
                RecordKind::Filter,
                index,
                RecordField::Literal,
            ));
        };
        if literal.sign != SIGN_COMPARISON {
            return Err(record_mismatch(
                RecordKind::Filter,
                index,
                RecordField::Literal,
            ));
        }
        if literal.op != record.operator {
            return Err(record_mismatch(
                RecordKind::Filter,
                index,
                RecordField::Operator,
            ));
        }
        if literal_layer(rir, layer_of, record.literal) != Some(record.layer) {
            return Err(record_mismatch(
                RecordKind::Filter,
                index,
                RecordField::Layer,
            ));
        }
    }
    for (index, record) in result.complements.iter().enumerate() {
        let Some(source) = result.readout.relations.get(record.relation as usize) else {
            return Err(record_mismatch(
                RecordKind::Complement,
                index,
                RecordField::Relation,
            ));
        };
        if record.source != source.name || record.arity != source.arity {
            return Err(record_mismatch(
                RecordKind::Complement,
                index,
                RecordField::Source,
            ));
        }
        if !rir
            .literals()
            .iter()
            .enumerate()
            .any(|(literal_index, literal)| {
                literal.sign == SIGN_NEGATIVE
                    && literal.relation == record.relation
                    && literal_layer(rir, layer_of, literal_index as u32) == Some(record.layer)
            })
        {
            return Err(record_mismatch(
                RecordKind::Complement,
                index,
                RecordField::Source,
            ));
        }
    }
    for (index, record) in result.aggregates.iter().enumerate() {
        if !rir
            .literals()
            .iter()
            .enumerate()
            .any(|(literal_index, literal)| {
                literal.sign == SIGN_AGGREGATE
                    && literal.relation == record.relation
                    && literal.op == record.operator
                    && literal_layer(rir, layer_of, literal_index as u32) == Some(record.layer)
            })
        {
            return Err(record_mismatch(
                RecordKind::Aggregate,
                index,
                RecordField::Materialization,
            ));
        }
    }
    Ok(())
}

fn literal_layer(rir: &Rir, layer_of: &[u32], literal_index: u32) -> Option<u32> {
    let rule = rir
        .rules()
        .iter()
        .find(|rule| literal_index >= rule.first && literal_index < rule.last)?;
    let head = rir.literals().get(rule.head as usize)?;
    layer_of.get(head.relation as usize).copied()
}

#[allow(
    clippy::too_many_arguments,
    reason = "Each source, result and materialization keeps its independent binding."
)]
fn verify_layer_materializations(
    rir: &Rir,
    readout: &Readout,
    layer_of: &[u32],
    layer: u32,
    has_materialization: bool,
    names: &[String],
    arities: &[u8],
    uses: &[MaterializedUse],
    complements: &[ComplementRecord],
    filters: &[FilterRecord],
    aggregates: &[AggregateRecord],
) -> Result<(), Error> {
    if !has_materialization && uses.is_empty() {
        return Ok(());
    }
    let mut expected = Vec::new();
    for rule in rir.rules() {
        let Some(head) = rir.literals().get(rule.head as usize) else {
            return Err(record_mismatch(RecordKind::Shape, 0, RecordField::Relation));
        };
        if layer_of.get(head.relation as usize) != Some(&layer) {
            continue;
        }
        for literal_index in rule.first..rule.last {
            let Some(literal) = rir.literals().get(literal_index as usize) else {
                return Err(record_mismatch(RecordKind::Shape, 0, RecordField::Literal));
            };
            let kind = match literal.sign {
                SIGN_NEGATIVE => Some(MaterializedKind::Complement),
                SIGN_COMPARISON => Some(MaterializedKind::Comparison),
                SIGN_AGGREGATE => Some(MaterializedKind::Aggregate),
                _ => None,
            };
            if let Some(kind) = kind {
                expected.push((literal_index, kind));
            }
        }
    }
    if uses.len() != expected.len() {
        return Err(record_mismatch(
            RecordKind::Shape,
            0,
            RecordField::Materialization,
        ));
    }
    for &(literal_index, expected_kind) in &expected {
        let mut found = uses.iter().filter(|usage| usage.literal == literal_index);
        let Some(usage) = found.next() else {
            return Err(record_mismatch(
                record_kind(expected_kind),
                0,
                RecordField::Literal,
            ));
        };
        if found.next().is_some() || usage.kind != expected_kind {
            return Err(record_mismatch(
                record_kind(expected_kind),
                usage.record_index,
                RecordField::Materialization,
            ));
        }
    }
    for usage in uses {
        let Some(literal) = rir.literals().get(usage.literal as usize) else {
            return Err(record_mismatch(
                record_kind(usage.kind),
                usage.record_index,
                RecordField::Literal,
            ));
        };
        let Some(name) = names.get(usage.declared as usize) else {
            return Err(record_mismatch(
                record_kind(usage.kind),
                usage.record_index,
                RecordField::Materialization,
            ));
        };
        if arities.get(usage.declared as usize) != Some(&usage.arity) {
            return Err(record_mismatch(
                record_kind(usage.kind),
                usage.record_index,
                RecordField::Arity,
            ));
        }
        match usage.kind {
            MaterializedKind::Complement => {
                let Some(record) = complements.get(usage.record_index) else {
                    return Err(record_mismatch(
                        RecordKind::Complement,
                        usage.record_index,
                        RecordField::Materialization,
                    ));
                };
                let Some(source) = readout.relations.get(literal.relation as usize) else {
                    return Err(record_mismatch(
                        RecordKind::Complement,
                        usage.record_index,
                        RecordField::Source,
                    ));
                };
                if literal.sign != SIGN_NEGATIVE
                    || record.relation != literal.relation
                    || record.source != source.name
                    || record.layer != layer
                    || record.declared != usage.declared
                    || record.complement != *name
                    || record.arity != usage.arity
                {
                    return Err(record_mismatch(
                        RecordKind::Complement,
                        usage.record_index,
                        RecordField::Source,
                    ));
                }
            }
            MaterializedKind::Comparison => {
                let Some(record) = filters.get(usage.record_index) else {
                    return Err(record_mismatch(
                        RecordKind::Filter,
                        usage.record_index,
                        RecordField::Materialization,
                    ));
                };
                if literal.sign != SIGN_COMPARISON {
                    return Err(record_mismatch(
                        RecordKind::Filter,
                        usage.record_index,
                        RecordField::Literal,
                    ));
                }
                let representative = uses.iter().find(|candidate| {
                    candidate.kind == MaterializedKind::Comparison
                        && candidate.record_index == usage.record_index
                });
                if representative.map(|candidate| candidate.literal) != Some(record.literal) {
                    return Err(record_mismatch(
                        RecordKind::Filter,
                        usage.record_index,
                        RecordField::Literal,
                    ));
                }
                if record.operator != literal.op {
                    return Err(record_mismatch(
                        RecordKind::Filter,
                        usage.record_index,
                        RecordField::Operator,
                    ));
                }
                if record.layer != layer
                    || record.declared != usage.declared
                    || record.filter != *name
                    || usage.arity != 2
                {
                    return Err(record_mismatch(
                        RecordKind::Filter,
                        usage.record_index,
                        RecordField::Materialization,
                    ));
                }
            }
            MaterializedKind::Aggregate => {
                let Some(record) = aggregates.get(usage.record_index) else {
                    return Err(record_mismatch(
                        RecordKind::Aggregate,
                        usage.record_index,
                        RecordField::Materialization,
                    ));
                };
                if literal.sign != SIGN_AGGREGATE
                    || record.relation != literal.relation
                    || record.operator != literal.op
                    || record.column != literal.aggregate_column_or_guard_first as u8
                {
                    return Err(record_mismatch(
                        RecordKind::Aggregate,
                        usage.record_index,
                        RecordField::Operator,
                    ));
                }
                if record.layer != layer
                    || record.declared != usage.declared
                    || record.result != *name
                    || record.arity != usage.arity
                {
                    return Err(record_mismatch(
                        RecordKind::Aggregate,
                        usage.record_index,
                        RecordField::Materialization,
                    ));
                }
            }
        }
    }
    for (index, record) in complements
        .iter()
        .enumerate()
        .filter(|(_, r)| r.layer == layer)
    {
        let count = uses
            .iter()
            .filter(|usage| {
                usage.kind == MaterializedKind::Complement && usage.record_index == index
            })
            .count();
        if count != record.uses as usize {
            return Err(record_mismatch(
                RecordKind::Complement,
                index,
                RecordField::Uses,
            ));
        }
    }
    for (index, record) in filters.iter().enumerate().filter(|(_, r)| r.layer == layer) {
        let count = uses
            .iter()
            .filter(|usage| {
                usage.kind == MaterializedKind::Comparison && usage.record_index == index
            })
            .count();
        if count != record.uses as usize {
            return Err(record_mismatch(
                RecordKind::Filter,
                index,
                RecordField::Uses,
            ));
        }
    }
    for (index, record) in aggregates
        .iter()
        .enumerate()
        .filter(|(_, r)| r.layer == layer)
    {
        let count = uses
            .iter()
            .filter(|usage| {
                usage.kind == MaterializedKind::Aggregate && usage.record_index == index
            })
            .count();
        if count != record.uses as usize {
            return Err(record_mismatch(
                RecordKind::Aggregate,
                index,
                RecordField::Uses,
            ));
        }
    }
    Ok(())
}

fn record_kind(kind: MaterializedKind) -> RecordKind {
    match kind {
        MaterializedKind::Complement => RecordKind::Complement,
        MaterializedKind::Comparison => RecordKind::Filter,
        MaterializedKind::Aggregate => RecordKind::Aggregate,
    }
}

/// Recomputes one column's domain from its recorded provenance, which is what
/// makes a record checkable rather than merely self-consistent.
fn rebuild_domain(
    result: &Stratified,
    column: &ColumnDomain,
    position: usize,
    dictionary: u32,
) -> Option<Vec<u32>> {
    if usize::from(column.column) != position {
        return None;
    }
    match &column.source {
        DomainSource::Constant(value) => Some(vec![*value]),
        DomainSource::Dictionary(_) => Some((0..dictionary).collect()),
        DomainSource::Bound(sites) => {
            if sites.is_empty() {
                return None;
            }
            let mut values: Vec<u32> = Vec::new();
            for (name, source_column) in sites {
                let relation = result
                    .readout
                    .relations
                    .iter()
                    .position(|record| &record.name == name)?;
                let width = usize::from(result.readout.relations[relation].arity).max(1);
                if usize::from(*source_column) >= width {
                    return None;
                }
                for tuple in result.closure[relation].chunks(width) {
                    values.push(tuple[usize::from(*source_column)]);
                }
            }
            values.sort_unstable();
            values.dedup();
            Some(values)
        }
    }
}

/// Cold configuration for evaluating a normalized relational program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvaluateOptions {
    /// Maximum derived rows in each relation's workspace.
    pub max_rows: u32,
    /// Production selects Auto; forced measurement policies require `instrument`.
    pub index_policy: Policy,
}

/// Per-layer measurements collected only by the benchmark entry point.
#[derive(Clone, Debug, Default)]
pub struct LayerBenchmarkStages {
    pub layer: u32,
    pub preparation_ns: u64,
    pub evaluation_ns: u64,
    pub certificate_build_ns: u64,
    pub certificate_encode_ns: u64,
    pub independent_check_ns: u64,
    pub trace_certificate_bytes: u64,
    pub trace_certificate_sha256: [u8; 32],
    pub ranked_certificate_bytes: u64,
    pub ranked_certificate_sha256: [u8; 32],
}

/// A bounded refusal to render an exact positive prepared layer as Soufflé.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerExportRefusal {
    pub layer: u32,
    pub kind: &'static str,
    pub relation: Option<u32>,
    pub rule: Option<u32>,
    pub value: Option<u32>,
}

/// Timings and byte identities for the opt-in benchmark evaluator.
#[derive(Clone, Debug, Default)]
pub struct BenchmarkStages {
    pub layers: Vec<LayerBenchmarkStages>,
    pub export_ns: u64,
    pub export_requested: bool,
    pub export_complete: bool,
    pub export_refusal: Option<LayerExportRefusal>,
    pub export_error: Option<String>,
}

struct BenchmarkControl<'a> {
    directory: &'a Path,
    export_layers: bool,
    stages: &'a mut BenchmarkStages,
}

/// Cold reservation check for a host that must bound each layer's demand
/// workspace before allocating its backing pages.
struct WorkspaceLimit<'a> {
    limit_bytes: u64,
    observed_bytes: &'a mut u64,
}

#[derive(Default)]
struct EvidenceCapture {
    external_seeds: Vec<ExternalSeed>,
    layers: Vec<LayerEvidence>,
}

#[derive(Clone, Copy)]
struct MaterializedUse {
    literal: u32,
    kind: MaterializedKind,
    declared: u32,
    arity: u8,
    record_index: usize,
}

impl Default for EvaluateOptions {
    fn default() -> Self {
        Self {
            max_rows: MAX_ROWS,
            index_policy: Policy::Auto,
        }
    }
}

/// Projects, evaluates, certifies and checks a normalized relational IR layer
/// by layer, and returns the certified closure of every relation.
///
/// `external` supplies the facts of every free name, keyed by flattened source
/// spelling, as dictionary ids. `options.max_rows` bounds each derived relation's row
/// store in the demand evaluator's workspace, exactly as the single-program
/// route does.
pub fn evaluate(
    rir: &Rir,
    source: &[u8],
    external: Externals<'_>,
    options: EvaluateOptions,
) -> Result<Stratified, Error> {
    let result = evaluate_engine::<true, false, false, false>(
        rir, source, external, options, None, None, None, None,
    )?;
    verify_checked_result(rir, &result)?;
    Ok(result)
}

/// Provider-oriented checked evaluation with a cap on each generated
/// [`Demand`] workspace reservation. The cap is checked using the actual
/// prepared plan immediately before `workspace()`; it does not alter native
/// callers of [`evaluate`] or the evaluator loop itself. Returns the largest
/// requested layer reservation for a caller's bounded result summary.
pub fn evaluate_with_workspace_limit(
    rir: &Rir,
    source: &[u8],
    external: Externals<'_>,
    options: EvaluateOptions,
    limit_bytes: u64,
) -> Result<(Stratified, u64), Error> {
    let mut observed_bytes = 0;
    let result = evaluate_engine::<true, false, false, false>(
        rir,
        source,
        external,
        options,
        None,
        None,
        None,
        Some(WorkspaceLimit {
            limit_bytes,
            observed_bytes: &mut observed_bytes,
        }),
    )?;
    verify_checked_result(rir, &result)?;
    Ok((result, observed_bytes))
}

/// Evaluate and return the checked result together with its transferable
/// source-bound certificates and construction metadata. Evidence encoding is
/// performed only on this cold opt-in route. The receiver must run
/// [`crate::rel_evidence_verify::verify_artifact`] and separately compare any
/// externally required source and effective input identities. This call does
/// not reparse the supplied source to establish that it matches `rir`.
pub fn evaluate_with_evidence(
    rir: &Rir,
    source: &[u8],
    external: Externals<'_>,
    options: EvaluateOptions,
) -> Result<(Stratified, EvidenceArtifact), Error> {
    let mut capture = EvidenceCapture::default();
    let result = evaluate_engine::<true, false, false, true>(
        rir,
        source,
        external,
        options,
        None,
        None,
        Some(&mut capture),
        None,
    )?;
    verify_checked_result(rir, &result)?;
    let artifact = EvidenceArtifact {
        result: EvidenceResult::from(&result),
        chain: EvidenceChain {
            format_version: 1,
            source_bytes: source.to_vec(),
            source_digest: evidence_digest(b"source", source),
            rir_fingerprint: rir.fingerprint(),
            body_policy: body_policy_code(rir.body_policy()),
            limits: rir.source_limits().into(),
            external_seeds: capture.external_seeds,
            layers: capture.layers,
        },
    };
    Ok((result, artifact))
}

/// Opt-in evidence counterpart to [`evaluate_with_workspace_limit`].
/// Evidence construction remains outside ordinary evaluation and the same
/// actual per-layer reservation check runs before each demand workspace is
/// allocated.
pub fn evaluate_with_evidence_workspace_limit(
    rir: &Rir,
    source: &[u8],
    external: Externals<'_>,
    options: EvaluateOptions,
    limit_bytes: u64,
) -> Result<(Stratified, EvidenceArtifact, u64), Error> {
    let mut capture = EvidenceCapture::default();
    let mut observed_bytes = 0;
    let result = evaluate_engine::<true, false, false, true>(
        rir,
        source,
        external,
        options,
        None,
        None,
        Some(&mut capture),
        Some(WorkspaceLimit {
            limit_bytes,
            observed_bytes: &mut observed_bytes,
        }),
    )?;
    verify_checked_result(rir, &result)?;
    let artifact = EvidenceArtifact {
        result: EvidenceResult::from(&result),
        chain: EvidenceChain {
            format_version: 1,
            source_bytes: source.to_vec(),
            source_digest: evidence_digest(b"source", source),
            rir_fingerprint: rir.fingerprint(),
            body_policy: body_policy_code(rir.body_policy()),
            limits: rir.source_limits().into(),
            external_seeds: capture.external_seeds,
            layers: capture.layers,
        },
    };
    Ok((result, artifact, observed_bytes))
}

/// Benchmark-only stratified evaluation with cold-boundary timings and an
/// optional streamed export of every prepared layer and its checked closure.
pub fn evaluate_benchmark(
    rir: &Rir,
    source: &[u8],
    external: Externals<'_>,
    options: EvaluateOptions,
    directory: &Path,
    export_layers: bool,
) -> Result<(Stratified, BenchmarkStages), Error> {
    let mut stages = BenchmarkStages {
        export_requested: export_layers,
        export_complete: export_layers,
        ..BenchmarkStages::default()
    };
    let result = evaluate_engine::<true, false, true, false>(
        rir,
        source,
        external,
        options,
        None,
        Some(BenchmarkControl {
            directory,
            export_layers,
            stages: &mut stages,
        }),
        None,
        None,
    )?;
    verify_checked_result(rir, &result)?;
    Ok((result, stages))
}

/// Evaluate a filtered Boolean RIR after seeding one relation with a frozen
/// weighted minimum result. Relation zero in `result` supplies key tuples;
/// each corresponding cost is interned as the final dictionary column.
pub(crate) fn evaluate_seeded(
    rir: &Rir,
    source: &[u8],
    external: Externals<'_>,
    options: EvaluateOptions,
    min_relation: u32,
    result: &ergodis_contract::weighted::WeightedResult,
) -> Result<Stratified, Error> {
    let seeds = [(min_relation, result)];
    evaluate_engine::<true, true, false, false>(
        rir,
        source,
        external,
        options,
        Some(&seeds),
        None,
        None,
        None,
    )
}

/// Evaluate a filtered Boolean RIR after seeding two distinct relations in
/// order with frozen weighted minimum results. The second result may use key
/// ids interned from the first result's costs.
#[allow(
    clippy::too_many_arguments,
    reason = "Each source, result and materialization keeps its independent binding."
)]
pub(crate) fn evaluate_two_seeded(
    rir: &Rir,
    source: &[u8],
    external: Externals<'_>,
    options: EvaluateOptions,
    first_relation: u32,
    first: &ergodis_contract::weighted::WeightedResult,
    second_relation: u32,
    second: &ergodis_contract::weighted::WeightedResult,
) -> Result<Stratified, Error> {
    let seeds = [(first_relation, first), (second_relation, second)];
    evaluate_engine::<true, true, false, false>(
        rir,
        source,
        external,
        options,
        Some(&seeds),
        None,
        None,
        None,
    )
}

/// Closure-only counterpart of [`evaluate_two_seeded`].
#[allow(
    clippy::too_many_arguments,
    reason = "Each source, result and materialization keeps its independent binding."
)]
pub(crate) fn evaluate_two_seeded_closure_only(
    rir: &Rir,
    source: &[u8],
    external: Externals<'_>,
    options: EvaluateOptions,
    first_relation: u32,
    first: &ergodis_contract::weighted::WeightedResult,
    second_relation: u32,
    second: &ergodis_contract::weighted::WeightedResult,
) -> Result<Stratified, Error> {
    let seeds = [(first_relation, first), (second_relation, second)];
    evaluate_engine::<false, true, false, false>(
        rir,
        source,
        external,
        options,
        Some(&seeds),
        None,
        None,
        None,
    )
}

/// Evaluate a filtered predecessor RIR to its closure without producing or
/// checking derivation certificates. This is reserved for cold frozen inputs
/// whose source replay has an explicit opt-in checked route.
pub(crate) fn evaluate_closure_only(
    rir: &Rir,
    source: &[u8],
    external: Externals<'_>,
    options: EvaluateOptions,
) -> Result<Stratified, Error> {
    evaluate_engine::<false, false, false, false>(
        rir, source, external, options, None, None, None, None,
    )
}

/// Closure-only counterpart of [`evaluate_seeded`].
pub(crate) fn evaluate_seeded_closure_only(
    rir: &Rir,
    source: &[u8],
    external: Externals<'_>,
    options: EvaluateOptions,
    min_relation: u32,
    result: &ergodis_contract::weighted::WeightedResult,
) -> Result<Stratified, Error> {
    let seeds = [(min_relation, result)];
    evaluate_engine::<false, true, false, false>(
        rir,
        source,
        external,
        options,
        Some(&seeds),
        None,
        None,
        None,
    )
}

// The provider cap is supplied once per evaluation and checked immediately
// before each layer workspace reservation; keep the direct-call shape intact.
#[allow(clippy::too_many_arguments)]
fn evaluate_engine<
    const CHECK: bool,
    const SEEDED: bool,
    const BENCHMARK: bool,
    const EVIDENCE: bool,
>(
    rir: &Rir,
    source: &[u8],
    external: Externals<'_>,
    options: EvaluateOptions,
    weighted_seeds: Option<&[(u32, &ergodis_contract::weighted::WeightedResult)]>,
    benchmark: Option<BenchmarkControl<'_>>,
    evidence: Option<&mut EvidenceCapture>,
    mut workspace_limit: Option<WorkspaceLimit<'_>>,
) -> Result<Stratified, Error> {
    let mut evidence = evidence;
    let max_rows = options.max_rows;
    let mut readout = rel_lowering::readout_of(rir, source);
    let layer_of = layers_of(rir)?;
    let layers = layer_of.iter().copied().max().unwrap_or(0) + 1;
    let mut benchmark = benchmark;
    if BENCHMARK {
        let control = benchmark.as_mut().expect("benchmark control");
        control.stages.layers.reserve(layers as usize);
    }

    // The dictionary bounds every column's domain: a per-column domain is a
    // subset of it, and it is the fallback when a binding relation's closure is
    // not yet established. A program with no interned value has no reachable
    // tuple at all, so its complements are empty rather than the one tuple the
    // contract's `domain` floor of one would suggest.
    // An aggregate can append to it between layers, so it is a number that
    // moves and every record that used it carries the one it meant.
    let mut dictionary = Dictionary::new(rir);
    // Relation arities are fixed for this lowering; resolve their shared key
    // ceiling once before entering the layer loop.
    let domain_limit = domain_limit_for_rir(rir);
    // A relation some rule derives; its closure is established only once its own
    // layer has run.
    let mut derived_somewhere: Vec<bool> = vec![false; rir.relations().len()];
    for rule in rir.rules() {
        derived_somewhere[rir.literals()[rule.head as usize].relation as usize] = true;
    }

    // Seed: every input relation holds the facts the source gave it, plus the
    // externals a caller supplied for a free name.
    let mut closure: Vec<Vec<u32>> = vec![Vec::new(); rir.relations().len()];
    for fact in rir.facts() {
        let row = &rir.fact_values()[fact.first as usize..fact.last as usize];
        closure[fact.relation as usize].extend_from_slice(row);
    }
    if SEEDED {
        let Some(seeds) = weighted_seeds else {
            return Err(Error::WeightedSeed);
        };
        if seeds.is_empty() || seeds.len() > 2 || (seeds.len() == 2 && seeds[0].0 == seeds[1].0) {
            return Err(Error::WeightedSeed);
        }
        for &(relation, result) in seeds {
            let Some(target) = rir.relations().get(relation as usize) else {
                return Err(Error::WeightedSeed);
            };
            let key_width = usize::from(target.arity)
                .checked_sub(1)
                .ok_or(Error::WeightedSeed)?;
            let count = *result.relation_counts.first().ok_or(Error::WeightedSeed)? as usize;
            let tuple_len = count.checked_mul(key_width).ok_or(Error::WeightedSeed)?;
            if result.relation_counts[1..].iter().any(|&count| count != 0)
                || result.tuples.len() != tuple_len
                || result.costs.len() != count
                || result.costs.contains(&u32::MAX)
                || result.tuples.iter().any(|&id| id >= dictionary.len())
            {
                return Err(Error::WeightedSeed);
            }
            if key_width == 0 {
                if count > 1 {
                    return Err(Error::WeightedSeed);
                }
            } else if (1..count).any(|row| {
                let previous = (row - 1) * key_width;
                let current = row * key_width;
                result.tuples[previous..previous + key_width]
                    >= result.tuples[current..current + key_width]
            }) {
                return Err(Error::WeightedSeed);
            }
            // Each seed is checked against this point's dictionary and its
            // cost growth is bounded before any of that seed is injected.
            let mut added_costs = std::collections::BTreeSet::new();
            for &cost in &result.costs {
                let cost = i64::from(cost);
                if !dictionary.integers.contains_key(&cost) {
                    added_costs.insert(cost);
                }
            }
            let added_count = u32::try_from(added_costs.len()).map_err(|_| Error::WeightedSeed)?;
            let required = dictionary.len().checked_add(added_count);
            if required.is_none_or(|size| size > domain_limit) {
                return Err(LowerFailure::budget(
                    Budget::Domain,
                    required.unwrap_or(u32::MAX),
                    domain_limit,
                    Span {
                        start: target.start,
                        end: target.end,
                    },
                    target.site,
                )
                .into());
            }
            for row in 0..count {
                let start = row * key_width;
                closure[relation as usize]
                    .extend_from_slice(&result.tuples[start..start + key_width]);
                let Some((cost_id, _)) =
                    dictionary.intern_int(i64::from(result.costs[row]), domain_limit, &mut readout)
                else {
                    return Err(LowerFailure::budget(
                        Budget::Domain,
                        domain_limit.saturating_add(1),
                        domain_limit,
                        Span {
                            start: target.start,
                            end: target.end,
                        },
                        target.site,
                    )
                    .into());
                };
                closure[relation as usize].push(cost_id);
            }
        }
        // Aggregate replay starts from this dictionary boundary. Seeded costs
        // are fixed source facts, so they belong to the downstream base.
        dictionary.base = dictionary.len();
    }
    seed_external_inputs(rir, &readout, external, &mut closure, |spelling, index| {
        let relation = &readout.relations[index];
        if EVIDENCE {
            if let Some(capture) = evidence.as_deref_mut() {
                capture.external_seeds.push(ExternalSeed {
                    source_name: spelling.clone(),
                    prepared_relation: relation.name.clone(),
                    arity: relation.arity,
                    rows: 0,
                    digest: [0; 32],
                });
            }
        }
    })?;
    for (id, record) in rir.relations().iter().enumerate() {
        dedup_rows(&mut closure[id], usize::from(record.arity).max(1));
    }

    let mut complements: Vec<ComplementRecord> = Vec::new();
    let mut filters: Vec<FilterRecord> = Vec::new();
    let mut aggregates: Vec<AggregateRecord> = Vec::new();
    let mut filter_facts = 0u64;
    let mut aggregate_facts = 0u64;
    let mut reports: Vec<LayerReport> = Vec::new();
    // The one bitset the per-column domain construction unions closures into,
    // reused across every column of every complement of every layer, so the
    // domain pass allocates nothing per fact.
    let mut domain_bits: Vec<u64> = Vec::new();
    let mut complement_facts = 0u64;
    let mut complement_bytes = 0u64;

    for layer in 0..layers {
        let mut layer_stages = LayerBenchmarkStages {
            layer,
            ..LayerBenchmarkStages::default()
        };
        let mut materialized_uses: Vec<MaterializedUse> = Vec::new();
        let mut preparation_ns = 0u64;
        let mut preparation_started = if BENCHMARK {
            Some(Instant::now())
        } else {
            None
        };
        // The rules of this layer, and the relations they head.
        let mut rules: Vec<u32> = Vec::new();
        let mut derived: Vec<bool> = vec![false; rir.relations().len()];
        for (index, rule) in rir.rules().iter().enumerate() {
            let head = rir.literals()[rule.head as usize].relation;
            if layer_of[head as usize] != layer {
                continue;
            }
            rules.push(index as u32);
            derived[head as usize] = true;
        }
        // A layer can have no rules at all — layer zero of a fact-only source
        // is one — so the span a bound reports falls back to the empty one
        // rather than indexing a rule that is not there.
        let bound_span = rules.first().map_or(Span::default(), |&first| {
            let head = rir.literals()[rir.rules()[first as usize].head as usize];
            Span {
                start: head.start,
                end: head.end,
            }
        });
        // Every relation the layer reads, and every relation it negates. A
        // relation whose own layer is this one is declared here even when no
        // rule of the layer reads it, so that layer zero of a fact-only source
        // is the same program milestone (a)'s single projection builds and a
        // source with no rule at all still declares a relation.
        let mut needed: Vec<bool> = derived.clone();
        for (id, _) in rir.relations().iter().enumerate() {
            needed[id] |= layer_of[id] == layer;
        }
        let mut negated: Vec<bool> = vec![false; rir.relations().len()];
        let mut has_materialization = false;
        for &index in &rules {
            let rule = rir.rules()[index as usize];
            for literal in rule.first..rule.last {
                let record = rir.literals()[literal as usize];
                match record.sign {
                    // A comparison names no relation: its filter relation is
                    // built below from its operands' domains.
                    SIGN_COMPARISON => {
                        has_materialization = true;
                        continue;
                    }
                    // An aggregate names the relation it aggregates, which this
                    // layer does not read — it reads the result relation the
                    // boundary computes from that relation's closure.
                    SIGN_AGGREGATE => {
                        has_materialization = true;
                        continue;
                    }
                    SIGN_NEGATIVE => {
                        has_materialization = true;
                        negated[record.relation as usize] = true;
                    }
                    _ => needed[record.relation as usize] = true,
                }
            }
        }

        // The layer program: the relations it derives, the relations it reads
        // as inputs with their established closures, and one complement per
        // negated relation.
        //
        // It is assembled as a prepared source rather than as a serialized
        // contract `Program`: names and arities in parallel vectors, atom
        // arguments as resolved slots, and each relation's tuples as a flat
        // slice that is either a closure this driver already holds or a vector
        // one of the constructions below produced. Nothing per tuple is owned
        // or copied here, and nothing is serialized.
        let mut names: Vec<String> = Vec::new();
        let mut arities: Vec<u8> = Vec::new();
        let mut inputs: Vec<bool> = Vec::new();
        // Where each declared relation's tuples come from: a relation of the IR
        // whose closure this driver holds, or the `k`th vector built below. The
        // slices are resolved after the last push, so the vectors may grow
        // while the layer is assembled.
        let mut rows_from: Vec<TupleSource> = Vec::new();
        let mut built: Vec<Vec<u32>> = Vec::new();
        let mut index_of: Vec<u32> = vec![NONE; rir.relations().len()];
        // Tuples this layer will hand the core, projected before anything large
        // is built, so the bound refuses with its numbers rather than after the
        // fact. Input closures are counted here; each construction adds its own
        // universe below, before it is enumerated.
        let mut layer_tuples = 0u64;
        for (id, record) in rir.relations().iter().enumerate() {
            if !needed[id] {
                continue;
            }
            index_of[id] = names.len() as u32;
            let input = !derived[id];
            let width = usize::from(record.arity).max(1);
            if input {
                layer_tuples += (closure[id].len() / width) as u64;
            }
            names.push(readout.relations[id].name.clone());
            arities.push(record.arity);
            inputs.push(input);
            rows_from.push(if input {
                TupleSource::Closure(id as u32)
            } else {
                TupleSource::Empty
            });
        }
        if let Some(failure) = route_budget_failure(
            layer,
            Budget::LayerTuples,
            layer_tuples,
            MAX_LAYER_TUPLES,
            bound_span,
            NONE,
        ) {
            return Err(failure);
        }
        // One complement per negative literal use site, shared between use sites
        // whose column-domain signature is the same. A complement is a property
        // of the relation *and* of the domains its arguments range over, and two
        // rules can negate one relation over different domains, so the key is
        // the pair; sharing keeps the layer program's fact list — which is the
        // bound that binds — from carrying one copy of the same complement per
        // use site.
        // Aggregates first, because an aggregate can extend the dictionary and
        // every domain built after it — a complement's, a filter's — must be
        // taken over the dictionary as the layer will actually use it. An
        // aggregate reads only the certified closure of a relation a strictly
        // earlier layer established, which is what the layer assignment
        // guarantees, so nothing it reads depends on anything built here.
        let mut atom_over: Vec<u32> = vec![NONE; rir.literals().len()];
        let mut aggregate_built: Vec<(u32, u8, u8, usize)> = Vec::new();
        for &index in &rules {
            let rule = rir.rules()[index as usize];
            for literal in rule.first..rule.last {
                let record = rir.literals()[literal as usize];
                if record.sign != SIGN_AGGREGATE {
                    continue;
                }
                let target = record.relation as usize;
                let aggregated = rir.relations()[target];
                let span = Span {
                    start: record.start,
                    end: record.end,
                };
                let column = record.aggregate_column_or_guard_first as u8;
                if let Some((_, _, _, at)) =
                    aggregate_built.iter().find(|(relation, op, at_column, _)| {
                        *relation == record.relation && *op == record.op && *at_column == column
                    })
                {
                    aggregates[*at].uses += 1;
                    atom_over[literal as usize] = aggregates[*at].declared;
                    materialized_uses.push(MaterializedUse {
                        literal,
                        kind: MaterializedKind::Aggregate,
                        declared: aggregates[*at].declared,
                        arity: aggregates[*at].arity,
                        record_index: *at,
                    });
                    continue;
                }
                let width = usize::from(aggregated.arity).max(1);
                // An aggregate emits one tuple per group, and a group exists
                // exactly when the closure holds a tuple for it, so the closure's
                // tuple count is an upper bound on what this construction can
                // add. Checking it here rather than against the result keeps the
                // layer bound's invariant the same for all three constructions:
                // the projected total is tested before anything is enumerated.
                let projected = (closure[target].len() / width) as u64;
                if let Some(failure) = route_budget_failure(
                    layer,
                    Budget::LayerTuples,
                    layer_tuples + projected,
                    MAX_LAYER_TUPLES,
                    span,
                    aggregated.site,
                ) {
                    return Err(failure);
                }
                let dictionary_before = dictionary.len();
                let (tuples, interned) = match aggregate_over(
                    &closure[target],
                    aggregated.arity,
                    usize::from(column),
                    record.op,
                    &mut dictionary,
                    domain_limit,
                    &mut readout,
                ) {
                    Ok(value) => value,
                    Err(AggregateRefusal::NotAnInteger) => {
                        // `min`, `max` and `sum` are over the integer payloads
                        // of the aggregated column, and this fragment declares
                        // no order and no addition on the other kinds.
                        return Err(rel_lowering::outside(span.start, span.end, rule.origin).into());
                    }
                    Err(AggregateRefusal::OutOfRange) => {
                        return Err(LowerFailure::budget(
                            Budget::Values,
                            u32::MAX,
                            dictionary.len(),
                            span,
                            aggregated.site,
                        )
                        .into());
                    }
                    Err(AggregateRefusal::Domain { found, limit }) => {
                        return Err(LowerFailure::budget(
                            Budget::Domain,
                            found,
                            limit,
                            span,
                            aggregated.site,
                        )
                        .into());
                    }
                };
                if dictionary.len() > domain_limit {
                    return Err(LowerFailure::budget(
                        Budget::Domain,
                        dictionary.len(),
                        domain_limit,
                        span,
                        aggregated.site,
                    )
                    .into());
                }
                let name = synthetic_name("ag", aggregate_built.len(), &names);
                let count = (tuples.len() / width) as u32;
                // At most `projected`, which the check above already admitted.
                layer_tuples += u64::from(count);
                let group_columns: Vec<u8> = (0..aggregated.arity)
                    .filter(|position| *position != column)
                    .collect();
                aggregates.push(AggregateRecord {
                    relation: record.relation,
                    source: readout.relations[target].name.clone(),
                    result: name.clone(),
                    declared: names.len() as u32,
                    operator: record.op,
                    column,
                    group_columns,
                    arity: aggregated.arity,
                    closure_tuples: (closure[target].len() / width) as u32,
                    facts: count,
                    interned,
                    dictionary_before,
                    layer,
                    uses: 1,
                    digest: record_digest(b"aggregate", &name, aggregated.arity, &tuples),
                });
                materialized_uses.push(MaterializedUse {
                    literal,
                    kind: MaterializedKind::Aggregate,
                    declared: names.len() as u32,
                    arity: aggregated.arity,
                    record_index: aggregates.len() - 1,
                });
                aggregate_built.push((record.relation, record.op, column, aggregates.len() - 1));
                aggregate_facts += u64::from(count);
                atom_over[literal as usize] = names.len() as u32;
                names.push(name);
                arities.push(aggregated.arity);
                inputs.push(true);
                rows_from.push(TupleSource::Built(built.len() as u32));
                built.push(tuples);
            }
        }

        // The complements built in this layer, as (relation, per-column domains)
        // against the index of their record, so an equal signature reuses one.
        let mut complement_built: Vec<(u32, Vec<Vec<u32>>, usize)> = Vec::new();
        for &index in &rules {
            let rule = rir.rules()[index as usize];
            for literal in rule.first..rule.last {
                let record = rir.literals()[literal as usize];
                if record.sign != SIGN_NEGATIVE {
                    continue;
                }
                let target = record.relation as usize;
                let negated_record = rir.relations()[target];
                let span = Span {
                    start: record.start,
                    end: record.end,
                };
                let context = LayerContext {
                    closure: &closure,
                    layer_of: &layer_of,
                    derived_somewhere: &derived_somewhere,
                    layer,
                    dictionary: dictionary.len(),
                };
                let (domains, described) =
                    column_domains(rir, &readout, &context, index, literal, &mut domain_bits);
                if let Some((_, _, at)) = complement_built
                    .iter()
                    .find(|(id, sets, _)| *id == record.relation && *sets == domains)
                {
                    complements[*at].uses += 1;
                    atom_over[literal as usize] = complements[*at].declared;
                    materialized_uses.push(MaterializedUse {
                        literal,
                        kind: MaterializedKind::Complement,
                        declared: complements[*at].declared,
                        arity: complements[*at].arity,
                        record_index: *at,
                    });
                    continue;
                }
                let universe = product_of(&domains);
                if let Some(failure) = route_budget_failure(
                    layer,
                    Budget::Complement,
                    universe,
                    MAX_COMPLEMENT,
                    span,
                    negated_record.site,
                ) {
                    return Err(failure);
                }
                // The complement is at most its universe, so the layer bound is
                // decided before a single tuple of it is enumerated.
                if let Some(failure) = route_budget_failure(
                    layer,
                    Budget::LayerTuples,
                    layer_tuples + universe,
                    MAX_LAYER_TUPLES,
                    span,
                    negated_record.site,
                ) {
                    return Err(failure);
                }
                let name = synthetic_name("nc", complement_built.len(), &names);
                let (tuples, inside) = complement_over(&domains, &closure[target]);
                let width = usize::from(negated_record.arity).max(1);
                let count = (tuples.len() / width) as u32;
                complements.push(ComplementRecord {
                    relation: record.relation,
                    source: readout.relations[target].name.clone(),
                    complement: name.clone(),
                    declared: names.len() as u32,
                    arity: negated_record.arity,
                    column_domains: described,
                    dictionary: dictionary.len(),
                    universe,
                    closure_tuples: (closure[target].len() / width) as u32,
                    closure_inside: inside,
                    facts: count,
                    layer,
                    uses: 1,
                    digest: record_digest(b"complement", &name, negated_record.arity, &tuples),
                });
                materialized_uses.push(MaterializedUse {
                    literal,
                    kind: MaterializedKind::Complement,
                    declared: names.len() as u32,
                    arity: negated_record.arity,
                    record_index: complements.len() - 1,
                });
                complement_built.push((record.relation, domains, complements.len() - 1));
                complement_facts += u64::from(count);
                complement_bytes += u64::from(count) * u64::from(negated_record.arity) * 4;
                layer_tuples += u64::from(count);
                atom_over[literal as usize] = names.len() as u32;
                names.push(name);
                arities.push(negated_record.arity);
                inputs.push(true);
                rows_from.push(TupleSource::Built(built.len() as u32));
                built.push(tuples);
            }
        }

        // One filter relation per comparison literal, shared between literals
        // with the same operator and the same operand domains. A comparison is
        // projected exactly as a negation is: the operands' domains come from
        // the same `bind` sites, the product is checked against its own declared
        // bound before anything is enumerated, and what is materialized is the
        // subset of the product the operator accepts.
        let mut filter_built: Vec<(u8, Vec<Vec<u32>>, usize)> = Vec::new();
        for &index in &rules {
            let rule = rir.rules()[index as usize];
            for literal in rule.first..rule.last {
                let record = rir.literals()[literal as usize];
                if record.sign != SIGN_COMPARISON {
                    continue;
                }
                let span = Span {
                    start: record.start,
                    end: record.end,
                };
                let context = LayerContext {
                    closure: &closure,
                    layer_of: &layer_of,
                    derived_somewhere: &derived_somewhere,
                    layer,
                    dictionary: dictionary.len(),
                };
                let (domains, described) =
                    column_domains(rir, &readout, &context, index, literal, &mut domain_bits);
                if domains.len() != 2 {
                    return Err(rel_lowering::outside(span.start, span.end, rule.origin).into());
                }
                if let Some((_, _, at)) = filter_built
                    .iter()
                    .find(|(op, sets, _)| *op == record.op && *sets == domains)
                {
                    filters[*at].uses += 1;
                    atom_over[literal as usize] = filters[*at].declared;
                    materialized_uses.push(MaterializedUse {
                        literal,
                        kind: MaterializedKind::Comparison,
                        declared: filters[*at].declared,
                        arity: 2,
                        record_index: *at,
                    });
                    continue;
                }
                let universe = product_of(&domains);
                if let Some(failure) =
                    route_budget_failure(layer, Budget::Filter, universe, MAX_FILTER, span, NONE)
                {
                    return Err(failure);
                }
                // The filter keeps at most its whole candidate product, so the
                // layer bound is decided before a pair is enumerated.
                if let Some(failure) = route_budget_failure(
                    layer,
                    Budget::LayerTuples,
                    layer_tuples + universe,
                    MAX_LAYER_TUPLES,
                    span,
                    NONE,
                ) {
                    return Err(failure);
                }
                let tuples = filter_over(&dictionary, record.op, &domains);
                let name = synthetic_name("cf", filter_built.len(), &names);
                let count = (tuples.len() / 2) as u32;
                filters.push(FilterRecord {
                    literal,
                    operator: record.op,
                    filter: name.clone(),
                    declared: names.len() as u32,
                    column_domains: described,
                    dictionary: dictionary.len(),
                    universe,
                    facts: count,
                    layer,
                    uses: 1,
                    digest: record_digest(b"comparison", &name, 2, &tuples),
                });
                materialized_uses.push(MaterializedUse {
                    literal,
                    kind: MaterializedKind::Comparison,
                    declared: names.len() as u32,
                    arity: 2,
                    record_index: filters.len() - 1,
                });
                filter_built.push((record.op, domains, filters.len() - 1));
                filter_facts += u64::from(count);
                layer_tuples += u64::from(count);
                atom_over[literal as usize] = names.len() as u32;
                names.push(name);
                arities.push(2);
                inputs.push(true);
                rows_from.push(TupleSource::Built(built.len() as u32));
                built.push(tuples);
            }
        }

        // The rules, as prepared atoms: a relation index and one resolved slot
        // per argument, with the variables renumbered to the canonical order —
        // by first occurrence in the body as the layer emits it, then the head.
        // That is the numbering the core derives from a wire program, so a layer
        // prepared here and the same layer serialized admit to the same rules.
        let mut slot_pool: Vec<Vec<Slot>> = Vec::with_capacity(3 * rules.len());
        // Per rule: the head's (relation, slot-pool index), then each body
        // atom's, and the rule's variable count.
        let mut rule_shapes: Vec<(Vec<(u32, usize)>, u8)> = Vec::with_capacity(rules.len());
        // The renumbering table: the rule-local variables the layer's literals
        // actually mention, in the order they are first mentioned. Binarization
        // leaves at most two body atoms of arity at most four, so it holds at
        // most eight entries and a linear scan of it is the whole lookup.
        let mut variable_of: Vec<u16> = Vec::with_capacity(8);
        for &index in &rules {
            let rule = rir.rules()[index as usize];
            let order = rir.join_order(index);
            if order.is_empty() || order.len() > MAX_BODY as usize {
                let head = rir.literals()[rule.head as usize];
                return Err(rel_lowering::outside(head.start, head.end, rule.origin).into());
            }
            // The renumbering table is indexed by the rule-local variable, of
            // which binarization leaves at most eight in a body of two atoms of
            // arity four. A rule that used more would be outside the core's
            // `MAX_VARIABLES` and is refused there.
            variable_of.clear();
            let mut atoms: Vec<(u32, usize)> = Vec::with_capacity(order.len() + 1);
            atoms.push((NONE, 0));
            for &literal in order {
                let over = atom_over[literal as usize];
                let relation = if over == NONE {
                    let target = rir.literals()[literal as usize].relation;
                    if target == NONE || index_of[target as usize] == NONE {
                        let record = rir.literals()[literal as usize];
                        return Err(
                            rel_lowering::outside(record.start, record.end, rule.origin).into()
                        );
                    }
                    index_of[target as usize]
                } else {
                    over
                };
                atoms.push((relation, slot_pool.len()));
                slot_pool.push(slots_of(rir, literal, &mut variable_of, true, rule.origin)?);
            }
            let head = rir.literals()[rule.head as usize];
            if index_of[head.relation as usize] == NONE {
                return Err(rel_lowering::outside(head.start, head.end, rule.origin).into());
            }
            atoms[0] = (index_of[head.relation as usize], slot_pool.len());
            slot_pool.push(slots_of(
                rir,
                rule.head,
                &mut variable_of,
                false,
                rule.origin,
            )?);
            rule_shapes.push((atoms, variable_of.len() as u8));
        }

        // The core's two addressing ceilings — `domain^arity` against a tuple
        // universe of 2^30, and `domain^popcount(mask)` against 2^24 join index
        // keys — used to be re-checked here against the domain this layer will
        // actually declare, because an aggregate can extend the dictionary after
        // the closing pass. They are no longer refusals: the evaluator chooses a
        // direct or a sparse representation from the key space and the rows, so
        // what this layer must still meet is its own materialization budget
        // above and the evaluator's row capacity below.

        // The prepared source. Every fact slice is a tuple vector this driver
        // already owns — a certified closure from an earlier layer, or one of
        // this layer's own constructions — so the whole fact payload of the
        // layer is handed over by reference.
        let fact_rows: Vec<&[u32]> = rows_from
            .iter()
            .map(|source| match *source {
                TupleSource::Closure(id) => closure[id as usize].as_slice(),
                TupleSource::Built(at) => built[at as usize].as_slice(),
                TupleSource::Empty => &[],
            })
            .collect();
        let prepared_relations: Vec<PreparedRelation<'_>> = names
            .iter()
            .zip(&arities)
            .zip(&inputs)
            .map(|((name, &arity), &input)| PreparedRelation {
                name: name.as_str(),
                arity,
                input,
            })
            .collect();
        let bodies: Vec<Vec<PreparedAtom<'_>>> = rule_shapes
            .iter()
            .map(|(atoms, _)| {
                atoms[1..]
                    .iter()
                    .map(|&(relation, at)| PreparedAtom {
                        relation,
                        slots: &slot_pool[at],
                    })
                    .collect()
            })
            .collect();
        let prepared_rules: Vec<PreparedRule<'_>> = rule_shapes
            .iter()
            .zip(&bodies)
            .map(|((atoms, variables), body)| PreparedRule {
                head: PreparedAtom {
                    relation: atoms[0].0,
                    slots: &slot_pool[atoms[0].1],
                },
                body,
                variables: *variables,
            })
            .collect();
        let layer_values: u64 = fact_rows.iter().map(|rows| rows.len() as u64).sum();
        let mut report = LayerReport {
            layer,
            body_policy: rir.body_policy(),
            index_policy: options.index_policy,
            relations: names.len() as u32,
            inputs: inputs.iter().filter(|input| **input).count() as u32,
            rules: prepared_rules.len() as u32,
            facts: layer_tuples.min(u64::from(u32::MAX)) as u32,
            layer_values,
            ..LayerReport::default()
        };
        let layer_source = PreparedSource {
            // The dictionary as this layer will use it, which is the
            // lowering's plus whatever the aggregates of this layer and every
            // earlier one appended. Each layer is its own source, so an early
            // layer is not charged for an extension a later one needs.
            domain: dictionary.len().max(1),
            relations: &prepared_relations,
            rules: &prepared_rules,
            facts: &fact_rows,
        };
        if BENCHMARK {
            let control = benchmark.as_mut().expect("benchmark control");
            if control.export_layers && control.stages.export_complete {
                if let Some(started) = preparation_started.take() {
                    preparation_ns = preparation_ns.saturating_add(elapsed_ns(started));
                }
                let export_started = Instant::now();
                let exported = write_prepared_layer(control.directory, layer, &layer_source);
                control.stages.export_ns = control
                    .stages
                    .export_ns
                    .saturating_add(elapsed_ns(export_started));
                match exported {
                    Ok(()) => {}
                    Err(LayerExportError::Unsupported(refusal)) => {
                        control.stages.export_complete = false;
                        control.stages.export_refusal = Some(refusal);
                    }
                    Err(LayerExportError::Io(error)) => {
                        control.stages.export_complete = false;
                        control.stages.export_error = Some(error.to_string());
                    }
                }
                preparation_started = Some(Instant::now());
            }
        }
        let demand = match Demand::prepared_builder(&layer_source)
            .max_rows(max_rows)
            .policy(options.index_policy)
            .build()
        {
            Ok(demand) => demand,
            Err(CoreError::DatalogBudget(refusal)) => {
                return Err(layer_refusal(
                    layer, refusal, &names, &index_of, rir, bound_span,
                ));
            }
            Err(error) => return Err(error.into()),
        };
        if let Some(limit) = workspace_limit.as_mut() {
            let requested_bytes = demand.workspace_bytes();
            *limit.observed_bytes = (*limit.observed_bytes).max(requested_bytes);
            if requested_bytes > limit.limit_bytes {
                return Err(Error::WorkspaceLimit {
                    layer,
                    requested_bytes,
                    limit_bytes: limit.limit_bytes,
                });
            }
        }
        let evidence_prepared = if EVIDENCE {
            let prepared_source = demand.prepared_encoding()?;
            let prepared_identity = prepared_identity(&prepared_source);
            if prepared_identity != demand.source_id() {
                return Err(Error::EvidenceInvariant {
                    layer,
                    field: EvidenceField::PreparedIdentity,
                });
            }
            let relations: Vec<DeclaredRelation> = prepared_relations
                .iter()
                .enumerate()
                .map(|(declared, relation)| {
                    let rir_relation = index_of
                        .iter()
                        .position(|&at| at == declared as u32)
                        .map(|index| index as u32);
                    DeclaredRelation {
                        name: relation.name.to_owned(),
                        source: rir_relation
                            .map(|index| readout.relations[index as usize].source.clone()),
                        rir_relation,
                        arity: relation.arity,
                        input: relation.input,
                    }
                })
                .collect();
            let input_digests: Vec<InputRelationDigest> = prepared_relations
                .iter()
                .enumerate()
                .filter_map(|(index, relation)| {
                    if !relation.input {
                        return None;
                    }
                    let width = usize::from(relation.arity).max(1);
                    let values = fact_rows[index];
                    let rows = u32::try_from(values.len() / width).ok()?;
                    Some(InputRelationDigest {
                        relation: relation.name.to_owned(),
                        arity: relation.arity,
                        rows,
                        digest: input_digest(relation.name, relation.arity, rows, values),
                    })
                })
                .collect();
            if input_digests.len()
                != prepared_relations
                    .iter()
                    .filter(|relation| relation.input)
                    .count()
            {
                return Err(Error::EvidenceInvariant {
                    layer,
                    field: EvidenceField::InputDigest,
                });
            }
            Some((prepared_source, prepared_identity, relations, input_digests))
        } else {
            None
        };
        // The row bound is a property of the plan, because the addressing
        // policy reads it, so the workspace takes no row bound of its own.
        // The core distinguishes the workspace address ceiling from an OS
        // reservation failure; neither is a row-capacity refusal.
        let mut space = match demand.workspace() {
            Ok(space) => space,
            Err(CoreError::DatalogBudget(refusal)) => {
                return Err(layer_refusal(
                    layer, refusal, &names, &index_of, rir, bound_span,
                ));
            }
            Err(error) => return Err(error.into()),
        };
        if BENCHMARK {
            layer_stages.preparation_ns =
                preparation_ns.saturating_add(preparation_started.map_or(0, elapsed_ns));
        }
        let evaluation_started = if BENCHMARK {
            Some(Instant::now())
        } else {
            None
        };
        let evaluation = match demand.evaluate_into(&mut space) {
            Ok(evaluation) => evaluation,
            Err(CoreError::DatalogBudget(refusal)) => {
                return Err(layer_refusal(
                    layer, refusal, &names, &index_of, rir, bound_span,
                ));
            }
            Err(error) => return Err(error.into()),
        };
        if BENCHMARK {
            layer_stages.evaluation_ns = evaluation_started.map_or(0, elapsed_ns);
        }
        report.rounds = evaluation.rounds;
        report.derived = evaluation.derived;
        report.probes = evaluation.probes;
        report.candidates = evaluation.candidates;
        let mut evidence_trace = None;
        let mut evidence_ranked = None;
        let checked = if CHECK {
            let certificate_build_started = if BENCHMARK {
                Some(Instant::now())
            } else {
                None
            };
            let certificate = demand.certificate(&space)?;
            report.derivations = certificate.rules.len() as u32;
            if EVIDENCE {
                evidence_trace = Some(serde_json::to_vec(&certificate).map_err(|_| {
                    Error::EvidenceInvariant {
                        layer,
                        field: EvidenceField::CertificateEncoding,
                    }
                })?);
            }
            if BENCHMARK {
                layer_stages.certificate_build_ns = layer_stages
                    .certificate_build_ns
                    .saturating_add(certificate_build_started.map_or(0, elapsed_ns));
                let encoding_started = Instant::now();
                let (bytes, digest) = encoded_digest(&certificate);
                layer_stages.certificate_encode_ns = layer_stages
                    .certificate_encode_ns
                    .saturating_add(elapsed_ns(encoding_started));
                layer_stages.trace_certificate_bytes = bytes;
                layer_stages.trace_certificate_sha256 = digest;
            }
            let trace_check_started = if BENCHMARK {
                Some(Instant::now())
            } else {
                None
            };
            let checked = demand.verify(&certificate)?;
            if BENCHMARK {
                layer_stages.independent_check_ns = layer_stages
                    .independent_check_ns
                    .saturating_add(trace_check_started.map_or(0, elapsed_ns));
            }
            drop(certificate);
            let ranked_build_started = if BENCHMARK {
                Some(Instant::now())
            } else {
                None
            };
            let ranked = demand.ranked_certificate(&space)?;
            if EVIDENCE {
                evidence_ranked =
                    Some(
                        serde_json::to_vec(&ranked).map_err(|_| Error::EvidenceInvariant {
                            layer,
                            field: EvidenceField::CertificateEncoding,
                        })?,
                    );
            }
            if BENCHMARK {
                layer_stages.certificate_build_ns = layer_stages
                    .certificate_build_ns
                    .saturating_add(ranked_build_started.map_or(0, elapsed_ns));
                let encoding_started = Instant::now();
                let (bytes, digest) = encoded_digest(&ranked);
                layer_stages.certificate_encode_ns = layer_stages
                    .certificate_encode_ns
                    .saturating_add(elapsed_ns(encoding_started));
                layer_stages.ranked_certificate_bytes = bytes;
                layer_stages.ranked_certificate_sha256 = digest;
            }
            let ranked_check_started = if BENCHMARK {
                Some(Instant::now())
            } else {
                None
            };
            let ranked_checked = demand.verify_ranked(&ranked)?;
            if ranked_checked != checked {
                for index in 0..checked.len().max(ranked_checked.len()) {
                    let left = checked.get(index).map_or(&[][..], Vec::as_slice);
                    let right = ranked_checked.get(index).map_or(&[][..], Vec::as_slice);
                    if left != right {
                        let name = names
                            .get(index)
                            .map_or("<missing relation>", String::as_str);
                        let width = arities.get(index).copied().map_or(1, usize::from);
                        return Err(checker_disagreement(
                            layer,
                            index as u32,
                            name,
                            left,
                            right,
                            width,
                        ));
                    }
                }
                if checked.len() != ranked_checked.len() {
                    let index = checked.len().min(ranked_checked.len());
                    let name = names
                        .get(index)
                        .map_or("<missing relation>", String::as_str);
                    return Err(checker_relation_count_disagreement(layer, index, name));
                }
            }
            if BENCHMARK {
                layer_stages.independent_check_ns = layer_stages
                    .independent_check_ns
                    .saturating_add(ranked_check_started.map_or(0, elapsed_ns));
            }
            Some(checked)
        } else {
            None
        };
        verify_layer_materializations(
            rir,
            &readout,
            &layer_of,
            layer,
            has_materialization,
            &names,
            &arities,
            &materialized_uses,
            &complements,
            &filters,
            &aggregates,
        )?;
        if EVIDENCE {
            let (prepared_source, prepared_identity, relations, input_digests) = evidence_prepared
                .ok_or(Error::EvidenceInvariant {
                    layer,
                    field: EvidenceField::PreparedSource,
                })?;
            let mut materializations: Vec<MaterializedRelation> = materialized_uses
                .iter()
                .map(|usage| {
                    let Some(relation) = names.get(usage.declared as usize) else {
                        return Err(Error::EvidenceInvariant {
                            layer,
                            field: EvidenceField::Materialization,
                        });
                    };
                    Ok(MaterializedRelation {
                        literal: usage.literal,
                        kind: usage.kind,
                        relation: relation.clone(),
                        arity: usage.arity,
                    })
                })
                .collect::<Result<_, Error>>()?;
            materializations.sort_unstable_by_key(|item| item.literal);
            let trace_certificate = evidence_trace.ok_or(Error::EvidenceInvariant {
                layer,
                field: EvidenceField::CertificateEncoding,
            })?;
            let ranked_certificate = evidence_ranked.ok_or(Error::EvidenceInvariant {
                layer,
                field: EvidenceField::CertificateEncoding,
            })?;
            let capture = evidence.as_deref_mut().ok_or(Error::EvidenceInvariant {
                layer,
                field: EvidenceField::PreparedSource,
            })?;
            capture.layers.push(LayerEvidence {
                layer,
                prepared_identity,
                prepared_source,
                relations,
                input_digests,
                materializations,
                trace_digest: evidence_digest(b"trace", &trace_certificate),
                trace_certificate,
                ranked_digest: evidence_digest(b"ranked", &ranked_certificate),
                ranked_certificate,
            });
        }
        reports.push(report);

        // Checked evaluation feeds the independently established closure
        // forward, after comparing it tuple-wise to producer rows. Closure-only
        // evaluation reads the producer rows directly and is reserved for
        // opt-in cold projection whose source replay uses checked evaluation.
        for (id, record) in rir.relations().iter().enumerate() {
            if !derived[id] {
                continue;
            }
            let index = index_of[id];
            let width = usize::from(record.arity).max(1);
            let rows = if let Some(checked) = &checked {
                let mut checked_rows = checked[index as usize].clone();
                dedup_rows(&mut checked_rows, width);
                let mut reported = demand.rows(&space, index)?.to_vec();
                dedup_rows(&mut reported, width);
                if checked_rows != reported {
                    return Err(checker_disagreement(
                        layer,
                        index,
                        &readout.relations[id].name,
                        &reported,
                        &checked_rows,
                        width,
                    ));
                }
                checked_rows
            } else {
                let mut rows = demand.rows(&space, index)?.to_vec();
                dedup_rows(&mut rows, width);
                rows
            };
            closure[id] = rows;
        }
        if BENCHMARK {
            let control = benchmark.as_mut().expect("benchmark control");
            if control.export_layers && control.stages.export_complete {
                let export_started = Instant::now();
                let checked = checked.as_ref().expect("checked benchmark closure");
                let exported =
                    write_layer_expected(control.directory, layer, &prepared_relations, checked);
                control.stages.export_ns = control
                    .stages
                    .export_ns
                    .saturating_add(elapsed_ns(export_started));
                match exported {
                    Ok(()) => {}
                    Err(LayerExportError::Unsupported(refusal)) => {
                        control.stages.export_complete = false;
                        control.stages.export_refusal = Some(refusal);
                    }
                    Err(LayerExportError::Io(error)) => {
                        control.stages.export_complete = false;
                        control.stages.export_error = Some(error.to_string());
                    }
                }
            }
            control.stages.layers.push(layer_stages);
        }
    }

    if EVIDENCE {
        let capture = evidence.ok_or(Error::EvidenceInvariant {
            layer: 0,
            field: EvidenceField::ExternalSeed,
        })?;
        let layer_zero = capture.layers.first().ok_or(Error::EvidenceInvariant {
            layer: 0,
            field: EvidenceField::PreparedSource,
        })?;
        for seed in &mut capture.external_seeds {
            let input = layer_zero
                .input_digests
                .iter()
                .find(|input| input.relation == seed.prepared_relation)
                .ok_or(Error::EvidenceInvariant {
                    layer: 0,
                    field: EvidenceField::ExternalSeed,
                })?;
            if input.arity != seed.arity {
                return Err(Error::EvidenceInvariant {
                    layer: 0,
                    field: EvidenceField::ExternalSeed,
                });
            }
            seed.rows = input.rows;
            seed.digest = input.digest;
        }
    }

    Ok(Stratified {
        readout,
        layers,
        complements,
        filters,
        aggregates,
        dictionary: dictionary.len(),
        dictionary_base: dictionary.base,
        reports,
        closure,
        filter_facts,
        aggregate_facts,
        complement_facts,
        complement_bytes,
    })
}

fn elapsed_ns(started: Instant) -> u64 {
    started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
}

struct CountingHasher {
    bytes: u64,
    hash: Sha256,
}

impl CountingHasher {
    fn new() -> Self {
        Self {
            bytes: 0,
            hash: Sha256::new(),
        }
    }

    fn finish(self) -> (u64, [u8; 32]) {
        (self.bytes, self.hash.finalize().into())
    }
}

impl Write for CountingHasher {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.bytes = self.bytes.saturating_add(buffer.len() as u64);
        self.hash.update(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn encoded_digest(value: &impl serde::Serialize) -> (u64, [u8; 32]) {
    let mut sink = CountingHasher::new();
    serde_json::to_writer(&mut sink, value).expect("JSON serialization into a counting sink");
    sink.finish()
}

#[derive(Debug)]
enum LayerExportError {
    Unsupported(LayerExportRefusal),
    Io(io::Error),
}

impl From<io::Error> for LayerExportError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

fn export_refusal(
    layer: u32,
    kind: &'static str,
    relation: Option<u32>,
    rule: Option<u32>,
    value: Option<u32>,
) -> LayerExportError {
    LayerExportError::Unsupported(LayerExportRefusal {
        layer,
        kind,
        relation,
        rule,
        value,
    })
}

fn validate_export_source(layer: u32, source: &PreparedSource<'_>) -> Result<(), LayerExportError> {
    if source.relations.len() != source.facts.len() {
        return Err(export_refusal(
            layer,
            "relation_fact_count",
            None,
            None,
            None,
        ));
    }
    if source.relations.len() > u32::MAX as usize || source.rules.len() > u32::MAX as usize {
        return Err(export_refusal(layer, "numeric_id_range", None, None, None));
    }
    for (relation_index, (relation, facts)) in source.relations.iter().zip(source.facts).enumerate()
    {
        let id = relation_index as u32;
        if relation.arity == 0 {
            return Err(export_refusal(
                layer,
                "nullary_relation",
                Some(id),
                None,
                None,
            ));
        }
        let width = usize::from(relation.arity);
        if facts.len() % width != 0 {
            return Err(export_refusal(layer, "fact_shape", Some(id), None, None));
        }
        if let Some(&value) = facts.iter().find(|&&value| value > i32::MAX as u32) {
            return Err(export_refusal(
                layer,
                "value_out_of_souffle_range",
                Some(id),
                None,
                Some(value),
            ));
        }
    }
    for (rule_index, rule) in source.rules.iter().enumerate() {
        let rule_id = rule_index as u32;
        if rule.body.is_empty() {
            return Err(export_refusal(
                layer,
                "empty_rule_body",
                None,
                Some(rule_id),
                None,
            ));
        }
        let Some(head_relation) = source.relations.get(rule.head.relation as usize) else {
            return Err(export_refusal(
                layer,
                "rule_relation_index",
                None,
                Some(rule_id),
                None,
            ));
        };
        if rule.head.slots.len() != usize::from(head_relation.arity) {
            return Err(export_refusal(
                layer,
                "rule_head_shape",
                None,
                Some(rule_id),
                None,
            ));
        }
        let mut seen = [false; 256];
        let mut next_variable = 0u16;
        for atom in rule.body {
            let Some(relation) = source.relations.get(atom.relation as usize) else {
                return Err(export_refusal(
                    layer,
                    "rule_relation_index",
                    None,
                    Some(rule_id),
                    None,
                ));
            };
            if atom.slots.len() != usize::from(relation.arity) {
                return Err(export_refusal(
                    layer,
                    "rule_body_shape",
                    None,
                    Some(rule_id),
                    None,
                ));
            }
            for slot in atom.slots {
                match *slot {
                    Slot::Constant(value) if value > i32::MAX as u32 => {
                        return Err(export_refusal(
                            layer,
                            "value_out_of_souffle_range",
                            Some(atom.relation),
                            Some(rule_id),
                            Some(value),
                        ));
                    }
                    Slot::Constant(_) => {}
                    Slot::Variable(variable) => {
                        let at = usize::from(variable);
                        if at >= usize::from(rule.variables) {
                            return Err(export_refusal(
                                layer,
                                "variable_slot_range",
                                Some(atom.relation),
                                Some(rule_id),
                                Some(u32::from(variable)),
                            ));
                        }
                        if !seen[at] {
                            if u16::from(variable) != next_variable {
                                return Err(export_refusal(
                                    layer,
                                    "noncanonical_variable_slot",
                                    Some(atom.relation),
                                    Some(rule_id),
                                    Some(u32::from(variable)),
                                ));
                            }
                            seen[at] = true;
                            next_variable += 1;
                        }
                    }
                }
            }
        }
        if next_variable != u16::from(rule.variables) {
            return Err(export_refusal(
                layer,
                "variable_count",
                None,
                Some(rule_id),
                None,
            ));
        }
        for slot in rule.head.slots {
            match *slot {
                Slot::Constant(value) if value > i32::MAX as u32 => {
                    return Err(export_refusal(
                        layer,
                        "value_out_of_souffle_range",
                        Some(rule.head.relation),
                        Some(rule_id),
                        Some(value),
                    ));
                }
                Slot::Constant(_) => {}
                Slot::Variable(variable)
                    if usize::from(variable) >= usize::from(rule.variables)
                        || !seen[usize::from(variable)] =>
                {
                    return Err(export_refusal(
                        layer,
                        "unbound_head_slot",
                        Some(rule.head.relation),
                        Some(rule_id),
                        Some(u32::from(variable)),
                    ));
                }
                Slot::Variable(_) => {}
            }
        }
    }
    Ok(())
}

fn write_atom(writer: &mut impl Write, atom: &PreparedAtom<'_>) -> io::Result<()> {
    write!(writer, "r{}(", atom.relation)?;
    for (column, slot) in atom.slots.iter().enumerate() {
        if column > 0 {
            writer.write_all(b", ")?;
        }
        match slot {
            Slot::Constant(value) => write!(writer, "{value}")?,
            Slot::Variable(variable) => write!(writer, "v{variable}")?,
        }
    }
    writer.write_all(b")")
}

fn write_layer_facts(
    layer_directory: &Path,
    source: &PreparedSource<'_>,
) -> Result<(), LayerExportError> {
    let facts_directory = layer_directory.join("facts");
    std::fs::create_dir(&facts_directory)?;
    for (relation_index, (relation, facts)) in source.relations.iter().zip(source.facts).enumerate()
    {
        if !relation.input && facts.is_empty() {
            continue;
        }
        let path = facts_directory.join(format!("r{relation_index}.facts"));
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        let mut writer = BufWriter::new(file);
        let width = usize::from(relation.arity);
        for tuple in facts.chunks(width) {
            for (column, value) in tuple.iter().enumerate() {
                if column > 0 {
                    writer.write_all(b"\t")?;
                }
                write!(writer, "{value}")?;
            }
            writer.write_all(b"\n")?;
        }
        writer.flush()?;
    }
    Ok(())
}

fn write_prepared_layer(
    directory: &Path,
    layer: u32,
    source: &PreparedSource<'_>,
) -> Result<(), LayerExportError> {
    validate_export_source(layer, source)?;
    let layer_directory = directory.join(format!("layer-{layer:03}"));
    std::fs::create_dir(&layer_directory)?;
    let path = directory.join(format!("layer-{layer:03}.dl"));
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let mut writer = BufWriter::new(file);
    writer.write_all(b"// Numeric positive prepared-source layer v1.\n")?;
    for (relation_index, relation) in source.relations.iter().enumerate() {
        write!(writer, ".decl r{relation_index}(")?;
        for column in 0..usize::from(relation.arity) {
            if column > 0 {
                writer.write_all(b", ")?;
            }
            write!(writer, "c{column}:number")?;
        }
        writer.write_all(b")\n")?;
    }
    for (relation_index, relation) in source.relations.iter().enumerate() {
        if relation.input || !source.facts[relation_index].is_empty() {
            writeln!(writer, ".input r{relation_index}")?;
        }
        writeln!(writer, ".output r{relation_index}")?;
    }
    for (rule_index, rule) in source.rules.iter().enumerate() {
        writeln!(writer, "// rule {rule_index}")?;
        write_atom(&mut writer, &rule.head)?;
        writer.write_all(b" :- ")?;
        for (position, atom) in rule.body.iter().enumerate() {
            if position > 0 {
                writer.write_all(b", ")?;
            }
            write_atom(&mut writer, atom)?;
        }
        writer.write_all(b".\n")?;
    }
    writer.flush()?;
    write_layer_facts(&layer_directory, source)
}

fn write_layer_expected(
    directory: &Path,
    layer: u32,
    relations: &[PreparedRelation<'_>],
    checked: &[Vec<u32>],
) -> Result<(), LayerExportError> {
    if relations.len() != checked.len() {
        return Err(export_refusal(
            layer,
            "checked_relation_count",
            None,
            None,
            None,
        ));
    }
    let path = directory
        .join(format!("layer-{layer:03}"))
        .join("expected.tsv");
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let mut writer = BufWriter::new(file);
    for (relation_index, (relation, rows)) in relations.iter().zip(checked).enumerate() {
        if relation.arity == 0 {
            return Err(export_refusal(
                layer,
                "nullary_relation",
                Some(relation_index as u32),
                None,
                None,
            ));
        }
        let width = usize::from(relation.arity);
        if !rows.len().is_multiple_of(width) {
            return Err(export_refusal(
                layer,
                "checked_tuple_shape",
                Some(relation_index as u32),
                None,
                None,
            ));
        }
        for tuple in rows.chunks(width) {
            if let Some(&value) = tuple.iter().find(|&&value| value > i32::MAX as u32) {
                return Err(export_refusal(
                    layer,
                    "value_out_of_souffle_range",
                    Some(relation_index as u32),
                    None,
                    Some(value),
                ));
            }
            write!(writer, "{relation_index}")?;
            for value in tuple {
                write!(writer, "\t{value}")?;
            }
            writer.write_all(b"\n")?;
        }
    }
    writer.flush()?;
    Ok(())
}

#[cfg(test)]
mod weighted_seed_tests;

#[cfg(test)]
mod refusal_attribution_tests;

#[cfg(test)]
mod benchmark_export_tests;

#[cfg(test)]
mod transferable_producer_tests;
