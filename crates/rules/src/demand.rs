//! Demand-driven semi-naive evaluation of positive Boolean Datalog.
//!
//! The grounded path (`WeightedRulePlan`) materializes every product of every rule,
//! so its work is the full product space, `domain^variables` per rule. This
//! evaluator never stores a product: each relation is an append-only row
//! store with a membership structure over its tuples, a rule body of `k` atoms
//! is compiled into `k` semi-naive join steps that probe an index on each other
//! atom's bound columns, and work is proportional to the tuples derived times
//! the matched degree. The output is the same least model as the grounded path
//! on every source both admit; the certificate is a sparse derivation trace
//! checked without grounding (`ergodis_verify::derivation`).
//!
//! Round `r` joins the tuples first derived in round `r - 1` (the delta of
//! each relation) against the rows derived before this round. For a body
//! `a_1, …, a_k` the `k` steps are, for each position `p`,
//! `old(a_1) ⋈ … ⋈ old(a_{p-1}) ⋈ Δa_p ⋈ all(a_{p+1}) ⋈ … ⋈ all(a_k)`,
//! where `old` is the rows derived before this round's delta and `all` is every
//! row an index holds. A combination of premises with at least one delta
//! member appears in exactly the step whose `p` is its **first** delta
//! position, so the steps cover each combination once and only once. Rows
//! appended during a round enter no index until the round ends, so a round
//! never consumes its own output.
//!
//! # A body of three or four atoms, without an intermediate relation
//!
//! A step's non-delta atoms are its **links**, held in the plan's link pool in
//! the join order the plan chose — most key columns already bound first, then
//! fewer free variables, then body order. A step with one link is the two-atom
//! case and keeps that link inline in its [`Step`], which is the shape the
//! two-atom kernel reads; a step with two or three
//! links reads them from the pool and runs a nested index join over them on an
//! explicit, presized frame stack. No auxiliary relation is declared, no
//! intermediate tuple is derived, and one derivation still names one rule and
//! one premise per body atom.
//!
//! The link order is a **join order and not a semantics**: which rows a link
//! may see is decided by its atom's position in the body relative to the delta
//! atom's, which the link records, so reordering the links cannot change the
//! answer.
//!
//! The derivation loop performs no allocation, recursion, serialization or
//! shared mutable state: every row store, membership structure, witness column
//! and index is sized when the workspace is created, and exhausting a row
//! capacity returns a structured `Error::DatalogBudget` through the ordinary
//! result path.
//!
//! # Two addressing kinds, chosen once
//!
//! A join index and a relation's membership test are each held in one of two
//! representations, decided once at preparation by [`Policy`] from the
//! structure's key space and the rows it can ever hold:
//!
//! - **direct-addressed** — one array entry per key of `domain^popcount(mask)`
//!   for an index, one bit per tuple of `domain^arity` for a membership test.
//!   One load answers a probe and no key is ever compared.
//! - **sparse** — a contiguous, presized, power-of-two hash table over the
//!   packed key, resolved by chaining through a `next` column indexed by row,
//!   for a relation whose rows grow; and a sorted distinct-key array with
//!   contiguous buckets, probed by binary search, for an input relation. A
//!   sparse bucket can hold rows of other keys, so the join step compares the
//!   key columns of every row it yields; a direct bucket cannot, and does not.
//!
//! The kinds answer the same queries with the same results and the same work
//! counts; only their memory and their constant factor differ. Nothing branches
//! on the kind inside the derivation loop: the loop is monomorphized on it and
//! dispatched once per step at entry.
//!
//! The sparse kind is what lets the evaluator address a key space above
//! `u32`: at the arity-four ceiling, a domain cardinality of 65,536 gives a
//! tuple universe of `2^64`. Sparse structures are sized from a relation's
//! rows, not from that universe.
//!
//! # Bounds and representation choices
//!
//! - Source admission also applies the Datalog contract's domain ceiling
//!   (arity-dependent, up to `datalog::MAX_DOMAIN` values), `MAX_RELATIONS`
//!   (64 items), `MAX_RULES` (1,024 items), `MAX_VARIABLES` (8 variables per
//!   rule), and `MAX_PREPARED_BYTES` (1 GiB). These are refusals described in
//!   [`datalog::BudgetRefusal`]; malformed structure uses
//!   [`datalog::SourceRefusal`].
//! - `max_rows` caps each derived relation's row reservation (rows), by
//!   default `MAX_ROWS`; exhausting that capacity is a refusal attributed to
//!   the relation and evaluation round, and raising `max_rows` can move it (up
//!   to `MAX_ROW_BOUND`).
//! - `MAX_WORKSPACE_BYTES` caps the whole workspace reservation (address
//!   bytes), not resident bytes; exceeding it is a refusal attributed to the
//!   workspace and names `max_rows` as the knob to lower to reduce the
//!   reservation; this core ceiling itself cannot be raised. The 2^34 byte
//!   policy was chosen against the address space of a 64-bit process, leaving
//!   room for code, stacks, mappings, and other plans. Whether reservations
//!   commit lazily, and the resulting resident set, depend on the platform.
//! - `MAX_DIRECT_KEYS` and `MAX_DIRECT_UNIVERSE` are policy ceilings, in keys
//!   and tuples: above either, the plan falls back to a sparse representation
//!   instead of refusing.
//! - `DIRECT_INDEX_DENSITY`, `DIRECT_STATIC_PROBES`, and `DEMOTE_BUCKET_ROWS`
//!   decide among equivalent index representations and are not caller bounds.
//!
//! The certificate checker's `datalog_store::DIRECT_LIMIT` independently caps
//! its own direct arrays; a larger caller `direct_limit` is clamped there. It
//! neither changes Demand's representation policy nor its evaluator bounds.

use crate::pages::{Pages, ZeroValid};
use ergodis_contract::datalog::{
    self, Admitted, AdmittedRelation, AdmittedRule, AtomRef, BindingObject, BindingReason,
    BindingRefusal, BudgetBound, BudgetKnob, BudgetObject, BudgetRefusal, BudgetUnit,
    PreparedBinding, PreparedFacts, PreparedSource, Slot, SourceForm, SourceObject, SourceRefusal,
    SourceRequirement, MAX_ARITY, MAX_BODY, MAX_VARIABLES,
};
use ergodis_contract::derivation::{premise_stride, DerivationCertificate, DERIVATION_SCHEMA};
use ergodis_contract::ranked::{
    encode_ranked_round_blocks, encode_ranked_round_blocks_limited, RankRun, RankedCertificate,
    RankedRelation, RankedRunsCertificate, RankedRunsRelation, RANKED_RUNS_SCHEMA, RANKED_SCHEMA,
};
use ergodis_contract::rule_contract::{Error, Program};
use ergodis_verify::datalog_record::Source as CheckSource;
use ergodis_verify::derivation::{self, Relations};
use ergodis_verify::ranked;
use std::borrow::Cow;
use std::sync::OnceLock;

/// Default row capacity of one derived relation. The tuple universe stays the
/// tighter bound when the relation's `domain^arity` is smaller.
pub const MAX_ROWS: u32 = 1 << 24;

/// The largest row capacity a plan may be asked for with
/// [`DemandBuilder::max_rows`]; a larger request is clamped to it. Below it
/// every row number, plus one, fits under the tag bit the parallel
/// evaluation's hash chains use, and the workspace ceiling
/// [`MAX_WORKSPACE_BYTES`] refuses any reservation whose rows, summed over
/// relations, could overflow a `u32` derivation count.
pub const MAX_ROW_BOUND: u32 = 1 << 30;

#[cfg(feature = "parallel")]
mod parallel;
#[cfg(feature = "parallel")]
mod rounds;

/// The most threads an evaluation or a preparation runs on.
const MAX_THREADS: usize = 64;

/// Largest direct-addressed join index the policy will choose, in keys. One
/// `u32` per key, so 2^24 keys is 64 MiB of bucket heads for one index.
///
/// This is a **policy ceiling, not a refusal**: an index above it is held
/// sparsely, whatever the policy asks for.
pub const MAX_DIRECT_KEYS: u64 = 1 << 24;

/// Largest direct-addressed membership bitmap the policy will choose, in
/// tuples. One bit per tuple, so 2^30 is 128 MiB for one relation. A policy
/// ceiling, not a refusal: a relation above it keeps a sparse membership test.
pub const MAX_DIRECT_UNIVERSE: u64 = 1 << 30;

/// A join index **over a relation that grows** is direct-addressed while its
/// key space is at most this multiple of the rows that relation can hold.
///
/// The quantity this trades is the direct head array's **address space** against
/// the sparse table's **probe**. The direct shape resolves a bucket in one load
/// from `keys` words; the sparse shape hashes the key, may share a slot with
/// another key, and verifies the key columns of every row it yields. Neither
/// shape pays a build at preparation, because an index over a growing relation
/// is filled from the delta of each round.
///
/// Two costs of the direct shape are set by how the written keys are spread over
/// the array rather than by how many rows there are, and they cross the probe
/// saving at very different densities:
///
/// * **Committed pages.** The head array is untouched address space until a key
///   is written, and the packed key is mixed-radix, so the keys of one value of
///   the leading bound column are consecutive: the array commits about one page
///   per distinct leading value while those runs are shorter than a page, and
///   never one page per key. The sparse table commits `min(4 · slots,
///   page · rows)` instead, because the hash scatters keys the direct array
///   holds in runs. The two are equal where `slots` is about `page / 4` times
///   the number of distinct leading values, and above that the direct shape
///   holds more resident memory and pays more first-touch faults, which fall
///   entirely on a plan's **first** evaluation.
/// * **Address translation in the loop.** The same scatter decides the steady
///   state: the direct shape enters `distinct leading values` pages many times
///   each, the sparse shape enters its whole table at random, and whichever
///   footprint the data TLB covers better wins. The sparse shape improves as its
///   table shrinks with the row capacity until its load factor approaches one,
///   where collisions add key verification back.
///
/// So a relation with few rows per distinct leading key favours the sparse shape
/// at a far lower density than one with many, and a plan evaluated once favours
/// it at a lower density still than one evaluated repeatedly. This value sits
/// between those regimes: it is a hedge rather than a single crossover, and
/// moving it needs the number of evaluations a plan expects, which the plan is
/// not told.
pub const DIRECT_INDEX_DENSITY: u64 = 48;

/// A join index **over a relation that never grows** is direct-addressed while
/// its key space is at most this multiple of the **bucket lookups** the plan
/// estimates it will receive in one evaluation.
///
/// A static index is built once at preparation and never rebuilt, so what it
/// trades is a **build** against a **probe**. The direct shape's build is
/// proportional to the key space and not to the rows: the counting sort scans
/// one `u32` per key of the whole key space, so at [`MAX_DIRECT_KEYS`] it is
/// 64 MiB allocated, zeroed and streamed whatever the relation's size. Its
/// saving is proportional to the bucket lookups, and is one load against a
/// binary search over the distinct keys at each of them. This constant is the
/// ratio at which the two cross, in keys per lookup.
///
/// The quantity has to be the **lookups** and not a density of key space per
/// row. Two programs can agree on key space, rows and therefore density and
/// still want opposite shapes, because one probes its index far more often than
/// the other; the rows are not what the build is weighed against.
/// [`Demand::estimate_probes`] is the estimate the plan computes.
///
/// Too small a value holds an index many steps probe in the sorted kind and
/// pays a binary search at every one of those probes; too large a value pays a
/// key-space-sized build for an index almost nothing probes.
///
/// The rule is written for **one evaluation per plan**, which is the shape
/// every harness and the differential use; a plan evaluated many times would
/// amortize a larger constant.
pub const DIRECT_STATIC_PROBES: u64 = 23;

/// Largest average bucket a demoted static join index may have, in rows per
/// distinct key.
///
/// [`Demand::demote`] drops bound columns out of a static index's key until the
/// key space is one the policy addresses directly, and verifies the dropped
/// columns against each row instead. The trade is the whole of the direct
/// build against `rows / distinct` row reads per probe rather than one, so this
/// constant is the bucket size at which the extra reads stop being worth the
/// build. Set too high, a demoted index degenerates towards a scan of the
/// relation at every probe; set too low, demotion is refused and the atom keeps
/// a key space the policy will not address directly, so every probe is a binary
/// search over the distinct keys.
pub const DEMOTE_BUCKET_ROWS: u64 = 7;

/// Largest workspace one plan may reserve, in bytes. Reserved address space is
/// free until first touch, but a reservation the machine cannot back is a
/// refusal and not a fallback: [`Demand::workspace`] returns a structured
/// `Error::DatalogBudget`
/// above it, and [`Demand::workspace_bytes`] reports the figure that is
/// checked.
pub const MAX_WORKSPACE_BYTES: u64 = 1 << 34;

fn reserve_workspace_column<T: ZeroValid>(
    len: usize,
    object: BudgetObject,
) -> Result<Pages<T>, Error> {
    let requested_bytes = u64::try_from(len)
        .unwrap_or(u64::MAX)
        .saturating_mul(std::mem::size_of::<T>() as u64);
    Pages::zeroed(len).map_err(|_| reservation_refusal(object, requested_bytes))
}

fn reservation_refusal(object: BudgetObject, requested_bytes: u64) -> Error {
    Error::DatalogBudget(BudgetRefusal {
        bound: BudgetBound::Reservation,
        object,
        limit: None,
        observed: requested_bytes,
        unit: BudgetUnit::Bytes,
        round: None,
        knob: Some(BudgetKnob::MaxRows),
    })
}

/// How many bytes of table a linear reset may commit per row the previous
/// evaluation wrote, before the reset walks those rows instead.
///
/// A bucket head, a chain head and a membership bitmap are the three structures
/// cleared between evaluations. Clearing one by a linear fill costs one pass
/// over the table and can commit every page of it; clearing it by walking the
/// rows that were inserted costs a key recomputation per row and commits
/// nothing those rows have not already committed. The comparison reads the
/// **rows**, never the caller's row bound, which is the whole of the rule: at
/// the default bound a capacity is 2^24 whatever the program derives, and a
/// fresh workspace's row count is zero, so a first evaluation's reset touches
/// nothing at all.
///
/// The value is where the fill stops costing resident memory. A table whose
/// bytes are within this factor of the rows that wrote it has already had most
/// of its pages committed by those rows, so a linear pass over it writes pages
/// that are resident either way and only the pass itself is paid for; that pass
/// is a wide sequential store, where the walk is a key recomputation and a
/// scattered single-word store per row. Set too low, a table in that regime
/// takes the walk and pays the key fold for a table already resident; set too
/// high, a table far larger than its rows is filled, committing pages nothing
/// touched and faulting them in on the next evaluation.
const RESET_FILL_BYTES_PER_ROW: u64 = 64;

const NONE: u32 = u32::MAX;

/// Internal signal that a derived relation has no row capacity left.
/// Converted to the public error only after unwinding out of the hot kernels.
struct CapacityFull(u32);

/// Compact evaluator failure. The public refusal payload is assembled only
/// after the evaluation kernel has returned, so its size cannot affect the
/// evaluator's success-path register allocation.
enum EvalFailure {
    WorkspaceShape,
    RoundLimit,
    Capacity(u32),
}

impl From<CapacityFull> for EvalFailure {
    fn from(CapacityFull(relation): CapacityFull) -> Self {
        Self::Capacity(relation)
    }
}

#[cold]
#[inline(never)]
fn public_refusal(workspace: &DemandWorkspace, failure: EvalFailure) -> Error {
    match failure {
        EvalFailure::WorkspaceShape => Error::DatalogBinding(BindingRefusal {
            object: BindingObject::Workspace,
            reason: BindingReason::WorkspaceShapeMismatch,
        }),
        EvalFailure::RoundLimit => {
            let total_capacity = workspace
                .relations
                .iter()
                .map(|state| u64::from(state.capacity))
                .sum::<u64>();
            let round = workspace.round;
            Error::DatalogBudget(BudgetRefusal {
                bound: BudgetBound::Rounds,
                object: BudgetObject::Evaluation,
                limit: Some(total_capacity + 1),
                observed: u64::from(round),
                unit: BudgetUnit::Rounds,
                round: Some(round),
                knob: None,
            })
        }
        EvalFailure::Capacity(relation) => {
            let state = &workspace.relations[relation as usize];
            capacity_refusal(relation, state.len, state.capacity, workspace.round)
        }
    }
}

#[cold]
#[inline(never)]
fn capacity_refusal(relation: u32, len: u32, capacity: u32, round: u32) -> Error {
    Error::DatalogBudget(BudgetRefusal {
        bound: BudgetBound::MaxRows,
        object: BudgetObject::Relation { index: relation },
        limit: Some(u64::from(capacity)),
        observed: u64::from(len) + 1,
        unit: BudgetUnit::Rows,
        round: Some(round),
        knob: Some(BudgetKnob::MaxRows),
    })
}

const OP_NONE: u8 = 0;
/// Delta or head: a constant. Other: a constant key column.
const OP_CONST: u8 = 1;
/// Bind the variable (delta, other), or read it (head).
const OP_BIND: u8 = 2;
/// Compare against the already bound variable.
const OP_CHECK: u8 = 3;
/// Other only: a variable bound by the delta atom, a key column.
const OP_KEY: u8 = 4;

const MODE_UNARY: u8 = 0;
/// The other atom joins its full relation, delta included.
const MODE_ALL: u8 = 1;
/// The other atom joins the rows before its delta.
const MODE_FULL: u8 = 2;

/// **The first-witness stop.** A rule whose head drops a body variable has
/// many body matches per head tuple: `tri(x,y) :- edge(x,y), edge(y,z),
/// edge(z,x)` has one per common neighbour `z`. Once a match has emitted its
/// head tuple, that tuple is present, and every further completion of the
/// join levels that bind no head variable would emit the same tuple and be
/// rejected as a duplicate. The kernel therefore leaves those levels at the
/// first match. The skipped completions could only have been duplicates, so
/// the derived rows, their order and every certificate are unchanged; only
/// the candidate and lookup counts fall.
///
/// Which stop applies is a property of the step, resolved once at step entry
/// and compiled into the kernel as a const generic, never a branch inside it.
///
/// No stop: the deepest level binds a head variable.
const STOP_NONE: u8 = 0;
/// No level binds a head variable, so the next delta row follows the first
/// match.
const STOP_ROW: u8 = 1;
/// Levels from `Step::resume` down bind no head variable, so the kernel
/// returns to the level above it.
const STOP_LEVEL: u8 = 2;

/// The step has no other atom.
const KIND_UNARY: u8 = 0;
/// Static relation, direct: counting-sorted rows, one offset per key.
const KIND_CSR: u8 = 1;
/// Static relation, sparse: distinct keys in ascending order with contiguous
/// buckets, probed by binary search.
const KIND_SORTED: u8 = 2;
/// Growing relation, direct: one bucket head per key, chained by row.
const KIND_CHAIN: u8 = 3;
/// Growing relation, sparse: a power-of-two hash table over the packed key,
/// chained by row, with the key columns compared per row yielded.
const KIND_HASHED: u8 = 4;
/// Static relation, direct, **stored in index order**: the relation's own
/// tuples are laid out bucket by bucket, so a bucket is the contiguous row
/// range `offsets[key] .. offsets[key + 1]` and its tuples are read in
/// sequence instead of through a row array. Chosen for a static relation
/// whose one join index is direct and whose rows no live step scans as a
/// delta; see [`Demand::ordered_relations`].
const KIND_RUN: u8 = 5;
/// Static relation: presence bits and word ranks address compact CSR buckets.
const KIND_RANKED: u8 = 6;

/// Keep dense static indexes direct; compress only above 48 keys per fact row.
/// Probe-heavy indexes also stay direct, avoiding a rank calculation at each
/// frequent hit. This changes storage, never the key mask or bucket row order.
const STATIC_RANKED_DENSITY: u64 = 48;

/// Odd multipliers of a two-step multiply-xorshift hash over the packed key.
/// Folding the high bits down after the first product ensures every bit of the
/// 64-bit key affects the masked bucket index even on small tables and
/// power-of-two domains, without cancelling reflexive `(x, y, x, y)` keys.
const MIX: u64 = 0x9E37_79B9_7F4A_7C15;
const MIX_FINAL: u64 = 0xFF51_AFD7_ED55_8CCD;

#[inline(always)]
const fn scatter(key: u64, mask: u32) -> usize {
    let mixed = key.wrapping_mul(MIX);
    let spread = (mixed ^ (mixed >> 33)).wrapping_mul(MIX_FINAL);
    ((spread >> 32) as u32 & mask) as usize
}

/// Smallest power of two at least `rows`, at least one.
fn table_slots(rows: u32) -> u32 {
    if rows <= 1 {
        return 1;
    }
    1u32 << (32 - (rows - 1).leading_zeros())
}

/// Which addressing kind the plan chooses for each structure.
///
/// `Auto` is the production policy of [`DIRECT_INDEX_DENSITY`],
/// [`DIRECT_STATIC_PROBES`] and the two ceilings. The `instrument` feature adds
/// forced kinds so the crossover can be measured at equal work on one binary
/// and the test corpus can exercise otherwise unchosen representations.
/// `Direct` still falls back above the two ceilings, where the direct array is
/// not a structure the workspace will hold, so it is a preference and not a
/// guarantee.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Policy {
    #[default]
    Auto,
    /// Keep automatic join indexes while using bounded hash-chain membership.
    /// Useful when sparse output keys would touch many bitmap pages. This is
    /// an explicit caller preference; tuple identity and capacity are unchanged.
    CompactMembership,
    #[cfg(feature = "instrument")]
    Direct,
    #[cfg(feature = "instrument")]
    Sparse,
    /// Every join index sparse, every membership test direct. With its sibling
    /// below, and with `Direct` and `Sparse`, it gives the four corners of the
    /// two structures' kinds, so a measurement can move one at a time. A single
    /// `Sparse` cannot attribute anything: the two have different crossovers and
    /// either can carry the whole of a measured difference.
    #[cfg(feature = "instrument")]
    SparseIndexes,
    /// Every membership test sparse, every join index direct.
    #[cfg(feature = "instrument")]
    SparseMembership,
    /// [`Policy::Auto`] with [`Demand::demote`] switched off: a fully bound
    /// atom keys on every column it binds.
    ///
    /// The fifth corner, and it exists for the same reason the two above do.
    /// Demotion trades a static index's whole build for `rows / distinct` row
    /// reads per probe instead of one; with this policy the two sides of that
    /// trade run on **one binary** and differ in that one decision, where
    /// `Sparse` and `SparseIndexes` would also move the kinds of every index
    /// that was never going to demote.
    #[cfg(feature = "instrument")]
    AutoUndemoted,
}
const _: () = assert!(std::mem::size_of::<Policy>() == 1);

impl Policy {
    /// Whether a join index over `keys` keys on a relation of `rows` row
    /// capacity is direct-addressed.
    /// The two ceilings bind under every policy: above them the direct array
    /// is not a structure this workspace will hold, so `Direct` is a
    /// preference over the density rule and not over the ceiling.
    ///
    /// `grows` separates the two index shapes, and each has its own crossover.
    /// An index over an input relation is built once at preparation and never
    /// rebuilt, so the direct shape pays no per-evaluation reset and its
    /// counting-sorted bucket answers a probe in one load; what it pays instead
    /// is a build proportional to the key space rather than to the rows, which
    /// is what [`DIRECT_STATIC_PROBES`] bounds. An index over a relation that
    /// grows is filled from the delta of every round instead and pays no build
    /// at preparation at all, so it is governed by [`DIRECT_INDEX_DENSITY`], a
    /// density of key space per row of capacity, whose docstring states what
    /// that shape does trade. The two constants are in different units — key
    /// space per estimated lookup against key space per row — and one is not
    /// larger or smaller than the other.
    fn index_direct(self, keys: u64, rows: u32, grows: bool, probes: u64) -> bool {
        keys <= MAX_DIRECT_KEYS
            && match self {
                #[cfg(feature = "instrument")]
                Policy::Direct | Policy::SparseMembership => true,
                #[cfg(feature = "instrument")]
                Policy::Sparse | Policy::SparseIndexes => false,
                // The remaining cases are Auto and, with instrumentation,
                // AutoUndemoted. Both choose the same index kind.
                _ => {
                    if grows {
                        keys <= DIRECT_INDEX_DENSITY.saturating_mul(u64::from(rows).max(1))
                    } else {
                        // The probe rule, **floored by the rows**. The sorted
                        // kind is not free: it allocates and sorts one
                        // `(u64, u32)` pair per row, so a direct array of one
                        // `u32` per key is less memory and a counting sort over
                        // it is less work whenever the key space is at most the
                        // rows, whatever the probes. Without the floor an index
                        // no live step probes at all is sent to the kind with
                        // the **larger** build.
                        keys <= DIRECT_STATIC_PROBES
                            .saturating_mul(probes.max(1))
                            .max(u64::from(rows))
                    }
                }
            }
    }

