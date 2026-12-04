//! Lowering of the admitted parse output into an owned relational IR.
//!
//! This is the third measured boundary of the frontend, after scanning and
//! parsing (`REL00xx`–`REL03xx`) and semantic admission (`REL04xx`). It walks
//! the compact node pool the parser produced — reading the source only to
//! compare and record name spellings — and produces a compact, typed,
//! stratum-aware relational IR (the RIR). The stratified evaluator builds a
//! canonical prepared source for each layer directly from this IR and checks
//! both its derivation trace and ranked certificate for support and whole-model
//! closure. Those certificates establish the positive layer's least model;
//! complements, filters, aggregates and their source/layer provenance require
//! the separate Rel checks specified in ADR 0004. Parsing or lowering alone
//! grants no certificate authority. `REL05xx` is this stage's
//! range and no earlier stage uses it.
//!
//! The layering and passes follow this pipeline:
//!
//! ```text
//! admitted node pool -> build (flatten modules, distribute disjunction)
//!                    -> normalize, range restriction, bind
//!                    -> stratify, apply body policy, close the domain
//!                    -> RIR, normalized
//! ```
//!
//! `bind` is the pass per-column domains consume: it records, for every
//! rule-local variable, the columns of the positive body literals that bind it,
//! before body shaping rewrites bodies into chains over auxiliaries. The
//! closing pass then orders the value dictionary by typed-literal kind so each
//! kind occupies a contiguous dense id range.
//!
//! Nothing here depends on any crate outside the standard library, because the
//! native/WASM parity replay compiles this source tree on its own with `rustc`
//! and no Cargo graph. The private evaluator consumes this RIR to build each
//! layer's prepared source; this frontend remains independently compilable.
//!
//! Allocation: every pool is reserved by `Workspace::new`. The passes push into
//! fixed capacity and return a bounded `LowerFailure` when a pool or a backend
//! budget runs out; no pass grows a pool and no pass allocates.

use super::{ErrorCode, Failure, Kind, Limits, Node, Workspace, NONE};

mod build;
pub mod integer_arithmetic;
mod passes;
mod weighted_shape;

pub use weighted_shape::{recognize, recognize_pairs, WeightedPair};
pub use weighted_shape::{refuse, refuse_span};

/// The owner of a top-level definition or module. Mirrors `admit::TOP` so the
/// two stages agree about what "the top level" is without either depending on
/// the other's private constants.
pub const TOP: u32 = (1 << 31) - 1;

/// A byte range, used both for source spans and for half-open pool ranges.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

const _: () = assert!(std::mem::size_of::<Span>() == 8 && std::mem::align_of::<Span>() == 4);

/// What a relation is. Input relations carry source or caller-supplied seed
/// facts; derived relations are produced by rules, and auxiliary relations
/// implement the selected body-shaping policy.
pub const REL_INPUT: u8 = 0;
pub const REL_DERIVED: u8 = 1;
pub const REL_AUXILIARY: u8 = 2;

/// Column types retained by the RIR for typed readout and per-column domain
/// analysis.
pub const TYPE_UNKNOWN: u8 = 0;
pub const TYPE_INT: u8 = 1;
pub const TYPE_TEXT: u8 = 2;
pub const TYPE_ENTITY: u8 = 3;
pub const TYPE_BOOL: u8 = 4;
/// Two constants of different types were seen in this column.
pub const TYPE_MIXED: u8 = 5;

/// Literal signs. The RIR retains positive, negative, comparison and aggregate
/// forms. Range restriction checks their variables, stratification accounts
/// for their dependencies, and the evaluator materializes non-positive forms
/// as prepared relations at layer boundaries.
pub const SIGN_POSITIVE: u8 = 0;
pub const SIGN_NEGATIVE: u8 = 1;
pub const SIGN_COMPARISON: u8 = 2;
pub const SIGN_AGGREGATE: u8 = 3;
/// A cost-defining equality `target = term + …`, preserved for the weighted
/// Rel route. Term zero is the target; remaining terms are summands.
pub const SIGN_COST_DEFINITION: u8 = 4;
/// The maximum number of literal or variable addends in a cost definition.
pub const MAX_COST_SUMMANDS: u8 = 16;

/// Term kinds. `Wild` exists only between `build` and `project`; projection
/// materializes every wildcard of a positive literal as a fresh rule-local
/// variable, and a wildcard anywhere else is rejected before it.
pub const TERM_VARIABLE: u8 = 0;
pub const TERM_CONSTANT: u8 = 1;
pub const TERM_WILDCARD: u8 = 2;

/// Typed literal kinds of the value dictionary.
pub const VALUE_INT: u8 = 1;
pub const VALUE_TEXT: u8 = 2;
pub const VALUE_ENTITY: u8 = 3;
pub const VALUE_BOOL: u8 = 4;

/// Aggregate operators an `Aggregate` literal may carry, in its `op` field.
///
/// All four are computed over the certified closure of the aggregated relation
/// at a layer boundary, so none of them needs a carrier the core does not have:
/// `count` is a cardinality, and `min`, `max` and `sum` are over the integer
/// payloads of the aggregated column's dictionary values. The min-plus carrier
/// the core does have is for a min over *sums*, which this fragment cannot
/// write; the report's "Semantics adopted" says why it is deferred rather than
/// selected.
pub const AGG_COUNT: u8 = 1;
pub const AGG_MIN: u8 = 2;
pub const AGG_MAX: u8 = 3;
pub const AGG_SUM: u8 = 4;
/// Checked pair transforms use columns zero and one as operands, followed by
/// a signed integer result. They share aggregate preparation and evidence.
pub const ARITH_ADD: u8 = 5;
pub const ARITH_SUBTRACT: u8 = 6;
pub const ARITH_MULTIPLY: u8 = 7;

/// The spelling of each aggregate operator, which is also how the build pass
/// recognizes one.
pub const AGG_NAMES: [(&[u8], u8); 4] = [
    (b"count", AGG_COUNT),
    (b"min", AGG_MIN),
    (b"max", AGG_MAX),
    (b"sum", AGG_SUM),
];

/// Comparison operators a `Comparison` literal may carry.
pub const CMP_EQ: u8 = 1;
pub const CMP_NE: u8 = 2;
pub const CMP_LT: u8 = 3;
pub const CMP_LE: u8 = 4;
pub const CMP_GT: u8 = 5;
pub const CMP_GE: u8 = 6;

/// One relation of the IR: where it is spelled, what it is, how wide it is and
/// which stratum computes it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Relation {
    /// The declaring name's byte span in the source.
    pub start: u32,
    pub end: u32,
    /// The declaring item's byte offset, used as the secondary span.
    pub site: u32,
    /// First index into the name-part pool; `parts` entries, outermost module
    /// spelling first and the relation's own spelling last.
    pub name: u32,
    /// First index into the column-type pool; `arity` entries.
    pub columns: u32,
    /// Node id of the owning module, or [`TOP`].
    pub module: u32,
    pub parts: u8,
    pub arity: u8,
    pub kind: u8,
    pub flags: u8,
    pub stratum: u16,
    /// High half of the `(owner, spelling)` hash, so a probe of the relation
    /// index rejects a colliding slot without entering the spelling byte loop.
    /// Not part of the canonical form: it is a property of the index, not of
    /// the lowered program.
    pub filter: u16,
}

