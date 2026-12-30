//! Certified state-dominance pruning for the sparse scheduler frontier.
//!
//! The scheduler's dynamic program keeps, at each layer, an antichain of states
//! `(u, r)` where `u` is the committed load vector and `r` the repair count. A
//! state `s` dominates `t` when every completion of `t` is matched by a
//! completion of `s` at no greater load and no smaller repair count; the
//! frontier may then delete `t`. Comparing every state against every other would
//! decide this at a cost of `states^2 * width` per layer.
//!
//! This module needs fewer and cheaper comparisons, by three exact reductions,
//! and certifies every deletion it makes:
//!
//! 1. **Residual packing.** Each load vector is packed into one `u64`, one lane
//!    per resource, with a guard bit per lane. The componentwise comparison
//!    becomes a single borrow-free lane subtraction.
//! 2. **Kept-only comparison.** Dominance is transitive, so a state need only be
//!    compared against states already kept, not against every state.
//! 3. **Monotone ordering.** States are visited in descending residual mass, so
//!    every possible dominator of a state precedes it and the kept prefix is the
//!    complete candidate set.
//!
//! Every deletion appends a self-contained [`DominanceWitness`]. The replay
//! checker in [`replay_dominance_witnesses`] re-evaluates each comparison from
//! the record alone, unpacking lanes with shifts and masks rather than with the
//! solver's SWAR arithmetic, so it is an independent implementation of the
//! predicate and never re-solves the instance.

use crate::scheduler::{room::Held, SchedulerError};
use thiserror::Error;

/// Maximum number of kept candidates a single state may be compared against
/// before pruning is abandoned for that state.
///
/// Exceeding the budget keeps the state, which is always sound: retaining a
/// dominated state can only add work, never change the optimum. The cap bounds
/// the worst-case per-layer scan at `states * DOMINANCE_COMPARISON_BUDGET`.
///
/// The cap is set two orders of magnitude above the largest frontier this
/// crate's kernels reach, so that it is a safety valve rather than a pruning
/// policy. While it does not bind, the certified scan keeps exactly the states
/// that no other dominates; once it binds the scan keeps more, so results stay
/// exact but pruning weakens.
pub const DOMINANCE_COMPARISON_BUDGET: usize = 1 << 22;

/// Maximum number of witness records retained for one solve.
///
/// When the buffer is full the scan stops pruning rather than pruning without a
/// certificate, so the emitted witness list always accounts for every deletion.
pub const DOMINANCE_WITNESS_CAPACITY: usize = 1 << 20;

/// Comparisons of the certified scan between charges of the work limit; at
/// a few nanoseconds each, a block takes tens of microseconds.
pub(crate) const DOMINANCE_CHARGE_BLOCK: u64 = 1 << 14;

/// Which dominance relation the sparse frontier decides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DominanceMode {
    /// The exact relation, decided by the certified scan, which records each
    /// deletion. Optimum, repair count, and witness assignment are those of
    /// [`Self::Legacy`].
    #[default]
    Exact,
    /// Exact dominance relaxed by clamping each residual at the maximum load the
    /// remaining demands can still place on that resource. Prunes at least as
    /// much and preserves the optimal repair count, but may return a different
    /// optimal assignment. See the module documentation of the trade.
    ClampedSuffix,
    /// The exact relation without records: the scan that a solve otherwise uses
    /// only for a layer that the certified scan declines. The two scans share no
    /// code, only the step that moves the kept loads together afterwards. Emits no
    /// witnesses.
    Legacy,
}

impl DominanceMode {
    /// Whether this mode uses the certified fast path.
    #[inline]
    pub fn certified(self) -> bool {
        !matches!(self, Self::Legacy)
    }
}

/// Bit layout packing one load or residual vector into a single `u64`.
///
/// Resource `c` occupies `value_bits(c) + 1` bits starting at `shift(c)`. The
/// top bit of each lane is a guard that is zero in every stored value and is
/// what makes the lane-wise comparison borrow-free.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DominanceLayout {
    shifts: Box<[u32]>,
    value_bits: Box<[u32]>,
    capacities: Box<[u32]>,
    guard: u64,
}

