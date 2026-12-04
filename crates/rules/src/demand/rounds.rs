//! Semi-naive rounds on several threads, with the one-thread result.
//!
//! One round's join steps read only what existed before the round: a growing
//! relation's delta range and limits are fixed when the round starts, and rows
//! appended during a round enter no index until it ends. Only deduplication
//! sees the round's own rows, in the order the one-thread kernel produces
//! them. So the candidates of a step can be produced in any order and on any
//! thread, as long as they are deduplicated, numbered and stored in that
//! order. A step whose delta has at least [`MIN_DELTA`] rows runs in waves,
//! each a few phases of a worker pool:
//!
//! 1. **Produce.** The delta range is cut into units of consecutive rows. A
//!    worker runs the step's kernel on a unit through a [`Sink`] that appends
//!    each candidate (head tuple and premises) to the unit's buffer slot
//!    instead of inserting it, and claims another free slot when one fills, so
//!    a unit owns a chain of slots. The kernel is the one-thread kernel, so a
//!    unit's candidates come in the one-thread order. Each slot is then sorted
//!    stably by the partition of the head relation's membership structure
//!    each candidate falls in: a range of bitmap words, or of hash slots.
//! 2. **Deduplicate.** Each partition is a job: it walks its candidates slot by
//!    slot in unit order, which is the one-thread order, and tests and inserts
//!    each into its own part of the membership structure. The first occurrence
//!    of a tuple survives and later ones are marked duplicates. A hash chain
//!    may then hold a candidate that has no row yet; such a link is tagged and
//!    names the candidate's position instead.
//! 3. **Number.** The survivors per slot, summed in unit order, give each slot
//!    its first row, the one the one-thread kernel would give. A batch whose
//!    candidates exceed the relation's free rows is run by the one-thread
//!    kernel instead, which refuses exactly as it always does.
//! 4. **Place.** Each slot writes its survivors' rows and premises into its
//!    own contiguous range of the row store. A step's rows are numbered in
//!    sequence from where it started, as one thread numbers them, so the
//!    step's segment gives their rule, round and sequence numbers.
//! 5. **Link.** For a hashed membership, each slot writes its rows' chain
//!    links and each partition replaces the tags in its bucket heads by rows.
//!
//! A unit that finds no free slot stops before the delta row it is in, so a
//! row's candidates are never split between units, and the rest of its range
//! becomes a new unit. A two-atom step over a static index stops a unit before
//! a delta row whose bucket would fill more than [`SLICE_SLOTS`] slots, and
//! that bucket is cut into slices that other workers produce. A first unit
//! that cannot produce even its first row runs that row on the one-thread
//! kernel. Units are committed in order; a unit produced behind one that is
//! not waits in its slots, and is released and produced again when the units
//! in front need the slots.
//!
//! Rows, witnesses, sequence numbers, rounds, work counts and refusals are
//! therefore those of the one-thread evaluation, whatever the thread count and
//! however the units fall. The order of a hash chain is not observable and is
//! the one place the result differs inside the workspace.
//!
//! Every buffer is reserved with the workspace; a wave writes into them and
//! never allocates. Workers write disjoint slots, disjoint partitions of the
//! membership structure, disjoint position segments (each padded to a cache
//! line). Production units own fixed slot ranges and local allocation cursors.
//! Workers place only complete sixteen-row interiors, which align every
//! output column to cache lines. Fixed private descriptors retain boundary
//! rows for controller placement and linking after workers join.
//! Pool phases assign private job ranges and completion mailboxes.

use super::parallel::{as_atomic, as_atomic64};
use super::*;
use crate::workers::{self, Pool, Slot};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicU32, AtomicU64};

/// Words of candidate storage per buffer slot: a candidate takes its head's
/// arity plus its rule's body length in words.
const SLOT_WORDS: usize = 1 << 16;

/// Partitions of a membership structure, at most.
const MAX_PARTS: usize = 64;

/// `u32` values per cache line.
const LANE: usize = 16;

/// Positions per slot: one per candidate, of which a slot holds at most
/// `SLOT_WORDS / 2`, plus the padding that starts each partition's segment on
/// a cache line.
const SLOT_POSITIONS: usize = SLOT_WORDS / 2 + MAX_PARTS * LANE;

/// Buffer slots per thread, so that a faster core can take more units.
const SLOTS_PER_THREAD: usize = 4;

/// Delta rows below which a step runs on the calling thread: the phases of a
/// batch cost more than they save.
pub(super) const MIN_DELTA: u32 = 1 << 14;

/// Bucket positions per slice of a large bucket, at least.
const MIN_SLICE: u32 = 1 << 12;

/// A hash chain link that names a candidate's position rather than a row.
const TAG: u32 = 1 << 31;

/// The deduplication mark of a candidate that is not new.
const DUP: u32 = u32::MAX;

/// A unit of consecutive delta rows.
const RANGE: u8 = 0;
/// A unit of one delta row's bucket positions.
const SLICE: u8 = 1;

/// A unit waiting for a wave.
const PENDING: u8 = 0;
/// A unit being produced; its item's `slot` is its job.
const ASSIGNED: u8 = 1;
/// A produced unit; its item's `slot` is the first slot of its chain.
const PRODUCED: u8 = 2;
/// A range whose first row could not be produced into the slots left.
const STUCK: u8 = 3;

/// The unit ran to its end.
const DONE: u8 = 0;
/// No slot was left for the candidates of row `end`.
const FULL: u8 = 1;
/// Row `end` has a bucket to slice.
const BIG: u8 = 2;

/// A delta row whose bucket holds more than this many slots of candidates is
/// cut into slices, which other workers produce.
const SLICE_SLOTS: u32 = 4;

const _: () = assert!(SLOT_POSITIONS.is_multiple_of(LANE) && SLOT_WORDS.is_multiple_of(LANE));

/// A unit of work: delta rows `row..end`, or the bucket positions `from..to`
/// of delta row `row`.
#[derive(Clone, Copy, Debug)]
struct Unit {
    kind: u8,
    row: u32,
    end: u32,
    from: u32,
    to: u32,
}

impl Unit {
    const fn range(row: u32, end: u32) -> Self {
        Self {
            kind: RANGE,
            row,
            end,
            from: 0,
            to: 0,
        }
    }

    const fn slice(row: u32, from: u32, to: u32) -> Self {
        Self {
            kind: SLICE,
            row,
            end: row + 1,
            from,
            to,
        }
    }
}

/// A unit in the step's order.
#[derive(Clone, Copy, Debug)]
struct Item {
    unit: Unit,
    slot: u32,
    state: u8,
}

/// What producing a unit left: the first slot of its chain, and where and
/// why it stopped. Its candidates are its entries.
#[derive(Clone, Copy)]
#[repr(C)]
struct Outcome {
    first: u32,
    /// The first delta row not produced, for a range.
    end: u32,
    claimed: u32,
    stop: u8,
    _pad: [u8; 3],
}
const _: () = assert!(size_of::<Outcome>() == 16 && align_of::<Outcome>() == 4);

/// One slot's share of a unit: its candidates, sorted by partition into
/// line-aligned segments of its positions, and the unit's next slot.
#[derive(Clone, Copy)]
struct Filled {
    entries: u32,
    next: u32,
    starts: [u32; MAX_PARTS],
    ends: [u32; MAX_PARTS],
}

const UNFILLED: Filled = Filled {
    entries: 0,
    next: NONE,
    starts: [0; MAX_PARTS],
    ends: [0; MAX_PARTS],
};

/// One slot of a batch being committed.
#[derive(Clone, Copy)]
struct Batch {
    slot: u32,
    entries: u32,
    starts: [u32; MAX_PARTS],
    ends: [u32; MAX_PARTS],
}