    /// Whether a relation keeps a direct-addressed membership bitmap.
    ///
    /// The ceiling decides alone, and there is no density rule beside it: a
    /// bitmap probe is one bit, while a sparse membership probe is a hash, a
    /// chained load and a tuple comparison against the row store, and that
    /// comparison sits on the dependency chain of the branch that decides
    /// whether the tuple is new. Automatic selection reserves one bit per
    /// tuple up to the ceiling. First writes still pay for physical pages;
    /// callers can select compact membership for scattered sparse keys.
    fn bitmap_direct(self, universe: u64) -> bool {
        universe <= MAX_DIRECT_UNIVERSE
            && match self {
                #[cfg(feature = "instrument")]
                Policy::Direct | Policy::SparseIndexes => true,
                #[cfg(feature = "instrument")]
                Policy::Sparse | Policy::SparseMembership => false,
                Policy::CompactMembership => false,
                // Auto and AutoUndemoted both use direct membership.
                _ => true,
            }
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Op {
    value: u32,
    kind: u8,
    _pad: [u8; 3],
}
const _: () = assert!(std::mem::size_of::<Op>() == 8 && std::mem::align_of::<Op>() == 4);

impl Op {
    const fn none() -> Self {
        Self {
            value: 0,
            kind: OP_NONE,
            _pad: [0; 3],
        }
    }
    const fn new(kind: u8, value: u32) -> Self {
        Self {
            value,
            kind,
            _pad: [0; 3],
        }
    }
}

/// One semi-naive join step of one rule. Delta tuples are bound column by
/// column, each other atom's key is read from the bound variables and
/// constants, and matched rows bind the remaining variables.
///
/// A step with at most one other atom keeps that atom **inline** here, in
/// `other_ops`, `other`, `index`, `mode` and `kind`. Those fields sit in
/// storage this record would otherwise carry as padding, so the two-atom kernel
/// reads its whole plan out of the `Step` and follows no pointer into the link
/// pool. A step with two or three other atoms leaves them all `NONE` and reads
/// its links from the plan's [`Link`] pool instead.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Step {
    delta_ops: [Op; MAX_ARITY],
    /// The one other atom of a one-link step; `Op::none()` throughout for a
    /// step whose links are in the pool.
    other_ops: [Op; MAX_ARITY],
    head_ops: [Op; MAX_ARITY],
    rule: u32,
    head: u32,
    delta: u32,
    /// The one other atom's relation, or `NONE`.
    other: u32,
    /// The one other atom's join index, or `NONE`.
    index: u32,
    /// First link of this step in the plan's link pool. Meaningful only when
    /// `link_count` is at least two.
    links: u32,
    mode: u8,
    delta_arity: u8,
    head_arity: u8,
    /// The delta atom's position in the body, which is the premise slot its own
    /// row occupies in the witness.
    position: u8,
    /// `KIND_*`: the addressing shape of the one inline atom's index, resolved
    /// at preparation. The two-atom derivation loop is monomorphized on it.
    kind: u8,
    /// Whether the head relation keeps a direct-addressed membership bitmap.
    /// Also resolved at preparation and also monomorphized on.
    head_bitmap: u8,
    /// Body atoms other than the delta atom: zero, one, two or three. The
    /// dispatch at step entry reads this first, so a step of one link cannot
    /// reach the n-ary kernel nor the other way round.
    link_count: u8,
    /// The first join level from which no link binds a head variable, or
    /// `link_count` when the last link binds one. Read once at step entry to
    /// choose the kernel's stop; see [`Demand::stop_of`].
    resume: u8,
}
const _: () = assert!(std::mem::size_of::<Step>() == 128 && std::mem::align_of::<Step>() == 4);

/// One non-delta body atom of one semi-naive join step, for a step whose body
/// has three or four atoms.
///
/// One cache line per link, and a step's links are contiguous, so a step reads
/// its whole plan in `link_count` line fetches once at entry and the loop
/// afterwards reads compact indices only. The record is 64 bytes for 44 bytes of
/// payload because [`Op`] is eight bytes; an `Op` of four — a domain value fits
/// `u16` and a variable index `u8` — would make this a 32-byte record and
/// [`Step`] one cache line.
#[derive(Clone, Copy, Debug)]
#[repr(C, align(64))]
struct Link {
    ops: [Op; MAX_ARITY],
    relation: u32,
    index: u32,
    /// `KIND_*`, resolved at preparation. A const generic cannot reach a
    /// per-level run constant without one kernel instantiation per kind vector,
    /// so this is threaded as a plain field, resolved once.
    kind: u8,
    arity: u8,
    /// This atom sits **before** the delta atom in the body, so it may join only
    /// the rows derived before this round's delta. Its limit is the relation's
    /// `delta_lo`, read once at step entry.
    old: u8,
    /// The atom's position in the body, which is the premise slot its matched
    /// row occupies in the witness. The link order is a join order; this is the
    /// semantics.
    position: u8,
    /// The columns this atom's index keys on, which is every bound column
    /// [`Demand::demote`] did not drop. Cold: the plan reads it when it slots
    /// the link into an index and never inside the loop.
    mask: u8,
    _pad: [u8; 19],
}
const _: () = assert!(std::mem::size_of::<Link>() == 64 && std::mem::align_of::<Link>() == 64);

/// A join index of one relation on one column mask.
///
/// The static shapes live entirely here, because the relation they
/// index never grows: `KIND_CSR` uses `offsets` and `rows`, `KIND_SORTED` uses
/// `keys`, `offsets` and `rows`, and `KIND_RUN` uses `offsets` alone, its
/// buckets being ranges of the relation's own rows. `KIND_RANKED` uses `keys`
/// as a presence bitmap, with word ranks followed by compact bucket offsets
/// in `offsets`. The two growing shapes live in the
/// workspace, because they are rebuilt at every round boundary; this record
/// then carries only their shape.
#[derive(Debug)]
struct Index {
    relation: u32,
    /// Bit `c` set when column `c` is part of the key, in column order.
    mask: u8,
    kind: u8,
    /// `domain^popcount(mask)`, saturating. Retained in the production plan so
    /// the index record keeps one shape across build features.
    #[cfg_attr(not(feature = "instrument"), allow(dead_code))]
    key_space: u64,
    /// Bucket heads a workspace allocates for this index: `key_space` for
    /// `KIND_CHAIN`, the presized power of two for `KIND_HASHED`, zero for the
    /// two static shapes.
    slots: u32,
    /// `slots - 1` for `KIND_HASHED`; unused otherwise.
    slot_mask: u32,
    /// An index over a growing relation that a step with a growing delta
    /// relation probes, so it is probed after the first round and takes each
    /// round's new rows. Every other index over a growing relation is probed in
    /// the first round only, holds the relation's initial rows, and is not
    /// maintained after that. Unused for the static kinds.
    recurring: bool,
    /// `KIND_SORTED`: distinct ascending keys. `KIND_RANKED`: presence words.
    keys: Box<[u64]>,
    /// `KIND_CSR`: one offset per key plus a terminator, and one further entry
    /// the staggered cursor of [`Index::csr`] counts into. `KIND_SORTED`: one
    /// offset per distinct key plus a terminator. `KIND_RANKED`: one rank per
    /// presence word, then one offset per distinct key plus a terminator.
    offsets: Box<[u32]>,
    /// `KIND_CSR`, `KIND_SORTED`: the rows, grouped by key.
    rows: Box<[u32]>,
}

/// Reset metadata retained independently of the plan supplying the next facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IndexLayout {
    relation: u32,
    mask: u8,
    kind: u8,
    recurring: bool,
}

impl Index {
    fn layout(&self) -> IndexLayout {
        IndexLayout {
            relation: self.relation,
            mask: self.mask,
            kind: self.kind,
            recurring: self.recurring,
        }
    }

    /// Resolve a static bucket without changing its ascending row order.
    #[inline(always)]
    fn static_bucket<const KIND: u8>(&self, key: u64) -> (u32, u32) {
        let position = match KIND {
            KIND_CSR | KIND_RUN => key as usize,
            KIND_RANKED => {
                let word = key as usize / 64;
                let bit = 1u64 << (key % 64);
                let present = self.keys[word];
                if present & bit == 0 {
                    return (0, 0);
                }
                self.keys.len()
                    + self.offsets[word] as usize
                    + (present & (bit - 1)).count_ones() as usize
            }
            _ => {
                let position = self.keys.partition_point(|&k| k < key);
                if self.keys.get(position) != Some(&key) {
                    return (0, 0);
                }
                position
            }
        };
        (self.offsets[position], self.offsets[position + 1])
    }

    fn is_static(&self) -> bool {
        matches!(self.kind, KIND_CSR | KIND_SORTED | KIND_RUN | KIND_RANKED)
    }
}

#[derive(Debug)]
struct RelationPlan {
    arity: u8,
    /// The head of some rule: rows are appended during evaluation.
    grows: bool,
    /// `domain^arity`, saturating at `u64::MAX`.
    universe: u64,
    /// Row capacity this plan reserves for the relation.
    capacity: u32,
    /// The membership test is a bitmap over the universe rather than a hash
    /// table over the rows.
    bitmap: bool,
    /// Hash table slots when it is not a bitmap.
    slots: u32,
    slot_mask: u32,
    /// Premise slots one derived row of this relation needs: the longest body
    /// of any rule whose head it is, and one for a relation nothing derives.
    ///
    /// The witness column has this stride, so a relation derived only by rules
    /// of at most two atoms reserves two words per row.
    premise_width: u8,
    /// The rows of a static relation's buckets are its own rows: its rows
    /// are stored in the order of its one join index, and a row number is a
    /// position in that order rather than in fact order.
    ordered: bool,
    /// Initial rows: the present facts of the relation, deduplicated.
    count: u32,
    /// The initial rows, stride `arity`, in the order the evaluator numbers
    /// them: fact order, or index order when `ordered`.
    rows: Box<[u32]>,
    /// The fact index of each initial row, in fact order, for a wire source,
    /// whose fact numbering is the program's. Empty for a prepared source,
    /// whose facts are numbered by position: `first_fact` plus the row.
    fact_of: Box<[u32]>,
    /// The fact index of the relation's first fact in a prepared source.
    first_fact: u32,
    /// The fact-order tuples of an `ordered` relation of a wire source.
    /// Empty otherwise.
    fact_rows: Box<[u32]>,
    /// The fact-order tuples of an `ordered` relation of a prepared source,
    /// retained by proof preparation or rebuilt on first request. Cold: read by
    /// [`Demand::rows`], the certificate and the encoding, never by the loop.
    fact_order: OnceLock<Box<[u32]>>,
}

/// What the plan decided for one join index, for a report or a CLI.
#[cfg(feature = "instrument")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexPlan {
    pub relation: u32,
    pub mask: u8,
    /// `domain^popcount(mask)`.
    pub key_space: u64,
    pub direct: bool,
    /// Whether the indexed relation grows during evaluation.
    pub grows: bool,
    /// Bucket heads the workspace reserves, or the distinct keys a static
    /// sparse index holds.
    pub slots: u32,
}

/// What the plan decided for one relation's membership test.
#[cfg(feature = "instrument")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MembershipPlan {
    pub relation: u32,
    /// `domain^arity`, saturating.
    pub universe: u64,
    pub capacity: u32,
    /// A bitmap over the universe rather than a hash table over the rows.
    pub bitmap: bool,
    pub slots: u32,
}

struct WcojGroup {
    var: usize,
    group: [usize; MAX_BODY],
    cols: [u8; MAX_BODY],
    count: usize,
    needs_check: bool,
}

/// Per-step execution metadata resolved at preparation and read once per step
/// outside the delta loop.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct StepPlan {
    /// Leading links participating in a Leapfrog Triejoin intersection
    /// (`0` = nested-loop, `2` or `3` = WCOJ).
    wcoj_count: u8,
    /// Variable ID intersected by the WCOJ links.
    wcoj_var: u8,
    /// Free column in each WCOJ link's relation (`0..MAX_ARITY`).
    wcoj_col: [u8; MAX_BODY],
    /// Non-zero when any WCOJ link has an extra check beyond `wcoj_col`.
    wcoj_check: u8,
    /// Non-zero when the step's links may be reordered at round boundaries
    /// using live relation cardinalities.
    dynamic_order: u8,
}
const _: () =
    assert!(std::mem::size_of::<StepPlan>() == 8 && std::mem::align_of::<StepPlan>() == 1);

impl StepPlan {
    const fn none() -> Self {
        Self {
            wcoj_count: 0,
            wcoj_var: 0,
            wcoj_col: [0; MAX_BODY],
            wcoj_check: 0,
            dynamic_order: 0,
        }
    }
}

#[derive(Debug)]
pub struct Demand {
    /// What was admitted, behind one pointer: cold, read by the accessors,
    /// the certificates and the checkers and never by the evaluation loop.
    record: Box<SourceRecord>,
    relations: Box<[RelationPlan]>,
    steps: Box<[Step]>,
    step_plans: Box<[StepPlan]>,
    /// The non-delta atoms of every step with two or three of them, contiguous
    /// and in each step's chosen join order.
    links: Box<[Link]>,
    indexes: Box<[Index]>,
    domain: u32,
    row_bound: u32,
    policy: Policy,
    /// Threads an evaluation runs on, from [`DemandBuilder::threads`]. Read
    /// once at evaluation entry; without the `parallel` feature it is one in
    /// effect and unread.
    #[cfg_attr(not(feature = "parallel"), allow(dead_code))]
    threads: u32,
}

/// The admitted source of a plan, apart from its facts, which the plan holds
/// as its relations' initial rows.
#[derive(Debug)]
struct SourceRecord {
    /// The form the plan was admitted from, which names how a party other
    /// than this plan re-admits the source: the wire program itself, or the
    /// prepared encoding of `admitted`, produced on request. A prepared plan
    /// has no wire program, and reconstructing one would invent a source whose
    /// identity is not the one the certificates bind to.
    form: SourceForm,
    relations: Vec<AdmittedRelation>,
    rules: Vec<AdmittedRule>,
    fact_count: u32,
    source_id: [u8; 32],
    /// The admitted source with one record per fact, which the in-process
    /// checkers and the ranked encoder read: a wire plan's own admission, and
    /// for a prepared plan one converted from its checked source on first request.
    admitted: OnceLock<Admitted>,
    /// The binding owns a snapshot of the checked metadata for later validation.
    /// The fields above serve both wire and prepared plans.
    prepared: Option<PreparedBinding>,
    /// Index-order to fact-order row IDs, retained only for proof preparation.
    proof_positions: Option<Vec<Vec<u32>>>,
}

/// An admitted source on its way into a plan: a wire admission, with a
/// record per fact naming the program's fact index, or a prepared one, whose
/// facts are numbered by position. A prepared admission that is not
/// `identified` has a zero `source_id`, which preparation computes.
enum Admission<'a> {
    Wire(Admitted),
    Prepared {
        admitted: PreparedFacts<'a>,
        identified: bool,
    },
}

enum BuildSource<'a> {
    Wire(Program),
    Prepared(&'a PreparedSource<'a>),
    Encoded(&'a [u8]),
}

/// Configuration resolved once when a demand plan is prepared.
///
/// The default row bound and automatic index policy are production defaults.
/// The source form determines its certificate identity.
pub struct DemandBuilder<'a> {
    source: BuildSource<'a>,
    max_rows: u32,
    policy: Policy,
    threads: usize,
    proof_preparation: bool,
    join_order: Option<(u32, u8)>,
}

impl DemandBuilder<'_> {
    /// Set the maximum row capacity for a derived relation: [`MAX_ROWS`] by
    /// default, at most [`MAX_ROW_BOUND`].
    pub fn max_rows(mut self, max_rows: u32) -> Self {
        self.max_rows = max_rows;
        self
    }

    /// Select an addressing policy. Production supports automatic selection
    /// and compact membership; instrumentation adds forced index policies.
    pub fn policy(mut self, policy: Policy) -> Self {
        self.policy = policy;
        self
    }

    /// Prepare and evaluate on up to `threads` threads; the default is one,
    /// and at most 64 are used. With the `parallel` feature, a prepared
    /// source's identity is hashed on a thread of its own while the large
    /// static indexes are built by the others, and each evaluation runs its
    /// large join steps on that many threads, with buffers the workspace
    /// reserves. Without the feature, or at one, everything runs on the
    /// calling thread. The plan, the rows, the work counts, the certificate
    /// and any refusal are the same for every count.
    pub fn threads(mut self, threads: usize) -> Self {
        self.threads = threads.clamp(1, MAX_THREADS);
        self
    }

    /// Retain canonical facts and static index row mappings for certificates.
    ///
    /// Opt-in: preparation pays the mapping storage and tuple placement so
    /// certificate construction does not restore fact order or rebuild CSR
    /// positions. Evaluation, source identity and certificate bytes are
    /// unchanged. The default keeps the smaller evaluator-only plan.
    pub fn prepare_proofs(mut self) -> Self {
        self.proof_preparation = true;
        self
    }

    /// Override the non-delta link order of one three-atom rule.
    ///
    /// Bit `p` selects descending rather than ascending original body positions
    /// for the two links of delta position `p`. Only the low three bits are
    /// accepted. Source atom positions, witness slots and delta restrictions
    /// retain their meaning. Bindings, index masks and head-variable resume
    /// boundaries are compiled afresh in the chosen order.
    ///
    /// An absent rule, a body other than three atoms or bits above seven makes
    /// `build` return `Error::Source`. Without this override planning is greedy.
    pub fn three_atom_join_order(mut self, rule: u32, bits: u8) -> Self {
        self.join_order = Some((rule, bits));
        self
    }

    /// Admit the selected source and prepare the shared demand plan.
    pub fn build(self) -> Result<Demand, Error> {
        match self.source {
            BuildSource::Wire(source) => {
                let admitted = datalog::admit(&source)?;
                Demand::prepare(
                    Admission::Wire(admitted),
                    SourceForm::Wire(source),
                    self.max_rows,
                    self.policy,
                    self.threads,
                    self.proof_preparation,
                    self.join_order,
                )
            }
            BuildSource::Prepared(source) => {
                // On more than one thread the identity is hashed beside the
                // index build rather than here.
                let identified = !(crate::PARALLEL && self.threads > 1);
                let admitted = if identified {
                    datalog::admit_prepared_facts(source)?
                } else {
                    datalog::admit_prepared_facts_without_identity(source)?
                };
                Demand::prepare(
                    Admission::Prepared {
                        admitted,
                        identified,
                    },
                    SourceForm::Prepared,
                    self.max_rows,
                    self.policy,
                    self.threads,
                    self.proof_preparation,
                    self.join_order,
                )
            }
            BuildSource::Encoded(bytes) => {
                let admitted = PreparedFacts::from_admitted(datalog::decode_prepared(bytes)?)?;
                Demand::prepare(
                    Admission::Prepared {
                        admitted,
                        identified: true,
                    },
                    SourceForm::Prepared,
                    self.max_rows,
                    self.policy,
                    self.threads,
                    self.proof_preparation,
                    self.join_order,
                )
            }
        }
    }
}

/// One relation's rows, membership structure and witness columns.
///
/// Every column is a [`Pages`] reservation rather than a `Vec`: the plan sizes
/// them from a row capacity that may be far above the rows a program derives,
/// and the kernel commits a page only where a row lands. Nothing here grows.
#[derive(Debug, Default)]
#[repr(C, align(64))]
struct RelationState {
    rows: Pages<u32>,
    /// Membership bitmap over the universe; empty when the relation's
    /// membership is a hash table. A set bit is a present tuple, so a fresh
    /// zero page is already an empty bitmap.
    bits: Pages<u64>,
    /// Membership hash table: bucket heads, and one chain link per row. Both
    /// empty when the membership is a bitmap. **Both store `row + 1`, and zero
    /// is the empty sentinel**, so a fresh zero page is already an empty table
    /// and preparation writes no sentinel over it.
    member_head: Pages<u32>,
    member_next: Pages<u32>,
    /// One premise row per body atom of the rule that derived the row, in body
    /// order, stride `RelationPlan::premise_width`. One interleaved column
    /// rather than one column per atom: a witness write then touches one cache
    /// line instead of one per premise.
    premises: Pages<u32>,
    /// Explicit padding where no field is read, so that the counters below
    /// keep their offsets and the record its four-line stride.
    _pad: [u32; RELATION_PAD_WORDS],
    len: u32,
    delta_lo: u32,
    delta_hi: u32,
    capacity: u32,
}

/// Words of [`RelationState`]'s padding: one column handle and one `u32`.
const RELATION_PAD_WORDS: usize = std::mem::size_of::<Pages<u32>>() / 4 + 1;

// Four cache lines on a 64-bit target: the kernels index this record by
// relation, and a stride of whole lines keeps that indexing and the field
// offsets the derivation loop reads stable across changes to the cold fields.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(
    std::mem::size_of::<RelationState>() == 256 && std::mem::align_of::<RelationState>() == 64
);

/// The rows one or more consecutive join steps appended in one round, all of
/// one rule, as an entry of the workspace's segment log. The log lists every
/// derived row of an evaluation in derivation order, so the sequence number
/// of a segment's first row is the sum of the rows of the segments before it,
/// and its first row in the head relation (`rule`'s head) is that relation's
/// initial row count plus the rows of the earlier segments of that head.
///
/// `rule` carries [`OPENS_ROUND`] on the first segment of each round. Rounds
/// that derive rows are numbered from one without a gap, because a round
/// runs only when the one before it derived a row, so a segment's round is
/// the number of round openings up to and including it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Segment {
    rule: u32,
    rows: u32,
}
const _: () = assert!(std::mem::size_of::<Segment>() == 8 && std::mem::align_of::<Segment>() == 4);

// SAFETY: `Segment` is `Copy`, two `u32` fields under `repr(C)` with no
// padding and no niche, and the all-zero pattern is a valid value of it.
unsafe impl crate::pages::ZeroValid for Segment {}

/// The flag in [`Segment::rule`] that marks a round's first segment. Rule
/// indexes are below `datalog::MAX_RULES`, far under this bit.
const OPENS_ROUND: u32 = 1 << 31;
const _: () = assert!(datalog::MAX_RULES as u64 <= OPENS_ROUND as u64);

/// Derived rows of one relation that share a rule and a round and take
/// consecutive sequence numbers: rows from `row` up to the next run's first
/// row (or the relation's length), row `row + i` taking sequence number
/// `seq + i`. Rebuilt per relation from the segment log by the cold
/// certificate passes; never stored in the workspace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
struct Run {
    row: u32,
    seq: u32,
    rule: u32,
    round: u32,
}
const _: () = assert!(std::mem::size_of::<Run>() == 16 && std::mem::align_of::<Run>() == 4);

/// Relation-major run storage. Offsets delimit each relation's contiguous
/// range; all entries and cursors are reserved before the segment fill.
struct RowRuns {
    entries: Vec<Run>,
    offsets: Vec<u32>,
}

impl RowRuns {
    fn relation(&self, relation: usize) -> &[Run] {
        &self.entries[self.offsets[relation] as usize..self.offsets[relation + 1] as usize]
    }
}

fn certificate_column<T>(len: usize) -> Result<Vec<T>, Error> {
    let mut values = Vec::new();
    values.try_reserve_exact(len).map_err(|_| {
        reservation_refusal(
            BudgetObject::Workspace,
            (len as u64).saturating_mul(std::mem::size_of::<T>() as u64),
        )
    })?;
    Ok(values)
}

/// The run holding derived row `row` of a relation whose runs are `runs`;
/// `row` must be a derived row of the last evaluation.
fn run_of(runs: &[Run], row: u32) -> &Run {
    &runs[runs.partition_point(|run| run.row <= row) - 1]
}

/// Each run with the end of its row range, given the relation's length.
fn run_ranges(runs: &[Run], len: u32) -> impl Iterator<Item = (&Run, u32)> {
    runs.iter()
        .enumerate()
        .map(move |(at, run)| (run, runs.get(at + 1).map_or(len, |next| next.row)))
}

/// The workspace half of a join index over a relation that grows: one bucket
/// head per slot and one chain link per row, both holding `row + 1` with zero
/// as the empty sentinel, so a fresh reservation is already an empty index.
#[derive(Debug, Default)]
struct DynamicIndex {
    head: Pages<u32>,
    next: Pages<u32>,
}

/// Worker-owned evaluation storage sized for one prepared program.
#[derive(Debug)]
#[repr(C, align(64))]
pub struct DemandWorkspace {
    relations: Vec<RelationState>,
    indexes: Vec<DynamicIndex>,
    /// What an evaluation records once per step per round and never from
    /// inside a kernel loop: the lookup counts and the segment log. Boxed, so
    /// that the record keeps two cache lines.
    cold: Box<ColdState>,
    /// Explicit padding where no field is read, so that the fields after it
    /// keep their offsets.
    _pad: u64,
    source_id: Option<[u8; 32]>,
    derived: u32,
    round: u32,
    row_bound: u32,
    /// The domain of the plan this workspace was reserved for.
    ///
    /// The high-water reset recomputes each row's key with the **current**
    /// plan's domain, so two plans of identical shape over different domains
    /// would clear each other's slots with the wrong key function and leave the
    /// rest dirty. [`Demand::shape`] compares this, which is what makes the
    /// reset walk's exactness argument complete.
    domain: u32,
    /// The candidate buffers of an evaluation on several threads, reserved
    /// when the plan asks for more than one. Cold: taken out of the workspace
    /// for the length of an evaluation.
    #[cfg(feature = "parallel")]
    exchange: Option<Box<rounds::Exchange>>,
}
// Two cache lines with or without the exchange, so the record a caller holds
// keeps its size across build features.
const _: () = assert!(
    std::mem::size_of::<DemandWorkspace>() == 128 && std::mem::align_of::<DemandWorkspace>() == 64
);

/// A workspace's per-evaluation records that no kernel reads.
#[derive(Debug)]
struct ColdState {
    /// Ordered reset layouts; checked once at admission, never by a kernel.
    index_layouts: Box<[IndexLayout]>,
    /// Per-step exchange capacity, retained while evaluation owns the exchange.
    #[cfg(feature = "parallel")]
    exchange_steps: Option<usize>,
    /// Bucket lookups the last evaluation made into each join index, in the
    /// plan's index order. One `u64` per index, written once per step per
    /// round by the reconciliation in [`Demand::evaluate_into`] and never from
    /// inside a kernel loop. It is presized here because the loop must not
    /// allocate; it is zeroed at the top of every evaluation.
    index_lookups: Box<[u64]>,
    /// The segment log of the last evaluation, `segments[..segment_count]`:
    /// every derived row in derivation order, grouped by the rule and round
    /// that derived it, so no column carries those per row. Sized for one
    /// segment per derivable row of every relation, which the log never
    /// exceeds because each segment holds at least one row.
    segments: Pages<Segment>,
    segment_count: u32,
    /// The round of the last segment; zero before the first.
    segment_round: u32,
}

impl DemandWorkspace {
    /// Record that the step of `rule` that began when the derivation count
    /// was `seq` appended the rows numbered from `seq` up to the current
    /// count, in `round`. A step that appended nothing records nothing, and
    /// rows that continue the last segment's rule in the same round extend it.
    /// Cold: once per step per round, outside every kernel.
    #[inline(never)]
    fn close_segment(&mut self, rule: u32, round: u32, seq: u32) {
        let rows = self.derived - seq;
        if rows == 0 {
            return;
        }
        let log = &mut *self.cold;
        let count = log.segment_count as usize;
        if round == log.segment_round {
            // A round with a segment has one at `count - 1`.
            let last = &mut log.segments[count - 1];
            if last.rule & !OPENS_ROUND == rule {
                last.rows += rows;
                return;
            }
            log.segments[count] = Segment { rule, rows };
        } else {
            debug_assert_eq!(
                round,
                log.segment_round + 1,
                "rounds with rows are consecutive"
            );
            log.segments[count] = Segment {
                rule: rule | OPENS_ROUND,
                rows,
            };
            log.segment_round = round;
        }
        log.segment_count += 1;
    }
}