impl DominanceLayout {
    /// Builds the layout, or `None` when a lane limit cannot fit in `u32`
    /// or the packed lanes would exceed 64 bits.
    pub fn new(capacities: &[u32]) -> Option<Self> {
        if capacities.is_empty() {
            return None;
        }
        let mut shifts = Vec::with_capacity(capacities.len());
        let mut value_bits = Vec::with_capacity(capacities.len());
        let mut shift = 0u32;
        let mut guard = 0u64;
        for &capacity in capacities {
            let bits = (u64::from(capacity) + 1)
                .next_power_of_two()
                .trailing_zeros();
            let lane_bits = bits.checked_add(1)?;
            if bits >= u32::BITS || shift.checked_add(lane_bits)? > 64 {
                return None;
            }
            shifts.push(shift);
            value_bits.push(bits);
            guard |= 1u64 << (shift + bits);
            shift += lane_bits;
        }
        Some(Self {
            shifts: shifts.into_boxed_slice(),
            value_bits: value_bits.into_boxed_slice(),
            capacities: capacities.into(),
            guard,
        })
    }

    /// Number of resources this layout covers.
    #[inline]
    pub fn width(&self) -> usize {
        self.shifts.len()
    }

    /// Extracts resource `coordinate` from a packed vector.
    #[inline]
    pub fn lane(&self, packed: u64, coordinate: usize) -> u32 {
        let bits = self.value_bits[coordinate];
        let mask = (1u64 << bits) - 1;
        ((packed >> self.shifts[coordinate]) & mask) as u32
    }

    /// Exclusive upper bound on a value stored in lane `coordinate`.
    #[inline]
    pub fn lane_limit(&self, coordinate: usize) -> u32 {
        1u32 << self.value_bits[coordinate]
    }

    /// Capacity of resource `coordinate`, the largest residual it can hold.
    #[inline]
    pub fn capacity(&self, coordinate: usize) -> u32 {
        self.capacities[coordinate]
    }

    /// Extracts resource `coordinate` including its guard bit.
    ///
    /// [`Self::lane`] masks the guard away, so a forged vector that sets a guard
    /// bit would read back as a legal value; the replay checker uses this
    /// instead to see the bit a well-formed vector must leave clear.
    #[inline]
    pub fn lane_raw(&self, packed: u64, coordinate: usize) -> u32 {
        let lane_bits = self.value_bits[coordinate] + 1;
        let mask = (1u64 << lane_bits) - 1;
        ((packed >> self.shifts[coordinate]) & mask) as u32
    }

    /// Bits above the highest lane, which a well-formed vector leaves clear.
    #[inline]
    fn tail_mask(&self) -> u64 {
        let last = self.shifts.len() - 1;
        let end = self.shifts[last] + self.value_bits[last] + 1;
        if end >= 64 {
            0
        } else {
            u64::MAX << end
        }
    }

    /// Packs one residual vector. Values at or above a lane limit are rejected.
    #[inline]
    fn pack(&self, values: &[u32]) -> Option<u64> {
        let mut packed = 0u64;
        for (coordinate, &value) in values.iter().enumerate() {
            if value >= self.lane_limit(coordinate) {
                return None;
            }
            packed |= u64::from(value) << self.shifts[coordinate];
        }
        Some(packed)
    }

    /// Lane-wise `left >= right`, decided with one borrow-free subtraction.
    ///
    /// Each lane holds `left_c + 2^bits - right_c`, which stays inside the lane
    /// because both operands are below `2^bits`, and whose guard bit is set
    /// exactly when `left_c >= right_c`.
    #[inline]
    fn dominates_packed(&self, left: u64, right: u64) -> bool {
        ((left | self.guard) - right) & self.guard == self.guard
    }
}

/// One certified deletion: the surviving state, the deleted state, and the
/// comparison vectors that justify the deletion.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DominanceWitness {
    /// Packed residual vector of the surviving state.
    pub packed_dominator: u64,
    /// Packed residual vector of the deleted state.
    pub packed_pruned: u64,
    /// Frontier index of the survivor within its layer.
    pub dominator: u32,
    /// Frontier index of the deleted state within its layer.
    pub pruned: u32,
    /// Repair count of the survivor.
    pub dominator_repairs: u32,
    /// Repair count of the deleted state.
    pub pruned_repairs: u32,
}

