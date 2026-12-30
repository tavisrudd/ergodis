//! The general dense search, which finds equal loads through a table with a place for
//! every combination of loads within the capacities. Graded loads that fit in one word
//! have a search of their own.

#[cfg(feature = "parallel")]
use rayon::prelude::*;

use super::plan_tree::{add_node, PlanNode, PlanTree};
use super::room::{Buffers, Held};
use super::{
    compact_rows, keep_undominated, select_best_witness, CountBoundCertificate, Governor,
    ScheduleState, SchedulerError, WeightedParallelRepairResult, WeightedRepairChoice,
    WeightedRepairProblem, WorkPass, MAX_DENSE_LATTICE_STATES, NONE,
};
use crate::scheduler_dominance::DominanceCounters;

const DENSE_DOMINANCE_WORK_MARGIN: usize = 4;

#[cfg(feature = "parallel")]
const PARALLEL_PARETO_WORK: usize = 1 << 16;

/// The buffers of [`WeightedRepairProblem::search_dense`].
#[derive(Default)]
struct DenseStorage {
    budget: Held,
    /// Whether the states have packed loads.
    packed: bool,
    /// Loads in the row of a state, or zero when the rows are not kept.
    width: usize,
    /// For each place of the table, its state in the layer, or [`NONE`].
    index: Vec<u32>,
    /// The places that have one.
    touched: Vec<usize>,
    states: Vec<ScheduleState>,
    packed_states: Vec<u128>,
    /// The layer that is made from `states`, which it then changes places with.
    updated: Vec<ScheduleState>,
    updated_packed: Vec<u128>,
    loads: Vec<u32>,
    /// Rows of loads that a scan compares.
    copies: Vec<u32>,
    plans: PlanTree,
}

impl Buffers for DenseStorage {
    fn budget(&mut self) -> &mut Held {
        &mut self.budget
    }

    fn count_in(&mut self, held: Held) -> Held {
        let held = held
            .with(&mut self.index)
            .with(&mut self.touched)
            .with(&mut self.states)
            .with(&mut self.packed_states)
            .with(&mut self.updated)
            .with(&mut self.updated_packed)
            .with(&mut self.loads)
            .with(&mut self.copies);
        self.plans.count_in(held)
    }

    fn grow_layer(&mut self, held: &mut Held, more: usize) -> Result<(), SchedulerError> {
        self.grow_states(held, more)?;
        let loads = more.saturating_mul(self.width);
        held.grow(&mut self.loads, loads, usize::MAX)?;
        self.plans.grow(held, more)
    }
}

impl DenseStorage {
    /// Makes the table of `places` places and the first state, without loads.
    fn begin(&mut self, places: usize) -> Result<(), SchedulerError> {
        self.room(|storage, held| held.grow(&mut storage.index, places, places))?;
        self.index.resize(places, NONE);
        self.loads.resize(self.width, 0);
        self.packed_states.push(0);
        self.states.push(ScheduleState {
            load_start: 0,
            witness: NONE,
            repairs: 0,
            aux: 0,
        });
        Ok(())
    }

    /// Makes room for the copies of the states in the empty next layer, and copies their
    /// packed loads.
    #[inline(never)]
    fn begin_layer(&mut self) -> Result<(), SchedulerError> {
        self.room(|storage, held| storage.grow_states(held, storage.states.len()))?;
        if self.packed {
            self.updated_packed.extend_from_slice(&self.packed_states);
        }
        Ok(())
    }

    /// Makes room for `more` states without their loads.
    fn grow_states(&mut self, held: &mut Held, more: usize) -> Result<(), SchedulerError> {
        held.grow(&mut self.updated, more, usize::MAX)?;
        held.grow(&mut self.touched, more, usize::MAX)?;
        match self.packed {
            true => held.grow(&mut self.updated_packed, more, usize::MAX),
            false => Ok(()),
        }
    }

    /// Empties the layer that `updated` was made from.
    fn end_transitions(&mut self) {
        self.states.clear();
        self.packed_states.clear();
    }

    fn end_layer(&mut self) {
        std::mem::swap(&mut self.states, &mut self.updated);
        std::mem::swap(&mut self.packed_states, &mut self.updated_packed);
    }
}

/// The buffers of a pass over the table of the dense search.
struct TablePass {
    /// For each place, the most repairs of a state there or below, and one more.
    prefix_best: Vec<u32>,
    /// The place of each state.
    keys: Vec<usize>,
    /// Whether each state is kept.
    keep: Vec<bool>,
}

