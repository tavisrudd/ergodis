//! The search that keeps a layer of undominated states and finds equal loads through
//! a directory of hashes.

use super::plan_tree::{add_node, PlanNode, PlanTree};
use super::room::{Buffers, Held};
use super::{
    compact_rows, keep_undominated, select_best_witness, CountBound, CountBoundCertificate,
    Governor, ScheduleState, SchedulerError, WeightedParallelRepairResult, WeightedRepairChoice,
    WeightedRepairProblem, WorkPass, NONE,
};
use crate::scheduler_bound::{BoundWitness, BOUND_WITNESS_LOAD_CAPACITY};
// Dominance hook: certified dominance pruning lives in its own module.
use crate::scheduler_dominance::{
    certified_pareto_keep_charged, DominanceStorage, FrontierState, DOMINANCE_WITNESS_CAPACITY,
};
use ergodis_sat::outcome::Resource;

/// Count-bound deletion records presized per job of a problem.
const COUNT_BOUND_RECORDS_PER_JOB: usize = 1 << 10;

/// The buffers of a frontier search. Another search can use them again, whatever its
/// problem.
#[derive(Debug, Default)]
pub(super) struct SparseRepairStorage {
    budget: Held,
    loads: Vec<u32>,
    /// Rows of loads that a scan compares, or an order of the states.
    copies: Vec<u32>,
    plans: PlanTree,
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
    /// How many options the search counted in `incumbent`, apart from it.
    incumbent_counted: u32,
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

    /// How many more states there is room for. At most half of the buckets are used.
    fn room(&self) -> usize {
        self.buckets.len() / 2 - self.len
    }

    /// Makes room for `more` states after `states`, which are all in the directory.
    /// `held` counts the buckets.
    fn grow(
        &mut self,
        held: &mut Held,
        more: usize,
        states: &mut [ScheduleState],
        loads: &[u32],
        hash_weights: &[u64],
    ) -> Result<(), SchedulerError> {
        if more <= self.room() {
            return Ok(());
        }
        let entries = states.len().saturating_add(more).max(8);
        let size = (entries.checked_next_power_of_two()).and_then(|size| size.checked_mul(2));
        let size = size.ok_or(SchedulerError::TooLarge)?;
        // The states are entered anew, so the old buckets need not stay meanwhile, and a
        // refusal leaves an empty directory.
        self.buckets.clear();
        self.len = 0;
        held.grow(&mut self.buckets, size, size)?;
        self.buckets.resize(size, EpochHead::default());
        self.mask = size - 1;
        for (id, state) in states.iter_mut().enumerate() {
            let hash = fingerprint_load(loads, state.load_start as usize, hash_weights);
            state.aux = self.get(hash).unwrap_or(NONE);
            self.insert(hash, id as u32);
        }
        Ok(())
    }
}

impl Buffers for SparseRepairStorage {
    fn budget(&mut self) -> &mut Held {
        &mut self.budget
    }

    fn count_in(&mut self, held: Held) -> Held {
        if held.freeing && self.heads.len == 0 {
            self.heads.buckets.clear();
        }
        let held = held
            .with(&mut self.loads)
            .with(&mut self.copies)
            .with(&mut self.states)
            .with(&mut self.updated)
            .with(&mut self.heads.buckets)
            .with(&mut self.keep)
            .with(&mut self.frontier)
            .with(&mut self.bound_witnesses)
            .with(&mut self.bound_loads);
        self.plans.count_in(self.dominance.count_in(held))
    }

    fn grow_layer(&mut self, held: &mut Held, more: usize) -> Result<(), SchedulerError> {
        let loads = more.saturating_mul(self.hash_weights.len());
        held.grow(&mut self.loads, loads, usize::MAX)?;
        self.plans.grow(held, more)?;
        self.grow_states(held, more)
    }
}

impl SparseRepairStorage {
    /// Makes room for `more` states without their loads.
    fn grow_states(&mut self, held: &mut Held, more: usize) -> Result<(), SchedulerError> {
        held.grow(&mut self.updated, more, usize::MAX)?;
        (self.heads).grow(
            held,
            more,
            &mut self.updated,
            &self.loads,
            &self.hash_weights,
        )
    }

    /// Makes room to copy the states to an empty layer.
    #[inline(never)]
    fn begin_layer(&mut self) -> Result<(), SchedulerError> {
        self.room(|storage, held| storage.grow_states(held, storage.states.len()))
    }