const _: () = assert!(std::mem::size_of::<DominanceWitness>() == 32);
const _: () = assert!(std::mem::align_of::<DominanceWitness>() == 8);

/// Why a witness list failed replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum DominanceReplayError {
    #[error("dominance witness {index} names one state as its own dominator")]
    SelfDominating { index: usize },
    #[error("dominance witness {index} has a dominator with fewer repairs")]
    RepairsNotDominating { index: usize },
    #[error("dominance witness {index} fails the comparison on resource {coordinate}")]
    LoadNotDominating { index: usize, coordinate: usize },
    #[error(
        "dominance witness {index} has a lane value outside its layout on resource {coordinate}"
    )]
    LaneOutOfRange { index: usize, coordinate: usize },
    #[error("dominance witness layer boundaries are not increasing at layer {layer}")]
    LayerBoundsNotMonotone { layer: usize },
    #[error("dominance witness {index} names a dominator that its own layer deletes")]
    DominatorDeleted { index: usize },
}

/// Re-evaluates every recorded comparison from the records alone.
///
/// Returns the number of deletions verified. The checker never consults the
/// problem, the compiled options, or the dynamic program, and it unpacks lanes
/// with shifts and masks rather than with the solver's packed arithmetic.
///
/// A dominator that the same layer deletes is refused, because two equal states
/// could then delete each other. Records before the first start are a layer.
pub fn replay_dominance_witnesses(
    layout: &DominanceLayout,
    witnesses: &[DominanceWitness],
    layer_starts: &[u32],
) -> Result<u64, DominanceReplayError> {
    let mut previous = 0u32;
    for (layer, &start) in layer_starts.iter().enumerate() {
        if start < previous || start as usize > witnesses.len() {
            return Err(DominanceReplayError::LayerBoundsNotMonotone { layer });
        }
        previous = start;
    }
    for (index, witness) in witnesses.iter().enumerate() {
        if witness.dominator == witness.pruned {
            return Err(DominanceReplayError::SelfDominating { index });
        }
        if witness.dominator_repairs < witness.pruned_repairs {
            return Err(DominanceReplayError::RepairsNotDominating { index });
        }
        let tail = layout.tail_mask();
        if witness.packed_dominator & tail != 0 || witness.packed_pruned & tail != 0 {
            return Err(DominanceReplayError::LaneOutOfRange {
                index,
                coordinate: 0,
            });
        }
        for coordinate in 0..layout.width() {
            // Read the guard bit too: a forged vector that sets one would read
            // back as a legal value through the masking accessor.
            let dominator = layout.lane_raw(witness.packed_dominator, coordinate);
            let pruned = layout.lane_raw(witness.packed_pruned, coordinate);
            let ceiling = layout
                .lane_limit(coordinate)
                .min(layout.capacity(coordinate).saturating_add(1));
            if dominator >= ceiling || pruned >= ceiling {
                return Err(DominanceReplayError::LaneOutOfRange { index, coordinate });
            }
            if dominator < pruned {
                return Err(DominanceReplayError::LoadNotDominating { index, coordinate });
            }
        }
    }
    let mut start = 0;
    let ends = layer_starts.iter().map(|&end| end as usize);
    for end in ends.chain([witnesses.len()]) {
        let layer = &witnesses[start..end];
        let mut deleted: Vec<u32> = layer.iter().map(|witness| witness.pruned).collect();
        deleted.sort_unstable();
        let kept = |witness: &DominanceWitness| deleted.binary_search(&witness.dominator).is_err();
        if let Some(index) = layer.iter().position(|witness| !kept(witness)) {
            let index = start + index;
            return Err(DominanceReplayError::DominatorDeleted { index });
        }
        start = end;
    }
    Ok(witnesses.len() as u64)
}

