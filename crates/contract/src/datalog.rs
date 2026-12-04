//! Admission of positive Datalog over the Boolean carrier for demand-driven
//! evaluation.
//!
//! The grounded rule contract (`rule_contract::ground`) materializes every
//! product of every rule before evaluation, so its work is the full product
//! space. This module admits programs in the same `Program` wire format
//! without grounding: it resolves relation names, checks arities, constants
//! and variable use, and numbers the variables of each rule, producing a
//! structural description that both the demand-driven evaluator and the
//! independent derivation checker consume. Nothing here evaluates anything.
//!
//! # Two languages, one wire format
//!
//! The grounded language and the Datalog language admitted here differ in
//! their budgets, their carriers and the body lengths they accept, so a
//! program names its language in its `schema` field and each admission door
//! accepts exactly one value: `rule_contract::SCHEMA` for `ground`,
//! [`DATALOG_SCHEMA`] for [`admit`]. Every other value, including another
//! version of either, is `Error::Schema` at both doors, and neither door falls
//! back to the other. The source identity is tagged with the language's
//! schema, so the same rules and facts under the two schemas are two sources
//! with two identities.
//!
//! Admitted: positive rules with one to [`MAX_BODY`] body atoms, constants,
//! equality joins through repeated variables, facts on any relation, and the
//! Boolean carrier only. Rejected at admission, never accepted silently: any
//! other carrier (`Error::Schema`), bodies longer than [`MAX_BODY`] atoms,
//! declared symmetries, unbound head variables and non-canonical facts.
//! Negation, aggregation and stratification have no representation in the wire
//! format and therefore cannot be admitted.
//!
//! # Two source forms, one admitted form
//!
//! [`admit`] takes the serialized wire `Program`: relations, atoms and facts
//! named by owned strings, with the source identity hashed over the canonical
//! JSON ([`wire_identity`]). [`admit_prepared`] takes a [`PreparedSource`], in which relations are
//! already resolved to indices, every atom argument is already a [`Slot`], and
//! a relation's initial tuples arrive as one flat `&[u32]` of stride its arity.
//! A producer that already holds its program in resolved form — a compiler
//! back end, for instance — hands it over without building one owned `Fact` per
//! tuple and without a serialization step whose byte count then bounds how many
//! tuples it may hand over.
//!
//! The two forms produce the same [`Admitted`] and evaluate to the same least
//! model, and both budgets and every rejection are the same through the same
//! [`Error`] values. They do **not** produce the same source identity, and they
//! are not meant to: the prepared identity is hashed over a canonical binary
//! encoding of the prepared source under its own domain separation tag, so a
//! certificate of a prepared source binds to the prepared source and a
//! certificate of a wire program binds to the wire program. `MAX_BYTES` caps
//! byte input accepted by `rule_contract::decode_program`; it is not an
//! admission limit for an already decoded wire `Program`.
//!
//! # The prepared encoding
//!
//! A prepared source has a canonical binary encoding, and its identity is
//! `SHA-256(PREPARED_SCHEMA ‖ 0x00 ‖ encoding)`. [`admit_prepared`] streams that
//! encoding into the hash without ever holding it, and
//! [`admit_prepared_facts`] does the same without building a record per fact,
//! borrowing every relation whose tuples arrive already sorted and distinct;
//! [`encode_prepared`] writes
//! the same bytes into a buffer, and [`decode_prepared`] admits them again, so
//! a party that holds only the bytes recomputes the identity with
//! [`prepared_identity`] and re-admits the source for itself. Every integer is
//! little-endian; a word is a `u32` and a byte a `u8`:
//!
//! ```text
//! encoding := word domain, word relation_count, relation * relation_count,
//!             word rule_count, rule * rule_count, facts * relation_count
//! relation := word name_len, the name's bytes, byte arity, byte input (0 or 1)
//! rule     := byte variables, byte body_len, atom (the head), atom * body_len
//! atom     := word relation, byte slot_count, slot * slot_count
//! slot     := byte 0, word constant | byte 1, word variable
//! facts    := word count, word * (count * arity)
//! ```
//!
//! The encoding is a function of the admitted form rather than of what a
//! producer handed over: each relation's tuples are written sorted and
//! distinct, which is the order admission leaves them in, and variables carry
//! the canonical numbering admission enforces. An encoding is canonical when
//! it is exactly the one admission would write for the source it describes,
//! and the decoder accepts nothing else, so decoding then encoding is the
//! identity on bytes and one source has one encoding.
//!
//! [`SourceForm`] names the two forms by what a checker re-admits: the wire
//! program through [`admit`], or the prepared encoding through
//! [`decode_prepared`].
//!
//! ## Refusal data
//!
//! Datalog admission, prepared encoding and decoding attach structured data
//! to [`Error::DatalogBudget`], [`Error::DatalogSource`] and
//! [`Error::DatalogBinding`]. The payloads are plain records: budget values
//! use [`BudgetRefusal`], malformed sources use [`SourceRefusal`] with typed
//! [`SourceObject`] and [`SourceRequirement`] values, and identity failures
//! use [`BindingRefusal`]. Grounded rule admission continues to use the
//! legacy payload-free error variants.

use crate::rule_contract::{self, Carrier, Error, Program, Term};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// Kind of resource condition that rejected Datalog admission, evaluation,
/// workspace setup, or prepared encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetBound {
    Domain,
    RelationCount,
    RuleCount,
    Variables,
    PreparedBytes,
    MaxRows,
    WorkspaceBytes,
    Reservation,
    Rounds,
}

/// The source object whose measured value was subject to a budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetObject {
    Program,
    Relations,
    Rules,
    Rule { index: u32 },
    Relation { index: u32 },
    Evaluation,
    Workspace,
    PreparedSource,
    PreparedEncoding,
}

/// Unit of the observed value and of the limit when the limit is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetUnit {
    Values,
    Items,
    Bytes,
    Rows,
    Rounds,
}

/// Caller control that can change a runtime refusal, when one exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetKnob {
    MaxRows,
}

/// Plain data describing a Datalog budget or capacity refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BudgetRefusal {
    /// The independently meaningful ceiling that rejected the source.
    pub bound: BudgetBound,
    /// Program component whose measured value was compared with the ceiling.
    pub object: BudgetObject,
    /// Comparison threshold in `unit`: the maximum for upper bounds and the
    /// required minimum for the positive domain and nonzero `MaxRows` bounds.
    /// `None` means the
    /// operating system refused a reservation without exposing a limit.
    pub limit: Option<u64>,
    /// Actual or projected value, in `unit`.
    pub observed: u64,
    /// Unit of `observed` and of `limit`, when `limit` is known.
    pub unit: BudgetUnit,
    /// Evaluation round in which a runtime refusal occurred, if applicable.
    pub round: Option<u32>,
    /// Caller-controlled setting that can move this refusal, if any.
    pub knob: Option<BudgetKnob>,
}

/// Location of an atom within a rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtomPosition {
    Head,
    Body { index: u32 },
}

/// Object in a malformed Datalog source, with source indices where available.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceObject {
    Program,
    Relation {
        index: u32,
    },
    Rule {
        index: u32,
    },
    Atom {
        rule_index: u32,
        position: AtomPosition,
    },
    Fact {
        index: u32,
    },
    PreparedSource,
    PreparedRelation {
        index: u32,
    },
    PreparedRule {
        index: u32,
    },
    PreparedAtom {
        rule_index: u32,
        position: AtomPosition,
    },
    PreparedFactRelation {
        index: u32,
    },
    PreparedFact {
        relation_index: u32,
        row_index: u32,
    },
    PreparedFactRecord {
        index: u32,
        relation_index: u32,
    },
    PreparedEncoding,
}

/// Failed structural requirement for a Datalog source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceRequirement {
    NonemptyRelations,
    NoSymmetries,
    Identifier,
    NonzeroArity,
    ArityAtMostMax,
    UniqueRelationName,
    NonemptyBody,
    BodyAtMostMax,
    RelationExists,
    ArityMatches,
    ConstantInDomain,
    VariableIdentifier,
    VariableIndexInRange,
    CanonicalVariableNumbering,
    VariableBoundByBody,
    HeadNotInput,
    FactArityMatches,
    FactValuesInDomain,
    CanonicalBooleanCost,
    FactStrideMatches,
    FactCountMatchesRecords,
    FactRelationOrder,
    FactRelationExists,
    FactIndexMatches,
    FactOffsetMatches,
    FactPoolLengthMatches,
    VariableCountMatches,
    FactCountMatchesRelations,
    CanonicalSerialization,
}

/// Plain data locating a malformed Datalog source and the failed requirement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceRefusal {
    /// Source component that failed validation, with source-order indices.
    pub object: SourceObject,
    /// Structural condition that component did not satisfy.
    pub requirement: SourceRequirement,
}

/// Object whose binding check failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingObject {
    PreparedEncoding,
    AdmittedSource,
    Workspace,
}

/// Reason a prepared source failed a binding check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingReason {
    IdentityMismatch,
    RoundTripMismatch,
    WorkspaceShapeMismatch,
}

/// Plain data describing a Datalog source binding refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindingRefusal {
    /// Value whose binding to its identity was checked.
    pub object: BindingObject,
    /// Identity or decoded-value relation that failed.
    pub reason: BindingReason,
}

/// Plain data describing why a checker's own admission of a Datalog source
/// failed, so a certificate rejection can carry the reason beside its own
/// variants instead of an opaque binding failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionRefusal {
    Budget(BudgetRefusal),
    Source(SourceRefusal),
    Binding(BindingRefusal),
    /// The schema, carrier or stability is not the admitting door's own.
    Schema,
    /// A prepared encoding is not the canonical one.
    Encoding,
    /// An error admission does not itself return; kept so the conversion is
    /// total over [`Error`].
    Other,
}

impl From<Error> for AdmissionRefusal {
    fn from(error: Error) -> Self {
        match error {
            Error::DatalogBudget(refusal) => Self::Budget(refusal),
            Error::DatalogSource(refusal) => Self::Source(refusal),
            Error::DatalogBinding(refusal) => Self::Binding(refusal),
            Error::Schema => Self::Schema,
            Error::Encoding => Self::Encoding,
            _ => Self::Other,
        }
    }
}

fn source_error(object: SourceObject, requirement: SourceRequirement) -> Error {
    Error::DatalogSource(SourceRefusal {
        object,
        requirement,
    })
}

fn budget_error(
    bound: BudgetBound,
    object: BudgetObject,
    limit: u64,
    observed: u64,
    unit: BudgetUnit,
    knob: Option<BudgetKnob>,
) -> Error {
    Error::DatalogBudget(BudgetRefusal {
        bound,
        object,
        limit: Some(limit),
        observed,
        unit,
        round: None,
        knob,
    })
}

fn relation_domain_ceiling<I>(relations: I) -> (u32, u32)
where
    I: IntoIterator<Item = (u32, u8)>,
{
    let mut maximum = (0u8, 0u32);
    for (index, arity) in relations {
        if arity > maximum.0 {
            maximum = (arity, index);
        }
    }
    (max_domain_for_arity(usize::from(maximum.0)), maximum.1)
}

/// The schema of a wire program in the Datalog language, which [`admit`]
/// requires and `rule_contract::ground` refuses. It is also the domain
/// separation tag of the program's source identity, [`wire_identity`].
pub const DATALOG_SCHEMA: &str = "finite-boolean-datalog-rules.v1";

/// The source identity of a Datalog wire program from its canonical
/// serialization (`rule_contract::encode_source`):
/// `SHA-256(DATALOG_SCHEMA ‖ 0x00 ‖ encoding)`. The tag differs from the
/// grounded language's and from [`PREPARED_SCHEMA`], so no grounded program
/// and no prepared source shares an identity with a Datalog wire program.
pub fn wire_identity(encoding: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(DATALOG_SCHEMA.as_bytes());
    hash.update([0u8]);
    hash.update(encoding);
    hash.finalize().into()
}

/// Largest domain cardinality representable by the public `u32` domain field
/// for relations of arity one or two. The full `2^32` distinct values of a
/// `u32` are not expressible as a cardinality.
pub const MAX_DOMAIN: u32 = u32::MAX;
/// Largest admitted relation arity; nullary relations are not admitted.
pub const MAX_ARITY: usize = 4;

/// Largest domain cardinality whose largest packed tuple key fits in `u64`
/// for a relation with `max_arity` columns. The value is a cardinality; tuple
/// values range from zero through one less than it.
///
/// At arity four, `65_536^4` is `2^64`: that count does not fit in `u64`, but
/// the largest key (`2^64 - 1`) does. `universe` therefore saturates at that
/// boundary while tuple packing remains injective.
pub const fn max_domain_for_arity(max_arity: usize) -> u32 {
    match max_arity {
        1 | 2 => u32::MAX,
        3 => 2_642_245,
        4 => 65_536,
        _ => 0,
    }
}
/// Largest number of distinct variables in one rule.
pub const MAX_VARIABLES: usize = 2 * MAX_ARITY;
pub const MAX_RELATIONS: usize = 64;
pub const MAX_RULES: usize = 1024;
/// Largest admitted body length.
///
/// The demand-driven evaluator joins a body of up to four atoms directly, so a
/// producer may also rewrite a longer body into a chain of two-atom rules
/// through auxiliary relations — for the Rel route, the lowering's
/// binarization — but the auxiliaries and their derived tuples are then a
/// policy of the producer rather than a necessity of the contract.
///
/// **[`MAX_VARIABLES`] binds before this does, and for most shapes it binds
/// much earlier.** Four atoms of arity four can mention sixteen distinct
/// variables and a rule holds eight, so a wide four-atom body is refused with
/// `Error::DatalogBudget` on the variable count and not on the body length. The
/// bodies this bound admits in practice are four atoms over relations of arity
/// one to three, or four binary atoms sharing most of their variables — which
/// is the shape a join chain has.
///
/// **The grounded path does not follow this bound and is not meant to.**
/// `rule_contract::ground` materializes each rule as a set of `ProductRule`
/// records, and a product rule is a binary product in the carrier: one output,
/// one left input, one right input. A body of three atoms has no grounded form
/// at all, so the grounded language refuses it with `Error::Source`. The two
/// languages are distinguished by the program's schema (see the module
/// documentation), and a producer that wants a program in both writes it
/// twice, once under each schema, with its bodies at two atoms. The test
/// `a_three_atom_body_is_admitted_here_and_refused_by_the_grounded_path` is that
/// boundary.
pub const MAX_BODY: usize = 4;