const _: () =
    assert!(std::mem::size_of::<Relation>() == 32 && std::mem::align_of::<Relation>() == 4);

/// A relation whose arity was fixed by a declaration or a first application.
pub const RELATION_FIXED: u8 = 1;
/// A relation that some rule derives.
pub const RELATION_DERIVED_BY_RULE: u8 = 2;
/// A relation some rule reads through a negative literal, so the stratified
/// backend must materialize its finite complement. Set by the closing pass.
pub const RELATION_NEGATED: u8 = 4;
/// A relation the `forall` desugaring introduced: the witness of the negated
/// existential, filtered from readout and kept in the certificate.
pub const RELATION_WITNESS: u8 = 8;
/// A relation some rule aggregates over, so the stratified backend computes the
/// aggregate from its certified closure at the boundary between layers. Set by
/// the closing pass, like [`RELATION_NEGATED`].
pub const RELATION_AGGREGATED: u8 = 16;

/// One rule: a head literal and a half-open body-literal range.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    /// Literal id of the head.
    pub head: u32,
    /// Half-open body-literal range.
    pub first: u32,
    pub last: u32,
    /// Node id of the definition this rule came from.
    pub origin: u32,
    /// First index into the variable pool; `variables` entries.
    pub vars: u32,
    /// First index into the join-order pool; `last - first` entries. This order
    /// guides the shape of a binarized chain; the core planner chooses the
    /// execution join order for each resulting rule.
    pub order: u32,
    /// Which `;` branch of the definition produced this rule.
    pub disjunct: u16,
    pub stratum: u16,
    pub variables: u8,
    pub flags: u8,
    pub reserved: u16,
}

const _: () = assert!(std::mem::size_of::<Rule>() == 32 && std::mem::align_of::<Rule>() == 4);

/// A rule binarization produced, rather than one the source wrote.
pub const RULE_SYNTHETIC: u8 = 1;
/// A rule whose body binarization rewrote.
pub const RULE_BINARIZED: u8 = 2;

/// A staged literal that is the negated quantified formula of a `forall`, whose
/// two guard fields hold its staged range. Cleared when `distribute`
/// replaces it with a negative literal over the witness relation.
pub const LITERAL_FORALL: u8 = 1;
/// A staged scoped negation; its guard-first word holds an inner form root.
pub const LITERAL_FORMULA_NOT: u8 = 2;
/// A directed singleton-domain alias, consumed before variable numbering.
pub const LITERAL_SINGLETON: u8 = 4;
/// A staged operand-support marker, consumed before canonical serialization.
pub const LITERAL_ARITHMETIC: u8 = 8;

/// One literal: a relation, a term range and a sign.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Literal {
    pub relation: u32,
    /// First index into the term pool; `arity` entries.
    pub first: u32,
    /// Source span of the literal.
    pub start: u32,
    pub end: u32,
    /// Node id this literal came from.
    pub node: u32,
    pub arity: u8,
    pub sign: u8,
    /// Comparison operator for `SIGN_COMPARISON`, zero otherwise.
    pub op: u8,
    pub flags: u8,
    /// The aggregated argument's column for `SIGN_AGGREGATE`. While a
    /// `LITERAL_FORMULA_NOT` holds an inner form root. When
    /// `LITERAL_FORALL` is staged, this word instead holds the first index of
    /// its guard-literal range. The aggregate column is emitted canonically;
    /// the staged guard index is consumed by `distribute`.
    pub aggregate_column_or_guard_first: u32,
    /// One past the last staged guard literal for `LITERAL_FORALL`. A staged
    /// arithmetic marker stores its zero-placeholder value ID here instead.
    /// Both staging values are consumed before canonical serialization.
    pub guard_last: u32,
}

const _: () = assert!(std::mem::size_of::<Literal>() == 32 && std::mem::align_of::<Literal>() == 4);

/// One rule-local variable's binding sites: the half-open range of
/// [`BindSite`] records naming the positive body literals' columns that bind
/// it.
///
/// Written by the `bind` pass, which runs after range restriction and before
/// binarization, so the sites name the relations the source wrote rather than
/// the auxiliaries binarization introduces. Parallel to the `vars` pool, so a
/// rule's variable `v` is at `rule.vars + v`; the synthetic rules binarization
/// appends share their parent's `vars` base and therefore its binding sites.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VarBinding {
    /// First index into the binding-site pool.
    pub first: u32,
    /// One past the last.
    pub last: u32,
}

const _: () =
    assert!(std::mem::size_of::<VarBinding>() == 8 && std::mem::align_of::<VarBinding>() == 4);

/// One binding site: the column of one positive body literal's relation that
/// holds a variable. This is the provenance a per-column domain is rebuilt
/// from, so it names the relation and the column and nothing about the rule.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindSite {
    /// Relational-IR id of the positive literal's relation.
    pub relation: u32,
    /// The column of that relation which holds the variable.
    pub column: u8,
    pub reserved: [u8; 3],
}

const _: () =
    assert!(std::mem::size_of::<BindSite>() == 8 && std::mem::align_of::<BindSite>() == 4);

/// One argument position.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Term {
    /// Dictionary id for `TERM_CONSTANT`, unused otherwise.
    pub value: u32,
    /// Variable index for `TERM_VARIABLE`: definition-local before projection,
    /// rule-local after it.
    pub var: u16,
    pub kind: u8,
    pub reserved: u8,
}

const _: () = assert!(std::mem::size_of::<Term>() == 8 && std::mem::align_of::<Term>() == 4);

/// One typed literal of the value dictionary.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value {
    /// Integer payload for `VALUE_INT`, `0`/`1` for `VALUE_BOOL`.
    pub int: i64,
    /// Spelling span for `VALUE_TEXT` and `VALUE_ENTITY`.
    pub start: u32,
    pub end: u32,
    pub hash: u32,
    /// Dense id, equal to this entry's own index; carried so that a readout map
    /// built from the dictionary alone needs no second index.
    pub id: u32,
    pub kind: u8,
    pub reserved: [u8; 7],
}

const _: () = assert!(std::mem::size_of::<Value>() == 32 && std::mem::align_of::<Value>() == 8);

/// One tuple of an input relation, as dictionary ids.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fact {
    pub relation: u32,
    /// Half-open range into the fact-value pool.
    pub first: u32,
    pub last: u32,
    /// Source offset of the tuple, for diagnostics.
    pub start: u32,
}

const _: () = assert!(std::mem::size_of::<Fact>() == 16 && std::mem::align_of::<Fact>() == 4);

