use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use ergodis_sat::outcome::{Refusal, Resource};

use rustc_hash::{FxHashMap, FxHasher};
use thiserror::Error;

// Dominance hook: certified dominance pruning lives in its own module.
use crate::scheduler_dominance::{
    certified_pareto_keep_charged, dominance_witness_bytes, replay_dominance_witnesses,
    DominanceCounters, DominanceLayout, DominanceMode, DominanceReplayError, DominanceStorage,
    DominanceWitness, FrontierState, DOMINANCE_WITNESS_CAPACITY,
};

use crate::scheduler_bound::{
    replay_bound_witnesses, BoundChoice, BoundError, BoundReplayError, BoundWitness, SuffixBound,
    BOUND_WITNESS_LOAD_CAPACITY, DUAL_DENOMINATOR, MAX_BOUND_DEMANDS, MAX_BOUND_RESOURCES,
};

#[cfg(feature = "parallel")]
use rayon::prelude::*;

const NONE: u32 = u32::MAX;
const MAX_DENSE_LATTICE_STATES: usize = 1 << 24;
/// Largest number of distinct demand families for which the counted-type
/// reduction is attempted.
const COUNTED_TYPE_MAX_KINDS: usize = 64;
/// Average repetition per distinct family below which the counted-type
/// reduction does not pay for its dynamic program.
const COUNTED_TYPE_MIN_REPETITION: usize = 4;
/// States of the counted-type scan between work charges.
const COUNTED_SCAN_BLOCK: usize = 1 << 12;
/// Count-bound deletion records presized per job of a problem.
const COUNT_BOUND_RECORDS_PER_JOB: usize = 1 << 10;
/// Most option-coordinate products, times iterations, that fitting a count
/// bound may spend.
pub const COUNT_BOUND_FIT_WORK: u64 = 1 << 24;
const COUNT_BOUND_MIN_ITERATIONS: u64 = 16;
const COUNT_BOUND_MAX_ITERATIONS: u64 = 1024;
/// States the dense backend may visit for each unit of fitting work spent on
/// a bound that could spare it the search.
const COUNT_BOUND_DENSE_SHARE: u64 = 8;
/// Option-coordinate products that completing the partial plans of a stopped
/// search may take.
const STOP_FILL_WORK: usize = 1 << 22;
/// Layers of a stopped search whose partial plans are completed, whatever
/// the work.
const STOP_FILL_LEAST: usize = 8;
const MAX_GRADED_SHELL_TABLE_CELLS: usize = 1 << 22;
const DENSE_DOMINANCE_WORK_MARGIN: usize = 4;
const DENSE_REACHABLE_BOUND_MARGIN: usize = 4;
const DENSE_ANTICHAIN_OCCUPANCY_DENOMINATOR: usize = 128;
const DENSE_GRADED_NARROW_OCCUPANCY_DENOMINATOR: usize = 4096;
#[cfg(feature = "parallel")]
const PARALLEL_PARETO_WORK: usize = 1 << 16;
/// Comparisons of a parallel all-pairs pruning block between work charges.
#[cfg(feature = "parallel")]
const PARALLEL_PARETO_CHARGE_BLOCK: usize = 1 << 22;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum SchedulerError {
    #[error("an option load vector has the wrong width")]
    WidthMismatch,
    #[error("a repair support names an unknown resource")]
    UnknownResource,
    #[error("scheduler input or state exceeds its compact representation")]
    TooLarge,
    #[error("positive grading weights do not certify a common positive option mass")]
    InvalidGrading,
    /// The search stopped at a [`ScheduleLimits`] bound before it finished.
    #[error("scheduler search stopped: {0}")]
    Refused(Refusal),
}

/// Work and wall-time limits for one scheduler solve.
///
/// Work is counted in transitions and pruning comparisons, and
/// [`WeightedParallelRepairResult::work`] counts the same work: every
/// transition the solve examines, including a counted-type scan that does not
/// certify before a general backend runs, and every comparison or lattice cell
/// the frontier's dominance pruning examines.
///
/// Both limits are checked after each block of work:
///
/// - a layer's transitions, charged before the layer runs;
/// - in the certified pruning scan, at least 2^14 comparisons, ending after
///   the state that reaches them, which can add up to 2^22 more;
/// - in the all-pairs scan, one state's comparisons, or in its parallel form
///   up to 2^22, which one block passes only when the frontier holds more
///   than 2^22 states;
/// - in the dense lattice pruning, one coordinate's pass of up to 2^24 cells;
/// - in the counted-type scan, 2^12 states.
///
/// A first-fit plan that [`WeightedRepairProblem::with_count_bound`] showed
/// optimal needs no search, so the adaptive solves return it under any limit.
///
/// The clock is read at the end of a block, at most once per 4096 units of
/// work. A stop can therefore pass the work limit by up to one block, and the
/// timeout by the time one block takes. A limit hit returns [`SchedulerError::Refused`] with
/// [`Resource::Work`] or [`Resource::WallTime`], never a partial answer; the
/// limited solves leave the best plan they found in the workspace, which
/// [`WeightedRepairWorkspace::plan_before_stop`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduleLimits {
    /// Work the search may do: transitions and pruning comparisons, as
    /// [`WeightedParallelRepairResult::work`] counts them.
    pub max_work: u64,
    /// Wall time the search may run, measured from the start of the solve.
    /// The clock is read after each block of work, as described above, so a
    /// stop can run past the limit by the time one block takes. A timeout
    /// too large to add to the current time sets no deadline. Leave it unset
    /// on `wasm32-unknown-unknown`, which has no clock: reading one panics.
    pub timeout: Option<Duration>,
}

impl ScheduleLimits {
    /// No work or wall-time bound.
    pub const UNLIMITED: Self = Self {
        max_work: u64::MAX,
        timeout: None,
    };
}

/// Outcome of the counted-type reduction.
enum CountedTypes {
    Solved(Box<WeightedParallelRepairResult>),
    /// The reduction did not apply or did not certify after examining
    /// `transitions`, which the general backend's count then includes.
    Declined {
        transitions: u64,
    },
}

/// Charged transitions between reads of the clock; a power of two.
pub(crate) const DEADLINE_STRIDE: u64 = 1 << 12;

/// Charges search work against [`ScheduleLimits`] between layers. The common
/// path is one add and one compare against `checkpoint`, the smallest charged
/// total at which the work limit or a clock read is due.
struct Governor {
    used: u64,
    checkpoint: u64,
    limit: u64,
    deadline: Option<Instant>,
    timeout_ms: u64,
    /// The best plan of a search stopped by a limit, set on the way out.
    best: Option<StoppedPlan>,
    /// The pass charging work now, so that tests see where a stop fell.
    #[cfg(test)]
    pass: WorkPass,
}

/// The passes that charge work to a [`Governor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkPass {
    Layer,
    CountedTypes,
    Certified,
    AllPairs,
    #[cfg_attr(not(feature = "parallel"), allow(dead_code))]
    ParallelAllPairs,
    DenseLattice,
    CountBound,
}

impl Governor {
    fn new(limits: ScheduleLimits) -> Self {
        let deadline = limits
            .timeout
            .and_then(|timeout| Instant::now().checked_add(timeout));
        let mut governor = Self {
            used: 0,
            checkpoint: 0,
            limit: limits.max_work,
            deadline,
            timeout_ms: limits.timeout.map_or(0, |timeout| {
                u64::try_from(timeout.as_nanos().div_ceil(1_000_000)).unwrap_or(u64::MAX)
            }),
            best: None,
            #[cfg(test)]
            pass: WorkPass::Layer,
        };
        governor.advance_checkpoint();
        governor
    }

    fn advance_checkpoint(&mut self) {
        let past_limit = self.limit.saturating_add(1);
        self.checkpoint = match self.deadline {
            Some(_) => past_limit.min(self.used.saturating_add(DEADLINE_STRIDE)),
            None => past_limit,
        };
    }

    /// Charge `transitions` of work. `OUTLINED` handles a reached checkpoint
    /// in a separate cold function; which choice keeps a kernel's loop
    /// registers intact is measured per kernel.
    #[inline]
    fn charge<const OUTLINED: bool>(&mut self, transitions: u64) -> Result<(), SchedulerError> {
        let used = self.used.saturating_add(transitions);
        if used >= self.checkpoint {
            return if OUTLINED {
                self.checkpoint_reached_outlined(used)
            } else {
                self.checkpoint_reached(used)
            };
        }
        self.used = used;
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn checkpoint_reached_outlined(&mut self, used: u64) -> Result<(), SchedulerError> {
        self.checkpoint_reached(used)
    }

    /// Count `used`; refuse past the work limit or the deadline, otherwise
    /// set the next checkpoint.
    #[inline]
    fn checkpoint_reached(&mut self, used: u64) -> Result<(), SchedulerError> {
        // A refused block is still counted, so a stopped plan's work
        // includes the block that crossed the limit.
        self.used = used;
        if used > self.limit {
            return Err(SchedulerError::Refused(Refusal::capacity(
                Resource::Work,
                self.limit,
            )));
        }
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return Err(SchedulerError::Refused(Refusal::capacity(
                Resource::WallTime,
                self.timeout_ms,
            )));
        }
        self.advance_checkpoint();
        Ok(())
    }

    /// Note that `pass` charges the work that follows. Only tests record it.
    #[inline(always)]
    fn enter(&mut self, pass: WorkPass) {
        #[cfg(test)]
        {
            self.pass = pass;
        }
        let _ = pass;
    }