/// Buffer slots an exchange holds, at most.
const MAX_SLOTS: usize = MAX_THREADS * SLOTS_PER_THREAD;

/// One boundary row: its output row and original candidate locations.
#[derive(Clone, Copy)]
#[repr(C)]
struct EdgeRow {
    row: u32,
    entry: u32,
    position: u32,
    _pad: u32,
}
const _: () = assert!(size_of::<EdgeRow>() == 16 && align_of::<EdgeRow>() == 4);

/// At most fifteen rows precede and follow a slot's aligned interior.
const MAX_EDGES: usize = 2 * (LANE - 1);
/// Four header words followed by sixteen-byte descriptors and line padding.
const EDGE_WORDS: usize = (4 + MAX_EDGES * 4).next_multiple_of(LANE);
const _: () = assert!(EDGE_WORDS == 128);
// Absolute candidate and position offsets fit the descriptor's u32 fields.
const _: () = assert!(MAX_SLOTS * SLOT_WORDS <= u32::MAX as usize);
const _: () = assert!(MAX_SLOTS * SLOT_POSITIONS <= u32::MAX as usize);

impl EdgeRow {
    #[inline(always)]
    fn store(self, words: &[AtomicU32], at: usize) {
        debug_assert!(at < MAX_EDGES);
        let start = 4 + at * 4;
        words[start].store(self.row, Relaxed);
        words[start + 1].store(self.entry, Relaxed);
        words[start + 2].store(self.position, Relaxed);
        words[start + 3].store(0, Relaxed);
    }

    #[inline(always)]
    fn load(words: &[AtomicU32], at: usize) -> Self {
        let start = 4 + at * 4;
        Self {
            row: words[start].load(Relaxed),
            entry: words[start + 1].load(Relaxed),
            position: words[start + 2].load(Relaxed),
            _pad: 0,
        }
    }
}

/// The buffers of a parallel evaluation, reserved with the workspace.
pub(super) struct Exchange {
    threads: usize,
    slots: usize,
    /// Words and positions per slot: [`SLOT_WORDS`] and [`SLOT_POSITIONS`]
    /// outside tests, which shrink them to reach every path.
    words: usize,
    positions: usize,
    /// Delta rows from which a step runs in parallel: [`MIN_DELTA`].
    min_delta: u32,
    /// Candidates, `words` per slot.
    entries: Pages<u32>,
    /// Each slot's candidates by partition: candidate indices, `positions`
    /// per slot.
    order: Pages<u32>,
    /// Per position: [`DUP`], or for a survivor its hash chain link (zero
    /// under a bitmap).
    link: Pages<u32>,
    /// Per position: a survivor's row.
    row_of: Pages<u32>,
    /// Survivors per partition and batch slot, one line-aligned row of
    /// `survivor_stride` per partition.
    survivors: Pages<u32>,
    /// Cache-line-isolated boundary descriptors, one fixed range per slot.
    edges: Pages<u32>,
    survivor_stride: usize,
    filled: Box<[Slot<Filled>]>,
    /// One per job of a production phase.
    outcomes: Box<[Slot<Outcome>]>,
    items: Vec<Item>,
    next_items: Vec<Item>,
    todo: Vec<Unit>,
    batch: Vec<Batch>,
    /// Free slots, as a stack; a production phase claims from the top.
    free: Vec<u32>,
    /// Per step: delta rows and candidates produced in parallel so far, which
    /// size the next units.
    rates: Box<[(u64, u64)]>,
}

impl std::fmt::Debug for Exchange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Exchange")
            .field("threads", &self.threads)
            .field("slots", &self.slots)
            .finish_non_exhaustive()
    }
}

impl Exchange {
    pub(super) fn new(threads: usize, steps: usize) -> Result<Self, Error> {
        Self::with_geometry(threads, steps, SLOT_WORDS, MIN_DELTA)
    }

    /// The bytes [`Exchange::new`] reserves for `threads` threads.
    pub(super) fn bytes(threads: usize) -> u64 {
        let slots = threads * SLOTS_PER_THREAD;
        let words =
            slots * (SLOT_WORDS + 3 * SLOT_POSITIONS) + MAX_PARTS * slots.next_multiple_of(LANE);
        4 * (words + slots * EDGE_WORDS) as u64
    }

    /// An exchange whose slots hold `words` words each, at least one cache
    /// line, and whose steps run in parallel from `min_delta` delta rows.
    pub(super) fn with_geometry(
        threads: usize,
        steps: usize,
        words: usize,
        min_delta: u32,
    ) -> Result<Self, Error> {
        let words = words.next_multiple_of(LANE).max(LANE);
        let positions = (words / 2).next_multiple_of(LANE) + MAX_PARTS * LANE;
        debug_assert!(words.is_multiple_of(LANE) && positions.is_multiple_of(LANE));
        let slots = threads * SLOTS_PER_THREAD;
        let survivor_stride = slots.next_multiple_of(LANE);
        let object = BudgetObject::Workspace;
        Ok(Self {
            threads,
            slots,
            words,
            positions,
            min_delta,
            entries: reserve_workspace_column(slots * words, object)?,
            order: reserve_workspace_column(slots * positions, object)?,
            link: reserve_workspace_column(slots * positions, object)?,
            row_of: reserve_workspace_column(slots * positions, object)?,
            survivors: reserve_workspace_column(MAX_PARTS * survivor_stride, object)?,
            edges: reserve_workspace_column(slots * EDGE_WORDS, object)?,
            survivor_stride,
            filled: (0..slots).map(|_| Slot::new(UNFILLED)).collect(),
            outcomes: (0..slots)
                .map(|_| {
                    Slot::new(Outcome {
                        first: NONE,
                        end: 0,
                        claimed: 0,
                        stop: DONE,
                        _pad: [0; 3],
                    })
                })
                .collect(),
            items: Vec::with_capacity(item_capacity(slots)),
            next_items: Vec::with_capacity(item_capacity(slots)),
            todo: Vec::with_capacity(slots),
            batch: Vec::with_capacity(slots),
            free: Vec::with_capacity(slots),
            rates: vec![(0, 0); steps].into_boxed_slice(),
        })
    }
}

/// Items a step's order can hold. Every slot can hold a produced unit, and
/// pending units are kept below this by [`Demand::parallel_step`].
const fn item_capacity(slots: usize) -> usize {
    8 * slots + 16
}