/// What a join kernel reads that grows during an evaluation, and where it
/// sends each candidate head tuple.
///
/// The kernels are written once, over this trait. [`DemandWorkspace`] is the
/// one-thread sink: a candidate is deduplicated and appended at once and both
/// hooks are empty, so its instantiation is the kernel alone. The parallel
/// evaluation's sink buffers candidates for a later, ordered commit instead.
trait Sink {
    /// The rows of a growing relation.
    fn rows(&self, relation: u32) -> &[u32];
    /// The bucket heads of a growing join index.
    fn heads(&self, index: u32) -> &[u32];
    /// The chain links of a growing join index.
    fn links(&self, index: u32) -> &[u32];
    /// Delta row `row` is about to be joined.
    fn begin_row(&mut self, row: u32);
    /// A static bucket of up to `len` rows is about to be walked for delta row
    /// `row` by a step without a first-witness stop. An error ends the kernel
    /// before the bucket.
    fn admit(&mut self, row: u32, len: u32) -> Result<(), CapacityFull>;
    /// One candidate: the step's head over `vars`, derived from `premises`.
    fn emit<const BODY: usize, const BITMAP: bool, const HEAD2: bool>(
        &mut self,
        demand: &Demand,
        step: &Step,
        vars: &[u32; MAX_VARIABLES],
        premises: [u32; MAX_BODY],
    ) -> Result<(), CapacityFull>;
}

impl Sink for DemandWorkspace {
    #[inline(always)]
    fn rows(&self, relation: u32) -> &[u32] {
        &self.relations[relation as usize].rows
    }

    #[inline(always)]
    fn heads(&self, index: u32) -> &[u32] {
        &self.indexes[index as usize].head
    }

    #[inline(always)]
    fn links(&self, index: u32) -> &[u32] {
        &self.indexes[index as usize].next
    }

    #[inline(always)]
    fn begin_row(&mut self, _: u32) {}

    #[inline(always)]
    fn admit(&mut self, _: u32, _: u32) -> Result<(), CapacityFull> {
        Ok(())
    }

    #[inline(always)]
    fn emit<const BODY: usize, const BITMAP: bool, const HEAD2: bool>(
        &mut self,
        demand: &Demand,
        step: &Step,
        vars: &[u32; MAX_VARIABLES],
        premises: [u32; MAX_BODY],
    ) -> Result<(), CapacityFull> {
        demand.emit::<BODY, BITMAP, HEAD2>(self, step, vars, premises)
    }
}

/// Work counts of one evaluation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Evaluation {
    pub rounds: u32,
    /// Tuples derived by rules beyond the facts.
    pub derived: u32,
    /// Delta tuples scanned by join steps.
    pub probes: u64,
    /// Bucket lookups made at body-atom links: one per delta tuple that binds
    /// its atom, and one more per descent into a deeper level of an n-ary body.
    ///
    /// **Zero unless the evaluation went through
    /// `Demand::evaluate_counted_into`**, which is the instrumented entry
    /// point; [`Demand::evaluate_into`] compiles the counter out. It is an
    /// instrument for the addressing policy's cost model rather than a resident
    /// work counter: an unconditional increment would sit inside the derivation
    /// loop, beside the fold that computes the packed key.
    ///
    /// [`Evaluation::probes`] counts the **delta** scan, which is the top of the
    /// join; this counts the **index** probes underneath it, which is the
    /// quantity the addressing policy's cost model is written in. The two
    /// differ by the join's fan-out and by the levels a body has: a two-atom
    /// step's lookups are its delta rows that bind, and an n-ary step's are
    /// that plus one per row matched at every level but the last.
    ///
    /// It does **not** depend on the addressing kinds. A lookup happens once
    /// per bound delta tuple and once per descent whatever the bucket is held
    /// in, so the three policies agree on it exactly as they agree on
    /// [`Evaluation::candidates`], and `demand_sparse`'s corpus comparison
    /// binds that.
    ///
    /// [`DemandWorkspace::index_lookups`] splits the same total by index.
    pub lookups: u64,
    /// Head tuples produced by a body match, before deduplication.
    pub candidates: u64,
}

/// The packed key of a tuple's `mask` columns, in column order.
///
/// The radix is the domain and there are at most four digits, so the key is
/// below `domain^popcount(mask)` and fits `u64` at every admitted domain and
/// arity. It does **not** fit `u32`: only a key space under
/// [`MAX_DIRECT_KEYS`] is narrow enough to index an array with.
#[inline(always)]
fn key_of(domain: u32, mask: u8, tuple: &[u32]) -> u64 {
    let mut key = 0u64;
    for (column, &value) in tuple.iter().enumerate() {
        if mask & (1 << column) != 0 {
            key = key * u64::from(domain) + u64::from(value);
        }
    }
    key
}

/// `domain^exponent`, saturating instead of overflowing. At the largest
/// admitted domain and arity this is exactly `2^64`, which is one above what
/// a `u64` holds, so the exact value is unavailable and only the comparison
/// against a ceiling is wanted.
fn power(domain: u32, exponent: u32) -> u64 {
    u64::from(domain).checked_pow(exponent).unwrap_or(u64::MAX)
}

#[inline(always)]
fn power_u128(domain: u32, exponent: u32) -> u128 {
    let mut total = 1u128;
    for _ in 0..exponent {
        total = total.saturating_mul(u128::from(domain));
    }
    total.max(1)
}

/// Distinct tuples of stride `arity`, in ascending lexicographic order, which
/// is a prepared source's fact order. Cold: it restores the fact order of a
/// relation stored in index order, for a reader that asks for it.
///
/// A least-significant-column-first radix sort, one stable counting pass per
/// column over the domain, when the domain is within a small multiple of the
/// rows; otherwise a comparison sort of the tuples packed into 32-bit lanes,
/// whose order is the same.
fn sorted_tuples(domain: u32, arity: usize, tuples: &[u32]) -> Box<[u32]> {
    let rows = tuples.len() / arity;
    if u64::from(domain) <= 4 * rows as u64 + (1 << 16) {
        let mut current = tuples.to_vec();
        let mut next = vec![0u32; tuples.len()];
        let mut starts = vec![0u32; domain as usize + 1];
        for column in (0..arity).rev() {
            starts.fill(0);
            for tuple in current.chunks_exact(arity) {
                starts[tuple[column] as usize + 1] += 1;
            }
            for value in 1..starts.len() {
                starts[value] += starts[value - 1];
            }
            for tuple in current.chunks_exact(arity) {
                let at = &mut starts[tuple[column] as usize];
                let start = *at as usize * arity;
                *at += 1;
                next[start..start + arity].copy_from_slice(tuple);
            }
            std::mem::swap(&mut current, &mut next);
        }
        current.into_boxed_slice()
    } else {
        let mut keys: Vec<u128> = tuples
            .chunks_exact(arity)
            .map(|tuple| {
                tuple
                    .iter()
                    .fold(0u128, |key, &value| (key << 32) | u128::from(value))
            })
            .collect();
        keys.sort_unstable();
        let mut out = Vec::with_capacity(tuples.len());
        for key in keys {
            for column in 0..arity {
                out.push((key >> (32 * (arity - 1 - column))) as u32);
            }
        }
        out.into_boxed_slice()
    }
}

impl Demand {
    /// Configure a plan from a serialized wire program.
    pub fn builder(source: Program) -> DemandBuilder<'static> {
        DemandBuilder {
            source: BuildSource::Wire(source),
            max_rows: MAX_ROWS,
            policy: Policy::Auto,
            threads: 1,
            proof_preparation: false,
            join_order: None,
        }
    }

    /// Configure a plan from an already resolved source. Its certificate
    /// identity remains the prepared identity, not a reconstructed wire one.
    pub fn prepared_builder<'a>(source: &'a PreparedSource<'a>) -> DemandBuilder<'a> {
        DemandBuilder {
            source: BuildSource::Prepared(source),
            max_rows: MAX_ROWS,
            policy: Policy::Auto,
            threads: 1,
            proof_preparation: false,
            join_order: None,
        }
    }

    /// Configure a plan from the canonical encoding of a prepared source, as
    /// `datalog::encode_prepared` writes it. The bytes are admitted by
    /// `datalog::decode_prepared`, which accepts only canonical encodings, so
    /// the plan's identity is `datalog::prepared_identity(bytes)` and the same
    /// bytes are what a checker re-admits.
    pub fn encoded_builder(bytes: &[u8]) -> DemandBuilder<'_> {
        DemandBuilder {
            source: BuildSource::Encoded(bytes),
            max_rows: MAX_ROWS,
            policy: Policy::Auto,
            threads: 1,
            proof_preparation: false,
            join_order: None,
        }
    }

    /// The one preparation body: the row stores, the semi-naive join steps and
    /// the indexes, from an admitted source however it was admitted.
    fn prepare(
        admission: Admission<'_>,
        source: SourceForm,
        max_rows: u32,
        policy: Policy,
        threads: usize,
        proof_preparation: bool,
        join_order: Option<(u32, u8)>,
    ) -> Result<Self, Error> {
        let row_bound = max_rows.min(MAX_ROW_BOUND);
        if row_bound == 0 {
            return Err(Error::DatalogBudget(BudgetRefusal {
                bound: BudgetBound::MaxRows,
                object: BudgetObject::Program,
                limit: Some(1),
                observed: 0,
                unit: BudgetUnit::Rows,
                round: None,
                knob: Some(BudgetKnob::MaxRows),
            }));
        }
        // Each relation's facts in fact order, and how a row's fact index is
        // found: through the program's numbering for a wire source, gathered
        // here by one counting pass and one fill so that the fill allocates
        // nothing; by position for a prepared one, whose facts are borrowed
        // as admission left them.
        let (
            domain,
            declared,
            rules,
            fact_count,
            source_id,
            wire_facts,
            fact_of,
            admitted,
            prepared_admission,
        ) = match admission {
            Admission::Wire(admitted) => {
                let mut counts = vec![0u32; admitted.relations().len()];
                for fact in admitted.facts() {
                    counts[fact.relation as usize] += 1;
                }
                let mut rows: Vec<Vec<u32>> = admitted
                    .relations()
                    .iter()
                    .zip(&counts)
                    .map(|(relation, &count)| {
                        Vec::with_capacity(count as usize * usize::from(relation.arity))
                    })
                    .collect();
                let mut fact_of: Vec<Vec<u32>> = counts
                    .iter()
                    .map(|&count| Vec::with_capacity(count as usize))
                    .collect();
                for fact in admitted.facts() {
                    let relation = fact.relation as usize;
                    let arity = usize::from(admitted.relations()[relation].arity);
                    let start = fact.offset as usize;
                    rows[relation].extend_from_slice(&admitted.tuples()[start..start + arity]);
                    fact_of[relation].push(fact.index);
                }
                (
                    admitted.domain(),
                    admitted.relations().to_vec(),
                    admitted.rules().to_vec(),
                    admitted.fact_count(),
                    admitted.source_id(),
                    rows.into_iter().map(Cow::Owned).collect::<Vec<_>>(),
                    fact_of,
                    OnceLock::from(admitted),
                    None,
                )
            }
            Admission::Prepared {
                admitted,
                identified,
            } => {
                let fact_count = admitted.fact_count();
                let domain = admitted.domain();
                let relations = admitted.relations().to_vec();
                let rules = admitted.rules().to_vec();
                let source_id = admitted.source_id();
                let fact_of = vec![Vec::new(); relations.len()];
                (
                    domain,
                    relations,
                    rules,
                    fact_count,
                    source_id,
                    Vec::new(),
                    fact_of,
                    OnceLock::new(),
                    Some((admitted, identified)),
                )
            }
        };
        let facts = prepared_admission
            .as_ref()
            .map_or(wire_facts.as_slice(), |(admitted, _)| admitted.facts());
        if let Some((rule, bits)) = join_order {
            if bits > 7
                || rules
                    .get(rule as usize)
                    .is_none_or(|rule| rule.body.len() != 3)
            {
                return Err(Error::Source);
            }
        }
        let mut grows = vec![false; declared.len()];
        // The premise slots a derived row of each relation needs: the longest
        // body of any rule heading it. One for a relation nothing derives, so
        // that no column is zero-length.
        let mut premise_width = vec![1u8; declared.len()];
        for rule in &rules {
            grows[rule.head.relation as usize] = true;
            let head = rule.head.relation as usize;
            premise_width[head] = premise_width[head].max(rule.body.len() as u8);
        }
        let mut first_fact = 0u32;
        let mut relations: Box<[RelationPlan]> = declared
            .iter()
            .zip(facts)
            .zip(fact_of)
            .zip(grows.iter().zip(&premise_width))
            .map(|(((relation, rows), fact_of), (&grows, &premise_width))| {
                let count = (rows.len() / usize::from(relation.arity)) as u32;
                let universe = relation.universe;
                let capacity = if grows {
                    universe.min(u64::from(row_bound)) as u32
                } else {
                    count
                };
                let bitmap = grows && policy.bitmap_direct(universe);
                let slots = if bitmap { 0 } else { table_slots(capacity) };
                let plan = RelationPlan {
                    arity: relation.arity,
                    grows,
                    universe,
                    capacity,
                    bitmap,
                    slots,
                    slot_mask: slots.wrapping_sub(1),
                    premise_width,
                    ordered: false,
                    count,
                    rows: Box::new([]),
                    fact_of: fact_of.into_boxed_slice(),
                    first_fact,
                    fact_rows: Box::new([]),
                    fact_order: OnceLock::new(),
                };
                first_fact += count;
                plan
            })
            .collect();
        let mut steps = Vec::new();
        let mut step_plans = Vec::new();
        // The columns each step's inline atom's index keys on, beside `steps`.
        // Planning reads them and the loop never does, so the `Step` record
        // does not carry them.
        let mut other_masks: Vec<u8> = Vec::new();
        let mut links: Vec<Link> = Vec::new();
        // One `(relation, mask)` per join index, in the order the steps first
        // ask for them. The `Index` records themselves are built at the end.
        let mut shapes: Vec<(u32, u8)> = Vec::new();
        for (rule_index, rule) in rules.iter().enumerate() {
            let head_arity = rule.head.slots.len();
            let body_len = rule.body.len();
            for position in 0..body_len {
                let delta_atom = &rule.body[position];
                let mut bound = [false; MAX_VARIABLES];
                let mut delta_ops = [Op::none(); MAX_ARITY];
                for (column, slot) in delta_atom.slots.iter().enumerate() {
                    delta_ops[column] = match *slot {
                        Slot::Constant(value) => Op::new(OP_CONST, value),
                        Slot::Variable(v) => {
                            let kind = if bound[usize::from(v)] {
                                OP_CHECK
                            } else {
                                bound[usize::from(v)] = true;
                                OP_BIND
                            };
                            Op::new(kind, u32::from(v))
                        }
                    };
                }
                // The non-delta atoms, in the join order this plan chooses:
                // either a Worst-Case Optimal Join (WCOJ) / Leapfrog Triejoin
                // group over static relations sharing one free variable, or a
                // cardinality-aware greedy order (smallest expected bucket
                // fan-out first, then fewest free variables, most bound keys,
                // and body order). `Link::old` and `Link::position` carry the
                // semantics and are read from the body position.
                let mut pending = [0usize; MAX_BODY];
                let mut remaining = 0usize;
                for other in 0..body_len {
                    if other != position {
                        pending[remaining] = other;
                        remaining += 1;
                    }
                }
                let first_link = links.len() as u32;
                let mut inline: Option<(u32, u32, [Op; MAX_ARITY], u8, u8)> = None;
                let mut in_head = [false; MAX_VARIABLES];
                for slot in &rule.head.slots {
                    if let Slot::Variable(v) = *slot {
                        in_head[usize::from(v)] = true;
                    }
                }
                // One past the deepest join level that binds a head variable.
                // Demotion below rewrites key columns only, never a binding, so
                // this survives it.
                let mut resume = 0usize;
                let mut step_plan = StepPlan::none();
                let overridden = join_order.filter(|&(chosen, _)| chosen == rule_index as u32);
                if overridden.is_none() && remaining >= 2 {
                    if let Some(wcoj) =
                        Self::find_wcoj_group(&rule.body, &pending[..remaining], &bound, &relations)
                    {
                        // Place the WCOJ group first, preserving any tail atom
                        // after it.
                        let mut reordered = [0usize; MAX_BODY];
                        reordered[..wcoj.count].copy_from_slice(&wcoj.group[..wcoj.count]);
                        let mut tail = wcoj.count;
                        for &pos in &pending[..remaining] {
                            if !wcoj.group[..wcoj.count].contains(&pos) {
                                reordered[tail] = pos;
                                tail += 1;
                            }
                        }
                        pending[..remaining].copy_from_slice(&reordered[..remaining]);
                        step_plan.wcoj_count = wcoj.count as u8;
                        step_plan.wcoj_var = wcoj.var as u8;
                        step_plan.wcoj_col = wcoj.cols;
                        step_plan.wcoj_check = u8::from(wcoj.needs_check);
                    }
                }
                let wcoj_count = usize::from(step_plan.wcoj_count);
                let delta_bound = bound;
                for slot in 0..remaining {
                    if let Some((_, bits)) = overridden {
                        if slot == 0 && bits & (1 << position) != 0 {
                            pending.swap(0, 1);
                        }
                    } else if slot >= wcoj_count {
                        let mut best = slot;
                        let mut best_card = u128::MAX;
                        let mut best_key_space = 1u128;
                        let mut best_free = u32::MAX;
                        let mut best_keys = 0u32;
                        for (offset, &pos) in pending[slot..remaining].iter().enumerate() {
                            let atom = &rule.body[pos];
                            let (keys, free) = Self::binding(atom, &bound);
                            let rel_plan = &relations[atom.relation as usize];
                            let card = if rel_plan.grows && rel_plan.count == 0 {
                                u128::from(rel_plan.capacity)
                            } else {
                                u128::from(rel_plan.count)
                            };
                            let key_space = power_u128(domain, keys);
                            let better = if offset == 0 {
                                true
                            } else {
                                let lhs = card.saturating_mul(best_key_space);
                                let rhs = best_card.saturating_mul(key_space);
                                lhs < rhs
                                    || (lhs == rhs
                                        && (free < best_free
                                            || (free == best_free && keys > best_keys)))
                            };
                            if better {
                                best = slot + offset;
                                best_card = card;
                                best_key_space = key_space;
                                best_free = free;
                                best_keys = keys;
                            }
                        }
                        pending.swap(slot, best);
                    }
                    let body_position = pending[slot];
                    let atom = &rule.body[body_position];
                    let (ops, mask) = if slot < wcoj_count {
                        // Every WCOJ link keys on `delta_bound` alone and
                        // independently binds `wcoj_var`.
                        let mut local_bound = delta_bound;
                        Self::link_ops(atom, &mut local_bound)
                    } else {
                        Self::link_ops(atom, &mut bound)
                    };
                    if slot + 1 == wcoj_count {
                        bound[usize::from(step_plan.wcoj_var)] = true;
                        if in_head[usize::from(step_plan.wcoj_var)] {
                            resume = wcoj_count;
                        }
                    } else if slot >= wcoj_count {
                        let binds_head = ops
                            .iter()
                            .take(atom.slots.len())
                            .any(|op| op.kind == OP_BIND && in_head[op.value as usize]);
                        if binds_head {
                            resume = slot + 1;
                        }
                    }
                    let relation = atom.relation;
                    // The shape only. Which addressing kind this index gets,
                    // and whether the atom keys on every column it binds, are
                    // decided after the last step is known, because both read
                    // the probes **every** step makes into this one index.
                    let index = Self::slot(&mut shapes, relation, mask);
                    let link = Link {
                        ops,
                        relation,
                        index,
                        kind: KIND_UNARY,
                        arity: atom.slots.len() as u8,
                        old: u8::from(body_position < position),
                        position: body_position as u8,
                        mask,
                        _pad: [0; 19],
                    };
                    if remaining == 1 {
                        // One other atom: it stays inline in the `Step` and
                        // nothing is pushed, so a two-atom rule occupies no
                        // entry of the link pool.
                        inline = Some((relation, index, ops, mask, link.old));
                    } else {
                        links.push(link);
                    }
                }
                if overridden.is_none() && remaining >= 2 && wcoj_count == 0 {
                    let step_links = &links[first_link as usize..first_link as usize + remaining];
                    if step_links
                        .iter()
                        .any(|link| relations[link.relation as usize].grows)
                        && Self::has_commutable_links(step_links)
                    {
                        step_plan.dynamic_order = 1;
                    }
                }
                let (other, index, other_ops, other_mask, mode) = match inline {
                    None => (NONE, NONE, [Op::none(); MAX_ARITY], 0u8, MODE_UNARY),
                    Some((relation, index, ops, mask, old)) => (
                        relation,
                        index,
                        ops,
                        mask,
                        if old != 0 { MODE_FULL } else { MODE_ALL },
                    ),
                };
                let mut head_ops = [Op::none(); MAX_ARITY];
                for (column, slot) in rule.head.slots.iter().enumerate() {
                    head_ops[column] = match *slot {
                        Slot::Constant(value) => Op::new(OP_CONST, value),
                        Slot::Variable(v) => Op::new(OP_BIND, u32::from(v)),
                    };
                }
                steps.push(Step {
                    delta_ops,
                    other_ops,
                    head_ops,
                    rule: rule_index as u32,
                    head: rule.head.relation,
                    delta: delta_atom.relation,
                    other,
                    index,
                    links: first_link,
                    mode,
                    delta_arity: delta_atom.slots.len() as u8,
                    head_arity: head_arity as u8,
                    position: position as u8,
                    kind: KIND_UNARY,
                    head_bitmap: u8::from(relations[rule.head.relation as usize].bitmap),
                    link_count: remaining as u8,
                    resume: resume as u8,
                });
                step_plans.push(step_plan);
                other_masks.push(other_mask);
            }
        }
        // **The three passes the probe-count rule needs.** The quantity the
        // policy rules a static index on is the bucket lookups it receives,
        // which is a property of every step in the program, so nothing above
        // could decide a kind. Each pass walks lists of at most a few hundred
        // entries, at plan time.
        //
        // 1. Estimate the probes each shape receives, with every atom keying on
        //    every column it binds.
        // 2. Demote the masks that estimate says will not be addressed
        //    directly. A demoted link may land on a mask the plan already
        //    holds, so the shapes are re-slotted from the links afterwards and
        //    a shape nothing points at any more disappears.
        // 3. Estimate again on the final masks, choose each kind, materialize,
        //    and write the kinds back into the steps and links that read them.
        //
        // Demotion does not move a probe count: a row a demoted bucket yields
        // and the join rejects produces no descent, so every level's lookup
        // count is what it was. That is what lets the estimate of pass 1 decide
        // pass 2 without a fixed point.
        let probes =
            Self::estimate_probes(domain, &steps, &step_plans, &links, &shapes, &relations);
        let mut demotion = Demotion {
            domain,
            policy,
            relations: &relations,
            facts,
            pays: Vec::new(),
        };
        let mut wcoj_link = vec![false; links.len()];
        for (step, plan) in steps.iter().zip(&step_plans) {
            if plan.wcoj_count > 0 {
                let first = step.links as usize;
                for flag in &mut wcoj_link[first..first + usize::from(plan.wcoj_count)] {
                    *flag = true;
                }
            }
        }
        for (link, &is_wcoj) in links.iter_mut().zip(&wcoj_link) {
            if !is_wcoj {
                demotion.apply(
                    link.relation,
                    probes[link.index as usize],
                    &mut link.ops,
                    &mut link.mask,
                );
            }
        }
        for (step, other_mask) in steps.iter_mut().zip(other_masks.iter_mut()) {
            if step.index != NONE {
                demotion.apply(
                    step.other,
                    probes[step.index as usize],
                    &mut step.other_ops,
                    other_mask,
                );
            }
        }
        drop(demotion);
        let mut shapes: Vec<(u32, u8)> = Vec::new();
        for link in links.iter_mut() {
            link.index = Self::slot(&mut shapes, link.relation, link.mask);
        }
        for (step, &other_mask) in steps.iter_mut().zip(&other_masks) {
            if step.index != NONE {
                step.index = Self::slot(&mut shapes, step.other, other_mask);
            }
        }
        let probes =
            Self::estimate_probes(domain, &steps, &step_plans, &links, &shapes, &relations);
        let mut orderable = Self::ordered_relations(&steps, &links, &shapes, &relations);
        // A static relation whose facts are not already sorted by `wcoj_col`
        // within each bucket of its WCOJ mask stays in CSR/sorted order so its
        // index rows can be bucket-sorted without reordering `facts`.
        for (step, plan) in steps.iter().zip(&step_plans) {
            if plan.wcoj_count == 0 {
                continue;
            }
            let first = step.links as usize;
            for i in 0..usize::from(plan.wcoj_count) {
                let link = &links[first + i];
                let r = link.relation as usize;
                if orderable[r]
                    && !Self::facts_sorted_for_wcoj(
                        domain,
                        link.mask,
                        usize::from(relations[r].arity),
                        usize::from(plan.wcoj_col[i]),
                        &facts[r],
                    )
                {
                    orderable[r] = false;
                }
            }
        }
        let mut indexes: Vec<Index> = Vec::with_capacity(shapes.len());
        let mut proof_positions = proof_preparation.then(|| vec![Vec::new(); relations.len()]);
        let prepared = {
            let mut build_indexes = |workers: usize| {
                for (&(relation, mask), &probes) in shapes.iter().zip(&probes) {
                    let r = relation as usize;
                    // A relation stored in index order is written once, by the
                    // counting sort that builds its index, into zeroed address
                    // space.
                    let mut ordered = if orderable[r] {
                        vec![0u32; facts[r].len()]
                    } else {
                        Vec::new()
                    };
                    let index = Self::index(
                        domain,
                        policy,
                        relation,
                        mask,
                        probes,
                        &relations[r],
                        &facts[r],
                        orderable[r].then_some(&mut ordered[..]),
                        workers,
                        proof_positions.as_mut().map(|positions| &mut positions[r]),
                    );
                    if index.kind == KIND_RUN {
                        relations[r].ordered = true;
                        relations[r].rows = ordered.into_boxed_slice();
                    }
                    indexes.push(index);
                }
            };
            if let Some((admitted, false)) = &prepared_admission {
                Some(Self::identify_beside(threads, &mut build_indexes, || {
                    admitted.binding()
                }))
            } else {
                build_indexes(threads);
                prepared_admission
                    .as_ref()
                    .map(|(admitted, _)| admitted.binding())
            }
        };
        let source_id = prepared
            .as_ref()
            .map_or(source_id, PreparedBinding::source_id);
        let facts = match prepared_admission {
            Some((admitted, _)) => admitted.into_facts(),
            None => wire_facts,
        };
        // Every other relation keeps its facts as they are: borrowed ones are
        // copied once, owned ones move.
        for (plan, rows) in relations.iter_mut().zip(facts) {
            if !plan.ordered {
                plan.rows = rows.into_owned().into_boxed_slice();
            } else if matches!(source, SourceForm::Wire(_)) {
                // A wire source's fact order is the program's and is kept; a
                // prepared source's is sorted order, rebuilt on request or
                // retained by proof preparation.
                plan.fact_rows = rows.into_owned().into_boxed_slice();
            } else if proof_preparation {
                plan.fact_order = OnceLock::from(rows.into_owned().into_boxed_slice());
            }
        }
        for link in links.iter_mut() {
            link.kind = indexes[link.index as usize].kind;
        }
        // Ensure every static WCOJ index bucket is sorted ascending by its free
        // column. Sorted prepared facts already satisfy this in one linear
        // check; unsorted wire facts sort only the affected buckets.
        for (step, plan) in steps.iter().zip(&step_plans) {
            if plan.wcoj_count == 0 {
                continue;
            }
            let first = step.links as usize;
            for i in 0..usize::from(plan.wcoj_count) {
                let link = &links[first + i];
                let idx = link.index as usize;
                let rel = link.relation as usize;
                Self::ensure_wcoj_index_sorted(
                    &mut indexes[idx],
                    &relations[rel].rows,
                    usize::from(relations[rel].arity),
                    usize::from(plan.wcoj_col[i]),
                );
            }
        }
        for step in steps.iter_mut() {
            if step.index != NONE {
                step.kind = indexes[step.index as usize].kind;
            }
        }
        // A step whose delta relation never grows scans its delta in the first
        // round only, so an index only such steps probe is never probed after
        // the first round and needs no row derived later.
        for step in steps.iter() {
            if !relations[step.delta as usize].grows {
                continue;
            }
            if step.link_count > 1 {
                let first = step.links as usize;
                for link in &links[first..first + usize::from(step.link_count)] {
                    let index = &mut indexes[link.index as usize];
                    index.recurring = !index.is_static();
                }
            } else if step.index != NONE {
                let index = &mut indexes[step.index as usize];
                index.recurring = !index.is_static();
            }
        }
        Ok(Self {
            record: Box::new(SourceRecord {
                form: source,
                relations: declared,
                rules,
                fact_count,
                source_id,
                admitted,
                prepared,
                proof_positions,
            }),
            relations,
            steps: steps.into_boxed_slice(),
            step_plans: step_plans.into_boxed_slice(),
            links: links.into_boxed_slice(),
            indexes: indexes.into_boxed_slice(),
            domain,
            row_bound,
            policy,
            threads: threads as u32,
        })
    }

    /// Hash a prepared source's identity on a thread of its own while `build`
    /// runs on the calling thread with the remaining `threads - 1` workers,
    /// and return the identity. If the thread cannot be started, both run
    /// here, one after the other.
    #[cfg(feature = "parallel")]
    fn identify_beside<T: Send>(
        threads: usize,
        build: &mut dyn FnMut(usize),
        identify: impl FnOnce() -> T + Send,
    ) -> T {
        let mut identify = Some(identify);
        let result = std::thread::scope(|scope| {
            match std::thread::Builder::new().spawn_scoped(scope, || identify.take().unwrap()()) {
                Ok(hash) => {
                    build(threads.saturating_sub(1).max(1));
                    Some(
                        hash.join()
                            .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                    )
                }
                Err(_) => {
                    build(threads);
                    None
                }
            }
        });
        result.unwrap_or_else(|| identify.take().unwrap()())
    }

    /// Without the `parallel` feature every admission arrives identified, so
    /// this only keeps the one call site free of a configuration branch.
    #[cfg(not(feature = "parallel"))]
    fn identify_beside<T>(
        threads: usize,
        build: &mut dyn FnMut(usize),
        identify: impl FnOnce() -> T,
    ) -> T {
        build(threads);
        identify()
    }

    /// How well an atom is constrained by what is already bound: the number of
    /// its columns a constant or a bound variable fixes, and the number of
    /// distinct variables it would newly bind. The join order prefers more of
    /// the first and then fewer of the second.
    fn binding(atom: &AtomRef, bound: &[bool; MAX_VARIABLES]) -> (u32, u32) {
        let mut keys = 0u32;
        let mut free = [false; MAX_VARIABLES];
        let mut width = 0u32;
        for slot in &atom.slots {
            match *slot {
                Slot::Constant(_) => keys += 1,
                Slot::Variable(v) if bound[usize::from(v)] => keys += 1,
                Slot::Variable(v) => {
                    if !free[usize::from(v)] {
                        free[usize::from(v)] = true;
                        width += 1;
                    }
                }
            }
        }
        (keys, width)
    }

    /// One non-delta atom's column operations and its index mask, and the
    /// variables it binds folded into `bound` for the atoms after it.
    ///
    /// Key columns are the constants and the variables already bound; a free
    /// variable binds at its first column and checks equality at any repeat.
    /// For a body of two atoms the `bound` fold that follows has no reader,
    /// because no atom comes after the single link.
    fn link_ops(atom: &AtomRef, bound: &mut [bool; MAX_VARIABLES]) -> ([Op; MAX_ARITY], u8) {
        let mut ops = [Op::none(); MAX_ARITY];
        let mut mask = 0u8;
        let mut free = [false; MAX_VARIABLES];
        for (column, slot) in atom.slots.iter().enumerate() {
            ops[column] = match *slot {
                Slot::Constant(value) => {
                    mask |= 1 << column;
                    Op::new(OP_CONST, value)
                }
                Slot::Variable(v) if bound[usize::from(v)] => {
                    mask |= 1 << column;
                    Op::new(OP_KEY, u32::from(v))
                }
                Slot::Variable(v) if free[usize::from(v)] => Op::new(OP_CHECK, u32::from(v)),
                Slot::Variable(v) => {
                    free[usize::from(v)] = true;
                    Op::new(OP_BIND, u32::from(v))
                }
            };
        }
        for (v, &bound_here) in free.iter().enumerate() {
            if bound_here {
                bound[v] = true;
            }
        }
        (ops, mask)
    }

    /// The slot of the join index over `relation` on `mask`, appending one when
    /// the plan does not hold it yet. Two atoms that ask the same question of
    /// the same relation share an index, which is what makes a demoted mask
    /// free when it lands on one the plan already holds.
    fn slot(shapes: &mut Vec<(u32, u8)>, relation: u32, mask: u8) -> u32 {
        match shapes.iter().position(|&s| s == (relation, mask)) {
            Some(slot) => slot as u32,
            None => {
                shapes.push((relation, mask));
                (shapes.len() - 1) as u32
            }
        }
    }

    /// Bucket lookups each join index is estimated to receive in one
    /// evaluation, in the order of `shapes`.
    ///
    /// This is the quantity [`DIRECT_STATIC_PROBES`] is written in, because a
    /// density of key space per row does not separate two programs that agree
    /// on key space and rows and differ by an order of magnitude in how often
    /// they probe. The estimate is
    ///
    /// > the delta relation's rows, times the average fan-out of every link
    /// > **before** this one in the step's join order,
    ///
    /// summed over every step that can run. It is exact at the first level of a
    /// step whose delta relation never grows, because the delta scan is then
    /// that relation's fact count; after that it assumes the levels are
    /// independent.
    ///
    /// **A step whose delta relation never grows and which has a body atom
    /// before its delta atom never runs at all**, and the estimate says so
    /// rather than scaling the total down afterwards. Such a step can only run
    /// in the first round — after it the delta range is empty — and in the
    /// first round every relation's `delta_lo` is zero, so the earlier atom's
    /// limit is zero and `evaluate_into` skips the step. So a rule over one
    /// input relation contributes the probes of the single step whose delta
    /// atom is its first body atom, not of all of its steps.
    ///
    /// **Where it is weak, and in which direction.** A step whose delta
    /// relation grows has no row count at plan time, so the estimate uses that
    /// relation's capacity, which at the default row bound is 2^24. That
    /// overestimates the probes and therefore biases such an index towards
    /// direct, which is the cheap-probe and expensive-build side; what a wrong
    /// choice there can cost is bounded by [`MAX_DIRECT_KEYS`].
    /// Select a WCOJ / Leapfrog Triejoin group among the non-delta atoms of a
    /// step: at least two static atoms whose sole unbound variable is one shared
    /// variable `v`.
    fn find_wcoj_group(
        body: &[AtomRef],
        pending: &[usize],
        delta_bound: &[bool; MAX_VARIABLES],
        relations: &[RelationPlan],
    ) -> Option<WcojGroup> {
        let mut best_var = 0usize;
        let mut best_group = [0usize; MAX_BODY];
        let mut best_cols = [0u8; MAX_BODY];
        let mut best_count = 0usize;
        let mut best_check = false;
        for var in 0..MAX_VARIABLES {
            if delta_bound[var] {
                continue;
            }
            let mut group = [0usize; MAX_BODY];
            let mut cols = [0u8; MAX_BODY];
            let mut count = 0usize;
            let mut needs_check = false;
            for &pos in pending {
                let atom = &body[pos];
                if relations[atom.relation as usize].grows {
                    continue;
                }
                let mut free_col = None;
                let mut repeated = false;
                let mut valid = true;
                for (col, slot) in atom.slots.iter().enumerate() {
                    match *slot {
                        Slot::Constant(_) => {}
                        Slot::Variable(u) if usize::from(u) == var => {
                            if free_col.is_none() {
                                free_col = Some(col as u8);
                            } else {
                                repeated = true;
                            }
                        }
                        Slot::Variable(u) if delta_bound[usize::from(u)] => {}
                        Slot::Variable(_) => {
                            valid = false;
                            break;
                        }
                    }
                }
                if valid {
                    if let Some(col) = free_col {
                        group[count] = pos;
                        cols[count] = col;
                        count += 1;
                        needs_check |= repeated;
                    }
                }
            }
            if count >= 2 && count > best_count {
                best_var = var;
                best_group = group;
                best_cols = cols;
                best_count = count;
                best_check = needs_check;
            }
        }
        (best_count >= 2).then_some(WcojGroup {
            var: best_var,
            group: best_group,
            cols: best_cols,
            count: best_count,
            needs_check: best_check,
        })
    }

    /// Whether any pair of links in a step can be reordered without violating
    /// variable-binding dependencies.
    fn has_commutable_links(links: &[Link]) -> bool {
        let mut binds = [0u32; MAX_BODY];
        let mut reads = [0u32; MAX_BODY];
        for (i, link) in links.iter().enumerate() {
            for op in link.ops.iter().take(usize::from(link.arity)) {
                match op.kind {
                    OP_BIND => binds[i] |= 1u32 << op.value,
                    OP_KEY | OP_CHECK => reads[i] |= 1u32 << op.value,
                    _ => {}
                }
            }
        }
        for i in 0..links.len() {
            for j in (i + 1)..links.len() {
                if binds[i] & reads[j] == 0 && binds[j] & reads[i] == 0 {
                    return true;
                }
            }
        }
        false
    }

    /// Whether a static relation's facts are already non-decreasing in
    /// `free_col` within every bucket of `mask`.
    fn facts_sorted_for_wcoj(
        domain: u32,
        mask: u8,
        arity: usize,
        free_col: usize,
        facts: &[u32],
    ) -> bool {
        let count = facts.len() / arity;
        if count <= 1 {
            return true;
        }
        let mut prev_key = key_of(domain, mask, &facts[..arity]);
        let mut prev_val = facts[free_col];
        for row in 1..count {
            let tuple = &facts[row * arity..row * arity + arity];
            let key = key_of(domain, mask, tuple);
            let val = tuple[free_col];
            if key == prev_key && val < prev_val {
                return false;
            }
            if key < prev_key {
                // Non-monotonic keys mean buckets are interleaved; check by
                // sorting in the CSR index instead of relying on `KIND_RUN`.
                return false;
            }
            prev_key = key;
            prev_val = val;
        }
        true
    }

    /// Ensure every bucket of a static index is sorted ascending by `free_col`.
    fn ensure_wcoj_index_sorted(index: &mut Index, facts: &[u32], arity: usize, free_col: usize) {
        if index.kind == KIND_RUN || index.rows.len() <= 1 {
            return;
        }
        let bucket_offsets: &[u32] = match index.kind {
            KIND_CSR => &index.offsets[..index.offsets.len().saturating_sub(1)],
            KIND_RANKED => &index.offsets[index.keys.len()..],
            KIND_SORTED => &index.offsets,
            _ => return,
        };
        for pair in bucket_offsets.windows(2) {
            let start = pair[0] as usize;
            let end = pair[1] as usize;
            if end <= start + 1 {
                continue;
            }
            let bucket = &mut index.rows[start..end];
            let mut sorted = true;
            let mut prev = facts[bucket[0] as usize * arity + free_col];
            for &row in &bucket[1..] {
                let val = facts[row as usize * arity + free_col];
                if val < prev {
                    sorted = false;
                    break;
                }
                prev = val;
            }
            if !sorted {
                bucket.sort_unstable_by_key(|&row| (facts[row as usize * arity + free_col], row));
            }
        }
    }

    fn estimate_probes(
        domain: u32,
        steps: &[Step],
        step_plans: &[StepPlan],
        links: &[Link],
        shapes: &[(u32, u8)],
        relations: &[RelationPlan],
    ) -> Vec<u64> {
        let mut probes = vec![0u64; shapes.len()];
        for (step, plan) in steps.iter().zip(step_plans) {
            if Self::step_is_dead(step, links, relations) {
                continue;
            }
            let reaching = u64::from(relations[step.delta as usize].capacity);
            if step.link_count > 1 {
                let first = step.links as usize;
                let wcoj_count = usize::from(plan.wcoj_count);
                let mut reaching = reaching;
                for (slot, link) in links[first..first + usize::from(step.link_count)]
                    .iter()
                    .enumerate()
                {
                    let slot_probes = &mut probes[link.index as usize];
                    *slot_probes = slot_probes.saturating_add(reaching);
                    if slot + 1 >= wcoj_count {
                        reaching = reaching.saturating_mul(Self::fan_out(
                            domain,
                            link.relation,
                            link.mask,
                            relations,
                        ));
                    }
                }
            } else if step.index != NONE {
                let slot = &mut probes[step.index as usize];
                *slot = slot.saturating_add(reaching);
            }
        }
        probes
    }

    /// Whether `evaluate_into` can never run this step.
    ///
    /// A step whose delta relation never grows scans its delta in the first
    /// round and nowhere else, and in the first round every relation's
    /// `delta_lo` is zero, so a body atom before the delta atom bounds the step
    /// to no rows at all. The kernel reads that as `empty` and skips it.
    fn step_is_dead(step: &Step, links: &[Link], relations: &[RelationPlan]) -> bool {
        if relations[step.delta as usize].grows {
            return false;
        }
        if step.link_count > 1 {
            let first = step.links as usize;
            links[first..first + usize::from(step.link_count)]
                .iter()
                .any(|link| link.old != 0)
        } else {
            step.mode == MODE_FULL
        }
    }

    /// Which relations may be stored in the order of their one join index, so
    /// that a bucket of that index is a contiguous range of the relation's
    /// own tuples.
    ///
    /// Storing a relation in index order renumbers its rows, and a row number
    /// is observable in three places, each of which this rule covers:
    ///
    /// 1. **The bucket order.** A counting sort is stable, so the rows of one
    ///    bucket keep their ascending fact order; the derivations a bucket
    ///    produces, and their order, are unchanged.
    /// 2. **The limit of a link that joins only older rows.** A static
    ///    relation's `delta_lo` is zero in the first round, where the step is
    ///    skipped, and its row count ever after, so the limit never separates
    ///    two rows whatever their numbers.
    /// 3. **A delta scan, which walks rows in number order.** A static
    ///    relation's delta is scanned in the first round only, so the rule
    ///    admits a relation only when no step can scan it then: a step with a
    ///    link limited to older rows, or with any other atom over a relation
    ///    with no initial rows, is skipped in the first round by
    ///    `evaluate_into`.
    ///
    /// The certificate names a premise by fact index, which
    /// [`Demand::certificate`] recovers from the position through the same
    /// counting sort, and [`Demand::rows`] returns the fact order.
    ///
    /// Only a relation with **one** join index qualifies, because its rows
    /// have one order; and only a direct one, whose kind is then `KIND_RUN`.
    fn ordered_relations(
        steps: &[Step],
        links: &[Link],
        shapes: &[(u32, u8)],
        relations: &[RelationPlan],
    ) -> Vec<bool> {
        let mut indexes = vec![0u32; relations.len()];
        for &(relation, _) in shapes {
            indexes[relation as usize] += 1;
        }
        let mut orderable: Vec<bool> = relations
            .iter()
            .zip(&indexes)
            .map(|(plan, &count)| !plan.grows && count == 1)
            .collect();
        let empty = |relation: u32| relations[relation as usize].count == 0;
        for step in steps {
            if Self::step_is_dead(step, links, relations) {
                continue;
            }
            let skipped = if step.link_count > 1 {
                let first = step.links as usize;
                links[first..first + usize::from(step.link_count)]
                    .iter()
                    .any(|link| empty(link.relation))
            } else {
                step.mode == MODE_ALL && empty(step.other)
            };
            if !skipped {
                orderable[step.delta as usize] = false;
            }
        }
        orderable
    }

    /// Rows one bucket of an index over `relation` on `mask` is estimated to
    /// hold: the relation's rows over its distinct keys, with the distinct keys
    /// estimated as `min(key_space, rows)`.
    ///
    /// Exact whenever every key of the mask is present; an overestimate of the
    /// distinct keys otherwise, so an underestimate of the fan-out. The
    /// demotion guard
    /// does **not** use this estimate, because the case it has to refuse is
    /// exactly the concentrated relation this gets wrong.
    fn fan_out(domain: u32, relation: u32, mask: u8, relations: &[RelationPlan]) -> u64 {
        let plan = &relations[relation as usize];
        let rows = u64::from(plan.capacity).max(1);
        let keys = power(domain, mask.count_ones()).min(rows).max(1);
        rows.div_ceil(keys).max(1)
    }
}

