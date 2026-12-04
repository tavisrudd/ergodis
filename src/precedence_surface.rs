//! Shortest unit-slot schedules of a precedence graph for every capacity
//! vector on a grid, prepared by one search.
//!
//! Every task takes one slot and puts a fixed load on each resource
//! dimension. A schedule places each task in a slot after all of its
//! predecessors, and the tasks of one slot must fit the capacity vector. For
//! every capacity vector `c` with `1 <= c[d] <= maxima[d]`, the surface holds
//! the fewest slots that schedule every task, with one schedule attaining it.
//!
//! The search runs over sets of finished tasks. Its exactness rests on
//! exchange arguments over interchangeable tasks, grouped once at
//! preparation. Below, predecessors and successors are transitive.
//!
//! - Strands. A strand is a maximal chain `t1 -> ... -> tL` in which each
//!   task `t(i+1)` has exactly the predecessors of `ti` plus `ti`, and `ti`
//!   exactly the successors of `t(i+1)` plus `t(i+1)`: nothing enters or
//!   leaves the chain in its middle. Strands with the same length, the same
//!   load row at each position, the same predecessors of `t1` and the same
//!   successors of `tL` form a class, ranked by the index of their last
//!   task. Every task outside the chain that is related to a strand is a
//!   predecessor of its first task or a successor of its last, so the
//!   strands of a class are interchangeable.
//! - Groups. The tasks at one position before the last of the strands of a
//!   class form a group, ordered by strand rank. Every other task is grouped
//!   with the tasks of the same load row and the same successors, its twins,
//!   ordered by index. Members of a group have one load row, and the last
//!   tasks of a class's strands fall in one such twin group, in rank order.
//!
//! Some shortest schedule under `c` uses only batches that the search
//! relaxes. Take any shortest schedule and normalize its slots in order,
//! keeping the slots before the current one, with the finished set `D`
//! before it:
//!
//! 1. Maximal batch. While a ready task scheduled later fits beside the slot
//!    under `c`, move it into the slot. Its predecessors are in `D` and its
//!    successors still follow its old slot, and no slot grows longer.
//! 2. Prefix of each group. If the slot holds a ready member of a group but
//!    not an earlier ready member, exchange them. For twins, swap the two
//!    tasks: their common successors follow both slots. For two strands of a
//!    class, both ready at the same position, swap the remaining tails of the
//!    strands slot for slot: positions carry the same loads, the chains keep
//!    their order, and the common successors of the last tasks follow the
//!    same pair of slots. Every slot keeps its load, so the batch stays
//!    maximal.
//!
//! Each exchange in step 2 replaces a batch member by an earlier member of
//! its group, lowering the sum of in-group positions over the slot, and step 1
//! only adds tasks, so normalization ends with every slot a maximal batch
//! that takes a prefix of the ready members of each group: exactly the
//! batches the search relaxes for `c`. Because ready members of a group are
//! taken in group order, the strands of a class advance in rank order, and
//! the finished sets the search reaches hold, per class, only a count of
//! strands at each position: the interchangeable strands are counted, not
//! enumerated.
//!
//! The finished-task sets are visited in order of size, which is a
//! topological order of the search graph, so each set's slot counts are final
//! when it is expanded. The work is exponential in the number of groups that
//! can be ready together; the caller bounds it with a state capacity, which
//! also sizes every pool before the search starts.
//!
//! # Bounds and pruning
//!
//! Preparation gives every cell an incumbent schedule and a lower bound.
//! The incumbent is the shorter of two list schedules: forward, filling each
//! slot with ready tasks in order of longest remaining chain, and backward,
//! the same rule on the reversed graph (longest chain of predecessors first)
//! with its slots then reversed. A cell has no schedule exactly when some
//! task's load exceeds its capacity, or the graph has a cycle.
//! Above the exact-search task limit, an unsettled cell also tries a bounded
//! list priority that feeds resource supply over the next two slots. It uses
//! cumulative supply, including excess work ready after the first slot, and
//! keeps a candidate only when it shortens the replayable witness. From 48
//! through 63 tasks, a fixed-width beam also tries equal-capacity cells whose
//! list witness is one slot above the bound. Only a complete original-task
//! witness changes that incumbent; truncation never proves a lower bound.
//!
//! The lower bound for the tasks `R` left after a finished set holds for
//! any schedule of `R` in `T` slots. A task `t` in `R` has `head(t)` tasks
//! of `R` on a chain before it, so it runs in slot `head(t)` or later
//! (counting from 0), and `tail(t) - 1` tasks on a chain after it, where
//! `tail(t)` counts `t` too, so it runs in slot `T - tail(t)` or earlier.
//! The tasks with `head >= a` and `tail >= b` therefore share the
//! `T - a - b + 1` slots between, so for every dimension `d` with capacity
//! `c[d]` and every such nonempty set with load `L` in `d`,
//! `T >= a + b - 1 + ceil(L / c[d])`, and `T >= a + b`. Successors of a
//! task in `R` are in `R`, so `tail` is fixed at preparation; `head` comes
//! from the levels `H(0) = R`, `H(a + 1)` = the successors of `H(a)`.
//!
//! Pruning. With incumbent length `U` under `c`, the search relaxes a batch
//! from a set reached in `s` slots into a set `D'` under `c` only when
//! `s + 1 + bound(D') < U`; a set none of whose cells passes is never kept,
//! and a cell whose bound before any slot already meets `U` is not searched.
//! Take a schedule of `L < U` slots and normalize it as above; its finished
//! set after slot `i` is reached in at most `i` slots (by induction: the
//! batch of slot `i + 1` is maximal and a prefix of each group, and
//! `i + 1 + bound <= i + 1 + (L - i - 1) < U` because the bound holds for the
//! rest of that schedule). So the search finds every length below the
//! incumbent that some schedule attains, and a cell whose search reaches no
//! complete set has the incumbent as a shortest schedule. Pruning only drops
//! sets from which no schedule strictly shorter than one already in hand
//! exists.
//!
//! When the state capacity stops a search, each cell keeps its incumbent and
//! its lower bound before any slot; the incumbent is shortest exactly when
//! the two agree.

/// Largest task count; finished-task sets are `u64` masks.
pub const MAX_PRECEDENCE_TASKS: usize = 63;
/// Largest number of resource dimensions.
pub const MAX_PRECEDENCE_DIMENSIONS: usize = 4;
/// Largest number of capacity vectors on the grid.
pub const MAX_PRECEDENCE_CELLS: usize = 1024;

const NONE: u32 = u32::MAX;
const UNREACHED: u16 = u16::MAX;
const LANES: usize = MAX_PRECEDENCE_DIMENSIONS;
/// Bit planes of a `u16` load.
const LOAD_BITS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrecedenceSurfaceError {
    /// The tasks, loads, maxima or state capacity are malformed or too large.
    Shape,
    /// The search reached more finished-task sets than the state capacity.
    WorkspaceLimit,
    /// The surface is queried before the search finished.
    NotBuilt,
    /// The capacity vector lies outside the grid.
    Capacity,
}

/// Search counters for one build.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PrecedenceSurfaceCounters {
    /// Finished-task sets reached.
    pub states: u64,
    /// Finished-task sets expanded.
    pub expanded: u64,
    /// Ready batches that fit the maxima, enumerated once each.
    pub batches: u64,
    /// Cell relaxations of maximal batches.
    pub relaxations: u64,
    /// Cell relaxations of maximal batches that the bound rejected.
    pub pruned: u64,
    /// Cells left open by the bounds before any slot, so searched.
    pub open_cells: u64,
}

/// One cell's schedule: its length and a proved lower bound on the shortest.
/// The schedule is shortest exactly when the two agree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrecedencePlan {
    pub slots: u16,
    pub lower: u16,
}

/// One task in group order: its predecessor mask, its index and its group.
#[repr(C, align(16))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TaskRecord {
    predecessors: u64,
    task: u8,
    group: u8,
    _pad: [u8; 6],
}

const _: () =
    assert!(std::mem::size_of::<TaskRecord>() == 16 && std::mem::align_of::<TaskRecord>() == 16);