/// Prefetch the cache line holding `value`.
#[inline(always)]
fn prefetch<T>(value: &T) {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: the address comes from a reference, so it is valid, and a
    // prefetch neither faults nor changes any value; SSE, which provides the
    // instruction, is part of every x86-64 target.
    unsafe {
        std::arch::x86_64::_mm_prefetch::<{ std::arch::x86_64::_MM_HINT_T0 }>(
            (value as *const T).cast::<i8>(),
        );
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = value;
}

/// Candidates prefetched ahead of the one being deduplicated.
const AHEAD: usize = 8;

/// Which part of the head relation's membership structure a tuple falls in.
#[derive(Clone, Copy)]
struct Partition {
    domain: u32,
    arity: usize,
    slot_mask: u32,
    shift: u32,
    parts: usize,
}

impl Partition {
    /// Partitions of `plan`'s membership for `threads` threads: whole cache
    /// lines of bitmap words or of hash slots, a power of two of them. `None`
    /// when the structure is too small to cut.
    fn new(plan: &RelationPlan, domain: u32, threads: usize) -> Option<Self> {
        let want = (threads * 4).next_power_of_two().min(MAX_PARTS);
        let (span, line) = if plan.bitmap {
            let words = plan.universe.div_ceil(64);
            (64 - (words.max(1) - 1).leading_zeros(), 3)
        } else {
            (plan.slots.trailing_zeros(), 4)
        };
        let log = want.trailing_zeros().min(span.saturating_sub(line));
        (log >= 1).then_some(Self {
            domain,
            arity: usize::from(plan.arity),
            slot_mask: plan.slot_mask,
            shift: span - log,
            parts: 1 << log,
        })
    }

    #[inline(always)]
    fn key(&self, tuple: &[u32; MAX_ARITY]) -> u64 {
        let mut key = 0u64;
        for (column, &value) in tuple.iter().enumerate() {
            if column < self.arity {
                key = key * u64::from(self.domain) + u64::from(value);
            }
        }
        key
    }

    /// The partition of a key: of its bitmap word, or of its hash slot.
    #[inline(always)]
    fn of<const BITMAP: bool>(&self, key: u64) -> usize {
        if BITMAP {
            ((key >> 6) >> self.shift) as usize
        } else {
            scatter(key, self.slot_mask) >> self.shift
        }
    }
}

#[inline(always)]
fn load_tuple(words: &[AtomicU32], at: usize, arity: usize) -> [u32; MAX_ARITY] {
    let mut tuple = [0u32; MAX_ARITY];
    for (column, slot) in tuple.iter_mut().enumerate() {
        if column < arity {
            *slot = words[at + column].load(Relaxed);
        }
    }
    tuple
}

/// The delta range and limits of a step that can run this round.
#[derive(Clone, Copy)]
struct Bounds {
    lo: u32,
    hi: u32,
    limit: u32,
    limits: [u32; MAX_BODY],
    order: [u8; MAX_BODY],
    plan: StepPlan,
    resume: u8,
}

/// The sink of a unit being produced: candidates go to the unit's chain of
/// slots, which claims a free slot whenever the last one is full.
#[repr(C, align(64))]
struct Produce<'a> {
    workspace: &'a DemandWorkspace,
    /// Every slot's candidate words.
    entries: &'a [AtomicU32],
    filled: &'a [Slot<Filled>],
    /// This unit's exclusive free-slot range, with a local cursor.
    free: &'a [u32],
    claimed: u32,
    _claim_pad: u32,
    /// Words per slot.
    words: usize,
    stride: usize,
    arity: usize,
    base: usize,
    cap: u32,
    big: u32,
    /// The slot being filled, its first word and its candidates.
    slot: u32,
    len: u32,
    /// The delta row being joined, and the chain's state before it.
    row: u32,
    row_slot: u32,
    row_len: u32,
    stop: u8,
    _pad: [u8; 3],
}
const _: () = assert!(size_of::<Produce<'_>>() == 128 && align_of::<Produce<'_>>() == 64);

impl Produce<'_> {
    /// A free slot for this unit, or `None` when every one is claimed.
    fn claim(&mut self) -> Option<u32> {
        if self.claimed as usize == self.free.len() {
            return None;
        }
        let slot = self.free[self.free.len() - 1 - self.claimed as usize];
        self.claimed += 1;
        Some(slot)
    }

    /// Start filling `slot`.
    fn open(&mut self, slot: u32) {
        self.filled[slot as usize].with(|filled| *filled = UNFILLED);
        self.slot = slot;
        self.base = slot as usize * self.words;
        self.len = 0;
    }

    /// Continue the unit in a newly claimed slot, or stop it when none is
    /// left.
    #[cold]
    #[inline(never)]
    fn advance(&mut self) -> Result<(), CapacityFull> {
        let Some(slot) = self.claim() else {
            self.stop = FULL;
            return Err(CapacityFull(NONE));
        };
        let len = self.len;
        self.filled[self.slot as usize].with(|filled| {
            filled.entries = len;
            filled.next = slot;
        });
        self.open(slot);
        Ok(())
    }

    /// End the unit before the row it stopped in: the chain keeps the
    /// candidates of the rows before it, and any slot claimed after the
    /// row began holds none.
    fn roll_back(&mut self) {
        if self.row_slot != self.slot {
            let mut slot = self.filled[self.row_slot as usize].with(|filled| filled.next);
            while slot != NONE {
                slot = self.filled[slot as usize].with(|filled| {
                    filled.entries = 0;
                    filled.next
                });
            }
            self.slot = self.row_slot;
            self.base = self.slot as usize * self.words;
        }
        self.len = self.row_len;
    }
}

impl Sink for Produce<'_> {
    #[inline(always)]
    fn rows(&self, relation: u32) -> &[u32] {
        &self.workspace.relations[relation as usize].rows
    }

    #[inline(always)]
    fn heads(&self, index: u32) -> &[u32] {
        &self.workspace.indexes[index as usize].head
    }

    #[inline(always)]
    fn links(&self, index: u32) -> &[u32] {
        &self.workspace.indexes[index as usize].next
    }

    #[inline(always)]
    fn begin_row(&mut self, row: u32) {
        self.row = row;
        self.row_slot = self.slot;
        self.row_len = self.len;
    }

    #[inline(always)]
    fn admit(&mut self, _: u32, len: u32) -> Result<(), CapacityFull> {
        if len > self.big {
            self.stop = BIG;
            return Err(CapacityFull(NONE));
        }
        Ok(())
    }

    #[inline(always)]
    fn emit<const BODY: usize, const BITMAP: bool, const HEAD2: bool>(
        &mut self,
        _: &Demand,
        step: &Step,
        vars: &[u32; MAX_VARIABLES],
        premises: [u32; MAX_BODY],
    ) -> Result<(), CapacityFull> {
        if self.len == self.cap {
            self.advance()?;
        }
        let arity = if HEAD2 { 2 } else { self.arity };
        let at = self.base + self.len as usize * self.stride;
        for (column, op) in step.head_ops.iter().enumerate() {
            if column < arity {
                let value = if op.kind == OP_CONST {
                    op.value
                } else {
                    vars[op.value as usize]
                };
                self.entries[at + column].store(value, Relaxed);
            }
        }
        for (slot, &premise) in premises.iter().enumerate().take(BODY) {
            self.entries[at + arity + slot].store(premise, Relaxed);
        }
        self.len += 1;
        Ok(())
    }
}

impl Demand {
    /// Evaluate on the plan's threads with the workspace's exchange, which is
    /// returned to the workspace afterwards.
    pub(super) fn evaluate_threads(
        &self,
        workspace: &mut DemandWorkspace,
        mut exchange: Box<Exchange>,
    ) -> Result<Evaluation, Error> {
        let threads = (self.threads as usize).min(exchange.threads);
        let result = workers::pool(threads, |pool| {
            self.evaluate_pooled(workspace, &mut exchange, pool)
        });
        workspace.exchange = Some(exchange);
        result.map_err(|failure| public_refusal(workspace, failure))
    }