impl TablePass {
    fn new(held: &mut Held, places: usize, states: usize) -> Result<Self, SchedulerError> {
        let mut pass = Self {
            prefix_best: Vec::new(),
            keys: Vec::new(),
            keep: Vec::new(),
        };
        held.grow(&mut pass.keys, states, states)?;
        held.grow(&mut pass.keep, states, states)?;
        held.grow(&mut pass.prefix_best, places, places)?;
        pass.prefix_best.resize(places, 0);
        Ok(pass)
    }
}

impl WeightedRepairProblem {
    /// Solves the problem, with several threads for the passes over a large table when
    /// `parallel` is set. When a limit stops the search, `governor` gets its best plan.
    ///
    /// With `PACKED` the loads of a state are one number, with a guard bit for each
    /// resource, so that one test shows whether an option fits. Loads that need more
    /// than 128 bits are compared one by one, as they are without `PACKED`.
    ///
    /// `WIDE` is for loads that need more than 64 bits. Without it the packed loads
    /// must fit in 64, and the caller has to see to that.
    pub(super) fn solve_dense<const PACKED: bool, const WIDE: bool>(
        &self,
        parallel: bool,
        governor: &mut Governor,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let mut storage = DenseStorage::default();
        self.search_dense::<PACKED, WIDE>(&mut storage, parallel, governor)
            .map_err(|error| {
                // The stop may need the memory of all but the plans.
                let plans = std::mem::take(&mut storage.plans);
                drop(storage);
                self.record_stop(governor, error, &[], plans.finished())
            })
    }