/// The plan-time state of [`Demotion::apply`]: the one pass over the rows each
/// `(relation, mask)` needs, kept so that three steps asking the same question
/// of the same relation pay for it once.
struct Demotion<'a> {
    domain: u32,
    policy: Policy,
    relations: &'a [RelationPlan],
    /// Each relation's facts, in fact order.
    facts: &'a [Cow<'a, [u32]>],
    pays: Vec<((u32, u8), bool)>,
}

impl Demotion<'_> {
    /// Drop bound columns out of a static join index's key until the key space
    /// is one the policy addresses directly, and verify the dropped columns
    /// against the matched row instead.
    ///
    /// **A fully bound atom does not have to index on every column it binds.**
    /// The third atom `edge(z,x)` of a triangle rule binds both of its columns,
    /// so the plan asks for a key space of `domain^2` — 64 MiB of offsets at a
    /// domain of 4,096, for a relation of a few tens of thousands of rows — and
    /// the policy answers that with a sorted index and a binary search. An
    /// index on column zero alone has a key space of `domain`,
    /// 16 KiB of offsets, a build in microseconds and a probe of one load; its
    /// buckets then hold the rows of every value of column one, and the join
    /// rejects the ones that disagree.
    ///
    /// **The plan already has the operation that does the rejecting.** A key
    /// column holding an already-bound variable is [`OP_KEY`], which the key
    /// folds of [`Demand::run`] and [`Demand::bucket`] multiply into the packed
    /// key and which [`Demand::join`] and [`Demand::bind_link`] compare against
    /// the row only under their verify flag. [`OP_CHECK`] is the other half of
    /// that pair: the key folds skip it and the two join sites compare it
    /// unconditionally. So demoting a column is `OP_KEY → OP_CHECK` and one
    /// mask bit, and **no line of either kernel changes**: no new op kind, no
    /// new addressing kind, no new instantiation and no new storage. A plan
    /// that demotes nothing executes exactly the code it would without this
    /// pass.
    ///
    /// Three properties this rests on:
    ///
    /// 1. The rows a demoted bucket yields, filtered, are the rows the full
    ///    key's bucket yields, **in the same ascending row order**, so the
    ///    derivation order and the certificate bytes are unchanged.
    /// 2. A rejected row produces no candidate and no descent, exactly as a
    ///    repeated variable's equality check already behaves, so `derived`,
    ///    `candidates` and [`Evaluation::lookups`] are all unchanged.
    /// 3. The ascending order also keeps the `row >= limit` break exact, which
    ///    is what bounds a link to the rows derived before this round's delta.
    ///
    /// Automatic indexes, including `CompactMembership`, demote; forced policies keep their
    /// meaning as the corners a measurement moves one structure at a time from,
    /// and the instrumented `AutoUndemoted` policy is `Auto` with this decision
    /// alone undone.
    /// Only a relation that never grows demotes, because the two growing kinds
    /// rebuild their index every round and their build is not the cost here.
    /// Only an `OP_KEY` column demotes: a constant key column would need an
    /// unconditional comparison the plan has no operation for, which would be a
    /// new match arm in both join sites.
    ///
    /// The columns are dropped highest first, so the surviving key is a prefix
    /// of the atom's columns. The prefix is the mask an atom that binds only
    /// its first column already carries, so the demoted index is usually one
    /// the plan is holding anyway: a triangle rule drops from three indexes to
    /// two, and the demoted atom then shares an index some other atom pays to
    /// build.
    fn apply(&mut self, relation: u32, probes: u64, ops: &mut [Op; MAX_ARITY], mask: &mut u8) {
        let Demotion {
            domain,
            policy,
            relations,
            facts,
            pays,
        } = self;
        let (domain, policy) = (*domain, *policy);
        let plan = &relations[relation as usize];
        if !matches!(policy, Policy::Auto | Policy::CompactMembership) || plan.grows {
            return;
        }
        if policy.index_direct(
            power(domain, mask.count_ones()),
            plan.capacity,
            false,
            probes,
        ) {
            return;
        }
        let arity = usize::from(plan.arity);
        let mut candidate = *mask;
        let mut dropped = 0u8;
        loop {
            let Some(column) = (0..arity)
                .rev()
                .find(|&c| candidate & (1u8 << c) != 0 && ops[c].kind == OP_KEY)
            else {
                return;
            };
            let next = candidate & !(1u8 << column);
            if next == 0 {
                // A key of no columns is one bucket holding every row, which is
                // a scan and never the cheaper shape.
                return;
            }
            candidate = next;
            dropped |= 1u8 << column;
            if policy.index_direct(
                power(domain, candidate.count_ones()),
                plan.capacity,
                false,
                probes,
            ) {
                break;
            }
        }
        // One pass over the rows per `(relation, mask)` and not per link: a
        // rule whose every step asks the same question of the same relation
        // would otherwise pay for the pass once per step.
        let answer = match pays.iter().find(|&&(key, _)| key == (relation, candidate)) {
            Some(&(_, answer)) => answer,
            None => {
                let answer = Demand::demotion_pays(
                    domain,
                    candidate,
                    usize::from(plan.arity),
                    &facts[relation as usize],
                );
                pays.push(((relation, candidate), answer));
                answer
            }
        };
        if !answer {
            return;
        }
        for (column, op) in ops.iter_mut().enumerate().take(arity) {
            if dropped & (1u8 << column) != 0 {
                *op = Op::new(OP_CHECK, op.value);
            }
        }
        *mask = candidate;
    }
}

impl Demand {
    /// Whether a demoted key's buckets are small enough to be worth reading.
    ///
    /// **The probe count cancels here, which is why this one is a bucket size
    /// and the index rule is not a density.** Demotion is only reached when the
    /// undemoted mask would be held sorted, so the comparison is one probe
    /// against one probe: `rows / distinct` row reads out of a contiguous
    /// bucket against a binary search over the distinct keys and one row read.
    /// Both sides scale with the probes, and their builds — a sort of the rows
    /// against a counting sort over the demoted key space, which is at most
    /// [`MAX_DIRECT_KEYS`] — are of the same order, so what is left to bound is
    /// the bucket.
    ///
    /// The bucket is **counted** rather than estimated: a `min(key_space,
    /// rows)` estimate of the distinct keys is exact when every key is present
    /// and arbitrarily wrong when they are concentrated, and the wrong
    /// direction is the one that demotes a star-shaped relation into a full
    /// scan. One bitmap over the candidate key space and one pass over the rows
    /// gives the exact count for `key_space / 8` bytes, an eighth of what the
    /// direct index this decides on would allocate.
    fn demotion_pays(domain: u32, mask: u8, arity: usize, facts: &[u32]) -> bool {
        let key_space = power(domain, mask.count_ones());
        debug_assert!(key_space <= MAX_DIRECT_KEYS);
        let rows = facts.len() / arity;
        let mut seen = vec![0u64; (key_space as usize).div_ceil(64)];
        let mut distinct = 0u64;
        for tuple in facts.chunks_exact(arity) {
            let key = key_of(domain, mask, tuple) as usize;
            let bit = 1u64 << (key % 64);
            if seen[key / 64] & bit == 0 {
                seen[key / 64] |= bit;
                distinct += 1;
            }
        }
        distinct > 0 && rows as u64 <= DEMOTE_BUCKET_ROWS.saturating_mul(distinct)
    }