    /// The rounds of [`Demand::evaluate_into`], each large step in parallel.
    fn evaluate_pooled(
        &self,
        workspace: &mut DemandWorkspace,
        exchange: &mut Exchange,
        pool: &Pool<'_>,
    ) -> Result<Evaluation, EvalFailure> {
        let total_capacity = self.begin(workspace)?;
        for rate in exchange.rates.iter_mut() {
            *rate = (0, 0);
        }
        let mut rounds = 0u32;
        let mut probes = 0u64;
        let mut candidates = 0u64;
        loop {
            rounds += 1;
            workspace.round = rounds;
            if u64::from(rounds) > total_capacity + 1 {
                return Err(EvalFailure::RoundLimit);
            }
            for (s, step) in self.steps.iter().enumerate() {
                let Some(bounds) = self.bounds(workspace, s, step) else {
                    continue;
                };
                let seq = workspace.derived;
                let partition = if pool.threads() > 1 && bounds.hi - bounds.lo >= exchange.min_delta
                {
                    Partition::new(
                        &self.relations[step.head as usize],
                        self.domain,
                        pool.threads(),
                    )
                } else {
                    None
                };
                let (scanned, produced) = match partition {
                    Some(partition) if step.head_bitmap != 0 => self.parallel_step::<true>(
                        workspace, exchange, pool, s, step, &bounds, partition,
                    )?,
                    Some(partition) => self.parallel_step::<false>(
                        workspace, exchange, pool, s, step, &bounds, partition,
                    )?,
                    None => self.dispatch(workspace, step, &bounds, bounds.lo, bounds.hi)?,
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
            lookups: 0,
            candidates,
        })
    }

    /// The delta range and limits of a step this round, or `None` when the
    /// step cannot derive anything: the tests [`Demand::evaluate_into`] makes
    /// before each step.
    fn bounds(
        &self,
        workspace: &DemandWorkspace,
        step_index: usize,
        step: &Step,
    ) -> Option<Bounds> {
        let state = &workspace.relations[step.delta as usize];
        let (lo, hi) = (state.delta_lo, state.delta_hi);
        if lo == hi {
            return None;
        }
        let mut limits = [NONE; MAX_BODY];
        let mut order = [0u8, 1, 2, 3];
        let mut resume = step.resume;
        let mut limit = 0;
        let plan = self.step_plans[step_index];
        if step.link_count > 1 {
            let (resolved_order, resolved_limits, resolved_resume) =
                self.resolve_nary_order(workspace, step_index, step)?;
            order = resolved_order;
            limits = resolved_limits;
            resume = resolved_resume;
        } else {
            limit = match step.mode {
                MODE_ALL => NONE,
                MODE_FULL => workspace.relations[step.other as usize].delta_lo,
                _ => 0,
            };
            if step.mode == MODE_FULL && limit == 0 {
                return None;
            }
            if step.mode == MODE_ALL && workspace.relations[step.other as usize].delta_hi == 0 {
                return None;
            }
        }
        Some(Bounds {
            lo,
            hi,
            limit,
            limits,
            order,
            plan,
            resume,
        })
    }

    /// Run one step's kernel over delta rows `lo..hi` into `sink`, choosing
    /// the kernel as [`Demand::evaluate_into`] does. Returns the delta rows
    /// scanned and the candidates.
    fn dispatch<S: Sink>(
        &self,
        sink: &mut S,
        step: &Step,
        bounds: &Bounds,
        lo: u32,
        hi: u32,
    ) -> Result<(u64, u64), CapacityFull> {
        let limits = &bounds.limits;
        let limit = bounds.limit;
        let (scanned, produced) = if step.link_count > 1 {
            let (scanned, _, produced) = match (step.link_count, step.head_bitmap != 0) {
                (2, true) => self.run_nary_stop::<S, 3, true, false>(
                    sink,
                    step,
                    bounds.plan,
                    lo,
                    hi,
                    &bounds.order,
                    limits,
                    bounds.resume,
                ),
                (2, false) => self.run_nary_stop::<S, 3, false, false>(
                    sink,
                    step,
                    bounds.plan,
                    lo,
                    hi,
                    &bounds.order,
                    limits,
                    bounds.resume,
                ),
                (_, true) => self.run_nary_stop::<S, 4, true, false>(
                    sink,
                    step,
                    bounds.plan,
                    lo,
                    hi,
                    &bounds.order,
                    limits,
                    bounds.resume,
                ),
                (_, false) => self.run_nary_stop::<S, 4, false, false>(
                    sink,
                    step,
                    bounds.plan,
                    lo,
                    hi,
                    &bounds.order,
                    limits,
                    bounds.resume,
                ),
            }?;
            (scanned, produced)
        } else if Self::stop_of(step) != STOP_NONE {
            let (scanned, _, produced) = self.run_first::<S, false>(sink, step, lo, hi, limit)?;
            (scanned, produced)
        } else {
            let (scanned, _, produced) =
                match (step.kind, step.head_bitmap != 0) {
                    (KIND_UNARY, true) => {
                        self.run::<S, KIND_UNARY, true, false, false, false>(sink, step, lo, hi, 0)
                    }
                    (KIND_UNARY, false) => {
                        self.run::<S, KIND_UNARY, false, false, false, false>(sink, step, lo, hi, 0)
                    }
                    (KIND_RUN, true) => self
                        .run::<S, KIND_RUN, true, false, false, false>(sink, step, lo, hi, limit),
                    (KIND_RUN, false) => self
                        .run::<S, KIND_RUN, false, false, false, false>(sink, step, lo, hi, limit),
                    (KIND_RANKED, true) => self.run::<S, KIND_RANKED, true, false, false, false>(
                        sink, step, lo, hi, limit,
                    ),
                    (KIND_RANKED, false) => self.run::<S, KIND_RANKED, false, false, false, false>(
                        sink, step, lo, hi, limit,
                    ),
                    (KIND_CSR, true) => self
                        .run::<S, KIND_CSR, true, false, false, false>(sink, step, lo, hi, limit),
                    (KIND_CSR, false) => self
                        .run::<S, KIND_CSR, false, false, false, false>(sink, step, lo, hi, limit),
                    (KIND_SORTED, true) => self.run::<S, KIND_SORTED, true, false, false, false>(
                        sink, step, lo, hi, limit,
                    ),
                    (KIND_SORTED, false) => self.run::<S, KIND_SORTED, false, false, false, false>(
                        sink, step, lo, hi, limit,
                    ),
                    (KIND_CHAIN, true) => self
                        .run::<S, KIND_CHAIN, true, false, false, false>(sink, step, lo, hi, limit),
                    (KIND_CHAIN, false) => self.run::<S, KIND_CHAIN, false, false, false, false>(
                        sink, step, lo, hi, limit,
                    ),
                    (KIND_HASHED, true) if step.head_arity == 2 => {
                        self.run_hashed_bitmap_head2::<S, false>(sink, step, lo, hi, limit)
                    }
                    (_, true) => self.run::<S, KIND_HASHED, true, false, false, false>(
                        sink, step, lo, hi, limit,
                    ),
                    (_, false) => self.run::<S, KIND_HASHED, false, false, false, false>(
                        sink, step, lo, hi, limit,
                    ),
                }?;
            (scanned, produced)
        };
        Ok((scanned, produced))
    }

    /// The candidates of delta row `row` over the bucket positions
    /// `from..to` of a two-atom step's static index, in bucket order. Returns
    /// the candidates; the row's scan is counted by the caller, once.
    fn slice<S: Sink>(
        &self,
        sink: &mut S,
        step: &Step,
        bounds: &Bounds,
        row: u32,
        from: u32,
        to: u32,
    ) -> Result<u64, CapacityFull> {
        let limit = bounds.limit;
        match (step.kind, step.head_bitmap != 0) {
            (KIND_RUN, true) => {
                self.slice_kernel::<S, KIND_RUN, true>(sink, step, row, from, to, limit)
            }
            (KIND_RUN, false) => {
                self.slice_kernel::<S, KIND_RUN, false>(sink, step, row, from, to, limit)
            }
            (KIND_CSR, true) => {
                self.slice_kernel::<S, KIND_CSR, true>(sink, step, row, from, to, limit)
            }
            (KIND_CSR, false) => {
                self.slice_kernel::<S, KIND_CSR, false>(sink, step, row, from, to, limit)
            }
            (_, true) => {
                self.slice_kernel::<S, KIND_SORTED, true>(sink, step, row, from, to, limit)
            }
            (_, false) => {
                self.slice_kernel::<S, KIND_SORTED, false>(sink, step, row, from, to, limit)
            }
        }
    }

    /// One slice of one delta row's bucket: the loop of [`Demand::run`] for
    /// that row, over bucket positions `from..to` only. For `KIND_RUN` the
    /// positions are rows already clamped to the limit; for the other two
    /// they index the index's row array, which is ascending within a bucket,
    /// so the first row at the limit ends the slice as it ends the bucket.
    #[inline(always)]
    fn slice_kernel<S: Sink, const KIND: u8, const BITMAP: bool>(
        &self,
        sink: &mut S,
        step: &Step,
        r: u32,
        from: u32,
        to: u32,
        limit: u32,
    ) -> Result<u64, CapacityFull> {
        let Some(vars) = self.delta_vars(sink, step, r) else {
            return Ok(0);
        };
        let mut candidates = 0u64;
        if KIND == KIND_RUN {
            for row in from..to {
                candidates += self.join::<S, false, BITMAP, false>(sink, step, &vars, r, row)?;
            }
        } else {
            let index = &self.indexes[step.index as usize];
            for &row in &index.rows[from as usize..to as usize] {
                if row >= limit {
                    break;
                }
                candidates += self.join::<S, false, BITMAP, false>(sink, step, &vars, r, row)?;
            }
        }
        Ok(candidates)
    }

    /// The variables delta row `r` binds, or `None` when a constant or a
    /// repeated variable of the delta atom rejects it.
    #[inline(always)]
    fn delta_vars<S: Sink>(&self, sink: &S, step: &Step, r: u32) -> Option<[u32; MAX_VARIABLES]> {
        let tuple = self.read(sink, step.delta, r);
        let mut vars = [0u32; MAX_VARIABLES];
        let mut bound = true;
        for (column, op) in step
            .delta_ops
            .iter()
            .enumerate()
            .take(usize::from(step.delta_arity))
        {
            let value = tuple[column];
            match op.kind {
                OP_CONST => bound &= value == op.value,
                OP_BIND => vars[op.value as usize] = value,
                _ => bound &= vars[op.value as usize] == value,
            }
        }
        bound.then_some(vars)
    }

    /// The bucket positions of delta row `r` in a two-atom step's static
    /// index: rows clamped to the limit for `KIND_RUN`, positions of the
    /// index's row array for the other two.
    fn bucket_positions(
        &self,
        workspace: &DemandWorkspace,
        step: &Step,
        bounds: &Bounds,
        r: u32,
    ) -> (u32, u32) {
        let Some(vars) = self.delta_vars(workspace, step, r) else {
            return (0, 0);
        };
        let mut key = 0u64;
        for op in &step.other_ops {
            match op.kind {
                OP_CONST => key = key * u64::from(self.domain) + u64::from(op.value),
                OP_KEY => key = key * u64::from(self.domain) + u64::from(vars[op.value as usize]),
                _ => {}
            }
        }
        let index = &self.indexes[step.index as usize];
        match step.kind {
            KIND_RUN => {
                let start = index.offsets[key as usize];
                (
                    start,
                    index.offsets[key as usize + 1].min(bounds.limit).max(start),
                )
            }
            KIND_CSR => index.static_bucket::<KIND_CSR>(key),
            KIND_RANKED => index.static_bucket::<KIND_RANKED>(key),
            _ => index.static_bucket::<KIND_SORTED>(key),
        }
    }

    /// One step over its whole delta, in waves on the pool. `BITMAP` is the
    /// head relation's membership kind. Returns the delta rows scanned and the
    /// candidates, which are the one-thread kernel's.
    #[allow(clippy::too_many_arguments)]
    fn parallel_step<const BITMAP: bool>(
        &self,
        workspace: &mut DemandWorkspace,
        exchange: &mut Exchange,
        pool: &Pool<'_>,
        s: usize,
        step: &Step,
        bounds: &Bounds,
        partition: Partition,
    ) -> Result<(u64, u64), CapacityFull> {
        let body = usize::from(step.link_count) + 1;
        let arity = usize::from(step.head_arity);
        let stride = arity + body;
        let words = exchange.words;
        let positions = exchange.positions;
        let cap = (words / stride) as u32;
        let sliceable = step.link_count == 1
            && matches!(step.kind, KIND_RUN | KIND_CSR | KIND_SORTED | KIND_RANKED)
            && Self::stop_of(step) == STOP_NONE;
        let big = if sliceable {
            SLICE_SLOTS * cap
        } else {
            u32::MAX
        };
        let Exchange {
            slots,
            entries,
            order,
            link,
            row_of,
            survivors,
            edges,
            survivor_stride,
            filled,
            outcomes,
            items,
            next_items,
            todo,
            batch,
            free,
            rates,
            ..
        } = exchange;
        let slots = *slots;
        let survivor_stride = *survivor_stride;
        let entries = as_atomic(entries);
        let order = as_atomic(order);
        let link = as_atomic(link);
        let row_of = as_atomic(row_of);
        let survivors = as_atomic(survivors);
        let filled = &**filled;
        let outcomes = &**outcomes;
        items.clear();
        items.push(Item {
            unit: Unit::range(bounds.lo, bounds.hi),
            slot: NONE,
            state: PENDING,
        });
        free.clear();
        free.extend((0..slots as u32).rev());
        let mut probes = 0u64;
        let mut candidates = 0u64;
        while !items.is_empty() {
            // A unit produced behind one that is not waits in its slots. Keep
            // a quarter of the slots free for the units at the front by
            // releasing the last waiting ones, whose work is done again.
            if items.first().is_some_and(|item| item.state != PRODUCED) {
                while free.len() < slots / 4 {
                    let Some(at) = items.iter().rposition(|item| item.state == PRODUCED) else {
                        break;
                    };
                    let mut slot = items[at].slot;
                    while slot != NONE {
                        free.push(slot);
                        slot = filled[slot as usize].with(|filled| filled.next);
                    }
                    items[at].slot = NONE;
                    items[at].state = PENDING;
                }
            }
            // A wave: cut the pending units at the front into jobs and
            // produce them. Each job can leave two more units behind it, so
            // the jobs are cut to what the order still holds.
            let mut jobs = (2 * pool.threads()).min(free.len() / 2).max(1);
            if items.len() + 3 * jobs + 4 > items.capacity() {
                jobs = 1;
            }
            Self::assign(items, next_items, todo, jobs, rates[s], cap);
            if !todo.is_empty() {
                let todo = &**todo;
                let free = &**free;
                let workspace: &DemandWorkspace = workspace;
                pool.run(todo.len(), &|_, job| {
                    let unit = todo[job];
                    let mut sink = Produce {
                        workspace,
                        entries,
                        filled,
                        free: &free
                            [free.len() * job / todo.len()..free.len() * (job + 1) / todo.len()],
                        claimed: 0,
                        _claim_pad: 0,
                        words,
                        stride,
                        arity,
                        cap,
                        big,
                        slot: NONE,
                        base: 0,
                        len: 0,
                        row: unit.row,
                        row_slot: NONE,
                        row_len: 0,
                        stop: DONE,
                        _pad: [0; 3],
                    };
                    let Some(first) = sink.claim() else {
                        outcomes[job].with(|outcome| {
                            *outcome = Outcome {
                                first: NONE,
                                end: unit.row,
                                claimed: 0,
                                stop: FULL,
                                _pad: [0; 3],
                            }
                        });
                        return;
                    };
                    sink.open(first);
                    sink.row_slot = first;
                    let result = if unit.kind == RANGE {
                        self.dispatch(&mut sink, step, bounds, unit.row, unit.end)
                            .map(|_| ())
                    } else {
                        self.slice(&mut sink, step, bounds, unit.row, unit.from, unit.to)
                            .map(|_| ())
                    };
                    let end = match result {
                        Ok(()) => unit.end,
                        Err(_) => {
                            sink.roll_back();
                            sink.row
                        }
                    };
                    let len = sink.len;
                    filled[sink.slot as usize].with(|filled| filled.entries = len);
                    let mut slot = first;
                    while slot != NONE {
                        let slot_words = &entries[slot as usize * words..][..words];
                        let slot_positions = &order[slot as usize * positions..][..positions];
                        slot = filled[slot as usize].with(|filled| {
                            sort::<BITMAP>(&partition, slot_words, stride, slot_positions, filled);
                            filled.next
                        });
                    }
                    outcomes[job].with(|outcome| {
                        *outcome = Outcome {
                            first,
                            end,
                            claimed: sink.claimed,
                            stop: sink.stop,
                            _pad: [0; 3],
                        }
                    });
                });
            }
            if !todo.is_empty() {
                let available = free.len();
                let mut remaining = 0;
                for (job, outcome) in outcomes.iter().enumerate().take(todo.len()) {
                    let claimed = outcome.with(|outcome| outcome.claimed as usize);
                    let start = available * job / todo.len();
                    let end = available * (job + 1) / todo.len() - claimed;
                    for at in start..end {
                        free[remaining] = free[at];
                        remaining += 1;
                    }
                }
                free.truncate(remaining);
            }
            // Read what each job produced: a range that stopped early leaves
            // its rest, and a row with a large bucket becomes slices.
            next_items.clear();
            for (at, item) in items.iter().enumerate() {
                if item.state != ASSIGNED {
                    next_items.push(*item);
                    continue;
                }
                let outcome = outcomes[item.slot as usize].with(|outcome| *outcome);
                let unit = item.unit;
                let progress =
                    outcome.stop == DONE || (unit.kind == RANGE && outcome.end > unit.row);
                if progress {
                    let produced = if outcome.stop == DONE {
                        unit
                    } else {
                        Unit::range(unit.row, outcome.end)
                    };
                    next_items.push(Item {
                        unit: produced,
                        slot: outcome.first,
                        state: PRODUCED,
                    });
                } else {
                    let mut slot = outcome.first;
                    while slot != NONE {
                        free.push(slot);
                        slot = filled[slot as usize].with(|filled| filled.next);
                    }
                }
                if outcome.stop == DONE {
                    continue;
                }
                let stopped = outcome.end;
                if outcome.stop == BIG {
                    // The row is scanned once, here; its slices only join.
                    probes += 1;
                    let (from, to) = self.bucket_positions(workspace, step, bounds, stopped);
                    if from < to {
                        next_items.push(Item {
                            unit: Unit::slice(stopped, from, to),
                            slot: NONE,
                            state: PENDING,
                        });
                    }
                    if stopped + 1 < unit.end {
                        next_items.push(Item {
                            unit: Unit::range(stopped + 1, unit.end),
                            slot: NONE,
                            state: PENDING,
                        });
                    }
                } else if !progress && at == 0 {
                    next_items.push(Item {
                        unit,
                        slot: NONE,
                        state: STUCK,
                    });
                } else {
                    next_items.push(Item {
                        unit: if unit.kind == RANGE {
                            Unit::range(stopped, unit.end)
                        } else {
                            unit
                        },
                        slot: NONE,
                        state: PENDING,
                    });
                }
            }
            std::mem::swap(items, next_items);
            // Commit the produced units at the front, in order.
            let ready = items
                .iter()
                .take_while(|item| item.state == PRODUCED)
                .count();
            if ready == 0 {
                if items.first().is_some_and(|item| item.state == STUCK) {
                    let unit = items[0].unit;
                    if unit.kind == SLICE {
                        candidates +=
                            self.slice(workspace, step, bounds, unit.row, unit.from, unit.to)?;
                        items.remove(0);
                        continue;
                    }
                    let (scanned, produced) =
                        self.dispatch(workspace, step, bounds, unit.row, unit.row + 1)?;
                    probes += scanned;
                    candidates += produced;
                    if unit.row + 1 < unit.end {
                        items[0] = Item {
                            unit: Unit::range(unit.row + 1, unit.end),
                            slot: NONE,
                            state: PENDING,
                        };
                    } else {
                        items.remove(0);
                    }
                }
                continue;
            }
            batch.clear();
            let mut total = 0u64;
            let mut produced_candidates = 0u64;
            let mut produced_probes = 0u64;
            for item in &items[..ready] {
                let unit = item.unit;
                let mut entries_of_unit = 0u64;
                let mut slot = item.slot;
                while slot != NONE {
                    let share = filled[slot as usize].with(|filled| *filled);
                    entries_of_unit += u64::from(share.entries);
                    if share.entries > 0 {
                        batch.push(Batch {
                            slot,
                            entries: share.entries,
                            starts: share.starts,
                            ends: share.ends,
                        });
                    }
                    slot = share.next;
                }
                total += entries_of_unit;
                produced_candidates += entries_of_unit;
                if unit.kind == RANGE {
                    produced_probes += u64::from(unit.end - unit.row);
                    let rate = &mut rates[s];
                    rate.0 += u64::from(unit.end - unit.row);
                    rate.1 += entries_of_unit;
                }
            }
            let state = &workspace.relations[step.head as usize];
            if total > u64::from(state.capacity - state.len) {
                // The batch might not fit: the one-thread kernel runs it and
                // refuses where it would have.
                for item in &items[..ready] {
                    let unit = item.unit;
                    if unit.kind == RANGE {
                        let (scanned, produced) =
                            self.dispatch(workspace, step, bounds, unit.row, unit.end)?;
                        probes += scanned;
                        candidates += produced;
                    } else {
                        candidates +=
                            self.slice(workspace, step, bounds, unit.row, unit.from, unit.to)?;
                    }
                }
            } else {
                probes += produced_probes;
                candidates += produced_candidates;
                let views = Views {
                    entries,
                    order,
                    link,
                    row_of,
                    survivors,
                    edges: as_atomic(edges),
                    survivor_stride,
                    words,
                    positions,
                    stride,
                    batch,
                };
                self.commit::<BITMAP>(workspace, pool, step, &partition, &views);
            }
            for item in items.drain(..ready) {
                let mut slot = item.slot;
                while slot != NONE {
                    free.push(slot);
                    slot = filled[slot as usize].with(|filled| filled.next);
                }
            }
        }
        Ok((probes, candidates))
    }

    /// Cut the pending units at the front of `items` into at most `jobs`
    /// jobs, listed in `todo` in the step's order: a range into pieces of
    /// about one slot of candidates at the rate seen so far, a slice into
    /// equal parts.
    fn assign(
        items: &mut Vec<Item>,
        next: &mut Vec<Item>,
        todo: &mut Vec<Unit>,
        jobs: usize,
        rate: (u64, u64),
        cap: u32,
    ) {
        todo.clear();
        next.clear();
        let per_unit = (u64::from(cap) * (rate.0 + 64) / (rate.1 + 64)).clamp(1, 1 << 22) as u32;
        for item in items.iter() {
            if item.state != PENDING || todo.len() == jobs {
                next.push(*item);
                continue;
            }
            let unit = item.unit;
            let open = jobs - todo.len();
            let (start, stop, piece) = if unit.kind == RANGE {
                let even = (unit.end - unit.row).div_ceil(open as u32);
                (unit.row, unit.end, per_unit.min(even).max(1))
            } else {
                let even = (unit.to - unit.from).div_ceil(open as u32);
                (unit.from, unit.to, even.max(MIN_SLICE).min(cap).max(1))
            };
            let mut from = start;
            while from < stop && todo.len() < jobs {
                let to = stop.min(from + piece);
                let job = if unit.kind == RANGE {
                    Unit::range(from, to)
                } else {
                    Unit::slice(unit.row, from, to)
                };
                next.push(Item {
                    unit: job,
                    slot: todo.len() as u32,
                    state: ASSIGNED,
                });
                todo.push(job);
                from = to;
            }
            if from < stop {
                next.push(Item {
                    unit: if unit.kind == RANGE {
                        Unit::range(from, stop)
                    } else {
                        Unit::slice(unit.row, from, stop)
                    },
                    slot: NONE,
                    state: PENDING,
                });
            }
        }
        std::mem::swap(items, next);
    }

    /// Deduplicate, number, place and link one batch whose candidates fit the
    /// head relation's free rows.
    fn commit<const BITMAP: bool>(
        &self,
        workspace: &mut DemandWorkspace,
        pool: &Pool<'_>,
        step: &Step,
        partition: &Partition,
        views: &Views<'_>,
    ) {
        let head = step.head as usize;
        let plan = &self.relations[head];
        let parts = partition.parts;
        let DemandWorkspace {
            relations, derived, ..
        } = workspace;
        let state = &mut relations[head];
        // Deduplicate, partition by partition.
        {
            let RelationState {
                rows,
                bits,
                member_head,
                member_next,
                ..
            } = state;
            if BITMAP {
                let bits = as_atomic64(bits);
                pool.run(parts, &|_, q| dedup_bitmap(q, partition, views, bits));
            } else {
                let heads = as_atomic(member_head);
                let rows: &[u32] = rows;
                let next: &[u32] = member_next;
                pool.run(parts, &|_, q| {
                    dedup_hashed(q, partition, views, heads, rows, next);
                });
            }
        }
        // Number: each slot's first row, in unit order.
        let batch = views.batch;
        let first = state.len;
        let mut bases = [0u32; MAX_SLOTS];
        let mut base = first;
        for (b, slot_base) in bases.iter_mut().enumerate().take(batch.len()) {
            *slot_base = base;
            for q in 0..parts {
                base += views.survivors[q * views.survivor_stride + b].load(Relaxed);
            }
        }
        let added = base - first;
        // Place each slot's survivors in its own row range.
        {
            let width = usize::from(plan.premise_width);
            let body = usize::from(step.link_count) + 1;
            let RelationState { rows, premises, .. } = state;
            let columns = Columns {
                rows: as_atomic(rows),
                premises: as_atomic(premises),
                width,
                body,
            };
            let bases = &bases;
            pool.run(batch.len(), &|_, b| {
                let end = if b + 1 < batch.len() {
                    bases[b + 1]
                } else {
                    base
                };
                let edges = &views.edges[b * EDGE_WORDS..][..EDGE_WORDS];
                place::<BITMAP>(&batch[b], bases[b], end, partition, views, &columns, edges);
            });
            for b in 0..batch.len() {
                let edges = &views.edges[b * EDGE_WORDS..][..EDGE_WORDS];
                for at in 0..edges[0].load(Relaxed) as usize {
                    let edge = EdgeRow::load(edges, at);
                    let tuple = load_tuple(views.entries, edge.entry as usize, partition.arity);
                    write_row(
                        edge.row as usize,
                        edge.entry as usize,
                        &tuple,
                        partition.arity,
                        views,
                        &columns,
                    );
                }
            }
        }
        // Link the hashed membership's new rows.
        if !BITMAP {
            let RelationState {
                member_head,
                member_next,
                ..
            } = state;
            let heads = as_atomic(member_head);
            let next = as_atomic(member_next);
            let slots = batch.len();
            pool.run(slots + parts, &|_, job| {
                if job < slots {
                    let end = if job + 1 < slots {
                        bases[job + 1]
                    } else {
                        base
                    };
                    link_rows(
                        &batch[job],
                        parts,
                        views,
                        next,
                        bases[job].next_multiple_of(LANE as u32),
                        end / LANE as u32 * LANE as u32,
                    );
                } else {
                    link_heads(job - slots, partition, views, heads);
                }
            });
            for b in 0..slots {
                let edges = &views.edges[b * EDGE_WORDS..][..EDGE_WORDS];
                for at in 0..edges[0].load(Relaxed) as usize {
                    let edge = EdgeRow::load(edges, at);
                    let target = resolved_link(edge.position as usize, views);
                    next[edge.row as usize].store(target, Relaxed);
                }
            }
        }
        state.len += added;
        *derived += added;
    }

    /// The partitioned commit, exposed to the allocation test.
    #[cfg(test)]
    pub(super) fn evaluate_in_pool(
        &self,
        workspace: &mut DemandWorkspace,
        exchange: &mut Exchange,
        pool: &Pool<'_>,
    ) -> Result<Evaluation, Error> {
        self.evaluate_pooled(workspace, exchange, pool)
            .map_err(|failure| public_refusal(workspace, failure))
    }
}

/// The exchange's arrays as a batch's phases share them.
struct Views<'a> {
    entries: &'a [AtomicU32],
    order: &'a [AtomicU32],
    link: &'a [AtomicU32],
    row_of: &'a [AtomicU32],
    survivors: &'a [AtomicU32],
    edges: &'a [AtomicU32],
    survivor_stride: usize,
    words: usize,
    positions: usize,
    stride: usize,
    batch: &'a [Batch],
}