/// Serialized size of a witness list, in bytes.
#[inline]
pub fn dominance_witness_bytes(witnesses: &[DominanceWitness]) -> u64 {
    std::mem::size_of_val(witnesses) as u64
}

/// Counters describing one solve's pruning.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DominanceCounters {
    /// States deleted by a certified dominance comparison.
    pub pruned_states: u64,
    /// Candidate comparisons performed by the certified scan.
    pub comparisons: u64,
    /// States kept because their comparison budget ran out.
    pub budget_exhausted: u64,
    /// States kept because the witness buffer was full.
    pub witness_capacity_exhausted: u64,
}

/// Reusable, presized storage for the certified frontier scan.
///
/// Frontier and certificate buffers are reserved before each pass, by
/// [`Self::prepare`] for a whole solve or, inside the crate, for one layer at
/// a time. Resource-width and suffix buffers are sized during solve setup.
/// A dominance pass only writes prepared storage; it never grows it.
#[derive(Debug, Default)]
pub struct DominanceStorage {
    layout: Option<DominanceLayout>,
    mode: DominanceMode,
    /// Per-resource comparison bound, capped at the largest `u32` value.
    suffix_maximum: Vec<u32>,
    /// Per-demand, per-resource maximum load, row-major over demands.
    demand_maximum: Vec<u32>,
    /// Scratch residual vector, one entry per resource.
    residual: Vec<u32>,
    /// Packed residual vector of each state in the layer, by state index.
    packed: Vec<u64>,
    /// Residual mass of each state in the layer, by state index.
    mass: Vec<u64>,
    /// Visit order: state indices sorted by descending residual mass.
    order: Vec<u32>,
    /// Indices of kept states, in visit order.
    kept: Vec<u32>,
    /// Packed residuals of kept states, parallel to `kept`.
    kept_packed: Vec<u64>,
    /// Repair counts of kept states, parallel to `kept`.
    kept_repairs: Vec<u32>,
    witnesses: Vec<DominanceWitness>,
    layer_starts: Vec<u32>,
    counters: DominanceCounters,
    /// Exact remaining load totals, updated once per demand layer.
    suffix_totals: Vec<u64>,
    /// Most states of one layer, passes of one solve, and witnesses of one
    /// solve; see [`Self::limit`].
    state_limit: usize,
    layer_limit: usize,
    witness_limit: usize,
}

/// Entries that [`grow_within`] first makes room for, so that a small search
/// reserves once: under 100 KiB in all the buffers of a sparse solve.
const FIRST_CAPACITY: usize = 1 << 10;

/// Makes room for `needed` entries in all in `buffer`, which is no more than
/// `limit`. The capacity at least doubles, from [`FIRST_CAPACITY`] up to
/// `limit`, so that a buffer growing layer by layer is reallocated only a few
/// times. Returns false when the room cannot be reserved.
pub(crate) fn grow_within<T>(buffer: &mut Vec<T>, needed: usize, limit: usize) -> bool {
    if needed <= buffer.capacity() {
        return true;
    }
    #[cfg(test)]
    if tests::refuses_growth() {
        return false;
    }
    let doubled = buffer.capacity().saturating_mul(2).max(FIRST_CAPACITY);
    reserve_within(buffer, needed, doubled.min(limit).max(needed))
}

/// Makes room for `wanted` entries in all in `buffer`, or for the `needed` ones when
/// that is refused.
pub(crate) fn reserve_within<T>(buffer: &mut Vec<T>, needed: usize, wanted: usize) -> bool {
    let length = buffer.len();
    buffer.try_reserve_exact(wanted - length).is_ok()
        || buffer.try_reserve_exact(needed - length).is_ok()
}

