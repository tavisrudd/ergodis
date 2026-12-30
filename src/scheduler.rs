use std::time::{Duration, Instant};

use ergodis_sat::outcome::{Refusal, Resource};

use rustc_hash::FxHashMap;
use thiserror::Error;

use crate::scheduler_dominance::{
    dominance_witness_bytes, replay_dominance_witnesses, DominanceCounters, DominanceLayout,
    DominanceMode, DominanceReplayError, DominanceWitness,
};

use crate::scheduler_bound::{
    replay_bound_witnesses, replay_exhaustion, BoundChoice, BoundError, BoundReplayError,
    BoundWitness, SuffixBound, MAX_BOUND_DEMANDS, MAX_BOUND_RESOURCES,
};

use plan_tree::{chain, FinishedPlans, LayerPlan, LayerPlans, PlanNode};
use room::Held;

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
/// Most option-coordinate products, times iterations, that fitting a count
/// bound may spend.
pub const COUNT_BOUND_FIT_WORK: u64 = 1 << 24;
/// Most option-coordinate products and demand visits that improving a plan may
/// spend.
const PLAN_IMPROVE_WORK: u64 = 1 << 24;
/// Most passes over all options that improving a plan before a search may take,
/// so that its cost stays in proportion to the problem.
const PLAN_IMPROVE_PASSES: u64 = 1 << 9;
/// How far each stage of a sparse solve with a count bound goes.
#[derive(Clone, Copy, Debug)]
struct Stages {
    /// Decisions of the depth-first search before the frontier search.
    first: u64,
    /// Work of the search for a larger plan, in all.
    target: u64,
    /// Work of the frontier search before the depth-first search goes on.
    share: u64,
    /// Decisions of the depth-first search after that.
    rest: u64,
}

const STAGES: Stages = Stages {
    first: 1 << 20,
    target: 1 << 22,
    share: 1 << 28,
    rest: 1 << 28,
};
/// Most options times resources of a problem for which a solve looks for a
/// better bound and a larger plan between its searches, so that making the
/// lists for them takes a few milliseconds at most. The plan of a larger
/// problem is improved instead.
const BETWEEN_SEARCHES_PASS: u64 = 1 << 18;
/// Work that fitting one price for equal resources may take, in loads read and
/// demands visited.
const GROUPED_FIT_WORK: u64 = 1 << 20;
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
const DENSE_REACHABLE_BOUND_MARGIN: usize = 4;
const DENSE_ANTICHAIN_OCCUPANCY_DENOMINATOR: usize = 128;
const DENSE_GRADED_NARROW_OCCUPANCY_DENOMINATOR: usize = 4096;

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
    /// The search stopped before it finished: at a [`ScheduleLimits`] bound, or with
    /// [`Resource::WorkspaceBytes`] because it could not have more memory. The limit
    /// is then the most bytes that its buffers may use, or zero when the system
    /// refused them.
    #[error("scheduler search stopped: {0}")]
    Refused(Refusal),
}

impl SchedulerError {
    /// Whether a search stopped for want of `wanted`.
    fn is_for(&self, wanted: Resource) -> bool {
        matches!(self, Self::Refused(Refusal::Capacity { resource, .. }) if *resource == wanted)
    }
}

/// Work and wall-time limits for one scheduler solve.
///
/// Work is counted in transitions and pruning comparisons, and
/// [`WeightedParallelRepairResult::work`] counts the same work: every
/// transition the solve examines, including a counted-type scan that does not
/// certify before a general backend runs, and every comparison or lattice cell
/// the frontier's dominance pruning examines. With a count bound the sparse
/// search also counts the decisions of its depth-first stages and what it reads
/// to find a larger plan between them: options, demands and loads.
///
/// Both limits are checked after each block of work:
///
/// - a layer's transitions, charged before the layer runs;
/// - in the certified pruning scan, at least 2^14 comparisons, ending after
///   the state that reaches them, which can add up to 2^22 more;
/// - in the pruning scan that records nothing, one state's comparisons with the
///   states kept so far;
/// - in the dense lattice pruning, one coordinate's pass of up to 2^24 cells;
/// - in the counted-type scan, 2^12 states;
/// - in the depth-first search, 2^12 decisions, or fewer to end one past the
///   work limit;
/// - in the search for a larger plan, 2^12 loads and demands and at most two
///   options more, or up to 2^20 before it starts, for its lists;
/// - in the improvement of the plan of a larger problem, up to 2^24 options.
///
/// A first-fit plan that [`WeightedRepairProblem::with_count_bound`] showed
/// optimal needs no search, so the adaptive solves return it under any limit.
///
/// The clock is read at the end of a block, at most once per 4096 units of
/// work. A stop can therefore pass the work limit by up to one block, and the
/// timeout by the time one block takes, and by that of dropping the plan nodes
/// that no state needs any more, which a search with many states does between
/// some of its layers. A limit hit returns [`SchedulerError::Refused`] with
/// [`Resource::Work`] or [`Resource::WallTime`], never a partial answer, and so does,
/// with [`Resource::WorkspaceBytes`] and under any limits, memory that the system
/// refuses. Where that happens depends on the machine and the moment. The
/// limited solves leave the best plan they found in the workspace, which
/// [`WeightedRepairWorkspace::plan_before_stop`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScheduleLimits {
    /// Work the search may do: transitions and pruning comparisons, as
    /// [`WeightedParallelRepairResult::work`] counts them.
    pub max_work: u64,
    /// Wall time the search may run, measured from the start of the solve.
    /// The clock is read after each block of work, as described above, so a
    /// stop can run past the limit by the time one block takes, or longer while a
    /// large search drops plan nodes. A timeout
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
    /// The largest plan that an earlier stage of the solve found, empty when
    /// it is no larger than the one the solve started from.
    plan: Plan,
    /// A bound of the whole problem found since the solve started, with its
    /// prices.
    most: Option<(usize, Prices)>,
    /// How many demands the search that gave the answer counted in it, apart
    /// from the plan itself; for a stopped search, in one of its partial plans.
    /// None before that, and for a first-fit answer, which nothing counts
    /// apart.
    counted: Option<u32>,
    /// Most bytes that the buffers of a layered search may hold, `u64::MAX` for no
    /// limit.
    memory: u64,
    /// Whether the solve has a limit on its work, and so has to end the same wherever
    /// it does not say that it was short of memory.
    repeats: bool,
    /// The best plan of a search stopped by a limit, set on the way out.
    best: Option<StoppedPlan>,
    /// The pass charging work now, so that tests see where a stop fell.
    #[cfg(test)]
    pass: WorkPass,
    /// Demands visited by the searches for a larger plan.
    #[cfg(test)]
    visits: u64,
}