/// `domain^arity`, saturating at `u64::MAX` instead of overflowing.
///
/// At arity four's admitted ceiling (`domain = 65_536`) this is exactly
/// `2^64`, one above what a `u64` holds. Nothing needs the exact value there —
/// a universe that large is addressed sparsely, from the rows a relation holds
/// and not from its tuple space — and every consumer either compares it
/// against a ceiling or divides it into a bitmap it will not allocate.
///
/// Admission does not bound the universe. The evaluator and both checkers
/// choose a direct or a sparse representation from the universe and the rows a
/// relation can hold, so the universe bounds a representation rather than a
/// program: a binary relation at its largest representable cardinality, or a
/// ternary relation at its arity-specific ceiling, is admitted and addressed
/// from its rows.
pub fn universe(domain: u32, arity: u8) -> u64 {
    u64::from(domain)
        .checked_pow(u32::from(arity))
        .unwrap_or(u64::MAX)
}

/// One argument position of an atom after variable numbering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Constant(u32),
    Variable(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AtomRef {
    pub relation: u32,
    pub slots: Vec<Slot>,
}

/// A rule with variables numbered by first occurrence in body order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmittedRule {
    pub head: AtomRef,
    pub body: Vec<AtomRef>,
    pub variables: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmittedRelation {
    pub name: String,
    pub arity: u8,
    pub input: bool,
    /// `domain^arity`.
    pub universe: u64,
}

/// A present fact: the first source fact with cost one at its tuple. The tuple
/// itself lives in [`Admitted::tuples`], so a fact record is plain data of a
/// fixed width and admitting a million of them is one allocation rather than a
/// million.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct AdmittedFact {
    /// Offset of the tuple in [`Admitted::tuples`]; its length is the
    /// relation's arity.
    pub offset: u32,
    pub relation: u32,
    /// Index into `Program::facts` on the wire path, and the fact's own
    /// position in the canonical fact order on the prepared path.
    pub index: u32,
}
const _: () = assert!(std::mem::size_of::<AdmittedFact>() == 12);

/// Admitted source state exposes read-only views after validation.
///
/// ```compile_fail,E0616
/// use ergodis_contract::datalog::Admitted;
/// fn edit(source: &mut Admitted) { source.domain = 0; }
/// ```
///
/// ```compile_fail,E0594
/// use ergodis_contract::datalog::Admitted;
/// fn edit(source: &mut Admitted) { source.relations()[0].arity = 0; }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Admitted {
    domain: u32,
    relations: Vec<AdmittedRelation>,
    rules: Vec<AdmittedRule>,
    /// Deduplicated present facts in source order.
    facts: Vec<AdmittedFact>,
    /// Every present fact's tuple, concatenated in `facts` order.
    tuples: Vec<u32>,
    /// Facts the source declares, which a certificate binds to. On the wire
    /// path that is `Program::facts.len()`, duplicates and absent facts
    /// included; on the prepared path the source's facts are exactly the
    /// present deduplicated ones, so it is `facts.len()`.
    fact_count: u32,
    source_id: [u8; 32],
}

/// Raw admitted fields available only to explicit test builds.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub struct AdmittedParts {
    pub domain: u32,
    pub relations: Vec<AdmittedRelation>,
    pub rules: Vec<AdmittedRule>,
    pub facts: Vec<AdmittedFact>,
    pub tuples: Vec<u32>,
    pub fact_count: u32,
    pub source_id: [u8; 32],
}

impl Admitted {
    #[inline]
    pub fn domain(&self) -> u32 {
        self.domain
    }

    #[inline]
    pub fn relations(&self) -> &[AdmittedRelation] {
        &self.relations
    }

    #[inline]
    pub fn rules(&self) -> &[AdmittedRule] {
        &self.rules
    }

    #[inline]
    pub fn facts(&self) -> &[AdmittedFact] {
        &self.facts
    }

    #[inline]
    pub fn tuples(&self) -> &[u32] {
        &self.tuples
    }

    #[inline]
    pub fn fact_count(&self) -> u32 {
        self.fact_count
    }

    #[inline]
    pub fn source_id(&self) -> [u8; 32] {
        self.source_id
    }

    /// Construct raw state for negative tests; no admission or binding is checked.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn from_parts_unchecked(parts: AdmittedParts) -> Self {
        Self {
            domain: parts.domain,
            relations: parts.relations,
            rules: parts.rules,
            facts: parts.facts,
            tuples: parts.tuples,
            fact_count: parts.fact_count,
            source_id: parts.source_id,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn into_parts(self) -> AdmittedParts {
        AdmittedParts {
            domain: self.domain,
            relations: self.relations,
            rules: self.rules,
            facts: self.facts,
            tuples: self.tuples,
            fact_count: self.fact_count,
            source_id: self.source_id,
        }
    }

    /// Pack a tuple of the relation as a mixed-radix key below its universe.
    /// Both Datalog checkers call this once per admitted fact and once per
    /// listed tuple in their load passes, across the package boundary, where
    /// the compiler's own cross-package heuristic leaves it out of line.
    #[inline]
    pub fn pack(&self, tuple: &[u32]) -> u64 {
        tuple.iter().fold(0u64, |key, &value| {
            key * u64::from(self.domain) + u64::from(value)
        })
    }

    /// The tuple of a present fact. Both Datalog checkers call this once per
    /// listed tuple in their load passes, across the package boundary, where
    /// the compiler's own cross-package heuristic leaves it out of line.
    #[inline]
    pub fn tuple(&self, fact: &AdmittedFact) -> &[u32] {
        let arity = usize::from(self.relations[fact.relation as usize].arity);
        let start = fact.offset as usize;
        &self.tuples[start..start + arity]
    }
}

/// Admit a Datalog wire program for demand-driven evaluation. The program's
/// schema must be [`DATALOG_SCHEMA`] and its carrier Boolean, else
/// `Error::Schema`; its source identity is [`wire_identity`] over its
/// canonical serialization.
pub fn admit(program: &Program) -> Result<Admitted, Error> {
    if Carrier::from_declaration(&program.semiring) != Some(Carrier::Boolean)
        || program.schema != DATALOG_SCHEMA
        || program.stability != 0
    {
        return Err(Error::Schema);
    }
    if program.domain == 0 {
        return Err(budget_error(
            BudgetBound::Domain,
            BudgetObject::Program,
            1,
            0,
            BudgetUnit::Values,
            None,
        ));
    }
    if program.relations.is_empty() {
        return Err(source_error(
            SourceObject::Program,
            SourceRequirement::NonemptyRelations,
        ));
    }
    if !program.symmetries.is_empty() {
        return Err(source_error(
            SourceObject::Program,
            SourceRequirement::NoSymmetries,
        ));
    }
    if program.relations.len() > MAX_RELATIONS {
        return Err(budget_error(
            BudgetBound::RelationCount,
            BudgetObject::Relations,
            MAX_RELATIONS as u64,
            program.relations.len() as u64,
            BudgetUnit::Items,
            None,
        ));
    }
    if program.rules.len() > MAX_RULES {
        return Err(budget_error(
            BudgetBound::RuleCount,
            BudgetObject::Rules,
            MAX_RULES as u64,
            program.rules.len() as u64,
            BudgetUnit::Items,
            None,
        ));
    }
    let domain = program.domain;
    let mut names = BTreeMap::new();
    let mut relations = Vec::with_capacity(program.relations.len());
    for (index, relation) in program.relations.iter().enumerate() {
        let object = SourceObject::Relation {
            index: index as u32,
        };
        if !rule_contract::is_identifier(&relation.name) {
            return Err(source_error(object, SourceRequirement::Identifier));
        }
        if relation.arity == 0 {
            return Err(source_error(object, SourceRequirement::NonzeroArity));
        }
        if usize::from(relation.arity) > MAX_ARITY {
            return Err(source_error(object, SourceRequirement::ArityAtMostMax));
        }
        if names.insert(relation.name.as_str(), index as u32).is_some() {
            return Err(source_error(object, SourceRequirement::UniqueRelationName));
        }
        relations.push(AdmittedRelation {
            name: relation.name.clone(),
            arity: relation.arity,
            input: relation.input,
            universe: universe(domain, relation.arity),
        });
    }
    let (domain_limit, relation_index) = relation_domain_ceiling(
        relations
            .iter()
            .enumerate()
            .map(|(index, relation)| (index as u32, relation.arity)),
    );
    if domain > domain_limit {
        return Err(budget_error(
            BudgetBound::Domain,
            BudgetObject::Relation {
                index: relation_index,
            },
            domain_limit as u64,
            domain as u64,
            BudgetUnit::Values,
            None,
        ));
    }
    let mut rules = Vec::with_capacity(program.rules.len());
    for (rule_index, rule) in program.rules.iter().enumerate() {
        if rule.body.is_empty() || rule.body.len() > MAX_BODY {
            return Err(source_error(
                SourceObject::Rule {
                    index: rule_index as u32,
                },
                if rule.body.is_empty() {
                    SourceRequirement::NonemptyBody
                } else {
                    SourceRequirement::BodyAtMostMax
                },
            ));
        }
        let mut variables: Vec<String> = Vec::new();
        let mut resolve = |atom: &rule_contract::Atom,
                           bind: bool,
                           position: AtomPosition|
         -> Result<AtomRef, Error> {
            let object = SourceObject::Atom {
                rule_index: rule_index as u32,
                position,
            };
            let &relation = names
                .get(atom.relation.as_str())
                .ok_or_else(|| source_error(object, SourceRequirement::RelationExists))?;
            let arity = relations[relation as usize].arity;
            if atom.terms.len() != usize::from(arity) {
                return Err(source_error(object, SourceRequirement::ArityMatches));
            }
            let mut slots = Vec::with_capacity(atom.terms.len());
            for term in &atom.terms {
                slots.push(match term {
                    Term::Constant(value) => {
                        if *value >= domain {
                            return Err(source_error(object, SourceRequirement::ConstantInDomain));
                        }
                        Slot::Constant(*value)
                    }
                    Term::Variable(name) => {
                        if !rule_contract::is_identifier(name) {
                            return Err(source_error(
                                object,
                                SourceRequirement::VariableIdentifier,
                            ));
                        }
                        let position = match variables.iter().position(|v| v == name) {
                            Some(position) => position,
                            None if bind => {
                                if variables.len() == MAX_VARIABLES {
                                    return Err(budget_error(
                                        BudgetBound::Variables,
                                        BudgetObject::Rule {
                                            index: rule_index as u32,
                                        },
                                        MAX_VARIABLES as u64,
                                        (variables.len() + 1) as u64,
                                        BudgetUnit::Items,
                                        None,
                                    ));
                                }
                                variables.push(name.clone());
                                variables.len() - 1
                            }
                            None => {
                                return Err(source_error(
                                    object,
                                    SourceRequirement::VariableBoundByBody,
                                ))
                            }
                        };
                        Slot::Variable(position as u8)
                    }
                });
            }
            Ok(AtomRef { relation, slots })
        };
        let body = rule
            .body
            .iter()
            .enumerate()
            .map(|(index, atom)| {
                resolve(
                    atom,
                    true,
                    AtomPosition::Body {
                        index: index as u32,
                    },
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let head = resolve(&rule.head, false, AtomPosition::Head)?;
        if relations[head.relation as usize].input {
            return Err(source_error(
                SourceObject::Atom {
                    rule_index: rule_index as u32,
                    position: AtomPosition::Head,
                },
                SourceRequirement::HeadNotInput,
            ));
        }
        rules.push(AdmittedRule {
            head,
            body,
            variables: variables.len() as u8,
        });
    }
    let mut facts = Vec::new();
    let mut tuples = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (index, fact) in program.facts.iter().enumerate() {
        if !Carrier::Boolean.canonical(fact.cost) {
            return Err(source_error(
                SourceObject::Fact {
                    index: index as u32,
                },
                SourceRequirement::CanonicalBooleanCost,
            ));
        }
        let object = SourceObject::Fact {
            index: index as u32,
        };
        let &relation = names
            .get(fact.relation.as_str())
            .ok_or_else(|| source_error(object, SourceRequirement::RelationExists))?;
        let arity = relations[relation as usize].arity;
        if fact.tuple.len() != usize::from(arity) || fact.tuple.iter().any(|&v| v >= domain) {
            return Err(source_error(
                object,
                if fact.tuple.len() != usize::from(arity) {
                    SourceRequirement::FactArityMatches
                } else {
                    SourceRequirement::FactValuesInDomain
                },
            ));
        }
        if fact.cost == 0 {
            continue;
        }
        let key = fact.tuple.iter().fold(0u64, |key, &value| {
            key * u64::from(domain) + u64::from(value)
        });
        if seen.insert((relation, key)) {
            let offset = u32::try_from(tuples.len()).map_err(|_| {
                budget_error(
                    BudgetBound::MaxRows,
                    BudgetObject::Program,
                    u32::MAX as u64,
                    tuples.len() as u64,
                    BudgetUnit::Values,
                    None,
                )
            })?;
            let fact_index = u32::try_from(index).map_err(|_| {
                budget_error(
                    BudgetBound::MaxRows,
                    BudgetObject::Program,
                    u32::MAX as u64,
                    index as u64,
                    BudgetUnit::Items,
                    None,
                )
            })?;
            facts.push(AdmittedFact {
                offset,
                relation,
                index: fact_index,
            });
            tuples.extend_from_slice(&fact.tuple);
        }
    }
    let fact_count = u32::try_from(program.facts.len()).map_err(|_| {
        budget_error(
            BudgetBound::MaxRows,
            BudgetObject::Program,
            u32::MAX as u64,
            program.facts.len() as u64,
            BudgetUnit::Items,
            None,
        )
    })?;
    let encoding = rule_contract::encode_source(program).map_err(|_| {
        source_error(
            SourceObject::Program,
            SourceRequirement::CanonicalSerialization,
        )
    })?;
    let source_id = wire_identity(&encoding);
    Ok(Admitted {
        domain,
        relations,
        rules,
        facts,
        tuples,
        fact_count,
        source_id,
    })
}

/// The domain separation tag of a prepared source's identity. It is neither
/// wire schema, `rule_contract::SCHEMA` or [`DATALOG_SCHEMA`], which tag the
/// wire identities, so a prepared source and a wire program can never hash to
/// one identity however their fields line up. It is not a wire schema either:
/// a program that declares it is refused by both wire doors.
pub const PREPARED_SCHEMA: &str = "finite-boolean-prepared-rules.v1";

/// One relation of a [`PreparedSource`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreparedRelation<'a> {
    pub name: &'a str,
    pub arity: u8,
    pub input: bool,
}

/// One atom of a prepared rule, already resolved: the relation's index into the
/// source's relations, and one [`Slot`] per argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreparedAtom<'a> {
    pub relation: u32,
    pub slots: &'a [Slot],
}

/// One rule of a [`PreparedSource`].
///
/// `variables` is the rule's distinct variable count, and the numbering must be
/// the canonical one: variables are numbered from zero by first occurrence in
/// body order, then head order. That is the numbering [`admit`] derives from
/// the wire form, so a rule prepared from the same source in either form has
/// the same [`AdmittedRule`], and it makes the rule's identity a function of
/// the rule rather than of the producer's variable names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreparedRule<'a> {
    pub head: PreparedAtom<'a>,
    pub body: &'a [PreparedAtom<'a>],
    pub variables: u8,
}