/// One `module` item of the source, recorded by the declaring pass so that a
/// qualified member spine resolves without a second scan of the node pool.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Module {
    pub node: u32,
    pub start: u32,
    pub end: u32,
    /// Node id of the enclosing module, or [`TOP`].
    pub parent: u32,
}

const _: () = assert!(std::mem::size_of::<Module>() == 16 && std::mem::align_of::<Module>() == 4);

/// One edge of the relation dependency graph: `head -> body relation`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Edge {
    pub target: u32,
    /// The literal that induced the edge, for the `REL0502` primary span.
    pub literal: u32,
}

const _: () = assert!(std::mem::size_of::<Edge>() == 8 && std::mem::align_of::<Edge>() == 4);

/// Tarjan state of one relation.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Component {
    pub index: u32,
    pub low: u32,
    pub comp: u32,
    pub flags: u32,
}

const _: () =
    assert!(std::mem::size_of::<Component>() == 16 && std::mem::align_of::<Component>() == 4);

/// One node of a definition's formula tree, in post-order.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Form {
    pub a: u32,
    pub b: u32,
    pub kind: u32,
    pub reserved: u32,
}

const _: () = assert!(std::mem::size_of::<Form>() == 16 && std::mem::align_of::<Form>() == 4);

pub(super) const FORM_TRUE: u32 = 0;
pub(super) const FORM_LITERAL: u32 = 1;
pub(super) const FORM_AND: u32 = 2;
pub(super) const FORM_OR: u32 = 3;

/// One variable in scope while a definition's body is built.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(super) struct Binding {
    pub start: u32,
    pub end: u32,
    pub var: u16,
    pub flags: u16,
    pub reserved: u32,
}

const _: () = assert!(std::mem::size_of::<Binding>() == 16 && std::mem::align_of::<Binding>() == 4);

/// A module parameter, bound in every body the module owns.
pub(super) const BIND_MODULE: u16 = 1;
/// A definition parameter, which is a head column.
pub(super) const BIND_PARAMETER: u16 = 2;
/// An `exists` or abstraction binder, projected away.
pub(super) const BIND_EXISTENTIAL: u16 = 4;

/// One entry of the build pass's explicit traversal stack.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(super) struct Task {
    pub node: u32,
    pub stage: u32,
    pub a: u32,
    pub mark: u32,
}

const _: () = assert!(std::mem::size_of::<Task>() == 16 && std::mem::align_of::<Task>() == 4);

/// Which budget a `REL0503` names, or — for the one variant that is not a
/// budget — which shape another code refuses when the code alone does not say.
///
/// New variants are appended, so no earlier discriminant moves. The field is not
/// part of the canonical form.
#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Budget {
    None,
    Relations,
    Rules,
    Literals,
    Terms,
    Values,
    Facts,
    Arity,
    Variables,
    Domain,
    Disjuncts,
    Depth,
    Parts,
    Columns,
    BodyAtoms,
    /// Not a budget: the shape a `REL0504` refuses when binarization reaches a
    /// conjunction of ground atoms, which is a truth value the rule contract
    /// cannot carry. It selects that code's own note and never reports numbers.
    GroundBody,
    /// Complement facts of one negated relation, `domain^arity`. The stratified
    /// backend materializes them, so the bound is checked at the close with its
    /// numbers before anything evaluates.
    Complement,
    /// Not a budget: the shape a `REL0504` refuses when a `forall` has no free
    /// variable, so its witness relation would be nullary.
    ClosedForall,
    /// Tuples one layer's program holds over every relation it declares. The
    /// route used to be stopped here by the canonical bytes of the layer's
    /// serialized contract program; the prepared constructor serializes
    /// nothing, so what is bounded is the materialization itself.
    LayerTuples,
    /// Candidate pairs of one comparison literal, `|D₀| · |D₁|`. The backend
    /// materializes the pairs the operator accepts as a filter relation, so the
    /// product is checked with its numbers before anything is built, exactly as
    /// a complement's is.
    Filter,
    /// Rows admitted for one relation in one demand-evaluation layer.
    RowCapacity,
    /// A closed compound negation would require a nullary witness.
    ClosedNegation,
}

impl Budget {
    pub const fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Relations => "relations",
            Self::Rules => "rules",
            Self::Literals => "literals",
            Self::Terms => "terms",
            Self::Values => "dictionary values",
            Self::Facts => "facts",
            Self::Arity => "relation arity",
            Self::Variables => "variables in one rule",
            Self::Domain => "domain",
            Self::Disjuncts => "disjuncts of one definition",
            Self::Depth => "lowering traversal depth",
            Self::Parts => "name parts",
            Self::Columns => "column types",
            Self::BodyAtoms => "body atoms after binarization",
            Self::GroundBody => "a conjunction of ground atoms",
            Self::Complement => "complement facts of one negated relation",
            Self::ClosedForall => "a forall with no free variable",
            Self::LayerTuples => "tuples of one layer's program",
            Self::Filter => "candidate pairs of one comparison",
            Self::RowCapacity => "rows of one relation in one layer",
            Self::ClosedNegation => "a formula negation with no free variable",
        }
    }
}

/// A lowering failure: the offending construct, the declaration it contradicts,
/// and — for `REL0503` — the budget, what the program needs and what is
/// admitted. Separate from the compact syntax [`Failure`] and from admission's
/// `SemanticFailure` so that neither of those paths is touched by lowering.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LowerFailure {
    /// Primary span: the offending construct.
    pub start: u32,
    pub end: u32,
    /// Secondary span: the definition header or module header that declares
    /// what the primary span contradicts, or [`NONE`].
    pub related: u32,
    /// What the program needs, for `REL0503`.
    pub found: u32,
    /// What the backend or the workspace admits, for `REL0503`.
    pub limit: u32,
    pub code: ErrorCode,
    pub budget: Budget,
}

const _: () =
    assert!(std::mem::size_of::<LowerFailure>() == 24 && std::mem::align_of::<LowerFailure>() == 4);

impl LowerFailure {
    pub fn at(code: ErrorCode, start: u32, end: u32, related: u32) -> Self {
        Self {
            start,
            end,
            related,
            found: 0,
            limit: 0,
            code,
            budget: Budget::None,
        }
    }

    pub fn budget(budget: Budget, found: u32, limit: u32, span: Span, related: u32) -> Self {
        Self {
            start: span.start,
            end: span.end,
            related,
            found,
            limit,
            code: ErrorCode::BackendBudget,
            budget,
        }
    }

    /// The compact syntax-failure view, for the shared diagnostic renderer.
    /// The budget numbers are not carried across; `enrich_lowering` renders
    /// them as a note beside what `enrich` produces.
    pub fn as_failure(self) -> Failure {
        Failure {
            start: self.start,
            end: self.end,
            related: self.related,
            code: self.code,
            expected: Kind::Eof,
        }
    }
}