/// The tables of the lower bound, fixed at preparation.
struct BoundTables {
    /// Transitive successors of each task.
    successors: [u64; MAX_PRECEDENCE_TASKS],
    /// Tasks whose remaining chain, the task included, is at least
    /// `tail_values[j]`; values ascend.
    tail_masks: [u64; MAX_PRECEDENCE_TASKS],
    tail_values: [u32; MAX_PRECEDENCE_TASKS],
    tail_levels: usize,
    /// Tasks whose load in a dimension has a given bit set.
    planes: [[u64; LOAD_BITS]; LANES],
    plane_count: [usize; LANES],
    dimensions: usize,
    maxima: [u32; LANES],
    /// Start of each dimension's row in the per-capacity scratch.
    offset: [usize; LANES],
    /// `ceil(2^32 / c)` for each capacity `c`, so that `ceil(x / c)` is a
    /// multiply and a shift while `x * c < 2^32`.
    reciprocal: Box<[u64]>,
}

/// A prepared surface: task records, the capacity grid, and pools presized
/// for `state_capacity` finished-task sets.
pub struct PrecedenceSurface {
    tasks: usize,
    all: u64,
    /// Every task, the members of each group together and in group order.
    order: Box<[TaskRecord]>,
    /// The load row shared by the members of each group.
    group_loads: Box<[[u32; LANES]]>,
    /// Capacity vector of each cell; unused dimensions hold `u32::MAX`.
    cells: Box<[[u32; LANES]]>,
    /// Maxima; unused dimensions hold `u32::MAX`.
    maxima: [u32; LANES],
    radix: [u32; LANES],
    dimensions: usize,
    masks: Box<[u64]>,
    next_in_layer: Box<[u32]>,
    layer_head: [u32; MAX_PRECEDENCE_TASKS + 1],
    layer_tail: [u32; MAX_PRECEDENCE_TASKS + 1],
    table: Box<[u32]>,
    table_shift: u32,
    distance: Box<[u16]>,
    previous: Box<[u32]>,
    /// Lower bound of each kept set under each cell, saturated at `u8::MAX`,
    /// with one spare row where the bound of a candidate set is computed.
    bound: Box<[u8]>,
    /// Per-capacity bound of each dimension for the set being bounded.
    per_capacity: Box<[u32]>,
    /// Cells whose bounds before any slot leave a gap, so searched, in
    /// `open[..open_count]`.
    open: Box<[u16]>,
    open_count: usize,
    columns: Columns,
    bounds: BoundTables,
    /// Incumbent length of each cell, `UNREACHED` when no schedule exists.
    upper: Box<[u16]>,
    /// Lower bound of each cell before any slot.
    lower: Box<[u16]>,
    /// Incumbent schedule of each cell, `tasks` batches per cell.
    upper_batches: Box<[u64]>,
    states: u32,
    layer: usize,
    cursor: u32,
    built: bool,
    exhausted: bool,
    counters: PrecedenceSurfaceCounters,
    beam_attempts: u64,
}

fn state_table_size(states: usize) -> Result<usize, PrecedenceSurfaceError> {
    states
        .checked_mul(2)
        .and_then(usize::checked_next_power_of_two)
        .map(|size| size.max(2))
        .ok_or(PrecedenceSurfaceError::Shape)
}

impl PrecedenceSurface {
    /// Validate the source and presize every pool. `predecessors[i]` is the
    /// mask of tasks that must finish before task `i`; `loads` is row-major,
    /// `dimensions` entries per task. The search itself has not run.
    pub fn new(
        predecessors: &[u64],
        loads: &[u16],
        maxima: &[u16],
        state_capacity: u32,
    ) -> Result<Self, PrecedenceSurfaceError> {
        let tasks = predecessors.len();
        let dimensions = maxima.len();
        if tasks > MAX_PRECEDENCE_TASKS
            || !(1..=LANES).contains(&dimensions)
            || loads.len() != tasks * dimensions
            || maxima.contains(&0)
            || state_capacity == 0
            || state_capacity == NONE
        {
            return Err(PrecedenceSurfaceError::Shape);
        }
        let all = (1u64 << tasks) - 1;
        if predecessors
            .iter()
            .enumerate()
            .any(|(task, &mask)| mask & !all != 0 || mask & (1u64 << task) != 0)
        {
            return Err(PrecedenceSurfaceError::Shape);
        }
        let lists: Vec<Vec<u32>> = predecessors
            .iter()
            .map(|&mask| ones(mask).map(|task| task as u32).collect())
            .collect();
        let incumbents = PrecedenceBounds::new(&lists, loads, maxima)?;
        let cell_count = incumbents.cells();
        let task_loads: Box<[[u32; LANES]]> = loads
            .chunks_exact(dimensions)
            .map(|row| {
                let mut lanes = [0u32; LANES];
                for (lane, &load) in lanes.iter_mut().zip(row) {
                    *lane = u32::from(load);
                }
                lanes
            })
            .collect();
        let (before, after) = closure(predecessors);
        let (order, group_loads) = group_tasks(predecessors, &task_loads, &before, &after);
        let cells = incumbents.grid.clone();
        // Once every feasible budget has a matching lower bound and witness,
        // no successor can improve an answer. Retain just the empty-set root.
        // Otherwise, every key is a finished-task mask, so the finite mask
        // universe also bounds the number of distinct states.
        let settled = incumbents
            .upper
            .iter()
            .zip(&incumbents.lower)
            .all(|(upper, lower)| upper == lower);
        let states = if settled {
            1
        } else {
            u64::from(state_capacity).min(1u64 << tasks) as usize
        };
        let table_size = state_table_size(states)?;
        let entries = states
            .checked_mul(cell_count)
            .ok_or(PrecedenceSurfaceError::Shape)?;
        let bounds = BoundTables::new(&before, &after, &task_loads, maxima);
        let mut upper_batches = vec![0u64; cell_count * tasks].into_boxed_slice();
        for cell in 0..cell_count {
            for (task, &slot) in incumbents.slots[cell * tasks..(cell + 1) * tasks]
                .iter()
                .enumerate()
            {
                if incumbents.upper[cell] != UNREACHED {
                    upper_batches[cell * tasks + usize::from(slot)] |= 1u64 << task;
                }
            }
        }
        let per_capacity =
            vec![0u32; maxima.iter().map(|&m| usize::from(m)).sum()].into_boxed_slice();
        let mut surface = Self {
            tasks,
            all,
            order,
            group_loads,
            cells,
            maxima: incumbents.maxima,
            radix: incumbents.radix,
            dimensions,
            masks: vec![0; states].into_boxed_slice(),
            next_in_layer: vec![NONE; states].into_boxed_slice(),
            layer_head: [NONE; MAX_PRECEDENCE_TASKS + 1],
            layer_tail: [NONE; MAX_PRECEDENCE_TASKS + 1],
            table: vec![NONE; table_size].into_boxed_slice(),
            table_shift: 64 - table_size.trailing_zeros(),
            // Every entry starts unreached; a reset refills only the rows a
            // build used, so the search never initializes memory.
            distance: vec![UNREACHED; entries].into_boxed_slice(),
            previous: vec![0; entries].into_boxed_slice(),
            bound: vec![0; entries + cell_count].into_boxed_slice(),
            per_capacity,
            open: vec![0; cell_count].into_boxed_slice(),
            open_count: 0,
            columns: Columns::new(&bounds),
            bounds,
            upper: incumbents.upper,
            lower: incumbents.lower,
            upper_batches,
            states: 0,
            layer: 0,
            cursor: NONE,
            built: false,
            exhausted: false,
            counters: PrecedenceSurfaceCounters::default(),
            beam_attempts: incumbents.beam_attempts,
        };
        surface.reset_build();
        Ok(surface)
    }

    pub fn tasks(&self) -> usize {
        self.tasks
    }

    pub fn cells(&self) -> usize {
        self.cells.len()
    }

    pub fn counters(&self) -> PrecedenceSurfaceCounters {
        self.counters
    }