impl DominanceStorage {
    /// Resets the storage for a new solve over these capacities.
    ///
    /// Allocation happens here and in the reservations before a pass, never
    /// inside one. The storage accepts no states until [`Self::prepare`] is
    /// called again. Exact remaining load totals produce a capped `suffix_maximum`
    /// comparison bound, updated layer by layer by [`Self::advance_layer`].
    pub fn begin_solve(&mut self, capacities: &[u32], mode: DominanceMode) {
        self.mode = mode;
        self.state_limit = 0;
        self.layout = mode
            .certified()
            .then(|| DominanceLayout::new(capacities))
            .flatten();
        self.suffix_maximum.clear();
        self.suffix_maximum.resize(capacities.len(), 0);
        self.suffix_totals.clear();
        self.residual.clear();
        self.residual.resize(capacities.len(), 0);
        self.witnesses.clear();
        self.layer_starts.clear();
        self.counters = DominanceCounters::default();
    }

    /// Limits every layer of a solve to `states` states, the solve to `layers`
    /// passes, and its witnesses to [`DOMINANCE_WITNESS_CAPACITY`] or to what
    /// the two allow. The limits, not the capacity that the buffers happen to
    /// have, decide what the scan accepts, so a reused storage and a new one
    /// give the same result. Returns false, and allows no states, for an
    /// unavailable layout or unrepresentable limits.
    pub(crate) fn limit(&mut self, states: usize, layers: usize) -> bool {
        self.state_limit = 0;
        if self.layout.is_none() || u32::try_from(states).is_err() || u32::try_from(layers).is_err()
        {
            return false;
        }
        self.state_limit = states;
        self.layer_limit = layers;
        self.witness_limit = states
            .saturating_mul(layers)
            .min(DOMINANCE_WITNESS_CAPACITY);
        #[cfg(test)]
        {
            self.witness_limit = self.witness_limit.min(tests::record_limit());
        }
        true
    }

    /// Reserves the scratch of one pass over `states` states, no more than the limit,
    /// before the pass, which declines the layer without it. `held` counts the buffers.
    pub(crate) fn reserve_layer(
        &mut self,
        held: &mut Held,
        states: usize,
    ) -> Result<(), SchedulerError> {
        let limit = self.state_limit;
        for buffer in [&mut self.packed, &mut self.mass, &mut self.kept_packed] {
            held.grow(buffer, states, limit)?;
        }
        for buffer in [&mut self.order, &mut self.kept, &mut self.kept_repairs] {
            held.grow(buffer, states, limit)?;
        }
        held.grow(&mut self.layer_starts, 1, self.layer_limit)
    }

    /// Reserves a witness for each of `states` states, up to the limit. Without this room
    /// a pass keeps the states that it cannot delete with a record.
    pub(crate) fn reserve_witnesses(
        &mut self,
        held: &mut Held,
        states: usize,
    ) -> Result<(), SchedulerError> {
        let left = self.witness_limit.saturating_sub(self.witnesses.len());
        held.grow(&mut self.witnesses, states.min(left), self.witness_limit)
    }

    /// Prepares bounded scratch, output and certificate capacity before solving.
    ///
    /// `states` bounds one frontier and `layers` bounds the number of passes.
    /// Witness storage is capped at [`DOMINANCE_WITNESS_CAPACITY`]. A pass
    /// declines a frontier beyond the bounds or insufficient scratch without
    /// changing its output mask; a full witness pool keeps states rather than
    /// deleting without a certificate. Returns false for an unavailable
    /// layout, unrepresentable bounds, or failed reservation.
    pub fn prepare(&mut self, states: usize, layers: usize, keep: &mut Vec<u8>) -> bool {
        self.clear_scratch();
        self.limit(states, layers)
            && self.reserve_layer(&mut Held::default(), states).is_ok()
            && grow_within(keep, states, states)
            && grow_within(&mut self.layer_starts, layers, layers)
            && grow_within(&mut self.witnesses, self.witness_limit, self.witness_limit)
    }

    /// The most states that a layer may have.
    #[inline]
    pub(crate) fn state_limit(&self) -> usize {
        self.state_limit
    }

    /// Whether the certified path is available for this solve.
    #[inline]
    pub fn certified(&self) -> bool {
        self.layout.is_some()
    }

    /// Per-resource comparison bounds, for the caller to fill before layer 0.
    /// Bounds above `u32::MAX` compare identically to `u32::MAX`.
    #[inline]
    pub fn suffix_maximum_mut(&mut self) -> &mut [u32] {
        &mut self.suffix_maximum
    }