/// What one lowering produced. A witness for the measurement driver and a
/// summary for callers; it carries no authority to execute anything.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lowering {
    pub relations: u32,
    pub inputs: u32,
    pub derived: u32,
    pub auxiliaries: u32,
    pub rules: u32,
    pub literals: u32,
    pub terms: u32,
    pub facts: u32,
    pub values: u32,
    pub strata: u32,
    pub domain: u32,
    /// Rules beyond one per definition, produced by disjunction distribution.
    pub distributed: u32,
    /// Rules whose body binarization rewrote.
    pub binarized: u32,
    /// Negative body literals, over every rule.
    pub negated: u32,
    /// Relations some rule negates, each of which the stratified backend
    /// materializes a complement for.
    pub complements: u32,
    /// Witness relations the `forall` desugaring introduced.
    pub witnesses: u32,
    /// Comparison body literals, over every rule. Each becomes a positive atom
    /// over a materialized filter relation.
    pub comparisons: u32,
    /// Aggregate body literals, over every rule. Each becomes a positive atom
    /// over a relation computed at a layer boundary.
    pub aggregates: u32,
    /// Relations some rule aggregates over.
    pub aggregated: u32,
    /// Canonical fingerprint of the normalized IR. Not a certificate.
    pub fingerprint: u64,
}

/// How long a rule body the lowering leaves for the backend to join.
///
/// Binarization was a historical necessity when the core rule contract held at
/// most two body atoms, so a longer body had to become a chain through
/// auxiliary relations and every intermediate tuple of that chain was a derived
/// tuple the evaluator materialized. The contract now holds up to [`MAX_BODY`]
/// atoms and the demand-driven evaluator joins them directly, so the choice is
/// a policy — and keeping both makes the binarized program a control for the
/// same source.
///
/// The policy decides one number: how many atoms a body may keep. A body longer
/// than that still becomes a chain, through the same pass, the same auxiliaries
/// and the same join order; under [`BodyPolicy::Nary`] the chain simply stops
/// when the remaining body fits.
///
/// The default is [`BodyPolicy::Nary`]: on multi-atom bodies, joining directly
/// avoids materializing intermediate tuples and lowers rounds, instructions,
/// and workspace reservation. [`BodyPolicy::Binarize`] remains available as an
/// explicit policy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BodyPolicy {
    /// Every body of more than two atoms becomes a chain of two-atom rules.
    /// The shape milestone (a) shipped, kept as the measured control: it is
    /// what the pinned fixture suite asserts and what a receipt taken before
    /// 2026-09-17 replays under.
    Binarize,
    /// A body of up to [`MAX_BODY`] atoms is left for the backend to join, and
    /// only a longer one is chained, down to that length rather than to two.
    /// The default since 2026-09-17, by Tavis's decision.
    #[default]
    Nary,
}

impl BodyPolicy {
    /// The longest body this policy leaves unchained.
    pub const fn keep(self) -> u32 {
        match self {
            BodyPolicy::Binarize => 2,
            BodyPolicy::Nary => MAX_BODY,
        }
    }
}

/// The relational IR and every pool its passes traverse in place.
///
/// All capacity is reserved by `Workspace::new` from [`Limits`]; `lower`
/// checks the admission counts against that capacity before any pass runs and
/// reports `REL0503` with the numbers when they do not fit.
#[derive(Clone, Debug, Default)]
pub struct Rir {
    /// The capacities that admitted and lowered the source. They affect only
    /// whether work fits, not the normalized program or its fingerprint.
    source_limits: super::Limits,
    /// The body policy used by the most recent lowering. This is preparation
    /// metadata, not part of the canonical relational program encoding.
    body_policy: BodyPolicy,
    /// Whether the current lowering contains a cost-defining equality.
    /// Preparation metadata, not part of the canonical relational program.
    has_cost_definitions: bool,
    /// Whether rule construction contains singleton-domain aliases.
    has_singletons: bool,
    relations: Vec<Relation>,
    /// Name parts of every relation, outermost module spelling first.
    names: Vec<Span>,
    /// The mangled backend name of each relation, as a range into `mangled`.
    /// Written by the closing pass; parallel to `relations`.
    output: Vec<Span>,
    mangled: Vec<u8>,
    columns: Vec<u8>,
    rules: Vec<Rule>,
    literals: Vec<Literal>,
    terms: Vec<Term>,
    /// Source span of each term, parallel to `terms`. Read only by the
    /// projection and range-restriction passes and by diagnostics, so it stays
    /// out of the 8-byte `Term` record the traversals keep in registers.
    term_spans: Vec<Span>,
    /// Source span of each rule-local variable, by first occurrence.
    vars: Vec<Span>,
    /// Body literals of each rule in the left-deep join order.
    order: Vec<u32>,
    values: Vec<Value>,
    /// Text/entity source spellings concatenated in normalized dictionary order.
    /// Value kinds and spelling lengths delimit this owned canonical payload.
    value_bytes: Vec<u8>,
    /// Open-addressed index over `values`, holding id + 1 and zero for empty.
    value_index: Vec<u32>,
    /// The dense id each interned value takes after the closing pass orders the
    /// dictionary by type, indexed by the id interning gave it. Scratch of that
    /// one pass; nothing reads it afterwards.
    value_rank: Vec<u32>,
    /// The dictionary in its ordered form, written once by the closing pass and
    /// swapped into `values`.
    value_order: Vec<Value>,
    /// Binding sites per rule-local variable, parallel to `vars`.
    bindings: Vec<VarBinding>,
    /// The binding sites themselves, ranged into by `bindings`.
    bind_sites: Vec<BindSite>,
    /// Open-addressed index over `relations`, keyed by owning module and
    /// spelling, holding id + 1 and zero for empty. The pool holds at most one
    /// relation per `(owner, spelling)` — `declare` looks one up before
    /// declaring it, and several `def` clauses of one relation share it — so
    /// this index answers exactly what the linear scan it replaced answered.
    relation_index: Vec<u32>,
    /// Open-addressed index over the mangled backend names written by the
    /// closing pass, holding relation id + 1 and zero for empty, so that the
    /// collision check reads one probe rather than every earlier name. Sized
    /// and cleared by `mangle`, which is the only pass that writes it, so a
    /// lowering that never reaches the close does not pay for it.
    mangled_index: Vec<u32>,
    facts: Vec<Fact>,
    fact_values: Vec<u32>,

    // Work pools. Cleared per definition or per pass; never grown.
    modules: Vec<Module>,
    chain: Vec<u32>,
    forms: Vec<Form>,
    form_first: Vec<u32>,
    form_last: Vec<u32>,
    stage_literals: Vec<Literal>,
    stage_terms: Vec<Term>,
    stage_term_spans: Vec<Span>,
    scope: Vec<Binding>,
    tasks: Vec<Task>,
    results: Vec<u32>,
    conjuncts: Vec<Span>,
    members: Vec<u32>,
    edge_offsets: Vec<u32>,
    edges: Vec<Edge>,
    components: Vec<Component>,
    component_stack: Vec<u32>,
    frames: Vec<Span>,
    var_map: Vec<u16>,