    pub fn is_built(&self) -> bool {
        self.built
    }

    /// Bounded subset attempts used to prepare incumbent witnesses.
    pub fn beam_attempts(&self) -> u64 {
        self.beam_attempts
    }

    /// Bytes held by the presized pools.
    pub fn workspace_bytes(&self) -> usize {
        self.masks.len() * 8
            + self.next_in_layer.len() * 4
            + self.table.len() * 4
            + self.distance.len() * 2
            + self.previous.len() * 4
            + self.bound.len()
    }

    /// True once a build stopped at the state capacity; `plan` then answers
    /// each cell with its incumbent and its lower bound.
    pub fn is_exhausted(&self) -> bool {
        self.exhausted
    }

    /// Forget any search progress; the next build starts from no task finished.
    pub fn reset_build(&mut self) {
        let cells = self.cells.len();
        self.distance[..self.states as usize * cells].fill(UNREACHED);
        // Clearing the sets in reverse order of insertion keeps every probe
        // sequence of the sets still present intact, so a small build clears
        // only its own slots instead of the whole table.
        if (self.states as usize) * 8 < self.table.len() {
            for state in (0..self.states).rev() {
                clear(&mut self.table, self.table_shift, &self.masks, state);
            }
        } else {
            self.table.fill(NONE);
        }
        self.layer_head = [NONE; MAX_PRECEDENCE_TASKS + 1];
        self.layer_tail = [NONE; MAX_PRECEDENCE_TASKS + 1];
        self.states = 0;
        self.counters = PrecedenceSurfaceCounters::default();
        self.built = false;
        self.exhausted = false;
        let slot =
            find(&self.table, self.table_shift, &self.masks, 0).expect_err("the table is empty");
        let start = insert(
            &mut self.table,
            &mut self.masks,
            &mut self.next_in_layer,
            &mut self.layer_head,
            &mut self.layer_tail,
            &mut self.states,
            slot,
            0,
        )
        .expect("the state capacity admits the start set");
        debug_assert_eq!(start, 0);
        let mut open = 0;
        for cell in 0..cells {
            if self.lower[cell] < self.upper[cell] {
                self.distance[cell] = 0;
                self.bound[cell] = self.lower[cell].min(u16::from(u8::MAX)) as u8;
                self.open[open] = cell as u16;
                open += 1;
            }
        }
        self.open_count = open;
        self.columns
            .fill(&self.bounds, &self.cells, &self.open[..open]);
        self.counters.states = 1;
        self.counters.open_cells = open as u64;
        self.layer = 0;
        self.cursor = self.layer_head[0];
    }

    /// Run the whole search.
    pub fn build(&mut self) -> Result<(), PrecedenceSurfaceError> {
        while !self.advance_build(u32::MAX)? {}
        Ok(())
    }

    /// Expand at most `max_states` finished-task sets; true once the search
    /// has finished. A workspace-limit error leaves the surface unbuilt and
    /// exhausted, and every later step returns it again until a reset.
    pub fn advance_build(&mut self, max_states: u32) -> Result<bool, PrecedenceSurfaceError> {
        if self.exhausted {
            return Err(PrecedenceSurfaceError::WorkspaceLimit);
        }
        let result = self.advance(max_states);
        self.exhausted = result.is_err();
        result
    }

    fn advance(&mut self, max_states: u32) -> Result<bool, PrecedenceSurfaceError> {
        let tasks = self.tasks;
        let cells = self.cells.len();
        let mut budget = max_states;
        #[cfg(test)]
        let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        while !self.built && budget != 0 {
            if self.cursor == NONE {
                if self.layer == tasks {
                    self.built = true;
                    break;
                }
                self.layer += 1;
                self.cursor = self.layer_head[self.layer];
                continue;
            }
            let state = self.cursor;
            self.cursor = self.next_in_layer[state as usize];
            budget -= 1;
            self.counters.expanded += 1;
            self.expand(state, cells)?;
        }
        Ok(self.built)
    }

    /// Enumerate every ready batch that fits the maxima and takes a prefix of
    /// the ready members of each group, once each, and relax the cells under
    /// which it is maximal.
    #[inline]
    fn expand(&mut self, state: u32, cells: usize) -> Result<(), PrecedenceSurfaceError> {
        let done = self.masks[state as usize];
        let mut ready = Ready {
            task: [0; MAX_PRECEDENCE_TASKS],
            group: [0; MAX_PRECEDENCE_TASKS],
            end: [0; MAX_PRECEDENCE_TASKS],
            width: 0,
        };
        for record in self.order.iter() {
            if done & (1u64 << record.task) == 0 && record.predecessors & !done == 0 {
                ready.task[ready.width] = record.task;
                ready.group[ready.width] = record.group;
                ready.width += 1;
            }
        }
        let width = ready.width;
        let mut end = width;
        for position in (0..width).rev() {
            ready.end[position] = end as u8;
            if position == 0 || ready.group[position - 1] != ready.group[position] {
                end = position;
            }
        }
        // A batch relaxes only cells that this set reached, so the largest
        // of their capacities bounds the enumeration.
        let base = state as usize * cells;
        let mut limit = [0u32; LANES];
        for &cell in &self.open[..self.open_count] {
            let cell = usize::from(cell);
            if self.distance[base + cell] != UNREACHED {
                let capacity = &self.cells[cell];
                for d in 0..LANES {
                    limit[d] = limit[d].max(capacity[d]);
                }
            }
        }
        let mut stack = [0u8; MAX_PRECEDENCE_TASKS];
        let mut depth = 0usize;
        let mut start = 0usize;
        let mut load = [0u32; LANES];
        let mut batch = 0u64;
        // The first position from `start` that fits, when already scanned.
        let mut ahead = usize::MAX;
        loop {
            let position = if ahead == usize::MAX {
                self.first_fit(&ready, start, &load, &limit)
            } else {
                ahead
            };
            ahead = usize::MAX;
            if position < width {
                let group = usize::from(ready.group[position]);
                stack[depth] = position as u8;
                depth += 1;
                add(&mut load, &self.group_loads[group]);
                batch |= 1u64 << ready.task[position];
                self.counters.batches += 1;
                // A batch that a later member still fits beside under the
                // limit is not maximal under a cell of that capacity.
                ahead = self.first_fit(&ready, position + 1, &load, &limit);
                self.relax(
                    state,
                    done,
                    batch,
                    &load,
                    &ready,
                    cells,
                    &limit,
                    ahead < width,
                )?;
                start = position + 1;
                continue;
            }
            if depth == 0 {
                return Ok(());
            }
            // Leaving a member out leaves out the later members of its group.
            depth -= 1;
            let position = usize::from(stack[depth]);
            subtract(
                &mut load,
                &self.group_loads[usize::from(ready.group[position])],
            );
            batch ^= 1u64 << ready.task[position];
            start = usize::from(ready.end[position]);
        }
    }