    /// Build one join index: choose its addressing kind from the policy, and
    /// materialize it here when the relation it indexes never grows.
    ///
    /// `facts` are the relation's facts in fact order. With an `order`
    /// destination, a direct index over a static relation is built as
    /// `KIND_RUN` and the relation's tuples are written into the destination
    /// in index order.
    #[allow(clippy::too_many_arguments)]
    fn index(
        domain: u32,
        policy: Policy,
        relation: u32,
        mask: u8,
        probes: u64,
        plan: &RelationPlan,
        facts: &[u32],
        order: Option<&mut [u32]>,
        workers: usize,
        positions: Option<&mut Vec<u32>>,
    ) -> Index {
        let key_space = power(domain, mask.count_ones());
        let direct = policy.index_direct(key_space, plan.capacity, plan.grows, probes);
        let arity = usize::from(plan.arity);
        if !plan.grows
            && direct
            && matches!(policy, Policy::Auto | Policy::CompactMembership)
            && key_space > STATIC_RANKED_DENSITY * (facts.len() / arity).max(1) as u64
            && probes < key_space
        {
            let (distinct, offsets, rows) = Self::sorted(domain, mask, arity, facts);
            let mut bits = vec![0u64; (key_space as usize).div_ceil(64)];
            for key in distinct {
                bits[key as usize / 64] |= 1u64 << (key % 64);
            }
            let mut ranked = Vec::with_capacity(bits.len() + offsets.len());
            let mut rank = 0u32;
            for &word in &bits {
                ranked.push(rank);
                rank += word.count_ones();
            }
            ranked.extend(offsets);
            return Index {
                relation,
                mask,
                kind: KIND_RANKED,
                key_space,
                slots: key_space as u32,
                slot_mask: 0,
                recurring: false,
                keys: bits.into_boxed_slice(),
                offsets: ranked.into_boxed_slice(),
                rows: rows.into_boxed_slice(),
            };
        }
        if let (Some(destination), false, true) = (order, plan.grows, direct) {
            let offsets = if let Some(positions) = positions {
                let (offsets, rows) =
                    Self::csr(domain, mask, key_space as usize, arity, facts, workers);
                Self::place_fact_tuples(arity, facts, &rows, destination);
                *positions = rows;
                offsets
            } else {
                Self::csr_tuples(
                    domain,
                    mask,
                    key_space as usize,
                    arity,
                    facts,
                    destination,
                    workers,
                )
            };
            return Index {
                relation,
                mask,
                kind: KIND_RUN,
                key_space,
                slots: key_space as u32,
                slot_mask: 0,
                recurring: false,
                keys: Box::new([]),
                offsets: offsets.into_boxed_slice(),
                rows: Box::new([]),
            };
        }
        match (plan.grows, direct) {
            (true, true) => Index {
                relation,
                mask,
                kind: KIND_CHAIN,
                key_space,
                slots: key_space as u32,
                slot_mask: 0,
                recurring: false,
                keys: Box::new([]),
                offsets: Box::new([]),
                rows: Box::new([]),
            },
            (true, false) => {
                let slots = table_slots(plan.capacity);
                Index {
                    relation,
                    mask,
                    kind: KIND_HASHED,
                    key_space,
                    slots,
                    slot_mask: slots - 1,
                    recurring: false,
                    keys: Box::new([]),
                    offsets: Box::new([]),
                    rows: Box::new([]),
                }
            }
            (false, true) => {
                let (offsets, rows) =
                    Self::csr(domain, mask, key_space as usize, arity, facts, workers);
                Index {
                    relation,
                    mask,
                    kind: KIND_CSR,
                    key_space,
                    slots: key_space as u32,
                    slot_mask: 0,
                    recurring: false,
                    keys: Box::new([]),
                    offsets: offsets.into_boxed_slice(),
                    rows: rows.into_boxed_slice(),
                }
            }
            (false, false) => {
                let (keys, offsets, rows) = Self::sorted(domain, mask, arity, facts);
                Index {
                    relation,
                    mask,
                    kind: KIND_SORTED,
                    key_space,
                    slots: keys.len() as u32,
                    slot_mask: 0,
                    recurring: false,
                    keys: keys.into_boxed_slice(),
                    offsets: offsets.into_boxed_slice(),
                    rows: rows.into_boxed_slice(),
                }
            }
        }
    }

    /// Place tuples from a prepared row-ID permutation. The caller reserves
    /// both columns before entry; each output row has exactly one source row.
    #[inline(never)]
    fn place_fact_tuples(arity: usize, facts: &[u32], positions: &[u32], tuples: &mut [u32]) {
        for (destination, &row) in tuples.chunks_exact_mut(arity).zip(positions) {
            let start = row as usize * arity;
            for column in 0..MAX_ARITY {
                if column < arity {
                    destination[column] = facts[start + column];
                }
            }
        }
    }

    /// Contiguous key-to-rows index of an input relation's facts, direct.
    ///
    /// The offsets array is one entry per key plus a terminator and the
    /// counting sort needs a cursor per key, so the obvious shape holds two
    /// arrays of that size at once — 128 MiB for a key space of 2^24, and half
    /// of it alive only for the placement pass. The cursor here is the offsets
    /// array itself, **staggered by one entry** so that the placement pass
    /// leaves the array already in the shape the probe reads.
    ///
    /// The array is `keys + 2` entries, the counting pass increments
    /// `offsets[key + 2]`, and the inclusive scan from index one therefore
    /// leaves `offsets[j]` holding the number of rows whose key is at most
    /// `j - 2` — that is, `offsets[k + 1]` is the start of bucket `k`, and
    /// `offsets[0]` and `offsets[1]` are zero. The placement pass writes each
    /// row at `offsets[key + 1]` and advances it, so when it finishes
    /// `offsets[k + 1]` is the **end** of bucket `k`, which is the start of
    /// bucket `k + 1`; `offsets[0]` is never written, and it is the start of
    /// bucket zero. So `offsets[key] .. offsets[key + 1]` is bucket `key` with
    /// no further pass at all, for every key including the empty ones, whose
    /// cursor is never advanced and whose start therefore equals their end.
    ///
    /// The stagger costs one extra `u32` and replaces the `keys`-entry
    /// `memmove` an unstaggered cursor needs to shift its result back into
    /// place: at a key space of 2^24 that pass is 64 MiB read and 64 MiB
    /// written. The probe expression is unchanged, so this is a build-only
    /// property of the same representation.
    ///
    /// With the `parallel` feature and more than one worker, a relation of at
    /// least `parallel::MIN_ROWS` rows is sorted by `parallel::counting_sort`,
    /// which produces the same arrays.
    fn csr(
        domain: u32,
        mask: u8,
        keys: usize,
        arity: usize,
        facts: &[u32],
        workers: usize,
    ) -> (Vec<u32>, Vec<u32>) {
        let count = facts.len() / arity;
        #[cfg(feature = "parallel")]
        if workers > 1 && count >= parallel::MIN_ROWS {
            let mut rows = vec![0u32; count];
            let offsets = parallel::counting_sort::<false>(
                domain, mask, keys, arity, facts, &mut rows, workers,
            );
            return (offsets, rows);
        }
        let _ = workers;
        let mut offsets = Self::csr_counts(domain, mask, keys, arity, facts);
        let mut rows = vec![0u32; count];
        for row in 0..count {
            let key = key_of(domain, mask, &facts[row * arity..row * arity + arity]) as usize;
            rows[offsets[key + 1] as usize] = row as u32;
            offsets[key + 1] += 1;
        }
        (offsets, rows)
    }

    /// The staggered counts and their inclusive scan, which [`Demand::csr`]
    /// and [`Demand::csr_tuples`] both place from.
    fn csr_counts(domain: u32, mask: u8, keys: usize, arity: usize, facts: &[u32]) -> Vec<u32> {
        let mut offsets = vec![0u32; keys + 2];
        for tuple in facts.chunks_exact(arity) {
            offsets[key_of(domain, mask, tuple) as usize + 2] += 1;
        }
        for k in 1..offsets.len() {
            offsets[k] += offsets[k - 1];
        }
        offsets
    }

    /// The same counting sort placing the **tuples** rather than their row
    /// numbers, into `tuples`: the relation in index order, for `KIND_RUN`.
    /// The offsets returned are those [`Demand::csr`] returns, and position
    /// `p` of `tuples` holds the tuple of the row `csr` places at `p`.
    ///
    /// Not inlined, so that the placement loop's registers are allocated for
    /// it alone rather than around the plan builder that calls it.
    #[inline(never)]
    fn csr_tuples(
        domain: u32,
        mask: u8,
        keys: usize,
        arity: usize,
        facts: &[u32],
        tuples: &mut [u32],
        workers: usize,
    ) -> Vec<u32> {
        #[cfg(feature = "parallel")]
        if workers > 1 && facts.len() / arity >= parallel::MIN_ROWS {
            return parallel::counting_sort::<true>(
                domain, mask, keys, arity, facts, tuples, workers,
            );
        }
        let _ = workers;
        let mut offsets = Self::csr_counts(domain, mask, keys, arity, facts);
        for tuple in facts.chunks_exact(arity) {
            let cursor = &mut offsets[key_of(domain, mask, tuple) as usize + 1];
            let start = *cursor as usize * arity;
            *cursor += 1;
            // An element loop over a bounded array rather than a slice copy,
            // which over a runtime arity lowers to a libc `memcpy` per tuple.
            let destination = &mut tuples[start..start + arity];
            for column in 0..MAX_ARITY {
                if column < arity {
                    destination[column] = tuple[column];
                }
            }
        }
        offsets
    }

    /// The same index for a key space too large to address directly: the
    /// distinct keys in ascending order, with the same contiguous buckets, so
    /// the join step's inner loop is the one the CSR feeds and only the bucket
    /// lookup differs — a binary search rather than one load.
    fn sorted(
        domain: u32,
        mask: u8,
        arity: usize,
        facts: &[u32],
    ) -> (Vec<u64>, Vec<u32>, Vec<u32>) {
        let count = facts.len() / arity;
        let mut pairs: Vec<(u64, u32)> = (0..count as u32)
            .map(|row| {
                let start = row as usize * arity;
                (key_of(domain, mask, &facts[start..start + arity]), row)
            })
            .collect();
        pairs.sort_unstable();
        // `offsets[p] .. offsets[p + 1]` is the bucket of `keys[p]`, the same
        // shape the CSR feeds the join step, with one terminator at the end.
        let mut keys: Vec<u64> = Vec::new();
        let mut offsets: Vec<u32> = Vec::new();
        let mut rows: Vec<u32> = Vec::with_capacity(count);
        for (key, row) in pairs {
            if keys.last() != Some(&key) {
                keys.push(key);
                offsets.push(rows.len() as u32);
            }
            rows.push(row);
        }
        offsets.push(rows.len() as u32);
        (keys, offsets, rows)
    }

    /// The form this plan was admitted from: the wire program, or a prepared
    /// source, whose transferable form is [`Demand::prepared_encoding`].
    pub fn source(&self) -> &SourceForm {
        &self.record.form
    }

    /// The canonical encoding of a prepared plan's source, which
    /// `ergodis_verify::derivation::check` and
    /// `ergodis_verify::ranked::check` admit as `CheckSource::Prepared`, and whose
    /// [`datalog::prepared_identity`] is [`Demand::source_id`]. It is produced
    /// on each call from the admitted source and never retained.
    ///
    /// A wire plan has no prepared encoding — its transferable form is the
    /// program — and is refused with `Error::Schema`; a source whose encoding
    /// exceeds `datalog::MAX_PREPARED_BYTES` is refused with a structured
    /// `Error::DatalogBudget`.
    pub fn prepared_encoding(&self) -> Result<Vec<u8>, Error> {
        match self.record.form {
            SourceForm::Wire(_) => Err(Error::Schema),
            SourceForm::Prepared => self
                .record
                .prepared
                .as_ref()
                .expect("prepared admission")
                .encode(&self.prepared_rows()),
        }
    }

    /// Add fact records to the original checked source on first request.
    /// Prepared rows are immutable and restored in canonical order, so a
    /// binding mismatch would violate an internal plan invariant.
    fn admitted(&self) -> &Admitted {
        self.record.admitted.get_or_init(|| {
            self.record
                .prepared
                .as_ref()
                .expect("prepared admission")
                .admitted(&self.prepared_rows())
                .expect("plan retains its checked source")
        })
    }

    fn prepared_rows(&self) -> Vec<&[u32]> {
        (0..self.relations.len() as u32)
            .map(|relation| self.fact_rows(relation))
            .collect()
    }

    pub fn source_id(&self) -> [u8; 32] {
        self.record.source_id
    }

    /// The addressing policy this plan was prepared under.
    pub const fn policy(&self) -> Policy {
        self.policy
    }

    /// The row capacity this plan reserves for each derived relation.
    pub const fn row_bound(&self) -> u32 {
        self.row_bound
    }

    /// The declared relations in declaration order, which is the order of
    /// relation indices.
    pub fn relations(&self) -> &[AdmittedRelation] {
        &self.record.relations
    }

    /// The index of a declared relation.
    pub fn relation(&self, name: &str) -> Option<u32> {
        self.record
            .relations
            .iter()
            .position(|r| r.name == name)
            .map(|i| i as u32)
    }

    /// What the policy decided for every join index, in index order. Cold: for
    /// a report or a CLI.
    #[cfg(feature = "instrument")]
    pub fn index_plans(&self) -> Vec<IndexPlan> {
        self.indexes
            .iter()
            .map(|index| IndexPlan {
                relation: index.relation,
                mask: index.mask,
                key_space: index.key_space,
                direct: matches!(index.kind, KIND_CSR | KIND_RUN | KIND_CHAIN),
                grows: !index.is_static(),
                slots: index.slots,
            })
            .collect()
    }

    /// What the policy decided for every relation's membership test, in
    /// relation order. Relations no rule derives carry no membership structure
    /// and are reported with `bitmap: false, slots: 0`.
    #[cfg(feature = "instrument")]
    pub fn membership_plans(&self) -> Vec<MembershipPlan> {
        self.relations
            .iter()
            .enumerate()
            .map(|(r, plan)| MembershipPlan {
                relation: r as u32,
                universe: plan.universe,
                capacity: plan.capacity,
                bitmap: plan.bitmap,
                slots: if plan.grows { plan.slots } else { 0 },
            })
            .collect()
    }

    /// Bytes of workspace storage this plan requests, which is what
    /// [`MAX_WORKSPACE_BYTES`] bounds. This measures the address reservation,
    /// not resident memory. Unix mappings are committed on first touch; the
    /// portable backing may commit its reservation up front, depending on the
    /// target.
    pub fn workspace_bytes(&self) -> u64 {
        let word = 4u64;
        let mut bytes = 0u64;
        for plan in self.relations.iter() {
            if !plan.grows {
                continue;
            }
            let capacity = u64::from(plan.capacity);
            // rows and the premise column, whose stride is the relation's
            // premise width: `arity + 2` words per row for a relation derived
            // only by rules of at most two atoms; and the segment log's share,
            // one segment per row that can be derived.
            bytes = bytes.saturating_add(
                word * capacity * (u64::from(plan.arity) + u64::from(plan.premise_width)),
            );
            bytes = bytes.saturating_add(
                std::mem::size_of::<Segment>() as u64 * u64::from(Self::derivable(plan)),
            );
            if plan.bitmap {
                bytes = bytes.saturating_add(8 * plan.universe.div_ceil(64));
            } else {
                bytes = bytes.saturating_add(word * (u64::from(plan.slots) + capacity));
            }
        }
        for index in self.indexes.iter() {
            if index.is_static() {
                continue;
            }
            let capacity = u64::from(self.relations[index.relation as usize].capacity);
            bytes = bytes.saturating_add(word * (u64::from(index.slots) + capacity));
        }
        #[cfg(feature = "parallel")]
        if self.threads > 1 {
            bytes = bytes.saturating_add(rounds::Exchange::bytes(self.threads as usize));
        }
        bytes
    }

    /// Rows a growing relation can derive beyond its initial ones.
    fn derivable(plan: &RelationPlan) -> u32 {
        plan.capacity.saturating_sub(plan.count)
    }

    /// Segments the log is sized for: one per row any relation can derive.
    /// [`Demand::workspace_bytes`] counts eight bytes for each, so a plan
    /// within [`MAX_WORKSPACE_BYTES`] has at most 2^31 of them.
    fn segment_capacity(&self) -> u64 {
        self.relations
            .iter()
            .filter(|plan| plan.grows)
            .map(|plan| u64::from(Self::derivable(plan)))
            .sum()
    }