    domain: u32,
    strata: u32,
    /// Half-open dense id range the dictionary's values of each typed-literal
    /// kind occupy, indexed by that kind. The closing pass orders the dictionary
    /// by kind, so each range is contiguous and a column of a known type selects
    /// its own sub-range of the domain with two integers.
    type_ranges: [Span; TYPE_KINDS],
    limits: Limits,
}

/// Typed-literal kinds the dictionary partitions into, one more than the
/// largest [`VALUE_BOOL`] discriminant so a kind indexes the table directly.
pub const TYPE_KINDS: usize = VALUE_BOOL as usize + 1;

fn reserve<T>(pool: &mut Vec<T>, count: usize) -> Result<(), std::collections::TryReserveError> {
    pool.try_reserve_exact(count)
}

impl Rir {
    /// Return the capacities captured from the source workspace at lowering.
    /// These limits affect whether input fits, not the normalized program or
    /// its canonical fingerprint.
    pub fn source_limits(&self) -> super::Limits {
        self.source_limits
    }

    /// Clone a cold predecessor subprogram while preserving the original
    /// relation IDs and all referenced flat-pool ranges. The caller supplies
    /// masks computed from normalized rule dependencies; both masks must have
    /// one entry for every rule or fact in this RIR.
    ///
    /// # Panics
    ///
    /// Panics if either mask length differs from the corresponding RIR count.
    pub fn clone_filtered(&self, keep_rules: &[bool], keep_facts: &[bool]) -> Self {
        assert_eq!(keep_rules.len(), self.rules.len());
        assert_eq!(keep_facts.len(), self.facts.len());
        let mut filtered = self.clone();
        filtered.rules = self
            .rules
            .iter()
            .zip(keep_rules)
            .filter_map(|(&rule, &keep)| keep.then_some(rule))
            .collect();
        filtered.facts = self
            .facts
            .iter()
            .zip(keep_facts)
            .filter_map(|(&fact, &keep)| keep.then_some(fact))
            .collect();
        filtered
    }

    /// The body policy that produced this relational program.
    pub fn body_policy(&self) -> BodyPolicy {
        self.body_policy
    }

    /// Whether the current RIR contains a weighted cost-definition literal.
    pub fn has_cost_definitions(&self) -> bool {
        self.has_cost_definitions
    }

    pub(super) fn new(limits: Limits) -> Result<Self, std::collections::TryReserveError> {
        let mut r = Self {
            limits,
            ..Self::default()
        };
        let overflow = super::reservation_overflow;
        let relations = usize::try_from(limits.relations).map_err(|_| overflow())?;
        let rules = usize::try_from(limits.rules).map_err(|_| overflow())?;
        let literals = usize::try_from(limits.literals).map_err(|_| overflow())?;
        let terms = usize::try_from(limits.terms).map_err(|_| overflow())?;
        let values = usize::try_from(limits.values).map_err(|_| overflow())?;
        let depth = usize::try_from(limits.depth).map_err(|_| overflow())?;
        let binders = usize::try_from(limits.binders).map_err(|_| overflow())?;
        let value_bytes = usize::try_from(limits.source_bytes).map_err(|_| overflow())?;
        let names = relations.checked_mul(4).ok_or_else(overflow)?;
        let mangled = relations.checked_mul(24).ok_or_else(overflow)?;
        let columns = relations
            .checked_mul(usize::from(MAX_ARITY))
            .ok_or_else(overflow)?;
        let variables = rules
            .checked_mul(usize::from(MAX_VARIABLES))
            .ok_or_else(overflow)?;
        let fact_values = values
            .checked_mul(usize::from(MAX_ARITY))
            .ok_or_else(overflow)?;
        let chain = depth.checked_add(1).ok_or_else(overflow)?;
        let traversal = depth.checked_mul(2).ok_or_else(overflow)?;
        let edge_offsets = relations.checked_add(1).ok_or_else(overflow)?;
        let value_index = super::checked_index_slots(limits.values)?;
        let relation_index = super::checked_index_slots(limits.relations)?;
        reserve(&mut r.relations, relations)?;
        reserve(&mut r.names, names)?;
        reserve(&mut r.output, relations)?;
        reserve(&mut r.mangled, mangled)?;
        reserve(&mut r.columns, columns)?;
        reserve(&mut r.rules, rules)?;
        reserve(&mut r.literals, literals)?;
        reserve(&mut r.terms, terms)?;
        reserve(&mut r.term_spans, terms)?;
        reserve(&mut r.vars, variables)?;
        reserve(&mut r.order, literals)?;
        reserve(&mut r.values, values)?;
        reserve(&mut r.value_bytes, value_bytes)?;
        reserve(&mut r.value_index, value_index)?;
        reserve(&mut r.value_rank, values)?;
        reserve(&mut r.value_order, values)?;
        reserve(&mut r.bindings, variables)?;
        reserve(&mut r.bind_sites, terms)?;
        reserve(&mut r.relation_index, relation_index)?;
        reserve(&mut r.mangled_index, relation_index)?;
        reserve(&mut r.facts, values)?;
        reserve(&mut r.fact_values, fact_values)?;
        reserve(&mut r.modules, relations)?;
        reserve(&mut r.chain, chain)?;
        reserve(&mut r.forms, literals)?;
        reserve(&mut r.form_first, literals)?;
        reserve(&mut r.form_last, literals)?;
        reserve(&mut r.stage_literals, literals)?;
        reserve(&mut r.stage_terms, terms)?;
        reserve(&mut r.stage_term_spans, terms)?;
        reserve(&mut r.scope, binders)?;
        reserve(&mut r.tasks, traversal)?;
        reserve(&mut r.results, traversal)?;
        reserve(&mut r.conjuncts, rules)?;
        reserve(&mut r.members, terms)?;
        reserve(&mut r.edge_offsets, edge_offsets)?;
        reserve(&mut r.edges, literals)?;
        reserve(&mut r.components, relations)?;
        reserve(&mut r.component_stack, relations)?;
        reserve(&mut r.frames, relations)?;
        reserve(&mut r.var_map, binders)?;
        Ok(r)
    }