    /// The first ready position from `start` whose group still fits beside
    /// `load` under `limit`, or the ready width. Members of a group share a
    /// load row, so when one does not fit the rest of its group is skipped.
    #[inline(always)]
    fn first_fit(
        &self,
        ready: &Ready,
        start: usize,
        load: &[u32; LANES],
        limit: &[u32; LANES],
    ) -> usize {
        let mut position = start;
        while position < ready.width {
            let group = usize::from(ready.group[position]);
            if fits_sum(load, &self.group_loads[group], limit) {
                break;
            }
            position = usize::from(ready.end[position]);
        }
        position
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn relax(
        &mut self,
        state: u32,
        done: u64,
        batch: u64,
        load: &[u32; LANES],
        ready: &Ready,
        cells: usize,
        limit: &[u32; LANES],
        extendable: bool,
    ) -> Result<(), PrecedenceSurfaceError> {
        let base = state as usize * cells;
        let next = done | batch;
        // The kept set reached by the batch, or the table slot where it would
        // go once some cell passes the bound, computed in the spare row.
        let mut target = NONE;
        let mut vacant = usize::MAX;
        let mut row = 0usize;
        for index in 0..self.open_count {
            let cell = usize::from(self.open[index]);
            let slots = self.distance[base + cell];
            if slots == UNREACHED {
                continue;
            }
            let capacity = &self.cells[cell];
            if !fits(load, capacity) || (extendable && capacity == limit) {
                continue;
            }
            // The batch takes a prefix of each group's ready members, so a
            // group has a member left out exactly when its last is.
            let mut maximal = true;
            let mut position = 0usize;
            while position < ready.width {
                let end = usize::from(ready.end[position]);
                if batch & (1u64 << ready.task[end - 1]) == 0
                    && fits_sum(
                        load,
                        &self.group_loads[usize::from(ready.group[position])],
                        capacity,
                    )
                {
                    maximal = false;
                    break;
                }
                position = end;
            }
            if !maximal {
                continue;
            }
            if target == NONE && vacant == usize::MAX {
                match find(&self.table, self.table_shift, &self.masks, next) {
                    Ok(found) => {
                        target = found;
                        row = found as usize * cells;
                    }
                    Err(slot) => {
                        vacant = slot;
                        row = self.states as usize * cells;
                        self.bounds.bound(
                            self.all & !next,
                            &self.cells,
                            &self.open[..self.open_count],
                            &self.columns,
                            &mut self.per_capacity,
                            &mut self.bound[row..row + cells],
                        );
                    }
                }
            }
            if u32::from(slots) + 1 + u32::from(self.bound[row + cell])
                >= u32::from(self.upper[cell])
            {
                self.counters.pruned += 1;
                continue;
            }
            if target == NONE {
                target = insert(
                    &mut self.table,
                    &mut self.masks,
                    &mut self.next_in_layer,
                    &mut self.layer_head,
                    &mut self.layer_tail,
                    &mut self.states,
                    vacant,
                    next,
                )?;
                self.counters.states += 1;
            }
            self.counters.relaxations += 1;
            let entry = target as usize * cells + cell;
            if slots + 1 < self.distance[entry] {
                self.distance[entry] = slots + 1;
                self.previous[entry] = state;
            }
        }
        Ok(())
    }

    /// The fewest slots under `capacity`, or `None` when no schedule exists,
    /// with the batch of each slot written to `batches[..slots]` as a task
    /// mask. `batches` must hold at least as many entries as there are tasks.
    pub fn query(
        &self,
        capacity: &[u16],
        batches: &mut [u64],
    ) -> Result<Option<u16>, PrecedenceSurfaceError> {
        if !self.built {
            return Err(PrecedenceSurfaceError::NotBuilt);
        }
        Ok(self.plan(capacity, batches)?.map(|plan| plan.slots))
    }

    /// One schedule under `capacity` with a lower bound on the shortest, or
    /// `None` when no schedule exists; the batches are written as by
    /// `query`. After a finished build the schedule is shortest and the
    /// bound equals its length. After a build stopped at the state capacity,
    /// it is the cell's incumbent with the bound before any slot.
    pub fn plan(
        &self,
        capacity: &[u16],
        batches: &mut [u64],
    ) -> Result<Option<PrecedencePlan>, PrecedenceSurfaceError> {
        if !self.built && !self.exhausted {
            return Err(PrecedenceSurfaceError::NotBuilt);
        }
        if capacity.len() != self.dimensions || batches.len() < self.tasks {
            return Err(PrecedenceSurfaceError::Shape);
        }
        let mut cell = 0usize;
        for d in (0..self.dimensions).rev() {
            let value = u32::from(capacity[d]);
            if value == 0 || value > self.maxima[d] {
                return Err(PrecedenceSurfaceError::Capacity);
            }
            cell = cell * self.radix[d] as usize + (value - 1) as usize;
        }
        let upper = self.upper[cell];
        if upper == UNREACHED {
            return Ok(None);
        }
        let cells = self.cells.len();
        let tasks = self.tasks;
        if self.built {
            if let Ok(goal) = find(&self.table, self.table_shift, &self.masks, self.all) {
                let slots = self.distance[goal as usize * cells + cell];
                if slots != UNREACHED {
                    let mut cursor = goal;
                    for slot in (0..usize::from(slots)).rev() {
                        let previous = self.previous[cursor as usize * cells + cell];
                        batches[slot] = self.masks[cursor as usize] ^ self.masks[previous as usize];
                        cursor = previous;
                    }
                    debug_assert_eq!(cursor, 0);
                    return Ok(Some(PrecedencePlan {
                        slots,
                        lower: slots,
                    }));
                }
            }
        }
        let slots = usize::from(upper);
        batches[..slots].copy_from_slice(&self.upper_batches[cell * tasks..cell * tasks + slots]);
        let lower = if self.built { upper } else { self.lower[cell] };
        Ok(Some(PrecedencePlan {
            slots: upper,
            lower,
        }))
    }
}

impl BoundTables {
    fn new(before: &[u64], after: &[u64], loads: &[[u32; LANES]], maxima: &[u16]) -> Self {
        let tasks = before.len();
        let dimensions = maxima.len();
        let mut successors = [0u64; MAX_PRECEDENCE_TASKS];
        successors[..tasks].copy_from_slice(after);
        // Remaining chain from each task, the task included; a successor has
        // fewer successors, so ascending successor count is a valid order.
        // Tasks on a cycle are never ready and get no chain.
        let mut tail = [0u32; MAX_PRECEDENCE_TASKS];
        let mut order: Vec<usize> = (0..tasks)
            .filter(|&task| before[task] & (1u64 << task) == 0)
            .collect();
        order.sort_by_key(|&task| after[task].count_ones());
        for &task in &order {
            tail[task] = 1 + ones(after[task])
                .map(|successor| tail[successor])
                .max()
                .unwrap_or(0);
        }
        let mut values: Vec<u32> = order.iter().map(|&task| tail[task]).collect();
        values.sort_unstable();
        values.dedup();
        let mut tail_masks = [0u64; MAX_PRECEDENCE_TASKS];
        let mut tail_values = [0u32; MAX_PRECEDENCE_TASKS];
        for (j, &value) in values.iter().enumerate() {
            tail_values[j] = value;
            tail_masks[j] = order
                .iter()
                .filter(|&&task| tail[task] >= value)
                .fold(0u64, |mask, &task| mask | 1u64 << task);
        }
        let mut planes = [[0u64; LOAD_BITS]; LANES];
        let mut plane_count = [0usize; LANES];
        for (task, row) in loads.iter().enumerate() {
            for d in 0..dimensions {
                for (bit, plane) in planes[d].iter_mut().enumerate() {
                    if row[d] >> bit & 1 == 1 {
                        *plane |= 1u64 << task;
                        plane_count[d] = plane_count[d].max(bit + 1);
                    }
                }
            }
        }
        let mut padded = [0u32; LANES];
        let mut offset = [0usize; LANES];
        let mut next = 0usize;
        for (d, &maximum) in maxima.iter().enumerate() {
            padded[d] = u32::from(maximum);
            offset[d] = next;
            next += usize::from(maximum);
        }
        let largest = maxima.iter().copied().max().unwrap_or(0);
        let reciprocal = (0..=u64::from(largest))
            .map(|c| if c == 0 { 0 } else { (1u64 << 32).div_ceil(c) })
            .collect();
        Self {
            successors,
            tail_masks,
            tail_values,
            tail_levels: values.len(),
            planes,
            plane_count,
            dimensions,
            maxima: padded,
            offset,
            reciprocal,
        }
    }

