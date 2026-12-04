//! Cooperative execution of the existing unpulsed partition kernel.
//! Preparation builds a finite prefix frontier and allocates its workspace.
//! Advancing consumes whole frontier branches; it does not promise a hard
//! candidate or wall-time bound inside one branch.
//! The allocation-free advance region includes caller bookkeeping and worker
//! search, but excludes external Rayon dispatch, whose queue allocates periodically.
use super::*;
use rayon::prelude::*;
use std::sync::Arc;

// Match the existing native partition dispatch without changing the portable
// search semantics. Selection occurs once per coarse advance, outside the loop.
#[multiversion::multiversion(
    targets("x86_64+avx+avx2+bmi1+bmi2+lzcnt+popcnt"),
    dispatcher = "direct"
)]
fn search_available_packing_partition<
    const S: usize,
    const C: usize,
    const L: usize,
    const TABLES: bool,
>(
    compiled: &CompiledWideCssDistanceImpl<S, C, L>,
    branches: &[WideRootBranch<S, C>],
    workspace: &mut WideBranchWorkspace<S, C>,
    maximum_weight: u16,
    mailboxes: &[BoundMailbox],
    pulse_interval: u64,
    tables: Option<&AvailablePackingTables<C>>,
) -> CachePaddedWideBranchResult<S>
where
    PackedSyndrome<C>: WideSyndrome,
{
    search_syndrome_branch_partition_with_residual_impl::<S, C, L, false, true, TABLES>(
        compiled,
        branches,
        workspace,
        maximum_weight,
        mailboxes,
        pulse_interval,
        tables,
    )
}

/// Read-only residual constraints at a cooperative frontier boundary.
/// Words use the compiled check basis, which may differ from the input rows.
/// Inspection neither admits a reduction nor changes search coverage.
pub struct CssResidualView<'a, const S: usize, const C: usize, const L: usize = 1> {
    compiled: &'a CompiledWideCssDistanceImpl<S, C, L>,
    branch: &'a WideRootBranch<S, C>,
    budget: u16,
}

impl<const S: usize, const C: usize, const L: usize> CssResidualView<'_, S, C, L> {
    pub fn syndrome_words(&self) -> &[u64; C] {
        &self.branch.syndrome.words
    }
    pub fn remaining_budget(&self) -> u16 {
        self.budget
    }
    pub fn selected_weight(&self) -> u16 {
        self.branch.weight
    }
    pub fn coordinate_count(&self) -> usize {
        usize::from(self.compiled.coordinate_count)
    }
    pub fn column_syndrome_words(&self, coordinate: usize) -> Option<&[u64; C]> {
        self.compiled
            .columns
            .get(coordinate)
            .map(|c| &c.syndrome.words)
    }
    pub fn coordinate_available(&self, coordinate: usize) -> bool {
        coordinate < self.coordinate_count()
            && !self.branch.support.contains(coordinate)
            && !self.branch.forbidden.contains(coordinate)
    }
}

/// Immutable source-bound residual packing sidecar, reusable across roots.
pub struct CssAvailablePacking<const S: usize, const C: usize, const L: usize = 1> {
    compiled: Arc<CompiledWideCssDistanceImpl<S, C, L>>,
    tables: Arc<AvailablePackingTables<C>>,
}
impl<const S: usize, const C: usize, const L: usize> CssAvailablePacking<S, C, L> {
    pub fn bytes(&self) -> usize {
        self.tables.checks.len() * std::mem::size_of::<PackingCheck>()
            + self.tables.coordinates.len() * std::mem::size_of::<u16>()
            + self.tables.conflicts.len() * std::mem::size_of::<AlignedConflict<C>>()
    }
}

/// An owned root frontier with fresh, presized search storage.
/// The native parallel entry points and their hot records are unchanged.
pub struct CssRootExecution<const S: usize, const C: usize, const L: usize = 1> {
    compiled: Arc<CompiledWideCssDistanceImpl<S, C, L>>,
    branches: Vec<WideRootBranch<S, C>>,
    workspace: WideBranchWorkspace<S, C>,
    mailbox: BoundMailbox,
    cursor: usize,
    maximum_weight: u16,
    best_weight: u16,
    best_support: PackedSupport<S>,
    stats: ConnectedSearchStats,
    packing_tables: Option<Arc<AvailablePackingTables<C>>>,
}