    pub(super) fn retained_bytes(&self) -> usize {
        use std::mem::size_of;
        self.relations.capacity() * size_of::<Relation>()
            + self.names.capacity() * size_of::<Span>()
            + self.output.capacity() * size_of::<Span>()
            + self.mangled.capacity()
            + self.columns.capacity()
            + self.rules.capacity() * size_of::<Rule>()
            + self.literals.capacity() * size_of::<Literal>()
            + self.terms.capacity() * size_of::<Term>()
            + self.term_spans.capacity() * size_of::<Span>()
            + self.vars.capacity() * size_of::<Span>()
            + self.order.capacity() * size_of::<u32>()
            + self.values.capacity() * size_of::<Value>()
            + self.value_bytes.capacity()
            + self.value_index.capacity() * size_of::<u32>()
            + self.value_rank.capacity() * size_of::<u32>()
            + self.value_order.capacity() * size_of::<Value>()
            + self.bindings.capacity() * size_of::<VarBinding>()
            + self.bind_sites.capacity() * size_of::<BindSite>()
            + self.relation_index.capacity() * size_of::<u32>()
            + self.mangled_index.capacity() * size_of::<u32>()
            + self.facts.capacity() * size_of::<Fact>()
            + self.fact_values.capacity() * size_of::<u32>()
            + self.modules.capacity() * size_of::<Module>()
            + self.chain.capacity() * size_of::<u32>()
            + self.forms.capacity() * size_of::<Form>()
            + self.form_first.capacity() * size_of::<u32>()
            + self.form_last.capacity() * size_of::<u32>()
            + self.stage_literals.capacity() * size_of::<Literal>()
            + self.stage_terms.capacity() * size_of::<Term>()
            + self.stage_term_spans.capacity() * size_of::<Span>()
            + self.scope.capacity() * size_of::<Binding>()
            + self.tasks.capacity() * size_of::<Task>()
            + self.results.capacity() * size_of::<u32>()
            + self.conjuncts.capacity() * size_of::<Span>()
            + self.members.capacity() * size_of::<u32>()
            + self.edge_offsets.capacity() * size_of::<u32>()
            + self.edges.capacity() * size_of::<Edge>()
            + self.components.capacity() * size_of::<Component>()
            + self.component_stack.capacity() * size_of::<u32>()
            + self.frames.capacity() * size_of::<Span>()
            + self.var_map.capacity() * size_of::<u16>()
    }

    /// Page-touch traffic for the cold-start measurement aid. The pools' lengths
    /// stay at zero, so nothing written here is ever read.
    #[cfg(feature = "measurement")]
    pub(super) fn touch(&mut self) -> usize {
        fn fill<T: Copy>(pool: &mut Vec<T>, value: T) -> usize {
            let stride = (4096 / std::mem::size_of::<T>()).max(1);
            let spare = pool.spare_capacity_mut();
            let mut pages = 0;
            let mut i = 0;
            while i < spare.len() {
                spare[i].write(value);
                pages += 1;
                i += stride;
            }
            pages
        }
        let relation = Relation {
            start: 0,
            end: 0,
            site: NONE,
            name: 0,
            columns: 0,
            module: TOP,
            parts: 0,
            arity: 0,
            kind: REL_INPUT,
            flags: 0,
            stratum: 0,
            filter: 0,
        };
        let rule = Rule {
            head: NONE,
            first: 0,
            last: 0,
            origin: NONE,
            vars: 0,
            order: 0,
            disjunct: 0,
            stratum: 0,
            variables: 0,
            flags: 0,
            reserved: 0,
        };
        let literal = Literal {
            relation: NONE,
            first: 0,
            start: 0,
            end: 0,
            node: NONE,
            arity: 0,
            sign: SIGN_POSITIVE,
            op: 0,
            flags: 0,
            aggregate_column_or_guard_first: 0,
            guard_last: 0,
        };
        let term = Term {
            value: 0,
            var: 0,
            kind: TERM_WILDCARD,
            reserved: 0,
        };
        let value = Value {
            int: 0,
            start: 0,
            end: 0,
            hash: 0,
            id: 0,
            kind: VALUE_INT,
            reserved: [0; 7],
        };
        let fact = Fact {
            relation: NONE,
            first: 0,
            last: 0,
            start: 0,
        };
        let edge = Edge {
            target: NONE,
            literal: NONE,
        };
        let binding = Binding {
            start: 0,
            end: 0,
            var: 0,
            flags: 0,
            reserved: 0,
        };
        let task = Task {
            node: NONE,
            stage: 0,
            a: NONE,
            mark: 0,
        };
        fill(&mut self.relations, relation)
            + fill(&mut self.names, Span::default())
            + fill(&mut self.output, Span::default())
            + fill(&mut self.mangled, 0u8)
            + fill(&mut self.columns, 0u8)
            + fill(&mut self.rules, rule)
            + fill(&mut self.literals, literal)
            + fill(&mut self.terms, term)
            + fill(&mut self.term_spans, Span::default())
            + fill(&mut self.vars, Span::default())
            + fill(&mut self.order, 0u32)
            + fill(&mut self.values, value)
            + fill(&mut self.value_index, 0u32)
            + fill(&mut self.value_rank, 0u32)
            + fill(&mut self.value_order, value)
            + fill(&mut self.bindings, VarBinding::default())
            + fill(
                &mut self.bind_sites,
                BindSite {
                    relation: NONE,
                    column: 0,
                    reserved: [0; 3],
                },
            )
            + fill(&mut self.relation_index, 0u32)
            + fill(&mut self.mangled_index, 0u32)
            + fill(&mut self.facts, fact)
            + fill(&mut self.fact_values, 0u32)
            + fill(
                &mut self.modules,
                Module {
                    node: NONE,
                    start: 0,
                    end: 0,
                    parent: TOP,
                },
            )
            + fill(&mut self.chain, 0u32)
            + fill(&mut self.forms, Form::default())
            + fill(&mut self.form_first, 0u32)
            + fill(&mut self.form_last, 0u32)
            + fill(&mut self.stage_literals, literal)
            + fill(&mut self.stage_terms, term)
            + fill(&mut self.stage_term_spans, Span::default())
            + fill(&mut self.scope, binding)
            + fill(&mut self.tasks, task)
            + fill(&mut self.results, 0u32)
            + fill(&mut self.conjuncts, Span::default())
            + fill(&mut self.members, 0u32)
            + fill(&mut self.edge_offsets, 0u32)
            + fill(&mut self.edges, edge)
            + fill(&mut self.components, Component::default())
            + fill(&mut self.component_stack, 0u32)
            + fill(&mut self.frames, Span::default())
            + fill(&mut self.var_map, 0u16)
    }