    /// The lower bound of the module documentation on the slots that
    /// schedule the tasks in `remaining`, a set closed under successors,
    /// written to `out` for each cell in `open`, saturated at `u8::MAX`.
    /// `per_capacity` holds one entry per capacity value of each dimension;
    /// only the capacities that `columns` listed for the open cells are
    /// computed.
    #[allow(clippy::needless_range_loop)]
    #[inline]
    fn bound(
        &self,
        remaining: u64,
        cells: &[[u32; LANES]],
        open: &[u16],
        columns: &Columns,
        per_capacity: &mut [u32],
        out: &mut [u8],
    ) {
        let mut chain = 0u32;
        let mut written = [false; LANES];
        let mut level = remaining;
        let mut head = 0u32;
        while level != 0 {
            for j in 0..self.tail_levels {
                let members = level & self.tail_masks[j];
                if members == 0 {
                    break;
                }
                let before = head + self.tail_values[j] - 1;
                chain = chain.max(before + 1);
                for d in 0..self.dimensions {
                    let mut load = 0u32;
                    for bit in 0..self.plane_count[d] {
                        load += (members & self.planes[d][bit]).count_ones() << bit;
                    }
                    if load == 0 {
                        continue;
                    }
                    let offset = self.offset[d];
                    for &c in &columns.values[offset..offset + columns.count[d]] {
                        let slots =
                            ((u64::from(load + c - 1) * self.reciprocal[c as usize]) >> 32) as u32;
                        let value = before + slots;
                        let entry = &mut per_capacity[offset + c as usize - 1];
                        *entry = if written[d] {
                            (*entry).max(value)
                        } else {
                            value
                        };
                    }
                    written[d] = true;
                }
            }
            // Successors are transitive, so a member already among the
            // successors adds none.
            let mut next = 0u64;
            let mut rest = level;
            while rest != 0 {
                next |= self.successors[rest.trailing_zeros() as usize];
                rest &= (rest - 1) & !next;
            }
            level = next;
            head += 1;
        }
        for &cell in open {
            let cell = usize::from(cell);
            let capacity = &cells[cell];
            let mut value = chain;
            for d in 0..self.dimensions {
                if written[d] {
                    value = value.max(per_capacity[self.offset[d] + capacity[d] as usize - 1]);
                }
            }
            out[cell] = value.min(u32::from(u8::MAX)) as u8;
        }
    }
}

/// The capacities of the cells being bounded in each dimension, at that
/// dimension's offset in `values`, and their count.
struct Columns {
    values: Box<[u32]>,
    count: [usize; LANES],
}

impl Columns {
    fn new(bounds: &BoundTables) -> Self {
        let total = (0..bounds.dimensions)
            .map(|d| bounds.maxima[d] as usize)
            .sum();
        Self {
            values: vec![0; total].into_boxed_slice(),
            count: [0; LANES],
        }
    }