/// Presized parallel scratch, separate from the ordinary execution layout.
/// Reusable across roots with the same packed dimensions and no greater depth.
/// Search writes only disjoint frames, isolated mailboxes and padded results;
/// none of these arrays grows during advancement.
pub struct CssParallelScratch<const S: usize, const C: usize> {
    maximum_weight: u16,
    workspaces: Box<[WideBranchWorkspace<S, C>]>,
    mailboxes: Box<[BoundMailbox]>,
    partials: Box<[CachePaddedWideBranchResult<S>]>,
}

#[allow(private_bounds)]
impl<const S: usize, const C: usize, const L: usize> CssRootExecution<S, C, L>
where
    PackedSyndrome<C>: WideSyndrome,
    CompiledWideCssDistanceImpl<S, C, L>: WidePartitionKernel<S, C>,
{
    /// Compile a prefix frontier. No incumbent or answer is required.
    /// A complete expansion layer may exceed the requested target size.
    pub fn new(
        compiled: Arc<CompiledWideCssDistanceImpl<S, C, L>>,
        anchor: u16,
        maximum_weight: u16,
        target_branches: usize,
    ) -> Result<Self, CssDistanceError> {
        if maximum_weight == 0 || usize::from(maximum_weight) > compiled.coordinate_count() {
            return Err(CssDistanceError::InvalidMaximumWeight);
        }
        if usize::from(anchor) >= compiled.coordinate_count() {
            return Err(CssDistanceError::AnchorOutOfRange { anchor });
        }
        if target_branches == 0 || target_branches > 65536 {
            return Err(CssDistanceError::InvalidFrontierBudget);
        }
        let maximum_weight =
            maximum_weight - u16::from(compiled.kernel_weights_even && maximum_weight & 1 == 1);
        let root = usize::from(anchor);
        let mut stats = ConnectedSearchStats {
            connected_supports: 1,
            maximum_depth: 1,
            ..Default::default()
        };
        let mut best_weight = maximum_weight.saturating_add(1);
        let mut best_support = PackedSupport::<S>::default();
        let branches = if maximum_weight == 0 {
            Vec::new()
        } else if compiled.columns[root].syndrome.is_zero() {
            stats.kernel_supports = 1;
            let support = PackedSupport::<S>::singleton(root);
            if compiled.logical_is_nonzero(support, compiled.columns[root].logical) {
                best_weight = 1;
                best_support = support;
                stats.nontrivial_supports = 1;
            }
            Vec::new()
        } else {
            let frontier = compiled.build_syndrome_anchor_frontier::<true>(
                anchor,
                maximum_weight,
                best_weight,
                target_branches,
                false,
            );
            merge_search_stats(&mut stats, frontier.stats);
            best_weight = frontier.best_weight;
            best_support = frontier.best_support;
            frontier.branches
        };
        Ok(Self {
            compiled,
            branches,
            workspace: WideBranchWorkspace::new(usize::from(maximum_weight.max(1))),
            mailbox: BoundMailbox::new(best_weight, -1),
            cursor: 0,
            maximum_weight,
            best_weight,
            best_support,
            stats,
            packing_tables: None,
        })
    }

    /// Allocate parallel scratch before advancement. The Rayon pool must already
    /// be initialized by the host. This does not change the frontier or bounds.
    pub fn prepare_parallel(
        &self,
        workers: usize,
    ) -> Result<CssParallelScratch<S, C>, CssDistanceError> {
        if workers == 0 || workers > 256 {
            return Err(CssDistanceError::InvalidFrontierBudget);
        }
        Ok(CssParallelScratch {
            maximum_weight: self.maximum_weight,
            workspaces: (0..workers)
                .map(|_| WideBranchWorkspace::new(usize::from(self.maximum_weight.max(1))))
                .collect(),
            mailboxes: (0..workers)
                .map(|_| BoundMailbox::new(self.best_weight, -1))
                .collect(),
            partials: (0..workers)
                .map(|_| CachePaddedWideBranchResult {
                    best_weight: self.best_weight,
                    best_support: PackedSupport::default(),
                    stats: ConnectedSearchStats::default(),
                })
                .collect(),
        })
    }

    /// Advance disjoint strided frontier subsets with the same checked packing
    /// kernel. Incumbents are merged in worker order at this boundary; stale
    /// worker bounds can only add search. Completion requires every range.
    /// With prepared scratch, caller bookkeeping and worker search allocate nothing.
    /// External dispatch into Rayon is excluded: its injection queue periodically
    /// allocates another block as external submissions advance the queue tail.
    /// Call from inside the pool's `install` to keep every advance within this guarantee.
    pub fn advance_parallel_with_compiled_packing(
        &mut self,
        parallel: &mut CssParallelScratch<S, C>,
        branch_budget: usize,
    ) -> Result<(), CssDistanceError> {
        if branch_budget == 0 {
            return Err(CssDistanceError::InvalidFrontierBudget);
        }
        let tables = self
            .packing_tables
            .as_deref()
            .ok_or(CssDistanceError::MissingResidualCompilation)?;
        if parallel.maximum_weight < self.maximum_weight {
            return Err(CssDistanceError::InvalidFrontierBudget);
        }
        let end = self
            .cursor
            .saturating_add(branch_budget)
            .min(self.branches.len());
        if end == self.cursor {
            return Ok(());
        }
        let branches = &self.branches[self.cursor..end];
        let active = branches.len().min(parallel.workspaces.len());
        for mailbox in &parallel.mailboxes[..active] {
            mailbox
                .inbound_bound
                .store(self.best_weight, Ordering::Relaxed);
        }
        let compiled = &self.compiled;
        let maximum_weight = self.maximum_weight;
        #[cfg(test)]
        let allocation_measurement = ergodis_test_alloc::current_measurement();
        parallel.workspaces[..active]
            .par_iter_mut()
            .zip(parallel.partials[..active].par_iter_mut())
            .zip(parallel.mailboxes[..active].par_iter())
            .enumerate()
            .for_each(|(worker, ((workspace, partial), mailbox))| {
                #[cfg(test)]
                let _allocation_guard = HotLoopAllocationGuard::enter_for(&allocation_measurement);
                *partial = CachePaddedWideBranchResult {
                    best_weight: maximum_weight.saturating_add(1),
                    best_support: PackedSupport::default(),
                    stats: ConnectedSearchStats::default(),
                };
                // Adjacent prefix branches can have correlated costs. Fixed
                // striding spreads them without shared queues or worker writes.
                for branch in branches.iter().skip(worker).step_by(active) {
                    let result = search_available_packing_partition::<S, C, L, true>(
                        compiled,
                        std::slice::from_ref(branch),
                        workspace,
                        maximum_weight,
                        std::slice::from_ref(mailbox),
                        1,
                        Some(tables),
                    );
                    merge_search_stats(&mut partial.stats, result.stats);
                    if result.best_weight < partial.best_weight {
                        partial.best_weight = result.best_weight;
                        partial.best_support = result.best_support;
                        mailbox
                            .inbound_bound
                            .store(result.best_weight, Ordering::Relaxed);
                    }
                }
            });
        for partial in &parallel.partials[..active] {
            merge_search_stats(&mut self.stats, partial.stats);
            if partial.best_weight < self.best_weight {
                self.best_weight = partial.best_weight;
                self.best_support = partial.best_support;
            }
        }
        self.cursor = end;
        Ok(())
    }

    /// Consume at most this many frontier branches, with no heap allocation.
    /// A branch is an exact subtree and can take longer than a UI timeslice.
    pub fn advance(&mut self, branch_budget: usize) -> Result<(), CssDistanceError> {
        self.advance_impl::<false, false>(branch_budget)
    }

    /// Advance with the exact available-column check-packing bound. Selection
    /// occurs at this boundary; the ordinary kernel has no added per-node test.
    pub fn advance_with_available_packing(
        &mut self,
        branch_budget: usize,
    ) -> Result<(), CssDistanceError> {
        self.advance_impl::<true, false>(branch_budget)
    }

    /// Compile the optional check-neighborhood subsets outside search. Repeated
    /// calls reuse the immutable sidecar. Returns its backing storage in bytes.
    pub fn prepare_available_packing(&mut self) -> usize {
        let tables = self
            .packing_tables
            .get_or_insert_with(|| Arc::new(self.compiled.compile_available_packing()));
        tables.checks.len() * std::mem::size_of::<PackingCheck>()
            + tables.coordinates.len() * std::mem::size_of::<u16>()
            + tables.conflicts.len() * std::mem::size_of::<AlignedConflict<C>>()
    }

    /// Compile source-only tables once, before creating or advancing roots.
    pub fn compile_packing(
        compiled: Arc<CompiledWideCssDistanceImpl<S, C, L>>,
    ) -> CssAvailablePacking<S, C, L> {
        let tables = Arc::new(compiled.compile_available_packing());
        CssAvailablePacking { compiled, tables }
    }

    /// Reject sidecars from other compiled sources, even of the same dimensions.
    pub fn install_packing(&mut self, packing: &CssAvailablePacking<S, C, L>) -> bool {
        if !Arc::ptr_eq(&self.compiled, &packing.compiled) {
            return false;
        }
        self.packing_tables = Some(Arc::clone(&packing.tables));
        true
    }

    pub fn advance_with_compiled_packing(
        &mut self,
        branch_budget: usize,
    ) -> Result<(), CssDistanceError> {
        if self.packing_tables.is_none() {
            return Err(CssDistanceError::MissingResidualCompilation);
        }
        self.advance_impl::<true, true>(branch_budget)
    }

    fn advance_impl<const AVAILABLE_PACKING: bool, const TABLES: bool>(
        &mut self,
        branch_budget: usize,
    ) -> Result<(), CssDistanceError> {
        if branch_budget == 0 {
            return Err(CssDistanceError::InvalidFrontierBudget);
        }
        let end = self
            .cursor
            .saturating_add(branch_budget)
            .min(self.branches.len());
        if end == self.cursor {
            return Ok(());
        }
        self.mailbox
            .inbound_bound
            .store(self.best_weight, Ordering::Relaxed);
        let result = if AVAILABLE_PACKING {
            search_available_packing_partition::<S, C, L, TABLES>(
                &self.compiled,
                &self.branches[self.cursor..end],
                &mut self.workspace,
                self.maximum_weight,
                std::slice::from_ref(&self.mailbox),
                1,
                self.packing_tables.as_deref(),
            )
        } else {
            self.compiled.search_partition_unpulsed(
                &self.branches[self.cursor..end],
                &mut self.workspace,
                self.maximum_weight,
                std::slice::from_ref(&self.mailbox),
            )
        };
        merge_search_stats(&mut self.stats, result.stats);
        if result.best_weight < self.best_weight {
            self.best_weight = result.best_weight;
            self.best_support = result.best_support;
        }
        self.cursor = end;
        Ok(())
    }
    pub fn complete(&self) -> bool {
        self.cursor == self.branches.len()
    }
    pub fn branches_total(&self) -> usize {
        self.branches.len()
    }
    pub fn branches_completed(&self) -> usize {
        self.cursor
    }
    /// Inspect a bounded prefix of the pending frontier outside search.
    /// The view borrows immutable storage and cannot outlive this call.
    pub fn inspect_pending_frontier(
        &self,
        limit: usize,
        mut inspect: impl FnMut(CssResidualView<'_, S, C, L>),
    ) {
        for branch in self.branches[self.cursor..].iter().take(limit) {
            inspect(CssResidualView {
                compiled: &self.compiled,
                branch,
                budget: self.best_weight.saturating_sub(branch.weight + 1),
            });
        }
    }
    /// Current witnessed upper bound, which need not be optimal before completion.
    pub fn distance_upper_bound(&self) -> Option<u16> {
        (self.best_weight <= self.maximum_weight).then_some(self.best_weight)
    }
    pub fn stats(&self) -> ConnectedSearchStats {
        self.stats
    }
    /// Materialize the current witness outside the search loop. Until complete,
    /// its weight is an upper bound, not a certified minimum.
    pub fn result(&self) -> BoundedCssDistanceResult {
        let witness = if self.best_weight <= self.maximum_weight {
            (0..self.compiled.coordinate_count())
                .filter(|&i| self.best_support.contains(i))
                .map(|i| i as u16)
                .collect::<Vec<_>>()
                .into_boxed_slice()
        } else {
            Box::default()
        };
        BoundedCssDistanceResult {
            distance: (self.best_weight <= self.maximum_weight).then_some(self.best_weight),
            witness,
            searched_maximum_weight: self.maximum_weight,
            stats: self.stats,
        }
    }
}

#[cfg(test)]
mod tests;