    pub fn relations(&self) -> &[Relation] {
        &self.relations
    }
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }
    pub fn literals(&self) -> &[Literal] {
        &self.literals
    }
    pub fn terms(&self) -> &[Term] {
        &self.terms
    }
    pub fn values(&self) -> &[Value] {
        &self.values
    }
    pub fn facts(&self) -> &[Fact] {
        &self.facts
    }
    pub fn fact_values(&self) -> &[u32] {
        &self.fact_values
    }
    pub fn order(&self) -> &[u32] {
        &self.order
    }
    pub fn vars(&self) -> &[Span] {
        &self.vars
    }
    pub fn domain(&self) -> u32 {
        self.domain
    }
    pub fn strata(&self) -> u32 {
        self.strata
    }

    /// The half-open dense id range the dictionary's values of one typed-literal
    /// kind occupy. Empty when the program interned no value of that kind.
    ///
    /// The closing pass orders the dictionary by kind, so this is contiguous by
    /// construction: `type_range(VALUE_INT)` is exactly the integers, in the
    /// order they were interned. It is what a typed readout and a typed column
    /// select with, and it is recorded per complement column so a checker reads
    /// the type sub-range the column was built against without re-deriving it.
    pub fn type_range(&self, kind: u8) -> Span {
        self.type_ranges
            .get(kind as usize)
            .copied()
            .unwrap_or_default()
    }

    /// The binding sites of one rule-local variable: the columns of the
    /// positive body literals of its rule that bind it, as the `bind` pass
    /// recorded them before binarization.
    pub fn binding_sites(&self, rule: u32, variable: u16) -> &[BindSite] {
        let record = self.rules[rule as usize];
        if u32::from(variable) >= u32::from(record.variables) {
            return &[];
        }
        let slot = self.bindings[record.vars as usize + usize::from(variable)];
        &self.bind_sites[slot.first as usize..slot.last as usize]
    }

    /// The mangled backend name of one relation: an ASCII identifier the core
    /// rule contract admits, derived from the flattened source spelling by the
    /// closing pass.
    pub fn name(&self, relation: u32) -> &[u8] {
        let span = self.output[relation as usize];
        &self.mangled[span.start as usize..span.end as usize]
    }

    /// The source name parts of one relation, outermost module spelling first.
    pub fn parts(&self, relation: u32) -> &[Span] {
        let r = self.relations[relation as usize];
        &self.names[r.name as usize..r.name as usize + usize::from(r.parts)]
    }

    /// The column types of one relation.
    pub fn column_types(&self, relation: u32) -> &[u8] {
        let r = self.relations[relation as usize];
        &self.columns[r.columns as usize..r.columns as usize + usize::from(r.arity)]
    }

    /// The terms of one literal.
    pub fn literal_terms(&self, literal: u32) -> &[Term] {
        let l = self.literals[literal as usize];
        &self.terms[l.first as usize..l.first as usize + usize::from(l.arity)]
    }

    /// The body literals of one rule, in source order.
    pub fn body(&self, rule: u32) -> &[Literal] {
        let r = self.rules[rule as usize];
        &self.literals[r.first as usize..r.last as usize]
    }

    /// The body literal ids in the recorded chain-shape order. The core planner
    /// chooses the execution join order for each resulting rule.
    pub fn join_order(&self, rule: u32) -> &[u32] {
        let r = self.rules[rule as usize];
        let count = (r.last - r.first) as usize;
        &self.order[r.order as usize..r.order as usize + count]
    }

    fn clear(&mut self) {
        self.has_cost_definitions = false;
        self.has_singletons = false;
        self.relations.clear();
        self.names.clear();
        self.output.clear();
        self.mangled.clear();
        self.columns.clear();
        self.rules.clear();
        self.literals.clear();
        self.terms.clear();
        self.term_spans.clear();
        self.vars.clear();
        self.order.clear();
        self.values.clear();
        self.value_bytes.clear();
        self.value_rank.clear();
        self.value_order.clear();
        self.bindings.clear();
        self.bind_sites.clear();
        self.type_ranges = [Span::default(); TYPE_KINDS];
        self.facts.clear();
        self.fact_values.clear();
        self.modules.clear();
        self.chain.clear();
        self.forms.clear();
        self.form_first.clear();
        self.form_last.clear();
        self.stage_literals.clear();
        self.stage_terms.clear();
        self.stage_term_spans.clear();
        self.scope.clear();
        self.conjuncts.clear();
        self.members.clear();
        self.edges.clear();
        self.domain = 0;
        self.strata = 0;
        // The two open-addressed indexes are written rather than pushed, so
        // each is sized once inside its reserved capacity and cleared in place
        // afterwards. These are the stage's bulk memory operations and both are
        // outside every traversal; each is proportional to its `Limits` bound
        // and not to the source.
        clear_index(&mut self.value_index, index_slots(self.limits.values));
        clear_index(&mut self.relation_index, index_slots(self.limits.relations));
    }
}

/// Empties one open-addressed index in place, sizing it inside its reserved
/// capacity on the first lowering of a workspace and rewriting the same slots
/// on every later one.
pub(super) fn clear_index(index: &mut Vec<u32>, slots: usize) {
    if index.len() == slots {
        for slot in index.iter_mut() {
            *slot = 0;
        }
    } else {
        index.clear();
        index.resize(slots, 0);
    }
}

/// Slots in an open-addressed index for a pool bound. Twice the bound, rounded
/// up to a power of two, so a probe always meets an empty slot.
pub(super) fn index_slots(values: u32) -> usize {
    ((values as usize).saturating_mul(2))
        .next_power_of_two()
        .max(16)
}

/// The core rule contract's own bounds, restated here so the closing pass can
/// report `REL0503` with the numbers before anything is built and without this
/// dependency-free module depending on the core crate. Each is checked against
/// the core constant by a test in `tests/rel_lowering.rs`.
pub const MAX_ARITY: u8 = 4;
pub const MAX_VARIABLES: u8 = 8;
pub const MAX_RELATIONS: u32 = 64;
pub const MAX_RULES: u32 = 1024;
/// Body atoms the core rule contract admits in one rule.
///
/// Binarization is a [`BodyPolicy`] rather than a necessity for bodies up to
/// four atoms. The grounded path of the core keeps its two-atom bound, which is
/// why a program this backend emits under [`BodyPolicy::Nary`] is evaluated by
/// the demand-driven path and refused by the grounded one.
pub const MAX_BODY: u32 = 4;
/// Largest dictionary cardinality representable by the core domain field; the
/// full `2^32` distinct values of `u32` cannot be expressed as a cardinality.
/// The arity-dependent tuple-key ceiling is [`max_domain_for_arity`].
pub const MAX_DOMAIN: u32 = u32::MAX;

/// Largest dictionary cardinality whose largest packed relation key fits in
/// `u64`, mirrored here because native/WASM parity builds this module without
/// the Cargo dependency graph.
pub const fn max_domain_for_arity(arity: u8) -> u32 {
    match arity {
        1 | 2 => u32::MAX,
        3 => 2_642_245,
        4 => 65_536,
        _ => 0,
    }
}
/// Longest identifier the core admits for a relation name.
pub const MAX_NAME: usize = 64;

/// Lowers the admitted parse output in `w`, or reports the first failure in
/// source order. The node pool must hold a successful parse of `source` that
/// `Workspace::admit` accepted.
pub(super) fn lower<const SIGNED: bool>(
    w: &mut Workspace,
    source: &[u8],
    policy: BodyPolicy,
) -> Result<Lowering, LowerFailure> {
    // The node pool and the IR leave the workspace so that the passes read the
    // nodes through a local slice while writing the IR through another. Each
    // move is three words and allocates nothing; both are moved back on every
    // path.
    let pool = std::mem::take(&mut w.nodes);
    let mut rir = std::mem::take(&mut w.rir);
    rir.source_limits = w.limits;
    let result = run::<SIGNED>(
        &mut rir,
        &pool,
        &w.definitions,
        &w.module_nodes,
        source,
        policy,
    );
    w.nodes = pool;
    w.rir = rir;
    result
}