/// The head relation's columns as the placing phase writes them.
struct Columns<'a> {
    rows: &'a [AtomicU32],
    premises: &'a [AtomicU32],
    width: usize,
    body: usize,
}

/// Sort a filled slot's candidates by partition, stably, into `positions`,
/// each partition's segment starting on a cache line.
fn sort<const BITMAP: bool>(
    partition: &Partition,
    words: &[AtomicU32],
    stride: usize,
    positions: &[AtomicU32],
    filled: &mut Filled,
) {
    let entries = filled.entries as usize;
    let mut counts = [0u32; MAX_PARTS];
    for i in 0..entries {
        let tuple = load_tuple(words, i * stride, partition.arity);
        counts[partition.of::<BITMAP>(partition.key(&tuple)) & (MAX_PARTS - 1)] += 1;
    }
    let mut at = 0u32;
    for (q, &count) in counts.iter().enumerate() {
        filled.starts[q] = at;
        filled.ends[q] = at + count;
        at = (at + count).next_multiple_of(LANE as u32);
    }
    let mut cursor = filled.starts;
    for i in 0..entries {
        let tuple = load_tuple(words, i * stride, partition.arity);
        let q = partition.of::<BITMAP>(partition.key(&tuple)) & (MAX_PARTS - 1);
        positions[cursor[q] as usize].store(i as u32, Relaxed);
        cursor[q] += 1;
    }
}