/// A source in the form the demand-driven evaluator prepares from: relations
/// resolved to indices, atoms resolved to slots, and each relation's initial
/// tuples as one flat slice of stride its arity.
///
/// `facts` has one entry per relation, in relation order. A relation with no
/// initial tuples carries an empty slice. Tuples need not be sorted and need
/// not be distinct: admission sorts and deduplicates them, and the source
/// identity is taken over the resulting set, so a producer that emits the same
/// tuples in another order prepares the same source.
#[derive(Clone, Copy, Debug)]
pub struct PreparedSource<'a> {
    pub domain: u32,
    pub relations: &'a [PreparedRelation<'a>],
    pub rules: &'a [PreparedRule<'a>],
    pub facts: &'a [&'a [u32]],
}

/// Largest prepared encoding [`decode_prepared`] reads and [`encode_prepared`]
/// writes, in bytes.
///
/// The prepared form has no byte budget of its own and [`admit_prepared`]
/// takes any number of facts, so a source can be admitted in process whose
/// encoding exceeds this; such a source is not encodable, and
/// [`encode_prepared`] refuses it rather than writing bytes the decoder would
/// refuse. The bound admits some 268 million tuple values.
///
/// A decode holds, per tuple, the input, the parsed rows and the admitted
/// tuples (each one times the input) and the admitted fact record (twelve
/// bytes, one and a half times the input for a binary relation and three
/// times for a unary one). The decoder admits only fact lists already sorted
/// and distinct, so admission borrows the parsed rows and sorts nothing; the
/// re-encoding is built after the parsed rows are released. Its peak is
/// therefore about four and a half times the input for binary relations and
/// up to about six times for unary ones: some five to six gibibytes at the
/// bound, before a checker allocates anything. A caller that cannot afford
/// that refuses a large input before decoding it.
pub const MAX_PREPARED_BYTES: usize = 1 << 30;

/// Where the canonical encoding of a prepared source is written: into SHA-256
/// as it is produced, or into a buffer. [`write_encoding`] is generic over it,
/// so each destination gets its own monomorphized copy of the one traversal.
trait Sink {
    fn byte(&mut self, value: u8);
    fn word(&mut self, value: u32);
    fn bytes(&mut self, values: &[u8]);
    /// A run of words, each little-endian: the same bytes as one `word` per
    /// value, written in bulk.
    fn words(&mut self, values: &[u32]);
}

/// Bytes of the staging window in front of SHA-256.
const WINDOW: usize = 4096;

/// A fixed staging window in front of SHA-256, so that the canonical encoding
/// of a prepared source is hashed as it is produced instead of being built and
/// then hashed. The window is a stack array of a few pages; nothing the size of
/// the encoding is ever held.
struct Streaming {
    hash: Sha256,
    window: [u8; WINDOW],
    filled: usize,
}

impl Sink for Streaming {
    #[inline]
    fn byte(&mut self, value: u8) {
        if self.filled == self.window.len() {
            self.flush();
        }
        self.window[self.filled] = value;
        self.filled += 1;
    }
    #[inline]
    fn word(&mut self, value: u32) {
        for byte in value.to_le_bytes() {
            self.byte(byte);
        }
    }
    #[inline]
    fn bytes(&mut self, values: &[u8]) {
        for &byte in values {
            self.byte(byte);
        }
    }
    /// The fact pool is most of an encoding, so it is staged a window at a
    /// time: whole words into the window's free space, one hash update per
    /// full window, rather than a bounds test and a store per byte.
    fn words(&mut self, values: &[u32]) {
        let mut rest = values;
        while !rest.is_empty() {
            if WINDOW - self.filled < 4 {
                // The window ends inside a word only after an odd number of
                // single bytes; finish it a byte at a time.
                self.word(rest[0]);
                rest = &rest[1..];
                continue;
            }
            let take = ((WINDOW - self.filled) / 4).min(rest.len());
            let staged = &mut self.window[self.filled..self.filled + 4 * take];
            for (slot, &value) in staged.chunks_exact_mut(4).zip(&rest[..take]) {
                slot.copy_from_slice(&value.to_le_bytes());
            }
            self.filled += 4 * take;
            rest = &rest[take..];
            if self.filled == WINDOW {
                self.flush();
            }
        }
    }
}

/// Exact byte sizing touches only declarations and slice lengths, not facts.
#[derive(Default)]
struct EncodingSize(u64);

impl Sink for EncodingSize {
    fn byte(&mut self, _: u8) {
        self.0 = self.0.saturating_add(1);
    }
    fn word(&mut self, _: u32) {
        self.0 = self.0.saturating_add(4);
    }
    fn bytes(&mut self, values: &[u8]) {
        self.0 = self.0.saturating_add(values.len() as u64);
    }
    fn words(&mut self, values: &[u32]) {
        self.0 = self
            .0
            .saturating_add((values.len() as u64).saturating_mul(4));
    }
}

/// A presized output slice. Reservation and byte-bound checks precede filling.
struct EncodingBuffer<'a> {
    bytes: &'a mut [u8],
    at: usize,
}

fn encoding_storage(length: usize) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(length).map_err(|_| {
        budget_error(
            BudgetBound::Reservation,
            BudgetObject::PreparedEncoding,
            MAX_PREPARED_BYTES as u64,
            length as u64,
            BudgetUnit::Bytes,
            None,
        )
    })?;
    bytes.resize(length, 0);
    Ok(bytes)
}

impl Sink for EncodingBuffer<'_> {
    #[inline]
    fn byte(&mut self, value: u8) {
        self.bytes[self.at] = value;
        self.at += 1;
    }
    #[inline]
    fn word(&mut self, value: u32) {
        self.bytes[self.at..self.at + 4].copy_from_slice(&value.to_le_bytes());
        self.at += 4;
    }
    #[inline]
    fn bytes(&mut self, values: &[u8]) {
        for (target, &value) in self.bytes[self.at..self.at + values.len()]
            .iter_mut()
            .zip(values)
        {
            *target = value;
        }
        self.at += values.len();
    }
    fn words(&mut self, values: &[u32]) {
        let end = self.at + 4 * values.len();
        for (slot, &value) in self.bytes[self.at..end].chunks_exact_mut(4).zip(values) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
        self.at = end;
    }
}

impl Streaming {
    fn new(tag: &str) -> Self {
        let mut hash = Sha256::new();
        hash.update(tag.as_bytes());
        hash.update([0u8]);
        Self {
            hash,
            window: [0; WINDOW],
            filled: 0,
        }
    }
    fn flush(&mut self) {
        self.hash.update(&self.window[..self.filled]);
        self.filled = 0;
    }
    fn finish(mut self) -> [u8; 32] {
        self.flush();
        self.hash.finalize().into()
    }
}

/// Admit a source already in prepared form.
///
/// Every budget [`admit`] enforces is enforced here through the same [`Error`]
/// values, over the same constants: `max_domain_for_arity`, `MAX_RELATIONS`, `MAX_RULES`,
/// `MAX_ARITY`, `MAX_BODY`, `MAX_VARIABLES`, identifier
/// spelling, duplicate relation names, values below the domain, a head over an
/// input relation, and a head variable no body atom binds. `MAX_BYTES` does not
/// apply, because nothing is serialized.
///
/// This is [`admit_prepared_facts`] with one [`AdmittedFact`] record per fact
/// added, which is the form both checkers read.
pub fn admit_prepared(source: &PreparedSource<'_>) -> Result<Admitted, Error> {
    Ok(admit_prepared_facts(source)?.to_admitted())
}

/// A prepared admission without a record per fact.
///
/// Each relation's facts are its tuples sorted ascending and distinct, stride
/// its arity, and a fact's index is its position in relation-major order, so
/// the [`AdmittedFact`] records [`Admitted`] carries are functions of position
/// and are not built. A relation whose supplied tuples are already in that
/// order is **borrowed** from the source rather than copied; any other is
/// sorted and deduplicated into a buffer of its own.
///
/// ```compile_fail,E0616
/// use ergodis_contract::datalog::PreparedFacts;
/// fn alter(facts: &mut PreparedFacts<'_>) { facts.domain = 0; }
/// ```
///
/// ```compile_fail,E0624
/// use ergodis_contract::datalog::PreparedFacts;
/// fn bypass(facts: &PreparedFacts<'_>) { let _ = facts.to_admitted(); }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedFacts<'a> {
    domain: u32,
    relations: Vec<AdmittedRelation>,
    rules: Vec<AdmittedRule>,
    /// One entry per relation, in relation order.
    facts: Vec<Cow<'a, [u32]>>,
    source_id: [u8; 32],
}

/// An admitted prepared source's metadata and identity, without its tuples.
///
/// Encoding and admission accept row slices only if their lengths match the
/// original relation lengths and they hash to the stored prepared identity.
#[derive(Debug)]
pub struct PreparedBinding {
    domain: u32,
    relations: Vec<AdmittedRelation>,
    rules: Vec<AdmittedRule>,
    lengths: Vec<usize>,
    source_id: [u8; 32],
}

impl PreparedBinding {
    pub fn source_id(&self) -> [u8; 32] {
        self.source_id
    }

    fn check_shape(&self, facts: &[&[u32]], object: BindingObject) -> Result<(), Error> {
        if facts.len() != self.lengths.len()
            || facts
                .iter()
                .zip(&self.lengths)
                .any(|(rows, &len)| rows.len() != len)
        {
            return Err(Error::DatalogBinding(BindingRefusal {
                object,
                reason: BindingReason::RoundTripMismatch,
            }));
        }
        Ok(())
    }

    /// Encode canonical rows only when they retain this checked source's identity.
    pub fn encode(&self, facts: &[&[u32]]) -> Result<Vec<u8>, Error> {
        self.check_shape(facts, BindingObject::PreparedEncoding)?;
        encode_bound(
            self.domain,
            &self.relations,
            &self.rules,
            facts,
            self.source_id,
        )
    }

    /// Add fact records to canonical rows bound to the original checked source.
    pub fn admitted(&self, facts: &[&[u32]]) -> Result<Admitted, Error> {
        self.check_shape(facts, BindingObject::AdmittedSource)?;
        if prepared_rows_identity(
            self.domain,
            &self.relations,
            &self.rules,
            facts.iter().copied(),
        ) != self.source_id
        {
            return Err(Error::DatalogBinding(BindingRefusal {
                object: BindingObject::AdmittedSource,
                reason: BindingReason::IdentityMismatch,
            }));
        }
        Ok(admitted_rows(
            self.domain,
            &self.relations,
            &self.rules,
            facts.iter().copied(),
            self.source_id,
        ))
    }
}

impl<'a> PreparedFacts<'a> {
    /// Retain checked metadata and identity without retaining any fact columns.
    /// An all-zero identity, as used by [`admit_prepared_facts_without_identity`],
    /// is replaced by the prepared identity computed from the admitted rows.
    pub fn binding(&self) -> PreparedBinding {
        PreparedBinding {
            domain: self.domain,
            relations: self.relations.clone(),
            rules: self.rules.clone(),
            lengths: self.facts.iter().map(|rows| rows.len()).collect(),
            source_id: if self.source_id == [0; 32] {
                self.identity()
            } else {
                self.source_id
            },
        }
    }