    /// Whether this solve needs the caller to supply per-demand load maxima.
    ///
    /// Only [`DominanceMode::ClampedSuffix`] does; the exact relation ignores
    /// the remaining demands entirely.
    #[inline]
    pub fn needs_suffix_maxima(&self) -> bool {
        self.layout.is_some() && matches!(self.mode, DominanceMode::ClampedSuffix)
    }

    /// Returns a zeroed `demands * width` row-major table for the caller to fill
    /// with each demand's maximum load on each resource.
    pub fn begin_suffix_maxima(&mut self, demands: usize, width: usize) -> &mut [u32] {
        self.demand_maximum.clear();
        self.demand_maximum.resize(demands * width, 0);
        &mut self.demand_maximum
    }

    /// Sums the filled table into the layer-0 suffix maximum.
    pub fn seed_suffix_maxima(&mut self, width: usize) {
        self.suffix_totals.clear();
        self.suffix_totals.resize(width, 0);
        for row in self.demand_maximum.chunks_exact(width) {
            for (total, &value) in self.suffix_totals.iter_mut().zip(row) {
                // Scheduler demand indices and each maximum are u32, so their sum fits u64.
                *total += u64::from(value);
            }
        }
        for (bound, &total) in self.suffix_maximum.iter_mut().zip(&self.suffix_totals) {
            *bound = total.min(u64::from(u32::MAX)) as u32;
        }
    }

    /// Removes the just-decided demand's contribution from the suffix maximum.
    /// Call once per demand in layer order after seeding.
    #[inline]
    pub fn advance_layer(&mut self, demand: usize, width: usize) {
        let Some(row) = self
            .demand_maximum
            .get(demand * width..(demand + 1) * width)
        else {
            return;
        };
        for ((remaining, bound), &used) in self
            .suffix_totals
            .iter_mut()
            .zip(&mut self.suffix_maximum)
            .zip(row)
        {
            *remaining -= u64::from(used);
            *bound = (*remaining).min(u64::from(u32::MAX)) as u32;
        }
    }

    /// Counters for the solve so far.
    #[inline]
    pub fn counters(&self) -> DominanceCounters {
        self.counters
    }

    /// Whether a pass of this solve may have kept a state that another
    /// dominates, for want of room to record it or of comparisons.
    #[inline]
    pub(crate) fn kept_dominated(&self) -> bool {
        self.counters.witness_capacity_exhausted | self.counters.budget_exhausted != 0
    }

    /// The layout, when the certified path is active.
    #[inline]
    pub fn layout(&self) -> Option<&DominanceLayout> {
        self.layout.as_ref()
    }

    /// The witness list accumulated so far.
    #[inline]
    pub fn witnesses(&self) -> &[DominanceWitness] {
        &self.witnesses
    }

    /// Per-layer start offsets into the witness list.
    #[inline]
    pub fn layer_starts(&self) -> &[u32] {
        &self.layer_starts
    }

    /// Adds the buffers of a pass and the witnesses to `held`.
    pub(crate) fn count_in(&mut self, held: Held) -> Held {
        held.with(&mut self.packed)
            .with(&mut self.mass)
            .with(&mut self.kept_packed)
            .with(&mut self.order)
            .with(&mut self.kept)
            .with(&mut self.kept_repairs)
            .with(&mut self.witnesses)
            .with(&mut self.layer_starts)
    }

    /// Empties the scratch of a pass.
    pub(crate) fn clear_scratch(&mut self) {
        self.packed.clear();
        self.mass.clear();
        self.kept_packed.clear();
        self.order.clear();
        self.kept.clear();
        self.kept_repairs.clear();
    }

    /// Releases excess retained capacity after a workload-size change.
    pub fn shrink_to_fit(&mut self) {
        self.suffix_maximum.shrink_to_fit();
        self.suffix_totals.shrink_to_fit();
        self.demand_maximum.shrink_to_fit();
        self.residual.shrink_to_fit();
        self.packed.shrink_to_fit();
        self.mass.shrink_to_fit();
        self.order.shrink_to_fit();
        self.kept.shrink_to_fit();
        self.kept_packed.shrink_to_fit();
        self.kept_repairs.shrink_to_fit();
        self.witnesses.shrink_to_fit();
        self.layer_starts.shrink_to_fit();
    }
}