/// The candidates of partition `q` of a batch, in unit order, each with its
/// position and its key, read [`AHEAD`] candidates before `visit` sees it so
/// that `ahead` can prefetch what the visit will touch. `visit` says whether
/// the candidate survives, and `end` gets each slot's survivors.
#[inline(always)]
fn walk(
    q: usize,
    partition: &Partition,
    views: &Views<'_>,
    ahead: impl Fn(u64),
    mut visit: impl FnMut(usize, &[u32; MAX_ARITY], u64) -> bool,
    mut end: impl FnMut(usize, u32),
) {
    for (b, slot) in views.batch.iter().enumerate() {
        let mut kept = 0u32;
        let words = slot.slot as usize * views.words;
        let positions = slot.slot as usize * views.positions;
        let lo = slot.starts[q] as usize;
        let count = slot.ends[q] as usize - lo;
        let read = |k: usize| {
            let i = views.order[positions + lo + k].load(Relaxed) as usize;
            let tuple = load_tuple(views.entries, words + i * views.stride, partition.arity);
            (tuple, partition.key(&tuple))
        };
        let mut ring = [([0u32; MAX_ARITY], 0u64); AHEAD];
        for (k, entry) in ring.iter_mut().enumerate().take(count) {
            *entry = read(k);
            ahead(entry.1);
        }
        for k in 0..count {
            let (tuple, key) = ring[k % AHEAD];
            if k + AHEAD < count {
                let next = read(k + AHEAD);
                ahead(next.1);
                ring[k % AHEAD] = next;
            }
            kept += u32::from(visit(positions + lo + k, &tuple, key));
        }
        end(b, kept);
    }
}