    /// Consume the checked source, moving its owned columns without copying them.
    pub fn into_facts(self) -> Vec<Cow<'a, [u32]>> {
        self.facts
    }

    #[inline]
    pub fn domain(&self) -> u32 {
        self.domain
    }

    #[inline]
    pub fn relations(&self) -> &[AdmittedRelation] {
        &self.relations
    }

    #[inline]
    pub fn rules(&self) -> &[AdmittedRule] {
        &self.rules
    }

    #[inline]
    pub fn facts(&self) -> &[Cow<'a, [u32]>] {
        &self.facts
    }

    #[inline]
    pub fn source_id(&self) -> [u8; 32] {
        self.source_id
    }

    /// Facts in relation `relation`.
    pub fn count(&self, relation: usize) -> u32 {
        (self.facts[relation].len() / usize::from(self.relations[relation].arity)) as u32
    }

    /// Facts the source declares, which a certificate binds to.
    pub fn fact_count(&self) -> u32 {
        (0..self.relations.len()).map(|r| self.count(r)).sum()
    }

    /// The prepared identity of this admission, computed from its contents;
    /// see [`prepared_facts_identity`].
    pub fn identity(&self) -> [u8; 32] {
        prepared_facts_identity(self.domain, &self.relations, &self.rules, &self.facts)
    }

    /// The admitted form with one record per fact and the tuples in one
    /// relation-major pool, which is what [`admit_prepared`] returns.
    pub(crate) fn to_admitted(&self) -> Admitted {
        admitted_rows(
            self.domain,
            &self.relations,
            &self.rules,
            self.facts.iter().map(|rows| &rows[..]),
            self.source_id,
        )
    }
}

fn admitted_rows<'a>(
    domain: u32,
    relations: &[AdmittedRelation],
    rules: &[AdmittedRule],
    rows: impl Iterator<Item = &'a [u32]> + Clone,
    source_id: [u8; 32],
) -> Admitted {
    let total: usize = rows.clone().map(|rows| rows.len()).sum();
    let fact_count: usize = rows
        .clone()
        .zip(relations)
        .map(|(rows, relation)| rows.len() / usize::from(relation.arity))
        .sum();
    let mut facts = Vec::with_capacity(fact_count);
    let mut tuples = Vec::with_capacity(total);
    for (index, (rows, relation)) in rows.zip(relations).enumerate() {
        let arity = usize::from(relation.arity);
        for row in 0..rows.len() / arity {
            facts.push(AdmittedFact {
                offset: (tuples.len() + row * arity) as u32,
                relation: index as u32,
                index: facts.len() as u32,
            });
        }
        tuples.extend_from_slice(rows);
    }
    Admitted {
        domain,
        relations: relations.to_vec(),
        rules: rules.to_vec(),
        fact_count: facts.len() as u32,
        facts,
        tuples,
        source_id,
    }
}

impl PreparedFacts<'_> {
    /// The facts of an admission in the prepared layout, one owned buffer per
    /// relation. `admitted` must come from [`admit_prepared`] or
    /// [`decode_prepared`]; any other layout is refused with
    /// `Error::DatalogSource`.
    pub fn from_admitted(admitted: Admitted) -> Result<PreparedFacts<'static>, Error> {
        check_prepared_layout(&admitted).map_err(Error::DatalogSource)?;
        let facts = relation_slices(&admitted)
            .into_iter()
            .map(|rows| Cow::Owned(rows.to_vec()))
            .collect();
        Ok(PreparedFacts {
            domain: admitted.domain,
            relations: admitted.relations,
            rules: admitted.rules,
            facts,
            source_id: admitted.source_id,
        })
    }

    /// Whether `admitted` is this admission with its fact records added.
    fn admits_as(&self, admitted: &Admitted) -> bool {
        self.domain == admitted.domain
            && self.relations == admitted.relations
            && self.rules == admitted.rules
            && self.source_id == admitted.source_id
            && self.fact_count() == admitted.fact_count
            && check_prepared_layout(admitted).is_ok()
            && self.facts.iter().map(|rows| rows.len()).sum::<usize>() == admitted.tuples.len()
            && {
                let mut offset = 0usize;
                self.facts.iter().all(|rows| {
                    let same = admitted.tuples[offset..offset + rows.len()] == rows[..];
                    offset += rows.len();
                    same
                })
            }
    }
}

/// Whether `previous` sorts strictly before `next` in
/// lexicographic order. An element loop rather than a slice comparison,
/// which lowers to a library call in the admission loop.
#[inline(always)]
pub fn precedes(previous: &[u32], next: &[u32]) -> bool {
    for (a, b) in previous.iter().zip(next) {
        if a != b {
            return a < b;
        }
    }
    previous.len() < next.len()
}

/// Whether `rows`, tuples of stride `arity`, are strictly increasing, or the
/// first row holding a value at or above `domain`. The arity is resolved
/// once, here, to a loop compiled for it.
fn increasing_in_domain(rows: &[u32], arity: usize, domain: u32) -> Result<bool, usize> {
    match arity {
        1 => increasing_in_domain_at::<1>(rows, domain),
        2 => increasing_in_domain_at::<2>(rows, domain),
        3 => increasing_in_domain_at::<3>(rows, domain),
        _ => increasing_in_domain_at::<4>(rows, domain),
    }
}

#[inline(never)]
fn increasing_in_domain_at<const A: usize>(rows: &[u32], domain: u32) -> Result<bool, usize> {
    const { assert!(A <= MAX_ARITY) };
    let mut increasing = true;
    let mut previous = [0u32; A];
    for (row, tuple) in rows.chunks_exact(A).enumerate() {
        let tuple: [u32; A] = tuple.try_into().unwrap();
        for value in tuple {
            if value >= domain {
                return Err(row);
            }
        }
        increasing &= row == 0 || precedes(&previous, &tuple);
        previous = tuple;
    }
    Ok(increasing)
}

/// One relation's tuples sorted ascending and distinct. The tuples are packed
/// into 32-bit lanes of one integer key, whose order is the lexicographic
/// order of the tuples and the order of their mixed-radix keys, and unpacked
/// after the sort; a binary relation's key is a `u64`, eight bytes per fact.
fn canonical_rows(rows: &[u32], arity: usize) -> Vec<u32> {
    fn unpack<K: Copy + Into<u128>>(keys: &[K], arity: usize) -> Vec<u32> {
        let mut out = Vec::with_capacity(keys.len() * arity);
        for &key in keys {
            let key: u128 = key.into();
            for column in 0..arity {
                out.push((key >> (32 * (arity - 1 - column))) as u32);
            }
        }
        out
    }
    if arity <= 2 {
        let mut keys: Vec<u64> = rows
            .chunks_exact(arity)
            .map(|tuple| {
                tuple
                    .iter()
                    .fold(0u64, |key, &v| (key << 32) | u64::from(v))
            })
            .collect();
        keys.sort_unstable();
        keys.dedup();
        unpack(&keys, arity)
    } else {
        let mut keys: Vec<u128> = rows
            .chunks_exact(arity)
            .map(|tuple| {
                tuple
                    .iter()
                    .fold(0u128, |key, &v| (key << 32) | u128::from(v))
            })
            .collect();
        keys.sort_unstable();
        keys.dedup();
        unpack(&keys, arity)
    }
}

/// Admit a source already in prepared form, without building a record per
/// fact; see [`PreparedFacts`]. Every budget and refusal is
/// [`admit_prepared`]'s, which is this function followed by
/// [`PreparedFacts::to_admitted`].
pub fn admit_prepared_facts<'a>(source: &PreparedSource<'a>) -> Result<PreparedFacts<'a>, Error> {
    let mut admitted = admit_prepared_facts_without_identity(source)?;
    admitted.source_id = admitted.identity();
    Ok(admitted)
}