    /// Charge one layer of `states` times `options` transitions.
    #[inline]
    fn charge_layer<const OUTLINED: bool>(
        &mut self,
        states: usize,
        options: u32,
    ) -> Result<(), SchedulerError> {
        self.charge::<OUTLINED>((states as u64).saturating_mul(u64::from(options)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeightedSchedulerBackend {
    SparsePareto,
    DenseLattice,
}

/// The dense kernel that can solve a problem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DenseRoute {
    /// Graded loads in one 64-bit word, addressed by the capacity box.
    Narrow,
    /// Graded loads in one 64-bit word, addressed by the graded shell.
    Shell,
    /// The general kernel over the capacity box, with the feasibility test in
    /// 64 bits.
    General,
    /// The general kernel over the capacity box, with loads that need more
    /// than 64 bits.
    Wide,
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// Exact witness that every compiled option has the same positive weighted load.
pub struct PositiveGradingCertificate {
    /// Strictly positive helper weights in capacity-coordinate order.
    pub weights: Box<[u32]>,
    /// Common dot product of `weights` with every compiled option load.
    pub option_mass: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct FamilyRecord {
    option_start: u32,
    option_len: u32,
}

impl FamilyRecord {
    fn options(self) -> std::ops::Range<u32> {
        self.option_start..self.option_start + self.option_len
    }
}

const _: () = assert!(std::mem::size_of::<FamilyRecord>() == 8);
const _: () = assert!(std::mem::align_of::<FamilyRecord>() == 4);

#[derive(Clone, Debug)]
enum OptionLoads {
    U8(Box<[u8]>),
    U16(Box<[u16]>),
    U32(Box<[u32]>),
}

impl OptionLoads {
    #[inline]
    fn get(&self, index: usize) -> u32 {
        match self {
            Self::U8(values) => u32::from(values[index]),
            Self::U16(values) => u32::from(values[index]),
            Self::U32(values) => values[index],
        }
    }
}

enum OptionLoadsBuilder {
    U8(Vec<u8>),
    U16(Vec<u16>),
    U32(Vec<u32>),
}

impl OptionLoadsBuilder {
    fn new(capacities: &[u32], narrow: bool) -> Self {
        if !narrow {
            return Self::U32(Vec::new());
        }
        let maximum = capacities.iter().copied().max().unwrap_or(0);
        if u8::try_from(maximum).is_ok() {
            Self::U8(Vec::new())
        } else if u16::try_from(maximum).is_ok() {
            Self::U16(Vec::new())
        } else {
            Self::U32(Vec::new())
        }
    }

    fn extend(&mut self, loads: &[u32]) {
        match self {
            Self::U8(values) => values.extend(loads.iter().map(|&load| load as u8)),
            Self::U16(values) => values.extend(loads.iter().map(|&load| load as u16)),
            Self::U32(values) => values.extend_from_slice(loads),
        }
    }

    fn finish(self) -> OptionLoads {
        match self {
            Self::U8(values) => OptionLoads::U8(values.into_boxed_slice()),
            Self::U16(values) => OptionLoads::U16(values.into_boxed_slice()),
            Self::U32(values) => OptionLoads::U32(values.into_boxed_slice()),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct ScheduleState {
    load_start: u32,
    witness: u32,
    repairs: u32,
    aux: u32,
}

const _: () = assert!(std::mem::size_of::<ScheduleState>() == 16);
const _: () = assert!(std::mem::align_of::<ScheduleState>() == 4);

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct GradedDenseState {
    packed_loads: u64,
    witness: u32,
    key_repairs: u32,
}

impl GradedDenseState {
    fn key(self) -> u32 {
        self.key_repairs & GRADED_KEY_MASK
    }

    fn repairs(self) -> u32 {
        self.key_repairs >> 24
    }
}

const _: () = assert!(std::mem::size_of::<GradedDenseState>() == 16);
const _: () = assert!(std::mem::align_of::<GradedDenseState>() == 8);

const GRADED_KEY_MASK: u32 = (1 << 24) - 1;
const GRADED_PARENT_NONE: u32 = GRADED_KEY_MASK;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct GradedWitnessNode {
    parent: u32,
    option: u32,
}

const _: () = assert!(std::mem::size_of::<GradedWitnessNode>() == 8);
const _: () = assert!(std::mem::align_of::<GradedWitnessNode>() == 4);

#[derive(Clone, Debug)]
struct GradedShellLayout {
    mass_stride: u32,
    rank_prefixes: Box<[u64]>,
    depth_offsets: Box<[u32]>,
    state_space: u32,
}

impl GradedShellLayout {
    fn rank_packed(
        &self,
        packed_loads: u64,
        packed_shifts: &[u32],
        capacities: &[u32],
        grading: &PositiveGradingCertificate,
        repairs: usize,
    ) -> Result<u32, SchedulerError> {
        let target_mass = u64::try_from(repairs)
            .ok()
            .and_then(|depth| depth.checked_mul(grading.option_mass))
            .and_then(|mass| usize::try_from(mass).ok())
            .ok_or(SchedulerError::TooLarge)?;
        let mut remaining = target_mass;
        let mut rank = u64::from(
            *self
                .depth_offsets
                .get(repairs)
                .ok_or(SchedulerError::TooLarge)?,
        );
        for (coordinate, ((&shift, &capacity), &weight)) in packed_shifts
            .iter()
            .zip(capacities)
            .zip(grading.weights.iter())
            .enumerate()
        {
            let value_bits = (u64::from(capacity) + 1)
                .next_power_of_two()
                .trailing_zeros();
            let mask = (1u64 << value_bits) - 1;
            let load = ((packed_loads >> shift) & mask) as usize;
            let weight = weight as usize;
            let used = load.checked_mul(weight).ok_or(SchedulerError::TooLarge)?;
            if used > remaining {
                return Err(SchedulerError::TooLarge);
            }
            if load != 0 {
                let prefix_start = coordinate * self.mass_stride as usize;
                rank += self.rank_prefixes[prefix_start + remaining]
                    - self.rank_prefixes[prefix_start + remaining - used];
            }
            remaining -= used;
        }
        if remaining != 0 || rank >= u64::from(self.state_space) {
            return Err(SchedulerError::TooLarge);
        }
        u32::try_from(rank).map_err(|_| SchedulerError::TooLarge)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct ScheduleWitnessNode {
    parent: u32,
    demand: u32,
    option: u32,
    repairs: u32,
}

const _: () = assert!(std::mem::size_of::<ScheduleWitnessNode>() == 16);
const _: () = assert!(std::mem::align_of::<ScheduleWitnessNode>() == 4);

/// A node of the tree of partial plans that a search keeps: one choice, and
/// the node it was added to.
trait PlanNode {
    fn parent(&self) -> u32;
    fn option(&self) -> u32;
}

impl PlanNode for ScheduleWitnessNode {
    fn parent(&self) -> u32 {
        self.parent
    }

    fn option(&self) -> u32 {
        self.option
    }
}

impl PlanNode for GradedWitnessNode {
    fn parent(&self) -> u32 {
        self.parent
    }

    fn option(&self) -> u32 {
        self.option
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct MixedRadixState {
    key: u64,
    witness: u32,
    repairs: u32,
}

const _: () = assert!(std::mem::size_of::<MixedRadixState>() == 16);
const _: () = assert!(std::mem::align_of::<MixedRadixState>() == 8);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeightedRepairChoice {
    pub demand: u32,
    pub loads: Box<[u32]>,
}

#[derive(Clone, Debug)]
pub struct WeightedParallelRepairResult {
    pub assignment: Box<[WeightedRepairChoice]>,
    pub unmatched_demands: Box<[u32]>,
    pub total_loads: Box<[u64]>,
    /// Transitions the solve examined: each pair of a frontier state and an
    /// option of the next demand that the layered search, or a counted-type
    /// scan that did not certify, considered. Dominance pruning is not
    /// included; [`Self::pruning_work`] counts it, and [`Self::work`] adds the
    /// two.
    pub transitions_examined: u64,
    /// Comparisons and lattice cells the frontier's dominance pruning
    /// examined; see [`Self::work`].
    pub pruning_work: u64,
    pub peak_pareto_states: u32,
    /// Counters for certified dominance pruning, zero when the frontier
    /// used the legacy scan or needed no pruning.
    pub dominance: DominanceCounters,
    /// The lane layout the witness vectors are packed in.
    pub dominance_layout: Option<DominanceLayout>,
    /// One record per certified deletion.
    pub dominance_witnesses: Box<[DominanceWitness]>,
    /// Per-layer start offsets into `dominance_witnesses`.
    pub dominance_layer_starts: Box<[u32]>,
    /// The deletions count-bound pruning made, empty when it was off.
    pub count_bound: CountBoundCertificate,
}

/// The record of a sparse solve's count-bound pruning, which
/// [`WeightedRepairProblem::replay_count_bounds`] checks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CountBoundCertificate {
    /// The bound's multiplier numerators, one per resource, over
    /// `denominator`.
    pub multipliers: Box<[i64]>,
    /// [`DUAL_DENOMINATOR`] for a search. A first-fit plan shown optimal by
    /// counting loads has the least load of an option here, so that the
    /// prices are exact. Zero without a bound.
    pub denominator: i64,
    /// The order the search decided the demands in; a witness's
    /// `next_demand` is a position in it. Empty for demand order.
    pub order: Box<[u32]>,
    /// One record per deleted state; for a first-fit plan returned without a
    /// search, the one record of the empty plan.
    pub witnesses: Box<[BoundWitness]>,
    /// The loads of the deleted states, one row per resource count.
    pub loads: Box<[u32]>,
    /// States checked against the bound.
    pub checks: u64,
    /// States kept because the record pool was full.
    pub capacity_exhausted: u64,
}

/// Equality is equality of the *answer*: assignment, unmatched demands, loads,
/// transitions and peak frontier.
///
/// The dominance certificate and the pruning work record how a particular
/// backend reached the answer, so they are deliberately excluded. Two
/// backends that return the same optimum by different pruning routes are equal
/// results; compare `dominance_witnesses` or `pruning_work` directly.
impl PartialEq for WeightedParallelRepairResult {
    fn eq(&self, other: &Self) -> bool {
        self.assignment == other.assignment
            && self.unmatched_demands == other.unmatched_demands
            && self.total_loads == other.total_loads
            && self.transitions_examined == other.transitions_examined
            && self.peak_pareto_states == other.peak_pareto_states
    }
}

impl Eq for WeightedParallelRepairResult {}

impl WeightedParallelRepairResult {
    pub fn repaired_count(&self) -> usize {
        self.assignment.len()
    }

    pub fn complete(&self) -> bool {
        self.unmatched_demands.is_empty()
    }

    /// The work the solve did, in the unit of
    /// [`ScheduleLimits::max_work`]: its transitions and its pruning
    /// work.
    pub fn work(&self) -> u64 {
        self.transitions_examined.saturating_add(self.pruning_work)
    }

    /// Serialized size of the dominance certificate, in bytes.
    pub fn dominance_witness_bytes(&self) -> u64 {
        dominance_witness_bytes(&self.dominance_witnesses)
            + (self.dominance_layer_starts.len() * std::mem::size_of::<u32>()) as u64
    }

    /// Re-evaluates every recorded dominance comparison.
    ///
    /// Returns the number of deletions verified. The check reads only the
    /// certificate and never re-solves the instance. A solve that emitted no
    /// certificate verifies vacuously.
    pub fn replay_dominance(&self) -> Result<u64, DominanceReplayError> {
        let Some(layout) = self.dominance_layout.as_ref() else {
            return Ok(0);
        };
        replay_dominance_witnesses(
            layout,
            &self.dominance_witnesses,
            &self.dominance_layer_starts,
        )
    }
}

/// Reusable allocation storage for repeated exact scheduler solves.
///
/// A workspace may be reused across different problems. It is not part of the
/// result and retains no logical state between calls.
#[derive(Debug, Default)]
pub struct WeightedRepairWorkspace {
    strides: Vec<usize>,
    option_deltas: Vec<usize>,
    packed_shifts: Vec<u32>,
    option_packed: Vec<u64>,
    states: Vec<GradedDenseState>,
    updated: Vec<GradedDenseState>,
    seen: Vec<u64>,
    witnesses: Vec<GradedWitnessNode>,
    lex_codes: Vec<u64>,
    best_options: Vec<(u32, u32)>,
    repaired: Vec<bool>,
    total_loads: Vec<u64>,
    sparse: SparseRepairStorage,
    counted: CountedTypeStorage,
    stopped: Option<StoppedPlan>,
    /// The pass the latest limited solve stopped in.
    #[cfg(test)]
    stop_pass: Option<WorkPass>,
}

/// The best plan a limited solve had found when a limit stopped it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoppedPlan {
    /// The chosen options, in demand order. No demand repeats, and the loads
    /// fit the capacities, but a finished solve may assign more demands.
    pub assignment: Box<[WeightedRepairChoice]>,
    /// The work charged up to the stop, including the block that crossed the
    /// limit, in the unit of [`ScheduleLimits::max_work`].
    pub work: u64,
}

/// Reusable storage for the counted-type reduction.
///
/// Every buffer is cleared and resized in place, so a warm workspace performs
/// no allocation on a repeat solve of the same shape.
#[derive(Debug, Default)]
struct CountedTypeStorage {
    /// Flattened option loads of each distinct family, with `kind_key_offset`
    /// delimiting the kinds. Grouping compares against at most
    /// `COUNTED_TYPE_MAX_KINDS` candidates, so no hash map is needed.
    kind_key: Vec<u32>,
    kind_key_offset: Vec<u32>,
    kind_representative: Vec<FamilyRecord>,
    kind_count: Vec<u32>,
    kind_of_demand: Vec<u32>,
    key_scratch: Vec<u32>,
    strides: Vec<u64>,
    option_kind: Vec<u32>,
    option_index: Vec<u32>,
    option_delta: Vec<u64>,
    option_loads: Vec<u32>,
    best: Vec<u32>,
    arrival: Vec<u32>,
    used: Vec<u32>,
    taken: Vec<u32>,
    chosen: Vec<u32>,
    total_loads: Vec<u64>,
}

#[derive(Debug, Default)]
struct SparseRepairStorage {
    loads: Vec<u32>,
    compact_loads: Vec<u32>,
    witnesses: Vec<ScheduleWitnessNode>,
    states: Vec<ScheduleState>,
    updated: Vec<ScheduleState>,
    scratch: Vec<u32>,
    hash_weights: Vec<u64>,
    option_hashes: Vec<u64>,
    heads: EpochHeads,
    keep: Vec<u8>,
    // Dominance hook: certified dominance pruning storage.
    dominance: DominanceStorage,
    frontier: Vec<FrontierState>,
    // Count-bound pruning storage: the plan to beat, a scratch row, and the
    // deletion records.
    incumbent: Vec<(u32, u32)>,
    residual: Vec<u32>,
    bound_witnesses: Vec<BoundWitness>,
    bound_loads: Vec<u32>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct EpochHead {
    head: u32,
    epoch: u32,
}

const _: () = assert!(std::mem::size_of::<EpochHead>() == 8);
const _: () = assert!(std::mem::align_of::<EpochHead>() == 4);

#[derive(Debug, Default)]
struct EpochHeads {
    buckets: Vec<EpochHead>,
    mask: usize,
    len: usize,
    epoch: u32,
}

impl EpochHeads {
    fn begin_epoch(&mut self) {
        self.len = 0;
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.buckets.fill(EpochHead::default());
            self.epoch = 1;
        }
    }

    #[inline]
    fn slot(&self, hash: u64) -> usize {
        hash as usize & self.mask
    }

    #[inline]
    fn get(&self, hash: u64) -> Option<u32> {
        if self.buckets.is_empty() {
            return None;
        }
        let bucket = self.buckets[self.slot(hash)];
        (bucket.epoch == self.epoch).then_some(bucket.head)
    }

    #[inline]
    fn insert(&mut self, hash: u64, head: u32) {
        let epoch = self.epoch;
        let slot = self.slot(hash);
        self.buckets[slot] = EpochHead { head, epoch };
        self.len += 1;
    }

    #[inline]
    fn prepare_insert(
        &mut self,
        states: &mut [ScheduleState],
        loads: &[u32],
        hash_weights: &[u64],
    ) {
        if self.buckets.is_empty() || self.len == self.buckets.len() / 2 {
            self.grow(states, loads, hash_weights);
        }
    }

    #[cold]
    fn grow(&mut self, states: &mut [ScheduleState], loads: &[u32], hash_weights: &[u64]) {
        self.buckets = vec![EpochHead::default(); (self.mask + 1).saturating_mul(2).max(16)];
        self.mask = self.buckets.len() - 1;
        self.len = 0;
        for (id, state) in states.iter_mut().enumerate() {
            let hash = fingerprint_load(loads, state.load_start as usize, hash_weights);
            state.aux = self.get(hash).unwrap_or(NONE);
            self.insert(
                hash,
                u32::try_from(id).expect("directory state IDs were checked on insertion"),
            );
        }
    }
}

impl WeightedRepairWorkspace {
    pub fn new() -> Self {
        Self::default()
    }

    /// The best plan the latest limited solve had found when a limit stopped
    /// it, in demand order: the largest of the plan made before the search, the
    /// plan the search had to beat, and the search's partial plans with other
    /// demands added while they fit. A larger limit never leaves a smaller
    /// plan. `None` after a finished solve.
    pub fn plan_before_stop(&self) -> Option<&StoppedPlan> {
        self.stopped.as_ref()
    }

    /// Releases excess retained capacity after a workload-size change.
    pub fn shrink_to_fit(&mut self) {
        self.strides.shrink_to_fit();
        self.option_deltas.shrink_to_fit();
        self.packed_shifts.shrink_to_fit();
        self.option_packed.shrink_to_fit();
        self.states.shrink_to_fit();
        self.updated.shrink_to_fit();
        self.seen.shrink_to_fit();
        self.witnesses.shrink_to_fit();
        self.lex_codes.shrink_to_fit();
        self.best_options.shrink_to_fit();
        self.counted.kind_key.shrink_to_fit();
        self.counted.kind_key_offset.shrink_to_fit();
        self.counted.kind_representative.shrink_to_fit();
        self.counted.kind_count.shrink_to_fit();
        self.counted.kind_of_demand.shrink_to_fit();
        self.counted.key_scratch.shrink_to_fit();
        self.counted.strides.shrink_to_fit();
        self.counted.option_kind.shrink_to_fit();
        self.counted.option_index.shrink_to_fit();
        self.counted.option_delta.shrink_to_fit();
        self.counted.option_loads.shrink_to_fit();
        self.counted.best.shrink_to_fit();
        self.counted.arrival.shrink_to_fit();
        self.counted.used.shrink_to_fit();
        self.counted.taken.shrink_to_fit();
        self.counted.chosen.shrink_to_fit();
        self.counted.total_loads.shrink_to_fit();
        self.repaired.shrink_to_fit();
        self.total_loads.shrink_to_fit();
        self.sparse.loads.shrink_to_fit();
        self.sparse.compact_loads.shrink_to_fit();
        self.sparse.witnesses.shrink_to_fit();
        self.sparse.states.shrink_to_fit();
        self.sparse.updated.shrink_to_fit();
        self.sparse.scratch.shrink_to_fit();
        self.sparse.hash_weights.shrink_to_fit();
        self.sparse.option_hashes.shrink_to_fit();
        self.sparse.heads.buckets.shrink_to_fit();
        self.sparse.keep.shrink_to_fit();
        self.sparse.dominance.shrink_to_fit();
        self.sparse.frontier.shrink_to_fit();
        self.sparse.incumbent.shrink_to_fit();
        self.sparse.residual.shrink_to_fit();
        self.sparse.bound_witnesses.shrink_to_fit();
        self.sparse.bound_loads.shrink_to_fit();
    }
}

#[derive(Clone, Debug)]
pub struct WeightedRepairProblem {
    capacities: Box<[u32]>,
    families: Box<[FamilyRecord]>,
    option_count: u32,
    option_loads: OptionLoads,
    dense_state_space: u32,
    positive_grading: Option<PositiveGradingCertificate>,
    graded_shell: Option<GradedShellLayout>,
    recommended_backend: WeightedSchedulerBackend,
    // Dominance hook: which dominance relation the sparse frontier decides.
    dominance_mode: DominanceMode,
    /// The bound the sparse frontier prunes with, when count-bound pruning
    /// is on.
    count_bound: Option<CountBound>,
    /// A first-fit plan known to be optimal, which the adaptive solves
    /// return without a search.
    first_fit: Option<FirstFit>,
}

/// The count bound of a problem and the order the sparse frontier decides
/// its demands in when pruning with it.
#[derive(Clone, Debug)]
struct CountBound {
    bound: SuffixBound,
    /// The demands, by ascending cheapest option in the bound's prices.
    order: Box<[u32]>,
    /// The plan the search starts from, as (demand, option) pairs: the largest
    /// of the first-fit plans made, whatever order it was made in.
    plan: Box<[(u32, u32)]>,
}

/// A first-fit plan that no other plan passes.
#[derive(Clone, Debug)]
struct FirstFit {
    /// The (demand, option) pairs, in demand order.
    plan: Box<[(u32, u32)]>,
    /// The options examined to make this plan and those it replaced.
    examined: u64,
    /// The prices whose bound the plan meets.
    prices: Prices,
}

/// Prices of the resources, one numerator for each over a common
/// denominator.
#[derive(Clone, Debug)]
struct Prices {
    multipliers: Box<[i64]>,
    denominator: i64,
}

/// The order and the prices a first-fit plan is made in: the demands in
/// `order`, each at its option of the lowest price.
#[derive(Clone, Copy)]
struct Ranking<'a> {
    multipliers: &'a [i64],
    order: &'a [u32],
}

/// The choices of a plan, as (demand, option) pairs.
type Plan = Vec<(u32, u32)>;

/// A plan being filled, one option at a time.
struct Filling<'a> {
    problem: &'a WeightedRepairProblem,
    loads: Vec<u64>,
    decided: Vec<bool>,
    plan: Plan,
    /// The options examined so far.
    examined: u64,
}

impl<'a> Filling<'a> {
    /// Starts from `plan`, whose loads fit.
    fn new(problem: &'a WeightedRepairProblem, plan: &[(u32, u32)]) -> Self {
        let mut filling = Self {
            problem,
            loads: vec![0; problem.capacities.len()],
            decided: vec![false; problem.families.len()],
            plan: Vec::with_capacity(problem.families.len()),
            examined: 0,
        };
        for &(demand, option) in plan {
            filling.place(demand, option);
        }
        filling
    }

    fn place(&mut self, demand: u32, option: u32) {
        for (coordinate, load) in self.loads.iter_mut().enumerate() {
            *load += u64::from(self.problem.option_load_coordinate(option, coordinate));
        }
        self.decided[demand as usize] = true;
        self.plan.push((demand, option));
    }

    fn fits(&mut self, option: u32) -> bool {
        self.examined += 1;
        (self.loads.iter().zip(&self.problem.capacities).enumerate()).all(
            |(coordinate, (&load, &capacity))| {
                let more = self.problem.option_load_coordinate(option, coordinate);
                load + u64::from(more) <= u64::from(capacity)
            },
        )
    }

    /// Gives every undecided demand, in demand order, its first option in
    /// the compiled order that fits.
    fn in_demand_order(mut self) -> Self {
        for demand in 0..self.problem.families.len() {
            if self.decided[demand] {
                continue;
            }
            let mut options = self.problem.families[demand].options();
            if let Some(option) = options.find(|&option| self.fits(option)) {
                self.place(demand as u32, option);
            }
        }
        self
    }

    /// Gives every undecided demand, in the ranking's order, its cheapest
    /// option that fits.
    fn ranked(mut self, ranking: Ranking) -> Self {
        for &demand in ranking.order {
            if self.decided[demand as usize] {
                continue;
            }
            let problem = self.problem;
            let chosen = (problem.families[demand as usize].options())
                .filter(|&option| self.fits(option))
                .min_by_key(|&option| problem.price(ranking.multipliers, option));
            if let Some(option) = chosen {
                self.place(demand, option);
            }
        }
        self
    }

    /// Takes each of `choices` in turn whose demand is undecided and whose
    /// option fits.
    fn in_order_of(mut self, choices: &[(u32, u32)]) -> Self {
        for &(demand, option) in choices {
            if !self.decided[demand as usize] && self.fits(option) {
                self.place(demand, option);
            }
        }
        self
    }
}

impl CountBound {
    fn ranking(&self) -> Ranking<'_> {
        Ranking {
            multipliers: self.bound.multipliers(),
            order: &self.order,
        }
    }
}

/// The load `loads` puts on the resources at `multipliers` per unit. The
/// search order and the starting plan both rank options by it, the lower
/// first, ties going to the earlier job or option.
fn price(multipliers: &[i64], loads: impl Iterator<Item = u32>) -> i128 {
    loads
        .zip(multipliers)
        .map(|(load, &multiplier)| i128::from(load) * i128::from(multiplier))
        .sum()
}

impl WeightedRepairProblem {
    pub fn from_families(
        capacities: &[u32],
        raw_families: &[Vec<Vec<u32>>],
    ) -> Result<Self, SchedulerError> {
        Self::from_materialized_families_impl(capacities, raw_families, None)
    }

    /// Compiles families from arbitrary iterators without materializing a nested
    /// input tree. Each family retains only its current Pareto-minimal antichain.
    pub fn from_family_iterators<I, FI, L>(
        capacities: &[u32],
        raw_families: I,
    ) -> Result<Self, SchedulerError>
    where
        I: IntoIterator<Item = FI>,
        FI: IntoIterator<Item = L>,
        L: AsRef<[u32]>,
    {
        Self::from_family_iterators_impl(capacities, raw_families, None)
    }

    /// Compiles a problem and verifies a caller-supplied positive grading.
    ///
    /// The constructor rejects zero weights, overflow, a zero common mass, or
    /// options having different weighted masses. A valid certificate proves
    /// that every distinct dynamic-programming frontier state is incomparable,
    /// so both exact backends can omit dominance pruning.
    pub fn from_families_with_positive_grading(
        capacities: &[u32],
        raw_families: &[Vec<Vec<u32>>],
        weights: &[u32],
    ) -> Result<Self, SchedulerError> {
        Self::from_materialized_families_impl(capacities, raw_families, Some(weights))
    }

    pub fn from_family_iterators_with_positive_grading<I, FI, L>(
        capacities: &[u32],
        raw_families: I,
        weights: &[u32],
    ) -> Result<Self, SchedulerError>
    where
        I: IntoIterator<Item = FI>,
        FI: IntoIterator<Item = L>,
        L: AsRef<[u32]>,
    {
        Self::from_family_iterators_impl(capacities, raw_families, Some(weights))
    }

    fn from_materialized_families_impl(
        capacities: &[u32],
        raw_families: &[Vec<Vec<u32>>],
        grading_weights: Option<&[u32]>,
    ) -> Result<Self, SchedulerError> {
        u32::try_from(raw_families.len()).map_err(|_| SchedulerError::TooLarge)?;
        let width = capacities.len();
        let raw_option_count = raw_families
            .iter()
            .try_fold(0usize, |sum, family| sum.checked_add(family.len()));
        let narrow_loads = raw_option_count.is_none_or(|options| options > 65_536);
        let mut families = Vec::with_capacity(raw_families.len());
        let mut option_count = 0u32;
        let mut option_loads = OptionLoadsBuilder::new(capacities, narrow_loads);
        for raw_family in raw_families {
            if raw_family.iter().any(|loads| loads.len() != width) {
                return Err(SchedulerError::WidthMismatch);
            }
            let mut canonical: Vec<Vec<u32>> = raw_family
                .iter()
                .filter(|loads| loads.iter().zip(capacities).all(|(load, cap)| load <= cap))
                .cloned()
                .collect();
            canonical.sort_unstable();
            canonical.dedup();
            let minimal = canonical
                .iter()
                .enumerate()
                .filter(|(index, loads)| {
                    !canonical.iter().enumerate().any(|(other_index, other)| {
                        index != &other_index
                            && other
                                .iter()
                                .zip(loads.iter())
                                .all(|(left, right)| left <= right)
                    })
                })
                .map(|(_, loads)| loads)
                .collect::<Vec<_>>();
            let option_start = option_count;
            for loads in &minimal {
                option_loads.extend(loads);
                option_count = option_count
                    .checked_add(1)
                    .ok_or(SchedulerError::TooLarge)?;
            }
            families.push(FamilyRecord {
                option_start,
                option_len: u32::try_from(minimal.len()).map_err(|_| SchedulerError::TooLarge)?,
            });
        }
        Self::finish_compiled_problem(
            capacities,
            families,
            option_count,
            option_loads,
            grading_weights,
        )
    }

    fn from_family_iterators_impl<I, FI, L>(
        capacities: &[u32],
        raw_families: I,
        grading_weights: Option<&[u32]>,
    ) -> Result<Self, SchedulerError>
    where
        I: IntoIterator<Item = FI>,
        FI: IntoIterator<Item = L>,
        L: AsRef<[u32]>,
    {
        let width = capacities.len();
        let raw_families = raw_families.into_iter();
        let mut families = Vec::with_capacity(raw_families.size_hint().0);
        let mut option_count = 0u32;
        let mut option_loads = OptionLoadsBuilder::new(capacities, true);
        for raw_family in raw_families {
            let mut minimal: Vec<Box<[u32]>> = Vec::new();
            for raw_loads in raw_family {
                let loads = raw_loads.as_ref();
                if loads.len() != width {
                    return Err(SchedulerError::WidthMismatch);
                }
                if loads.iter().zip(capacities).any(|(load, cap)| load > cap)
                    || minimal
                        .iter()
                        .any(|other| other.iter().zip(loads).all(|(left, right)| left <= right))
                {
                    continue;
                }
                minimal.retain(|other| {
                    !loads
                        .iter()
                        .zip(other.iter())
                        .all(|(left, right)| left <= right)
                });
                minimal.push(loads.into());
            }
            minimal.sort_unstable();
            let option_start = option_count;
            for loads in &minimal {
                option_loads.extend(loads);
                option_count = option_count
                    .checked_add(1)
                    .ok_or(SchedulerError::TooLarge)?;
            }
            families.push(FamilyRecord {
                option_start,
                option_len: u32::try_from(minimal.len()).map_err(|_| SchedulerError::TooLarge)?,
            });
        }
        u32::try_from(families.len()).map_err(|_| SchedulerError::TooLarge)?;
        Self::finish_compiled_problem(
            capacities,
            families,
            option_count,
            option_loads,
            grading_weights,
        )
    }

    fn finish_compiled_problem(
        capacities: &[u32],
        families: Vec<FamilyRecord>,
        option_count: u32,
        option_loads: OptionLoadsBuilder,
        grading_weights: Option<&[u32]>,
    ) -> Result<Self, SchedulerError> {
        let width = capacities.len();
        let mut problem = Self {
            capacities: capacities.into(),
            families: families.into_boxed_slice(),
            option_count,
            option_loads: option_loads.finish(),
            dense_state_space: 0,
            positive_grading: None,
            graded_shell: None,
            recommended_backend: WeightedSchedulerBackend::SparsePareto,
            dominance_mode: DominanceMode::default(),
            count_bound: None,
            first_fit: None,
        };
        problem.dense_state_space = problem
            .compute_dense_state_space()
            .and_then(|space| u32::try_from(space).ok())
            .unwrap_or(0);
        let automatic_weights = vec![1u32; width];
        problem.positive_grading = match grading_weights {
            Some(weights) => Some(
                problem
                    .certify_positive_grading(weights)
                    .ok_or(SchedulerError::InvalidGrading)?,
            ),
            None => problem.certify_positive_grading(&automatic_weights),
        };
        problem.graded_shell = problem.compute_graded_shell_layout();
        problem.recommended_backend = problem.compute_recommended_backend();
        Ok(problem)
    }

    /// Materialize the admitted option families for a cold adapter or readout.
    /// These are the nondominated options surviving this problem's capacities,
    /// not a reconstruction of the original source. Allocates outside solving.
    pub fn materialize_families(&self) -> Vec<Vec<Vec<u32>>> {
        self.families
            .iter()
            .map(|family| {
                (family.option_start..family.option_start + family.option_len)
                    .map(|option| self.option_load_box(option).into_vec())
                    .collect()
            })
            .collect()
    }

    #[inline]
    fn option_load_coordinate(&self, option: u32, coordinate: usize) -> u32 {
        let start = option as usize * self.capacities.len();
        self.option_loads.get(start + coordinate)
    }

    fn option_load_box(&self, option: u32) -> Box<[u32]> {
        (0..self.capacities.len())
            .map(|coordinate| self.option_load_coordinate(option, coordinate))
            .collect()
    }

    fn solve_impl<const DENSE: bool, const PACKED: bool, const WIDE: bool>(
        &self,
        _parallel: bool,
        governor: &mut Governor,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let width = self.capacities.len();
        let (dense_strides, dense_state_space) = if DENSE {
            let mut strides = Vec::with_capacity(width);
            let mut product = 1usize;
            for &capacity in &self.capacities {
                strides.push(product);
                let extent = (capacity as usize)
                    .checked_add(1)
                    .ok_or(SchedulerError::TooLarge)?;
                product = product
                    .checked_mul(extent)
                    .ok_or(SchedulerError::TooLarge)?;
                if product > MAX_DENSE_LATTICE_STATES {
                    return Err(SchedulerError::TooLarge);
                }
            }
            (strides, product)
        } else {
            (Vec::new(), 0)
        };
        let dense_option_deltas = if DENSE {
            (0..self.option_count as usize)
                .map(|option| {
                    dense_strides
                        .iter()
                        .enumerate()
                        .map(|(coordinate, &stride)| {
                            self.option_load_coordinate(option as u32, coordinate) as usize * stride
                        })
                        .sum()
                })
                .collect::<Vec<usize>>()
        } else {
            Vec::new()
        };
        let dense_packed = (DENSE && PACKED)
            .then(|| dense_packed_feasibility(self))
            .flatten();
        let graded_antichain = self.positive_grading.is_some();
        let store_loads = !(DENSE && dense_packed.is_some() && graded_antichain);
        let mut loads = if store_loads {
            vec![0u32; width]
        } else {
            Vec::new()
        };
        let mut witnesses = Vec::<ScheduleWitnessNode>::new();
        let mut states = vec![ScheduleState {
            load_start: 0,
            witness: NONE,
            repairs: 0,
            aux: 0,
        }];
        let mut packed_states = vec![0u128];
        let mut transitions_examined = 0u64;
        let mut peak_pareto_states = 1u32;
        let mut scratch = vec![0u32; width];
        let mut dense_index = if DENSE {
            vec![NONE; dense_state_space]
        } else {
            Vec::new()
        };
        let mut dense_touched = Vec::new();
        if DENSE && graded_antichain {
            dense_index[0] = 0;
        }

        let mut pruning_work = 0_u64;
        for (demand, family) in self.families.iter().copied().enumerate() {
            governor.enter(WorkPass::Layer);
            if let Err(error) = governor.charge_layer::<false>(states.len(), family.option_len) {
                return Err(self.record_stop(governor, error, &[], &witnesses));
            }
            let demand = u32::try_from(demand).map_err(|_| SchedulerError::TooLarge)?;
            let layer_witness_start = witnesses.len();
            let mut updated = Vec::with_capacity(states.len());
            let mut updated_packed = dense_packed
                .as_ref()
                .map(|_| packed_states.clone())
                .unwrap_or_default();
            let mut heads = FxHashMap::<u64, u32>::default();
            if !graded_antichain {
                for key in dense_touched.drain(..) {
                    dense_index[key] = NONE;
                }
            }
            for state in states.iter() {
                let mut copied = *state;
                let id = u32::try_from(updated.len()).map_err(|_| SchedulerError::TooLarge)?;
                if DENSE {
                    if !graded_antichain {
                        let key = copied.aux as usize;
                        dense_touched.push(key);
                        dense_index[key] = id;
                    }
                } else {
                    let hash = hash_load(&loads, copied.load_start as usize, width);
                    copied.aux = heads.get(&hash).copied().unwrap_or(NONE);
                    heads.insert(hash, id);
                }
                updated.push(copied);
            }

            if store_loads {
                // Each transition adds at most one state, so this bounds the
                // layer's new loads and the loop below never grows `loads`.
                loads.reserve(
                    states
                        .len()
                        .saturating_mul(family.option_len as usize)
                        .saturating_mul(width),
                );
            }
            for (state_index, state) in states.iter().enumerate() {
                let used_start = state.load_start as usize;
                let option_start = family.option_start;
                let option_end = option_start + family.option_len;
                for option in option_start..option_end {
                    transitions_examined += 1;
                    let candidate_packed =
                        dense_packed.as_ref().map(|(bias, guard, option_packed)| {
                            let packed = if WIDE {
                                packed_states[state_index] + option_packed[option as usize]
                            } else {
                                u128::from(
                                    (packed_states[state_index] as u64)
                                        + (option_packed[option as usize] as u64),
                                )
                            };
                            let feasible = if WIDE {
                                (packed + bias) & guard == 0
                            } else {
                                ((packed as u64) + (*bias as u64)) & (*guard as u64) == 0
                            };
                            (packed, feasible)
                        });
                    let mut feasible = candidate_packed
                        .as_ref()
                        .map(|&(_, feasible)| feasible)
                        .unwrap_or(true);
                    if candidate_packed.is_none() {
                        for coordinate in 0..width {
                            let Some(sum) = loads[used_start + coordinate]
                                .checked_add(self.option_load_coordinate(option, coordinate))
                            else {
                                feasible = false;
                                break;
                            };
                            scratch[coordinate] = sum;
                            feasible &= sum <= self.capacities[coordinate];
                        }
                    }
                    if !feasible {
                        continue;
                    }
                    let repairs = state.repairs + 1;
                    let hash = (!DENSE).then(|| hash_slice(&scratch));
                    let incumbent = if DENSE {
                        let key = state.aux as usize + dense_option_deltas[option as usize];
                        dense_index[key]
                    } else {
                        let hash = hash.expect("flat lookup has a hash");
                        let mut cursor = heads.get(&hash).copied().unwrap_or(NONE);
                        let mut found = NONE;
                        while cursor != NONE {
                            let candidate = updated[cursor as usize];
                            let start = candidate.load_start as usize;
                            if loads[start..start + width] == scratch {
                                found = cursor;
                                break;
                            }
                            cursor = candidate.aux;
                        }
                        found
                    };
                    if incumbent != NONE && updated[incumbent as usize].repairs >= repairs {
                        continue;
                    }
                    let witness =
                        u32::try_from(witnesses.len()).map_err(|_| SchedulerError::TooLarge)?;
                    witnesses.push(ScheduleWitnessNode {
                        parent: state.witness,
                        demand,
                        option,
                        repairs,
                    });
                    if incumbent != NONE {
                        let record = &mut updated[incumbent as usize];
                        record.witness = witness;
                        record.repairs = repairs;
                    } else {
                        let load_start = if store_loads {
                            let start =
                                u32::try_from(loads.len()).map_err(|_| SchedulerError::TooLarge)?;
                            // The slot is written from the parent's load and
                            // the option's load into capacity reserved for the
                            // layer, with no staging copy and no growth.
                            for coordinate in 0..width {
                                let load = loads[used_start + coordinate]
                                    + self.option_load_coordinate(option, coordinate);
                                loads.push(load);
                            }
                            start
                        } else {
                            0
                        };
                        let id =
                            u32::try_from(updated.len()).map_err(|_| SchedulerError::TooLarge)?;
                        updated.push(ScheduleState {
                            load_start,
                            witness,
                            repairs,
                            aux: if DENSE {
                                u32::try_from(
                                    state.aux as usize + dense_option_deltas[option as usize],
                                )
                                .map_err(|_| SchedulerError::TooLarge)?
                            } else {
                                hash.and_then(|hash| heads.get(&hash).copied())
                                    .unwrap_or(NONE)
                            },
                        });
                        if let Some((packed, _)) = candidate_packed {
                            updated_packed.push(packed);
                        }
                        if DENSE {
                            let key = state.aux as usize + dense_option_deltas[option as usize];
                            if !graded_antichain {
                                dense_touched.push(key);
                            }
                            dense_index[key] = id;
                        } else {
                            heads.insert(hash.expect("flat insertion has a hash"), id);
                        }
                    }
                }
            }

            if graded_antichain {
                if dense_packed.is_some() {
                    packed_states = updated_packed;
                }
                states = updated;
            } else {
                let dense_work = dense_state_space.saturating_mul(width);
                let quadratic_work = updated
                    .len()
                    .saturating_mul(updated.len())
                    .saturating_mul(width);
                let kept = if DENSE
                    && dense_work.saturating_mul(DENSE_DOMINANCE_WORK_MARGIN) <= quadratic_work
                {
                    dense_pareto_keep(
                        &updated,
                        &loads,
                        &self.capacities,
                        &dense_strides,
                        dense_state_space,
                        _parallel,
                        governor,
                    )
                } else {
                    quadratic_pareto_keep(&updated, &loads, width, _parallel, governor)
                };
                let keep = match kept {
                    Ok((keep, work)) => {
                        pruning_work += work;
                        keep
                    }
                    Err(error) => {
                        let finished = &witnesses[..layer_witness_start];
                        return Err(self.record_stop(governor, error, &[], finished));
                    }
                };
                if dense_packed.is_some() {
                    packed_states = updated_packed
                        .into_iter()
                        .zip(&keep)
                        .filter_map(|(packed, &keep)| keep.then_some(packed))
                        .collect();
                }
                states = updated
                    .into_iter()
                    .zip(keep)
                    .filter_map(|(state, keep)| keep.then_some(state))
                    .collect();
                let compact_capacity = states
                    .len()
                    .checked_mul(width)
                    .ok_or(SchedulerError::TooLarge)?;
                let mut compact_loads = Vec::with_capacity(compact_capacity);
                for state in &mut states {
                    let old_start = state.load_start as usize;
                    state.load_start =
                        u32::try_from(compact_loads.len()).map_err(|_| SchedulerError::TooLarge)?;
                    compact_loads.extend_from_slice(&loads[old_start..old_start + width]);
                }
                loads = compact_loads;
            }
            // Every witness born in this layer points only into earlier
            // layers, and no later-layer child exists yet. Retained states
            // therefore identify the complete live subset, which can be
            // compacted in place without a remap table.
            let mut next_witness = layer_witness_start;
            for state in &mut states {
                let witness = state.witness as usize;
                if state.witness == NONE || witness < layer_witness_start {
                    continue;
                }
                witnesses[next_witness] = witnesses[witness];
                state.witness =
                    u32::try_from(next_witness).map_err(|_| SchedulerError::TooLarge)?;
                next_witness += 1;
            }
            witnesses.truncate(next_witness);
            peak_pareto_states = peak_pareto_states
                .max(u32::try_from(states.len()).map_err(|_| SchedulerError::TooLarge)?);
        }

        let best_witness = select_best_witness(
            states.iter().map(|state| (state.repairs, state.witness)),
            &witnesses,
        );
        let chosen = witness_options(best_witness, &witnesses);
        let assignment: Vec<_> = chosen
            .iter()
            .map(|&(demand, option)| WeightedRepairChoice {
                demand,
                loads: self.option_load_box(option),
            })
            .collect();
        let mut repaired = vec![false; self.families.len()];
        for choice in &assignment {
            repaired[choice.demand as usize] = true;
        }
        let unmatched_demands = repaired
            .iter()
            .enumerate()
            .filter_map(|(demand, &done)| (!done).then_some(demand as u32))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let mut total_loads = vec![0u64; width];
        for choice in &assignment {
            for (total, &load) in total_loads.iter_mut().zip(&choice.loads) {
                *total += u64::from(load);
            }
        }
        Ok(WeightedParallelRepairResult {
            assignment: assignment.into_boxed_slice(),
            unmatched_demands,
            total_loads: total_loads.into_boxed_slice(),
            transitions_examined,
            pruning_work,
            peak_pareto_states,
            dominance: DominanceCounters::default(),
            dominance_layout: None,
            dominance_witnesses: Box::default(),
            dominance_layer_starts: Box::default(),
            count_bound: CountBoundCertificate::default(),
        })
    }

    /// The plan a stopped count-bound search has to beat, if it has one.
    #[cold]
    fn stop_incumbent<const BOUND: bool>(storage: &SparseRepairStorage) -> &[(u32, u32)] {
        match BOUND {
            true => &storage.incumbent,
            false => &[],
        }
    }

    /// Records in `governor` the plan of a search that `error` stopped, when
    /// `error` is a limit and no plan is recorded yet: the largest of the
    /// plan made before the search, `incumbent`, and the partial plans of the
    /// finished layers, whose tree is `nodes`, completed.
    ///
    /// A search under a larger limit finishes the same layers and perhaps
    /// more, so it records at least as large a plan. Which layers are
    /// completed therefore depends on the problem alone, and an incumbent is
    /// not completed, because a later one may complete worse.
    #[cold]
    #[inline(never)]
    fn record_stop<N: PlanNode>(
        &self,
        governor: &mut Governor,
        error: SchedulerError,
        incumbent: &[(u32, u32)],
        nodes: &[N],
    ) -> SchedulerError {
        if !matches!(error, SchedulerError::Refused(_)) || governor.best.is_some() {
            return error;
        }
        let most = self.assignable();
        let mut plan = match &self.count_bound {
            Some(bound) => bound.plan.to_vec(),
            None => self.starting_plan(most).0,
        };
        if incumbent.len() > plan.len() {
            plan = incumbent.to_vec();
        }
        if plan.len() < most {
            let (largest, partial) = self.partial_plans(nodes);
            let lightest = self.lightest_share_first();
            let completed = partial.iter().flat_map(|partial| {
                [
                    Filling::new(self, partial).in_demand_order().plan,
                    Filling::new(self, partial).in_order_of(&lightest).plan,
                ]
            });
            for found in std::iter::once(largest).chain(completed) {
                if found.len() > plan.len() {
                    plan = found;
                }
            }
        }
        plan.sort_unstable();
        let choices = plan.iter().map(|&(demand, option)| WeightedRepairChoice {
            demand,
            loads: self.option_load_box(option),
        });
        governor.best = Some(StoppedPlan {
            assignment: choices.collect(),
            work: governor.used,
        });
        error
    }

    /// The largest of the partial plans in `nodes`, which holds the choices of
    /// a search layer by layer, each after its parent; and the plans to
    /// complete: the largest that ends in the first layer and in every so many
    /// after it, or in every layer when that takes no more than
    /// [`STOP_FILL_WORK`]. Both are empty when memory runs out.
    fn partial_plans<N: PlanNode>(&self, nodes: &[N]) -> (Plan, Vec<Plan>) {
        let mut sizes = Vec::<u32>::new();
        if sizes.try_reserve_exact(nodes.len()).is_err() {
            return Default::default();
        }
        let products = (self.option_count as usize)
            .saturating_mul(2)
            .saturating_mul(self.capacities.len());
        let layers = (STOP_FILL_WORK / products.max(1)).max(STOP_FILL_LEAST);
        let stride = self.families.len().div_ceil(layers).max(1);
        // For each layer, its largest plan's last node and size.
        let mut largest = Vec::<(u32, u32)>::new();
        let mut options = 0..0;
        for (index, node) in nodes.iter().enumerate() {
            let size = match node.parent() {
                NONE => 1,
                parent => sizes[parent as usize] + 1,
            };
            sizes.push(size);
            if !options.contains(&node.option()) {
                options = self.families[self.demand_of(node.option()) as usize].options();
                largest.push((index as u32, size));
            }
            let layer = largest.last_mut().expect("the first node opens a layer");
            if size > layer.1 {
                *layer = (index as u32, size);
            }
        }
        let plan = |&(end, size): &(u32, u32)| {
            let mut plan = Vec::with_capacity(size as usize);
            let mut cursor = end;
            while cursor != NONE {
                let node = &nodes[cursor as usize];
                plan.push((self.demand_of(node.option()), node.option()));
                cursor = node.parent();
            }
            plan
        };
        let most = largest.iter().max_by_key(|&&(_, size)| size);
        (
            most.map(plan).unwrap_or_default(),
            largest.iter().step_by(stride).map(plan).collect(),
        )
    }

    /// The demand that `option` belongs to.
    fn demand_of(&self, option: u32) -> u32 {
        self.families
            .partition_point(|family| family.option_start <= option) as u32
            - 1
    }

    /// Every (demand, option) pair by the largest share that the option takes
    /// of any one capacity, the smallest first, ties going to the earlier
    /// demand and option. Shares are compared exactly.
    fn lightest_share_first(&self) -> Vec<(u32, u32)> {
        let mut choices = Vec::with_capacity(self.option_count as usize);
        for (demand, family) in self.families.iter().enumerate() {
            for option in family.options() {
                // The share as a load over a capacity.
                let mut share = (0_u64, 1_u64);
                for (coordinate, &capacity) in self.capacities.iter().enumerate() {
                    let load = u64::from(self.option_load_coordinate(option, coordinate));
                    if load * share.1 > share.0 * u64::from(capacity) {
                        share = (load, u64::from(capacity));
                    }
                }
                choices.push((share, (demand as u32, option)));
            }
        }
        // The choices are in order of demand and option, and the sort is
        // stable.
        choices.sort_by(|((left, left_of), _), ((right, right_of), _)| {
            (left * right_of).cmp(&(right * left_of))
        });
        choices.into_iter().map(|(_, choice)| choice).collect()
    }

    /// The largest plan of three that one pass over the options makes, and
    /// the options examined: in demand order, the least total load first, and
    /// the least share of any one capacity first. Stops at a plan of `most`.
    fn starting_plan(&self, most: usize) -> (Plan, u64) {
        let mut best = Filling::new(self, &[]).in_demand_order();
        let mut examined = best.examined;
        if best.plan.len() < most {
            let multipliers = vec![1; self.capacities.len()];
            let order = self.cheapest_first(&multipliers);
            let filling = Filling::new(self, &[]).ranked(Ranking {
                multipliers: &multipliers,
                order: &order,
            });
            examined += filling.examined;
            if filling.plan.len() > best.plan.len() {
                best = filling;
            }
        }
        if best.plan.len() < most {
            let filling = Filling::new(self, &[]).in_order_of(&self.lightest_share_first());
            examined += filling.examined;
            if filling.plan.len() > best.plan.len() {
                best = filling;
            }
        }
        (best.plan, examined)
    }

    /// The number of demands with an option that fits the capacities.
    fn assignable(&self) -> usize {
        (self.families.iter())
            .filter(|family| family.option_len != 0)
            .count()
    }

    /// An option's load at `multipliers`.
    fn price(&self, multipliers: &[i64], option: u32) -> i128 {
        let loads = (0..multipliers.len())
            .map(|coordinate| self.option_load_coordinate(option, coordinate));
        price(multipliers, loads)
    }

    /// The demands by ascending cheapest option at `multipliers`, those
    /// without an option last.
    fn cheapest_first(&self, multipliers: &[i64]) -> Vec<u32> {
        let mut order: Vec<u32> = (0..self.families.len() as u32).collect();
        order.sort_by_cached_key(|&demand| {
            let family = self.families[demand as usize];
            let cheapest = (family.option_start..family.option_start + family.option_len)
                .map(|option| self.price(multipliers, option))
                .min();
            (cheapest.is_none(), cheapest, demand)
        });
        order
    }

    /// The least of a few bounds that take one pass over the options, with
    /// the prices that prove it. Prices of zero count the demands that have an
    /// option. When every option puts a load of at least `least` on some
    /// resources, no plan has more demands than their capacity divided by
    /// `least`: this is tried for all the resources that options use, and for
    /// each resource alone. The arithmetic is exact.
    fn fixed_price_bound(&self) -> (usize, Prices) {
        let width = self.capacities.len();
        let mut least = vec![u32::MAX; width];
        let mut used = vec![false; width];
        let mut least_total = u64::MAX;
        for option in 0..self.option_count {
            let mut total = 0_u64;
            for coordinate in 0..width {
                let load = self.option_load_coordinate(option, coordinate);
                least[coordinate] = least[coordinate].min(load);
                used[coordinate] |= load != 0;
                total += u64::from(load);
            }
            least_total = least_total.min(total);
        }
        let mut most = self.assignable() as u64;
        let mut prices = Prices {
            multipliers: vec![0; width].into(),
            denominator: 1,
        };
        if self.option_count == 0 {
            return (0, prices);
        }
        let capacity = (self.capacities.iter().zip(&used))
            .filter(|&(_, &used)| used)
            .map(|(&capacity, _)| u64::from(capacity))
            .sum::<u64>();
        if least_total != 0 && capacity / least_total < most {
            most = capacity / least_total;
            prices = Prices {
                multipliers: used.iter().map(|&used| i64::from(used)).collect(),
                denominator: least_total as i64,
            };
        }
        for (coordinate, &load) in least.iter().enumerate() {
            let capacity = self.capacities[coordinate];
            if load != 0 && u64::from(capacity / load) < most {
                most = u64::from(capacity / load);
                let mut multipliers = vec![0; width];
                multipliers[coordinate] = 1;
                prices = Prices {
                    multipliers: multipliers.into(),
                    denominator: i64::from(load),
                };
            }
        }
        (most as usize, prices)
    }

    /// The answer, when a first-fit plan is known to be optimal. Its work is
    /// the options examined, and one check of the bound when the problem is
    /// small enough for a record of it.
    #[cold]
    #[inline(never)]
    fn first_fit_answer(&self) -> Option<WeightedParallelRepairResult> {
        let first_fit = self.first_fit.as_ref()?;
        let plan = &first_fit.plan;
        let mut result = self.plan_result(plan, first_fit.examined, 1);
        let width = self.capacities.len();
        if width <= MAX_BOUND_RESOURCES && self.assignable() <= MAX_BOUND_DEMANDS {
            result.pruning_work = 1;
            result.count_bound = CountBoundCertificate {
                multipliers: first_fit.prices.multipliers.clone(),
                denominator: first_fit.prices.denominator,
                order: Box::default(),
                witnesses: Box::new([BoundWitness {
                    load_start: 0,
                    next_demand: 0,
                    repairs: 0,
                    bound: plan.len() as u32,
                }]),
                loads: vec![0; width].into(),
                checks: 1,
                capacity_exhausted: 0,
            };
        }
        Some(result)
    }

    fn solve_sparse_with_storage<const MEASURE_ALLOCATIONS: bool>(
        &self,
        storage: &mut SparseRepairStorage,
        governor: &mut Governor,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        match &self.count_bound {
            Some(bound) => {
                self.solve_sparse_impl::<MEASURE_ALLOCATIONS, true>(storage, governor, Some(bound))
            }
            None => self.solve_sparse_impl::<MEASURE_ALLOCATIONS, false>(storage, governor, None),
        }
    }

    /// Places the starting plan in `storage.incumbent` and presizes the
    /// deletion records, returning how many the solve may keep. The pool is
    /// sized from the input, [`COUNT_BOUND_RECORDS_PER_JOB`] per job, and no
    /// larger than the work limit `max_work` (each record costs one unit of
    /// work) or [`BOUND_WITNESS_LOAD_CAPACITY`] load entries. When it is full,
    /// or cannot be reserved, the search keeps states rather than delete them
    /// without a record.
    #[cold]
    fn prepare_count_bound(
        &self,
        storage: &mut SparseRepairStorage,
        plan: &[(u32, u32)],
        max_work: u64,
    ) -> usize {
        let width = self.capacities.len();
        let demands = self.families.len();
        storage.incumbent.clear();
        storage.incumbent.reserve(demands);
        storage.incumbent.extend_from_slice(plan);
        storage.residual.clear();
        storage.residual.resize(width, 0);
        storage.bound_witnesses.clear();
        storage.bound_loads.clear();
        let records = demands
            .saturating_mul(COUNT_BOUND_RECORDS_PER_JOB)
            .min(usize::try_from(max_work).unwrap_or(usize::MAX))
            .min(BOUND_WITNESS_LOAD_CAPACITY / width.max(1));
        if storage.bound_witnesses.try_reserve_exact(records).is_err()
            || storage
                .bound_loads
                .try_reserve_exact(records * width)
                .is_err()
        {
            return 0;
        }
        records
    }

    fn solve_sparse_impl<const MEASURE_ALLOCATIONS: bool, const BOUND: bool>(
        &self,
        storage: &mut SparseRepairStorage,
        governor: &mut Governor,
        count_bound: Option<&CountBound>,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let width = self.capacities.len();
        storage.loads.clear();
        storage.loads.resize(width, 0);
        storage.compact_loads.clear();
        storage.witnesses.clear();
        storage.states.clear();
        storage.states.push(ScheduleState {
            load_start: 0,
            witness: NONE,
            repairs: 0,
            aux: 0,
        });
        storage.updated.clear();
        storage.scratch.clear();
        storage.scratch.resize(width, 0);
        storage.hash_weights.clear();
        storage
            .hash_weights
            .extend((0..width).map(load_hash_weight));
        storage.option_hashes.clear();
        for option in 0..self.option_count {
            let mut hash = 0_u64;
            for coordinate in 0..width {
                hash = hash.wrapping_add(
                    u64::from(self.option_load_coordinate(option, coordinate))
                        .wrapping_mul(storage.hash_weights[coordinate]),
                );
            }
            storage.option_hashes.push(hash);
        }
        storage.heads.begin_epoch();
        storage.keep.clear();

        // Dominance hook: prepare certified dominance pruning. The suffix-maximum
        // table is only needed by the clamped relation, so the exact relation
        // pays nothing for it.
        storage
            .dominance
            .begin_solve(&self.capacities, self.dominance_mode);
        if self.positive_grading.is_none() && storage.dominance.certified() {
            // Both the load universe and the product of skip/option choices
            // bound a frontier. Larger frontiers use the exact fallback.
            let limit = self
                .dense_state_space()
                .unwrap_or(DOMINANCE_WITNESS_CAPACITY)
                .min(DOMINANCE_WITNESS_CAPACITY);
            let bound = self.reachable_state_bound(limit);
            storage.dominance.prepare(
                bound,
                self.families.len().min(DOMINANCE_WITNESS_CAPACITY),
                &mut storage.keep,
            );
            storage.frontier.clear();
            let _ = storage.frontier.try_reserve_exact(bound);
        }
        if storage.dominance.needs_suffix_maxima() {
            let demands = self.families.len();
            let maxima = storage.dominance.begin_suffix_maxima(demands, width);
            for (demand, family) in self.families.iter().copied().enumerate() {
                let option_end = family.option_start + family.option_len;
                for option in family.option_start..option_end {
                    for coordinate in 0..width {
                        let slot = &mut maxima[demand * width + coordinate];
                        *slot = (*slot).max(self.option_load_coordinate(option, coordinate));
                    }
                }
            }
            storage.dominance.seed_suffix_maxima(width);
        }

        let graded_antichain = self.positive_grading.is_some();
        let mut transitions_examined = 0_u64;
        let mut peak_pareto_states = 1_u32;

        let mut incumbent_count = 0_u32;
        let mut bound_limit = 0_usize;
        let mut bound_checks = 0_u64;
        let mut bound_exhausted = 0_u64;
        if let (true, Some(prices)) = (BOUND, count_bound) {
            bound_limit = self.prepare_count_bound(storage, &prices.plan, governor.limit);
            incumbent_count = storage.incumbent.len() as u32;
        }

        #[cfg(test)]
        let _allocation_guard =
            MEASURE_ALLOCATIONS.then(ergodis_test_alloc::HotLoopAllocationGuard::enter);

        let mut quadratic_comparisons = 0_u64;
        for (position, family) in self.families.iter().copied().enumerate() {
            // Without the count bound the demands go in input order.
            let (demand, family) = match count_bound {
                Some(count_bound) if BOUND => {
                    let demand = count_bound.order[position] as usize;
                    (demand, self.families[demand])
                }
                _ => (position, family),
            };
            governor.enter(WorkPass::Layer);
            if let Err(error) =
                governor.charge_layer::<true>(storage.states.len(), family.option_len)
            {
                let incumbent = Self::stop_incumbent::<BOUND>(storage);
                return Err(self.record_stop(governor, error, incumbent, &storage.witnesses));
            }
            let demand = u32::try_from(demand).map_err(|_| SchedulerError::TooLarge)?;
            let layer_witness_start = storage.witnesses.len();
            storage.updated.clear();
            storage.heads.begin_epoch();
            for state in &storage.states {
                let mut copied = *state;
                storage.heads.prepare_insert(
                    &mut storage.updated,
                    &storage.loads,
                    &storage.hash_weights,
                );
                let id =
                    u32::try_from(storage.updated.len()).map_err(|_| SchedulerError::TooLarge)?;
                let hash = fingerprint_load(
                    &storage.loads,
                    copied.load_start as usize,
                    &storage.hash_weights,
                );
                copied.aux = storage.heads.get(hash).unwrap_or(NONE);
                storage.heads.insert(hash, id);
                storage.updated.push(copied);
            }

            for state in &storage.states {
                let used_start = state.load_start as usize;
                let used_hash = fingerprint_load(&storage.loads, used_start, &storage.hash_weights);
                let option_end = family.option_start + family.option_len;
                for option in family.option_start..option_end {
                    transitions_examined += 1;
                    let mut feasible = true;
                    // Slices of the resource count, taken once per option,
                    // keep bounds checks and the state offset out of the
                    // per-resource loop.
                    let used = &storage.loads[used_start..used_start + width];
                    let scratch = &mut storage.scratch[..width];
                    let capacities = &self.capacities[..width];
                    for coordinate in 0..width {
                        let Some(sum) = used[coordinate]
                            .checked_add(self.option_load_coordinate(option, coordinate))
                        else {
                            feasible = false;
                            break;
                        };
                        scratch[coordinate] = sum;
                        feasible &= sum <= capacities[coordinate];
                    }
                    if !feasible {
                        continue;
                    }
                    let repairs = state.repairs + 1;
                    let hash = used_hash.wrapping_add(storage.option_hashes[option as usize]);
                    let mut cursor = storage.heads.get(hash).unwrap_or(NONE);
                    let mut incumbent = NONE;
                    while cursor != NONE {
                        let candidate = storage.updated[cursor as usize];
                        let start = candidate.load_start as usize;
                        if storage.loads[start..start + width] == storage.scratch {
                            incumbent = cursor;
                            break;
                        }
                        cursor = candidate.aux;
                    }
                    if incumbent != NONE && storage.updated[incumbent as usize].repairs >= repairs {
                        continue;
                    }
                    let witness = u32::try_from(storage.witnesses.len())
                        .map_err(|_| SchedulerError::TooLarge)?;
                    storage.witnesses.push(ScheduleWitnessNode {
                        parent: state.witness,
                        demand,
                        option,
                        repairs,
                    });
                    if incumbent != NONE {
                        let record = &mut storage.updated[incumbent as usize];
                        record.witness = witness;
                        record.repairs = repairs;
                        continue;
                    }
                    let load_start =
                        u32::try_from(storage.loads.len()).map_err(|_| SchedulerError::TooLarge)?;
                    storage.loads.extend_from_slice(&storage.scratch);
                    storage.heads.prepare_insert(
                        &mut storage.updated,
                        &storage.loads,
                        &storage.hash_weights,
                    );
                    let id = u32::try_from(storage.updated.len())
                        .map_err(|_| SchedulerError::TooLarge)?;
                    storage.updated.push(ScheduleState {
                        load_start,
                        witness,
                        repairs,
                        aux: storage.heads.get(hash).unwrap_or(NONE),
                    });
                    storage.heads.insert(hash, id);
                }
            }

            if let (true, Some(prices)) = (BOUND, count_bound) {
                let bound = &prices.bound;
                governor.enter(WorkPass::CountBound);
                let checked = storage.updated.len();
                bound_checks += checked as u64;
                if let Err(error) = governor.charge::<true>(checked as u64) {
                    let incumbent = Self::stop_incumbent::<BOUND>(storage);
                    let finished = &storage.witnesses[..layer_witness_start];
                    return Err(self.record_stop(governor, error, incumbent, finished));
                }
                // The frontier's best state becomes the plan to beat when it
                // assigns more.
                let mut best = NONE;
                let mut best_repairs = incumbent_count;
                for state in &storage.updated {
                    if state.repairs > best_repairs {
                        best_repairs = state.repairs;
                        best = state.witness;
                    }
                }
                if best != NONE {
                    storage.incumbent.clear();
                    collect_witness_options(best, &storage.witnesses, &mut storage.incumbent);
                    incumbent_count = best_repairs;
                }
                let next_demand = position + 1;
                let mut kept = 0;

                for index in 0..storage.updated.len() {
                    let state = storage.updated[index];
                    let start = state.load_start as usize;
                    for ((slot, &load), &capacity) in storage
                        .residual
                        .iter_mut()
                        .zip(&storage.loads[start..start + width])
                        .zip(self.capacities.iter())
                    {
                        *slot = capacity - load;
                    }
                    let reach = bound.bound(&storage.residual, next_demand);
                    if u64::from(state.repairs) + u64::from(reach) <= u64::from(incumbent_count) {
                        if storage.bound_witnesses.len() < bound_limit {
                            let load_start = storage.bound_loads.len() as u32;
                            // An element loop: a slice copy of runtime
                            // length would call memcpy in the loop.
                            for coordinate in start..start + width {
                                storage.bound_loads.push(storage.loads[coordinate]);
                            }
                            storage.bound_witnesses.push(BoundWitness {
                                load_start,
                                next_demand: next_demand as u32,
                                repairs: state.repairs,
                                bound: reach,
                            });
                            continue;
                        }
                        bound_exhausted += 1;
                    }
                    storage.updated[kept] = state;
                    kept += 1;
                }
                storage.updated.truncate(kept);
            }

            if graded_antichain {
                std::mem::swap(&mut storage.states, &mut storage.updated);
            } else {
                // Dominance hook: try the certified scan, fall back to all pairs.
                let certified = if storage.updated.len() <= storage.frontier.capacity() {
                    storage.frontier.clear();
                    storage
                        .frontier
                        .extend(storage.updated.iter().map(|state| FrontierState {
                            load_start: state.load_start,
                            repairs: state.repairs,
                        }));
                    governor.enter(WorkPass::Certified);
                    certified_pareto_keep_charged(
                        &mut storage.dominance,
                        &storage.frontier,
                        &storage.loads,
                        &self.capacities,
                        &mut storage.keep,
                        &mut |work| governor.charge::<true>(work),
                    )
                } else {
                    Ok(false)
                };
                let pruned = match certified {
                    Ok(true) => Ok(()),
                    Ok(false) => quadratic_pareto_keep_into(
                        &storage.updated,
                        &storage.loads,
                        width,
                        &mut storage.keep,
                        governor,
                    )
                    .map(|comparisons| quadratic_comparisons += comparisons),
                    Err(error) => Err(error),
                };
                if let Err(error) = pruned {
                    let incumbent = Self::stop_incumbent::<BOUND>(storage);
                    let finished = &storage.witnesses[..layer_witness_start];
                    return Err(self.record_stop(governor, error, incumbent, finished));
                }
                storage.dominance.advance_layer(demand as usize, width);
                storage.states.clear();
                for (index, &keep) in storage.keep.iter().enumerate() {
                    if keep != 0 {
                        storage.states.push(storage.updated[index]);
                    }
                }
                storage.compact_loads.clear();
                for state in &mut storage.states {
                    let old_start = state.load_start as usize;
                    state.load_start = u32::try_from(storage.compact_loads.len())
                        .map_err(|_| SchedulerError::TooLarge)?;
                    storage
                        .compact_loads
                        .extend_from_slice(&storage.loads[old_start..old_start + width]);
                }
                std::mem::swap(&mut storage.loads, &mut storage.compact_loads);
            }

            keep_live_witnesses(storage, layer_witness_start);
            peak_pareto_states = peak_pareto_states
                .max(u32::try_from(storage.states.len()).map_err(|_| SchedulerError::TooLarge)?);
        }

        #[cfg(test)]
        drop(_allocation_guard);

        let best_witness = select_best_witness(
            storage
                .states
                .iter()
                .map(|state| (state.repairs, state.witness)),
            &storage.witnesses,
        );
        let mut chosen = witness_options(best_witness, &storage.witnesses);
        if BOUND && incumbent_count as usize > chosen.len() {
            chosen.clear();
            chosen.extend_from_slice(&storage.incumbent);
            chosen.sort_unstable();
        }
        let assignment: Vec<_> = chosen
            .iter()
            .map(|&(demand, option)| WeightedRepairChoice {
                demand,
                loads: self.option_load_box(option),
            })
            .collect();
        let mut repaired = vec![false; self.families.len()];
        for choice in &assignment {
            repaired[choice.demand as usize] = true;
        }
        let unmatched_demands = repaired
            .iter()
            .enumerate()
            .filter_map(|(demand, &done)| (!done).then_some(demand as u32))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let mut total_loads = vec![0_u64; width];
        for choice in &assignment {
            for (total, &load) in total_loads.iter_mut().zip(&choice.loads) {
                *total += u64::from(load);
            }
        }
        Ok(WeightedParallelRepairResult {
            assignment: assignment.into_boxed_slice(),
            unmatched_demands,
            total_loads: total_loads.into_boxed_slice(),
            transitions_examined,
            pruning_work: storage.dominance.counters().comparisons
                + quadratic_comparisons
                + bound_checks,
            peak_pareto_states,
            dominance: storage.dominance.counters(),
            dominance_layout: storage.dominance.layout().cloned(),
            dominance_witnesses: storage.dominance.witnesses().into(),
            dominance_layer_starts: storage.dominance.layer_starts().into(),
            count_bound: match count_bound {
                Some(count_bound) if BOUND => CountBoundCertificate {
                    multipliers: count_bound.bound.multipliers().into(),
                    denominator: DUAL_DENOMINATOR,
                    order: count_bound.order.clone(),
                    witnesses: storage.bound_witnesses.as_slice().into(),
                    loads: storage.bound_loads.as_slice().into(),
                    checks: bound_checks,
                    capacity_exhausted: bound_exhausted,
                },
                _ => CountBoundCertificate::default(),
            },
        })
    }

    pub fn solve(&self) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let mut workspace = WeightedRepairWorkspace::new();
        self.solve_sparse_with_storage::<false>(
            &mut workspace.sparse,
            &mut Governor::new(ScheduleLimits::UNLIMITED),
        )
    }

    /// Solve with reusable sparse-front storage.
    pub fn solve_sparse_with_workspace(
        &self,
        workspace: &mut WeightedRepairWorkspace,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        self.solve_sparse_with_storage::<true>(
            &mut workspace.sparse,
            &mut Governor::new(ScheduleLimits::UNLIMITED),
        )
    }

    /// Compatibility entry point for callers selecting a parallel backend.
    ///
    /// Sparse front construction remains serial because retained 1/12-worker
    /// controls found no end-to-end crossover. Adaptive dense solves still use
    /// their profitable parallel kernels.
    #[cfg(feature = "parallel")]
    pub fn solve_parallel(&self) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let mut workspace = WeightedRepairWorkspace::new();
        self.solve_sparse_with_storage::<false>(
            &mut workspace.sparse,
            &mut Governor::new(ScheduleLimits::UNLIMITED),
        )
    }

    /// Sparse solve with reusable storage through the parallel compatibility API.
    #[cfg(feature = "parallel")]
    pub fn solve_sparse_parallel_with_workspace(
        &self,
        workspace: &mut WeightedRepairWorkspace,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        self.solve_sparse_with_storage::<true>(
            &mut workspace.sparse,
            &mut Governor::new(ScheduleLimits::UNLIMITED),
        )
    }

    pub fn solve_adaptive(&self) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let mut workspace = WeightedRepairWorkspace::new();
        self.solve_adaptive_governed::<false>(
            &mut workspace,
            &mut Governor::new(ScheduleLimits::UNLIMITED),
        )
    }

    /// Selects the exact backend and parallelizes its profitable independent work.
    #[cfg(feature = "parallel")]
    pub fn solve_adaptive_parallel(&self) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let mut workspace = WeightedRepairWorkspace::new();
        self.solve_adaptive_parallel_with_workspace(&mut workspace)
    }

    /// Parallel adaptive solve with reusable storage for fused dense kernels.
    #[cfg(feature = "parallel")]
    pub fn solve_adaptive_parallel_with_workspace(
        &self,
        workspace: &mut WeightedRepairWorkspace,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        self.solve_adaptive_parallel_limited_with_workspace(workspace, ScheduleLimits::UNLIMITED)
    }

    /// [`Self::solve_adaptive_parallel_with_workspace`] within `limits`.
    #[cfg(feature = "parallel")]
    pub fn solve_adaptive_parallel_limited_with_workspace(
        &self,
        workspace: &mut WeightedRepairWorkspace,
        limits: ScheduleLimits,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let governor = &mut Governor::new(limits);
        workspace.stopped = None;
        let first_fit = self.first_fit_answer().map(Ok);
        let result = first_fit
            .unwrap_or_else(|| match self.recommended_backend() {
                WeightedSchedulerBackend::SparsePareto => {
                    self.solve_sparse_with_storage::<true>(&mut workspace.sparse, governor)
                }
                WeightedSchedulerBackend::DenseLattice => {
                    self.solve_dense_lattice_governed(workspace, true, governor)
                }
            })
            .map_err(|error| self.record_stop(governor, error, &[], &[] as &[ScheduleWitnessNode]));
        workspace.stopped = governor.best.take();
        #[cfg(test)]
        {
            workspace.stop_pass = result.is_err().then_some(governor.pass);
        }
        result
    }

    /// Solves adaptively while retaining narrow dense-kernel allocations.
    pub fn solve_adaptive_with_workspace(
        &self,
        workspace: &mut WeightedRepairWorkspace,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        self.solve_adaptive_limited_with_workspace(workspace, ScheduleLimits::UNLIMITED)
    }

    /// [`Self::solve_adaptive_with_workspace`] within `limits`. The work
    /// limit and the returned `transitions_examined` both count every
    /// transition examined, including those of a counted-type scan that does
    /// not certify before a general backend runs.
    pub fn solve_adaptive_limited_with_workspace(
        &self,
        workspace: &mut WeightedRepairWorkspace,
        limits: ScheduleLimits,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let governor = &mut Governor::new(limits);
        workspace.stopped = None;
        let result = self.solve_adaptive_governed::<true>(workspace, governor);
        workspace.stopped = governor.best.take();
        #[cfg(test)]
        {
            workspace.stop_pass = result.is_err().then_some(governor.pass);
        }
        result
    }

    fn solve_adaptive_governed<const MEASURE_ALLOCATIONS: bool>(
        &self,
        workspace: &mut WeightedRepairWorkspace,
        governor: &mut Governor,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        if let Some(answer) = self.first_fit_answer() {
            return Ok(answer);
        }
        let counted = match self.solve_counted_types_governed(workspace, governor) {
            Ok(CountedTypes::Solved(result)) => return Ok(*result),
            Ok(CountedTypes::Declined { transitions }) => transitions,
            Err(error) => {
                let none = &[] as &[ScheduleWitnessNode];
                return Err(self.record_stop(governor, error, &[], none));
            }
        };
        let mut result = match self.recommended_backend() {
            WeightedSchedulerBackend::SparsePareto => self
                .solve_sparse_with_storage::<MEASURE_ALLOCATIONS>(&mut workspace.sparse, governor),
            WeightedSchedulerBackend::DenseLattice => {
                self.solve_dense_lattice_governed(workspace, false, governor)
            }
        }
        .map_err(|error| self.record_stop(governor, error, &[], &[] as &[ScheduleWitnessNode]))?;
        result.transitions_examined += counted;
        Ok(result)
    }

    pub fn recommended_backend(&self) -> WeightedSchedulerBackend {
        self.recommended_backend
    }

    /// Which dominance relation the sparse frontier decides.
    pub fn dominance_mode(&self) -> DominanceMode {
        self.dominance_mode
    }

    /// Selects the dominance relation the sparse frontier decides.
    ///
    /// [`DominanceMode::Exact`], the default, decides exactly the relation the
    /// all-pairs scan decides and returns the same optimum, repair count, and
    /// witness assignment. [`DominanceMode::Legacy`] runs the all-pairs scan
    /// itself and emits no certificate.
    pub fn set_dominance_mode(&mut self, mode: DominanceMode) {
        self.dominance_mode = mode;
    }

    /// Returns this problem with the given dominance relation selected.
    pub fn with_dominance_mode(mut self, mode: DominanceMode) -> Self {
        self.dominance_mode = mode;
        self
    }

    /// Returns this problem with count-bound pruning on in the sparse
    /// frontier, when a bound can be fitted for it.
    ///
    /// The search then keeps a plan, starting from a first-fit plan and
    /// replaced by the frontier's best state whenever that assigns more, and
    /// deletes every state that a Lagrangian bound on the undecided demands
    /// shows cannot assign more than the plan. The optimal count is
    /// unchanged; the plan returned may be a different optimal plan, and the
    /// work and peak frontier differ. Each deletion is recorded in
    /// [`WeightedParallelRepairResult::count_bound`], and
    /// [`Self::replay_count_bounds`] checks each record's arithmetic. Fitting the bound is cold work,
    /// done once here and bounded by [`COUNT_BOUND_FIT_WORK`].
    ///
    /// A first-fit plan that assigns every demand that has an option that
    /// fits, or as many as the capacity divided by the least load of an option
    /// or the fitted bound allows, is optimal. The adaptive solves
    /// then return it without a search, whichever backend is recommended and
    /// whatever the limits, and its certificate holds one record, of the empty
    /// plan: the bound shows that no plan assigns more. A problem with more
    /// than [`MAX_BOUND_RESOURCES`] resources or [`MAX_BOUND_DEMANDS`] demands
    /// gets such an answer without a record.
    pub fn with_count_bound(mut self) -> Self {
        let start = self.try_first_fit();
        let iterations = self.fit_iterations(COUNT_BOUND_FIT_WORK);
        self.fit_count_bound(start, iterations.max(COUNT_BOUND_MIN_ITERATIONS))
    }

    /// [`Self::with_count_bound`] for a problem that only the adaptive solves
    /// will run. The dense backend does not prune with the bound, which then
    /// serves only to show a first-fit plan optimal, so for it the bound is
    /// fitted only within a share of the states the backend may visit.
    pub(crate) fn with_adaptive_count_bound(mut self) -> Self {
        let start = self.try_first_fit();
        if self.first_fit.is_some() {
            return self;
        }
        let iterations = match self.recommended_backend {
            WeightedSchedulerBackend::SparsePareto => self
                .fit_iterations(COUNT_BOUND_FIT_WORK)
                .max(COUNT_BOUND_MIN_ITERATIONS),
            WeightedSchedulerBackend::DenseLattice => {
                let shell = self.graded_shell_state_space();
                let space = shell.into_iter().chain(self.dense_state_space()).min();
                let states = self.reachable_state_bound(space.unwrap_or(0)) as u64;
                self.fit_iterations(states / COUNT_BOUND_DENSE_SHARE)
            }
        };
        if iterations < COUNT_BOUND_MIN_ITERATIONS {
            return self;
        }
        self.fit_count_bound(start, iterations)
    }

    /// Whether a first-fit plan is known to be optimal, so that the adaptive
    /// solves return it without a search.
    pub(crate) fn first_fit_is_optimal(&self) -> bool {
        self.first_fit.is_some()
    }

    /// The fitting iterations that `work` pays for, counted as
    /// [`COUNT_BOUND_FIT_WORK`] is.
    fn fit_iterations(&self, work: u64) -> u64 {
        let products = self.capacities.len().max(1) as u64 * u64::from(self.option_count).max(1);
        (work / products).min(COUNT_BOUND_MAX_ITERATIONS)
    }

    /// Makes a starting plan, and keeps it as the answer when it meets
    /// [`Self::fixed_price_bound`]. Returns the plan and the number of options
    /// examined.
    fn try_first_fit(&mut self) -> (Plan, u64) {
        let (most, prices) = self.fixed_price_bound();
        let (plan, examined) = self.starting_plan(most);
        if plan.len() == most {
            self.keep_first_fit(&plan, examined, prices);
        }
        (plan, examined)
    }

    fn keep_first_fit(&mut self, plan: &[(u32, u32)], examined: u64, prices: Prices) {
        let mut plan: Box<[(u32, u32)]> = plan.into();
        plan.sort_unstable();
        self.first_fit = Some(FirstFit {
            plan,
            examined,
            prices,
        });
    }

    /// Turns on count-bound pruning at prices fitted in `iterations`, or at
    /// prices of zero when `plan`, made by examining `examined` options,
    /// assigns every demand that has an option. The search starts from `plan`
    /// or from the plan made at the fitted prices, whichever is larger; that
    /// plan is the answer when it meets the fitted bound.
    fn fit_count_bound(mut self, (mut plan, mut examined): (Plan, u64), iterations: u64) -> Self {
        let families = self.materialize_families();
        let multipliers = if plan.len() == self.assignable() {
            Ok(vec![0; self.capacities.len()])
        } else {
            SuffixBound::fit(&self.capacities, &families, iterations as u32)
                .map(|fitted| fitted.multipliers().to_vec())
        };
        // The prices do not depend on the order; the suffix sums do.
        let fitted = multipliers.and_then(|multipliers| {
            let order = self.cheapest_first(&multipliers);
            let ordered: Vec<Vec<Vec<u32>>> = (order.iter())
                .map(|&demand| families[demand as usize].clone())
                .collect();
            Ok(CountBound {
                bound: SuffixBound::from_multipliers(&multipliers, &self.capacities, &ordered)?,
                order: order.into(),
                plan: Box::default(),
            })
        });
        let Ok(mut fitted) = fitted else {
            return self;
        };
        if self.first_fit.is_none() {
            let priced = Filling::new(&self, &[]).ranked(fitted.ranking());
            examined += priced.examined;
            if priced.plan.len() >= plan.len() {
                plan = priced.plan;
            }
            if plan.len() >= fitted.bound.bound(&self.capacities, 0) as usize {
                let prices = Prices {
                    multipliers: fitted.bound.multipliers().into(),
                    denominator: DUAL_DENOMINATOR,
                };
                self.keep_first_fit(&plan, examined, prices);
            }
        }
        fitted.plan = plan.into();
        self.count_bound = Some(fitted);
        self
    }

    /// Whether the sparse frontier prunes with a count bound.
    pub fn count_bound_enabled(&self) -> bool {
        self.count_bound.is_some()
    }

    /// Checks that the plan of `result`, a sparse solve of this problem, fits,
    /// and checks the arithmetic of each of its count-bound deletion records
    /// against that plan, as [`replay_bound_witnesses`] describes. This is a
    /// per-record check in the scope of
    /// [`WeightedParallelRepairResult::replay_dominance`], not a proof that the
    /// plan is optimal. Returns the number of records checked; a result
    /// without records checks only its plan.
    pub fn replay_count_bounds(
        &self,
        result: &WeightedParallelRepairResult,
    ) -> Result<u64, BoundReplayError> {
        let certificate = &result.count_bound;
        let materialized = self.materialize_families();
        // The records name positions of the search order; without one the
        // order is the demands'.
        let order: Vec<u32> = match certificate.order.is_empty() {
            true => (0..materialized.len() as u32).collect(),
            false => certificate.order.to_vec(),
        };
        let mut position_of = vec![u32::MAX; materialized.len()];
        for (position, &demand) in order.iter().enumerate() {
            let slot = position_of
                .get_mut(demand as usize)
                .filter(|slot| **slot == u32::MAX)
                .ok_or(BoundReplayError::OrderNotPermutation)?;
            *slot = position as u32;
        }
        if order.len() != materialized.len() {
            return Err(BoundReplayError::OrderNotPermutation);
        }
        let families: Vec<Vec<Vec<u32>>> = (order.iter())
            .map(|&demand| materialized[demand as usize].clone())
            .collect();
        let mut plan = Vec::with_capacity(result.assignment.len());
        for choice in &result.assignment {
            let position =
                *position_of
                    .get(choice.demand as usize)
                    .ok_or(BoundReplayError::UnknownJob {
                        demand: choice.demand,
                        jobs: materialized.len(),
                    })?;
            let option = families[position as usize]
                .iter()
                .position(|loads| **loads == *choice.loads)
                .ok_or(BoundReplayError::Plan(BoundError::NotAnOption))?;
            plan.push(BoundChoice {
                demand: position,
                option: option as u32,
            });
        }
        replay_bound_witnesses(
            &self.capacities,
            &families,
            &plan,
            &certificate.multipliers,
            certificate.denominator,
            &certificate.witnesses,
            &certificate.loads,
        )
    }

    /// The dense kernel that solves this problem, or `None` when every one
    /// would refuse it as too large. The recommendation and the dispatch both
    /// read it, so no backend that refuses is recommended.
    fn dense_route(&self) -> Option<DenseRoute> {
        let narrow = dense_packed_bits(&self.capacities).is_some_and(|bits| bits <= 64);
        let graded = narrow
            && self
                .graded_repair_upper_bound()
                .is_some_and(|repairs| repairs <= u8::MAX as usize);
        if self.dense_state_space().is_none() {
            return (graded && self.graded_shell.is_some()).then_some(DenseRoute::Shell);
        }
        Some(match (graded, narrow) {
            (true, _) => DenseRoute::Narrow,
            (false, true) => DenseRoute::General,
            (false, false) => DenseRoute::Wide,
        })
    }

    fn compute_recommended_backend(&self) -> WeightedSchedulerBackend {
        let state_space = match self.dense_route() {
            None => return WeightedSchedulerBackend::SparsePareto,
            Some(DenseRoute::Shell) => self.graded_shell_state_space(),
            Some(_) => self.dense_state_space(),
        };
        let state_space = state_space.expect("a dense route has a state space");
        let threshold = if self.positive_grading.is_some() {
            let denominator = if dense_packed_bits(&self.capacities).is_some_and(|bits| bits <= 64)
            {
                DENSE_GRADED_NARROW_OCCUPANCY_DENOMINATOR
            } else {
                DENSE_ANTICHAIN_OCCUPANCY_DENOMINATOR
            };
            state_space.div_ceil(denominator)
        } else {
            ceil_sqrt(state_space).saturating_mul(DENSE_REACHABLE_BOUND_MARGIN)
        };
        if self.reachable_state_bound(threshold) >= threshold {
            WeightedSchedulerBackend::DenseLattice
        } else {
            WeightedSchedulerBackend::SparsePareto
        }
    }

    fn reachable_state_bound(&self, limit: usize) -> usize {
        self.families.iter().fold(1usize, |bound, family| {
            bound
                .saturating_mul((family.option_len as usize).saturating_add(1))
                .min(limit)
        })
    }

    fn dense_state_space(&self) -> Option<usize> {
        (self.dense_state_space != 0).then_some(self.dense_state_space as usize)
    }

    fn compute_dense_state_space(&self) -> Option<usize> {
        self.capacities
            .iter()
            .try_fold(1usize, |product, &capacity| {
                let extent = (capacity as usize).checked_add(1)?;
                let product = product.checked_mul(extent)?;
                (product <= MAX_DENSE_LATTICE_STATES).then_some(product)
            })
    }

    pub fn positive_grading(&self) -> Option<&PositiveGradingCertificate> {
        self.positive_grading.as_ref()
    }

    /// Exact number of capacity-feasible load vectors across every attainable
    /// repair-depth grade retained by the shell address space.
    pub fn graded_shell_state_space(&self) -> Option<usize> {
        self.graded_shell
            .as_ref()
            .map(|shell| shell.state_space as usize)
    }

    fn graded_repair_upper_bound(&self) -> Option<usize> {
        let grading = self.positive_grading.as_ref()?;
        let capacity_mass = self
            .capacities
            .iter()
            .zip(&grading.weights)
            .try_fold(0u64, |sum, (&capacity, &weight)| {
                sum.checked_add(u64::from(capacity) * u64::from(weight))
            })?;
        let repairs = (capacity_mass / grading.option_mass).min(self.families.len() as u64);
        Some(repairs as usize)
    }

    fn certify_positive_grading(&self, weights: &[u32]) -> Option<PositiveGradingCertificate> {
        if weights.len() != self.capacities.len() || weights.contains(&0) {
            return None;
        }
        (self.option_count != 0).then_some(())?;
        let expected =
            weights
                .iter()
                .enumerate()
                .try_fold(0u64, |sum, (coordinate, &weight)| {
                    sum.checked_add(
                        u64::from(self.option_load_coordinate(0, coordinate)) * u64::from(weight),
                    )
                })?;
        if expected == 0 {
            return None;
        }
        (0..self.option_count as usize)
            .all(|option| {
                weights
                    .iter()
                    .enumerate()
                    .try_fold(0u64, |sum, (coordinate, &weight)| {
                        sum.checked_add(
                            u64::from(self.option_load_coordinate(option as u32, coordinate))
                                * u64::from(weight),
                        )
                    })
                    == Some(expected)
            })
            .then(|| PositiveGradingCertificate {
                weights: weights.into(),
                option_mass: expected,
            })
    }

    fn compute_graded_shell_layout(&self) -> Option<GradedShellLayout> {
        let grading = self.positive_grading.as_ref()?;
        let maximum_repairs = self.graded_repair_upper_bound()?;
        if maximum_repairs > u8::MAX as usize {
            return None;
        }
        let maximum_mass = u64::try_from(maximum_repairs)
            .ok()?
            .checked_mul(grading.option_mass)?;
        let maximum_mass = usize::try_from(maximum_mass).ok()?;
        let mass_stride = maximum_mass.checked_add(1)?;
        let rows = self.capacities.len().checked_add(1)?;
        let cells = rows.checked_mul(mass_stride)?;
        if cells > MAX_GRADED_SHELL_TABLE_CELLS {
            return None;
        }
        let count_limit = MAX_DENSE_LATTICE_STATES as u64 + 1;
        let mut suffix_counts = vec![0u32; cells];
        let mut rank_prefixes = vec![0u64; cells];
        suffix_counts[self.capacities.len() * mass_stride] = 1;
        for coordinate in (0..self.capacities.len()).rev() {
            let weight = grading.weights[coordinate] as usize;
            let capacity = self.capacities[coordinate] as usize;
            let residue_count = weight.min(mass_stride);
            for residue in 0..residue_count {
                let mut prefix = 0u64;
                for (step, mass) in (residue..=maximum_mass).step_by(weight).enumerate() {
                    prefix += u64::from(suffix_counts[(coordinate + 1) * mass_stride + mass]);
                    rank_prefixes[coordinate * mass_stride + mass] = prefix;
                    let expired = (step > capacity).then(|| {
                        rank_prefixes[coordinate * mass_stride + mass - (capacity + 1) * weight]
                    });
                    suffix_counts[coordinate * mass_stride + mass] =
                        (prefix - expired.unwrap_or(0)).min(count_limit) as u32;
                }
            }
        }
        let mut depth_offsets = Vec::with_capacity(maximum_repairs + 1);
        let mut state_space = 0u64;
        for repairs in 0..=maximum_repairs {
            depth_offsets.push(u32::try_from(state_space).ok()?);
            let mass = u64::try_from(repairs)
                .ok()?
                .checked_mul(grading.option_mass)?;
            let mass = usize::try_from(mass).ok()?;
            state_space = state_space.checked_add(u64::from(suffix_counts[mass]))?;
            if state_space > MAX_DENSE_LATTICE_STATES as u64 {
                return None;
            }
        }
        Some(GradedShellLayout {
            mass_stride: u32::try_from(mass_stride).ok()?,
            rank_prefixes: rank_prefixes.into_boxed_slice(),
            depth_offsets: depth_offsets.into_boxed_slice(),
            state_space: u32::try_from(state_space).ok()?,
        })
    }

    // Out of line, so that the other dense kernels in the caller take no
    // registers from this loop.
    #[inline(never)]
    fn solve_graded_dense_narrow<const SHELL: bool>(
        &self,
        workspace: &mut WeightedRepairWorkspace,
        governor: &mut Governor,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        debug_assert!(self.positive_grading.is_some());
        let width = self.capacities.len();
        let shell = SHELL.then_some(self.graded_shell.as_ref()).flatten();
        let dense_state_space = if let Some(shell) = shell {
            shell.state_space as usize
        } else {
            self.dense_state_space().ok_or(SchedulerError::TooLarge)?
        };
        let WeightedRepairWorkspace {
            strides,
            option_deltas,
            packed_shifts,
            option_packed,
            states,
            updated,
            seen,
            witnesses,
            lex_codes,
            best_options,
            repaired,
            total_loads,
            ..
        } = workspace;
        strides.clear();
        if strides.capacity() < width {
            strides.reserve_exact(width);
        }
        let mut product = 1usize;
        for &capacity in &self.capacities {
            // The shell ranks states by their loads. Its capacity box can
            // pass `usize`, so its strides, which it does not use, stay zero.
            if SHELL {
                strides.push(0);
                continue;
            }
            strides.push(product);
            let extent = (capacity as usize)
                .checked_add(1)
                .ok_or(SchedulerError::TooLarge)?;
            product = product
                .checked_mul(extent)
                .ok_or(SchedulerError::TooLarge)?;
        }
        if !SHELL {
            debug_assert_eq!(product, dense_state_space);
        }
        option_deltas.clear();
        if option_deltas.capacity() < self.option_count as usize {
            option_deltas.reserve_exact(self.option_count as usize);
        }
        for option in 0..self.option_count as usize {
            option_deltas.push(
                strides
                    .iter()
                    .enumerate()
                    .map(|(coordinate, &stride)| {
                        self.option_load_coordinate(option as u32, coordinate) as usize * stride
                    })
                    .sum::<usize>(),
            );
        }
        packed_shifts.clear();
        if packed_shifts.capacity() < width {
            packed_shifts.reserve_exact(width);
        }
        let mut shift = 0u32;
        let mut bias = 0u64;
        let mut guard = 0u64;
        for &capacity in &self.capacities {
            let value_bits = (u64::from(capacity) + 1)
                .next_power_of_two()
                .trailing_zeros();
            let lane_bits = value_bits + 1;
            if shift.checked_add(lane_bits).is_none_or(|end| end > 64) {
                return Err(SchedulerError::TooLarge);
            }
            packed_shifts.push(shift);
            let lane_limit = 1u64 << value_bits;
            bias |= (lane_limit - 1 - u64::from(capacity)) << shift;
            guard |= lane_limit << shift;
            shift += lane_bits;
        }
        option_packed.clear();
        if option_packed.capacity() < self.option_count as usize {
            option_packed.reserve_exact(self.option_count as usize);
        }
        for option in 0..self.option_count as usize {
            option_packed.push(
                packed_shifts
                    .iter()
                    .enumerate()
                    .map(|(coordinate, &shift)| {
                        u64::from(self.option_load_coordinate(option as u32, coordinate)) << shift
                    })
                    .sum(),
            );
        }
        let lex_base = u64::from(self.option_count) + 1;
        let maximum_repairs = self.graded_repair_upper_bound();
        debug_assert!(maximum_repairs.is_some_and(|repairs| repairs <= u8::MAX as usize));
        let lex_codes_fit = maximum_repairs.is_some_and(|repairs| {
            (0..repairs)
                .try_fold(1u64, |span, _| span.checked_mul(lex_base))
                .is_some()
        });

        states.clear();
        states.push(GradedDenseState {
            packed_loads: 0,
            witness: NONE,
            key_repairs: 0,
        });
        updated.clear();
        let seen_words = dense_state_space.div_ceil(u64::BITS as usize);
        seen.resize(seen_words, 0);
        seen.fill(0);
        seen[0] = 1;
        witnesses.clear();
        let mut transitions_examined = 0u64;
        let mut peak_pareto_states = 1u32;

        for family in self.families.iter().copied() {
            governor.enter(WorkPass::Layer);
            governor.charge_layer::<false>(states.len(), family.option_len)?;
            let capacity = states
                .len()
                .saturating_mul((family.option_len as usize).saturating_add(1))
                .min(dense_state_space);
            updated.clear();
            if updated.capacity() < capacity {
                updated.reserve_exact(capacity);
            }
            updated.extend_from_slice(states);
            let option_end = family.option_start + family.option_len;
            let rows = family.option_start as usize..option_end as usize;
            // One zipped row for each option of the family, so that the loop
            // checks no table bounds.
            let packed = &option_packed[rows.clone()];
            let deltas = &option_deltas[rows];
            for state in states.iter() {
                let repairs = state.repairs();
                for ((option, &packed), &delta) in
                    (family.option_start..option_end).zip(packed).zip(deltas)
                {
                    transitions_examined += 1;
                    let packed_loads = state.packed_loads + packed;
                    if (packed_loads + bias) & guard != 0 {
                        continue;
                    }
                    let key = if let Some(shell) = shell {
                        shell.rank_packed(
                            packed_loads,
                            packed_shifts,
                            &self.capacities,
                            self.positive_grading.as_ref().expect("checked grading"),
                            repairs as usize + 1,
                        )? as usize
                    } else {
                        state.key() as usize + delta
                    };
                    let seen_word = key / u64::BITS as usize;
                    let seen_bit = 1u64 << (key % u64::BITS as usize);
                    if seen[seen_word] & seen_bit != 0 {
                        continue;
                    }
                    let witness =
                        u32::try_from(witnesses.len()).map_err(|_| SchedulerError::TooLarge)?;
                    if witness >= GRADED_PARENT_NONE {
                        return Err(SchedulerError::TooLarge);
                    }
                    witnesses.push(GradedWitnessNode {
                        parent: state.witness,
                        option,
                    });
                    let key = u32::try_from(key).map_err(|_| SchedulerError::TooLarge)?;
                    debug_assert_eq!(key & !GRADED_KEY_MASK, 0);
                    updated.push(GradedDenseState {
                        packed_loads,
                        witness,
                        key_repairs: key | ((repairs + 1) << 24),
                    });
                    seen[seen_word] |= seen_bit;
                }
            }
            std::mem::swap(states, updated);
            peak_pareto_states = peak_pareto_states
                .max(u32::try_from(states.len()).map_err(|_| SchedulerError::TooLarge)?);
        }

        lex_codes.clear();
        if lex_codes_fit {
            if lex_codes.capacity() < witnesses.len() {
                lex_codes.reserve_exact(witnesses.len());
            }
            for node in witnesses.iter().copied() {
                let parent_code = if node.parent == NONE {
                    0
                } else {
                    lex_codes[node.parent as usize]
                };
                lex_codes.push(
                    parent_code
                        .checked_mul(lex_base)
                        .and_then(|code| code.checked_add(u64::from(node.option) + 1))
                        .expect("prechecked lexicographic code span"),
                );
            }
        }

        let mut best = states[0];
        let mut best_repairs = best.repairs();
        if lex_codes_fit {
            let mut best_code = 0u64;
            for &state in &states[1..] {
                let repairs = state.repairs();
                let code = if state.witness == NONE {
                    0
                } else {
                    lex_codes[state.witness as usize]
                };
                if repairs > best_repairs || repairs == best_repairs && code > best_code {
                    best = state;
                    best_repairs = repairs;
                    best_code = code;
                }
            }
        } else {
            for &state in &states[1..] {
                let repairs = state.repairs();
                if repairs > best_repairs
                    || repairs == best_repairs
                        && compare_graded_witnesses(state.witness, best.witness, witnesses).is_gt()
                {
                    best = state;
                    best_repairs = repairs;
                }
            }
        }
        debug_assert_eq!(best_repairs, best.repairs());
        best_options.clear();
        if best_options.capacity() < best_repairs as usize {
            best_options.reserve_exact(best_repairs as usize);
        }
        let mut cursor = best.witness;
        while cursor != NONE {
            let node = witnesses[cursor as usize];
            let demand = self
                .families
                .iter()
                .position(|family| {
                    node.option >= family.option_start
                        && node.option < family.option_start + family.option_len
                })
                .ok_or(SchedulerError::TooLarge)?;
            best_options.push((
                u32::try_from(demand).map_err(|_| SchedulerError::TooLarge)?,
                node.option,
            ));
            cursor = node.parent;
        }
        best_options.reverse();
        let assignment = best_options
            .iter()
            .map(|&(demand, option)| WeightedRepairChoice {
                demand,
                loads: self.option_load_box(option),
            })
            .collect::<Vec<_>>();
        repaired.resize(self.families.len(), false);
        repaired.fill(false);
        total_loads.resize(width, 0);
        total_loads.fill(0);
        for choice in &assignment {
            repaired[choice.demand as usize] = true;
            for (total, &load) in total_loads.iter_mut().zip(&choice.loads) {
                *total += u64::from(load);
            }
        }
        let unmatched_demands = repaired
            .iter()
            .enumerate()
            .filter_map(|(demand, &done)| (!done).then_some(demand as u32))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Ok(WeightedParallelRepairResult {
            assignment: assignment.into_boxed_slice(),
            unmatched_demands,
            total_loads: total_loads.clone().into_boxed_slice(),
            transitions_examined,
            pruning_work: 0,
            peak_pareto_states,
            dominance: DominanceCounters::default(),
            dominance_layout: None,
            dominance_witnesses: Box::default(),
            dominance_layer_starts: Box::default(),
            count_bound: CountBoundCertificate::default(),
        })
    }

    /// Exact counted-type reduction for instances that repeat a small number of
    /// distinct demand families many times.
    ///
    /// Demands whose compiled option sets are identical are interchangeable, so
    /// the optimum depends on the multiset of types rather than on the
    /// individual demands. This solves the relaxation in which each type may be
    /// used any number of times: a dynamic program over the capacity lattice
    /// whose cost is the lattice size times the number of distinct options, and
    /// therefore independent of the demand count. It then checks the recovered
    /// witness against the true multiplicities. A witness that respects every
    /// multiplicity is feasible for the original problem, and since the
    /// relaxation's optimum is an upper bound on the original optimum, such a
    /// witness is exactly optimal. The check is what makes the reduction sound;
    /// nothing here assumes the multiplicities are large.
    ///
    /// Returns `Ok(None)` when the reduction does not apply or does not
    /// certify, in which case the caller uses a general backend. A `None` costs
    /// only the dynamic program, never correctness.
    pub fn solve_counted_types(
        &self,
    ) -> Result<Option<WeightedParallelRepairResult>, SchedulerError> {
        let mut workspace = WeightedRepairWorkspace::new();
        self.solve_counted_types_with_workspace(&mut workspace)
    }

    /// Counted-type reduction reusing caller-owned storage.
    ///
    /// Every buffer is cleared and resized in place, and the dynamic-programming
    /// scan itself allocates nothing, so a warm workspace makes a repeat solve
    /// of the same shape allocation-free.
    pub fn solve_counted_types_with_workspace(
        &self,
        workspace: &mut WeightedRepairWorkspace,
    ) -> Result<Option<WeightedParallelRepairResult>, SchedulerError> {
        match self.solve_counted_types_governed(
            workspace,
            &mut Governor::new(ScheduleLimits::UNLIMITED),
        )? {
            CountedTypes::Solved(result) => Ok(Some(*result)),
            CountedTypes::Declined { .. } => Ok(None),
        }
    }

    fn solve_counted_types_governed(
        &self,
        workspace: &mut WeightedRepairWorkspace,
        governor: &mut Governor,
    ) -> Result<CountedTypes, SchedulerError> {
        let width = self.capacities.len();
        if width == 0 || self.families.is_empty() {
            return Ok(CountedTypes::Declined { transitions: 0 });
        }
        let Some(state_space) = self.dense_state_space() else {
            return Ok(CountedTypes::Declined { transitions: 0 });
        };
        let storage = &mut workspace.counted;

        // Group families by their compiled option list. Compilation
        // canonicalizes each family to a Pareto-minimal antichain in a fixed
        // order, so identical demands produce identical keys. At most
        // COUNTED_TYPE_MAX_KINDS distinct keys are ever retained, so grouping is
        // a bounded linear scan and needs no hash map.
        storage.kind_key.clear();
        storage.kind_key_offset.clear();
        storage.kind_representative.clear();
        storage.kind_count.clear();
        storage.kind_of_demand.clear();
        storage.kind_key_offset.push(0);
        for family in self.families.iter() {
            storage.key_scratch.clear();
            let option_end = family.option_start + family.option_len;
            for option in family.option_start..option_end {
                for coordinate in 0..width {
                    storage
                        .key_scratch
                        .push(self.option_load_coordinate(option, coordinate));
                }
            }
            let mut found = None;
            for kind in 0..storage.kind_representative.len() {
                let start = storage.kind_key_offset[kind] as usize;
                let end = storage.kind_key_offset[kind + 1] as usize;
                if storage.kind_key[start..end] == storage.key_scratch[..] {
                    found = Some(kind);
                    break;
                }
            }
            match found {
                Some(kind) => {
                    storage.kind_count[kind] += 1;
                    storage.kind_of_demand.push(kind as u32);
                }
                None => {
                    if storage.kind_representative.len() == COUNTED_TYPE_MAX_KINDS {
                        return Ok(CountedTypes::Declined { transitions: 0 });
                    }
                    storage
                        .kind_of_demand
                        .push(storage.kind_representative.len() as u32);
                    storage.kind_key.extend_from_slice(&storage.key_scratch);
                    storage.kind_key_offset.push(
                        u32::try_from(storage.kind_key.len())
                            .map_err(|_| SchedulerError::TooLarge)?,
                    );
                    storage.kind_representative.push(*family);
                    storage.kind_count.push(1);
                }
            }
        }
        let kinds = storage.kind_representative.len();

        // Profitability gate: the reduction pays for itself only when families
        // repeat heavily. Instances whose families are mostly distinct keep the
        // general backends and their recorded work counts unchanged.
        if self.families.len() < COUNTED_TYPE_MIN_REPETITION * kinds {
            return Ok(CountedTypes::Declined { transitions: 0 });
        }

        storage.strides.clear();
        storage.strides.resize(width, 0);
        let mut stride = 1u64;
        for coordinate in 0..width {
            storage.strides[coordinate] = stride;
            stride *= u64::from(self.capacities[coordinate]) + 1;
        }

        // Flatten the distinct options and their lattice deltas. A zero-load
        // option would be a self-loop in the forward scan; such an instance is
        // left to the general backends.
        storage.option_kind.clear();
        storage.option_index.clear();
        storage.option_delta.clear();
        storage.option_loads.clear();
        for kind in 0..kinds {
            let family = storage.kind_representative[kind];
            let option_end = family.option_start + family.option_len;
            for option in family.option_start..option_end {
                let mut delta = 0u64;
                let mut fits = true;
                for coordinate in 0..width {
                    let load = u64::from(self.option_load_coordinate(option, coordinate));
                    if load > u64::from(self.capacities[coordinate]) {
                        fits = false;
                        break;
                    }
                    delta += load * storage.strides[coordinate];
                }
                if !fits {
                    continue;
                }
                // A zero-load option would be a self-loop in the forward scan;
                // such an instance is left to the general backends.
                if delta == 0 {
                    return Ok(CountedTypes::Declined { transitions: 0 });
                }
                storage
                    .option_kind
                    .push(u32::try_from(kind).map_err(|_| SchedulerError::TooLarge)?);
                storage.option_index.push(option);
                storage.option_delta.push(delta);
                for coordinate in 0..width {
                    storage
                        .option_loads
                        .push(self.option_load_coordinate(option, coordinate));
                }
            }
        }
        if storage.option_kind.is_empty() {
            return Ok(CountedTypes::Declined { transitions: 0 });
        }

        const UNREACHABLE: u32 = u32::MAX;
        storage.best.clear();
        storage.best.resize(state_space, UNREACHABLE);
        storage.arrival.clear();
        storage.arrival.resize(state_space, UNREACHABLE);
        storage.best[0] = 0;
        let mut transitions_examined = 0u64;
        let mut reachable = 0u32;
        let slots = storage.option_kind.len();

        // The guard is scoped to the scan alone: witness reconstruction and
        // result construction below own their output and must allocate.
        {
            #[cfg(test)]
            let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();

            // Work is charged after each block of states, so a limit is
            // checked without a branch in the per-state loop.
            let mut charged = 0_u64;
            for block_start in (0..state_space).step_by(COUNTED_SCAN_BLOCK) {
                for key in block_start..(block_start + COUNTED_SCAN_BLOCK).min(state_space) {
                    let repairs = storage.best[key];
                    if repairs == UNREACHABLE {
                        continue;
                    }
                    reachable += 1;
                    for slot in 0..slots {
                        let next = key as u64 + storage.option_delta[slot];
                        if next >= state_space as u64 {
                            continue;
                        }
                        let next = next as usize;
                        // A mixed-radix add is a real transition only when no
                        // coordinate carried into the next digit.
                        let mut feasible = true;
                        for coordinate in 0..width {
                            let radix = u64::from(self.capacities[coordinate]) + 1;
                            let used = key as u64 / storage.strides[coordinate] % radix;
                            let load = u64::from(storage.option_loads[slot * width + coordinate]);
                            if used + load >= radix {
                                feasible = false;
                                break;
                            }
                        }
                        if !feasible {
                            continue;
                        }
                        transitions_examined += 1;
                        if storage.best[next] == UNREACHABLE || storage.best[next] < repairs + 1 {
                            storage.best[next] = repairs + 1;
                            storage.arrival[next] = slot as u32;
                        }
                    }
                }
                governor.enter(WorkPass::CountedTypes);
                governor.charge::<false>(transitions_examined - charged)?;
                charged = transitions_examined;
            }
        }

        let mut optimum = 0u32;
        let mut optimum_key = 0usize;
        for (key, &repairs) in storage.best.iter().enumerate() {
            if repairs != UNREACHABLE && repairs > optimum {
                optimum = repairs;
                optimum_key = key;
            }
        }

        // Walk the witness back and count how many demands of each type it uses.
        storage.used.clear();
        storage.used.resize(kinds, 0);
        storage.chosen.clear();
        let mut cursor = optimum_key;
        while cursor != 0 {
            let slot = storage.arrival[cursor];
            if slot == UNREACHABLE {
                return Ok(CountedTypes::Declined {
                    transitions: transitions_examined,
                });
            }
            let slot = slot as usize;
            storage.used[storage.option_kind[slot] as usize] += 1;
            storage.chosen.push(slot as u32);
            cursor -= storage.option_delta[slot] as usize;
        }

        // The certificate: the relaxation drops each type's multiplicity bound,
        // so its optimum is an upper bound on the true optimum. A relaxed
        // witness that respects every multiplicity is feasible for the original
        // problem, and therefore exactly optimal. Without this check the answer
        // would be an upper bound only, so a failure declines rather than
        // returns.
        for kind in 0..kinds {
            if storage.used[kind] > storage.kind_count[kind] {
                return Ok(CountedTypes::Declined {
                    transitions: transitions_examined,
                });
            }
        }

        storage.taken.clear();
        storage.taken.resize(kinds, 0);
        storage.total_loads.clear();
        storage.total_loads.resize(width, 0);
        let mut assignment = Vec::with_capacity(storage.chosen.len());
        // Hand each used type its own demands, in increasing demand order.
        for index in 0..storage.chosen.len() {
            let slot = storage.chosen[index] as usize;
            let kind = storage.option_kind[slot];
            let mut demand = u32::MAX;
            let mut seen = 0u32;
            for (candidate, &owner) in storage.kind_of_demand.iter().enumerate() {
                if owner == kind {
                    if seen == storage.taken[kind as usize] {
                        demand = candidate as u32;
                        break;
                    }
                    seen += 1;
                }
            }
            if demand == u32::MAX {
                return Ok(CountedTypes::Declined {
                    transitions: transitions_examined,
                });
            }
            storage.taken[kind as usize] += 1;
            let loads = self.option_load_box(storage.option_index[slot]);
            for (total, &load) in storage.total_loads.iter_mut().zip(loads.iter()) {
                *total += u64::from(load);
            }
            assignment.push(WeightedRepairChoice { demand, loads });
        }
        assignment.sort_unstable_by_key(|choice| choice.demand);

        let mut unmatched_demands = Vec::with_capacity(self.families.len() - assignment.len());
        let mut next = 0usize;
        for demand in 0..self.families.len() as u32 {
            if next < assignment.len() && assignment[next].demand == demand {
                next += 1;
            } else {
                unmatched_demands.push(demand);
            }
        }

        Ok(CountedTypes::Solved(Box::new(
            WeightedParallelRepairResult {
                assignment: assignment.into_boxed_slice(),
                unmatched_demands: unmatched_demands.into_boxed_slice(),
                total_loads: storage.total_loads.clone().into_boxed_slice(),
                transitions_examined,
                pruning_work: 0,
                peak_pareto_states: reachable,
                dominance: DominanceCounters::default(),
                dominance_layout: None,
                dominance_witnesses: Box::default(),
                dominance_layer_starts: Box::default(),
                count_bound: CountBoundCertificate::default(),
            },
        )))
    }

    pub fn solve_dense_lattice(&self) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let mut workspace = WeightedRepairWorkspace::new();
        self.solve_dense_lattice_with_workspace(&mut workspace)
    }

    /// Solves with the dense backend while retaining narrow-kernel allocations.
    pub fn solve_dense_lattice_with_workspace(
        &self,
        workspace: &mut WeightedRepairWorkspace,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        self.solve_dense_lattice_governed(
            workspace,
            false,
            &mut Governor::new(ScheduleLimits::UNLIMITED),
        )
    }

    /// The graded narrow kernel is serial; `parallel` selects the parallel
    /// Pareto passes of the general dense kernel.
    fn solve_dense_lattice_governed(
        &self,
        workspace: &mut WeightedRepairWorkspace,
        parallel: bool,
        governor: &mut Governor,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        match self.dense_route().ok_or(SchedulerError::TooLarge)? {
            DenseRoute::Narrow => self.solve_graded_dense_narrow::<false>(workspace, governor),
            DenseRoute::Shell => self.solve_graded_dense_narrow::<true>(workspace, governor),
            DenseRoute::General => return self.solve_impl::<true, true, false>(parallel, governor),
            DenseRoute::Wide => return self.solve_impl::<true, true, true>(parallel, governor),
        }
        // The graded kernel stops only between layers and leaves its tree in
        // the workspace.
        .map_err(|error| self.record_stop(governor, error, &[], &workspace.witnesses))
    }

    #[doc(hidden)]
    pub fn solve_graded_shell_with_workspace(
        &self,
        workspace: &mut WeightedRepairWorkspace,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        if dense_packed_bits(&self.capacities).is_none_or(|bits| bits > 64)
            || self.graded_shell.is_none()
        {
            return Err(SchedulerError::TooLarge);
        }
        self.solve_graded_dense_narrow::<true>(
            workspace,
            &mut Governor::new(ScheduleLimits::UNLIMITED),
        )
    }

    #[doc(hidden)]
    pub fn solve_dense_lattice_unpacked(
        &self,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        self.solve_impl::<true, false, false>(false, &mut Governor::new(ScheduleLimits::UNLIMITED))
    }

    #[doc(hidden)]
    pub fn solve_dense_lattice_wide(&self) -> Result<WeightedParallelRepairResult, SchedulerError> {
        self.solve_impl::<true, true, true>(false, &mut Governor::new(ScheduleLimits::UNLIMITED))
    }

    pub fn solve_mixed_radix(&self) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let width = self.capacities.len();
        let mut strides = Vec::with_capacity(width);
        let mut state_space = 1u64;
        for &capacity in &self.capacities {
            strides.push(state_space);
            state_space = state_space
                .checked_mul(u64::from(capacity) + 1)
                .ok_or(SchedulerError::TooLarge)?;
        }
        let mut option_deltas = Vec::with_capacity(self.option_count as usize);
        for option in 0..self.option_count as usize {
            let delta = strides
                .iter()
                .enumerate()
                .try_fold(0u64, |sum, (coordinate, &stride)| {
                    sum.checked_add(
                        u64::from(self.option_load_coordinate(option as u32, coordinate)) * stride,
                    )
                })
                .ok_or(SchedulerError::TooLarge)?;
            option_deltas.push(delta);
        }

        let mut witnesses = Vec::<ScheduleWitnessNode>::new();
        let mut states = vec![MixedRadixState {
            key: 0,
            witness: NONE,
            repairs: 0,
        }];
        let mut transitions_examined = 0u64;
        let mut peak_pareto_states = 1u32;

        for (demand, family) in self.families.iter().copied().enumerate() {
            let mut updated = states.clone();
            let mut index = FxHashMap::<u64, u32>::default();
            for (state_id, state) in updated.iter().enumerate() {
                index.insert(
                    state.key,
                    u32::try_from(state_id).map_err(|_| SchedulerError::TooLarge)?,
                );
            }
            for state in &states {
                let option_start = family.option_start;
                let option_end = option_start + family.option_len;
                for option in option_start..option_end {
                    transitions_examined += 1;
                    let feasible = (0..width).all(|coordinate| {
                        let load = self.option_load_coordinate(option, coordinate);
                        let radix = u64::from(self.capacities[coordinate]) + 1;
                        let used = state.key / strides[coordinate] % radix;
                        u64::from(load) <= u64::from(self.capacities[coordinate]) - used
                    });
                    if !feasible {
                        continue;
                    }
                    let key = state.key + option_deltas[option as usize];
                    let repairs = state.repairs + 1;
                    if let Some(&incumbent) = index.get(&key) {
                        if updated[incumbent as usize].repairs >= repairs {
                            continue;
                        }
                        let witness =
                            u32::try_from(witnesses.len()).map_err(|_| SchedulerError::TooLarge)?;
                        witnesses.push(ScheduleWitnessNode {
                            parent: state.witness,
                            demand: u32::try_from(demand).map_err(|_| SchedulerError::TooLarge)?,
                            option,
                            repairs,
                        });
                        updated[incumbent as usize].repairs = repairs;
                        updated[incumbent as usize].witness = witness;
                    } else {
                        let witness =
                            u32::try_from(witnesses.len()).map_err(|_| SchedulerError::TooLarge)?;
                        witnesses.push(ScheduleWitnessNode {
                            parent: state.witness,
                            demand: u32::try_from(demand).map_err(|_| SchedulerError::TooLarge)?,
                            option,
                            repairs,
                        });
                        let state_id =
                            u32::try_from(updated.len()).map_err(|_| SchedulerError::TooLarge)?;
                        updated.push(MixedRadixState {
                            key,
                            witness,
                            repairs,
                        });
                        index.insert(key, state_id);
                    }
                }
            }

            // Keys are distinct and grow with every load, so only a state with
            // a smaller key can dominate another. Visited by key, each state
            // needs comparing with the kept ones alone: whatever a dropped
            // state dominates, the state that dropped it dominates too.
            let kept_loads_capacity = updated
                .len()
                .checked_mul(width)
                .ok_or(SchedulerError::TooLarge)?;
            let mut by_key: Vec<usize> = (0..updated.len()).collect();
            by_key.sort_unstable_by_key(|&index| updated[index].key);
            let mut keep = vec![false; updated.len()];
            let mut kept_repairs = Vec::<u32>::with_capacity(updated.len());
            let mut kept_loads = Vec::<u32>::with_capacity(kept_loads_capacity);
            let mut loads = vec![0u32; width];
            for index in by_key {
                let state = updated[index];
                for ((load, &capacity), &stride) in
                    loads.iter_mut().zip(&self.capacities).zip(&strides)
                {
                    *load = (state.key / stride % (u64::from(capacity) + 1)) as u32;
                }
                let dominated = kept_repairs
                    .iter()
                    .zip(kept_loads.chunks_exact(width.max(1)))
                    .any(|(&repairs, other)| {
                        repairs >= state.repairs
                            && other.iter().zip(&loads).all(|(left, right)| left <= right)
                    });
                if !dominated {
                    keep[index] = true;
                    kept_repairs.push(state.repairs);
                    kept_loads.extend_from_slice(&loads);
                }
            }
            states = updated
                .into_iter()
                .zip(keep)
                .filter_map(|(state, keep)| keep.then_some(state))
                .collect();
            peak_pareto_states = peak_pareto_states
                .max(u32::try_from(states.len()).map_err(|_| SchedulerError::TooLarge)?);
        }

        let best_witness = select_best_witness(
            states.iter().map(|state| (state.repairs, state.witness)),
            &witnesses,
        );
        self.finish_result(
            best_witness,
            &witnesses,
            transitions_examined,
            peak_pareto_states,
        )
    }

    fn finish_result(
        &self,
        witness: u32,
        witnesses: &[ScheduleWitnessNode],
        transitions_examined: u64,
        peak_pareto_states: u32,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let chosen = witness_options(witness, witnesses);
        Ok(self.plan_result(&chosen, transitions_examined, peak_pareto_states))
    }

    /// The result whose assignment is `chosen`, (demand, option) pairs in
    /// demand order.
    fn plan_result(
        &self,
        chosen: &[(u32, u32)],
        transitions_examined: u64,
        peak_pareto_states: u32,
    ) -> WeightedParallelRepairResult {
        let assignment: Vec<_> = chosen
            .iter()
            .map(|&(demand, option)| WeightedRepairChoice {
                demand,
                loads: self.option_load_box(option),
            })
            .collect();
        let mut repaired = vec![false; self.families.len()];
        let mut total_loads = vec![0u64; self.capacities.len()];
        for choice in &assignment {
            repaired[choice.demand as usize] = true;
            for (total, &load) in total_loads.iter_mut().zip(&choice.loads) {
                *total += u64::from(load);
            }
        }
        let unmatched_demands = repaired
            .iter()
            .enumerate()
            .filter_map(|(demand, &done)| (!done).then_some(demand as u32))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        WeightedParallelRepairResult {
            assignment: assignment.into_boxed_slice(),
            unmatched_demands,
            total_loads: total_loads.into_boxed_slice(),
            transitions_examined,
            pruning_work: 0,
            peak_pareto_states,
            dominance: DominanceCounters::default(),
            dominance_layout: None,
            dominance_witnesses: Box::default(),
            dominance_layer_starts: Box::default(),
            count_bound: CountBoundCertificate::default(),
        }
    }
}

fn ceil_sqrt(value: usize) -> usize {
    let mut low = 0usize;
    let mut high = value;
    while low < high {
        let middle = low + (high - low) / 2;
        if middle != 0 && middle >= value.div_ceil(middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}

fn dense_packed_bits(capacities: &[u32]) -> Option<u32> {
    capacities.iter().try_fold(0u32, |bits, &capacity| {
        let value_bits = (u64::from(capacity) + 1)
            .next_power_of_two()
            .trailing_zeros();
        bits.checked_add(value_bits + 1)
    })
}

fn dense_packed_feasibility(problem: &WeightedRepairProblem) -> Option<(u128, u128, Vec<u128>)> {
    let mut shifts = Vec::with_capacity(problem.capacities.len());
    let mut shift = 0u32;
    let mut bias = 0u128;
    let mut guard = 0u128;
    for &capacity in &problem.capacities {
        let value_bits = (u64::from(capacity) + 1)
            .next_power_of_two()
            .trailing_zeros();
        let lane_bits = value_bits + 1;
        if shift.checked_add(lane_bits)? > 128 {
            return None;
        }
        shifts.push(shift);
        let lane_limit = 1u128 << value_bits;
        bias |= (lane_limit - 1 - u128::from(capacity)) << shift;
        guard |= lane_limit << shift;
        shift += lane_bits;
    }
    let option_packed = (0..problem.option_count as usize)
        .map(|option| {
            shifts
                .iter()
                .enumerate()
                .map(|(coordinate, &shift)| {
                    u128::from(problem.option_load_coordinate(option as u32, coordinate)) << shift
                })
                .sum()
        })
        .collect();
    Some((bias, guard, option_packed))
}

/// Each state's Pareto flag from a prefix maximum over the whole lattice, and
/// the work: every lattice cell once per coordinate, and every state once.
/// `governor` is charged before each pass.
fn dense_pareto_keep(
    states: &[ScheduleState],
    loads: &[u32],
    capacities: &[u32],
    strides: &[usize],
    state_space: usize,
    _parallel: bool,
    governor: &mut Governor,
) -> Result<(Vec<bool>, u64), SchedulerError> {
    governor.enter(WorkPass::DenseLattice);
    let width = capacities.len();
    let cells = state_space as u64;
    let work = cells * width as u64 + states.len() as u64;
    let mut keys = Vec::with_capacity(states.len());
    let mut prefix_best = vec![0u32; state_space];
    for state in states {
        let start = state.load_start as usize;
        let key = loads[start..start + width]
            .iter()
            .zip(strides)
            .map(|(&load, &stride)| load as usize * stride)
            .sum::<usize>();
        keys.push(key);
        prefix_best[key] = prefix_best[key].max(state.repairs + 1);
    }
    for (&capacity, &stride) in capacities.iter().zip(strides) {
        governor.charge::<false>(cells)?;
        let radix = capacity as usize + 1;
        let block = stride * radix;
        #[cfg(feature = "parallel")]
        if _parallel && state_space >= PARALLEL_PARETO_WORK && state_space / block > 1 {
            prefix_best.par_chunks_mut(block).for_each(|values| {
                for digit in 1..radix {
                    let start = digit * stride;
                    for offset in 0..stride {
                        let key = start + offset;
                        values[key] = values[key].max(values[key - stride]);
                    }
                }
            });
            continue;
        }
        for base in (0..state_space).step_by(block) {
            for digit in 1..radix {
                let start = base + digit * stride;
                for offset in 0..stride {
                    let key = start + offset;
                    prefix_best[key] = prefix_best[key].max(prefix_best[key - stride]);
                }
            }
        }
    }
    governor.charge::<false>(states.len() as u64)?;
    #[cfg(feature = "parallel")]
    if _parallel && states.len().saturating_mul(width) >= PARALLEL_PARETO_WORK {
        let keep = states
            .par_iter()
            .zip(keys.par_iter().copied())
            .map(|(state, key)| dense_state_is_pareto(state, key, loads, strides, &prefix_best))
            .collect();
        return Ok((keep, work));
    }
    let keep = states
        .iter()
        .zip(keys)
        .map(|(state, key)| dense_state_is_pareto(state, key, loads, strides, &prefix_best))
        .collect();
    Ok((keep, work))
}

fn dense_state_is_pareto(
    state: &ScheduleState,
    key: usize,
    loads: &[u32],
    strides: &[usize],
    prefix_best: &[u32],
) -> bool {
    let start = state.load_start as usize;
    let strict_best = strides
        .iter()
        .enumerate()
        .filter(|&(coordinate, _)| loads[start + coordinate] != 0)
        .map(|(_, &stride)| prefix_best[key - stride])
        .max()
        .unwrap_or(0);
    strict_best < state.repairs + 1
}

/// Each state's Pareto flag by comparison with every other state, and the
/// comparisons made. `governor` is charged after each state, or in parallel
/// after each block of about [`PARALLEL_PARETO_CHARGE_BLOCK`] comparisons.
fn quadratic_pareto_keep(
    states: &[ScheduleState],
    loads: &[u32],
    width: usize,
    _parallel: bool,
    governor: &mut Governor,
) -> Result<(Vec<bool>, u64), SchedulerError> {
    governor.enter(WorkPass::AllPairs);
    let mut keep = Vec::with_capacity(states.len());
    let mut total = 0_u64;
    #[cfg(feature = "parallel")]
    if _parallel
        && states
            .len()
            .saturating_mul(states.len())
            .saturating_mul(width)
            >= PARALLEL_PARETO_WORK
    {
        governor.enter(WorkPass::ParallelAllPairs);
        let block = (PARALLEL_PARETO_CHARGE_BLOCK / states.len()).max(1);
        // One buffer for every block: an indexed collection writes in place.
        let mut decided = Vec::with_capacity(block.min(states.len()));
        for (start, chunk) in (0..states.len()).step_by(block).zip(states.chunks(block)) {
            chunk
                .par_iter()
                .enumerate()
                .map(|(offset, state)| state_is_pareto(states, loads, width, start + offset, state))
                .collect_into_vec(&mut decided);
            let comparisons = decided.iter().map(|&(_, comparisons)| comparisons).sum();
            governor.charge::<false>(comparisons)?;
            total += comparisons;
            keep.extend(decided.iter().map(|&(pareto, _)| pareto));
        }
        return Ok((keep, total));
    }
    for (index, state) in states.iter().enumerate() {
        let (pareto, comparisons) = state_is_pareto(states, loads, width, index, state);
        governor.charge::<false>(comparisons)?;
        total += comparisons;
        keep.push(pareto);
    }
    Ok((keep, total))
}

/// Writes each state's Pareto flag into `keep`, charging `governor` the
/// comparisons made for each state, and returns their total.
fn quadratic_pareto_keep_into(
    states: &[ScheduleState],
    loads: &[u32],
    width: usize,
    keep: &mut Vec<u8>,
    governor: &mut Governor,
) -> Result<u64, SchedulerError> {
    governor.enter(WorkPass::AllPairs);
    keep.clear();
    keep.resize(states.len(), 0);
    let mut total = 0_u64;
    for (index, slot) in keep.iter_mut().enumerate() {
        let (pareto, comparisons) = state_is_pareto(states, loads, width, index, &states[index]);
        governor.charge::<true>(comparisons)?;
        total += comparisons;
        *slot = u8::from(pareto);
    }
    Ok(total)
}

/// Whether no other state dominates `state`, and the states compared to
/// decide it: up to and including the first dominator, or all of them.
fn state_is_pareto(
    states: &[ScheduleState],
    loads: &[u32],
    width: usize,
    index: usize,
    state: &ScheduleState,
) -> (bool, u64) {
    let state_start = state.load_start as usize;
    let dominator = states.iter().enumerate().position(|(other_index, other)| {
        if other_index == index || other.repairs < state.repairs {
            return false;
        }
        let other_start = other.load_start as usize;
        loads[other_start..other_start + width]
            .iter()
            .zip(&loads[state_start..state_start + width])
            .all(|(left, right)| left <= right)
    });
    match dominator {
        Some(position) => (false, position as u64 + 1),
        None => (true, states.len() as u64),
    }
}

fn load_hash_weight(coordinate: usize) -> u64 {
    let mut value = (coordinate as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn fingerprint_load(loads: &[u32], start: usize, weights: &[u64]) -> u64 {
    loads[start..start + weights.len()]
        .iter()
        .zip(weights)
        .fold(0_u64, |hash, (&load, &weight)| {
            hash.wrapping_add(u64::from(load).wrapping_mul(weight))
        })
}

fn hash_slice(load: &[u32]) -> u64 {
    let mut hasher = FxHasher::default();
    load.hash(&mut hasher);
    hasher.finish()
}

fn hash_load(loads: &[u32], start: usize, width: usize) -> u64 {
    hash_slice(&loads[start..start + width])
}

fn witness_options(witness: u32, witnesses: &[ScheduleWitnessNode]) -> Vec<(u32, u32)> {
    let mut result = Vec::new();
    collect_witness_options(witness, witnesses, &mut result);
    result
}

fn select_best_witness(
    states: impl IntoIterator<Item = (u32, u32)>,
    witnesses: &[ScheduleWitnessNode],
) -> u32 {
    let mut best_witness = NONE;
    let mut best_repairs = 0;
    for (repairs, witness) in states {
        if repairs > best_repairs
            || repairs == best_repairs
                && compare_witnesses(witness, best_witness, witnesses).is_gt()
        {
            best_witness = witness;
            best_repairs = repairs;
        }
    }
    best_witness
}

fn compare_witnesses(
    mut left: u32,
    mut right: u32,
    witnesses: &[ScheduleWitnessNode],
) -> std::cmp::Ordering {
    let mut ordering = std::cmp::Ordering::Equal;
    while left != NONE && right != NONE {
        let left_node = witnesses[left as usize];
        let right_node = witnesses[right as usize];
        let suffix_ordering =
            (left_node.demand, left_node.option).cmp(&(right_node.demand, right_node.option));
        if suffix_ordering.is_ne() {
            ordering = suffix_ordering;
        }
        left = left_node.parent;
        right = right_node.parent;
    }
    debug_assert_eq!(left, right, "compared witnesses must have equal depth");
    ordering
}

fn compare_graded_witnesses(
    mut left: u32,
    mut right: u32,
    witnesses: &[GradedWitnessNode],
) -> std::cmp::Ordering {
    let mut ordering = std::cmp::Ordering::Equal;
    while left != NONE && right != NONE {
        let left_node = witnesses[left as usize];
        let right_node = witnesses[right as usize];
        let suffix_ordering = left_node.option.cmp(&right_node.option);
        if suffix_ordering.is_ne() {
            ordering = suffix_ordering;
        }
        left = left_node.parent;
        right = right_node.parent;
    }
    debug_assert_eq!(left, right, "compared witnesses must have equal depth");
    ordering
}

/// Moves the plan nodes that a state holds, of those from `layer_start` on, to
/// the front of the layer without a gap.
///
/// The nodes move in place, so none may land on a node that a state still
/// waiting holds. In the order of the states that is safe unless a state of the
/// layer before was improved. Each new state came with a node of its own, in
/// the order of the states, and a later improvement only gives it a later node.
/// The states done are then no more than the nodes made before the next state's
/// own, and every state after it holds a node made later still.
///
/// An old state stands before all the new ones, wherever in the layer its node
/// was made. Only a state that dominates it can improve it, or an option without
/// a load, which is then its job's only option and improves all the states in
/// their order. So where dominated states were kept, for want of room to record
/// their deletion or of comparisons, the nodes move in their own order: a node
/// then moves to its place or forward, over nodes that are done or that nothing
/// holds.
#[inline(never)]
fn keep_live_witnesses(storage: &mut SparseRepairStorage, layer_start: usize) {
    let dominated = storage.dominance.kept_dominated();
    let SparseRepairStorage {
        states,
        witnesses,
        compact_loads,
        ..
    } = storage;
    let in_layer =
        |state: &ScheduleState| state.witness != NONE && state.witness as usize >= layer_start;
    let mut next = layer_start;
    // A node's new index is no larger than its old one, which fits 32 bits.
    let mut keep = |state: &mut ScheduleState| {
        witnesses[next] = witnesses[state.witness as usize];
        state.witness = next as u32;
        next += 1;
    };
    if dominated {
        // The loads before compaction are not needed any more, and there was at
        // least one for each state, so their buffer has room to sort in.
        compact_loads.clear();
        for (index, state) in states.iter().enumerate() {
            if in_layer(state) {
                compact_loads.push(index as u32);
            }
        }
        compact_loads.sort_unstable_by_key(|&index| states[index as usize].witness);
        for &index in compact_loads.iter() {
            keep(&mut states[index as usize]);
        }
    } else {
        for state in states.iter_mut() {
            if in_layer(state) {
                keep(state);
            }
        }
    }
    witnesses.truncate(next);
}

fn collect_witness_options(
    witness: u32,
    witnesses: &[ScheduleWitnessNode],
    result: &mut Vec<(u32, u32)>,
) {
    let mut cursor = witness;
    while cursor != NONE {
        let node = witnesses[cursor as usize];
        result.push((node.demand, node.option));
        cursor = node.parent;
    }
    result.reverse();
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapacityCut {
    pub resources: Box<[u32]>,
    pub forced_demands: Box<[u32]>,
    pub capacity: u64,
    pub repair_upper_bound: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepairSupportChoice {
    pub demand: u32,
    pub support: Box<[u32]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParallelRepairResult {
    pub assignment: Box<[RepairSupportChoice]>,
    pub unmatched_demands: Box<[u32]>,
    pub states_examined: u64,
    pub capacity_cut: CapacityCut,
}

pub fn maximum_parallel_repairs(
    repair_sets: &[Vec<Vec<u32>>],
    capacities: &[u32],
) -> Result<ParallelRepairResult, SchedulerError> {
    u32::try_from(repair_sets.len()).map_err(|_| SchedulerError::TooLarge)?;
    let mut families = Vec::with_capacity(repair_sets.len());
    let mut canonical_supports = Vec::with_capacity(repair_sets.len());
    for raw_family in repair_sets {
        let mut supports = Vec::new();
        for raw_support in raw_family {
            let mut support = raw_support.clone();
            support.sort_unstable();
            support.dedup();
            if support
                .iter()
                .any(|&resource| resource as usize >= capacities.len())
            {
                return Err(SchedulerError::UnknownResource);
            }
            if support
                .iter()
                .all(|&resource| capacities[resource as usize] > 0)
            {
                supports.push(support);
            }
        }
        supports.sort_unstable_by_key(|support| (support.len(), support.clone()));
        supports.dedup();
        let mut minimal: Vec<Vec<u32>> = Vec::new();
        for support in supports {
            if !minimal.iter().any(|other| {
                other.len() < support.len()
                    && other
                        .iter()
                        .all(|resource| support.binary_search(resource).is_ok())
            }) {
                minimal.push(support);
            }
        }
        let loads = minimal
            .iter()
            .map(|support| {
                let mut load = vec![0; capacities.len()];
                for &resource in support {
                    load[resource as usize] = 1;
                }
                load
            })
            .collect();
        canonical_supports.push(minimal);
        families.push(loads);
    }

    let weighted = WeightedRepairProblem::from_families(capacities, &families)?.solve()?;
    let assignment = weighted
        .assignment
        .iter()
        .map(|choice| RepairSupportChoice {
            demand: choice.demand,
            support: choice
                .loads
                .iter()
                .enumerate()
                .filter_map(|(resource, &load)| (load != 0).then_some(resource as u32))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        })
        .collect::<Vec<_>>()
        .into_boxed_slice();
    let capacity_cut = best_capacity_cut(&canonical_supports, capacities);
    debug_assert!(assignment.len() <= capacity_cut.repair_upper_bound as usize);
    Ok(ParallelRepairResult {
        assignment,
        unmatched_demands: weighted.unmatched_demands,
        states_examined: weighted.transitions_examined,
        capacity_cut,
    })
}

fn best_capacity_cut(families: &[Vec<Vec<u32>>], capacities: &[u32]) -> CapacityCut {
    if capacities.len() > 22 {
        return CapacityCut {
            resources: Box::new([]),
            forced_demands: Box::new([]),
            capacity: 0,
            repair_upper_bound: families.len() as u32,
        };
    }
    let mut best = CapacityCut {
        resources: Box::new([]),
        forced_demands: Box::new([]),
        capacity: 0,
        repair_upper_bound: families.len() as u32,
    };
    for mask in 0u64..(1u64 << capacities.len()) {
        let resources: Vec<_> = (0..capacities.len())
            .filter_map(|resource| ((mask >> resource) & 1 != 0).then_some(resource as u32))
            .collect();
        let forced_demands: Vec<_> = families
            .iter()
            .enumerate()
            .filter_map(|(demand, family)| {
                family
                    .iter()
                    .all(|support| support.iter().any(|&resource| mask >> resource & 1 != 0))
                    .then_some(demand as u32)
            })
            .collect();
        let capacity = resources
            .iter()
            .map(|&resource| u64::from(capacities[resource as usize]))
            .sum();
        let upper = (families.len() as u64)
            .min(families.len() as u64 - forced_demands.len() as u64 + capacity)
            as u32;
        if upper < best.repair_upper_bound {
            best = CapacityCut {
                resources: resources.into_boxed_slice(),
                forced_demands: forced_demands.into_boxed_slice(),
                capacity,
                repair_upper_bound: upper,
            };
        }
    }
    best
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod materialized_families_tests;

#[cfg(test)]
mod limits_tests;

#[cfg(test)]
mod count_bound_tests;

#[cfg(test)]
mod frontier_tests;

#[cfg(test)]
mod backend_tests;