    /// Empties what only the pruning of a layer reads.
    fn clear_scratch(&mut self) {
        self.copies.clear();
        self.keep.clear();
        self.frontier.clear();
        self.dominance.clear_scratch();
    }

    /// Frees all but the plans, which a stopped search still needs.
    #[cold]
    fn free(&mut self) {
        *self = Self {
            plans: std::mem::take(&mut self.plans),
            incumbent: std::mem::take(&mut self.incumbent),
            incumbent_counted: self.incumbent_counted,
            ..Self::default()
        };
    }

    /// Releases the capacity that the buffers do not use.
    pub(super) fn shrink_to_fit(&mut self) {
        self.loads.shrink_to_fit();
        self.copies.shrink_to_fit();
        self.plans.shrink_to_fit();
        self.states.shrink_to_fit();
        self.updated.shrink_to_fit();
        self.scratch.shrink_to_fit();
        self.hash_weights.shrink_to_fit();
        self.option_hashes.shrink_to_fit();
        self.heads.buckets.shrink_to_fit();
        self.keep.shrink_to_fit();
        self.dominance.shrink_to_fit();
        self.frontier.shrink_to_fit();
        self.incumbent.shrink_to_fit();
        self.residual.shrink_to_fit();
        self.bound_witnesses.shrink_to_fit();
        self.bound_loads.shrink_to_fit();
    }
}

impl WeightedRepairProblem {
    /// Records the plan of a frontier search that `error` stopped, and first frees
    /// what else the search holds when it had no more memory.
    #[cold]
    #[inline(never)]
    fn stop_sparse(
        &self,
        storage: &mut SparseRepairStorage,
        governor: &mut Governor,
        error: SchedulerError,
    ) -> SchedulerError {
        if error.is_for(Resource::WorkspaceBytes) {
            storage.free();
        }
        let finished = storage.plans.finished();
        self.record_stop(governor, error, &storage.incumbent, finished)
    }

    /// [`Self::solve_sparse_with_storage`], noting the number of demands that
    /// the search counted in its answer. The states and the plan to beat outlive
    /// the search in `storage`, so its loops need not carry the count.
    pub(super) fn solve_sparse_counted<const MEASURE_ALLOCATIONS: bool>(
        &self,
        storage: &mut SparseRepairStorage,
        governor: &mut Governor,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let answer = self.solve_sparse_with_storage::<MEASURE_ALLOCATIONS>(storage, governor)?;
        let states = storage.states.iter().map(|state| state.repairs).max();
        let incumbent = self.count_bound.as_ref().map(|_| storage.incumbent_counted);
        governor.counted = states.max(incumbent);
        Ok(answer)
    }

    /// Searches the frontier, pruned by the count bound when there is one, in the
    /// buffers of `storage`. When a limit stops the search, `governor` gets its best
    /// plan. Unlike [`Self::solve_sparse_counted`], it leaves [`Governor::counted`]
    /// alone when the search ends.
    pub(super) fn solve_sparse_with_storage<const MEASURE_ALLOCATIONS: bool>(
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
        .map_err(|error| self.stop_sparse(storage, governor, error))
    }