/// [`admit_prepared_facts`] without the identity: every check, refusal and
/// fact layout is the same, and `source_id` is left all zero.
///
/// The identity is a pass over every fact that nothing in admission needs, so
/// a caller can compute it with [`prepared_facts_identity`] beside other work
/// and store it before the admission is used as a source. An admission whose
/// `source_id` is still zero names no source.
pub fn admit_prepared_facts_without_identity<'a>(
    source: &PreparedSource<'a>,
) -> Result<PreparedFacts<'a>, Error> {
    if source.domain == 0 {
        return Err(budget_error(
            BudgetBound::Domain,
            BudgetObject::PreparedSource,
            1,
            0,
            BudgetUnit::Values,
            None,
        ));
    }
    if source.relations.is_empty() {
        return Err(source_error(
            SourceObject::PreparedSource,
            SourceRequirement::NonemptyRelations,
        ));
    }
    if source.facts.len() != source.relations.len() {
        return Err(source_error(
            SourceObject::PreparedSource,
            SourceRequirement::FactCountMatchesRelations,
        ));
    }
    if source.relations.len() > MAX_RELATIONS {
        return Err(budget_error(
            BudgetBound::RelationCount,
            BudgetObject::Relations,
            MAX_RELATIONS as u64,
            source.relations.len() as u64,
            BudgetUnit::Items,
            None,
        ));
    }
    if source.rules.len() > MAX_RULES {
        return Err(budget_error(
            BudgetBound::RuleCount,
            BudgetObject::Rules,
            MAX_RULES as u64,
            source.rules.len() as u64,
            BudgetUnit::Items,
            None,
        ));
    }
    let domain = source.domain;
    let mut relations = Vec::with_capacity(source.relations.len());
    let mut names: BTreeMap<&str, u32> = BTreeMap::new();
    for (index, relation) in source.relations.iter().enumerate() {
        let object = SourceObject::PreparedRelation {
            index: index as u32,
        };
        if !rule_contract::is_identifier(relation.name) {
            return Err(source_error(object, SourceRequirement::Identifier));
        }
        if relation.arity == 0 {
            return Err(source_error(object, SourceRequirement::NonzeroArity));
        }
        if usize::from(relation.arity) > MAX_ARITY {
            return Err(source_error(object, SourceRequirement::ArityAtMostMax));
        }
        if names.insert(relation.name, index as u32).is_some() {
            return Err(source_error(object, SourceRequirement::UniqueRelationName));
        }
        relations.push(AdmittedRelation {
            name: relation.name.to_owned(),
            arity: relation.arity,
            input: relation.input,
            universe: universe(domain, relation.arity),
        });
    }
    let (domain_limit, relation_index) = relation_domain_ceiling(
        relations
            .iter()
            .enumerate()
            .map(|(index, relation)| (index as u32, relation.arity)),
    );
    if domain > domain_limit {
        return Err(budget_error(
            BudgetBound::Domain,
            BudgetObject::Relation {
                index: relation_index,
            },
            domain_limit as u64,
            domain as u64,
            BudgetUnit::Values,
            None,
        ));
    }

    let mut rules = Vec::with_capacity(source.rules.len());
    for (rule_index, rule) in source.rules.iter().enumerate() {
        if rule.body.is_empty() || rule.body.len() > MAX_BODY {
            return Err(source_error(
                SourceObject::PreparedRule {
                    index: rule_index as u32,
                },
                if rule.body.is_empty() {
                    SourceRequirement::NonemptyBody
                } else {
                    SourceRequirement::BodyAtMostMax
                },
            ));
        }
        if usize::from(rule.variables) > MAX_VARIABLES {
            return Err(budget_error(
                BudgetBound::Variables,
                BudgetObject::Rule {
                    index: rule_index as u32,
                },
                MAX_VARIABLES as u64,
                usize::from(rule.variables) as u64,
                BudgetUnit::Items,
                None,
            ));
        }
        // The canonical numbering: each variable's first occurrence in body
        // order takes the next index, and a head variable that no body atom
        // binds is refused, exactly as the wire path's `resolve` does.
        let mut next = 0u8;
        let mut resolve = |atom: &PreparedAtom<'_>,
                           bind: bool,
                           position: AtomPosition|
         -> Result<AtomRef, Error> {
            let object = SourceObject::PreparedAtom {
                rule_index: rule_index as u32,
                position,
            };
            let relation = atom.relation;
            let declared = relations
                .get(relation as usize)
                .ok_or_else(|| source_error(object, SourceRequirement::RelationExists))?
                .arity;
            if atom.slots.len() != usize::from(declared) {
                return Err(source_error(object, SourceRequirement::ArityMatches));
            }
            for slot in atom.slots {
                match *slot {
                    Slot::Constant(value) => {
                        if value >= domain {
                            return Err(source_error(object, SourceRequirement::ConstantInDomain));
                        }
                    }
                    Slot::Variable(variable) => {
                        if variable >= rule.variables {
                            return Err(source_error(
                                object,
                                SourceRequirement::VariableIndexInRange,
                            ));
                        }
                        if bind {
                            if variable > next {
                                return Err(source_error(
                                    object,
                                    SourceRequirement::CanonicalVariableNumbering,
                                ));
                            }
                            if variable == next {
                                next += 1;
                            }
                        } else if variable >= next {
                            return Err(source_error(
                                object,
                                SourceRequirement::VariableBoundByBody,
                            ));
                        }
                    }
                }
            }
            Ok(AtomRef {
                relation,
                slots: atom.slots.to_vec(),
            })
        };
        let body = rule
            .body
            .iter()
            .enumerate()
            .map(|(index, atom)| {
                resolve(
                    atom,
                    true,
                    AtomPosition::Body {
                        index: index as u32,
                    },
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let head = resolve(&rule.head, false, AtomPosition::Head)?;
        if next != rule.variables {
            return Err(source_error(
                SourceObject::PreparedRule {
                    index: rule_index as u32,
                },
                SourceRequirement::VariableCountMatches,
            ));
        }
        if relations[head.relation as usize].input {
            return Err(source_error(
                SourceObject::PreparedAtom {
                    rule_index: rule_index as u32,
                    position: AtomPosition::Head,
                },
                SourceRequirement::HeadNotInput,
            ));
        }
        rules.push(AdmittedRule {
            head,
            body,
            variables: rule.variables,
        });
    }

    // The facts, sorted and deduplicated per relation. Sorting is what makes
    // the identity a function of the tuple set rather than of the order a
    // producer emitted it in. One pass validates every value and finds whether
    // the tuples are already strictly increasing, which is the sorted and
    // distinct form itself; only a relation that is not is sorted.
    let mut facts = Vec::with_capacity(relations.len());
    let mut total_scalars = 0usize;
    for (index, (&rows, relation)) in source.facts.iter().zip(&relations).enumerate() {
        let arity = usize::from(relation.arity);
        if !rows.len().is_multiple_of(arity) {
            return Err(source_error(
                SourceObject::PreparedFactRelation {
                    index: index as u32,
                },
                SourceRequirement::FactStrideMatches,
            ));
        }
        let increasing = match increasing_in_domain(rows, arity, domain) {
            Ok(increasing) => increasing,
            Err(row) => {
                return Err(source_error(
                    SourceObject::PreparedFact {
                        relation_index: index as u32,
                        row_index: row as u32,
                    },
                    SourceRequirement::FactValuesInDomain,
                ))
            }
        };
        let canonical = if increasing {
            Cow::Borrowed(rows)
        } else {
            Cow::Owned(canonical_rows(rows, arity))
        };
        total_scalars = total_scalars
            .checked_add(canonical.len())
            .filter(|&n| n <= u32::MAX as usize)
            .ok_or_else(|| {
                budget_error(
                    BudgetBound::MaxRows,
                    BudgetObject::PreparedSource,
                    u32::MAX as u64,
                    total_scalars.saturating_add(canonical.len()) as u64,
                    BudgetUnit::Values,
                    None,
                )
            })?;
        facts.push(canonical);
    }

    Ok(PreparedFacts {
        domain,
        relations,
        rules,
        facts,
        source_id: [0; 32],
    })
}

/// The prepared identity of an admission given as its parts:
/// `SHA-256(PREPARED_SCHEMA ‖ 0x00 ‖ encoding)`, with the canonical encoding
/// streamed into the hash rather than built. `facts` is one entry per relation,
/// each sorted and distinct, as admission leaves them.
///
/// The parts are borrowed, so a caller that admitted with
/// [`admit_prepared_facts_without_identity`] can hash on one thread while
/// another reads the same facts.
pub fn prepared_facts_identity(
    domain: u32,
    relations: &[AdmittedRelation],
    rules: &[AdmittedRule],
    facts: &[Cow<'_, [u32]>],
) -> [u8; 32] {
    prepared_rows_identity(domain, relations, rules, facts.iter().map(|rows| &rows[..]))
}

fn prepared_rows_identity<'a>(
    domain: u32,
    relations: &[AdmittedRelation],
    rules: &[AdmittedRule],
    facts: impl Iterator<Item = &'a [u32]>,
) -> [u8; 32] {
    let mut stream = Streaming::new(PREPARED_SCHEMA);
    write_encoding(domain, relations, rules, facts, &mut stream);
    stream.finish()
}

/// Write the canonical encoding of a prepared admission: the shape, then the
/// fact set, one relation's sorted distinct tuples at a time in relation
/// order. The module documentation gives the layout.
fn write_encoding<'f, S: Sink>(
    domain: u32,
    relations: &[AdmittedRelation],
    rules: &[AdmittedRule],
    facts: impl Iterator<Item = &'f [u32]>,
    sink: &mut S,
) {
    sink.word(domain);
    sink.word(relations.len() as u32);
    for relation in relations {
        sink.word(relation.name.len() as u32);
        sink.bytes(relation.name.as_bytes());
        sink.byte(relation.arity);
        sink.byte(u8::from(relation.input));
    }
    sink.word(rules.len() as u32);
    for rule in rules {
        sink.byte(rule.variables);
        sink.byte(rule.body.len() as u8);
        for atom in std::iter::once(&rule.head).chain(&rule.body) {
            sink.word(atom.relation);
            sink.byte(atom.slots.len() as u8);
            for slot in &atom.slots {
                match *slot {
                    Slot::Constant(value) => {
                        sink.byte(0);
                        sink.word(value);
                    }
                    Slot::Variable(variable) => {
                        sink.byte(1);
                        sink.word(u32::from(variable));
                    }
                }
            }
        }
    }
    for (rows, relation) in facts.zip(relations) {
        sink.word((rows.len() / usize::from(relation.arity)) as u32);
        sink.words(rows);
    }
}

/// Each relation's tuples of an admission in the prepared layout, which
/// [`check_prepared_layout`] has accepted: relation-major and contiguous.
fn relation_slices(admitted: &Admitted) -> Vec<&[u32]> {
    let mut slices = Vec::with_capacity(admitted.relations.len());
    let mut cursor = 0usize;
    let mut offset = 0usize;
    for (index, relation) in admitted.relations.iter().enumerate() {
        let count = admitted.facts[cursor..]
            .iter()
            .take_while(|fact| fact.relation as usize == index)
            .count();
        let end = offset + count * usize::from(relation.arity);
        slices.push(&admitted.tuples[offset..end]);
        cursor += count;
        offset = end;
    }
    slices
}

/// The identity of a prepared source, recomputed from its canonical encoding:
/// `SHA-256(PREPARED_SCHEMA ‖ 0x00 ‖ encoding)`. For the bytes
/// [`encode_prepared`] returns this is the admitted `source_id`, and for any
/// bytes [`decode_prepared`] accepts it is the decoded `source_id`.
pub fn prepared_identity(encoding: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(PREPARED_SCHEMA.as_bytes());
    hash.update([0u8]);
    hash.update(encoding);
    hash.finalize().into()
}

/// Whether the facts of `admitted` have the layout a prepared admission
/// produces, which is what [`relation_slices`] reads: relation-major
/// order, each tuple at the next offset of `tuples` and nothing after the last,
/// each fact's `index` its own position, and `fact_count` the number of facts.
fn check_prepared_layout(admitted: &Admitted) -> Result<(), SourceRefusal> {
    if admitted.fact_count as usize != admitted.facts.len() {
        return Err(SourceRefusal {
            object: SourceObject::PreparedEncoding,
            requirement: SourceRequirement::FactCountMatchesRecords,
        });
    }
    let mut offset = 0usize;
    let mut previous = 0u32;
    let mut row_index = 0u32;
    for (position, fact) in admitted.facts.iter().enumerate() {
        let Some(relation) = admitted.relations.get(fact.relation as usize) else {
            return Err(SourceRefusal {
                object: SourceObject::PreparedFactRelation {
                    index: fact.relation,
                },
                requirement: SourceRequirement::FactRelationExists,
            });
        };
        if fact.relation < previous {
            return Err(SourceRefusal {
                object: SourceObject::PreparedFactRecord {
                    index: position as u32,
                    relation_index: fact.relation,
                },
                requirement: SourceRequirement::FactRelationOrder,
            });
        }
        if fact.relation != previous {
            row_index = 0;
        }
        let object = SourceObject::PreparedFact {
            relation_index: fact.relation,
            row_index,
        };
        if fact.index as usize != position {
            return Err(SourceRefusal {
                object,
                requirement: SourceRequirement::FactIndexMatches,
            });
        }
        if fact.offset as usize != offset {
            return Err(SourceRefusal {
                object,
                requirement: SourceRequirement::FactOffsetMatches,
            });
        }
        previous = fact.relation;
        offset += usize::from(relation.arity);
        row_index += 1;
    }
    if offset != admitted.tuples.len() {
        return Err(SourceRefusal {
            object: SourceObject::PreparedEncoding,
            requirement: SourceRequirement::FactPoolLengthMatches,
        });
    }
    Ok(())
}

/// The canonical encoding of a source admitted by [`admit_prepared`] or
/// [`decode_prepared`], which a checker re-admits with [`decode_prepared`].
///
/// The bytes are returned only when [`decode_prepared`] accepts them and
/// decodes them to `admitted` itself, field for field, so they are the bytes
/// the admitted identity names and every returned encoding is one a checker
/// accepts. An `Admitted` whose facts lack the prepared layout is refused
/// with `Error::DatalogSource` before anything is written; one whose encoding
/// would exceed [`MAX_PREPARED_BYTES`] with `Error::DatalogBudget`; one whose
/// identity is not its encoding's, or that decodes to anything else, with
/// `Error::DatalogBinding`; and bytes the decoder refuses with the decoder's value.
/// A wire admission carries the wire identity and is never encoded.
///
/// Encoding therefore costs one decode of the result, which is the memory
/// [`MAX_PREPARED_BYTES`] describes; it is meant for handing a source to
/// another party, not for a timed path.
pub fn encode_prepared(admitted: &Admitted) -> Result<Vec<u8>, Error> {
    check_prepared_layout(admitted).map_err(Error::DatalogSource)?;
    let bytes = encode_bound(
        admitted.domain,
        &admitted.relations,
        &admitted.rules,
        &relation_slices(admitted),
        admitted.source_id,
    )?;
    if decode_prepared(&bytes)? != *admitted {
        return Err(round_trip_mismatch());
    }
    Ok(bytes)
}

/// [`encode_prepared`] for an admission without fact records, as
/// [`admit_prepared_facts`] returns it: the same bytes, refused for the same
/// reasons.
pub fn encode_prepared_facts(admitted: &PreparedFacts<'_>) -> Result<Vec<u8>, Error> {
    let facts: Vec<&[u32]> = admitted.facts.iter().map(|rows| &rows[..]).collect();
    encoding_length(
        admitted.domain,
        &admitted.relations,
        &admitted.rules,
        &facts,
    )?;
    if let Some(checked) = CanonicalPreparedFacts::new(admitted) {
        return checked.encode();
    }
    let bytes = encode_bound(
        admitted.domain,
        &admitted.relations,
        &admitted.rules,
        &facts,
        admitted.source_id,
    )?;
    if !admitted.admits_as(&decode_prepared(&bytes)?) {
        return Err(round_trip_mismatch());
    }
    Ok(bytes)
}

/// A fresh canonical admission borrowed immutably through export. Public
/// fact containers are mutable, so no earlier admission is trusted here.
struct CanonicalPreparedFacts<'source, 'facts> {
    source: &'source PreparedFacts<'facts>,
}

impl<'source, 'facts> CanonicalPreparedFacts<'source, 'facts> {
    fn new(source: &'source PreparedFacts<'facts>) -> Option<Self> {
        let relations: Vec<PreparedRelation<'_>> = source
            .relations
            .iter()
            .map(|relation| PreparedRelation {
                name: &relation.name,
                arity: relation.arity,
                input: relation.input,
            })
            .collect();
        let atoms: Vec<Vec<PreparedAtom<'_>>> = source
            .rules
            .iter()
            .map(|rule| {
                std::iter::once(&rule.head)
                    .chain(&rule.body)
                    .map(|atom| PreparedAtom {
                        relation: atom.relation,
                        slots: &atom.slots,
                    })
                    .collect()
            })
            .collect();
        let rules: Vec<PreparedRule<'_>> = source
            .rules
            .iter()
            .zip(&atoms)
            .map(|(rule, atoms)| PreparedRule {
                head: atoms[0],
                body: &atoms[1..],
                variables: rule.variables,
            })
            .collect();
        let facts: Vec<&[u32]> = source.facts.iter().map(|rows| &rows[..]).collect();
        let checked = admit_prepared_facts_without_identity(&PreparedSource {
            domain: source.domain,
            relations: &relations,
            rules: &rules,
            facts: &facts,
        })
        .ok()?;
        // Borrowed fact slices prove that fresh admission found strictly
        // increasing, distinct, in-domain tuples without canonicalizing them.
        // Equality of the derived metadata covers fields such as universes
        // that the public container could have changed independently.
        if checked.relations != source.relations
            || checked.rules != source.rules
            || !checked
                .facts
                .iter()
                .all(|rows| matches!(rows, Cow::Borrowed(_)))
        {
            return None;
        }
        Some(Self { source })
    }

    fn encode(self) -> Result<Vec<u8>, Error> {
        let facts: Vec<&[u32]> = self.source.facts.iter().map(|rows| &rows[..]).collect();
        // The encoding is canonical by construction; its byte envelope and
        // fresh identity are still checked against this same immutable source.
        encode_bound(
            self.source.domain,
            &self.source.relations,
            &self.source.rules,
            &facts,
            self.source.source_id,
        )
    }
}

fn round_trip_mismatch() -> Error {
    Error::DatalogBinding(BindingRefusal {
        object: BindingObject::PreparedEncoding,
        reason: BindingReason::RoundTripMismatch,
    })
}

/// The encoding of a prepared admission, refused above
/// [`MAX_PREPARED_BYTES`] and when its identity is not `source_id`.
fn encode_bound(
    domain: u32,
    relations: &[AdmittedRelation],
    rules: &[AdmittedRule],
    facts: &[&[u32]],
    source_id: [u8; 32],
) -> Result<Vec<u8>, Error> {
    let length = encoding_length(domain, relations, rules, facts)?;
    let mut bytes = encoding_storage(length)?;
    let mut output = EncodingBuffer {
        bytes: &mut bytes,
        at: 0,
    };
    write_encoding(domain, relations, rules, facts.iter().copied(), &mut output);
    debug_assert_eq!(output.at, output.bytes.len());
    if prepared_identity(&bytes) != source_id {
        return Err(Error::DatalogBinding(BindingRefusal {
            object: BindingObject::PreparedEncoding,
            reason: BindingReason::IdentityMismatch,
        }));
    }
    Ok(bytes)
}

fn encoding_length(
    domain: u32,
    relations: &[AdmittedRelation],
    rules: &[AdmittedRule],
    facts: &[&[u32]],
) -> Result<usize, Error> {
    let mut size = EncodingSize::default();
    write_encoding(domain, relations, rules, facts.iter().copied(), &mut size);
    if size.0 > MAX_PREPARED_BYTES as u64 {
        return Err(budget_error(
            BudgetBound::PreparedBytes,
            BudgetObject::PreparedEncoding,
            MAX_PREPARED_BYTES as u64,
            size.0,
            BudgetUnit::Bytes,
            None,
        ));
    }
    Ok(size.0 as usize)
}

/// A bounds-checked cursor over an encoding. Running off the end is
/// `Error::Encoding`.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn remaining(&self) -> usize {
        self.bytes.len() - self.at
    }
    fn take(&mut self, count: usize) -> Result<&'a [u8], Error> {
        if count > self.remaining() {
            return Err(Error::Encoding);
        }
        let taken = &self.bytes[self.at..self.at + count];
        self.at += count;
        Ok(taken)
    }
    fn byte(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn word(&mut self) -> Result<u32, Error> {
        let taken = self.take(4)?;
        Ok(u32::from_le_bytes([taken[0], taken[1], taken[2], taken[3]]))
    }
    /// Refuse a count of `count` items of at least `width` bytes each when the
    /// input cannot hold them, before anything is allocated for them.
    fn fits(&self, count: usize, width: usize) -> Result<(), Error> {
        match count.checked_mul(width) {
            Some(needed) if needed <= self.remaining() => Ok(()),
            _ => Err(Error::Encoding),
        }
    }
}