/// The passes that charge work to a [`Governor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkPass {
    Layer,
    CountedTypes,
    Certified,
    KeptOnly,
    DenseLattice,
    CountBound,
    Descent,
    Target,
    Improve,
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
            plan: Plan::new(),
            most: None,
            counted: None,
            memory: u64::MAX,
            repeats: limits.max_work < u64::MAX,
            best: None,
            #[cfg(test)]
            pass: WorkPass::Layer,
            #[cfg(test)]
            visits: 0,
        };
        governor.advance_checkpoint();
        governor
    }

    /// Whether there is room that the search can do without, from what came of making it.
    /// Without the room the search takes another way, which counts other work, so a solve
    /// that has to repeat stops.
    fn has_room(&self, room: Result<(), SchedulerError>) -> Result<bool, SchedulerError> {
        match room {
            Err(error) if self.repeats => Err(error),
            room => Ok(room.is_ok()),
        }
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

    /// The largest plan so far of a solve that started from the plan of
    /// `bound`.
    fn largest_plan<'a>(&'a self, bound: &'a CountBound) -> &'a [(u32, u32)] {
        match self.plan.is_empty() {
            true => &bound.plan,
            false => &self.plan,
        }
    }

    /// Go on under the work limit `limit` instead.
    fn set_limit(&mut self, limit: u64) {
        self.limit = limit;
        self.advance_checkpoint();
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

/// The record of what a count bound ruled out, which
/// [`WeightedRepairProblem::replay_count_bounds`] checks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CountBoundCertificate {
    /// The bound's multiplier numerators, one per resource, over
    /// `denominator`.
    pub multipliers: Box<[i64]>,
    /// A power of two for fitted prices. A plan shown optimal by counting
    /// loads has the least load of an option here, so that the prices are
    /// exact. Zero without a bound.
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
    /// The decisions a depth-first search tried to rule out every larger
    /// plan, which it does without a record for each; zero for any other
    /// answer. A replay shows the same with code of its own.
    pub exhausted: u64,
}

/// What [`WeightedRepairProblem::replay_count_bounds`] showed of a result whose
/// plan fits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CountBoundReplay {
    /// Each deletion record holds on its own terms. This does not show that the
    /// plan is optimal: another may have more demands.
    RecordsChecked {
        /// The number of deletion records in the certificate, each of which was
        /// checked. Zero when it has none, and then only the plan was checked.
        records: u64,
    },
    /// No plan of the compiled problem has more demands.
    ProvedOptimal {
        /// What was checked to show it. For an answer of the depth-first search,
        /// the partial plans that the replay bounded, which is not the number
        /// of decisions in [`CountBoundCertificate::exhausted`]. Otherwise the
        /// number of deletion records, one of which is of the empty plan and
        /// proves it alone.
        checks: u64,
    },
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
    witnesses: Vec<PlanNode>,
    lex_codes: Vec<u64>,
    best_options: Vec<(u32, u32)>,
    repaired: Vec<bool>,
    total_loads: Vec<u64>,
    sparse: SparseRepairStorage,
    counted: CountedTypeStorage,
    stopped: Option<StoppedPlan>,
    /// [`Governor::counted`] of the latest limited solve.
    counted_demands: Option<u32>,
    /// Most bytes that the buffers of the layered searches may use, `None` for no
    /// limit.
    memory_limit: Option<u64>,
    /// The pass the latest limited solve stopped in.
    #[cfg(test)]
    stop_pass: Option<WorkPass>,
}

/// The best plan a limited solve had found when a limit stopped it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct StoppedPlan {
    /// The chosen options, in demand order. No demand repeats, and the loads
    /// fit the capacities, but a finished solve may assign more demands.
    pub assignment: Box<[WeightedRepairChoice]>,
    /// The work charged up to the stop, including the block that crossed the
    /// limit, in the unit of [`ScheduleLimits::max_work`].
    pub work: u64,
    /// A number of demands that no plan passes, proved by `multipliers`:
    /// numerators over `denominator` of a price for each resource. It is the
    /// price of all the capacity, plus for each demand the amount by which its
    /// cheapest option that fits the capacities costs less than one, if any,
    /// rounded down to a whole number.
    pub at_most: usize,
    /// None is negative.
    pub multipliers: Box<[i64]>,
    /// Positive.
    pub denominator: i64,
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

    /// How many demands the latest limited solve counted in its answer, apart
    /// from the plan that it returned, when it searched for one. A plan of
    /// another size shows a fault in the solver. After a stop, the best plan
    /// has at least as many.
    pub(crate) fn counted_demands(&self) -> Option<u32> {
        self.counted_demands
    }

    /// Limits the buffers of the layered searches of the next limited solve to `bytes`
    /// bytes together. A search that needs more stops with its best plan, as at a limit
    /// on the work.
    pub(crate) fn limit_memory(&mut self, bytes: Option<u64>) {
        self.memory_limit = bytes;
    }

    /// Forgets the solve before, and takes the limits of the next.
    fn begin_solve(&mut self, limits: ScheduleLimits) -> Governor {
        self.stopped = None;
        let mut governor = Governor::new(limits);
        governor.memory = self.memory_limit.take().unwrap_or(u64::MAX);
        governor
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
        self.sparse.shrink_to_fit();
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
    /// of the first-fit plans made, whatever order it was made in, or an
    /// improvement of it.
    plan: Box<[(u32, u32)]>,
}