    /// Places the starting plan in `storage.incumbent` and clears the deletion
    /// records, returning how many the solve may keep. The limit follows from
    /// the input, [`COUNT_BOUND_RECORDS_PER_JOB`] per job, and is no larger
    /// than the work limit `max_work` (each record costs one unit of work) or
    /// [`BOUND_WITNESS_LOAD_CAPACITY`] load entries. When the pool is full, or
    /// cannot be reserved, the search keeps states rather than delete them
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
        storage.incumbent_counted = plan.len() as u32;
        storage.residual.clear();
        storage.residual.resize(width, 0);
        storage.bound_witnesses.clear();
        storage.bound_loads.clear();
        demands
            .saturating_mul(COUNT_BOUND_RECORDS_PER_JOB)
            .min(usize::try_from(max_work).unwrap_or(usize::MAX))
            .min(BOUND_WITNESS_LOAD_CAPACITY / width.max(1))
    }

    /// Reserves a deletion record for each of the `states` states of a layer,
    /// up to `limit` records in the solve, before the layer is scanned.
    /// Returns the limit, or what there is room for when memory is refused.
    fn reserve_bound_records(
        storage: &mut SparseRepairStorage,
        governor: &Governor,
        states: usize,
        width: usize,
        limit: usize,
    ) -> Result<usize, SchedulerError> {
        let records = states.min(limit.saturating_sub(storage.bound_witnesses.len()));
        let room = storage.optional_room(|storage, held| {
            held.grow(&mut storage.bound_witnesses, records, limit)?;
            held.grow(&mut storage.bound_loads, records * width, limit * width)
        });
        if governor.has_room(room)? {
            return Ok(limit);
        }
        let loads = storage.bound_loads.capacity() / width.max(1);
        Ok(limit.min(storage.bound_witnesses.capacity()).min(loads))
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
        storage.budget = Held::new(governor.memory);
        storage.clear_scratch();
        storage.incumbent.clear();
        // A graded search deletes no state.
        let deletes = self.positive_grading.is_none();
        governor.has_room(storage.plans.begin(self.families.len(), deletes))?;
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
            let layers = self.families.len().min(DOMINANCE_WITNESS_CAPACITY);
            storage.dominance.limit(bound, layers);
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
            let plan = governor.largest_plan(prices);
            bound_limit = self.prepare_count_bound(storage, plan, governor.limit);
            incumbent_count = storage.incumbent.len() as u32;
        }

        #[cfg(test)]
        let _allocation_guard =
            MEASURE_ALLOCATIONS.then(ergodis_test_alloc::HotLoopAllocationGuard::enter);

        let mut kept_comparisons = 0_u64;
        // Every buffer gets its room before the loop that fills it, and never in it.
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
            governor.charge_layer::<true>(storage.states.len(), family.option_len)?;
            let demand = u32::try_from(demand).map_err(|_| SchedulerError::TooLarge)?;
            let layer_start = storage.plans.nodes.len();
            storage.updated.clear();
            storage.begin_layer()?;
            for state in &storage.states {
                let mut copied = *state;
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

            // Room is made for a block of states at a time, so that the loops over
            // them grow no buffer.
            let mut next = 0;
            while next < storage.states.len() {
                let left = storage.states.len() - next;
                let options = family.option_len as usize;
                let states = next..next + storage.begin_block(left, options)?;
                transitions_examined += (states.len() * options) as u64;
                next = states.end;
                for state in &storage.states[states] {
                    let used_start = state.load_start as usize;
                    let used_hash =
                        fingerprint_load(&storage.loads, used_start, &storage.hash_weights);
                    let option_end = family.option_start + family.option_len;
                    for option in family.option_start..option_end {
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
                        if incumbent != NONE
                            && storage.updated[incumbent as usize].repairs >= repairs
                        {
                            continue;
                        }
                        let witness = add_node(
                            &mut storage.plans.nodes,
                            PlanNode {
                                parent: state.witness,
                                option,
                            },
                        )?;
                        if incumbent != NONE {
                            let record = &mut storage.updated[incumbent as usize];
                            record.witness = witness;
                            record.repairs = repairs;
                            continue;
                        }
                        let load_start = u32::try_from(storage.loads.len())
                            .map_err(|_| SchedulerError::TooLarge)?;
                        storage.loads.extend_from_slice(&storage.scratch);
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
            }

            // The pruning needs neither the old states nor the directory.
            storage.states.clear();
            storage.heads.begin_epoch();

            if let (true, Some(prices)) = (BOUND, count_bound) {
                let bound = &prices.bound;
                governor.enter(WorkPass::CountBound);
                let checked = storage.updated.len();
                bound_checks += checked as u64;
                governor.charge::<true>(checked as u64)?;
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
                    self.collect_plan(best, &storage.plans.nodes, &mut storage.incumbent);
                    storage.incumbent_counted = best_repairs;
                    incumbent_count = best_repairs;
                }
                let next_demand = position + 1;
                let mut kept = 0;
                let record_limit =
                    Self::reserve_bound_records(storage, governor, checked, width, bound_limit)?;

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
                        if storage.bound_witnesses.len() < record_limit {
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
                kept_comparisons += self.prune_sparse_layer(storage, governor)?;
                storage.dominance.advance_layer(demand as usize, width);
            }

            let dominated = storage.dominance.kept_dominated();
            if dominated {
                storage.room(|storage, held| {
                    held.grow(&mut storage.copies, storage.states.len(), usize::MAX)
                })?;
            }
            let order = dominated.then_some(&mut storage.copies);
            (storage.plans).finish_layer(&mut storage.states, layer_start, order);
            peak_pareto_states = peak_pareto_states
                .max(u32::try_from(storage.states.len()).map_err(|_| SchedulerError::TooLarge)?);
        }

        #[cfg(test)]
        drop(_allocation_guard);

        let (best_witness, _) = select_best_witness(
            storage
                .states
                .iter()
                .map(|state| (state.repairs, state.witness)),
            &storage.plans.nodes,
        );
        let mut chosen = self.plan_of_node(best_witness, &storage.plans.nodes);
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
                + kept_comparisons
                + bound_checks,
            peak_pareto_states,
            dominance: storage.dominance.counters(),
            dominance_layout: storage.dominance.layout().cloned(),
            dominance_witnesses: storage.dominance.witnesses().into(),
            dominance_layer_starts: storage.dominance.layer_starts().into(),
            count_bound: match count_bound {
                Some(count_bound) if BOUND => CountBoundCertificate {
                    multipliers: count_bound.bound.multipliers().into(),
                    denominator: count_bound.bound.denominator(),
                    order: count_bound.order.clone(),
                    witnesses: storage.bound_witnesses.as_slice().into(),
                    loads: storage.bound_loads.as_slice().into(),
                    checks: bound_checks,
                    capacity_exhausted: bound_exhausted,
                    exhausted: 0,
                },
                _ => CountBoundCertificate::default(),
            },
        })
    }

    /// Moves to `storage.states` the states of `storage.updated` that no other
    /// dominates, and their rows of loads to the front, except that the certified
    /// scan keeps a state that it has no room to delete with a record. Returns
    /// the comparisons that the certified scan did not count.
    // Kept out of line, so that it takes no registers from the search's loops.
    #[inline(never)]
    fn prune_sparse_layer(
        &self,
        storage: &mut SparseRepairStorage,
        governor: &mut Governor,
    ) -> Result<u64, SchedulerError> {
        let width = self.capacities.len();
        // Dominance hook: try the certified scan, and fall back to the one that
        // records nothing and can do without memory. Each layer reserves what the
        // certified scan can write, so that it allocates nothing and memory
        // follows the frontier.
        let states = storage.updated.len();
        let fits = states <= storage.dominance.state_limit();
        let mut reserve = |witnesses| {
            let room = storage.optional_room(|storage, held| {
                let most = storage.dominance.state_limit();
                storage.dominance.reserve_layer(held, states)?;
                held.grow(&mut storage.keep, states, most)?;
                held.grow(&mut storage.frontier, states, most)?;
                storage.dominance.reserve_witnesses(held, witnesses)
            });
            governor.has_room(room)
        };
        let certified = if fits && (reserve(states)? || reserve(0)?) {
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
            )?
        } else {
            false
        };
        let comparisons = if certified {
            let mut keep = storage.keep.iter();
            (storage.updated).retain(|_| keep.next().is_some_and(|&keep| keep != 0));
            0
        } else {
            // The rows are in the order of the states: those of the layer before
            // were compacted so, and each new state added its own at the end. The
            // directory gives equal loads one state.
            let held = &mut storage.held();
            keep_undominated_by_load(
                &mut storage.updated,
                &storage.loads,
                width,
                held,
                &mut storage.copies,
                governor,
            )?
        };
        std::mem::swap(&mut storage.states, &mut storage.updated);
        storage.clear_scratch();
        compact_rows(&mut storage.states, &mut storage.loads, width);
        Ok(comparisons)
    }
}

/// [`keep_undominated`] for states whose `aux` is free: orders them by the sum
/// of their loads, or 2^32 - 1 when it is more.
#[inline(never)]
fn keep_undominated_by_load(
    states: &mut Vec<ScheduleState>,
    loads: &[u32],
    width: usize,
    held: &mut Held,
    copies: &mut Vec<u32>,
    governor: &mut Governor,
) -> Result<u64, SchedulerError> {
    for state in states.iter_mut() {
        let row = &loads[state.load_start as usize..][..width];
        let sum: u64 = row.iter().map(|&load| u64::from(load)).sum();
        state.aux = u32::try_from(sum).unwrap_or(u32::MAX);
    }
    keep_undominated(states, loads, width, held, copies, governor)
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

#[cfg(test)]
pub(super) mod tests;