    /// List the distinct capacities of `open` in each dimension.
    #[allow(clippy::needless_range_loop)]
    fn fill(&mut self, bounds: &BoundTables, cells: &[[u32; LANES]], open: &[u16]) {
        for d in 0..bounds.dimensions {
            let offset = bounds.offset[d];
            let mut count = 0;
            for c in 1..=bounds.maxima[d] {
                if open.iter().any(|&cell| cells[usize::from(cell)][d] == c) {
                    self.values[offset + count] = c;
                    count += 1;
                }
            }
            self.count[d] = count;
        }
    }
}

/// The set bits of `mask`, lowest first.
fn ones(mask: u64) -> impl Iterator<Item = usize> {
    (0..64).filter(move |&bit| mask >> bit & 1 == 1)
}

/// Transitive predecessors and successors of each task; a task on a cycle
/// reaches itself.
fn closure(predecessors: &[u64]) -> (Vec<u64>, Vec<u64>) {
    let tasks = predecessors.len();
    let bit = |task: usize| 1u64 << task;
    let mut before = predecessors.to_vec();
    loop {
        let mut changed = false;
        for task in 0..tasks {
            let closure = (0..tasks)
                .filter(|&earlier| before[task] & bit(earlier) != 0)
                .fold(before[task], |closure, earlier| closure | before[earlier]);
            changed |= closure != before[task];
            before[task] = closure;
        }
        if !changed {
            break;
        }
    }
    let mut after = vec![0u64; tasks];
    for (task, &mask) in before.iter().enumerate() {
        for (earlier, successors) in after.iter_mut().enumerate() {
            if mask & bit(earlier) != 0 {
                *successors |= bit(task);
            }
        }
    }
    (before, after)
}

/// Largest task count of `PrecedenceBounds`.
pub const MAX_BOUNDED_TASKS: usize = 512;
/// Head and tail values in the lower bound of `PrecedenceBounds` are clamped
/// below this; a smaller value only weakens the claim, so the bound stays
/// valid, and with at most 63 tasks nothing is clamped.
const BOUND_LEVELS: usize = 64;

#[inline]
fn accumulate_bound_sums<const FULL: bool>(
    sums: &mut [u64],
    heads: usize,
    tails: usize,
    dimensions: usize,
) {
    let heads = if FULL { BOUND_LEVELS } else { heads };
    let tails = if FULL { BOUND_LEVELS } else { tails };
    let at = |a: usize, b: usize, d: usize| (a * tails + b) * LANES + d;
    for a in (0..heads).rev() {
        for b in (0..tails).rev() {
            for d in 0..dimensions {
                let mut sum = sums[at(a, b, d)];
                if a + 1 < heads {
                    sum += sums[at(a + 1, b, d)];
                }
                if b + 1 < tails {
                    sum += sums[at(a, b + 1, d)];
                }
                if a + 1 < heads && b + 1 < tails {
                    sum -= sums[at(a + 1, b + 1, d)];
                }
                sums[at(a, b, d)] = sum;
            }
        }
    }
}

#[inline]
fn bound_from_sums(
    sums: &[u64],
    heads: usize,
    tails: usize,
    dimensions: usize,
    capacity: &[u32; LANES],
    chain: u32,
) -> u64 {
    let at = |a: usize, b: usize, d: usize| (a * tails + b) * LANES + d;
    let mut lower = u64::from(chain);
    for a in 0..heads {
        for b in 0..tails {
            for (d, &capacity) in capacity.iter().enumerate().take(dimensions) {
                let load = sums[at(a, b, d)];
                if load > 0 {
                    lower = lower.max((a + b) as u64 + load.div_ceil(u64::from(capacity)));
                }
            }
        }
    }
    lower
}

/// Incumbent schedules and lower bounds before any slot for every cell of
/// the capacity grid, with bounded witness improvements and without the
/// surface’s exhaustive finished-mask search or its 63-task limit.
pub struct PrecedenceBounds {
    tasks: usize,
    dimensions: usize,
    /// Capacity vector of each cell; unused dimensions hold `u32::MAX`.
    grid: Box<[[u32; LANES]]>,
    maxima: [u32; LANES],
    radix: [u32; LANES],
    /// Lower bound and incumbent length of each cell, `UNREACHED` when no
    /// schedule exists.
    lower: Box<[u16]>,
    upper: Box<[u16]>,
    /// Slot of each task in each cell's incumbent, `tasks` entries per cell.
    slots: Box<[u16]>,
    priority_evaluations: u32,
    beam_attempts: u64,
}

impl PrecedenceBounds {
    /// `predecessors[i]` lists the tasks that must finish before task `i`;
    /// `loads` is row-major, `maxima.len()` entries per task.
    pub fn new<P: AsRef<[u32]>>(
        predecessors: &[P],
        loads: &[u16],
        maxima: &[u16],
    ) -> Result<Self, PrecedenceSurfaceError> {
        let tasks = predecessors.len();
        let dimensions = maxima.len();
        if tasks > MAX_BOUNDED_TASKS
            || !(1..=LANES).contains(&dimensions)
            || loads.len() != tasks * dimensions
            || maxima.contains(&0)
        {
            return Err(PrecedenceSurfaceError::Shape);
        }
        let required: Vec<&[u32]> = predecessors.iter().map(AsRef::as_ref).collect();
        if required.iter().enumerate().any(|(task, list)| {
            list.iter()
                .any(|&p| p as usize >= tasks || p as usize == task)
        }) {
            return Err(PrecedenceSurfaceError::Shape);
        }
        let mut cell_count = 1usize;
        let mut padded = [u32::MAX; LANES];
        let mut radix = [1u32; LANES];
        for (d, &maximum) in maxima.iter().enumerate() {
            cell_count = cell_count
                .checked_mul(usize::from(maximum))
                .filter(|&count| count <= MAX_PRECEDENCE_CELLS)
                .ok_or(PrecedenceSurfaceError::Shape)?;
            padded[d] = u32::from(maximum);
            radix[d] = u32::from(maximum);
        }
        // Cells in mixed radix, the first dimension fastest.
        let grid: Box<[[u32; LANES]]> = (0..cell_count)
            .map(|mut index| {
                let mut capacity = [u32::MAX; LANES];
                for (d, &maximum) in maxima.iter().enumerate() {
                    let maximum = usize::from(maximum);
                    capacity[d] = (index % maximum + 1) as u32;
                    index /= maximum;
                }
                capacity
            })
            .collect();
        let rows: Vec<[u32; LANES]> = loads
            .chunks_exact(dimensions.max(1))
            .map(|row| {
                let mut lanes = [0u32; LANES];
                for (lane, &load) in lanes.iter_mut().zip(row) {
                    *lane = u32::from(load);
                }
                lanes
            })
            .collect();
        let mut dependents = vec![Vec::new(); tasks];
        for (task, list) in required.iter().enumerate() {
            for &p in *list {
                dependents[p as usize].push(task as u32);
            }
        }
        let following: Vec<&[u32]> = dependents.iter().map(Vec::as_slice).collect();
        let mut bounds = Self {
            tasks,
            dimensions,
            grid,
            maxima: padded,
            radix,
            lower: vec![UNREACHED; cell_count].into_boxed_slice(),
            upper: vec![UNREACHED; cell_count].into_boxed_slice(),
            slots: vec![0; cell_count * tasks].into_boxed_slice(),
            priority_evaluations: 0,
            beam_attempts: 0,
        };
        // Kahn's order; a cycle leaves tasks out and no cell has a schedule.
        let mut waiting: Vec<usize> = required.iter().map(|list| list.len()).collect();
        let mut order: Vec<usize> = (0..tasks).filter(|&t| waiting[t] == 0).collect();
        let mut next = 0;
        while next < order.len() {
            for &d in following[order[next]] {
                waiting[d as usize] -= 1;
                if waiting[d as usize] == 0 {
                    order.push(d as usize);
                }
            }
            next += 1;
        }
        if order.len() < tasks {
            return Ok(bounds);
        }
        // Tasks on a chain before each task, and on a chain from it with the
        // task itself.
        let mut head = vec![0u32; tasks];
        for &task in &order {
            head[task] = required[task]
                .iter()
                .map(|&p| head[p as usize] + 1)
                .max()
                .unwrap_or(0);
        }
        let mut tail = vec![1u32; tasks];
        for &task in order.iter().rev() {
            tail[task] = 1 + following[task]
                .iter()
                .map(|&s| tail[s as usize])
                .max()
                .unwrap_or(0);
        }
        let chain = (0..tasks).map(|t| head[t] + tail[t]).max().unwrap_or(0);
        // Load in each dimension of the tasks with clamped head `a` and
        // clamped tail `b + 1`, then summed over `head >= a`, `tail >= b + 1`.
        let head_levels = head
            .iter()
            .copied()
            .max()
            .map_or(0, |h| (h as usize + 1).min(BOUND_LEVELS));
        let tail_levels = tail
            .iter()
            .copied()
            .max()
            .map_or(0, |t| (t as usize).min(BOUND_LEVELS));
        let at = |a: usize, b: usize, d: usize| (a * tail_levels + b) * LANES + d;
        let mut sums = vec![0u64; head_levels * tail_levels * LANES];
        for task in 0..tasks {
            let a = (head[task] as usize).min(BOUND_LEVELS - 1);
            let b = (tail[task] as usize).min(BOUND_LEVELS) - 1;
            for d in 0..dimensions {
                sums[at(a, b, d)] += u64::from(rows[task][d]);
            }
        }
        if head_levels == BOUND_LEVELS && tail_levels == BOUND_LEVELS {
            accumulate_bound_sums::<true>(&mut sums, head_levels, tail_levels, dimensions);
        } else {
            accumulate_bound_sums::<false>(&mut sums, head_levels, tail_levels, dimensions);
        }
        let by_tail = priority(&tail);
        let by_head = priority(&head);
        let mut forward = vec![0u16; tasks];
        let mut backward = vec![0u16; tasks];
        for cell in 0..cell_count {
            let capacity = bounds.grid[cell];
            if rows.iter().any(|row| !fits(row, &capacity)) {
                continue;
            }
            let lower = bound_from_sums(
                &sums,
                head_levels,
                tail_levels,
                dimensions,
                &capacity,
                chain,
            );
            let ahead = list_schedule(
                &by_tail,
                &required,
                &following,
                &rows,
                &capacity,
                &mut forward,
            );
            let behind = list_schedule(
                &by_head,
                &following,
                &required,
                &rows,
                &capacity,
                &mut backward,
            );
            let row = &mut bounds.slots[cell * tasks..(cell + 1) * tasks];
            if behind < ahead {
                for (slot, &reversed) in row.iter_mut().zip(&backward) {
                    *slot = behind - 1 - reversed;
                }
            } else {
                row.copy_from_slice(&forward);
            }
            let upper = ahead.min(behind);
            debug_assert!(lower <= u64::from(upper));
            bounds.upper[cell] = upper;
            bounds.lower[cell] = lower.min(u64::from(upper)) as u16;
        }
        // A bounded beam can supply a matching witness before the large
        // finished-mask search. Only a replayable success changes a bound.
        if tasks >= 48 {
            if tasks <= MAX_PRECEDENCE_TASKS {
                beam_incumbents(&mut bounds, &required, &rows, &tail);
            }
            // Beyond the exact-search envelope, improve only the unsettled list
            // witnesses. Already proved cells retain their original preparation.
            if tasks > MAX_PRECEDENCE_TASKS {
                let mut candidate = vec![0u16; tasks];
                for cell in 0..cell_count {
                    if bounds.lower[cell] >= bounds.upper[cell] {
                        continue;
                    }
                    let (length, evaluations) = pipeline_schedule(
                        &required,
                        &rows,
                        &bounds.grid[cell],
                        &tail,
                        dimensions,
                        &mut candidate,
                    );
                    bounds.priority_evaluations += evaluations;
                    if let Some(length) = length.filter(|&length| length < bounds.upper[cell]) {
                        bounds.upper[cell] = length;
                        bounds.slots[cell * tasks..(cell + 1) * tasks].copy_from_slice(&candidate);
                    }
                }
            }
        }
        Ok(bounds)
    }

    pub fn tasks(&self) -> usize {
        self.tasks
    }

    pub fn cells(&self) -> usize {
        self.grid.len()
    }

    /// Bounded subset attempts used to prepare incumbent witnesses.
    pub fn beam_attempts(&self) -> u64 {
        self.beam_attempts
    }

    /// Ready-task priorities evaluated by the bounded witness improvement.
    pub fn priority_evaluations(&self) -> u32 {
        self.priority_evaluations
    }

    /// The cell index of `capacity`.
    fn cell_of(&self, capacity: &[u16]) -> Result<usize, PrecedenceSurfaceError> {
        if capacity.len() != self.dimensions {
            return Err(PrecedenceSurfaceError::Shape);
        }
        let mut cell = 0usize;
        for d in (0..self.dimensions).rev() {
            let value = u32::from(capacity[d]);
            if value == 0 || value > self.maxima[d] {
                return Err(PrecedenceSurfaceError::Capacity);
            }
            cell = cell * self.radix[d] as usize + (value - 1) as usize;
        }
        Ok(cell)
    }