/// One atom of a decoded rule, owning its slots.
struct DecodedAtom {
    relation: u32,
    slots: Vec<Slot>,
}

/// One decoded rule: the head, then the body atoms.
struct DecodedRule {
    variables: u8,
    atoms: Vec<DecodedAtom>,
}

/// Admit a prepared source from its canonical encoding.
///
/// The bytes are parsed into owned buffers and admitted by [`admit_prepared`]
/// itself, so every budget and every refusal of the prepared admission holds
/// here through the same [`Error`] values, and the identity is the one
/// admission computes. The admitted form is then encoded again and must be
/// the input, byte for byte; that one comparison is the whole canonicality
/// condition — facts sorted and distinct, and every field as admission writes
/// it — so decoding then encoding is the identity on accepted bytes.
///
/// Refusals of the bytes themselves: input above [`MAX_PREPARED_BYTES`] is
/// `Error::DatalogBudget`; a truncated encoding, bytes after the last relation's
/// facts, an input flag or a slot tag other than 0 or 1, and an admissible
/// source in any form but the canonical one are `Error::Encoding`. A fact
/// list that is not strictly increasing is found while it is parsed and
/// refused without being sorted: the rest of the source is admitted with no
/// facts, so a source admission would refuse is still refused with
/// admission's value, and a fact value outside the domain is
/// `Error::DatalogSource`, as admission has it. Two
/// byte-level conditions are instances of an admission rule and are refused
/// where and as admission refuses it: a relation name that is not UTF-8 is not
/// an identifier, and a variable word above 255 is at or above its rule's
/// variable count, both `Error::DatalogSource`. The shape counts are checked in the
/// order admission checks them, and each count is checked against the bytes
/// that remain before anything is allocated for it, so every buffer is sized
/// once, from a count the input can hold.
pub fn decode_prepared(bytes: &[u8]) -> Result<Admitted, Error> {
    if bytes.len() > MAX_PREPARED_BYTES {
        return Err(budget_error(
            BudgetBound::PreparedBytes,
            BudgetObject::PreparedEncoding,
            MAX_PREPARED_BYTES as u64,
            bytes.len() as u64,
            BudgetUnit::Bytes,
            None,
        ));
    }
    let mut reader = Reader { bytes, at: 0 };
    let domain = reader.word()?;
    let relation_count = reader.word()? as usize;
    // Admission's own order: the domain, an empty relation list, then the
    // relation budget. The rule budget follows once its count is read, which
    // is still before admission would look at any name or rule.
    if domain == 0 {
        return Err(budget_error(
            BudgetBound::Domain,
            BudgetObject::PreparedSource,
            1,
            0,
            BudgetUnit::Values,
            None,
        ));
    }
    if relation_count == 0 {
        return Err(source_error(
            SourceObject::PreparedSource,
            SourceRequirement::NonemptyRelations,
        ));
    }
    if relation_count > MAX_RELATIONS {
        return Err(budget_error(
            BudgetBound::RelationCount,
            BudgetObject::Relations,
            MAX_RELATIONS as u64,
            relation_count as u64,
            BudgetUnit::Items,
            None,
        ));
    }
    // Every relation is at least a name length word, an arity and a flag, so
    // the list is sized only from a count the input can hold, whatever the
    // budget above admits.
    reader.fits(relation_count, 6)?;
    let mut relations = Vec::with_capacity(relation_count);
    for _ in 0..relation_count {
        let length = reader.word()? as usize;
        // A name that is not UTF-8 is not an identifier; the empty name stands
        // in for it, which admission refuses at this relation's position.
        let name = std::str::from_utf8(reader.take(length)?).unwrap_or("");
        let arity = reader.byte()?;
        let input = match reader.byte()? {
            0 => false,
            1 => true,
            _ => return Err(Error::Encoding),
        };
        relations.push(PreparedRelation { name, arity, input });
    }
    // Match `admit_prepared`'s declaration checks and domain ceiling before
    // the decoder consumes rule or fact records. In particular, a large
    // domain cannot be rejected until all declared arities are known.
    let mut names = std::collections::BTreeSet::new();
    for (index, relation) in relations.iter().enumerate() {
        let object = SourceObject::PreparedRelation {
            index: index as u32,
        };
        if !rule_contract::is_identifier(relation.name) {
            return Err(source_error(object, SourceRequirement::Identifier));
        }
        if relation.arity == 0 {
            return Err(source_error(object, SourceRequirement::NonzeroArity));
        }
        if usize::from(relation.arity) > MAX_ARITY {
            return Err(source_error(object, SourceRequirement::ArityAtMostMax));
        }
        if !names.insert(relation.name) {
            return Err(source_error(object, SourceRequirement::UniqueRelationName));
        }
    }
    let (domain_limit, relation_index) = relation_domain_ceiling(
        relations
            .iter()
            .enumerate()
            .map(|(index, relation)| (index as u32, relation.arity)),
    );
    if domain > domain_limit {
        return Err(budget_error(
            BudgetBound::Domain,
            BudgetObject::Relation {
                index: relation_index,
            },
            domain_limit as u64,
            domain as u64,
            BudgetUnit::Values,
            None,
        ));
    }
    let rule_count = reader.word()? as usize;
    if rule_count > MAX_RULES {
        return Err(budget_error(
            BudgetBound::RuleCount,
            BudgetObject::Rules,
            MAX_RULES as u64,
            rule_count as u64,
            BudgetUnit::Items,
            None,
        ));
    }
    // Every rule is at least its two count bytes and a head atom.
    reader.fits(rule_count, 7)?;
    let mut rules = Vec::with_capacity(rule_count);
    for _ in 0..rule_count {
        let variables = reader.byte()?;
        let body = usize::from(reader.byte()?);
        // Every atom is at least a relation word and a slot count.
        reader.fits(body + 1, 5)?;
        let mut atoms = Vec::with_capacity(body + 1);
        for _ in 0..=body {
            let relation = reader.word()?;
            let count = usize::from(reader.byte()?);
            reader.fits(count, 5)?;
            let mut slots = Vec::with_capacity(count);
            for _ in 0..count {
                let tag = reader.byte()?;
                let value = reader.word()?;
                slots.push(match tag {
                    0 => Slot::Constant(value),
                    // A variable word above 255 is at or above the rule's
                    // count, which is at most 255; 255 stands in for it, which
                    // admission refuses at this slot's position.
                    1 => Slot::Variable(u8::try_from(value).unwrap_or(u8::MAX)),
                    _ => return Err(Error::Encoding),
                });
            }
            atoms.push(DecodedAtom { relation, slots });
        }
        rules.push(DecodedRule { variables, atoms });
    }
    // Each relation's tuples, and whether every relation lists its tuples in
    // strictly increasing lexicographic order, which for values below the
    // domain is the order of their packed keys and so the canonical order.
    let mut facts: Vec<Vec<u32>> = Vec::with_capacity(relation_count);
    let mut increasing = true;
    for relation in &relations {
        let count = reader.word()? as usize;
        let arity = usize::from(relation.arity);
        let values = count.checked_mul(arity).ok_or(Error::Encoding)?;
        reader.fits(values, 4)?;
        let raw = reader.take(values * 4)?;
        let mut rows = Vec::with_capacity(values);
        rows.extend(
            raw.chunks_exact(4)
                .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]])),
        );
        if arity > 0 {
            increasing &= rows
                .chunks_exact(arity)
                .zip(rows.chunks_exact(arity).skip(1))
                .all(|(previous, next)| previous < next);
        }
        facts.push(rows);
    }
    if reader.remaining() != 0 {
        return Err(Error::Encoding);
    }

    let atoms: Vec<Vec<PreparedAtom<'_>>> = rules
        .iter()
        .map(|rule| {
            rule.atoms
                .iter()
                .map(|atom| PreparedAtom {
                    relation: atom.relation,
                    slots: &atom.slots,
                })
                .collect()
        })
        .collect();
    let prepared_rules: Vec<PreparedRule<'_>> = rules
        .iter()
        .zip(&atoms)
        .map(|(rule, atoms)| PreparedRule {
            head: atoms[0],
            body: &atoms[1..],
            variables: rule.variables,
        })
        .collect();
    if !increasing {
        // The fact lists are not canonical, so the bytes are refused; what
        // remains is to refuse them with admission's value when admission
        // would refuse the source, without the sort admission would spend on
        // the facts. Admission checks everything but the facts first, then
        // each fact value against the domain.
        let empty: Vec<&[u32]> = vec![&[]; relations.len()];
        admit_prepared(&PreparedSource {
            domain,
            relations: &relations,
            rules: &prepared_rules,
            facts: &empty,
        })?;
        for (relation_index, rows) in facts.iter().enumerate() {
            let arity = usize::from(relations[relation_index].arity);
            if let Some((row_index, _)) = rows
                .chunks(arity)
                .enumerate()
                .find(|(_, tuple)| tuple.iter().any(|&value| value >= domain))
            {
                return Err(source_error(
                    SourceObject::PreparedFact {
                        relation_index: relation_index as u32,
                        row_index: row_index as u32,
                    },
                    SourceRequirement::FactValuesInDomain,
                ));
            }
        }
        return Err(Error::Encoding);
    }
    let fact_slices: Vec<&[u32]> = facts.iter().map(Vec::as_slice).collect();
    let admitted = admit_prepared(&PreparedSource {
        domain,
        relations: &relations,
        rules: &prepared_rules,
        facts: &fact_slices,
    })?;
    drop(fact_slices);
    drop(facts);
    struct CompareSink<'a> {
        expected: &'a [u8],
        at: usize,
        matched: bool,
    }
    impl Sink for CompareSink<'_> {
        #[inline(always)]
        fn byte(&mut self, value: u8) {
            self.bytes(&[value]);
        }

        #[inline(always)]
        fn word(&mut self, value: u32) {
            self.bytes(&value.to_le_bytes());
        }

        #[inline(always)]
        fn bytes(&mut self, chunk: &[u8]) {
            if !self.matched {
                return;
            }
            let Some(end) = self.at.checked_add(chunk.len()) else {
                self.matched = false;
                return;
            };
            if end > self.expected.len() || &self.expected[self.at..end] != chunk {
                self.matched = false;
                return;
            }
            self.at = end;
        }

        #[inline(always)]
        fn words(&mut self, values: &[u32]) {
            for &value in values {
                self.word(value);
            }
        }
    }
    let mut compare = CompareSink {
        expected: bytes,
        at: 0,
        matched: true,
    };
    write_encoding(
        admitted.domain,
        &admitted.relations,
        &admitted.rules,
        relation_slices(&admitted).into_iter(),
        &mut compare,
    );
    if !compare.matched || compare.at != bytes.len() {
        return Err(Error::Encoding);
    }
    Ok(admitted)
}

/// The form a Datalog source was admitted from, named by the regime under
/// which a checker re-admits it for itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceForm {
    /// A wire program. A checker re-admits the program through [`admit`], and
    /// its certificates bind to the wire identity over the program's canonical
    /// JSON.
    Wire(Program),
    /// A prepared source. A checker re-admits its canonical encoding through
    /// [`decode_prepared`], and its certificates bind to the prepared identity
    /// over that encoding. The encoding is a function of the admitted form, so
    /// a holder of the admitted form produces it on request with
    /// [`encode_prepared`] and keeps no second copy.
    Prepared,
}