/// Deduplicate partition `q` of a batch against a membership bitmap: the
/// first candidate of a tuple in unit order sets its bit and survives.
fn dedup_bitmap(q: usize, partition: &Partition, views: &Views<'_>, bits: &[AtomicU64]) {
    walk(
        q,
        partition,
        views,
        |key| prefetch(&bits[(key >> 6) as usize]),
        |at, _, key| {
            let word = &bits[(key >> 6) as usize];
            let bit = 1u64 << (key & 63);
            let value = word.load(Relaxed);
            if value & bit != 0 {
                views.link[at].store(DUP, Relaxed);
                false
            } else {
                word.store(value | bit, Relaxed);
                views.link[at].store(0, Relaxed);
                true
            }
        },
        |b, kept| views.survivors[q * views.survivor_stride + b].store(kept, Relaxed),
    );
}

/// Deduplicate partition `q` of a batch against a hashed membership: walk the
/// tuple's chain, whose links are rows of earlier batches or tagged positions
/// of this one, and push a new tuple's position onto its bucket.
fn dedup_hashed(
    q: usize,
    partition: &Partition,
    views: &Views<'_>,
    heads: &[AtomicU32],
    rows: &[u32],
    next: &[u32],
) {
    let arity = partition.arity;
    walk(
        q,
        partition,
        views,
        |key| prefetch(&heads[scatter(key, partition.slot_mask)]),
        |at, tuple, key| {
            let bucket = &heads[scatter(key, partition.slot_mask)];
            let first = bucket.load(Relaxed);
            let mut probe = first;
            let mut found = false;
            while probe != 0 {
                let mut same = true;
                if probe & TAG != 0 {
                    let g = (probe & !TAG) as usize;
                    let j = views.order[g].load(Relaxed) as usize;
                    let other = load_tuple(
                        views.entries,
                        g / views.positions * views.words + j * views.stride,
                        arity,
                    );
                    for column in 0..MAX_ARITY {
                        if column < arity {
                            same &= other[column] == tuple[column];
                        }
                    }
                    probe = views.link[g].load(Relaxed);
                } else {
                    let row = probe as usize - 1;
                    for column in 0..MAX_ARITY {
                        if column < arity {
                            same &= rows[row * arity + column] == tuple[column];
                        }
                    }
                    probe = next[row];
                }
                if same {
                    found = true;
                    break;
                }
            }
            if found {
                views.link[at].store(DUP, Relaxed);
            } else {
                views.link[at].store(first, Relaxed);
                bucket.store(TAG | at as u32, Relaxed);
            }
            !found
        },
        |b, kept| views.survivors[q * views.survivor_stride + b].store(kept, Relaxed),
    );
}