/// A plan made by first fit, and perhaps improved, that no other plan passes.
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

    /// The bound of the whole problem, whose capacities are `capacities`, and
    /// the prices that prove it.
    fn whole(&self, capacities: &[u32]) -> (usize, Prices) {
        let prices = Prices {
            multipliers: self.bound.multipliers().into(),
            denominator: self.bound.denominator(),
        };
        (self.bound.bound(capacities, 0) as usize, prices)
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

    pub(crate) fn capacities(&self) -> &[u32] {
        &self.capacities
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

    /// Records in `governor` the plan of a search that `error` stopped, when
    /// `error` is a limit and no plan is recorded yet: the largest of the
    /// plan made before the search, `incumbent`, and the partial plans of the
    /// finished layers, `finished`, completed.
    ///
    /// A search under a larger limit finishes the same layers and perhaps
    /// more, so it records at least as large a plan. Which layers are
    /// completed therefore depends on the problem alone, and an incumbent is
    /// not completed, because a later one may complete worse.
    #[cold]
    #[inline(never)]
    fn record_stop(
        &self,
        governor: &mut Governor,
        error: SchedulerError,
        incumbent: &[(u32, u32)],
        finished: FinishedPlans<'_>,
    ) -> SchedulerError {
        if !matches!(error, SchedulerError::Refused(_)) || governor.best.is_some() {
            return error;
        }
        let most = self.assignable();
        let mut plan = match &self.count_bound {
            Some(bound) => bound.plan.to_vec(),
            None => self.starting_plan(most).0,
        };
        for found in [incumbent, &governor.plan] {
            if found.len() > plan.len() {
                plan = found.to_vec();
            }
        }
        if plan.len() < most {
            // The largest plan has at least as many.
            governor.counted = finished.layers.iter().map(|plan| plan.counted).max();
            let (largest, partial) = self.partial_plans(finished);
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
        let choices = choices.collect();
        governor.plan = plan;
        let proved = self.proved_most();
        let found = governor.most.clone();
        let (at_most, prices) = found.filter(|found| found.0 < proved.0).unwrap_or(proved);
        governor.best = Some(StoppedPlan {
            assignment: choices,
            work: governor.used,
            at_most,
            multipliers: prices.multipliers,
            denominator: prices.denominator,
        });
        error
    }

    /// The least number of demands that a bound of the whole problem shows no
    /// plan passes, with its prices: [`Self::fixed_price_bound`], or the count
    /// bound when there is one and it is less.
    fn proved_most(&self) -> (usize, Prices) {
        let fixed = self.fixed_price_bound();
        let fitted = (self.count_bound.as_ref()).map(|count| count.whole(&self.capacities));
        fitted.filter(|fitted| fitted.0 < fixed.0).unwrap_or(fixed)
    }

    /// The largest of the partial plans of `finished`; and the plans to complete:
    /// the largest that ends in the first layer and in every so many after it, or
    /// in every layer when that takes no more than [`STOP_FILL_WORK`].
    fn partial_plans(&self, finished: FinishedPlans<'_>) -> (Plan, Vec<Plan>) {
        let products = (self.option_count as usize)
            .saturating_mul(2)
            .saturating_mul(self.capacities.len());
        let layers = (STOP_FILL_WORK / products.max(1)).max(STOP_FILL_LEAST);
        let stride = self.families.len().div_ceil(layers).max(1);
        let plan = |end: &LayerPlan| self.plan_of_node(end.node, finished.nodes);
        let most = finished.layers.iter().max_by_key(|plan| plan.counted);
        (
            most.map(plan).unwrap_or_default(),
            finished.layers.iter().step_by(stride).map(plan).collect(),
        )
    }

    /// Puts the plan that ends in `node` into `plan`, which is empty.
    fn collect_plan(&self, node: u32, nodes: &[PlanNode], plan: &mut Plan) {
        plan.extend(chain(nodes, node).map(|option| (self.demand_of(option), option)));
        plan.reverse();
    }

    /// The plan that ends in `node`.
    fn plan_of_node(&self, node: u32, nodes: &[PlanNode]) -> Plan {
        let mut plan = Plan::new();
        self.collect_plan(node, nodes, &mut plan);
        plan
    }

    /// The largest plan of each layer that a graded search finished, from its
    /// `states`, and whether there was memory to list them. It drops and improves none,
    /// so each but the first came with a node of its own, in the same order.
    #[cold]
    fn graded_plans(&self, states: &[GradedDenseState], nodes: &[PlanNode]) -> (LayerPlans, bool) {
        let mut plans = LayerPlans::default();
        let listed = plans.begin(self.families.len());
        let mut layer = 0..0;
        let mut largest = None::<LayerPlan>;
        for state in states.iter().filter(|state| state.witness != NONE) {
            let option = nodes[state.witness as usize].option;
            if !layer.contains(&option) {
                layer = self.families[self.demand_of(option) as usize].options();
                largest.take().into_iter().for_each(|plan| plans.add(plan));
            }
            if largest.is_none_or(|largest| state.repairs() > largest.counted) {
                largest = Some(LayerPlan {
                    node: state.witness,
                    counted: state.repairs(),
                });
            }
        }
        largest.into_iter().for_each(|plan| plans.add(plan));
        (plans, listed)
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
            result.count_bound = self.whole_bound_record(&first_fit.prices, plan.len());
        }
        Some(result)
    }

    /// The record that `prices` allow no plan of more than `most` demands: the
    /// deletion of the empty plan.
    fn whole_bound_record(&self, prices: &Prices, most: usize) -> CountBoundCertificate {
        CountBoundCertificate {
            multipliers: prices.multipliers.clone(),
            denominator: prices.denominator,
            witnesses: Box::new([BoundWitness {
                load_start: 0,
                next_demand: 0,
                repairs: 0,
                bound: most as u32,
            }]),
            loads: vec![0; self.capacities.len()].into(),
            checks: 1,
            ..CountBoundCertificate::default()
        }
    }

    /// The sparse search in stages when there is a count bound. A short
    /// depth-first search answers most problems, and needs little memory. When
    /// it does not, either the plan or the bound may be what is missing, so
    /// [`Self::tighter_bound`] and [`Self::larger_plan`] look for a better one
    /// of each, once in a solve. When the optimum is below the bound, no plan
    /// can meet it, and the search for one takes all the work it may. The
    /// frontier then gets a share of work, in which it answers what its
    /// dominance pruning suits. A frontier still growing after that seldom
    /// ends, so the depth-first search goes on for longer before the frontier
    /// starts again without the limit. For a problem so large that the search
    /// for a plan would take long to set up, the plan is improved after the
    /// frontier's share instead.
    /// Each stage starts from the largest plan so far.
    fn solve_sparse_in_stages<const MEASURE_ALLOCATIONS: bool>(
        &self,
        storage: &mut SparseRepairStorage,
        governor: &mut Governor,
        stages: Stages,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let Some(bound) = &self.count_bound else {
            return self.solve_sparse_counted::<MEASURE_ALLOCATIONS>(storage, governor);
        };
        let before = governor.used;
        let mut descent = Descent::new(self, bound, bound.plan.len());
        let mut answer = self.descend(&mut descent, bound, stages.first, governor)?;
        // Whether the plan is improved after the frontier's share, and not
        // searched for before it.
        let improve = self.pass_work() > BETWEEN_SEARCHES_PASS;
        let look = answer.is_none() && !improve;
        // The depth-first search keeps its own bound. Equal machines tie at
        // equal prices, so with those it would rule out less.
        let tighter = match look {
            true => self.tighter_bound(bound, governor.largest_plan(bound).len()),
            false => None,
        };
        // A stopped solve reports it.
        governor.most = tighter.as_ref().map(|bound| bound.whole(&self.capacities));
        let tighter = tighter.as_ref().unwrap_or(bound);
        if look {
            self.larger_plan(tighter, stages.target, governor)?;
            answer = self.plan_that_meets(tighter, governor);
        }
        let (limit, share) = (governor.limit, governor.used.saturating_add(stages.share));
        if answer.is_none() && share < limit {
            governor.set_limit(share);
            let found = self.solve_sparse_counted::<MEASURE_ALLOCATIONS>(storage, governor);
            governor.set_limit(limit);
            answer = match found {
                Ok(found) => Some(found),
                // With a limit on the work, a search without memory stops, so that
                // one that ends in another way ends the same everywhere.
                Err(error)
                    if error.is_for(Resource::Work)
                        || error.is_for(Resource::WorkspaceBytes) && !governor.repeats =>
                {
                    governor.best = None;
                    // The work that ended the share may pass the limit too.
                    governor.charge::<true>(0)?;
                    if improve {
                        self.improve_largest(bound, governor)?;
                    }
                    descent.raise(governor.plan.len());
                    let answer = match self.plan_that_meets(tighter, governor) {
                        Some(answer) => Some(answer),
                        None => self.descend(&mut descent, bound, stages.rest, governor)?,
                    };
                    if answer.is_none() && error.is_for(Resource::WorkspaceBytes) {
                        // The frontier would run out of memory again.
                        return Err(self.record_stop(governor, error, &[], FinishedPlans::NONE));
                    }
                    answer
                }
                Err(error) => return Err(error),
            };
        }
        let mut answer = match answer {
            Some(answer) => answer,
            None => self.solve_sparse_counted::<MEASURE_ALLOCATIONS>(storage, governor)?,
        };
        // The work of every stage counts.
        answer.transitions_examined = governor.used - before - answer.pruning_work;
        Ok(answer)
    }

    /// The bound at prices that are equal on resources that look equal, when it
    /// is lower than `bound`. It is fitted above a plan of `plan` demands. As
    /// for `bound`, the fit is cold work that is not charged.
    #[cold]
    fn tighter_bound(&self, bound: &CountBound, plan: usize) -> Option<CountBound> {
        let families = self.materialize_families();
        let plan = plan as u32;
        let fitted = SuffixBound::fit_grouped(&self.capacities, &families, plan, GROUPED_FIT_WORK)?;
        if !fitted.is_lower_than(&bound.bound, &self.capacities) {
            return None;
        }
        let mut tighter = self.ordered_bound(&fitted, &families).ok()?;
        tighter.plan = bound.plan.clone();
        Some(tighter)
    }

    /// Looks for plans of one demand more than the largest so far, up to as
    /// many as `bound` allows, and keeps the largest in `governor`. The
    /// searches together do about `work`.
    #[cold]
    fn larger_plan(
        &self,
        bound: &CountBound,
        work: u64,
        governor: &mut Governor,
    ) -> Result<(), SchedulerError> {
        let (most, _) = bound.whole(&self.capacities);
        let end = governor.used.saturating_add(work);
        loop {
            let plan = governor.largest_plan(bound).to_vec();
            let target = plan.len() + 1;
            if target > most {
                return Ok(());
            }
            let left = end.saturating_sub(governor.used);
            let found = self.plan_of(target, &plan, left, governor);
            let kept = found.filter(|plan| {
                let sound = plan.len() == target && self.check_plan(plan).is_ok();
                debug_assert!(sound, "the search gave a plan that does not fit");
                sound
            });
            let ended = kept.is_none();
            governor.plan = kept.unwrap_or(std::mem::take(&mut governor.plan));
            // A limit that stopped the search refuses again here.
            governor.charge::<true>(0)?;
            if ended {
                return Ok(());
            }
        }
    }

    /// Improves the largest plan so far, which is kept in `governor`, by rounds
    /// of removing and adding demands.
    #[cold]
    fn improve_largest(
        &self,
        bound: &CountBound,
        governor: &mut Governor,
    ) -> Result<(), SchedulerError> {
        governor.enter(WorkPass::Improve);
        let (most, _) = bound.whole(&self.capacities);
        let shift = bound.bound.denominator().ilog2();
        let plan = governor.largest_plan(bound);
        let (improved, examined) =
            self.improved_plan(plan, bound.ranking(), shift, most, PLAN_IMPROVE_WORK);
        if improved.len() > plan.len() {
            governor.plan = improved;
        }
        governor.charge::<true>(examined)
    }

    /// Checks that `plan` gives each of its demands one of the demand's own
    /// options, none twice, and fits, as a replay of an answer does.
    fn check_plan(&self, plan: &[(u32, u32)]) -> Result<(), BoundReplayError> {
        let choices: Vec<BoundChoice> = (plan.iter())
            .map(|&(demand, option)| {
                let family = self.families.get(demand as usize);
                BoundChoice {
                    demand,
                    option: option.wrapping_sub(family.map_or(0, |family| family.option_start)),
                }
            })
            .collect();
        let families = self.materialize_families();
        replay_bound_witnesses(&self.capacities, &families, &choices, &[], 1, &[], &[])?;
        Ok(())
    }

    /// The answer, when the largest plan so far has as many demands as `bound`
    /// allows.
    fn plan_that_meets(
        &self,
        bound: &CountBound,
        governor: &mut Governor,
    ) -> Option<WeightedParallelRepairResult> {
        let (most, prices) = bound.whole(&self.capacities);
        if governor.largest_plan(bound).len() < most {
            return None;
        }
        // No plan has more, so one that has would show a wrong bound.
        governor.counted = Some(most as u32);
        let plan = governor.largest_plan(bound);
        Some(self.proved(plan, self.whole_bound_record(&prices, most)))
    }

    /// The answer `plan` with the record that proves it.
    fn proved(
        &self,
        plan: &[(u32, u32)],
        record: CountBoundCertificate,
    ) -> WeightedParallelRepairResult {
        let mut plan = plan.to_vec();
        plan.sort_unstable();
        let mut answer = self.plan_result(&plan, 0, 1);
        answer.count_bound = record;
        answer
    }

    /// Goes on with `descent` for up to `most` decisions, keeping its largest
    /// plan in `governor`, and returns the answer when it finishes.
    fn descend(
        &self,
        descent: &mut Descent<'_>,
        bound: &CountBound,
        most: u64,
        governor: &mut Governor,
    ) -> Result<Option<WeightedParallelRepairResult>, SchedulerError> {
        let finished = descent.run(most, governor);
        if let Some(plan) = descent.plan() {
            governor.plan = plan;
        }
        if finished? {
            governor.counted = Some(descent.largest());
            let plan = governor.largest_plan(bound);
            return Ok(Some(self.proved(plan, descent.certificate())));
        }
        Ok(None)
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
            false,
        )
    }

    /// Selects the exact backend and parallelizes its profitable independent work.
    /// The answer and its work are those of [`Self::solve_adaptive`].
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

    /// [`Self::solve_adaptive_parallel_with_workspace`] within `limits`. A work
    /// limit stops it where it stops [`Self::solve_adaptive_limited_with_workspace`].
    #[cfg(feature = "parallel")]
    pub fn solve_adaptive_parallel_limited_with_workspace(
        &self,
        workspace: &mut WeightedRepairWorkspace,
        limits: ScheduleLimits,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        self.solve_adaptive_within(workspace, limits, true)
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
        self.solve_adaptive_within(workspace, limits, false)
    }

    /// The adaptive solve within `limits`, which leaves the plan of a stop in
    /// `workspace`.
    fn solve_adaptive_within(
        &self,
        workspace: &mut WeightedRepairWorkspace,
        limits: ScheduleLimits,
        parallel: bool,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let governor = &mut workspace.begin_solve(limits);
        let result = self.solve_adaptive_governed::<true>(workspace, governor, parallel);
        workspace.stopped = governor.best.take();
        workspace.counted_demands = governor.counted;
        #[cfg(test)]
        {
            workspace.stop_pass = result.is_err().then_some(governor.pass);
        }
        result
    }

    /// `parallel` reaches only the dense backend, whose answer and work do not
    /// depend on it, so every choice of a search is the same with any number of
    /// threads.
    fn solve_adaptive_governed<const MEASURE_ALLOCATIONS: bool>(
        &self,
        workspace: &mut WeightedRepairWorkspace,
        governor: &mut Governor,
        parallel: bool,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        if let Some(answer) = self.first_fit_answer() {
            return Ok(answer);
        }
        let counted = match self.solve_counted_types_governed(workspace, governor) {
            Ok(CountedTypes::Solved(result)) => return Ok(*result),
            Ok(CountedTypes::Declined { transitions }) => transitions,
            Err(error) => {
                return Err(self.record_stop(governor, error, &[], FinishedPlans::NONE));
            }
        };
        if governor.memory < u64::MAX {
            // The limit is for the buffers of the search that follows.
            workspace.counted = CountedTypeStorage::default();
        }
        let mut result = match self.recommended_backend() {
            WeightedSchedulerBackend::SparsePareto => self
                .solve_sparse_in_stages::<MEASURE_ALLOCATIONS>(
                    &mut workspace.sparse,
                    governor,
                    STAGES,
                ),
            WeightedSchedulerBackend::DenseLattice => {
                self.solve_dense_lattice_governed(workspace, parallel, governor)
            }
        }
        .map_err(|error| self.record_stop(governor, error, &[], FinishedPlans::NONE))?;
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
    /// [`DominanceMode::Exact`], the default, and [`DominanceMode::Legacy`]
    /// decide the same relation and return the same optimum, repair count, and
    /// witness assignment. The second records no deletion, so it emits no
    /// certificate.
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
    /// While the fitted bound allows more demands than the first-fit plan has,
    /// a bounded number of rounds take a few demands out and put in as many
    /// as fit. A first-fit plan, so improved or not, that assigns every demand
    /// that has an option that fits, or as many as the capacity divided by the
    /// least load of an option or the fitted bound allows, is optimal. The
    /// adaptive solves then return it without a search, whichever backend is recommended and
    /// whatever the limits, and its certificate holds one record, of the empty
    /// plan: the bound shows that no plan assigns more. A problem with more
    /// than [`MAX_BOUND_RESOURCES`] resources or [`MAX_BOUND_DEMANDS`] demands
    /// gets such an answer without a record.
    pub fn with_count_bound(mut self) -> Self {
        let start = self.try_first_fit();
        let iterations = self.fit_iterations(COUNT_BOUND_FIT_WORK);
        self.fit_count_bound(
            start,
            iterations.max(COUNT_BOUND_MIN_ITERATIONS),
            PLAN_IMPROVE_WORK,
        )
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
        let (iterations, work) = match self.recommended_backend {
            WeightedSchedulerBackend::SparsePareto => (
                self.fit_iterations(COUNT_BOUND_FIT_WORK)
                    .max(COUNT_BOUND_MIN_ITERATIONS),
                PLAN_IMPROVE_WORK,
            ),
            WeightedSchedulerBackend::DenseLattice => {
                let shell = self.graded_shell_state_space();
                let space = shell.into_iter().chain(self.dense_state_space()).min();
                let states = self.reachable_state_bound(space.unwrap_or(0)) as u64;
                let work = states / COUNT_BOUND_DENSE_SHARE;
                (self.fit_iterations(work), work)
            }
        };
        if iterations < COUNT_BOUND_MIN_ITERATIONS {
            return self;
        }
        self.fit_count_bound(start, iterations, work)
    }

    /// Whether a first-fit plan is known to be optimal, so that the adaptive
    /// solves return it without a search.
    pub(crate) fn first_fit_is_optimal(&self) -> bool {
        self.first_fit.is_some()
    }

    /// The fitting iterations that `work` pays for, counted as
    /// [`COUNT_BOUND_FIT_WORK`] is.
    fn fit_iterations(&self, work: u64) -> u64 {
        (work / self.pass_work()).min(COUNT_BOUND_MAX_ITERATIONS)
    }

    /// The option-coordinate products of one pass over the options, or one.
    fn pass_work(&self) -> u64 {
        self.capacities.len().max(1) as u64 * u64::from(self.option_count).max(1)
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
    /// assigns every demand that has an option. The search starts from the
    /// larger of `plan` and the plan made at the fitted prices, improved
    /// within `work` option-coordinate products while the fitted bound allows
    /// a larger one; that plan is the answer when it meets the bound.
    fn fit_count_bound(
        mut self,
        (mut plan, mut examined): (Plan, u64),
        iterations: u64,
        work: u64,
    ) -> Self {
        let families = self.materialize_families();
        let fitted = if plan.len() == self.assignable() {
            SuffixBound::from_multipliers(
                &vec![0; self.capacities.len()],
                &self.capacities,
                &families,
            )
        } else {
            let plan = plan.len() as u32;
            SuffixBound::fit_above(&self.capacities, &families, plan, iterations as u32)
        };
        let fitted = fitted.and_then(|fitted| self.ordered_bound(&fitted, &families));
        let Ok(mut fitted) = fitted else {
            return self;
        };
        if self.first_fit.is_none() {
            let priced = Filling::new(&self, &[]).ranked(fitted.ranking());
            examined += priced.examined;
            if priced.plan.len() >= plan.len() {
                plan = priced.plan;
            }
            let (most, prices) = fitted.whole(&self.capacities);
            if plan.len() < most {
                let passes = self.pass_work().saturating_mul(PLAN_IMPROVE_PASSES);
                let improved = self.improved_plan(
                    &plan,
                    fitted.ranking(),
                    fitted.bound.denominator().ilog2(),
                    most,
                    work.min(passes),
                );
                examined += improved.1;
                if improved.0.len() > plan.len() {
                    plan = improved.0;
                }
            }
            if plan.len() >= most {
                self.keep_first_fit(&plan, examined, prices);
            }
        }
        fitted.plan = plan.into();
        self.count_bound = Some(fitted);
        self
    }

    /// The count bound at the prices of `fitted`, a bound over `families`, for
    /// the demands by ascending price, without a plan. The prices do not depend
    /// on the order; the suffix sums do.
    fn ordered_bound(
        &self,
        fitted: &SuffixBound,
        families: &[Vec<Vec<u32>>],
    ) -> Result<CountBound, BoundError> {
        let order = self.cheapest_first(fitted.multipliers());
        let ordered: Vec<Vec<Vec<u32>>> = (order.iter())
            .map(|&demand| families[demand as usize].clone())
            .collect();
        Ok(CountBound {
            bound: SuffixBound::over(
                fitted.multipliers(),
                fitted.denominator(),
                &self.capacities,
                &ordered,
            )?,
            order: order.into(),
            plan: Box::default(),
        })
    }

    /// Whether the sparse frontier prunes with a count bound.
    pub fn count_bound_enabled(&self) -> bool {
        self.count_bound.is_some()
    }

    /// Checks that the plan of `result`, a sparse solve of this problem, fits,
    /// that its loads and its list of unmatched demands are those of the plan,
    /// and what its certificate holds. The answer says whether that proves the
    /// plan optimal or only checks records, as [`replay_bound_witnesses`]
    /// describes, in the scope of
    /// [`WeightedParallelRepairResult::replay_dominance`].
    ///
    /// Two certificates prove the plan optimal. One is of the depth-first
    /// search, which counts decisions in [`CountBoundCertificate::exhausted`];
    /// [`replay_exhaustion`] proves the same again, with code that it does not
    /// share with the search. The other holds a record of the empty plan: no
    /// demand decided, none assigned, and no load. The check works out the
    /// bound of that record itself, from the certificate's prices, so that no
    /// plan at all has more demands than the bound, and compares it with the
    /// size of the plan.
    ///
    /// In every case the options come from this compiled problem, which leaves
    /// out those that do not fit or need no less than another. To check that
    /// step too, call [`replay_exhaustion`] with the original options, in the
    /// certificate's order.
    pub fn replay_count_bounds(
        &self,
        result: &WeightedParallelRepairResult,
    ) -> Result<CountBoundReplay, BoundReplayError> {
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
        let records = replay_bound_witnesses(
            &self.capacities,
            &families,
            &plan,
            &certificate.multipliers,
            certificate.denominator,
            &certificate.witnesses,
            &certificate.loads,
        )?;
        let replay = if certificate.exhausted != 0 {
            let checks = replay_exhaustion(
                &self.capacities,
                &families,
                plan.len() as u32,
                &certificate.multipliers,
                certificate.denominator,
            )?;
            CountBoundReplay::ProvedOptimal { checks }
        } else if certificate.witnesses.iter().any(|record| {
            // The replay above has shown that the loads are there.
            let loads = &certificate.loads[record.load_start as usize..][..self.capacities.len()];
            record.next_demand == 0 && record.repairs == 0 && loads.iter().all(|&load| load == 0)
        }) {
            CountBoundReplay::ProvedOptimal { checks: records }
        } else {
            CountBoundReplay::RecordsChecked { records }
        };
        self.check_summary(result)?;
        Ok(replay)
    }

    /// Checks that the loads and the unmatched demands that `result` lists are
    /// those of its assignment, whose demands are in the problem and distinct.
    fn check_summary(&self, result: &WeightedParallelRepairResult) -> Result<(), BoundReplayError> {
        let mut assigned = vec![false; self.families.len()];
        let mut totals = vec![0_u64; self.capacities.len()];
        for choice in &result.assignment {
            assigned[choice.demand as usize] = true;
            for (total, &load) in totals.iter_mut().zip(&choice.loads) {
                *total += u64::from(load);
            }
        }
        if *result.total_loads != *totals {
            return Err(BoundReplayError::TotalLoads);
        }
        let unmatched = (0_u32..).zip(&assigned).filter(|(_, &assigned)| !assigned);
        if !unmatched
            .map(|(demand, _)| demand)
            .eq(result.unmatched_demands.iter().copied())
        {
            return Err(BoundReplayError::UnmatchedDemands);
        }
        Ok(())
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
        seen.clear();
        let mut held = Held::new(governor.memory)
            .with(states)
            .with(updated)
            .with(seen)
            .with(witnesses)
            .with(lex_codes);
        held.grow(seen, seen_words, seen_words)?;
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
            // Each new state comes with a node, and there are no other nodes.
            held.grow(updated, capacity, capacity)?;
            held.grow(witnesses, capacity - states.len(), usize::MAX)?;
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
                    witnesses.push(PlanNode {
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
        // Without the codes the plans are compared node by node.
        let nodes = witnesses.len();
        let lex_codes_fit = lex_codes_fit && held.grow(lex_codes, nodes, nodes).is_ok();
        if lex_codes_fit {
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
                        && compare_witnesses(state.witness, best.witness, witnesses).is_gt()
                {
                    best = state;
                    best_repairs = repairs;
                }
            }
        }
        debug_assert_eq!(best_repairs, best.repairs());
        governor.counted = Some(best_repairs);
        best_options.clear();
        if best_options.capacity() < best_repairs as usize {
            best_options.reserve_exact(best_repairs as usize);
        }
        self.collect_plan(best.witness, witnesses, best_options);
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
        storage.arrival.clear();
        let held = &mut Held::new(governor.memory);
        let room = (held.grow(&mut storage.best, state_space, state_space))
            .and_then(|()| held.grow(&mut storage.arrival, state_space, state_space));
        if !governor.has_room(room)? {
            return Ok(CountedTypes::Declined { transitions: 0 });
        }
        storage.best.resize(state_space, UNREACHABLE);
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

        governor.counted = Some(optimum);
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
            DenseRoute::General => return self.solve_dense::<true, false>(parallel, governor),
            DenseRoute::Wide => return self.solve_dense::<true, true>(parallel, governor),
        }
        // The graded kernel stops only between layers and leaves its tree in
        // the workspace.
        .map_err(|error| {
            let (plans, listed) = self.graded_plans(&workspace.states, &workspace.witnesses);
            // Without the list the plan can be smaller, so the stop names the memory.
            let error = match error {
                SchedulerError::Refused(_) if !listed => room::refused(0),
                error => error,
            };
            let finished = FinishedPlans {
                nodes: &workspace.witnesses,
                layers: plans.as_slice(),
            };
            self.record_stop(governor, error, &[], finished)
        })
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
        self.solve_dense::<false, false>(false, &mut Governor::new(ScheduleLimits::UNLIMITED))
    }

    #[doc(hidden)]
    pub fn solve_dense_lattice_wide(&self) -> Result<WeightedParallelRepairResult, SchedulerError> {
        self.solve_dense::<true, true>(false, &mut Governor::new(ScheduleLimits::UNLIMITED))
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

        let mut witnesses = Vec::<PlanNode>::new();
        let mut states = vec![MixedRadixState {
            key: 0,
            witness: NONE,
            repairs: 0,
        }];
        let mut transitions_examined = 0u64;
        let mut peak_pareto_states = 1u32;

        for family in self.families.iter().copied() {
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
                        witnesses.push(PlanNode {
                            parent: state.witness,
                            option,
                        });
                        updated[incumbent as usize].repairs = repairs;
                        updated[incumbent as usize].witness = witness;
                    } else {
                        let witness =
                            u32::try_from(witnesses.len()).map_err(|_| SchedulerError::TooLarge)?;
                        witnesses.push(PlanNode {
                            parent: state.witness,
                            option,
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

        let (best_witness, _) = select_best_witness(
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
        witnesses: &[PlanNode],
        transitions_examined: u64,
        peak_pareto_states: u32,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let chosen = self.plan_of_node(witness, witnesses);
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

/// Moves the rows of `states`, which are in the order of the states, to the front of
/// `loads` without a gap, and drops the others.
fn compact_rows(states: &mut [ScheduleState], loads: &mut Vec<u32>, width: usize) {
    let mut end = 0;
    for state in states {
        let start = state.load_start as usize;
        if start != end {
            // A row is at a multiple of the width, so it does not reach over its new
            // place.
            let (front, rest) = loads.split_at_mut(start);
            for (place, &load) in front[end..end + width].iter_mut().zip(&*rest) {
                *place = load;
            }
            state.load_start = end as u32;
        }
        end += width;
    }
    loads.truncate(end);
}

/// Leaves in `states`, in their order, those that no other dominates: none has
/// as many repairs with no more load on any resource. Returns the comparisons
/// made, and charges `governor` with those of each state.
///
/// No two states may have the same loads, and the rows of `loads` must be in the
/// order of the states. A state's `aux` must be no less than that of any state
/// with no more load on any resource.
///
/// The states are visited by `aux`, and those with an equal one in the
/// lexicographic order of their rows, so a state comes after all that dominate
/// it. When one of those was not kept, one that was kept dominates it, and so
/// this state too. A comparison with the kept states therefore decides the same
/// as one with all states.
///
/// The states are sorted and moved in place. In a layer of at least
/// [`COPIED_ROWS_LAYER`] states the rows of the kept ones are copied to `copies`,
/// an empty buffer that `held` counts, to lie side by side. When its memory is
/// refused they are read where they are. Every dominated state is left out in either
/// case, after as many comparisons.
fn keep_undominated(
    states: &mut Vec<ScheduleState>,
    loads: &[u32],
    width: usize,
    held: &mut Held,
    copies: &mut Vec<u32>,
    governor: &mut Governor,
) -> Result<u64, SchedulerError> {
    governor.enter(WorkPass::KeptOnly);
    let row = |state: &ScheduleState| &loads[state.load_start as usize..][..width];
    debug_assert!((states.windows(2)).all(|pair| pair[0].load_start < pair[1].load_start));
    states.sort_unstable_by(|left, right| {
        (left.aux.cmp(&right.aux)).then_with(|| row(left).cmp(row(right)))
    });
    debug_assert!((states.windows(2)).all(|pair| row(&pair[0]) != row(&pair[1])));
    let room = states.len() * width.next_multiple_of(ROW_LANES);
    let comparisons =
        if states.len() >= COPIED_ROWS_LAYER && held.grow(copies, room, usize::MAX).is_ok() {
            compare_copied_rows(states, loads, width, copies, governor)
        } else {
            compare_rows_in_place(states, loads, width, governor)
        }?;
    states.sort_unstable_by_key(|state| state.load_start);
    Ok(comparisons)
}

/// Loads compared at once in [`compare_copied_rows`], without a branch between
/// them.
const ROW_LANES: usize = 4;
/// States of a layer from which copying the rows of the kept ones pays.
const COPIED_ROWS_LAYER: usize = 64;

/// The scan of [`keep_undominated`] over rows copied side by side, each filled up
/// with zeros to a multiple of [`ROW_LANES`]. `copies` has room for all.
// Kept out of line, as one kernel that the callers' loops do not absorb.
#[inline(never)]
fn compare_copied_rows(
    states: &mut Vec<ScheduleState>,
    loads: &[u32],
    width: usize,
    copies: &mut Vec<u32>,
    governor: &mut Governor,
) -> Result<u64, SchedulerError> {
    let stride = width.next_multiple_of(ROW_LANES);
    keep_visited(states, governor, |kept, state| {
        // The row of a state that was not kept is overwritten.
        copies.truncate(kept.len() * stride);
        let row = &loads[state.load_start as usize..][..width];
        // An element loop: a slice copy of runtime length would call memcpy.
        for lane in 0..stride {
            copies.push(row.get(lane).copied().unwrap_or(0));
        }
        let (rows, candidate) = copies.split_at(kept.len() * stride);
        let candidate = candidate.as_chunks::<ROW_LANES>().0;
        kept.iter()
            .zip(rows.chunks_exact(stride))
            .position(|(other, row)| {
                let mut lanes = row.as_chunks::<ROW_LANES>().0.iter().zip(candidate);
                other.repairs >= state.repairs
                    && lanes.all(|(left, right)| {
                        let above = left.iter().zip(right).map(|(left, right)| left > right);
                        !above.fold(false, |any, above| any | above)
                    })
            })
    })
}

/// The scan of [`keep_undominated`] over the rows in `loads`.
#[inline(never)]
fn compare_rows_in_place(
    states: &mut Vec<ScheduleState>,
    loads: &[u32],
    width: usize,
    governor: &mut Governor,
) -> Result<u64, SchedulerError> {
    let row = |state: &ScheduleState| &loads[state.load_start as usize..][..width];
    keep_visited(states, governor, |kept, state| {
        let candidate = row(state);
        kept.iter().position(|other| {
            other.repairs >= state.repairs
                && (row(other).iter().zip(candidate)).all(|(left, right)| left <= right)
        })
    })
}

/// Visits `states` in turn and leaves those for which `dominator`, given the
/// states kept so far, names none of them. Returns the comparisons made, up to
/// and including the dominator, and charges `governor` with those of each state.
#[inline(always)]
fn keep_visited(
    states: &mut Vec<ScheduleState>,
    governor: &mut Governor,
    mut dominator: impl FnMut(&[ScheduleState], &ScheduleState) -> Option<usize>,
) -> Result<u64, SchedulerError> {
    #[cfg(test)]
    let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    let mut total = 0_u64;
    let mut kept = 0;
    for index in 0..states.len() {
        let state = states[index];
        let dominator = dominator(&states[..kept], &state);
        let comparisons = dominator.map_or(kept, |position| position + 1) as u64;
        governor.charge::<true>(comparisons)?;
        total += comparisons;
        if dominator.is_none() {
            states[kept] = state;
            kept += 1;
        }
    }
    states.truncate(kept);
    Ok(total)
}

/// The last node and the number of repairs of the best of `states`, given as
/// (repairs, last node).
fn select_best_witness(
    states: impl IntoIterator<Item = (u32, u32)>,
    witnesses: &[PlanNode],
) -> (u32, u32) {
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
    (best_witness, best_repairs)
}

fn compare_witnesses(mut left: u32, mut right: u32, witnesses: &[PlanNode]) -> std::cmp::Ordering {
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

mod dense;
mod descent;
mod frontier;
mod improve;
mod larger;
mod plan_tree;
pub(crate) mod room;

use descent::Descent;
use frontier::SparseRepairStorage;

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod materialized_families_tests;

#[cfg(test)]
mod limits_tests;

#[cfg(test)]
mod count_bound_tests;

#[cfg(test)]
mod backend_tests;

#[cfg(test)]
mod reference_tests;