    /// Reserve storage for every derived relation up to the plan's row bound.
    ///
    /// `Error::DatalogBudget` when the **reservation** exceeds
    /// [`MAX_WORKSPACE_BYTES`]; [`Demand::workspace_bytes`] is the figure
    /// checked, and it is address space rather than resident memory. On Unix,
    /// each table uses an anonymous mapping and pages are committed on first
    /// write. Other targets use the portable backing, which may commit the
    /// reservation up front. The resulting resident set is platform-dependent
    /// and this type does not estimate it.
    pub fn workspace(&self) -> Result<DemandWorkspace, Error> {
        if self.workspace_bytes() > MAX_WORKSPACE_BYTES {
            return Err(Error::DatalogBudget(BudgetRefusal {
                bound: BudgetBound::WorkspaceBytes,
                object: BudgetObject::Workspace,
                limit: Some(MAX_WORKSPACE_BYTES),
                observed: self.workspace_bytes(),
                unit: BudgetUnit::Bytes,
                round: None,
                knob: Some(BudgetKnob::MaxRows),
            }));
        }
        let relations = self
            .relations
            .iter()
            .enumerate()
            .map(|(relation_index, plan)| {
                if plan.grows {
                    let n = plan.capacity as usize;
                    Ok(RelationState {
                        rows: reserve_workspace_column(
                            n * usize::from(plan.arity),
                            BudgetObject::Relation {
                                index: relation_index as u32,
                            },
                        )?,
                        bits: if plan.bitmap {
                            reserve_workspace_column(
                                plan.universe.div_ceil(64) as usize,
                                BudgetObject::Relation {
                                    index: relation_index as u32,
                                },
                            )?
                        } else {
                            Pages::empty()
                        },
                        member_head: if plan.bitmap {
                            Pages::empty()
                        } else {
                            reserve_workspace_column(
                                plan.slots as usize,
                                BudgetObject::Relation {
                                    index: relation_index as u32,
                                },
                            )?
                        },
                        member_next: if plan.bitmap {
                            Pages::empty()
                        } else {
                            reserve_workspace_column(
                                n,
                                BudgetObject::Relation {
                                    index: relation_index as u32,
                                },
                            )?
                        },
                        premises: reserve_workspace_column(
                            n * usize::from(plan.premise_width),
                            BudgetObject::Relation {
                                index: relation_index as u32,
                            },
                        )?,
                        capacity: plan.capacity,
                        ..RelationState::default()
                    })
                } else {
                    Ok(RelationState {
                        capacity: plan.capacity,
                        ..RelationState::default()
                    })
                }
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let indexes = self
            .indexes
            .iter()
            .map(|index| {
                if index.is_static() {
                    Ok(DynamicIndex::default())
                } else {
                    Ok(DynamicIndex {
                        head: reserve_workspace_column(
                            index.slots as usize,
                            BudgetObject::Relation {
                                index: index.relation,
                            },
                        )?,
                        next: reserve_workspace_column(
                            self.relations[index.relation as usize].capacity as usize,
                            BudgetObject::Relation {
                                index: index.relation,
                            },
                        )?,
                    })
                }
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let index_lookups = vec![0u64; self.indexes.len()].into_boxed_slice();
        let cold = Box::new(ColdState {
            index_layouts: self.indexes.iter().map(Index::layout).collect(),
            #[cfg(feature = "parallel")]
            exchange_steps: (self.threads > 1).then_some(self.steps.len()),
            index_lookups,
            segments: reserve_workspace_column(
                self.segment_capacity() as usize,
                BudgetObject::Workspace,
            )?,
            segment_count: 0,
            segment_round: 0,
        });
        Ok(DemandWorkspace {
            relations,
            indexes,
            cold,
            _pad: 0,
            source_id: None,
            derived: 0,
            round: 0,
            row_bound: self.row_bound,
            domain: self.domain,
            #[cfg(feature = "parallel")]
            exchange: if self.threads > 1 {
                Some(Box::new(rounds::Exchange::new(
                    self.threads as usize,
                    self.steps.len(),
                )?))
            } else {
                None
            },
        })
    }

    /// Bucket lookups the last evaluation made into each join index, in the
    /// order [`Demand::index_plans`] reports.
    ///
    /// Cold, and for a report or a policy check rather than for the loop:
    /// [`Evaluation::lookups`] is the total, and this splits it by index, which
    /// is the quantity the addressing policy's cost model is written in. The
    /// slice is empty until the first evaluation into this workspace.
    #[cfg(feature = "instrument")]
    pub fn index_lookups<'a>(&self, workspace: &'a DemandWorkspace) -> &'a [u64] {
        &workspace.cold.index_lookups
    }

    /// Whether `workspace` was reserved for a plan this one may evaluate into.
    ///
    /// The domain is part of the shape and not a formality: the reset between
    /// evaluations walks the previous evaluation's rows and recomputes each
    /// one's key with **this** plan's domain, so a workspace handed between two
    /// plans of identical table shape over different domains would be cleared
    /// at the wrong slots. The symptom is a stale bucket head whose chain is
    /// self-referential, which does not terminate rather than producing a wrong
    /// answer, so the refusal has to happen here.
    /// Index reset also depends on each index's relation, key columns,
    /// addressing kind and recurrence policy, independently of buffer lengths.
    /// Keep validation before mutation, outside evaluation across build features.
    #[inline(never)]
    fn shape(&self, workspace: &DemandWorkspace) -> bool {
        #[cfg(feature = "parallel")]
        if workspace
            .cold
            .exchange_steps
            .is_some_and(|steps| steps != self.steps.len())
        {
            return false;
        }
        workspace.row_bound == self.row_bound
            && workspace.cold.segments.len() as u64 == self.segment_capacity()
            && workspace.domain == self.domain
            && workspace.relations.len() == self.relations.len()
            && workspace.indexes.len() == self.indexes.len()
            && workspace.cold.index_layouts.len() == self.indexes.len()
            && self.relations.iter().enumerate().all(|(r, plan)| {
                let state = &workspace.relations[r];
                let capacity = plan.capacity as usize;
                state.capacity as usize == capacity
                    && capacity >= plan.count as usize
                    && (!plan.grows
                        || (state.rows.len() == capacity * usize::from(plan.arity)
                            && state.premises.len() == capacity * usize::from(plan.premise_width)
                            && if plan.bitmap {
                                state.bits.len() == plan.universe.div_ceil(64) as usize
                                    && state.member_head.is_empty()
                            } else {
                                state.bits.is_empty()
                                    && state.member_head.len() == plan.slots as usize
                                    && state.member_next.len() == capacity
                            }))
            })
            && self.indexes.iter().enumerate().all(|(i, index)| {
                let state = &workspace.indexes[i];
                if workspace.cold.index_layouts[i] != index.layout() {
                    return false;
                }
                if index.is_static() {
                    state.head.is_empty() && state.next.is_empty()
                } else {
                    state.head.len() == index.slots as usize
                        && state.next.len()
                            == self.relations[index.relation as usize].capacity as usize
                }
            })
    }

    #[inline(always)]
    fn read<S: Sink>(&self, sink: &S, relation: u32, row: u32) -> [u32; MAX_ARITY] {
        let plan = &self.relations[relation as usize];
        let arity = usize::from(plan.arity);
        let start = row as usize * arity;
        let source: &[u32] = if plan.grows {
            sink.rows(relation)
        } else {
            &plan.rows
        };
        let source = &source[start..start + arity];
        // An element loop over a bounded array, not `copy_from_slice`: a slice
        // copy over a runtime length lowers to a libc `memmove`, and this is
        // the innermost read of the derivation loop. `MAX_ARITY` is a constant,
        // so the loop unrolls and the guard is what keeps every index in range.
        let mut tuple = [0u32; MAX_ARITY];
        for (column, slot) in tuple.iter_mut().enumerate() {
            if column < arity {
                *slot = source[column];
            }
        }
        tuple
    }

    /// Insert the head tuple if it is new; a structured budget refusal when
    /// the relation is full.
    ///
    /// `BITMAP` is the head relation's membership kind and `BODY` its rule's
    /// body length, both resolved at preparation and monomorphized here, so
    /// neither shape carries the other's branch and the witness write is `BODY`
    /// unconditional stores rather than a guarded loop. `premises[i]` is the row
    /// that matched body atom `i`; slots at or above `BODY` are not read.
    /// `HEAD2` is selected once at the hashed-bitmap dispatch for binary heads;
    /// every other path uses the dynamic arity.
    #[inline(always)]
    fn emit<const BODY: usize, const BITMAP: bool, const HEAD2: bool>(
        &self,
        workspace: &mut DemandWorkspace,
        step: &Step,
        vars: &[u32; MAX_VARIABLES],
        premises: [u32; MAX_BODY],
    ) -> Result<(), CapacityFull> {
        let arity = if HEAD2 {
            2
        } else {
            usize::from(step.head_arity)
        };
        let mut tuple = [0u32; MAX_ARITY];
        let mut key = 0u64;
        for (column, op) in step.head_ops.iter().enumerate().take(arity) {
            let value = if op.kind == OP_CONST {
                op.value
            } else {
                vars[op.value as usize]
            };
            tuple[column] = value;
            key = key * u64::from(self.domain) + u64::from(value);
        }
        let DemandWorkspace {
            relations, derived, ..
        } = workspace;
        let state = &mut relations[step.head as usize];
        let slot = if BITMAP {
            0
        } else {
            scatter(key, self.relations[step.head as usize].slot_mask)
        };
        if BITMAP {
            let word = (key >> 6) as usize;
            let bit = 1u64 << (key & 63);
            if state.bits[word] & bit != 0 {
                return Ok(());
            }
            if state.len == state.capacity {
                return Err(CapacityFull(step.head));
            }
            state.bits[word] |= bit;
        } else {
            // The chain holds `row + 1` and ends at zero, so an uncommitted
            // page reads as an empty bucket and preparation writes no sentinel
            // over the table. The unbias is one instruction at each row the
            // chain yields; the `next` load folds it into its displacement.
            let mut probe = state.member_head[slot];
            while probe != 0 {
                let entry = probe as usize - 1;
                let start = entry * arity;
                let mut same = true;
                // An element loop over a bounded array rather than a slice
                // comparison, which would lower to a libc `memcmp` inside the
                // derivation loop.
                for (column, &value) in tuple.iter().enumerate().take(arity) {
                    same &= state.rows[start + column] == value;
                }
                if same {
                    return Ok(());
                }
                probe = state.member_next[entry];
            }
            if state.len == state.capacity {
                return Err(CapacityFull(step.head));
            }
        }
        let row = state.len as usize;
        let destination = &mut state.rows[row * arity..row * arity + arity];
        for (column, &value) in tuple.iter().enumerate().take(MAX_ARITY) {
            if column < arity {
                destination[column] = value;
            }
        }
        if !BITMAP {
            state.member_next[row] = state.member_head[slot];
            state.member_head[slot] = row as u32 + 1;
        }
        // `BODY` unconditional stores into one interleaved column. The width is
        // the head relation's, which is at least this rule's `BODY`, so every
        // index is in range. The rule, round and sequence number are the
        // step's, recorded once in a segment after it.
        let base = row * usize::from(self.relations[step.head as usize].premise_width);
        for (slot, &reference) in premises.iter().enumerate().take(BODY) {
            state.premises[base + slot] = reference;
        }
        *derived += 1;
        state.len += 1;
        Ok(())
    }

    /// Whether a table of `bytes` bytes is returned to empty by one linear pass
    /// over it rather than by walking the `used` rows that wrote it. See
    /// [`RESET_FILL_BYTES_PER_ROW`], which is the whole of the rule.
    #[inline]
    fn clear_by_fill(bytes: u64, used: u32) -> bool {
        bytes <= RESET_FILL_BYTES_PER_ROW.saturating_mul(u64::from(used))
    }

    /// Return one relation's membership structure to empty.
    ///
    /// Zero is the empty sentinel in both shapes — an unset bit, and a bucket
    /// head holding no `row + 1` — so "empty" is what a page the operating
    /// system has never committed already reads as. The walk therefore touches
    /// exactly the words the previous evaluation's rows touched, and a fresh
    /// workspace, whose row count is zero, is not touched at all.
    ///
    /// Clearing a whole bitmap word rather than one bit is exact: every bit set
    /// in it was set by a row this walk also visits, and the walk's last write
    /// to that word is a zero either way.
    /// Keep reset traversal separate from the derivation body.
    #[inline(never)]
    fn clear_membership(domain: u32, plan: &RelationPlan, state: &mut RelationState) {
        let used = state.len;
        let arity = usize::from(plan.arity);
        let RelationState {
            rows,
            bits,
            member_head,
            ..
        } = state;
        if plan.bitmap {
            if Self::clear_by_fill(8 * plan.universe.div_ceil(64), used) {
                bits.fill(0);
            } else {
                for row in 0..used as usize {
                    let key = key_of(domain, u8::MAX, &rows[row * arity..row * arity + arity]);
                    bits[(key >> 6) as usize] = 0;
                }
            }
        } else if Self::clear_by_fill(4 * u64::from(plan.slots), used) {
            member_head.fill(0);
        } else {
            for row in 0..used as usize {
                let key = key_of(domain, u8::MAX, &rows[row * arity..row * arity + arity]);
                member_head[scatter(key, plan.slot_mask)] = 0;
            }
        }
    }

    /// Return every dynamic join index's bucket heads to empty, by the same
    /// rule. This runs before any relation's row count is reset, because the
    /// walk reads the rows that wrote those heads and they are the previous
    /// evaluation's.
    /// Keep reset traversal separate from the derivation body.
    #[inline(never)]
    fn clear_indexes(&self, workspace: &mut DemandWorkspace) {
        let DemandWorkspace {
            relations, indexes, ..
        } = workspace;
        for (i, index) in self.indexes.iter().enumerate() {
            if index.is_static() {
                continue;
            }
            let relation = index.relation as usize;
            // Even a non-recurring index must clear the previous plan's rows.
            // Extra retained rows can only clear additional bucket heads.
            let used = relations[relation].len;
            if Self::clear_by_fill(4 * u64::from(index.slots), used) {
                indexes[i].head.fill(0);
                continue;
            }
            let arity = usize::from(self.relations[relation].arity);
            let rows = &relations[relation].rows;
            let head = &mut indexes[i].head;
            let hashed = index.kind == KIND_HASHED;
            for row in 0..used as usize {
                let key = key_of(
                    self.domain,
                    index.mask,
                    &rows[row * arity..row * arity + arity],
                );
                let slot = if hashed {
                    scatter(key, index.slot_mask)
                } else {
                    key as usize
                };
                head[slot] = 0;
            }
        }
    }

    /// Reset and evaluate into preallocated worker-owned storage, on the
    /// plan's threads when the workspace was reserved for more than one.
    ///
    /// The production entry point: the per-link probe counter is compiled out
    /// of every kernel this reaches, so [`Evaluation::lookups`] is zero and
    /// `Demand::index_lookups` stays as the previous evaluation left it.
    /// `Demand::evaluate_counted_into` is the instrumented twin.
    pub fn evaluate_into(&self, workspace: &mut DemandWorkspace) -> Result<Evaluation, Error> {
        if !self.shape(workspace) {
            return Err(public_refusal(workspace, EvalFailure::WorkspaceShape));
        }
        #[cfg(feature = "parallel")]
        if let Some(exchange) = workspace.exchange.take() {
            return self.evaluate_threads(workspace, exchange);
        }
        match self.evaluate_counting::<false>(workspace) {
            Ok(evaluation) => Ok(evaluation),
            Err(failure) => Err(public_refusal(workspace, failure)),
        }
    }

    /// The same evaluation with the per-link probe counter compiled in.
    ///
    /// The counter is one increment per bucket lookup at one body-atom link.
    /// It is monomorphized on a const rather than paid for by every caller,
    /// because it sits inside the derivation loop, on the path that folds the
    /// packed key: the production instantiation carries neither the increment
    /// nor the register that would hold it, and the counter therefore costs a
    /// caller that does not ask for it nothing at all.
    ///
    /// Every observable this returns agrees with [`Demand::evaluate_into`]; the
    /// only difference is that [`Evaluation::lookups`] and
    /// [`Demand::index_lookups`] are filled.
    #[cfg(feature = "instrument")]
    pub fn evaluate_counted_into(
        &self,
        workspace: &mut DemandWorkspace,
    ) -> Result<Evaluation, Error> {
        if !self.shape(workspace) {
            return Err(public_refusal(workspace, EvalFailure::WorkspaceShape));
        }
        match self.evaluate_counting::<true>(workspace) {
            Ok(evaluation) => Ok(evaluation),
            Err(failure) => Err(public_refusal(workspace, failure)),
        }
    }

    /// Reset an admitted workspace and load every relation's initial
    /// rows and every growing index; returns the total row capacity, which
    /// bounds the rounds. Shared by the one-thread and the parallel evaluation.
    #[inline(never)]
    fn begin(&self, workspace: &mut DemandWorkspace) -> Result<u64, EvalFailure> {
        workspace.source_id = None;
        workspace.derived = 0;
        workspace.cold.segment_count = 0;
        workspace.cold.segment_round = 0;
        // Every bucket head is cleared **before** any relation's row count is
        // reset, because what clears it is a walk over the rows that wrote it,
        // and those are the rows of the last evaluation. A fresh workspace has
        // none, so the first evaluation's reset touches nothing at all.
        self.clear_indexes(workspace);
        let mut total_capacity = 0u64;
        for (r, plan) in self.relations.iter().enumerate() {
            let state = &mut workspace.relations[r];
            let initial = plan.count as usize;
            if plan.grows {
                let arity = usize::from(plan.arity);
                let rows = &plan.rows;
                Self::clear_membership(self.domain, plan, state);
                state.rows[..rows.len()].copy_from_slice(rows);
                if plan.bitmap {
                    for row in 0..initial {
                        let key = key_of(
                            self.domain,
                            u8::MAX,
                            &rows[row * arity..row * arity + arity],
                        );
                        state.bits[(key >> 6) as usize] |= 1u64 << (key & 63);
                    }
                } else {
                    for row in 0..initial {
                        let key = key_of(
                            self.domain,
                            u8::MAX,
                            &rows[row * arity..row * arity + arity],
                        );
                        let slot = scatter(key, plan.slot_mask);
                        state.member_next[row] = state.member_head[slot];
                        state.member_head[slot] = row as u32 + 1;
                    }
                }
            }
            state.len = initial as u32;
            state.delta_lo = 0;
            state.delta_hi = initial as u32;
            total_capacity += u64::from(state.capacity);
        }
        for (i, index) in self.indexes.iter().enumerate() {
            if !index.is_static() {
                self.index_rows(workspace, i, index);
            }
        }
        Ok(total_capacity)
    }

    fn evaluate_counting<const COUNT: bool>(
        &self,
        workspace: &mut DemandWorkspace,
    ) -> Result<Evaluation, EvalFailure> {
        let total_capacity = self.begin(workspace)?;
        let mut rounds = 0u32;
        let mut probes = 0u64;
        let mut lookups = 0u64;
        let mut candidates = 0u64;
        if COUNT {
            for count in workspace.cold.index_lookups.iter_mut() {
                *count = 0;
            }
        }
        loop {
            rounds += 1;
            workspace.round = rounds;
            if u64::from(rounds) > total_capacity + 1 {
                // Unreachable: every round but the last derives a new row.
                return Err(EvalFailure::RoundLimit);
            }
            for (step_index, step) in self.steps.iter().enumerate() {
                let (lo, hi) = {
                    let state = &workspace.relations[step.delta as usize];
                    (state.delta_lo, state.delta_hi)
                };
                if lo == hi {
                    continue;
                }
                let seq = workspace.derived;
                // A step with two or three links reads its per-link limits from
                // the link pool; a step with at most one reads the mode the
                // `Step` carries inline. Either way every limit is resolved
                // here, once, and a limit of zero means some atom before the
                // delta has no rows older than this round's delta, so the step
                // can derive nothing.
                let (scanned, produced) = if step.link_count > 1 {
                    let Some((order, limits, resume)) =
                        self.resolve_nary_order(workspace, step_index, step)
                    else {
                        continue;
                    };
                    let plan = self.step_plans[step_index];
                    // The body length and the head's membership kind are the
                    // two run constants this kernel is monomorphized on; each
                    // link's addressing kind is a field it resolved once at
                    // preparation. The kernel itself is **out of line**, so
                    // that its four instantiations do not enlarge this
                    // function and displace the register allocation of the
                    // two-atom loop below, which a program of two-atom rules
                    // is the only one to enter.
                    let (scanned, looked_up, produced) =
                        match (step.link_count, step.head_bitmap != 0) {
                            (2, true) => self.run_nary_stop::<_, 3, true, COUNT>(
                                workspace, step, plan, lo, hi, &order, &limits, resume,
                            ),
                            (2, false) => self.run_nary_stop::<_, 3, false, COUNT>(
                                workspace, step, plan, lo, hi, &order, &limits, resume,
                            ),
                            (_, true) => self.run_nary_stop::<_, 4, true, COUNT>(
                                workspace, step, plan, lo, hi, &order, &limits, resume,
                            ),
                            (_, false) => self.run_nary_stop::<_, 4, false, COUNT>(
                                workspace, step, plan, lo, hi, &order, &limits, resume,
                            ),
                        }?;
                    // Reconciled once per step per round, never per lookup: the
                    // kernel counts per level in a stack array and `order` maps
                    // level back to the step's link slot.
                    if COUNT {
                        let links = self.links_of(step);
                        for slot in 0..usize::from(step.link_count) {
                            let link = &links[usize::from(order[slot])];
                            workspace.cold.index_lookups[link.index as usize] += looked_up[slot];
                            lookups += looked_up[slot];
                        }
                    }
                    (scanned, produced)
                } else {
                    let limit = match step.mode {
                        MODE_ALL => NONE,
                        MODE_FULL => workspace.relations[step.other as usize].delta_lo,
                        _ => 0,
                    };
                    if step.mode == MODE_FULL && limit == 0 {
                        continue;
                    }
                    // The other atom's index holds the rows below its
                    // relation's `delta_hi`. With none, every bucket is empty
                    // and the delta scan could produce no candidate.
                    if step.mode == MODE_ALL
                        && workspace.relations[step.other as usize].delta_hi == 0
                    {
                        continue;
                    }
                    // A step whose one other atom binds no head variable takes
                    // the first-witness kernel, which is out of line so that
                    // its instantiations leave the loops inlined below as they
                    // are.
                    if Self::stop_of(step) != STOP_NONE {
                        let (scanned, looked_up, produced) =
                            self.run_first::<_, COUNT>(workspace, step, lo, hi, limit)?;
                        if COUNT {
                            workspace.cold.index_lookups[step.index as usize] += looked_up;
                            lookups += looked_up;
                        }
                        probes += scanned;
                        candidates += produced;
                        workspace.close_segment(step.rule, rounds, seq);
                        continue;
                    }
                    // The step's index kind and its head's membership kind are
                    // run constants resolved at preparation. Dispatch on them
                    // once here, never inside the delta loop.
                    // Only hashed lookup with bitmap membership specializes a
                    // binary head; other combinations pass HEAD2=false and use
                    // the admitted step arity dynamically.
                    let (scanned, looked_up, produced) = match (step.kind, step.head_bitmap != 0) {
                        (KIND_UNARY, true) => self.run::<_, KIND_UNARY, true, COUNT, false, false>(
                            workspace, step, lo, hi, 0,
                        ),
                        (KIND_UNARY, false) => self
                            .run::<_, KIND_UNARY, false, COUNT, false, false>(
                                workspace, step, lo, hi, 0,
                            ),
                        (KIND_RUN, true) => self.run::<_, KIND_RUN, true, COUNT, false, false>(
                            workspace, step, lo, hi, limit,
                        ),
                        (KIND_RUN, false) => self.run::<_, KIND_RUN, false, COUNT, false, false>(
                            workspace, step, lo, hi, limit,
                        ),
                        (KIND_RANKED, true) => self
                            .run::<_, KIND_RANKED, true, COUNT, false, false>(
                                workspace, step, lo, hi, limit,
                            ),
                        (KIND_RANKED, false) => self
                            .run::<_, KIND_RANKED, false, COUNT, false, false>(
                                workspace, step, lo, hi, limit,
                            ),
                        (KIND_CSR, true) => self.run::<_, KIND_CSR, true, COUNT, false, false>(
                            workspace, step, lo, hi, limit,
                        ),
                        (KIND_CSR, false) => self.run::<_, KIND_CSR, false, COUNT, false, false>(
                            workspace, step, lo, hi, limit,
                        ),
                        (KIND_SORTED, true) => self
                            .run::<_, KIND_SORTED, true, COUNT, false, false>(
                                workspace, step, lo, hi, limit,
                            ),
                        (KIND_SORTED, false) => self
                            .run::<_, KIND_SORTED, false, COUNT, false, false>(
                                workspace, step, lo, hi, limit,
                            ),
                        (KIND_CHAIN, true) => self.run::<_, KIND_CHAIN, true, COUNT, false, false>(
                            workspace, step, lo, hi, limit,
                        ),
                        (KIND_CHAIN, false) => self
                            .run::<_, KIND_CHAIN, false, COUNT, false, false>(
                                workspace, step, lo, hi, limit,
                            ),
                        (KIND_HASHED, true) if step.head_arity == 2 => {
                            self.run_hashed_bitmap_head2::<_, COUNT>(workspace, step, lo, hi, limit)
                        }
                        (_, true) => self.run::<_, KIND_HASHED, true, COUNT, false, false>(
                            workspace, step, lo, hi, limit,
                        ),
                        (_, false) => self.run::<_, KIND_HASHED, false, COUNT, false, false>(
                            workspace, step, lo, hi, limit,
                        ),
                    }?;
                    // A unary step has no index and makes no lookup; every
                    // other two-atom step's lookups all belong to its one
                    // inline atom's index.
                    if COUNT && step.index != NONE {
                        workspace.cold.index_lookups[step.index as usize] += looked_up;
                        lookups += looked_up;
                    }
                    (scanned, produced)
                };
                probes += scanned;
                candidates += produced;
                workspace.close_segment(step.rule, rounds, seq);
            }
            let mut any = false;
            for state in &mut workspace.relations {
                state.delta_lo = state.delta_hi;
                state.delta_hi = state.len;
                any |= state.delta_lo < state.delta_hi;
            }
            if !any {
                break;
            }
            for (i, index) in self.indexes.iter().enumerate() {
                if index.recurring {
                    self.index_rows(workspace, i, index);
                }
            }
        }
        workspace.source_id = Some(self.record.source_id);
        Ok(Evaluation {
            rounds,
            derived: workspace.derived,
            probes,
            lookups,
            candidates,
        })
    }

    /// One step over one delta range, monomorphized on the index's addressing
    /// kind and on the head relation's membership kind. Returns the delta rows
    /// scanned, the bucket lookups made and the candidates produced.
    ///
    /// `COUNT` is the instrumentation const. The lookup counter is one `u64`
    /// increment on the path that computes the packed key, so it is compiled
    /// out rather than carried: with `COUNT` clear the counter, its register
    /// and the caller's reconciliation all disappear, and the key fold keeps
    /// the registers it would otherwise share.
    ///
    /// The hashed, bitmap, binary-head variant is entered through an out-of-line
    /// wrapper so its specialized loop does not inflate this evaluator.
    ///
    /// `STOP` is the first-witness stop of [`STOP_ROW`]: the other atom binds
    /// no head variable, so the first row that produces a candidate ends the
    /// bucket. Only [`Demand::run_first`] sets it.
    #[inline(always)]
    fn run<
        S: Sink,
        const KIND: u8,
        const BITMAP: bool,
        const COUNT: bool,
        const HEAD2: bool,
        const STOP: bool,
    >(
        &self,
        sink: &mut S,
        step: &Step,
        lo: u32,
        hi: u32,
        limit: u32,
    ) -> Result<(u64, u64, u64), CapacityFull> {
        let delta_arity = usize::from(step.delta_arity);
        let mut probes = 0u64;
        let mut lookups = 0u64;
        let mut candidates = 0u64;
        for r in lo..hi {
            probes += 1;
            sink.begin_row(r);
            let tuple = self.read(sink, step.delta, r);
            let mut vars = [0u32; MAX_VARIABLES];
            let mut bound = true;
            for (column, op) in step.delta_ops.iter().enumerate().take(delta_arity) {
                let value = tuple[column];
                match op.kind {
                    OP_CONST => bound &= value == op.value,
                    OP_BIND => vars[op.value as usize] = value,
                    _ => bound &= vars[op.value as usize] == value,
                }
            }
            if !bound {
                continue;
            }
            if KIND == KIND_UNARY {
                candidates += 1;
                let mut premises = [NONE; MAX_BODY];
                premises[0] = r;
                sink.emit::<1, BITMAP, false>(self, step, &vars, premises)?;
                continue;
            }
            if COUNT {
                lookups += 1;
            }
            let mut key = 0u64;
            for op in &step.other_ops {
                match op.kind {
                    OP_CONST => key = key * u64::from(self.domain) + u64::from(op.value),
                    OP_KEY => {
                        key = key * u64::from(self.domain) + u64::from(vars[op.value as usize])
                    }
                    _ => {}
                }
            }
            let index = &self.indexes[step.index as usize];
            match KIND {
                KIND_RUN => {
                    // The bucket is the row range itself, ascending, so the
                    // limit is a clamp of its end.
                    let start = index.offsets[key as usize];
                    let end = index.offsets[key as usize + 1].min(limit);
                    if !STOP {
                        sink.admit(r, end.saturating_sub(start))?;
                    }
                    for row in start..end {
                        let produced =
                            self.join::<S, false, BITMAP, HEAD2>(sink, step, &vars, r, row)?;
                        candidates += produced;
                        if STOP && produced != 0 {
                            break;
                        }
                    }
                }
                KIND_CSR | KIND_SORTED | KIND_RANKED => {
                    let (start, end) = index.static_bucket::<KIND>(key);
                    if !STOP {
                        sink.admit(r, end - start)?;
                    }
                    for &row in &index.rows[start as usize..end as usize] {
                        if row >= limit {
                            break;
                        }
                        let produced =
                            self.join::<S, false, BITMAP, HEAD2>(sink, step, &vars, r, row)?;
                        candidates += produced;
                        if STOP && produced != 0 {
                            break;
                        }
                    }
                }
                KIND_CHAIN => {
                    // Bucket heads and chain links hold `row + 1` and end at
                    // zero, so an untouched slot is an empty bucket.
                    let mut entry = sink.heads(step.index)[key as usize];
                    while entry != 0 {
                        let row = entry - 1;
                        if row < limit {
                            let produced =
                                self.join::<S, false, BITMAP, HEAD2>(sink, step, &vars, r, row)?;
                            candidates += produced;
                            if STOP && produced != 0 {
                                break;
                            }
                        }
                        entry = sink.links(step.index)[row as usize];
                    }
                }
                _ => {
                    let slot = scatter(key, index.slot_mask);
                    let mut entry = sink.heads(step.index)[slot];
                    while entry != 0 {
                        let row = entry - 1;
                        if row < limit {
                            let produced =
                                self.join::<S, true, BITMAP, HEAD2>(sink, step, &vars, r, row)?;
                            candidates += produced;
                            if STOP && produced != 0 {
                                break;
                            }
                        }
                        entry = sink.links(step.index)[row as usize];
                    }
                }
            }
        }
        Ok((probes, lookups, candidates))
    }

    /// Out-of-line entry for the single specialized hot-loop shape. `run` is
    /// forced inline here, so the per-candidate loop remains call-free.
    #[inline(never)]
    fn run_hashed_bitmap_head2<S: Sink, const COUNT: bool>(
        &self,
        sink: &mut S,
        step: &Step,
        lo: u32,
        hi: u32,
        limit: u32,
    ) -> Result<(u64, u64, u64), CapacityFull> {
        self.run::<S, KIND_HASHED, true, COUNT, true, false>(sink, step, lo, hi, limit)
    }

    /// Which first-witness stop a step takes, from its [`Step::resume`]: none
    /// when the deepest link binds a head variable, the next delta row when no
    /// link does, and otherwise the level above `resume`. Read once at step
    /// entry.
    #[inline(always)]
    fn stop_of(step: &Step) -> u8 {
        if step.resume >= step.link_count {
            STOP_NONE
        } else if step.resume == 0 {
            STOP_ROW
        } else {
            STOP_LEVEL
        }
    }

    /// Out-of-line entry for a two-atom step under the first-witness stop,
    /// dispatching on the same run constants as the inline loop of
    /// [`Demand::evaluate_into`]. Only a step whose other atom binds no head
    /// variable comes here, and only [`STOP_ROW`] applies to one level.
    #[inline(never)]
    fn run_first<S: Sink, const COUNT: bool>(
        &self,
        sink: &mut S,
        step: &Step,
        lo: u32,
        hi: u32,
        limit: u32,
    ) -> Result<(u64, u64, u64), CapacityFull> {
        match (step.kind, step.head_bitmap != 0) {
            (KIND_RUN, true) => {
                self.run::<S, KIND_RUN, true, COUNT, false, true>(sink, step, lo, hi, limit)
            }
            (KIND_RUN, false) => {
                self.run::<S, KIND_RUN, false, COUNT, false, true>(sink, step, lo, hi, limit)
            }
            (KIND_RANKED, true) => {
                self.run::<S, KIND_RANKED, true, COUNT, false, true>(sink, step, lo, hi, limit)
            }
            (KIND_RANKED, false) => {
                self.run::<S, KIND_RANKED, false, COUNT, false, true>(sink, step, lo, hi, limit)
            }
            (KIND_CSR, true) => {
                self.run::<S, KIND_CSR, true, COUNT, false, true>(sink, step, lo, hi, limit)
            }
            (KIND_CSR, false) => {
                self.run::<S, KIND_CSR, false, COUNT, false, true>(sink, step, lo, hi, limit)
            }
            (KIND_SORTED, true) => {
                self.run::<S, KIND_SORTED, true, COUNT, false, true>(sink, step, lo, hi, limit)
            }
            (KIND_SORTED, false) => {
                self.run::<S, KIND_SORTED, false, COUNT, false, true>(sink, step, lo, hi, limit)
            }
            (KIND_CHAIN, true) => {
                self.run::<S, KIND_CHAIN, true, COUNT, false, true>(sink, step, lo, hi, limit)
            }
            (KIND_CHAIN, false) => {
                self.run::<S, KIND_CHAIN, false, COUNT, false, true>(sink, step, lo, hi, limit)
            }
            (_, true) if step.head_arity == 2 => {
                self.run::<S, KIND_HASHED, true, COUNT, true, true>(sink, step, lo, hi, limit)
            }
            (_, true) => {
                self.run::<S, KIND_HASHED, true, COUNT, false, true>(sink, step, lo, hi, limit)
            }
            (_, false) => {
                self.run::<S, KIND_HASHED, false, COUNT, false, true>(sink, step, lo, hi, limit)
            }
        }
    }

    /// Bind the other atom against a matched row and emit the head. Returns
    /// the number of candidates produced (0 or 1).
    ///
    /// `VERIFY` is set for a sparse hash bucket, which may hold rows of other
    /// keys: the key columns — a constant, or a variable the delta atom bound —
    /// are compared against the row. A direct bucket holds one key by
    /// construction, so `VERIFY` is clear and the comparisons are not compiled.
    /// A row rejected here produces no candidate, exactly as an equality check
    /// on a repeated variable does, so the work counts of the two kinds agree.
    #[inline(always)]
    fn join<S: Sink, const VERIFY: bool, const BITMAP: bool, const HEAD2: bool>(
        &self,
        sink: &mut S,
        step: &Step,
        vars: &[u32; MAX_VARIABLES],
        delta_row: u32,
        other_row: u32,
    ) -> Result<u64, CapacityFull> {
        let other = self.read(sink, step.other, other_row);
        let mut vars = *vars;
        let arity = usize::from(self.relations[step.other as usize].arity);
        for (column, op) in step.other_ops.iter().enumerate().take(arity) {
            match op.kind {
                OP_BIND => vars[op.value as usize] = other[column],
                OP_CHECK if vars[op.value as usize] != other[column] => return Ok(0),
                OP_CONST if VERIFY && op.value != other[column] => return Ok(0),
                OP_KEY if VERIFY && vars[op.value as usize] != other[column] => return Ok(0),
                _ => {}
            }
        }
        // The premise slot of a body atom is its body position, which for the
        // delta atom is `step.position` and for the one other atom is the
        // remaining one of the two.
        //
        // **Both stores are at constant indices, in both arms of the branch,
        // and that is load bearing.** Writing `premises[step.position]` and
        // `premises[1 - step.position]` names the same two values at the same
        // two slots, but the index is then a run-time value, so the array
        // cannot be promoted out of memory and this innermost function grows
        // two indexed stack stores per candidate. Written as a branch over two
        // constant arrays, the array stays in registers.
        let premises = if step.position != 0 {
            [other_row, delta_row, NONE, NONE]
        } else {
            [delta_row, other_row, NONE, NONE]
        };
        sink.emit::<2, BITMAP, HEAD2>(self, step, &vars, premises)?;
        Ok(1)
    }

    /// Choose the n-ary kernel's first-witness stop for one step, once at step
    /// entry.
    #[inline(always)]
    fn stop_of_resume(resume: u8, link_count: u8) -> u8 {
        if resume >= link_count {
            STOP_NONE
        } else if resume == 0 {
            STOP_ROW
        } else {
            STOP_LEVEL
        }
    }

    /// Resolve per-link limits, join link order, and head-variable resume level
    /// once per n-ary step per round, using live relation cardinalities when
    /// the step has commutable growing links. Returns `None` when any link has
    /// zero eligible rows.
    fn resolve_nary_order(
        &self,
        workspace: &DemandWorkspace,
        step_index: usize,
        step: &Step,
    ) -> Option<([u8; MAX_BODY], [u32; MAX_BODY], u8)> {
        let links = self.links_of(step);
        let count = links.len();
        let mut raw_limits = [NONE; MAX_BODY];
        let mut live_rows = [0u32; MAX_BODY];
        for (slot, link) in links.iter().enumerate() {
            let state = &workspace.relations[link.relation as usize];
            if link.old != 0 {
                if state.delta_lo == 0 {
                    return None;
                }
                raw_limits[slot] = state.delta_lo;
                live_rows[slot] = state.delta_lo;
            } else {
                if state.delta_hi == 0 {
                    return None;
                }
                live_rows[slot] = state.delta_hi;
            }
        }
        let mut order = [0u8, 1, 2, 3];
        let plan = self.step_plans[step_index];
        if plan.dynamic_order == 0 {
            return Some((order, raw_limits, step.resume));
        }
        let mut binds = [0u32; MAX_BODY];
        let mut reads = [0u32; MAX_BODY];
        let mut key_space = [1u128; MAX_BODY];
        for (i, link) in links.iter().enumerate() {
            for op in link.ops.iter().take(usize::from(link.arity)) {
                match op.kind {
                    OP_BIND => binds[i] |= 1u32 << op.value,
                    OP_KEY | OP_CHECK => reads[i] |= 1u32 << op.value,
                    _ => {}
                }
            }
            key_space[i] = power_u128(self.domain, link.mask.count_ones());
        }
        let mut used = [false; MAX_BODY];
        for slot in order.iter_mut().take(count) {
            let mut unpicked_binds = 0u32;
            for i in 0..count {
                if !used[i] {
                    unpicked_binds |= binds[i];
                }
            }
            let mut best = 0usize;
            let mut found = false;
            for i in 0..count {
                if used[i] || (reads[i] & (unpicked_binds & !binds[i])) != 0 {
                    continue;
                }
                if !found {
                    best = i;
                    found = true;
                } else {
                    let lhs = u128::from(live_rows[i]).saturating_mul(key_space[best]);
                    let rhs = u128::from(live_rows[best]).saturating_mul(key_space[i]);
                    if lhs < rhs {
                        best = i;
                    }
                }
            }
            used[best] = true;
            *slot = best as u8;
        }
        let mut limits = [NONE; MAX_BODY];
        for slot in 0..count {
            limits[slot] = raw_limits[usize::from(order[slot])];
        }
        let mut head_vars = 0u32;
        for op in step.head_ops.iter().take(usize::from(step.head_arity)) {
            if op.kind == OP_BIND {
                head_vars |= 1u32 << op.value;
            }
        }
        let mut resume = 0u8;
        for slot in 0..count {
            if binds[usize::from(order[slot])] & head_vars != 0 {
                resume = (slot + 1) as u8;
            }
        }
        Some((order, limits, resume))
    }

    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn run_nary_stop<S: Sink, const BODY: usize, const BITMAP: bool, const COUNT: bool>(
        &self,
        sink: &mut S,
        step: &Step,
        plan: StepPlan,
        lo: u32,
        hi: u32,
        order: &[u8; MAX_BODY],
        limits: &[u32; MAX_BODY],
        resume: u8,
    ) -> Result<(u64, [u64; MAX_BODY], u64), CapacityFull> {
        let stop = Self::stop_of_resume(resume, step.link_count);
        if plan.wcoj_count == 2 {
            return match stop {
                STOP_ROW => self.run_wcoj_2::<S, BODY, BITMAP, COUNT, STOP_ROW>(
                    sink, step, plan, lo, hi, limits,
                ),
                STOP_LEVEL => self.run_wcoj_2::<S, BODY, BITMAP, COUNT, STOP_LEVEL>(
                    sink, step, plan, lo, hi, limits,
                ),
                _ => self.run_wcoj_2::<S, BODY, BITMAP, COUNT, STOP_NONE>(
                    sink, step, plan, lo, hi, limits,
                ),
            };
        }
        if plan.wcoj_count == 3 {
            return match stop {
                STOP_ROW => self.run_wcoj_3::<S, BITMAP, COUNT, STOP_ROW>(sink, step, plan, lo, hi),
                _ => self.run_wcoj_3::<S, BITMAP, COUNT, STOP_NONE>(sink, step, plan, lo, hi),
            };
        }
        let resume = usize::from(resume);
        match stop {
            STOP_ROW => self.run_nary::<S, BODY, BITMAP, COUNT, STOP_ROW>(
                sink, step, lo, hi, order, limits, resume,
            ),
            STOP_LEVEL => self.run_nary::<S, BODY, BITMAP, COUNT, STOP_LEVEL>(
                sink, step, lo, hi, order, limits, resume,
            ),
            _ => self.run_nary::<S, BODY, BITMAP, COUNT, STOP_NONE>(
                sink, step, lo, hi, order, limits, resume,
            ),
        }
    }

    /// This step's non-delta atoms, in the plan's chosen join order.
    #[inline(always)]
    fn links_of(&self, step: &Step) -> &[Link] {
        let first = step.links as usize;
        &self.links[first..first + usize::from(step.link_count)]
    }

    /// One step of a rule whose body has `BODY` atoms, with `BODY - 1` of them
    /// links: a nested index join over the links, with no intermediate
    /// relation.
    ///
    /// The traversal is an explicit, presized frame stack of at most
    /// `MAX_BODY - 1` levels, never recursion, and it allocates nothing: the
    /// variable arrays, the bucket cursors and the premise slots are stack
    /// arrays of constant length. `BODY` and the head's membership kind are the
    /// two run constants this kernel is monomorphized on; each link's
    /// addressing kind is a field resolved once at preparation, because a const
    /// generic over the kind of every level would be one instantiation per kind
    /// vector — four kinds at up to three levels, doubled by the membership
    /// kind, is 128 copies of this kernel.
    ///
    /// `limits[level]` is `NONE` for a link after the delta atom in the body,
    /// which may join every row its index holds, and the relation's `delta_lo`
    /// for a link before it, which may join only the rows derived before this
    /// round's delta. That is what makes the `BODY` steps of one rule cover
    /// each combination of premises exactly once.
    ///
    /// **Out of line.** This kernel and the two-atom one share
    /// `evaluate_into`; inlining its four instantiations there would nearly
    /// double that function and displace the register allocation of the
    /// two-atom loop, which is the only one a program of two-atom rules enters.
    /// Out of line, the call costs an n-ary step one call per step per round.
    ///
    /// `STOP` is the step's first-witness stop, a const generic so that a step
    /// without one runs exactly the loop it ran before the stop existed. Under
    /// [`STOP_LEVEL`], `resume` is the step's resolved resume level, a value
    /// read once at entry and used as a level, never branched on; under the
    /// other two it is unused.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn run_nary<
        S: Sink,
        const BODY: usize,
        const BITMAP: bool,
        const COUNT: bool,
        const STOP: u8,
    >(
        &self,
        sink: &mut S,
        step: &Step,
        lo: u32,
        hi: u32,
        order: &[u8; MAX_BODY],
        limits: &[u32; MAX_BODY],
        resume: usize,
    ) -> Result<(u64, [u64; MAX_BODY], u64), CapacityFull> {
        let depth = BODY - 1;
        let delta_arity = usize::from(step.delta_arity);
        let first = step.links as usize;
        let ordered = [
            self.links[first + usize::from(order[0])],
            self.links[first + usize::from(order[1])],
            if depth > 2 {
                self.links[first + usize::from(order[2])]
            } else {
                self.links[first]
            },
        ];
        let mut probes = 0u64;
        // One bucket lookup counter per level, beside the cursor and the end
        // this loop already writes per lookup, so the increment lands on a
        // stack line that is already hot. The caller maps level to index.
        let mut lookups = [0u64; MAX_BODY];
        let mut candidates = 0u64;
        // One frame per level: the bindings on entry, the bucket cursor and the
        // bucket end. `vars[0]` is what the delta atom bound and `vars[l + 1]`
        // what level `l` added to it.
        let mut vars = [[0u32; MAX_VARIABLES]; MAX_BODY];
        let mut cursor = [0u32; MAX_BODY];
        let mut end = [0u32; MAX_BODY];
        let mut premises = [NONE; MAX_BODY];
        for r in lo..hi {
            probes += 1;
            sink.begin_row(r);
            let tuple = self.read(sink, step.delta, r);
            let mut bound = true;
            vars[0] = [0u32; MAX_VARIABLES];
            for (column, op) in step.delta_ops.iter().enumerate().take(delta_arity) {
                let value = tuple[column];
                match op.kind {
                    OP_CONST => bound &= value == op.value,
                    OP_BIND => vars[0][op.value as usize] = value,
                    _ => bound &= vars[0][op.value as usize] == value,
                }
            }
            if !bound {
                continue;
            }
            premises[usize::from(step.position)] = r;
            let mut level = 0usize;
            if COUNT {
                lookups[0] += 1;
            }
            let (start, stop) = self.bucket(sink, &ordered[0], &vars[0]);
            cursor[0] = start;
            end[0] = stop;
            loop {
                let link = &ordered[level];
                let Some(row) = self.next_row(sink, link, &mut cursor[level], end[level]) else {
                    if level == 0 {
                        break;
                    }
                    level -= 1;
                    continue;
                };
                if row >= limits[level] {
                    // A counting-sorted or sorted bucket is ascending by row, so
                    // the first row at or above the limit ends the bucket; a
                    // chain is descending and `next_row` has already skipped the
                    // rows above it, so this test can only be the ascending one.
                    if link.kind == KIND_CSR
                        || link.kind == KIND_SORTED
                        || link.kind == KIND_RUN
                        || link.kind == KIND_RANKED
                    {
                        cursor[level] = end[level];
                    }
                    continue;
                }
                let next = vars[level];
                vars[level + 1] = next;
                if !self.bind_link(sink, link, row, &mut vars[level + 1]) {
                    continue;
                }
                premises[usize::from(link.position)] = row;
                if level + 1 == depth {
                    candidates += 1;
                    sink.emit::<BODY, BITMAP, false>(self, step, &vars[depth], premises)?;
                    // The head tuple is now present, and every further
                    // completion of the levels from `resume` down would emit
                    // it again.
                    if STOP == STOP_ROW {
                        break;
                    }
                    if STOP == STOP_LEVEL {
                        level = resume - 1;
                    }
                    continue;
                }
                level += 1;
                if COUNT {
                    lookups[level] += 1;
                }
                let (start, stop) = self.bucket(sink, &ordered[level], &vars[level]);
                cursor[level] = start;
                end[level] = stop;
            }
        }
        Ok((probes, lookups, candidates))
    }

    /// Value of `col` at bucket position `pos` in a static index.
    #[inline(always)]
    fn wcoj_val_at(
        facts: &[u32],
        rows: &[u32],
        arity: usize,
        col: usize,
        is_run: bool,
        pos: u32,
    ) -> u32 {
        let row = if is_run { pos } else { rows[pos as usize] };
        facts[row as usize * arity + col]
    }

    /// Row number at bucket position `pos` in a static index.
    #[inline(always)]
    fn wcoj_row_at(rows: &[u32], is_run: bool, pos: u32) -> u32 {
        if is_run {
            pos
        } else {
            rows[pos as usize]
        }
    }

    /// Galloping seek to the first position in `(pos + 1)..end` whose column
    /// value is at least `target`.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn seek_ge(
        facts: &[u32],
        rows: &[u32],
        arity: usize,
        col: usize,
        is_run: bool,
        mut pos: u32,
        end: u32,
        target: u32,
    ) -> u32 {
        pos += 1;
        if pos >= end {
            return end;
        }
        if Self::wcoj_val_at(facts, rows, arity, col, is_run, pos) >= target {
            return pos;
        }
        let mut step = 1u32;
        let mut lo = pos;
        while step < end - lo
            && Self::wcoj_val_at(facts, rows, arity, col, is_run, lo + step) < target
        {
            lo += step;
            step = step.saturating_mul(2);
        }
        let mut hi = lo.saturating_add(step).min(end);
        lo += 1;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if Self::wcoj_val_at(facts, rows, arity, col, is_run, mid) < target {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// Emit all matches for one intersected value `val` across bucket ranges
    /// `p0..r0` and `p1..r1`, running the optional fourth-atom tail link when
    /// `BODY == 4`. Returns `Ok(true)` when `STOP_ROW` terminates the delta row.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn emit_wcoj_2_match<
        S: Sink,
        const BODY: usize,
        const BITMAP: bool,
        const COUNT: bool,
        const STOP: u8,
    >(
        &self,
        sink: &mut S,
        step: &Step,
        link0: &Link,
        link1: &Link,
        tail_link: &Link,
        rows0: &[u32],
        rows1: &[u32],
        is_run0: bool,
        is_run1: bool,
        wcoj_var: usize,
        needs_check: bool,
        tail_limit: u32,
        vars0: &[u32; MAX_VARIABLES],
        premises: &mut [u32; MAX_BODY],
        p0: u32,
        r0: u32,
        p1: u32,
        r1: u32,
        val: u32,
        lookups: &mut [u64; MAX_BODY],
        candidates: &mut u64,
    ) -> Result<bool, CapacityFull> {
        'match_val: for q0 in p0..r0 {
            let row0 = Self::wcoj_row_at(rows0, is_run0, q0);
            for q1 in p1..r1 {
                let row1 = Self::wcoj_row_at(rows1, is_run1, q1);
                let mut vars1 = *vars0;
                vars1[wcoj_var] = val;
                if needs_check
                    && (!self.bind_link(sink, link0, row0, &mut vars1)
                        || !self.bind_link(sink, link1, row1, &mut vars1))
                {
                    continue;
                }
                premises[usize::from(link0.position)] = row0;
                premises[usize::from(link1.position)] = row1;
                if BODY == 3 {
                    *candidates += 1;
                    sink.emit::<3, BITMAP, false>(self, step, &vars1, *premises)?;
                    if STOP == STOP_ROW {
                        return Ok(true);
                    }
                } else {
                    if COUNT {
                        lookups[2] += 1;
                    }
                    let (mut cur2, end2) = self.bucket(sink, tail_link, &vars1);
                    while let Some(row2) = self.next_row(sink, tail_link, &mut cur2, end2) {
                        if row2 >= tail_limit {
                            if matches!(
                                tail_link.kind,
                                KIND_CSR | KIND_SORTED | KIND_RUN | KIND_RANKED
                            ) {
                                cur2 = end2;
                            }
                            continue;
                        }
                        let mut vars2 = vars1;
                        if !self.bind_link(sink, tail_link, row2, &mut vars2) {
                            continue;
                        }
                        premises[usize::from(tail_link.position)] = row2;
                        *candidates += 1;
                        sink.emit::<4, BITMAP, false>(self, step, &vars2, *premises)?;
                        if STOP == STOP_ROW {
                            return Ok(true);
                        }
                        if STOP == STOP_LEVEL {
                            break 'match_val;
                        }
                    }
                }
            }
        }
        Ok(false)
    }

    /// Two-way Leapfrog Triejoin over static sorted/CSR/ranked/run buckets for
    /// a three-atom cyclic rule (`BODY == 3`) or a four-atom rule with one
    /// trailing link (`BODY == 4`).
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn run_wcoj_2<
        S: Sink,
        const BODY: usize,
        const BITMAP: bool,
        const COUNT: bool,
        const STOP: u8,
    >(
        &self,
        sink: &mut S,
        step: &Step,
        plan: StepPlan,
        lo: u32,
        hi: u32,
        limits: &[u32; MAX_BODY],
    ) -> Result<(u64, [u64; MAX_BODY], u64), CapacityFull> {
        let delta_arity = usize::from(step.delta_arity);
        let first = step.links as usize;
        let link0 = self.links[first];
        let link1 = self.links[first + 1];
        let facts0 = &self.relations[link0.relation as usize].rows;
        let rows0 = &self.indexes[link0.index as usize].rows;
        let arity0 = usize::from(link0.arity);
        let col0 = usize::from(plan.wcoj_col[0]);
        let is_run0 = link0.kind == KIND_RUN;
        let facts1 = &self.relations[link1.relation as usize].rows;
        let rows1 = &self.indexes[link1.index as usize].rows;
        let arity1 = usize::from(link1.arity);
        let col1 = usize::from(plan.wcoj_col[1]);
        let is_run1 = link1.kind == KIND_RUN;
        let wcoj_var = usize::from(plan.wcoj_var);
        let needs_check = plan.wcoj_check != 0;
        let tail_link = if BODY == 4 {
            self.links[first + 2]
        } else {
            link0
        };
        let tail_limit = limits[2];
        let mut probes = 0u64;
        let mut lookups = [0u64; MAX_BODY];
        let mut candidates = 0u64;
        let mut premises = [NONE; MAX_BODY];
        for r in lo..hi {
            probes += 1;
            sink.begin_row(r);
            let tuple = self.read(sink, step.delta, r);
            let mut bound = true;
            let mut vars0 = [0u32; MAX_VARIABLES];
            for (column, op) in step.delta_ops.iter().enumerate().take(delta_arity) {
                let value = tuple[column];
                match op.kind {
                    OP_CONST => bound &= value == op.value,
                    OP_BIND => vars0[op.value as usize] = value,
                    _ => bound &= vars0[op.value as usize] == value,
                }
            }
            if !bound {
                continue;
            }
            premises[usize::from(step.position)] = r;
            if COUNT {
                lookups[0] += 1;
            }
            let (mut p0, e0) = self.bucket(sink, &link0, &vars0);
            if p0 >= e0 {
                continue;
            }
            if COUNT {
                lookups[1] += 1;
            }
            let (mut p1, e1) = self.bucket(sink, &link1, &vars0);
            if p1 >= e1 {
                continue;
            }
            let len0 = e0 - p0;
            let len1 = e1 - p1;
            let skewed = len0.saturating_mul(4) < len1 || len1.saturating_mul(4) < len0;
            const STACK_CAP: usize = 64;
            if !skewed && len0 <= STACK_CAP as u32 && len1 <= STACK_CAP as u32 {
                // Gather both small buckets into L1-resident stack arrays with
                // no loop-carried dependency so the CPU overlaps scattered
                // `facts[rows[i]]` loads, then run a branchless L1 merge.
                let n0 = len0 as usize;
                let n1 = len1 as usize;
                let mut vals0 = [0u32; STACK_CAP];
                let mut vals1 = [0u32; STACK_CAP];
                for (i, slot) in vals0.iter_mut().enumerate().take(n0) {
                    *slot = Self::wcoj_val_at(facts0, rows0, arity0, col0, is_run0, p0 + i as u32);
                }
                for (i, slot) in vals1.iter_mut().enumerate().take(n1) {
                    *slot = Self::wcoj_val_at(facts1, rows1, arity1, col1, is_run1, p1 + i as u32);
                }
                let mut i0 = 0usize;
                let mut i1 = 0usize;
                while i0 < n0 && i1 < n1 {
                    let v0 = vals0[i0];
                    let v1 = vals1[i1];
                    if v0 != v1 {
                        i0 += usize::from(v0 < v1);
                        i1 += usize::from(v1 < v0);
                        continue;
                    }
                    let mut r0 = i0 + 1;
                    while r0 < n0 && vals0[r0] == v0 {
                        r0 += 1;
                    }
                    let mut r1 = i1 + 1;
                    while r1 < n1 && vals1[r1] == v0 {
                        r1 += 1;
                    }
                    if self.emit_wcoj_2_match::<S, BODY, BITMAP, COUNT, STOP>(
                        sink,
                        step,
                        &link0,
                        &link1,
                        &tail_link,
                        rows0,
                        rows1,
                        is_run0,
                        is_run1,
                        wcoj_var,
                        needs_check,
                        tail_limit,
                        &vars0,
                        &mut premises,
                        p0 + i0 as u32,
                        p0 + r0 as u32,
                        p1 + i1 as u32,
                        p1 + r1 as u32,
                        v0,
                        &mut lookups,
                        &mut candidates,
                    )? {
                        break;
                    }
                    i0 = r0;
                    i1 = r1;
                }
                continue;
            }
            if !skewed {
                // Branchless linear merge for larger similar-sized buckets.
                while p0 < e0 && p1 < e1 {
                    let v0 = Self::wcoj_val_at(facts0, rows0, arity0, col0, is_run0, p0);
                    let v1 = Self::wcoj_val_at(facts1, rows1, arity1, col1, is_run1, p1);
                    if v0 != v1 {
                        p0 += u32::from(v0 < v1);
                        p1 += u32::from(v1 < v0);
                        continue;
                    }
                    let mut r0 = p0 + 1;
                    while r0 < e0
                        && Self::wcoj_val_at(facts0, rows0, arity0, col0, is_run0, r0) == v0
                    {
                        r0 += 1;
                    }
                    let mut r1 = p1 + 1;
                    while r1 < e1
                        && Self::wcoj_val_at(facts1, rows1, arity1, col1, is_run1, r1) == v0
                    {
                        r1 += 1;
                    }
                    if self.emit_wcoj_2_match::<S, BODY, BITMAP, COUNT, STOP>(
                        sink,
                        step,
                        &link0,
                        &link1,
                        &tail_link,
                        rows0,
                        rows1,
                        is_run0,
                        is_run1,
                        wcoj_var,
                        needs_check,
                        tail_limit,
                        &vars0,
                        &mut premises,
                        p0,
                        r0,
                        p1,
                        r1,
                        v0,
                        &mut lookups,
                        &mut candidates,
                    )? {
                        break;
                    }
                    p0 = r0;
                    p1 = r1;
                }
                continue;
            }
            let mut v0 = Self::wcoj_val_at(facts0, rows0, arity0, col0, is_run0, p0);
            let mut v1 = Self::wcoj_val_at(facts1, rows1, arity1, col1, is_run1, p1);
            loop {
                if v0 < v1 {
                    p0 = Self::seek_ge(facts0, rows0, arity0, col0, is_run0, p0, e0, v1);
                    if p0 >= e0 {
                        break;
                    }
                    v0 = Self::wcoj_val_at(facts0, rows0, arity0, col0, is_run0, p0);
                } else if v1 < v0 {
                    p1 = Self::seek_ge(facts1, rows1, arity1, col1, is_run1, p1, e1, v0);
                    if p1 >= e1 {
                        break;
                    }
                    v1 = Self::wcoj_val_at(facts1, rows1, arity1, col1, is_run1, p1);
                } else {
                    let mut r0 = p0 + 1;
                    while r0 < e0
                        && Self::wcoj_val_at(facts0, rows0, arity0, col0, is_run0, r0) == v0
                    {
                        r0 += 1;
                    }
                    let mut r1 = p1 + 1;
                    while r1 < e1
                        && Self::wcoj_val_at(facts1, rows1, arity1, col1, is_run1, r1) == v0
                    {
                        r1 += 1;
                    }
                    if self.emit_wcoj_2_match::<S, BODY, BITMAP, COUNT, STOP>(
                        sink,
                        step,
                        &link0,
                        &link1,
                        &tail_link,
                        rows0,
                        rows1,
                        is_run0,
                        is_run1,
                        wcoj_var,
                        needs_check,
                        tail_limit,
                        &vars0,
                        &mut premises,
                        p0,
                        r0,
                        p1,
                        r1,
                        v0,
                        &mut lookups,
                        &mut candidates,
                    )? {
                        break;
                    }
                    p0 = r0;
                    p1 = r1;
                    if p0 >= e0 || p1 >= e1 {
                        break;
                    }
                    v0 = Self::wcoj_val_at(facts0, rows0, arity0, col0, is_run0, p0);
                    v1 = Self::wcoj_val_at(facts1, rows1, arity1, col1, is_run1, p1);
                }
            }
        }
        Ok((probes, lookups, candidates))
    }

    /// Three-way Leapfrog Triejoin over static sorted/CSR/ranked/run buckets
    /// for a four-atom rule where all three links constrain one shared variable.
    #[inline(never)]
    fn run_wcoj_3<S: Sink, const BITMAP: bool, const COUNT: bool, const STOP: u8>(
        &self,
        sink: &mut S,
        step: &Step,
        plan: StepPlan,
        lo: u32,
        hi: u32,
    ) -> Result<(u64, [u64; MAX_BODY], u64), CapacityFull> {
        let delta_arity = usize::from(step.delta_arity);
        let first = step.links as usize;
        let link0 = self.links[first];
        let link1 = self.links[first + 1];
        let link2 = self.links[first + 2];
        let facts0 = &self.relations[link0.relation as usize].rows;
        let rows0 = &self.indexes[link0.index as usize].rows;
        let arity0 = usize::from(link0.arity);
        let col0 = usize::from(plan.wcoj_col[0]);
        let is_run0 = link0.kind == KIND_RUN;
        let facts1 = &self.relations[link1.relation as usize].rows;
        let rows1 = &self.indexes[link1.index as usize].rows;
        let arity1 = usize::from(link1.arity);
        let col1 = usize::from(plan.wcoj_col[1]);
        let is_run1 = link1.kind == KIND_RUN;
        let facts2 = &self.relations[link2.relation as usize].rows;
        let rows2 = &self.indexes[link2.index as usize].rows;
        let arity2 = usize::from(link2.arity);
        let col2 = usize::from(plan.wcoj_col[2]);
        let is_run2 = link2.kind == KIND_RUN;
        let wcoj_var = usize::from(plan.wcoj_var);
        let needs_check = plan.wcoj_check != 0;
        let mut probes = 0u64;
        let mut lookups = [0u64; MAX_BODY];
        let mut candidates = 0u64;
        let mut premises = [NONE; MAX_BODY];
        for r in lo..hi {
            probes += 1;
            sink.begin_row(r);
            let tuple = self.read(sink, step.delta, r);
            let mut bound = true;
            let mut vars0 = [0u32; MAX_VARIABLES];
            for (column, op) in step.delta_ops.iter().enumerate().take(delta_arity) {
                let value = tuple[column];
                match op.kind {
                    OP_CONST => bound &= value == op.value,
                    OP_BIND => vars0[op.value as usize] = value,
                    _ => bound &= vars0[op.value as usize] == value,
                }
            }
            if !bound {
                continue;
            }
            premises[usize::from(step.position)] = r;
            if COUNT {
                lookups[0] += 1;
            }
            let (mut p0, e0) = self.bucket(sink, &link0, &vars0);
            if p0 >= e0 {
                continue;
            }
            if COUNT {
                lookups[1] += 1;
            }
            let (mut p1, e1) = self.bucket(sink, &link1, &vars0);
            if p1 >= e1 {
                continue;
            }
            if COUNT {
                lookups[2] += 1;
            }
            let (mut p2, e2) = self.bucket(sink, &link2, &vars0);
            if p2 >= e2 {
                continue;
            }
            let mut v0 = Self::wcoj_val_at(facts0, rows0, arity0, col0, is_run0, p0);
            let mut v1 = Self::wcoj_val_at(facts1, rows1, arity1, col1, is_run1, p1);
            let mut v2 = Self::wcoj_val_at(facts2, rows2, arity2, col2, is_run2, p2);
            let mut max_v = v0.max(v1).max(v2);
            'intersect: loop {
                if v0 < max_v {
                    p0 = Self::seek_ge(facts0, rows0, arity0, col0, is_run0, p0, e0, max_v);
                    if p0 >= e0 {
                        break;
                    }
                    v0 = Self::wcoj_val_at(facts0, rows0, arity0, col0, is_run0, p0);
                    if v0 > max_v {
                        max_v = v0;
                    }
                    continue;
                }
                if v1 < max_v {
                    p1 = Self::seek_ge(facts1, rows1, arity1, col1, is_run1, p1, e1, max_v);
                    if p1 >= e1 {
                        break;
                    }
                    v1 = Self::wcoj_val_at(facts1, rows1, arity1, col1, is_run1, p1);
                    if v1 > max_v {
                        max_v = v1;
                    }
                    continue;
                }
                if v2 < max_v {
                    p2 = Self::seek_ge(facts2, rows2, arity2, col2, is_run2, p2, e2, max_v);
                    if p2 >= e2 {
                        break;
                    }
                    v2 = Self::wcoj_val_at(facts2, rows2, arity2, col2, is_run2, p2);
                    if v2 > max_v {
                        max_v = v2;
                    }
                    continue;
                }
                let mut r0 = p0 + 1;
                while r0 < e0
                    && Self::wcoj_val_at(facts0, rows0, arity0, col0, is_run0, r0) == max_v
                {
                    r0 += 1;
                }
                let mut r1 = p1 + 1;
                while r1 < e1
                    && Self::wcoj_val_at(facts1, rows1, arity1, col1, is_run1, r1) == max_v
                {
                    r1 += 1;
                }
                let mut r2 = p2 + 1;
                while r2 < e2
                    && Self::wcoj_val_at(facts2, rows2, arity2, col2, is_run2, r2) == max_v
                {
                    r2 += 1;
                }
                for q0 in p0..r0 {
                    let row0 = Self::wcoj_row_at(rows0, is_run0, q0);
                    for q1 in p1..r1 {
                        let row1 = Self::wcoj_row_at(rows1, is_run1, q1);
                        for q2 in p2..r2 {
                            let row2 = Self::wcoj_row_at(rows2, is_run2, q2);
                            let mut vars1 = vars0;
                            vars1[wcoj_var] = max_v;
                            if needs_check
                                && (!self.bind_link(sink, &link0, row0, &mut vars1)
                                    || !self.bind_link(sink, &link1, row1, &mut vars1)
                                    || !self.bind_link(sink, &link2, row2, &mut vars1))
                            {
                                continue;
                            }
                            premises[usize::from(link0.position)] = row0;
                            premises[usize::from(link1.position)] = row1;
                            premises[usize::from(link2.position)] = row2;
                            candidates += 1;
                            sink.emit::<4, BITMAP, false>(self, step, &vars1, premises)?;
                            if STOP == STOP_ROW {
                                break 'intersect;
                            }
                        }
                    }
                }
                p0 = r0;
                p1 = r1;
                p2 = r2;
                if p0 >= e0 || p1 >= e1 || p2 >= e2 {
                    break;
                }
                v0 = Self::wcoj_val_at(facts0, rows0, arity0, col0, is_run0, p0);
                v1 = Self::wcoj_val_at(facts1, rows1, arity1, col1, is_run1, p1);
                v2 = Self::wcoj_val_at(facts2, rows2, arity2, col2, is_run2, p2);
                max_v = v0.max(v1).max(v2);
            }
        }
        Ok((probes, lookups, candidates))
    }

    /// The bucket of one link under the current bindings, as a cursor and an
    /// end: positions into the index's row array for a static kind, and the
    /// chain entry with an unused end for a kind that grows.
    #[inline(always)]
    fn bucket<S: Sink>(&self, sink: &S, link: &Link, vars: &[u32; MAX_VARIABLES]) -> (u32, u32) {
        let mut key = 0u64;
        for op in &link.ops {
            match op.kind {
                OP_CONST => key = key * u64::from(self.domain) + u64::from(op.value),
                OP_KEY => key = key * u64::from(self.domain) + u64::from(vars[op.value as usize]),
                _ => {}
            }
        }
        let index = &self.indexes[link.index as usize];
        match link.kind {
            KIND_CSR | KIND_RUN => index.static_bucket::<KIND_CSR>(key),
            KIND_SORTED => index.static_bucket::<KIND_SORTED>(key),
            KIND_RANKED => index.static_bucket::<KIND_RANKED>(key),
            KIND_CHAIN => (sink.heads(link.index)[key as usize], 0),
            _ => (sink.heads(link.index)[scatter(key, index.slot_mask)], 0),
        }
    }

    /// The next row of a link's bucket, advancing the cursor. `None` ends the
    /// bucket.
    ///
    /// The branch on the link's addressing kind is the one per-row branch this
    /// kernel pays for not being monomorphized per level. It is on a value that
    /// is constant for the whole bucket and for the whole step, so it predicts;
    /// the alternative is recorded in [`Demand::run_nary`].
    #[inline(always)]
    fn next_row<S: Sink>(&self, sink: &S, link: &Link, cursor: &mut u32, end: u32) -> Option<u32> {
        if link.kind == KIND_RUN {
            // The bucket is a range of the relation's own rows.
            if *cursor >= end {
                return None;
            }
            let row = *cursor;
            *cursor += 1;
            return Some(row);
        }
        if matches!(link.kind, KIND_CSR | KIND_SORTED | KIND_RANKED) {
            // A static kind's bucket is a contiguous ascending range of the
            // plan's own row array, which `bucket` bounded.
            if *cursor >= end {
                return None;
            }
            let row = self.indexes[link.index as usize].rows[*cursor as usize];
            *cursor += 1;
            return Some(row);
        }
        // A chain holds `row + 1` and ends at zero, so an untouched slot is an
        // empty bucket and needs no sentinel written over it.
        if *cursor == 0 {
            return None;
        }
        let row = *cursor - 1;
        *cursor = sink.links(link.index)[row as usize];
        Some(row)
    }

    /// Bind one link's atom against a matched row, extending `vars`. False when
    /// a repeated variable or a verified key column disagrees.
    ///
    /// A sparse hash bucket may hold rows of other keys, so its key columns —
    /// the constants and the variables bound before this link — are compared
    /// against the row; a direct bucket holds one key by construction and the
    /// comparison is skipped. A row rejected here produces no candidate, so the
    /// work counts of the two addressing kinds agree.
    #[inline(always)]
    fn bind_link<S: Sink>(
        &self,
        sink: &S,
        link: &Link,
        row: u32,
        vars: &mut [u32; MAX_VARIABLES],
    ) -> bool {
        let other = self.read(sink, link.relation, row);
        let verify = link.kind == KIND_HASHED;
        let arity = usize::from(link.arity);
        for (column, op) in link.ops.iter().enumerate().take(arity) {
            match op.kind {
                OP_BIND => vars[op.value as usize] = other[column],
                OP_CHECK if vars[op.value as usize] != other[column] => return false,
                OP_CONST if verify && op.value != other[column] => return false,
                OP_KEY if verify && vars[op.value as usize] != other[column] => return false,
                _ => {}
            }
        }
        true
    }

    /// Insert the current delta rows of the index's relation.
    /// This round-boundary pass remains separate from the tuple join body.
    #[inline(never)]
    fn index_rows(&self, workspace: &mut DemandWorkspace, i: usize, index: &Index) {
        let relation = index.relation as usize;
        let arity = usize::from(self.relations[relation].arity);
        let (lo, hi) = {
            let state = &workspace.relations[relation];
            (state.delta_lo as usize, state.delta_hi as usize)
        };
        let hashed = index.kind == KIND_HASHED;
        for row in lo..hi {
            let slot = {
                let rows = &workspace.relations[relation].rows;
                let key = key_of(
                    self.domain,
                    index.mask,
                    &rows[row * arity..row * arity + arity],
                );
                if hashed {
                    scatter(key, index.slot_mask)
                } else {
                    key as usize
                }
            };
            let dynamic = &mut workspace.indexes[i];
            dynamic.next[row] = dynamic.head[slot];
            dynamic.head[slot] = row as u32 + 1;
        }
    }

    /// The tuples of a relation after a completed evaluation, concatenated in
    /// fact order followed by derivation order.
    pub fn rows<'a>(
        &'a self,
        workspace: &'a DemandWorkspace,
        relation: u32,
    ) -> Result<&'a [u32], Error> {
        if workspace.source_id != Some(self.record.source_id) {
            return Err(Error::DatalogBinding(BindingRefusal {
                object: BindingObject::AdmittedSource,
                reason: BindingReason::IdentityMismatch,
            }));
        }
        let plan = self
            .relations
            .get(relation as usize)
            .ok_or(Error::DatalogSource(SourceRefusal {
                object: SourceObject::Relation { index: relation },
                requirement: SourceRequirement::RelationExists,
            }))?;
        let state = &workspace.relations[relation as usize];
        let arity = usize::from(plan.arity);
        Ok(if plan.grows {
            &state.rows[..state.len as usize * arity]
        } else {
            self.fact_rows(relation)
        })
    }

    /// A relation's initial rows in fact order, wherever they are held: the
    /// rows themselves, or for a relation stored in index order the wire
    /// source's copy, or the prepared source's sorted order rebuilt from them
    /// or retained by proof preparation.
    fn fact_rows(&self, relation: u32) -> &[u32] {
        let plan = &self.relations[relation as usize];
        if !plan.ordered {
            &plan.rows
        } else if matches!(self.record.form, SourceForm::Prepared) {
            plan.fact_order
                .get_or_init(|| sorted_tuples(self.domain, usize::from(plan.arity), &plan.rows))
        } else {
            &plan.fact_rows
        }
    }

    /// For each relation stored in index order, the fact-order row at each
    /// position, recomputed by the counting sort that ordered it; empty for
    /// every other relation. Proof preparation retains this mapping; other
    /// plans rebuild it on request. Cold: certificate premise references read it.
    fn positions(&self) -> Cow<'_, [Vec<u32>]> {
        if let Some(positions) = &self.record.proof_positions {
            return Cow::Borrowed(positions);
        }
        let mut positions = vec![Vec::new(); self.relations.len()];
        for index in self.indexes.iter().filter(|index| index.kind == KIND_RUN) {
            let plan = &self.relations[index.relation as usize];
            let (_, rows) = Self::csr(
                self.domain,
                index.mask,
                index.key_space as usize,
                usize::from(plan.arity),
                self.fact_rows(index.relation),
                1,
            );
            positions[index.relation as usize] = rows;
        }
        Cow::Owned(positions)
    }

    /// Each relation's derived rows as runs of one rule and round, rebuilt
    /// from the workspace's segment log, in relation order. Cold: for the
    /// certificate passes after an evaluation, never for the loop.
    fn runs(&self, workspace: &DemandWorkspace) -> Result<RowRuns, Error> {
        let relations = self.relations.len();
        let mut offsets = certificate_column(relations + 1)?;
        offsets.resize(relations + 1, 0u32);
        let mut next = certificate_column(relations)?;
        next.extend(self.relations.iter().map(|plan| plan.count));
        let mut cursors = certificate_column(relations)?;
        cursors.resize(relations, 0u32);
        let mut entries = certificate_column(workspace.cold.segment_count as usize)?;
        entries.resize(workspace.cold.segment_count as usize, Run::default());
        for segment in &workspace.cold.segments[..workspace.cold.segment_count as usize] {
            let rule = segment.rule & !OPENS_ROUND;
            let head = self.record.rules[rule as usize].head.relation as usize;
            offsets[head + 1] += 1;
        }
        for (relation, cursor) in cursors.iter_mut().enumerate() {
            offsets[relation + 1] += offsets[relation];
            *cursor = offsets[relation];
        }
        let mut runs = RowRuns { entries, offsets };
        self.fill_runs(workspace, &mut runs, &mut next, &mut cursors);
        Ok(runs)
    }

    fn fill_runs(
        &self,
        workspace: &DemandWorkspace,
        runs: &mut RowRuns,
        next: &mut [u32],
        cursors: &mut [u32],
    ) {
        let mut seq = 0u32;
        let mut round = 0u32;
        for segment in &workspace.cold.segments[..workspace.cold.segment_count as usize] {
            if segment.rule & OPENS_ROUND != 0 {
                round += 1;
            }
            let rule = segment.rule & !OPENS_ROUND;
            let head = self.record.rules[rule as usize].head.relation as usize;
            runs.entries[cursors[head] as usize] = Run {
                row: next[head],
                seq,
                rule,
                round,
            };
            cursors[head] += 1;
            next[head] += segment.rows;
            seq += segment.rows;
        }
    }

    fn reference<const SINGLE: bool>(
        &self,
        runs: &RowRuns,
        positions: &[Vec<u32>],
        relation: u32,
        row: u32,
    ) -> u32 {
        let plan = &self.relations[relation as usize];
        if row < plan.count {
            let row = if plan.ordered {
                positions[relation as usize][row as usize]
            } else {
                row
            };
            1 + if plan.fact_of.is_empty() {
                plan.first_fact + row
            } else {
                plan.fact_of[row as usize]
            }
        } else if SINGLE {
            // With one growing relation, every derived row belongs to this
            // relation. Its append order is exactly global derivation order.
            self.record.fact_count + 1 + (row - plan.count)
        } else {
            let run = run_of(runs.relation(relation as usize), row);
            self.record.fact_count + 1 + run.seq + (row - run.row)
        }
    }

    /// The derivation trace of a completed evaluation: one witness per
    /// derived tuple, in derivation order. A cold pass over the witness
    /// columns; it neither re-evaluates nor touches the derivation loop.
    pub fn certificate(&self, workspace: &DemandWorkspace) -> Result<DerivationCertificate, Error> {
        if workspace.source_id != Some(self.record.source_id) {
            return Err(Error::DatalogBinding(BindingRefusal {
                object: BindingObject::AdmittedSource,
                reason: BindingReason::IdentityMismatch,
            }));
        }
        let count = workspace.derived as usize;
        let positions = self.positions();
        let row_runs = self.runs(workspace)?;
        let mut tuple_words = 0usize;
        let mut premise_words = 0usize;
        for segment in &workspace.cold.segments[..workspace.cold.segment_count as usize] {
            let rule = &self.record.rules[(segment.rule & !OPENS_ROUND) as usize];
            let rows = segment.rows as usize;
            tuple_words = tuple_words
                .checked_add(
                    rows.checked_mul(rule.head.slots.len())
                        .ok_or_else(|| reservation_refusal(BudgetObject::Workspace, u64::MAX))?,
                )
                .ok_or_else(|| reservation_refusal(BudgetObject::Workspace, u64::MAX))?;
            premise_words = premise_words
                .checked_add(
                    rows.checked_mul(premise_stride(rule.body.len()))
                        .ok_or_else(|| reservation_refusal(BudgetObject::Workspace, u64::MAX))?,
                )
                .ok_or_else(|| reservation_refusal(BudgetObject::Workspace, u64::MAX))?;
        }
        let mut next = certificate_column(self.relations.len())?;
        next.extend(self.relations.iter().map(|plan| plan.count));
        let mut rules = certificate_column(count)?;
        rules.resize(count, 0u32);
        let mut certificate = DerivationCertificate {
            schema: DERIVATION_SCHEMA.to_owned(),
            source_id: self.record.source_id,
            fact_count: self.record.fact_count,
            rules,
            premises: certificate_column(premise_words)?,
            tuples: certificate_column(tuple_words)?,
        };
        certificate.premises.resize(premise_words, 0);
        certificate.tuples.resize(tuple_words, 0);
        self.fill_certificate(
            workspace,
            &positions,
            &row_runs,
            &mut next,
            &mut certificate,
        );
        Ok(certificate)
    }

    fn fill_certificate(
        &self,
        workspace: &DemandWorkspace,
        positions: &[Vec<u32>],
        row_runs: &RowRuns,
        next: &mut [u32],
        certificate: &mut DerivationCertificate,
    ) {
        for (row, plan) in next.iter_mut().zip(&self.relations) {
            *row = plan.count;
        }
        // This property depends only on the immutable program shape.
        if self.relations.iter().filter(|plan| plan.grows).count() == 1 {
            self.fill_certificate_segments::<true>(
                workspace,
                positions,
                row_runs,
                next,
                certificate,
            );
        } else {
            self.fill_certificate_segments::<false>(
                workspace,
                positions,
                row_runs,
                next,
                certificate,
            );
        }
    }

    fn fill_certificate_segments<const SINGLE: bool>(
        &self,
        workspace: &DemandWorkspace,
        positions: &[Vec<u32>],
        row_runs: &RowRuns,
        next: &mut [u32],
        certificate: &mut DerivationCertificate,
    ) {
        let mut at = 0usize;
        let mut premise_at = 0usize;
        let mut tuple_at = 0usize;
        // The segment log already records global derivation order. Streaming
        // it removes the temporary per-row order pool and its scatter pass.
        for segment in &workspace.cold.segments[..workspace.cold.segment_count as usize] {
            let rule = segment.rule & !OPENS_ROUND;
            let source_rule = &self.record.rules[rule as usize];
            let relation = source_rule.head.relation as usize;
            let plan = &self.relations[relation];
            let state = &workspace.relations[relation];
            let body = &source_rule.body;
            let arity = usize::from(plan.arity);
            let premise_width = usize::from(plan.premise_width);
            let first = next[relation];
            let end = first + segment.rows;
            next[relation] = end;
            for row in first..end {
                certificate.rules[at] = rule;
                at += 1;
                let base = row as usize * premise_width;
                // Body order and the legacy two-word minimum are source
                // invariants; preflight uses these exact rule strides.
                for slot in 0..premise_stride(body.len()) {
                    certificate.premises[premise_at] = match body.get(slot) {
                        Some(atom) => self.reference::<SINGLE>(
                            row_runs,
                            positions,
                            atom.relation,
                            state.premises[base + slot],
                        ),
                        None => 0,
                    };
                    premise_at += 1;
                }
                let start = row as usize * arity;
                for column in 0..MAX_ARITY {
                    if column < arity {
                        certificate.tuples[tuple_at] = state.rows[start + column];
                        tuple_at += 1;
                    }
                }
            }
        }
        debug_assert_eq!(at, certificate.rules.len());
        debug_assert_eq!(premise_at, certificate.premises.len());
        debug_assert_eq!(tuple_at, certificate.tuples.len());
    }

    /// The ranked-relation certificate of a completed evaluation: every
    /// derived tuple with the round that derived it. A cold pass over the row
    /// stores; the trace columns are not consulted.
    pub fn ranked_certificate(
        &self,
        workspace: &DemandWorkspace,
    ) -> Result<RankedCertificate, Error> {
        if workspace.source_id != Some(self.record.source_id) {
            return Err(Error::DatalogBinding(BindingRefusal {
                object: BindingObject::AdmittedSource,
                reason: BindingReason::IdentityMismatch,
            }));
        }
        let row_runs = self.runs(workspace)?;
        let relations = self
            .relations
            .iter()
            .enumerate()
            .map(|(r, plan)| {
                if !plan.grows {
                    return RankedRelation {
                        tuples: Vec::new(),
                        ranks: Vec::new(),
                    };
                }
                let state = &workspace.relations[r];
                let arity = usize::from(plan.arity);
                let initial = plan.count as usize;
                let len = state.len as usize;
                let mut ranks = Vec::with_capacity(len - initial);
                for (run, end) in run_ranges(row_runs.relation(r), state.len) {
                    ranks.resize(ranks.len() + (end - run.row) as usize, run.round);
                }
                RankedRelation {
                    tuples: state.rows[initial * arity..len * arity].to_vec(),
                    ranks,
                }
            })
            .collect();
        Ok(RankedCertificate {
            schema: RANKED_SCHEMA.to_owned(),
            source_id: self.record.source_id,
            relations,
        })
    }

    /// A ranked certificate that stores each relation's tuples in evaluator
    /// row order and groups consecutive derived rows by their positive round.
    /// Facts are omitted. This cold pass is opt-in and reads the completed
    /// row and round stores without changing evaluation or its trace output.
    pub fn ranked_runs_certificate(
        &self,
        workspace: &DemandWorkspace,
    ) -> Result<RankedRunsCertificate, Error> {
        if workspace.source_id != Some(self.record.source_id) {
            return Err(Error::DatalogBinding(BindingRefusal {
                object: BindingObject::AdmittedSource,
                reason: BindingReason::IdentityMismatch,
            }));
        }
        let row_runs = self.runs(workspace)?;
        let relations = self
            .relations
            .iter()
            .enumerate()
            .map(|(r, plan)| {
                if !plan.grows {
                    return RankedRunsRelation {
                        tuples: Vec::new(),
                        runs: Vec::new(),
                    };
                }
                let state = &workspace.relations[r];
                let arity = usize::from(plan.arity);
                let initial = plan.count as usize;
                let len = state.len as usize;
                let mut runs: Vec<RankRun> = Vec::new();
                for (run, end) in run_ranges(row_runs.relation(r), state.len) {
                    let rank = run.round;
                    let count = end - run.row;
                    debug_assert!(rank > 0, "derived rows have positive rounds");
                    if let Some(run) = runs.last_mut().filter(|run| run.rank == rank) {
                        run.count += count;
                    } else {
                        if let Some(previous) = runs.last() {
                            debug_assert!(previous.rank < rank, "row rounds are nondecreasing");
                        }
                        runs.push(RankRun { rank, count });
                    }
                }
                RankedRunsRelation {
                    tuples: state.rows[initial * arity..len * arity].to_vec(),
                    runs,
                }
            })
            .collect();
        Ok(RankedRunsCertificate {
            schema: RANKED_RUNS_SCHEMA.to_owned(),
            source_id: self.record.source_id,
            relations,
        })
    }

    /// Encode the opt-in ranked runs in the compact round-block format.
    /// Encoding is performed after evaluation and sorts keys within each rank
    /// block without changing the row order exposed by
    /// [`Demand::ranked_runs_certificate`].
    pub fn ranked_round_blocks(&self, workspace: &DemandWorkspace) -> Result<Vec<u8>, Error> {
        let certificate = self.ranked_runs_certificate(workspace)?;
        Ok(encode_ranked_round_blocks(&certificate, self.admitted())?)
    }

    /// Encode the opt-in ranked round-block artifact under a caller's smaller
    /// output cap. The exact canonical byte length is measured before the
    /// encoded output buffer is allocated.
    pub fn ranked_round_blocks_bounded(
        &self,
        workspace: &DemandWorkspace,
        max_bytes: usize,
    ) -> Result<Option<Vec<u8>>, Error> {
        let certificate = self.ranked_runs_certificate(workspace)?;
        Ok(encode_ranked_round_blocks_limited(
            &certificate,
            self.admitted(),
            max_bytes,
        )?)
    }

    /// Check a ranked certificate with the support-searching checker.
    ///
    /// A plan built from a wire program hands the checker that program, so the
    /// checker admits the source again for itself. A plan built from a prepared
    /// source takes the checker's in-process fast path, `check_admitted`, over
    /// the plan's own admitted source; the search it then performs is the same
    /// one. A party other than this process checks a prepared plan's
    /// certificate through `ranked::check` with `CheckSource::Prepared` and
    /// [`Demand::prepared_encoding`] instead.
    ///
    /// The ranked checker searches for support, whereas the derivation checker
    /// follows a supplied trace. They share admission and stores; their
    /// closed-world completeness implementations are separate.
    pub fn verify_ranked(&self, certificate: &RankedCertificate) -> Result<Relations, Error> {
        Ok(match &self.record.form {
            SourceForm::Wire(program) => ranked::check(CheckSource::Wire(program), certificate)?,
            SourceForm::Prepared => ranked::check_admitted(self.admitted(), certificate)?,
        })
    }

    /// Check a derivation certificate against the admitted source with the
    /// trace-following checker, returning the relations it establishes. The
    /// two source forms are handled as `verify_ranked` handles them.
    ///
    /// The derivation checker follows a supplied trace, whereas the ranked
    /// checker searches for support. They share admission and stores; their
    /// closed-world completeness implementations are separate.
    pub fn verify(&self, certificate: &DerivationCertificate) -> Result<Relations, Error> {
        Ok(match &self.record.form {
            SourceForm::Wire(program) => {
                derivation::check(CheckSource::Wire(program), certificate)?
            }
            SourceForm::Prepared => derivation::check_admitted(self.admitted(), certificate)?,
        })
    }
}

impl DemandWorkspace {
    /// Tuples derived beyond the facts by the last completed evaluation.
    pub const fn derived(&self) -> u32 {
        self.derived
    }
}

#[cfg(test)]
mod tests;