/// Write one slot's aligned interior and record at most thirty boundary rows.
#[allow(clippy::too_many_arguments)]
fn place<const BITMAP: bool>(
    slot: &Batch,
    base: u32,
    end: u32,
    partition: &Partition,
    views: &Views<'_>,
    columns: &Columns<'_>,
    edges: &[AtomicU32],
) {
    let mut cursor = slot.starts;
    let mut candidate = 0;
    let mut row = base;
    let mut count = 0;
    place_until::<BITMAP, true>(
        slot,
        base.next_multiple_of(LANE as u32).min(end),
        partition,
        views,
        columns,
        edges,
        &mut cursor,
        &mut candidate,
        &mut row,
        &mut count,
    );
    place_until::<BITMAP, false>(
        slot,
        end / LANE as u32 * LANE as u32,
        partition,
        views,
        columns,
        edges,
        &mut cursor,
        &mut candidate,
        &mut row,
        &mut count,
    );
    place_until::<BITMAP, true>(
        slot,
        end,
        partition,
        views,
        columns,
        edges,
        &mut cursor,
        &mut candidate,
        &mut row,
        &mut count,
    );
    debug_assert_eq!(row, end);
    edges[0].store(count as u32, Relaxed);
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn place_until<const BITMAP: bool, const EDGE: bool>(
    slot: &Batch,
    stop: u32,
    partition: &Partition,
    views: &Views<'_>,
    columns: &Columns<'_>,
    edges: &[AtomicU32],
    cursor: &mut [u32; MAX_PARTS],
    candidate: &mut u32,
    row: &mut u32,
    count: &mut usize,
) {
    let arity = partition.arity;
    let words = slot.slot as usize * views.words;
    let positions = slot.slot as usize * views.positions;
    // Joined survivor counts guarantee an unconsumed survivor before stop.
    // Candidate accesses remain checked even if that invariant is broken.
    while *row < stop {
        let entry = words + *candidate as usize * views.stride;
        *candidate += 1;
        let tuple = load_tuple(views.entries, entry, arity);
        let q = partition.of::<BITMAP>(partition.key(&tuple)) & (MAX_PARTS - 1);
        let at = positions + cursor[q] as usize;
        cursor[q] += 1;
        if views.link[at].load(Relaxed) == DUP {
            continue;
        }
        if EDGE {
            EdgeRow {
                row: *row,
                entry: entry as u32,
                position: at as u32,
                _pad: 0,
            }
            .store(edges, *count);
            *count += 1;
        } else {
            write_row(*row as usize, entry, &tuple, arity, views, columns);
        }
        if !BITMAP {
            views.row_of[at].store(*row, Relaxed);
        }
        *row += 1;
    }
    debug_assert!(*candidate <= slot.entries);
}

#[inline(always)]
fn write_row(
    row: usize,
    entry: usize,
    tuple: &[u32; MAX_ARITY],
    arity: usize,
    views: &Views<'_>,
    columns: &Columns<'_>,
) {
    for (column, &value) in tuple.iter().enumerate() {
        if column < arity {
            columns.rows[row * arity + column].store(value, Relaxed);
        }
    }
    for premise in 0..MAX_BODY {
        if premise < columns.body {
            let value = views.entries[entry + arity + premise].load(Relaxed);
            columns.premises[row * columns.width + premise].store(value, Relaxed);
        }
    }
}

#[inline(always)]
fn resolved_link(at: usize, views: &Views<'_>) -> u32 {
    let link = views.link[at].load(Relaxed);
    if link & TAG != 0 {
        views.row_of[(link & !TAG) as usize].load(Relaxed) + 1
    } else {
        link
    }
}

/// Link only complete sixteen-row interiors; boundary links are controller-owned.
fn link_rows(slot: &Batch, parts: usize, views: &Views<'_>, next: &[AtomicU32], lo: u32, hi: u32) {
    let positions = slot.slot as usize * views.positions;
    for q in 0..parts {
        for p in slot.starts[q]..slot.ends[q] {
            let at = positions + p as usize;
            if views.link[at].load(Relaxed) == DUP {
                continue;
            }
            let row = views.row_of[at].load(Relaxed);
            if row >= lo && row < hi {
                next[row as usize].store(resolved_link(at, views), Relaxed);
            }
        }
    }
}

/// Resolve the tagged bucket heads of partition `q` to rows.
fn link_heads(q: usize, partition: &Partition, views: &Views<'_>, heads: &[AtomicU32]) {
    walk(
        q,
        partition,
        views,
        |key| prefetch(&heads[scatter(key, partition.slot_mask)]),
        |at, _, key| {
            if views.link[at].load(Relaxed) != DUP {
                let bucket = &heads[scatter(key, partition.slot_mask)];
                if bucket.load(Relaxed) == TAG | at as u32 {
                    bucket.store(views.row_of[at].load(Relaxed) + 1, Relaxed);
                }
            }
            false
        },
        |_, _| {},
    );
}

#[cfg(test)]
mod tests;