impl SourceForm {
    /// The schema that tags this form's source identity: [`DATALOG_SCHEMA`]
    /// for a wire program, [`PREPARED_SCHEMA`] for a prepared source.
    pub const fn schema(&self) -> &'static str {
        match self {
            Self::Wire(_) => DATALOG_SCHEMA,
            Self::Prepared => PREPARED_SCHEMA,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rule_contract::{parse_rules, Fact, Relation, SCHEMA};

    #[test]
    fn encoding_reservation_overflow_is_a_bounded_refusal() {
        let error = encoding_storage(usize::MAX).unwrap_err();
        assert!(matches!(
            error,
            Error::DatalogBudget(BudgetRefusal {
                bound: BudgetBound::Reservation,
                object: BudgetObject::PreparedEncoding,
                ..
            })
        ));
    }

    #[test]
    fn prepared_encoding_fill_has_no_allocation() {
        let relations = [PreparedRelation {
            name: "edge",
            arity: 2,
            input: true,
        }];
        let facts: &[&[u32]] = &[&[0, 1, 1, 2, 2, 3]];
        let source = PreparedSource {
            domain: 4,
            relations: &relations,
            rules: &[],
            facts,
        };
        let admitted = admit_prepared(&source).unwrap();
        let slices = relation_slices(&admitted);
        let expected = encode_prepared(&admitted).unwrap();
        let mut actual = vec![0; expected.len()];
        let (_, allocations) = ergodis_test_alloc::counted(|| {
            for _ in 0..100 {
                let mut output = EncodingBuffer {
                    bytes: &mut actual,
                    at: 0,
                };
                write_encoding(
                    admitted.domain,
                    &admitted.relations,
                    &admitted.rules,
                    slices.iter().copied(),
                    &mut output,
                );
                assert_eq!(output.at, output.bytes.len());
            }
        });
        assert_eq!(allocations, 0);
        assert_eq!(actual, expected);
    }

    #[test]
    fn borrowed_export_matches_round_trip_bytes_and_refusals() {
        fn round_trip(source: &PreparedFacts<'_>) -> Result<Vec<u8>, Error> {
            let facts: Vec<&[u32]> = source.facts.iter().map(|rows| &rows[..]).collect();
            let bytes = encode_bound(
                source.domain,
                &source.relations,
                &source.rules,
                &facts,
                source.source_id,
            )?;
            if !source.admits_as(&decode_prepared(&bytes)?) {
                return Err(round_trip_mismatch());
            }
            Ok(bytes)
        }
        for arity in 1..=MAX_ARITY as u8 {
            let (relations, _) = sparse_prepared(arity);
            let rows: Vec<u32> = (0..3)
                .flat_map(|value| std::iter::repeat_n(value, usize::from(arity)))
                .collect();
            let facts = [rows.as_slice(), &[]];
            let source = admit_prepared_facts(&PreparedSource {
                domain: 4,
                relations: &relations,
                rules: &[],
                facts: &facts,
            })
            .unwrap();
            assert!(CanonicalPreparedFacts::new(&source).is_some());
            assert_eq!(encode_prepared_facts(&source), round_trip(&source));
            for mutation in 0..9 {
                let mut changed = source.clone();
                match mutation {
                    0 => changed.relations[0].universe ^= 1,
                    1 => changed.domain = 5,
                    2 => changed.relations[0].name = "bad name".to_owned(),
                    3 => changed.relations[1].name = changed.relations[0].name.clone(),
                    4 => changed.facts[0].to_mut().reverse(),
                    5 => changed.facts[0]
                        .to_mut()
                        .extend(vec![2; usize::from(arity)]),
                    6 => changed.facts[0].to_mut()[0] = 4,
                    7 => changed.facts.pop().map(|_| ()).unwrap(),
                    8 => changed.source_id[0] ^= 1,
                    _ => unreachable!(),
                }
                if mutation != 8 {
                    changed.source_id = changed.identity();
                }
                assert_eq!(
                    encode_prepared_facts(&changed),
                    round_trip(&changed),
                    "arity {arity}, mutation {mutation}"
                );
            }
        }
        let (relations, _) = sparse_prepared(2);
        let slots = &[Slot::Variable(0), Slot::Variable(1)];
        let rules = [PreparedRule {
            head: PreparedAtom { relation: 1, slots },
            body: &[PreparedAtom { relation: 0, slots }],
            variables: 2,
        }];
        let mut source = admit_prepared_facts(&PreparedSource {
            domain: 4,
            relations: &relations,
            rules: &rules,
            facts: &[&[0, 1, 1, 2], &[]],
        })
        .unwrap();
        assert!(CanonicalPreparedFacts::new(&source).is_some());
        assert_eq!(encode_prepared_facts(&source), round_trip(&source));
        source.rules[0].variables = 0;
        source.source_id = source.identity();
        assert_eq!(encode_prepared_facts(&source), round_trip(&source));
    }

    fn closure(domain: u32) -> Program {
        Program {
            schema: DATALOG_SCHEMA.to_owned(),
            semiring: "boolean".to_owned(),
            stability: 0,
            domain,
            relations: vec![
                Relation {
                    name: "edge".to_owned(),
                    arity: 2,
                    input: true,
                },
                Relation {
                    name: "path".to_owned(),
                    arity: 2,
                    input: false,
                },
            ],
            facts: vec![
                Fact {
                    relation: "edge".to_owned(),
                    tuple: vec![0, 1],
                    cost: 1,
                },
                Fact {
                    relation: "edge".to_owned(),
                    tuple: vec![0, 1],
                    cost: 1,
                },
                Fact {
                    relation: "edge".to_owned(),
                    tuple: vec![1, 2],
                    cost: 0,
                },
            ],
            rules: parse_rules("path(x,y) :- edge(x,y). path(x,z) :- path(x,y), edge(y,z).")
                .unwrap(),
            symmetries: Vec::new(),
        }
    }

    #[test]
    fn admits_closure_and_numbers_variables_in_body_order() {
        let admitted = admit(&closure(4)).unwrap();
        assert_eq!(admitted.facts.len(), 1);
        assert_eq!(admitted.facts[0].index, 0);
        let recursive = &admitted.rules[1];
        assert_eq!(recursive.variables, 3);
        assert_eq!(
            recursive.body[0].slots,
            vec![Slot::Variable(0), Slot::Variable(1)]
        );
        assert_eq!(
            recursive.body[1].slots,
            vec![Slot::Variable(1), Slot::Variable(2)]
        );
        assert_eq!(
            recursive.head.slots,
            vec![Slot::Variable(0), Slot::Variable(2)]
        );
        assert_eq!(
            admitted.source_id,
            wire_identity(&rule_contract::encode_source(&closure(4)).unwrap())
        );
    }

    /// The same rules and facts under each wire schema: each door admits its
    /// own and refuses the other's, and the two sources have two identities,
    /// each tagged with its own schema.
    #[test]
    fn each_wire_schema_is_admitted_by_exactly_one_door() {
        let datalog = closure(4);
        let mut grounded = closure(4);
        grounded.schema = SCHEMA.to_owned();
        assert_eq!(rule_contract::ground(&datalog).err(), Some(Error::Schema));
        assert_eq!(admit(&grounded).err(), Some(Error::Schema));
        let datalog_id = admit(&datalog).unwrap().source_id;
        let grounded_id = rule_contract::ground(&grounded).unwrap().source_id();
        assert_ne!(datalog_id, grounded_id);
        assert_eq!(
            grounded_id,
            rule_contract::identity_of(&rule_contract::encode_source(&grounded).unwrap())
        );
        // The Datalog identity is not the grounded construction over the
        // Datalog program's own bytes: the tag, not only the hashed schema
        // field, separates the languages.
        assert_ne!(
            datalog_id,
            rule_contract::identity_of(&rule_contract::encode_source(&datalog).unwrap())
        );
    }

    /// Every schema value but a door's own is `Error::Schema` at that door,
    /// including other versions of either family, near spellings, and the
    /// prepared and certificate schemas, and including through the wire
    /// decoder.
    #[test]
    fn unknown_and_malformed_schemas_are_refused_at_both_doors() {
        let refused = [
            "",
            "finite-boolean-datalog-rules.v0",
            "finite-boolean-datalog-rules.v2",
            "finite-boolean-datalog-rules",
            "FINITE-BOOLEAN-DATALOG-RULES.V1",
            " finite-boolean-datalog-rules.v1",
            "finite-boolean-datalog-rules.v1\0",
            "finite-min-plus-rules.v2",
            "finite-min-plus-rules",
            PREPARED_SCHEMA,
            crate::derivation::DERIVATION_SCHEMA,
            crate::ranked::RANKED_SCHEMA,
        ];
        for schema in refused {
            let mut program = closure(4);
            program.schema = schema.to_owned();
            assert_eq!(admit(&program).err(), Some(Error::Schema), "{schema:?}");
            assert_eq!(
                rule_contract::ground(&program).err(),
                Some(Error::Schema),
                "{schema:?}"
            );
            let bytes = rule_contract::encode_source(&program).unwrap();
            let decoded = rule_contract::decode_program(&bytes).unwrap();
            assert_eq!(admit(&decoded).err(), Some(Error::Schema), "{schema:?}");
        }
        let mut program = closure(4);
        program.schema = SCHEMA.to_owned();
        assert_eq!(admit(&program).err(), Some(Error::Schema));
        assert_eq!(SourceForm::Wire(closure(4)).schema(), DATALOG_SCHEMA);
        assert_eq!(SourceForm::Prepared.schema(), PREPARED_SCHEMA);
    }

    #[test]
    fn rejections_are_explicit() {
        let mut program = closure(4);
        program.semiring = "bounded-min-plus-u32".to_owned();
        assert_eq!(admit(&program).err(), Some(Error::Schema));
        let mut program = closure(4);
        program.rules = parse_rules("path(x,z) :- path(x,y), edge(y,w).").unwrap();
        assert!(matches!(admit(&program), Err(Error::DatalogSource(_))));
        let mut program = closure(4);
        program.symmetries = vec![vec![0]];
        assert!(matches!(admit(&program), Err(Error::DatalogSource(_))));
        let mut program = closure(4);
        program.facts[0].cost = 2;
        assert_eq!(
            admit(&program).err(),
            Some(Error::DatalogSource(SourceRefusal {
                object: SourceObject::Fact { index: 0 },
                requirement: SourceRequirement::CanonicalBooleanCost,
            }))
        );
        let mut program = closure(4);
        program.rules = parse_rules("edge(x,y) :- path(x,y).").unwrap();
        assert!(matches!(admit(&program), Err(Error::DatalogSource(_))));
        // A body of `MAX_BODY` repeated atoms is admitted; one atom longer is
        // not. The repeated atom is the same literal each time, which is a
        // legitimate body — the join is a self-join on one variable pair — and
        // it isolates the length bound from the variable bound.
        let mut program = closure(4);
        let atom = program.rules[0].body[0].clone();
        program.rules.push(rule_contract::Rule {
            head: program.rules[0].head.clone(),
            body: vec![atom.clone(); MAX_BODY],
        });
        assert_eq!(admit(&program).unwrap().rules.len(), 3);
        let last = program.rules.len() - 1;
        program.rules[last].body.push(atom);
        assert!(matches!(admit(&program), Err(Error::DatalogSource(_))));
        let mut program = closure(1 << 15);
        program.domain = max_domain_for_arity(3) + 1;
        program
            .relations
            .iter_mut()
            .for_each(|relation| relation.arity = 3);
        program.facts.clear();
        program.rules.clear();
        assert!(matches!(
            admit(&program),
            Err(Error::DatalogBudget(BudgetRefusal {
                bound: BudgetBound::Domain,
                object: BudgetObject::Relation { index: 0 },
                limit: Some(limit),
                observed,
                unit: BudgetUnit::Values,
                round: None,
                knob: None,
            })) if limit == u64::from(max_domain_for_arity(3)) && observed == u64::from(program.domain)
        ));

        // Invalid relation arities are reported before a domain ceiling that
        // cannot be computed until the declarations are valid.
        program.relations[0].arity = 0;
        assert!(matches!(admit(&program), Err(Error::DatalogSource(_))));
    }

    fn sparse_prepared(arity: u8) -> (Vec<PreparedRelation<'static>>, Vec<&'static [u32]>) {
        (
            vec![
                PreparedRelation {
                    name: "edge",
                    arity,
                    input: true,
                },
                PreparedRelation {
                    name: "path",
                    arity,
                    input: false,
                },
            ],
            vec![&[], &[]],
        )
    }

    #[test]
    fn arity_dependent_domain_boundaries_match_wire_and_prepared_admission() {
        for arity in 1..=4 {
            let ceiling = max_domain_for_arity(usize::from(arity));
            let maximum = ceiling - 1;
            let high = vec![maximum; usize::from(arity)];
            let mut program = closure(ceiling);
            program
                .relations
                .iter_mut()
                .for_each(|relation| relation.arity = arity);
            program.facts = vec![Fact {
                relation: "edge".to_owned(),
                tuple: high.clone(),
                cost: 1,
            }];
            program.rules.clear();
            let wire = admit(&program).unwrap();

            let (relations, _) = sparse_prepared(arity);
            let prepared_facts = [high.clone(), Vec::new()];
            let fact_slices = [prepared_facts[0].as_slice(), prepared_facts[1].as_slice()];
            let prepared = admit_prepared(&PreparedSource {
                domain: ceiling,
                relations: &relations,
                rules: &[],
                facts: &fact_slices,
            })
            .unwrap();
            assert_eq!(wire.domain, prepared.domain, "arity {arity}");
            assert_eq!(wire.relations[0].universe, prepared.relations[0].universe);

            let low = vec![0; usize::from(arity)];
            assert_eq!(wire.pack(&low), 0, "arity {arity}");
            let expected_max_key = if arity == 4 {
                u64::MAX
            } else {
                wire.relations[0].universe - 1
            };
            assert_eq!(wire.pack(&high), expected_max_key, "arity {arity}");
            assert_eq!(prepared.pack(&high), wire.pack(&high), "arity {arity}");
            let mut sample = high.clone();
            sample[0] -= 1;
            assert_ne!(wire.pack(&sample), wire.pack(&high), "arity {arity}");

            if arity >= 3 {
                let mut over_program = program.clone();
                over_program.domain = ceiling + 1;
                over_program.facts.clear();
                assert!(matches!(admit(&over_program), Err(Error::DatalogBudget(_))));
                let over_fact_slices = prepared_facts.each_ref().map(Vec::as_slice);
                let over_source = PreparedSource {
                    domain: ceiling + 1,
                    relations: &relations,
                    rules: &[],
                    facts: &over_fact_slices,
                };
                assert!(matches!(
                    admit_prepared(&over_source),
                    Err(Error::DatalogBudget(_))
                ));
            }
        }

        assert_eq!(max_domain_for_arity(1), u32::MAX);
        assert_eq!(max_domain_for_arity(2), u32::MAX);
        assert_eq!(max_domain_for_arity(3), 2_642_245);
        assert_eq!(max_domain_for_arity(4), 65_536);
        assert_eq!(universe(65_536, 4), u64::MAX);
    }

    #[test]
    fn prepared_decoding_uses_the_arity_dependent_admission_ceiling() {
        for arity in [3, 4] {
            let ceiling = max_domain_for_arity(usize::from(arity));
            let domain = ceiling + 1;
            let relations = [
                PreparedRelation {
                    name: "edge",
                    arity,
                    input: true,
                },
                PreparedRelation {
                    name: "path",
                    arity,
                    input: false,
                },
            ];
            let facts: [&[u32]; 2] = [&[], &[]];
            let source = PreparedSource {
                domain,
                relations: &relations,
                rules: &[],
                facts: &facts,
            };
            let bytes = encode_prepared(
                &admit_prepared(&PreparedSource {
                    domain: ceiling,
                    relations: &relations,
                    rules: &[],
                    facts: &facts,
                })
                .unwrap(),
            )
            .unwrap();
            assert!(matches!(
                admit_prepared(&source),
                Err(Error::DatalogBudget(_))
            ));
            // Decode a canonical source with its domain word raised above the
            // arity-specific ceiling; decoding routes through the same check.
            let mut raised = bytes;
            raised[..4].copy_from_slice(&domain.to_le_bytes());
            assert!(matches!(
                decode_prepared(&raised),
                Err(Error::DatalogBudget(_))
            ));
        }
    }

    #[test]
    fn resource_count_budgets_remain_separate_from_key_ceilings() {
        let names: Vec<String> = (0..=MAX_RELATIONS)
            .map(|index| format!("r{index}"))
            .collect();
        let relations: Vec<PreparedRelation<'_>> = names
            .iter()
            .map(|name| PreparedRelation {
                name,
                arity: 1,
                input: true,
            })
            .collect();
        let rows: Vec<Vec<u32>> = (0..relations.len()).map(|_| Vec::new()).collect();
        let facts: Vec<&[u32]> = rows.iter().map(Vec::as_slice).collect();
        assert!(matches!(
            admit_prepared(&PreparedSource {
                domain: 1,
                relations: &relations,
                rules: &[],
                facts: &facts,
            }),
                Err(Error::DatalogBudget(BudgetRefusal { bound: BudgetBound::RelationCount, object: BudgetObject::Relations, limit: Some(limit), observed, unit: BudgetUnit::Items, knob: None, .. })) if limit == MAX_RELATIONS as u64 && observed == (MAX_RELATIONS + 1) as u64
        ));

        let mut count_only = Vec::new();
        count_only.extend_from_slice(&1u32.to_le_bytes());
        count_only.extend_from_slice(&((MAX_RELATIONS + 1) as u32).to_le_bytes());
        assert!(matches!(
            decode_prepared(&count_only),
            Err(Error::DatalogBudget(_))
        ));
    }

    #[test]
    fn structured_refusals_preserve_domain_threshold_and_fact_location() {
        let mut program = closure(4);
        program.domain = 0;
        assert!(matches!(
            admit(&program),
            Err(Error::DatalogBudget(BudgetRefusal {
                bound: BudgetBound::Domain,
                object: BudgetObject::Program,
                limit: Some(1),
                observed: 0,
                unit: BudgetUnit::Values,
                round: None,
                knob: None,
            }))
        ));

        let mut program = closure(4);
        program.relations[0].arity = 3;
        program.relations[1].arity = 3;
        program.domain = max_domain_for_arity(3) + 1;
        program.facts.clear();
        program.rules.clear();
        assert!(
            matches!(admit(&program), Err(Error::DatalogBudget(BudgetRefusal {
            bound: BudgetBound::Domain, object: BudgetObject::Relation { index: 0 },
            limit, observed, unit: BudgetUnit::Values, knob: None, ..
        })) if limit == Some(u64::from(max_domain_for_arity(3))) && observed == u64::from(program.domain))
        );

        let mut program = closure(4);
        program.facts[0].tuple[0] = program.domain;
        assert_eq!(
            admit(&program).err(),
            Some(Error::DatalogSource(SourceRefusal {
                object: SourceObject::Fact { index: 0 },
                requirement: SourceRequirement::FactValuesInDomain,
            }))
        );

        let relations = [
            PreparedRelation {
                name: "edge",
                arity: 1,
                input: true,
            },
            PreparedRelation {
                name: "path",
                arity: 1,
                input: false,
            },
        ];
        let slots = [Slot::Variable(0)];
        let body = [PreparedAtom {
            relation: 0,
            slots: &slots,
        }];
        let rule = PreparedRule {
            head: PreparedAtom {
                relation: 1,
                slots: &slots,
            },
            body: &body,
            variables: 1,
        };
        let too_many_rules = vec![rule; MAX_RULES + 1];
        let facts: [&[u32]; 2] = [&[], &[]];
        assert!(matches!(
            admit_prepared(&PreparedSource {
                domain: 2,
                relations: &relations,
                rules: &too_many_rules,
                facts: &facts,
            }),
            Err(Error::DatalogBudget(BudgetRefusal {
                bound: BudgetBound::RuleCount,
                object: BudgetObject::Rules,
                limit: Some(limit),
                observed,
                unit: BudgetUnit::Items,
                knob: None,
                ..
            })) if limit == MAX_RULES as u64 && observed == (MAX_RULES + 1) as u64
        ));

        let too_many_variables = [PreparedRule {
            variables: (MAX_VARIABLES + 1) as u8,
            ..rule
        }];
        assert!(matches!(
            admit_prepared(&PreparedSource {
                domain: 2,
                relations: &relations,
                rules: &too_many_variables,
                facts: &facts,
            }),
            Err(Error::DatalogBudget(BudgetRefusal {
                bound: BudgetBound::Variables,
                object: BudgetObject::Rule { index: 0 },
                limit: Some(limit),
                observed,
                unit: BudgetUnit::Items,
                knob: None,
                ..
            })) if limit == MAX_VARIABLES as u64 && observed == (MAX_VARIABLES + 1) as u64
        ));
    }

    /// The grounded path's carrier is a binary product, so a body of three
    /// atoms has no grounded form; this module admits it under the Datalog
    /// schema, and under the grounded schema `ground` refuses it for its body
    /// and this module for its schema. See [`MAX_BODY`].
    #[test]
    fn a_three_atom_body_is_admitted_here_and_refused_by_the_grounded_path() {
        let mut program = closure(4);
        program.rules = parse_rules("path(x,w) :- edge(x,y), edge(y,z), edge(z,w).").unwrap();
        assert_eq!(admit(&program).unwrap().rules[0].body.len(), 3);
        program.schema = SCHEMA.to_owned();
        assert_eq!(rule_contract::ground(&program).err(), Some(Error::Source));
        assert_eq!(admit(&program).err(), Some(Error::Schema));
    }

    /// A four-atom body is admitted when its variables fit and refused on the
    /// **variable** count when they do not, which is the bound that really
    /// decides how wide an n-ary body may be (see [`MAX_BODY`]).
    #[test]
    fn the_variable_budget_binds_before_the_body_length_does() {
        let mut program = closure(8);
        program.facts.clear();
        // Four binary atoms in a chain: five distinct variables, inside eight.
        program.rules =
            parse_rules("path(a,e) :- edge(a,b), edge(b,c), edge(c,d), edge(d,e).").unwrap();
        let admitted = admit(&program).unwrap();
        assert_eq!(admitted.rules[0].body.len(), MAX_BODY);
        assert_eq!(admitted.rules[0].variables, 5);
        // Four binary atoms with nothing shared: eight distinct variables, at
        // the bound, and the head takes no ninth.
        program.rules =
            parse_rules("path(a,h) :- edge(a,b), edge(c,d), edge(e,f), edge(g,h).").unwrap();
        assert_eq!(
            admit(&program).unwrap().rules[0].variables,
            MAX_VARIABLES as u8
        );
        // Three ternary atoms with nothing shared: nine, one over.
        program.relations[0].arity = 3;
        program.relations[1].arity = 3;
        program.rules =
            parse_rules("path(a,b,c) :- edge(a,b,c), edge(d,e,f), edge(g,h,i).").unwrap();
        assert!(matches!(admit(&program), Err(Error::DatalogBudget(_))));
    }

    /// A universe above what a `u64` holds is admitted, not refused: the
    /// evaluator addresses such a relation from its rows, and `universe`
    /// saturates rather than overflowing.
    #[test]
    fn a_universe_beyond_u64_is_admitted_and_saturates() {
        assert_eq!(universe(max_domain_for_arity(4), 4), u64::MAX);
        assert_eq!(
            universe(max_domain_for_arity(2), 2),
            (u64::from(u32::MAX)).pow(2)
        );
        let mut program = closure(max_domain_for_arity(4));
        program.relations[0].arity = 4;
        program.relations[1].arity = 4;
        program.facts.clear();
        program.rules = parse_rules("path(w,x,y,z) :- edge(w,x,y,z).").unwrap();
        let admitted = admit(&program).unwrap();
        assert_eq!(admitted.relations[0].universe, u64::MAX);
    }

    /// The fact-record-free admission sorts and deduplicates exactly as the
    /// recorded form describes, borrows a relation supplied already sorted
    /// and distinct, and both give one identity and one encoding. The
    /// relation names have odd lengths, so the tuple words cross the hash
    /// window's edge unaligned.
    #[test]
    fn the_admission_without_fact_records_is_the_recorded_one() {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move |bound: u32| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % u64::from(bound)) as u32
        };
        for arity in 1..=MAX_ARITY as u8 {
            let domain = 37u32;
            let shuffled: Vec<u32> = (0..3001 * usize::from(arity))
                .map(|_| next(domain))
                .collect();
            let mut reference: Vec<Vec<u32>> = shuffled
                .chunks_exact(usize::from(arity))
                .map(<[u32]>::to_vec)
                .collect();
            reference.sort_unstable();
            reference.dedup();
            let sorted: Vec<u32> = reference.iter().flatten().copied().collect();
            let relations = [
                PreparedRelation {
                    name: "abc",
                    arity,
                    input: true,
                },
                PreparedRelation {
                    name: "d",
                    arity: 2,
                    input: true,
                },
            ];
            let pairs = [5u32, 1, 2, 9];
            let source = |facts: &[u32]| {
                admit_prepared_facts(&PreparedSource {
                    domain,
                    relations: &relations,
                    rules: &[],
                    facts: &[facts, &pairs],
                })
                .unwrap()
                .facts
                .iter()
                .map(|rows| matches!(rows, Cow::Borrowed(_)))
                .collect::<Vec<_>>()
            };
            assert_eq!(source(&shuffled), [false, false], "arity {arity}");
            assert_eq!(source(&sorted), [true, false], "arity {arity}");

            let from_shuffled = PreparedSource {
                domain,
                relations: &relations,
                rules: &[],
                facts: &[&shuffled, &pairs],
            };
            let from_sorted = PreparedSource {
                facts: &[&sorted, &pairs],
                ..from_shuffled
            };
            let lean = admit_prepared_facts(&from_shuffled).unwrap();
            assert_eq!(lean.facts[0][..], sorted[..], "arity {arity}");
            assert_eq!(lean.facts[1][..], [2, 9, 5, 1]);
            assert_eq!(lean, admit_prepared_facts(&from_sorted).unwrap());
            let admitted = admit_prepared(&from_shuffled).unwrap();
            assert_eq!(admitted, lean.to_admitted());
            assert_eq!(
                admitted.fact_count as usize,
                reference.len() + 2,
                "arity {arity}"
            );
            let bytes = encode_prepared(&admitted).unwrap();
            assert_eq!(encode_prepared_facts(&lean).unwrap(), bytes);
            assert_eq!(prepared_identity(&bytes), lean.source_id);
            assert_eq!(
                PreparedFacts::from_admitted(decode_prepared(&bytes).unwrap()).unwrap(),
                lean
            );
            // The identity computed apart from admission is the same hash.
            let mut deferred = admit_prepared_facts_without_identity(&from_shuffled).unwrap();
            assert_eq!(deferred.source_id, [0; 32]);
            deferred.source_id = prepared_facts_identity(
                deferred.domain,
                &deferred.relations,
                &deferred.rules,
                &deferred.facts,
            );
            assert_eq!(deferred, lean);
        }
    }
}