    /// The incumbent under `capacity` with the lower bound, or `None` when
    /// no schedule exists; the slot of each task, from 0, is written to
    /// `slots`, which must hold one entry per task.
    pub fn plan(
        &self,
        capacity: &[u16],
        slots: &mut [u16],
    ) -> Result<Option<PrecedencePlan>, PrecedenceSurfaceError> {
        let cell = self.cell_of(capacity)?;
        if slots.len() < self.tasks {
            return Err(PrecedenceSurfaceError::Shape);
        }
        if self.upper[cell] == UNREACHED {
            return Ok(None);
        }
        slots[..self.tasks]
            .copy_from_slice(&self.slots[cell * self.tasks..(cell + 1) * self.tasks]);
        Ok(Some(PrecedencePlan {
            slots: self.upper[cell],
            lower: self.lower[cell],
        }))
    }
}

#[cold]
#[inline(never)]
fn beam_incumbents(
    bounds: &mut PrecedenceBounds,
    required: &[&[u32]],
    rows: &[[u32; LANES]],
    tail: &[u32],
) {
    let mut candidate = vec![0u16; bounds.tasks];
    for cell in 0..bounds.grid.len() {
        let capacity = &bounds.grid[cell];
        if bounds.lower[cell] == UNREACHED
            || bounds.upper[cell] != bounds.lower[cell] + 1
            || capacity[..bounds.dimensions]
                .iter()
                .any(|&c| c != capacity[0])
        {
            continue;
        }
        let (found, attempts) = crate::precedence_witness::schedule(
            required,
            rows,
            tail,
            capacity,
            bounds.dimensions,
            bounds.lower[cell],
            &mut candidate,
        );
        bounds.beam_attempts += u64::from(attempts);
        if found {
            bounds.upper[cell] = bounds.lower[cell];
            bounds.slots[cell * bounds.tasks..(cell + 1) * bounds.tasks]
                .copy_from_slice(&candidate);
        }
    }
}

/// Tasks by descending `length`, ties by index.
fn priority(length: &[u32]) -> Vec<u32> {
    let mut order: Vec<u32> = (0..length.len() as u32).collect();
    order.sort_by_key(|&task| std::cmp::Reverse(length[task as usize]));
    order
}

/// Fill each slot with the tasks whose `required` tasks are all in earlier
/// slots, in `priority` order while they fit; `released` is the inverse of
/// `required`. Every task fits alone and the graph is acyclic, so each slot
/// takes at least one task. Writes each task's slot and returns the count.
fn list_schedule(
    priority: &[u32],
    required: &[&[u32]],
    released: &[&[u32]],
    loads: &[[u32; LANES]],
    capacity: &[u32; LANES],
    slots: &mut [u16],
) -> u16 {
    let tasks = priority.len();
    let mut waiting: Vec<usize> = required.iter().map(|list| list.len()).collect();
    let mut placed = vec![false; tasks];
    let mut batch = Vec::with_capacity(tasks);
    let mut done = 0;
    let mut slot = 0u16;
    while done < tasks {
        let mut load = [0u32; LANES];
        batch.clear();
        for &task in priority {
            let task = task as usize;
            if !placed[task] && waiting[task] == 0 && fits_sum(&load, &loads[task], capacity) {
                add(&mut load, &loads[task]);
                placed[task] = true;
                batch.push(task);
            }
        }
        debug_assert!(!batch.is_empty());
        for &task in &batch {
            slots[task] = slot;
            for &next in released[task] {
                waiting[next as usize] -= 1;
            }
        }
        done += batch.len();
        slot += 1;
    }
    slot
}

const PIPELINE_PRIORITY_LIMIT: u32 = 16_384;

#[repr(C, align(64))]
struct PipelineScratch {
    future: [u32; MAX_BOUNDED_TASKS],
    generation: u32,
    selected: [u16; MAX_BOUNDED_TASKS],
    ready: [u16; MAX_BOUNDED_TASKS],
    placed: [u8; MAX_BOUNDED_TASKS],
}

const _: () = assert!(
    std::mem::size_of::<PipelineScratch>() == 4672 && std::mem::align_of::<PipelineScratch>() == 64
);

// Immutable compilation metadata. The scheduling loop uses contiguous parent
// offsets and IDs; generation tags avoid clearing its future-ready pool.
struct PipelineInput<'a> {
    offsets: &'a [u32],
    parents: &'a [u16],
    loads: &'a [[u32; LANES]],
    capacity: &'a [u32; LANES],
    weights: [u128; LANES],
}

impl PipelineInput<'_> {
    #[inline(always)]
    fn available(scratch: &PipelineScratch, task: usize, candidate: usize, slot: u16) -> bool {
        scratch.placed[task] != 0 || scratch.selected[task] == slot || task == candidate
    }

    #[inline(always)]
    fn score(&self, scratch: &mut PipelineScratch, candidate: usize, slot: u16) -> [u128; 2] {
        scratch.generation += 1;
        let generation = scratch.generation;
        let mut mass = [0u32; LANES];
        for task in 0..self.loads.len() {
            if Self::available(scratch, task, candidate, slot) {
                continue;
            }
            let start = self.offsets[task] as usize;
            let end = self.offsets[task + 1] as usize;
            if self.parents[start..end]
                .iter()
                .all(|&parent| Self::available(scratch, usize::from(parent), candidate, slot))
            {
                scratch.future[task] = generation;
                add(&mut mass, &self.loads[task]);
            }
        }
        let mut score = [0u128; 2];
        for (dimension, &load) in mass.iter().enumerate() {
            score[0] +=
                u128::from(self.capacity[dimension].saturating_sub(load)) * self.weights[dimension];
        }
        for task in 0..self.loads.len() {
            if Self::available(scratch, task, candidate, slot) || scratch.future[task] == generation
            {
                continue;
            }
            let start = self.offsets[task] as usize;
            let end = self.offsets[task + 1] as usize;
            if self.parents[start..end].iter().all(|&parent| {
                let parent = usize::from(parent);
                Self::available(scratch, parent, candidate, slot)
                    || scratch.future[parent] == generation
            }) {
                add(&mut mass, &self.loads[task]);
            }
        }
        for (dimension, &load) in mass.iter().enumerate() {
            let target = 2 * u64::from(self.capacity[dimension]);
            score[1] +=
                u128::from(target.saturating_sub(u64::from(load))) * self.weights[dimension];
        }
        score
    }
}

#[cold]
#[inline(never)]
fn pipeline_schedule(
    required: &[&[u32]],
    loads: &[[u32; LANES]],
    capacity: &[u32; LANES],
    tail: &[u32],
    dimensions: usize,
    slots: &mut [u16],
) -> (Option<u16>, u32) {
    let tasks = loads.len();
    let Some(edges) = required
        .iter()
        .try_fold(0usize, |total, row| total.checked_add(row.len()))
        .filter(|&edges| edges <= MAX_BOUNDED_TASKS * MAX_BOUNDED_TASKS)
    else {
        return (None, 0);
    };
    let mut offsets = Vec::with_capacity(tasks + 1);
    let mut parents = Vec::with_capacity(edges);
    offsets.push(0);
    for row in required {
        parents.extend(row.iter().map(|&parent| parent as u16));
        offsets.push(parents.len() as u32);
    }
    let denominator: u128 = capacity[..dimensions]
        .iter()
        .map(|&value| u128::from(value))
        .product();
    let mut weights = [0u128; LANES];
    for dimension in 0..dimensions {
        weights[dimension] = denominator / u128::from(capacity[dimension]);
    }
    let input = PipelineInput {
        offsets: &offsets,
        parents: &parents,
        loads,
        capacity,
        weights,
    };
    let mut scratch = PipelineScratch {
        future: [0; MAX_BOUNDED_TASKS],
        generation: 0,
        selected: [0; MAX_BOUNDED_TASKS],
        ready: [0; MAX_BOUNDED_TASKS],
        placed: [0; MAX_BOUNDED_TASKS],
    };
    let mut done = 0;
    let mut slot = 1u16;
    #[cfg(test)]
    let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    while done < tasks {
        let mut ready_mass = [0u32; LANES];
        for task in 0..tasks {
            if scratch.placed[task] != 0 {
                continue;
            }
            let start = offsets[task] as usize;
            let end = offsets[task + 1] as usize;
            if parents[start..end]
                .iter()
                .all(|&parent| scratch.placed[usize::from(parent)] != 0)
            {
                scratch.ready[task] = slot;
                add(&mut ready_mass, &loads[task]);
            }
        }
        let mut used = [0u32; LANES];
        // These tasks cannot exclude any other ready task: every resource
        // they use can hold all ready work. Include them before looking ahead.
        for (task, row) in loads.iter().enumerate() {
            if scratch.ready[task] == slot
                && row.iter().enumerate().all(|(dimension, &load)| {
                    load == 0 || ready_mass[dimension] <= capacity[dimension]
                })
            {
                scratch.selected[task] = slot;
                add(&mut used, row);
            }
        }
        loop {
            let mut best = None;
            let mut best_score = [u128::MAX; 2];
            for task in 0..tasks {
                if scratch.ready[task] != slot
                    || scratch.selected[task] == slot
                    || !fits_sum(&used, &loads[task], capacity)
                {
                    continue;
                }
                if scratch.generation == PIPELINE_PRIORITY_LIMIT {
                    return (None, scratch.generation);
                }
                let score = input.score(&mut scratch, task, slot);
                if score < best_score
                    || (score == best_score
                        && best.is_none_or(|previous| tail[task] > tail[previous]))
                {
                    best = Some(task);
                    best_score = score;
                }
            }
            let Some(task) = best else { break };
            scratch.selected[task] = slot;
            add(&mut used, &loads[task]);
        }
        let before = done;
        for (task, output) in slots[..tasks].iter_mut().enumerate() {
            if scratch.selected[task] == slot {
                scratch.placed[task] = 1;
                *output = slot - 1;
                done += 1;
            }
        }
        if before == done {
            return (None, scratch.generation);
        }
        slot += 1;
    }
    (Some(slot - 1), scratch.generation)
}