    /// [`Self::solve_dense`] in an empty `storage`, which keeps the plans when a limit
    /// stops the search.
    fn search_dense<const PACKED: bool, const WIDE: bool>(
        &self,
        storage: &mut DenseStorage,
        parallel: bool,
        governor: &mut Governor,
    ) -> Result<WeightedParallelRepairResult, SchedulerError> {
        let width = self.capacities.len();
        let mut dense_strides = Vec::with_capacity(width);
        let mut dense_state_space = 1usize;
        for &capacity in &self.capacities {
            dense_strides.push(dense_state_space);
            let extent = (capacity as usize)
                .checked_add(1)
                .ok_or(SchedulerError::TooLarge)?;
            dense_state_space = dense_state_space
                .checked_mul(extent)
                .ok_or(SchedulerError::TooLarge)?;
            if dense_state_space > MAX_DENSE_LATTICE_STATES {
                return Err(SchedulerError::TooLarge);
            }
        }
        let dense_option_deltas = (0..self.option_count as usize)
            .map(|option| {
                dense_strides
                    .iter()
                    .enumerate()
                    .map(|(coordinate, &stride)| {
                        self.option_load_coordinate(option as u32, coordinate) as usize * stride
                    })
                    .sum()
            })
            .collect::<Vec<usize>>();
        // Without packed loads each option has a zero that nothing reads.
        let (dense_packed, option_packed) =
            match PACKED.then(|| dense_packed_feasibility(self)).flatten() {
                Some((bias, guard, option_packed)) => (Some((bias, guard)), option_packed),
                None => (None, vec![0; self.option_count as usize]),
            };
        let graded_antichain = self.positive_grading.is_some();
        let store_loads = !(dense_packed.is_some() && graded_antichain);
        storage.budget = Held::new(governor.memory);
        storage.packed = dense_packed.is_some();
        storage.width = if store_loads { width } else { 0 };
        storage.begin(dense_state_space)?;
        governor.has_room((storage.plans).begin(self.families.len(), !graded_antichain))?;
        let mut transitions_examined = 0u64;
        let mut peak_pareto_states = 1u32;
        if graded_antichain {
            storage.index[0] = 0;
        }

        let mut pruning_work = 0_u64;
        for family in self.families.iter().copied() {
            governor.enter(WorkPass::Layer);
            governor.charge_layer::<false>(storage.states.len(), family.option_len)?;
            let layer_start = storage.plans.nodes.len();
            if !graded_antichain {
                for key in storage.touched.drain(..) {
                    storage.index[key] = NONE;
                }
            }
            storage.begin_layer()?;
            for state in storage.states.iter() {
                let id =
                    u32::try_from(storage.updated.len()).map_err(|_| SchedulerError::TooLarge)?;
                if !graded_antichain {
                    let key = state.aux as usize;
                    storage.touched.push(key);
                    storage.index[key] = id;
                }
                storage.updated.push(*state);
            }

            // The packed loads and the places of the family's options, as rows, so that
            // the loop checks no table bounds.
            let rows = family.options().start as usize..family.options().end as usize;
            let packed_options = &option_packed[rows.clone()];
            let deltas = &dense_option_deltas[rows];
            // Room is made for a block of states at a time, so that the loops over
            // them grow no buffer.
            let mut next = 0;
            while next < storage.states.len() {
                let first = next;
                let left = storage.states.len() - first;
                next += storage.begin_block(left, family.option_len as usize)?;
                #[cfg(test)]
                let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
                transitions_examined += (next - first) as u64 * u64::from(family.option_len);
                // As locals, so that the loops keep their lengths in registers.
                let mut updated = std::mem::take(&mut storage.updated);
                let mut updated_packed = std::mem::take(&mut storage.updated_packed);
                let mut touched = std::mem::take(&mut storage.touched);
                let mut loads = std::mem::take(&mut storage.loads);
                let mut nodes = std::mem::take(&mut storage.plans.nodes);
                let index = &mut storage.index[..];
                let packed_states = storage.packed_states.get(first..next).unwrap_or_default();
                for (state_index, state) in storage.states[first..next].iter().enumerate() {
                    let used_start = state.load_start as usize;
                    for ((option, &option_packed), &delta) in
                        family.options().zip(packed_options).zip(deltas)
                    {
                        let candidate_packed = dense_packed.map(|(bias, guard)| {
                            let packed = if WIDE {
                                packed_states[state_index] + option_packed
                            } else {
                                u128::from(
                                    (packed_states[state_index] as u64) + (option_packed as u64),
                                )
                            };
                            let feasible = if WIDE {
                                (packed + bias) & guard == 0
                            } else {
                                ((packed as u64) + (bias as u64)) & (guard as u64) == 0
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
                                feasible &= sum <= self.capacities[coordinate];
                            }
                        }
                        if !feasible {
                            continue;
                        }
                        let repairs = state.repairs + 1;
                        let key = state.aux as usize + delta;
                        let incumbent = index[key];
                        if incumbent != NONE && updated[incumbent as usize].repairs >= repairs {
                            continue;
                        }
                        let witness = add_node(
                            &mut nodes,
                            PlanNode {
                                parent: state.witness,
                                option,
                            },
                        )?;
                        if incumbent != NONE {
                            let record = &mut updated[incumbent as usize];
                            record.witness = witness;
                            record.repairs = repairs;
                        } else {
                            let load_start = if store_loads {
                                let start = u32::try_from(loads.len())
                                    .map_err(|_| SchedulerError::TooLarge)?;
                                // The slot is written from the parent's load and
                                // the option's load into capacity reserved for the
                                // block, with no staging copy and no growth.
                                for coordinate in 0..width {
                                    let load = loads[used_start + coordinate]
                                        + self.option_load_coordinate(option, coordinate);
                                    loads.push(load);
                                }
                                start
                            } else {
                                0
                            };
                            let id = u32::try_from(updated.len())
                                .map_err(|_| SchedulerError::TooLarge)?;
                            updated.push(ScheduleState {
                                load_start,
                                witness,
                                repairs,
                                aux: u32::try_from(key).map_err(|_| SchedulerError::TooLarge)?,
                            });
                            if let Some((packed, _)) = candidate_packed {
                                updated_packed.push(packed);
                            }
                            if !graded_antichain {
                                touched.push(key);
                            }
                            index[key] = id;
                        }
                    }
                }
                storage.updated = updated;
                storage.updated_packed = updated_packed;
                storage.touched = touched;
                storage.loads = loads;
                storage.plans.nodes = nodes;
            }

            storage.end_transitions();
            if !graded_antichain {
                pruning_work += self.prune_dense_layer(
                    storage,
                    &dense_strides,
                    dense_state_space,
                    parallel,
                    governor,
                )?;
            }
            storage.end_layer();
            // Every dominated state is deleted here, whatever the memory, so the
            // order of the states is safe.
            storage
                .plans
                .finish_layer(&mut storage.states, layer_start, None);
            peak_pareto_states = peak_pareto_states
                .max(u32::try_from(storage.states.len()).map_err(|_| SchedulerError::TooLarge)?);
        }

        let (best_witness, best_repairs) = select_best_witness(
            storage
                .states
                .iter()
                .map(|state| (state.repairs, state.witness)),
            &storage.plans.nodes,
        );
        governor.counted = Some(best_repairs);
        let chosen = self.plan_of_node(best_witness, &storage.plans.nodes);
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

    /// Leaves in `storage.updated` the states of a layer that no other dominates,
    /// with their packed loads, when there are any, and their rows of loads. Returns
    /// the work done.
    // Kept out of line, so that it takes no registers from the search's loops.
    #[inline(never)]
    fn prune_dense_layer(
        &self,
        storage: &mut DenseStorage,
        strides: &[usize],
        state_space: usize,
        parallel: bool,
        governor: &mut Governor,
    ) -> Result<u64, SchedulerError> {
        let width = self.capacities.len();
        let states = storage.updated.len();
        // Each state has a row of its own, in the order of the states, and a
        // place in the table, which rises with every load.
        debug_assert!((0..)
            .step_by(width.max(1))
            .zip(&storage.updated)
            .all(|(start, state)| state.load_start == start));
        let dense_work = state_space.saturating_mul(width);
        // What comparing all pairs of states would take. The scan makes less than
        // half of those comparisons.
        let all_pairs_work = states.saturating_mul(states).saturating_mul(width);
        let work = if dense_work.saturating_mul(DENSE_DOMINANCE_WORK_MARGIN) <= all_pairs_work {
            let mut pass = storage.room(|_, held| TablePass::new(held, state_space, states))?;
            let work = dense_pareto_keep(
                &storage.updated,
                &storage.loads,
                &self.capacities,
                strides,
                &mut pass,
                parallel,
                governor,
            )?;
            let mut keep = pass.keep.into_iter();
            storage.updated.retain(|_| keep.next() == Some(true));
            work
        } else {
            storage.copies.clear();
            let held = &mut storage.held();
            keep_undominated(
                &mut storage.updated,
                &storage.loads,
                width,
                held,
                &mut storage.copies,
                governor,
            )?
        };
        if storage.packed {
            for (place, state) in storage.updated.iter().enumerate() {
                let old = state.load_start as usize / width.max(1);
                storage.updated_packed[place] = storage.updated_packed[old];
            }
            storage.updated_packed.truncate(storage.updated.len());
        }
        storage.copies.clear();
        compact_rows(&mut storage.updated, &mut storage.loads, width);
        Ok(work)
    }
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

/// Puts each state's Pareto flag into `pass`, from a prefix maximum over the whole
/// lattice, and returns the work: every lattice cell once per coordinate, and every
/// state once.
/// `governor` is charged before each pass.
fn dense_pareto_keep(
    states: &[ScheduleState],
    loads: &[u32],
    capacities: &[u32],
    strides: &[usize],
    pass: &mut TablePass,
    _parallel: bool,
    governor: &mut Governor,
) -> Result<u64, SchedulerError> {
    governor.enter(WorkPass::DenseLattice);
    let TablePass {
        prefix_best,
        keys,
        keep,
    } = pass;
    // The loops below do not see the buffer that can grow.
    let prefix_best = &mut prefix_best[..];
    let width = capacities.len();
    #[cfg(feature = "parallel")]
    let state_space = prefix_best.len();
    let cells = prefix_best.len() as u64;
    let work = cells * width as u64 + states.len() as u64;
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
            let blocks = prefix_best.par_chunks_mut(block);
            blocks.for_each(|values| prefix_maximum(values, stride));
            continue;
        }
        for values in prefix_best.chunks_mut(block) {
            prefix_maximum(values, stride);
        }
    }
    governor.charge::<false>(states.len() as u64)?;
    #[cfg(feature = "parallel")]
    if _parallel && states.len().saturating_mul(width) >= PARALLEL_PARETO_WORK {
        states
            .par_iter()
            .zip(keys.par_iter().copied())
            .map(|(state, key)| dense_state_is_pareto(state, key, loads, strides, prefix_best))
            .collect_into_vec(keep);
        return Ok(work);
    }
    let places = states.iter().zip(keys.iter().copied());
    let pareto =
        places.map(|(state, key)| dense_state_is_pareto(state, key, loads, strides, prefix_best));
    keep.extend(pareto);
    Ok(work)
}

/// Raises each of `values`, places of a table that differ in one coordinate and those
/// before it, to the most of the places with no more of that coordinate and the same
/// others. A step of the coordinate is `stride` places.
fn prefix_maximum(values: &mut [u32], stride: usize) {
    if stride == 1 {
        let mut most = 0;
        for value in values {
            most = most.max(*value);
            *value = most;
        }
        return;
    }
    let mut rows = values.chunks_exact_mut(stride);
    let Some(mut below) = rows.next() else {
        return;
    };
    for row in rows {
        for (value, &below) in row.iter_mut().zip(&*below) {
            *value = (*value).max(below);
        }
        below = row;
    }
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

#[cfg(test)]
mod tests;