/// A state's committed load vector and repair count, as the scan sees it.
///
/// This is the caller's view of `ScheduleState`; the scan does not know the
/// frontier's record layout.
#[derive(Clone, Copy, Debug)]
pub struct FrontierState {
    /// Offset of this state's load vector in the caller's flat load array.
    pub load_start: u32,
    /// Repairs performed to reach this state.
    pub repairs: u32,
}

/// Decides the antichain for one layer and certifies every deletion.
///
/// Writes `1` into `keep[i]` for each retained state. Returns `false` when the
/// certified path is unavailable, in which case `keep` is untouched and the
/// caller must run its own scan.
///
/// The scan performs no allocation: call [`DominanceStorage::prepare`] before
/// solving. Insufficient scratch declines the pass without changing `keep`.
pub fn certified_pareto_keep_into(
    storage: &mut DominanceStorage,
    states: &[FrontierState],
    loads: &[u32],
    capacities: &[u32],
    keep: &mut Vec<u8>,
) -> bool {
    let unlimited = &mut |_| Ok::<(), std::convert::Infallible>(());
    match certified_pareto_keep_charged(storage, states, loads, capacities, keep, unlimited) {
        Ok(certified) => certified,
        Err(never) => match never {},
    }
}

/// [`certified_pareto_keep_into`], passing `charge` the comparisons made, as
/// [`DominanceCounters::comparisons`] counts them: after each visited state
/// that ends a block of at least [`DOMINANCE_CHARGE_BLOCK`] comparisons, and
/// the rest at the end. An error from `charge` stops the scan at once and is
/// returned; `keep` and the witness record are then incomplete for this
/// layer.
pub(crate) fn certified_pareto_keep_charged<E>(
    storage: &mut DominanceStorage,
    states: &[FrontierState],
    loads: &[u32],
    capacities: &[u32],
    keep: &mut Vec<u8>,
    charge: &mut impl FnMut(u64) -> Result<(), E>,
) -> Result<bool, E> {
    if matches!(storage.mode, DominanceMode::ClampedSuffix) {
        certified_pareto_keep_impl::<true, E>(storage, states, loads, capacities, keep, charge)
    } else {
        certified_pareto_keep_impl::<false, E>(storage, states, loads, capacities, keep, charge)
    }
}