fn run<const SIGNED: bool>(
    rir: &mut Rir,
    nodes: &[Node],
    definitions: &[u32],
    modules: &[u32],
    source: &[u8],
    policy: BodyPolicy,
) -> Result<Lowering, LowerFailure> {
    rir.clear();
    rir.body_policy = policy;
    build::build::<SIGNED>(rir, nodes, definitions, modules, source)?;
    if rir.has_singletons {
        passes::singleton_aliases(rir);
    }
    passes::project(rir)?;
    passes::range_restrict(rir)?;
    passes::bind(rir)?;
    passes::stratify::<SIGNED>(rir)?;
    passes::plan_bodies(rir, policy)?;
    passes::close(rir, source)
}

/// A sink for the canonical byte form of a normalized IR. The fingerprint and
/// the byte serialization share one traversal through this; `Fnv` writes no
/// bytes anywhere and so runs inside the measured stage, while `Bytes` fills a
/// caller-owned buffer at the cold parity boundary.
pub trait Sink {
    fn byte(&mut self, value: u8);
    fn word(&mut self, value: u32) {
        for shift in [0, 8, 16, 24] {
            self.byte((value >> shift) as u8);
        }
    }
    fn long(&mut self, value: i64) {
        for shift in [0, 8, 16, 24, 32, 40, 48, 56] {
            self.byte((value >> shift) as u8);
        }
    }
    fn bytes(&mut self, values: &[u8]) {
        self.word(values.len() as u32);
        for &value in values {
            self.byte(value);
        }
    }
}

/// A 64-bit FNV-1a sink. A representation fingerprint for differential
/// controls, not a certificate or a cryptographic hash.
#[derive(Clone, Copy, Debug)]
pub struct Fnv(pub u64);

impl Default for Fnv {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Sink for Fnv {
    fn byte(&mut self, value: u8) {
        self.0 = (self.0 ^ u64::from(value)).wrapping_mul(0x0100_0000_01b3);
    }
}

impl Sink for Vec<u8> {
    fn byte(&mut self, value: u8) {
        self.push(value);
    }
}

/// The canonical schema tag of the lowered form. It is part of the canonical
/// bytes, so a change of layout changes every recorded fingerprint rather than
/// silently reusing one.
pub const CANONICAL_SCHEMA: &[u8] = b"ergodis.rel_frontend.rir.v2";

impl Rir {
    /// Writes the canonical byte form of the normalized IR into `sink`.
    ///
    /// Every field the backend reads is written, in pool order, with explicit
    /// lengths; nothing that a pass leaves behind as scratch is. This is the
    /// form the parity corpus records and the fingerprint hashes.
    pub fn canonical<S: Sink>(&self, sink: &mut S) {
        sink.bytes(CANONICAL_SCHEMA);
        sink.word(self.domain);
        sink.word(self.strata);
        sink.word(self.relations.len() as u32);
        for (id, relation) in self.relations.iter().enumerate() {
            sink.byte(relation.kind);
            sink.byte(relation.arity);
            sink.word(u32::from(relation.stratum));
            sink.bytes(self.name(id as u32));
            let columns = self.column_types(id as u32);
            sink.word(columns.len() as u32);
            for &column in columns {
                sink.byte(column);
            }
        }
        sink.word(self.values.len() as u32);
        for value in &self.values {
            sink.byte(value.kind);
            sink.long(value.int);
            sink.word(value.end - value.start);
        }
        // The metadata above delimits each text/entity spelling in this pool.
        sink.bytes(&self.value_bytes);
        // The dictionary's per-type dense ranges. They are a function of the
        // ordered dictionary, so writing them is redundant with the kinds above
        // and is written anyway: the backend reads them, and the parity corpus
        // compares what the backend reads.
        sink.word(TYPE_KINDS as u32);
        for range in &self.type_ranges {
            sink.word(range.start);
            sink.word(range.end);
        }
        sink.word(self.facts.len() as u32);
        for fact in &self.facts {
            sink.word(fact.relation);
            sink.word(fact.last - fact.first);
            for &value in &self.fact_values[fact.first as usize..fact.last as usize] {
                sink.word(value);
            }
        }
        sink.word(self.rules.len() as u32);
        for (id, rule) in self.rules.iter().enumerate() {
            sink.word(u32::from(rule.stratum));
            sink.word(u32::from(rule.disjunct));
            sink.word(u32::from(rule.variables));
            sink.byte(rule.flags);
            self.canonical_literal(sink, rule.head);
            sink.word(rule.last - rule.first);
            for literal in rule.first..rule.last {
                self.canonical_literal(sink, literal);
            }
            let order = self.join_order(id as u32);
            for &literal in order {
                sink.word(literal - rule.first);
            }
            // The binding sites of the rule's variables, which is what a
            // per-column domain is rebuilt from — and only for a rule that
            // carries a negative literal, because that is the only rule whose
            // sites the backend reads. The principle is the one milestone (b)
            // fixed for this form, "write every field the backend reads", and a
            // rule with no negation has no complement and so no domain. It is
            // also what keeps a purely positive program's canonical form, and
            // its fingerprint, exactly what milestone (b) recorded.
            let negated = (rule.first..rule.last)
                .any(|literal| self.literals[literal as usize].sign == SIGN_NEGATIVE);
            if negated {
                for variable in 0..u16::from(rule.variables) {
                    let sites = self.binding_sites(id as u32, variable);
                    sink.word(sites.len() as u32);
                    for site in sites {
                        sink.word(site.relation);
                        sink.byte(site.column);
                    }
                }
            }
        }
    }

    fn canonical_literal<S: Sink>(&self, sink: &mut S, literal: u32) {
        let l = self.literals[literal as usize];
        sink.byte(l.sign);
        sink.byte(l.op);
        sink.word(l.relation);
        sink.word(u32::from(l.arity));
        // An aggregate literal's aggregated argument position, which the
        // backend reads to recover the body's layout and which nothing else in
        // the canonical form implies. Written only for that sign, so no other
        // program's canonical bytes move.
        if l.sign == SIGN_AGGREGATE {
            sink.word(l.aggregate_column_or_guard_first);
        }
        for term in self.literal_terms(literal) {
            sink.byte(term.kind);
            sink.word(if term.kind == TERM_CONSTANT {
                term.value
            } else {
                u32::from(term.var)
            });
        }
    }

    /// The canonical fingerprint of the normalized IR, computed without
    /// materializing the canonical bytes.
    pub fn fingerprint(&self) -> u64 {
        let mut sink = Fnv::default();
        self.canonical(&mut sink);
        sink.0
    }
}