/// The ready members of one finished set in group order: each one's task,
/// its group, and the position just past the ready members of its group.
#[repr(C)]
struct Ready {
    task: [u8; MAX_PRECEDENCE_TASKS],
    group: [u8; MAX_PRECEDENCE_TASKS],
    end: [u8; MAX_PRECEDENCE_TASKS],
    width: usize,
}

/// Group the tasks as the module documentation describes: the positions
/// before the last of the strands of each class, ordered by strand rank,
/// then twins, ordered by index. Returns every task in group order, groups
/// in order of their first task, and the load row of each group.
fn group_tasks(
    predecessors: &[u64],
    loads: &[[u32; LANES]],
    before: &[u64],
    after: &[u64],
) -> (Box<[TaskRecord]>, Box<[[u32; LANES]]>) {
    let tasks = predecessors.len();
    let bit = |task: usize| 1u64 << task;
    // A task on a cycle reaches itself, is never ready, and is grouped only
    // with its twins.
    let acyclic = |task: usize| before[task] & bit(task) == 0;
    // A link `u -> v` continues a strand; each task has at most one link
    // out and one in, since two would put a task among its own predecessors.
    let link = |u: usize, v: usize| {
        acyclic(u) && acyclic(v) && before[v] == before[u] | bit(u) && after[u] == after[v] | bit(v)
    };
    let mut next = vec![usize::MAX; tasks];
    let mut linked = vec![false; tasks];
    for (u, successor) in next.iter_mut().enumerate() {
        if let Some(v) = (0..tasks).find(|&v| link(u, v)) {
            *successor = v;
            linked[v] = true;
        }
    }
    let strands: Vec<Vec<usize>> = (0..tasks)
        .filter(|&first| acyclic(first) && !linked[first])
        .map(|first| {
            let mut strand = vec![first];
            while next[*strand.last().expect("a strand is never empty")] != usize::MAX {
                strand.push(next[*strand.last().expect("a strand is never empty")]);
            }
            strand
        })
        .collect();
    let same_class = |a: &[usize], b: &[usize]| {
        a.len() == b.len()
            && before[a[0]] == before[b[0]]
            && after[a[a.len() - 1]] == after[b[b.len() - 1]]
            && a.iter().zip(b).all(|(&x, &y)| loads[x] == loads[y])
    };
    let mut classes: Vec<Vec<&[usize]>> = Vec::new();
    for strand in &strands {
        match classes
            .iter_mut()
            .find(|class| same_class(class[0], strand))
        {
            Some(class) => class.push(strand),
            None => classes.push(vec![strand]),
        }
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut grouped = vec![false; tasks];
    for class in &mut classes {
        if class.len() < 2 {
            continue;
        }
        class.sort_by_key(|strand| strand[strand.len() - 1]);
        for position in 0..class[0].len() - 1 {
            let members: Vec<usize> = class.iter().map(|strand| strand[position]).collect();
            for &task in &members {
                grouped[task] = true;
            }
            groups.push(members);
        }
    }
    for task in 0..tasks {
        if grouped[task] {
            continue;
        }
        let members: Vec<usize> = (task..tasks)
            .filter(|&other| {
                !grouped[other] && after[other] == after[task] && loads[other] == loads[task]
            })
            .collect();
        for &other in &members {
            grouped[other] = true;
        }
        groups.push(members);
    }
    groups.sort_by_key(|members| members.iter().min().copied());
    let order = groups
        .iter()
        .enumerate()
        .flat_map(|(group, members)| {
            members.iter().map(move |&task| TaskRecord {
                predecessors: predecessors[task],
                task: task as u8,
                group: group as u8,
                _pad: [0; 6],
            })
        })
        .collect();
    let group_loads = groups.iter().map(|members| loads[members[0]]).collect();
    (order, group_loads)
}

#[inline]
fn fits(load: &[u32; LANES], capacity: &[u32; LANES]) -> bool {
    (0..LANES).all(|d| load[d] <= capacity[d])
}

#[inline]
fn fits_sum(load: &[u32; LANES], extra: &[u32; LANES], capacity: &[u32; LANES]) -> bool {
    (0..LANES).all(|d| load[d] + extra[d] <= capacity[d])
}

#[inline]
fn add(load: &mut [u32; LANES], extra: &[u32; LANES]) {
    for d in 0..LANES {
        load[d] += extra[d];
    }
}

#[inline]
fn subtract(load: &mut [u32; LANES], extra: &[u32; LANES]) {
    for d in 0..LANES {
        load[d] -= extra[d];
    }
}

#[inline]
fn slot_of(mask: u64, shift: u32) -> usize {
    (mask.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> shift) as usize
}

/// The state id of `mask`, or the empty table slot where it would go.
#[inline(always)]
fn find(table: &[u32], shift: u32, masks: &[u64], mask: u64) -> Result<u32, usize> {
    let wrap = table.len() - 1;
    let mut slot = slot_of(mask, shift) & wrap;
    loop {
        let state = table[slot];
        if state == NONE {
            return Err(slot);
        }
        if masks[state as usize] == mask {
            return Ok(state);
        }
        slot = (slot + 1) & wrap;
    }
}

/// Empty the table slot of `state`.
fn clear(table: &mut [u32], shift: u32, masks: &[u64], state: u32) {
    let wrap = table.len() - 1;
    let mut slot = slot_of(masks[state as usize], shift) & wrap;
    while table[slot] != state {
        slot = (slot + 1) & wrap;
    }
    table[slot] = NONE;
}

/// Keep `mask` as a new state at the empty table `slot` that `find`
/// returned, appending it to its size layer.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn insert(
    table: &mut [u32],
    masks: &mut [u64],
    next_in_layer: &mut [u32],
    layer_head: &mut [u32; MAX_PRECEDENCE_TASKS + 1],
    layer_tail: &mut [u32; MAX_PRECEDENCE_TASKS + 1],
    states: &mut u32,
    slot: usize,
    mask: u64,
) -> Result<u32, PrecedenceSurfaceError> {
    if *states as usize == masks.len() {
        return Err(PrecedenceSurfaceError::WorkspaceLimit);
    }
    let state = *states;
    *states += 1;
    table[slot] = state;
    masks[state as usize] = mask;
    next_in_layer[state as usize] = NONE;
    let layer = mask.count_ones() as usize;
    match layer_tail[layer] {
        NONE => layer_head[layer] = state,
        tail => next_in_layer[tail as usize] = state,
    }
    layer_tail[layer] = state;
    Ok(state)
}

#[cfg(test)]
mod tests;