// Kept out of line, as one kernel the caller's loop does not absorb.
#[inline(never)]
fn certified_pareto_keep_impl<const CLAMP: bool, E>(
    storage: &mut DominanceStorage,
    states: &[FrontierState],
    loads: &[u32],
    capacities: &[u32],
    keep: &mut Vec<u8>,
    charge: &mut impl FnMut(u64) -> Result<(), E>,
) -> Result<bool, E> {
    #[cfg(test)]
    let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    let DominanceStorage {
        layout,
        mode: _,
        suffix_maximum,
        demand_maximum: _,
        residual,
        packed,
        mass,
        order,
        kept,
        kept_packed,
        kept_repairs,
        witnesses,
        layer_starts,
        counters,
        suffix_totals: _,
        state_limit,
        layer_limit,
        witness_limit,
    } = storage;
    let Some(layout) = layout.as_ref() else {
        return Ok(false);
    };
    let count = states.len();
    if count > *state_limit
        || [
            packed.capacity(),
            mass.capacity(),
            order.capacity(),
            kept.capacity(),
            kept_packed.capacity(),
            kept_repairs.capacity(),
            keep.capacity(),
        ]
        .into_iter()
        .any(|capacity| capacity < count)
        || layer_starts.len() >= layer_starts.capacity().min(*layer_limit)
    {
        return Ok(false);
    }
    let width = capacities.len();
    packed.clear();
    mass.clear();
    order.clear();
    kept.clear();
    kept_packed.clear();
    kept_repairs.clear();
    layer_starts.push(witnesses.len() as u32);

    // Pack every state's residual vector once. A residual is `cap - load`,
    // optionally clamped at the load the remaining demands can still place;
    // dominance on loads is the reverse inequality on residuals.
    for state in states {
        let start = state.load_start as usize;
        let mut residual_mass = 0u64;
        for coordinate in 0..width {
            let free = capacities[coordinate] - loads[start + coordinate];
            let free = if CLAMP {
                free.min(suffix_maximum[coordinate])
            } else {
                free
            };
            residual[coordinate] = free;
            residual_mass += u64::from(free);
        }
        let Some(state_packed) = layout.pack(residual) else {
            // A residual outside its lane cannot happen for a capacity-feasible
            // state, but bail to the caller's scan rather than emit an
            // uncheckable witness.
            layer_starts.pop();
            return Ok(false);
        };
        packed.push(state_packed);
        mass.push(residual_mass);
    }

    // Visit in descending residual mass. A dominator's residual is at least the
    // dominated state's in every coordinate, so its mass is at least as large
    // and it is visited first; ties break on repairs so that within a group of
    // equal residual vectors the survivor is the one with the most repairs.
    keep.clear();
    for index in 0..states.len() as u32 {
        order.push(index);
        keep.push(0);
    }
    order.sort_unstable_by_key(|&index| {
        let index = index as usize;
        (
            std::cmp::Reverse(mass[index]),
            std::cmp::Reverse(states[index].repairs),
            index as u32,
        )
    });

    // The capacity is below the limit only when memory was refused. The list
    // is longer than the limit when `prepare` lowered it between passes.
    let witness_limit = witnesses.capacity().min(*witness_limit);
    #[cfg(not(test))]
    let budget = DOMINANCE_COMPARISON_BUDGET;
    #[cfg(test)]
    let budget = tests::comparison_budget();
    // Comparisons are charged in blocks: the counter is compared with the
    // next block's end, and only a passed end calls `charge`.
    let mut charged = counters.comparisons;
    let mut charge_at = charged + DOMINANCE_CHARGE_BLOCK;
    for &visited in order.iter() {
        let index = visited as usize;
        let candidate = packed[index];
        let repairs = states[index].repairs;
        let limit = kept.len().min(budget);
        let mut dominator = usize::MAX;
        let mut comparisons = 0usize;
        {
            // Validate the parallel buffer lengths once, outside the comparison loop.
            let repair_prefix = &kept_repairs[..limit];
            let packed_prefix = &kept_packed[..limit];
            while comparisons < limit {
                if repair_prefix[comparisons] >= repairs
                    && layout.dominates_packed(packed_prefix[comparisons], candidate)
                {
                    dominator = comparisons;
                    break;
                }
                comparisons += 1;
            }
        }
        counters.comparisons += comparisons as u64 + u64::from(dominator != usize::MAX);
        if counters.comparisons >= charge_at {
            charge(counters.comparisons - charged)?;
            charged = counters.comparisons;
            charge_at = charged + DOMINANCE_CHARGE_BLOCK;
        }

        // Keeping a state is always sound, so both exhaustion paths fall back to
        // it: an unpruned frontier can only add work, never change the optimum.
        let exhausted_budget = dominator == usize::MAX && kept.len() > budget;
        let exhausted_witnesses = dominator != usize::MAX && witnesses.len() >= witness_limit;
        if dominator == usize::MAX || exhausted_witnesses {
            counters.budget_exhausted += u64::from(exhausted_budget);
            counters.witness_capacity_exhausted += u64::from(exhausted_witnesses);
            keep[index] = 1;
            kept.push(visited);
            kept_packed.push(candidate);
            kept_repairs.push(repairs);
            continue;
        }
        witnesses.push(DominanceWitness {
            packed_dominator: kept_packed[dominator],
            packed_pruned: candidate,
            dominator: kept[dominator],
            pruned: visited,
            dominator_repairs: kept_repairs[dominator],
            pruned_repairs: repairs,
        });
        counters.pruned_states += 1;
    }
    charge(counters.comparisons - charged)?;
    Ok(true)
}

#[cfg(test)]
pub(crate) mod tests;
