//! Allocation-free exact Hall matching and obstruction extraction.
//!
//! The graph is compiled once into either dense row bitmaps or a compact CSR
//! adjacency pool, chosen from measured density.  A reusable workspace then
//! decides whether every left obligation can receive a distinct right
//! resource.  Failure returns an exact set `Z` with `|N(Z)| < |Z|`.
//!
//! Both layouts run the same kernel body, expanded once per layout, so the
//! layout choice is resolved at compilation and no loop carries a
//! run-constant branch on the representation.

use std::io::{self, Read, Write};
use thiserror::Error;

#[cfg(test)]
use ergodis_test_alloc::HotLoopAllocationGuard;

const NONE: u32 = u32::MAX;
const CERTIFICATE_MAGIC: [u8; 8] = *b"ERGHALL1";

/// Density below which the CSR pool beats the bitmap, as a divisor: sparse is
/// chosen when the mean degree is under `right_count / SPARSE_DENSITY_DIVISOR`.
///
/// The value is the adjacency traffic the two layouts read: a dense row is
/// `right / 8` bytes and a CSR row is `4 * degree`, so the CSR row is the
/// smaller read exactly while `degree < right / 32`.  Below that density the
/// CSR scan reads less and wins by a margin that grows as the graph thins;
/// above it the bitmap reads less, by a margin that grows with the degree.
const SPARSE_DENSITY_DIVISOR: u64 = 32;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum HallError {
    #[error("a Hall graph dimension exceeds compact storage")]
    Overflow,
    #[error("edge ({left}, {right}) is outside the Hall graph")]
    Edge { left: u32, right: u32 },
    #[error("the reusable Hall workspace is too small")]
    Workspace,
    #[error("a Hall certificate is malformed")]
    Certificate,
    #[error("left vertex count exceeds workspace capacity")]
    LeftCapacity,
    #[error("right vertex count exceeds workspace capacity")]
    RightCapacity,
    #[error("CSR offsets do not describe the left vertex set")]
    InvalidOffsets,
    #[error("CSR graph contains a right endpoint outside the declared range")]
    InvalidEndpoint,
}

/// Saturation verdict in the shape callers serialize, independent of the
/// borrowed workspace view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HallOutcome {
    Saturated,
    Deficient {
        left_size: usize,
        neighborhood_size: usize,
    },
}

/// Which adjacency layout a Hall graph is compiled into.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HallLayout {
    /// One `u64` bitmap row per left vertex.
    Dense,
    /// A compact CSR neighbour pool.
    Sparse,
    /// Pick from the compiled edge count against [`SPARSE_DENSITY_DIVISOR`].
    #[default]
    Auto,
}

/// Resolve [`HallLayout::Auto`] against the compiled bounds.  Sparse wins
/// exactly when the CSR pool touches less adjacency memory than the bitmap.
#[must_use]
pub fn resolve_hall_layout(
    left_count: u32,
    right_count: u32,
    edge_count: usize,
    layout: HallLayout,
) -> HallLayout {
    match layout {
        HallLayout::Auto => {
            let candidates = u128::from(left_count) * u128::from(right_count);
            if u128::from(SPARSE_DENSITY_DIVISOR) * (edge_count as u128) < candidates {
                HallLayout::Sparse
            } else {
                HallLayout::Dense
            }
        }
        chosen => chosen,
    }
}

/// Row scans, one per adjacency layout.
///
/// The kernel body below is written once and expanded through these, so both
/// layouts run the same algorithm while each keeps the scan loop its own
/// representation wants.  The dense expansion is a nested word/bit loop over
/// the bitmap row, with no indirection between the loop and the words it
/// reads.
///
/// A macro rather than a generic kernel over an adjacency trait: a trait
/// method per neighbour, in either a closure or an iterator form, puts a call
/// boundary inside the dense path's innermost loop, where this expansion has
/// none.
///
/// `$body` runs with `$right` bound to one neighbour.  `continue` skips to the
/// next neighbour and `return` leaves the enclosing function, in both
/// expansions.
macro_rules! scan_dense_row {
    ($graph:expr, $left:expr, |$right:ident| $body:block) => {
        for (word_index, &raw_word) in $graph.row($left).iter().enumerate() {
            let mut word = raw_word;
            while word != 0 {
                let bit = word.trailing_zeros();
                word &= word - 1;
                let $right = (word_index as u32) * 64 + bit;
                $body
            }
        }
    };
}

macro_rules! scan_sparse_row {
    ($graph:expr, $left:expr, |$right:ident| $body:block) => {
        for &$right in $graph.row($left) {
            $body
        }
    };
}

/// The layout's own first rejection clause, kept as the leading term of the
/// kernel's short-circuit chain.
///
/// The dense scan walks whole words, so the last word of a row can address
/// columns at or past `right_count`.  That test leads the condition chain
/// rather than being hoisted into the scan, where it would be one more branch
/// per neighbour on the dense path.  A
/// validated CSR view has no such column, so its clause folds away at
/// compilation and the sparse expansion carries no range test at all.
macro_rules! dense_out_of_range {
    ($graph:expr, $right:expr) => {
        $right >= $graph.right_count
    };
}

macro_rules! sparse_out_of_range {
    ($graph:expr, $right:expr) => {
        false
    };
}

#[derive(Debug, Error)]
pub enum HallReplayError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Hall(#[from] HallError),
}

/// Immutable bipartite graph with one dense bitmap per left vertex.
#[derive(Clone, Debug)]
pub struct DenseHallGraph {
    left_count: u32,
    right_count: u32,
    words_per_row: usize,
    rows: Box<[u64]>,
}

impl DenseHallGraph {
    pub fn new(
        left_count: u32,
        right_count: u32,
        edges: impl IntoIterator<Item = (u32, u32)>,
    ) -> Result<Self, HallError> {
        let words_per_row = (right_count as usize).div_ceil(64);
        let words = (left_count as usize)
            .checked_mul(words_per_row)
            .ok_or(HallError::Overflow)?;
        let mut rows = vec![0_u64; words];
        for (left, right) in edges {
            if left >= left_count || right >= right_count {
                return Err(HallError::Edge { left, right });
            }
            let index = left as usize * words_per_row + right as usize / 64;
            rows[index] |= 1_u64 << (right % 64);
        }
        Ok(Self {
            left_count,
            right_count,
            words_per_row,
            rows: rows.into_boxed_slice(),
        })
    }

    pub fn left_count(&self) -> u32 {
        self.left_count
    }

    pub fn right_count(&self) -> u32 {
        self.right_count
    }

    pub fn contains(&self, left: u32, right: u32) -> bool {
        if left >= self.left_count || right >= self.right_count {
            return false;
        }
        let index = left as usize * self.words_per_row + right as usize / 64;
        self.rows[index] & (1_u64 << (right % 64)) != 0
    }

    #[inline]
    fn row(&self, left: u32) -> &[u64] {
        let start = left as usize * self.words_per_row;
        &self.rows[start..start + self.words_per_row]
    }
}

/// Bipartite graph held as a compact CSR neighbour pool.
#[derive(Clone, Debug)]
pub struct SparseHallGraph {
    left_count: u32,
    right_count: u32,
    offsets: Box<[u32]>,
    neighbors: Box<[u32]>,
}

fn check_sparse_offsets_layout(offset_count: usize) -> Result<(), HallError> {
    std::alloc::Layout::array::<u32>(offset_count).map_err(|_| HallError::Overflow)?;
    Ok(())
}

impl SparseHallGraph {
    /// Compile an edge iterator into ascending-per-row CSR storage.
    pub fn new(
        left_count: u32,
        right_count: u32,
        edges: impl IntoIterator<Item = (u32, u32)>,
    ) -> Result<Self, HallError> {
        let offset_count = (left_count as usize)
            .checked_add(1)
            .ok_or(HallError::Overflow)?;
        check_sparse_offsets_layout(offset_count)?;
        let mut collected: Vec<(u32, u32)> = Vec::new();
        for (left, right) in edges {
            if left >= left_count || right >= right_count {
                return Err(HallError::Edge { left, right });
            }
            collected.push((left, right));
        }
        collected.sort_unstable();
        collected.dedup();
        if collected.len() > u32::MAX as usize {
            return Err(HallError::Overflow);
        }
        let mut offsets = vec![0_u32; offset_count];
        for &(left, _) in &collected {
            offsets[left as usize + 1] += 1;
        }
        for index in 1..offsets.len() {
            offsets[index] += offsets[index - 1];
        }
        let neighbors: Vec<u32> = collected.into_iter().map(|(_, right)| right).collect();
        Ok(Self {
            left_count,
            right_count,
            offsets: offsets.into_boxed_slice(),
            neighbors: neighbors.into_boxed_slice(),
        })
    }

    #[must_use]
    pub fn left_count(&self) -> u32 {
        self.left_count
    }

    #[must_use]
    pub fn right_count(&self) -> u32 {
        self.right_count
    }

    #[must_use]
    pub fn edge_count(&self) -> usize {
        self.neighbors.len()
    }

    #[must_use]
    pub fn view(&self) -> SparseHallView<'_> {
        SparseHallView {
            left_count: self.left_count,
            right_count: self.right_count,
            offsets: &self.offsets,
            neighbors: &self.neighbors,
        }
    }
}

/// Borrowed CSR adjacency over caller-owned storage.
///
/// This is the zero-copy entry point: callers that already hold presized
/// `offsets`/`neighbors` buffers hand them straight to the kernel rather than
/// copying them into an owned graph on every decision.
#[derive(Clone, Copy, Debug)]
pub struct SparseHallView<'a> {
    left_count: u32,
    right_count: u32,
    offsets: &'a [u32],
    neighbors: &'a [u32],
}

impl<'a> SparseHallView<'a> {
    /// Validate and wrap caller-owned CSR slices.
    pub fn new(
        left_count: u32,
        right_count: u32,
        offsets: &'a [u32],
        neighbors: &'a [u32],
    ) -> Result<Self, HallError> {
        let offset_count = (left_count as usize)
            .checked_add(1)
            .ok_or(HallError::Overflow)?;
        if offsets.len() != offset_count
            || offsets.first().copied() != Some(0)
            || offsets.last().copied() != Some(neighbors.len() as u32)
            || offsets.windows(2).any(|pair| pair[0] > pair[1])
        {
            return Err(HallError::InvalidOffsets);
        }
        if neighbors.iter().any(|&right| right >= right_count) {
            return Err(HallError::InvalidEndpoint);
        }
        Ok(Self {
            left_count,
            right_count,
            offsets,
            neighbors,
        })
    }

    #[inline]
    fn row(&self, left: u32) -> &'a [u32] {
        let begin = self.offsets[left as usize] as usize;
        let end = self.offsets[left as usize + 1] as usize;
        &self.neighbors[begin..end]
    }
}

impl SparseHallView<'_> {
    #[inline]
    #[must_use]
    pub fn contains(&self, left: u32, right: u32) -> bool {
        left < self.left_count && self.row(left).contains(&right)
    }
}

/// A compiled Hall graph in whichever layout was selected.
#[derive(Clone, Debug)]
pub enum HallGraph {
    Dense(DenseHallGraph),
    Sparse(SparseHallGraph),
}

impl HallGraph {
    /// Compile `edges` under `layout`, resolving [`HallLayout::Auto`] from the
    /// realized edge count.
    pub fn compile(
        left_count: u32,
        right_count: u32,
        edges: impl IntoIterator<Item = (u32, u32)>,
        layout: HallLayout,
    ) -> Result<Self, HallError> {
        let collected: Vec<(u32, u32)> = edges.into_iter().collect();
        match resolve_hall_layout(left_count, right_count, collected.len(), layout) {
            HallLayout::Sparse => Ok(Self::Sparse(SparseHallGraph::new(
                left_count,
                right_count,
                collected,
            )?)),
            _ => Ok(Self::Dense(DenseHallGraph::new(
                left_count,
                right_count,
                collected,
            )?)),
        }
    }

    #[must_use]
    pub fn layout(&self) -> HallLayout {
        match self {
            Self::Dense(_) => HallLayout::Dense,
            Self::Sparse(_) => HallLayout::Sparse,
        }
    }

    #[must_use]
    pub fn left_count(&self) -> u32 {
        match self {
            Self::Dense(graph) => graph.left_count,
            Self::Sparse(graph) => graph.left_count,
        }
    }

    #[must_use]
    pub fn right_count(&self) -> u32 {
        match self {
            Self::Dense(graph) => graph.right_count,
            Self::Sparse(graph) => graph.right_count,
        }
    }

    #[must_use]
    pub fn contains(&self, left: u32, right: u32) -> bool {
        match self {
            Self::Dense(graph) => graph.contains(left, right),
            Self::Sparse(graph) => graph.view().contains(left, right),
        }
    }
}

/// Pre-sized storage reused by every matching decision of bounded dimensions.
#[derive(Debug)]
pub struct HallWorkspace {
    max_left: u32,
    max_right: u32,
    left_match: Box<[u32]>,
    right_match: Box<[u32]>,
    left_seen: Box<[u32]>,
    right_seen: Box<[u32]>,
    parent_right: Box<[u32]>,
    queue: Box<[u32]>,
    deficient_left: Box<[u64]>,
    deficient_right: Box<[u64]>,
    deficient_left_len: usize,
    deficient_right_len: usize,
    solved_left_count: usize,
    epoch: u32,
}

impl HallWorkspace {
    pub fn new(max_left: u32, max_right: u32) -> Result<Self, HallError> {
        let left = max_left as usize;
        let right = max_right as usize;
        Ok(Self {
            max_left,
            max_right,
            left_match: vec![NONE; left].into_boxed_slice(),
            right_match: vec![NONE; right].into_boxed_slice(),
            left_seen: vec![0; left].into_boxed_slice(),
            right_seen: vec![0; right].into_boxed_slice(),
            parent_right: vec![NONE; right].into_boxed_slice(),
            queue: vec![0; left].into_boxed_slice(),
            deficient_left: vec![0; left.div_ceil(64)].into_boxed_slice(),
            deficient_right: vec![0; right.div_ceil(64)].into_boxed_slice(),
            deficient_left_len: 0,
            deficient_right_len: 0,
            solved_left_count: 0,
            epoch: 0,
        })
    }

    #[must_use]
    pub fn max_left(&self) -> u32 {
        self.max_left
    }

    #[must_use]
    pub fn max_right(&self) -> u32 {
        self.max_right
    }

    /// Matched right resource per left vertex from the last solve, `u32::MAX`
    /// where unmatched.  Valid until the workspace is reused.
    #[must_use]
    pub fn matching(&self) -> &[u32] {
        &self.left_match[..self.solved_left_count]
    }

    /// Ascending left vertices of the last extracted deficient set.
    ///
    /// The list occupies the front of the search queue, which is dead once the
    /// alternating sweep has finished; see [`alternating_deficiency`].
    #[must_use]
    pub fn deficient_left_indices(&self) -> &[u32] {
        &self.queue[..self.deficient_left_len]
    }

    /// Ascending right vertices of the exact neighbourhood of that set.
    ///
    /// The list occupies the front of the alternating-path parent array, which
    /// is likewise dead after the sweep.
    #[must_use]
    pub fn deficient_right_indices(&self) -> &[u32] {
        &self.parent_right[..self.deficient_right_len]
    }

    #[inline]
    fn next_epoch(&mut self) -> u32 {
        if self.epoch == u32::MAX {
            self.left_seen.fill(0);
            self.right_seen.fill(0);
            self.epoch = 1;
        } else {
            self.epoch += 1;
        }
        self.epoch
    }
}

/// Borrowed result, valid until the workspace is reused.
#[derive(Clone, Copy, Debug)]
pub struct HallResult<'a> {
    left_count: u32,
    right_count: u32,
    cardinality: u32,
    left_match: &'a [u32],
    deficient_left: &'a [u64],
    deficient_right: &'a [u64],
    deficient_left_count: u32,
    deficient_right_count: u32,
}

impl HallResult<'_> {
    pub fn is_saturated(&self) -> bool {
        self.cardinality == self.left_count
    }

    pub fn cardinality(&self) -> u32 {
        self.cardinality
    }

    pub fn matched_right(&self, left: u32) -> Option<u32> {
        let &right = self.left_match.get(left as usize)?;
        (right != NONE).then_some(right)
    }

    pub fn deficiency(&self) -> u32 {
        self.deficient_left_count
            .saturating_sub(self.deficient_right_count)
    }

    /// The serializable verdict, independent of the borrowed bitmaps.
    pub fn outcome(&self) -> HallOutcome {
        if self.is_saturated() {
            HallOutcome::Saturated
        } else {
            HallOutcome::Deficient {
                left_size: self.deficient_left_count as usize,
                neighborhood_size: self.deficient_right_count as usize,
            }
        }
    }

    pub fn deficient_left_contains(&self, left: u32) -> bool {
        left < self.left_count && bitmap_contains(self.deficient_left, left)
    }

    pub fn deficient_right_contains(&self, right: u32) -> bool {
        right < self.right_count && bitmap_contains(self.deficient_right, right)
    }

    /// Stream a compact result without constructing an intermediate buffer.
    pub fn write_certificate(&self, mut writer: impl Write) -> io::Result<()> {
        writer.write_all(&CERTIFICATE_MAGIC)?;
        for value in [
            self.left_count,
            self.right_count,
            self.cardinality,
            self.deficient_left_count,
            self.deficient_right_count,
        ] {
            writer.write_all(&value.to_le_bytes())?;
        }
        for &right in self.left_match {
            writer.write_all(&right.to_le_bytes())?;
        }
        for &word in self.deficient_left.iter().chain(self.deficient_right) {
            writer.write_all(&word.to_le_bytes())?;
        }
        Ok(())
    }
}

/// Decide Hall saturation and expose either a matching or a deficient set.
/// No allocation occurs after construction of `graph` and `workspace`.
pub fn solve_hall<'a>(
    graph: &DenseHallGraph,
    workspace: &'a mut HallWorkspace,
) -> Result<HallResult<'a>, HallError> {
    solve_dense(graph, workspace)
}

/// Decide Hall saturation over caller-owned CSR adjacency, copying nothing.
pub fn solve_hall_sparse<'a>(
    graph: SparseHallView<'_>,
    workspace: &'a mut HallWorkspace,
) -> Result<HallResult<'a>, HallError> {
    solve_sparse(&graph, workspace)
}

/// Decide Hall saturation over a graph compiled in either layout.
pub fn solve_hall_graph<'a>(
    graph: &HallGraph,
    workspace: &'a mut HallWorkspace,
) -> Result<HallResult<'a>, HallError> {
    match graph {
        HallGraph::Dense(dense) => solve_dense(dense, workspace),
        HallGraph::Sparse(sparse) => solve_sparse(&sparse.view(), workspace),
    }
}

macro_rules! dense_matched_right_view {
    ($graph:expr, $workspace:expr) => {
        &$workspace.right_match[..$graph.right_count as usize]
    };
}

macro_rules! sparse_matched_right_view {
    ($graph:expr, $workspace:expr) => {
        &$workspace.right_match[..]
    };
}

/// The kernel, expanded once per adjacency layout.
///
/// Generates the solve entry point, the breadth-first augmentation, the
/// alternating-reachability sweep that extracts the exact deficient set, and
/// the independent verifier, all from one body, with `$scan` supplying the
/// row loop.  Each expansion is straight-line code over its own
/// representation: no trait object, no closure, and no run-constant branch on
/// the layout inside any loop.
macro_rules! hall_kernel {
    ($solve:ident, $solve_impl:ident, $augment:ident, $deficiency:ident, $verify:ident, $graph:ty, $scan:ident, $out_of_range:ident, $matched_right_view:ident) => {
        fn $solve<'a>(
            graph: &$graph,
            workspace: &'a mut HallWorkspace,
        ) -> Result<HallResult<'a>, HallError> {
            $solve_impl::<true, false>(graph, workspace, &mut 0)
        }

        fn $solve_impl<'a, const PRUNE: bool, const COUNT: bool>(
            graph: &$graph,
            workspace: &'a mut HallWorkspace,
            edge_tests: &mut u64,
        ) -> Result<HallResult<'a>, HallError> {
            #[cfg(test)]
            let _allocation_guard = HotLoopAllocationGuard::enter();
            if graph.left_count > workspace.max_left || graph.right_count > workspace.max_right {
                return Err(HallError::Workspace);
            }
            let left_count = graph.left_count as usize;
            let right_count = graph.right_count as usize;
            workspace.left_match[..left_count].fill(NONE);
            workspace.right_match[..right_count].fill(NONE);

            let left_words = left_count.div_ceil(64);
            let right_words = right_count.div_ceil(64);
            let mut cardinality = 0_u32;
            let mut root = 0;
            while root < graph.left_count {
                if $augment::<false, COUNT>(graph, workspace, root, edge_tests) {
                    cardinality += 1;
                } else if PRUNE {
                    workspace.deficient_left[..left_words].fill(0);
                    workspace.deficient_right[..right_words].fill(0);
                    mark_failed_tree(workspace, left_count, right_count);
                    root += 1;
                    break;
                }
                root += 1;
            }
            if PRUNE {
                for root in root..graph.left_count {
                    if $augment::<true, COUNT>(graph, workspace, root, edge_tests) {
                        cardinality += 1;
                    } else {
                        mark_failed_tree(workspace, left_count, right_count);
                    }
                }
            }

            workspace.deficient_left[..left_words].fill(0);
            workspace.deficient_right[..right_words].fill(0);
            let (deficient_left_count, deficient_right_count) = if cardinality == graph.left_count {
                workspace.deficient_left_len = 0;
                workspace.deficient_right_len = 0;
                (0, 0)
            } else {
                $deficiency(graph, workspace)
            };
            workspace.solved_left_count = left_count;

            Ok(HallResult {
                left_count: graph.left_count,
                right_count: graph.right_count,
                cardinality,
                left_match: &workspace.left_match[..left_count],
                deficient_left: &workspace.deficient_left[..left_words],
                deficient_right: &workspace.deficient_right[..right_words],
                deficient_left_count,
                deficient_right_count,
            })
        }

        fn $augment<const SKIP_DEAD: bool, const COUNT: bool>(
            graph: &$graph,
            workspace: &mut HallWorkspace,
            root: u32,
            edge_tests: &mut u64,
        ) -> bool {
            if SKIP_DEAD && bitmap_contains(&workspace.deficient_left, root) {
                return false;
            }
            let epoch = workspace.next_epoch();
            let right_match = $matched_right_view!(graph, workspace);
            workspace.left_seen[root as usize] = epoch;
            workspace.queue[0] = root;
            let mut head = 0_usize;
            let mut tail = 1_usize;
            while head < tail {
                let left = workspace.queue[head];
                head += 1;
                $scan!(graph, left, |right| {
                    if COUNT {
                        *edge_tests += 1;
                    }
                    if $out_of_range!(graph, right)
                        || workspace.left_match[left as usize] == right
                        || workspace.right_seen[right as usize] == epoch
                        || (SKIP_DEAD && bitmap_contains(&workspace.deficient_right, right))
                    {
                        continue;
                    }
                    workspace.right_seen[right as usize] = epoch;
                    workspace.parent_right[right as usize] = left;
                    let next_left = right_match[right as usize];
                    if next_left == NONE {
                        augment_path(workspace, right);
                        return true;
                    }
                    if workspace.left_seen[next_left as usize] != epoch
                        && !(SKIP_DEAD && bitmap_contains(&workspace.deficient_left, next_left))
                    {
                        workspace.left_seen[next_left as usize] = epoch;
                        workspace.queue[tail] = next_left;
                        tail += 1;
                    }
                });
            }
            false
        }

        /// Outlined deliberately.  This sweep runs at most once per solve, and
        /// only when the matching failed; inlining it enlarges the augmenting
        /// loop that every solve does run, for a body most inputs never enter.
        #[inline(never)]
        fn $deficiency(graph: &$graph, workspace: &mut HallWorkspace) -> (u32, u32) {
            let epoch = workspace.next_epoch();
            let mut tail = 0_usize;
            for left in 0..graph.left_count {
                if workspace.left_match[left as usize] == NONE {
                    workspace.left_seen[left as usize] = epoch;
                    workspace.queue[tail] = left;
                    tail += 1;
                }
            }
            let mut head = 0_usize;
            while head < tail {
                let left = workspace.queue[head];
                head += 1;
                $scan!(graph, left, |right| {
                    if $out_of_range!(graph, right)
                        || workspace.left_match[left as usize] == right
                        || workspace.right_seen[right as usize] == epoch
                    {
                        continue;
                    }
                    workspace.right_seen[right as usize] = epoch;
                    let next_left = workspace.right_match[right as usize];
                    if next_left != NONE && workspace.left_seen[next_left as usize] != epoch {
                        workspace.left_seen[next_left as usize] = epoch;
                        workspace.queue[tail] = next_left;
                        tail += 1;
                    }
                });
            }

            // The sweep above has drained its queue and will not read
            // `parent_right` again before the next solve resets both, so the
            // two ascending index lists are compacted into the front of those
            // existing presized buffers rather than into storage of their own.
            // `left_total` never exceeds `left` and `right_total` never
            // exceeds `right`, so each write lands at or behind the position
            // being read.
            let mut left_total = 0_u32;
            let mut right_total = 0_u32;
            for left in 0..graph.left_count {
                if workspace.left_seen[left as usize] == epoch {
                    bitmap_insert(&mut workspace.deficient_left, left);
                    workspace.queue[left_total as usize] = left;
                    left_total += 1;
                }
            }
            for right in 0..graph.right_count {
                if workspace.right_seen[right as usize] == epoch {
                    bitmap_insert(&mut workspace.deficient_right, right);
                    workspace.parent_right[right_total as usize] = right;
                    right_total += 1;
                }
            }
            workspace.deficient_left_len = left_total as usize;
            workspace.deficient_right_len = right_total as usize;
            debug_assert!(left_total > right_total);
            (left_total, right_total)
        }

        fn $verify(graph: &$graph, result: &HallResult<'_>) -> Result<(), HallError> {
            if result.left_count != graph.left_count || result.right_count != graph.right_count {
                return Err(HallError::Certificate);
            }
            let mut used = vec![false; graph.right_count as usize];
            let mut matched = 0_u32;
            for left in 0..graph.left_count {
                if let Some(right) = result.matched_right(left) {
                    if !graph.contains(left, right) || used[right as usize] {
                        return Err(HallError::Certificate);
                    }
                    used[right as usize] = true;
                    matched += 1;
                }
            }
            if matched != result.cardinality {
                return Err(HallError::Certificate);
            }
            if result.is_saturated() {
                if result.deficient_left_count != 0
                    || result.deficient_right_count != 0
                    || result
                        .deficient_left
                        .iter()
                        .chain(result.deficient_right)
                        .any(|&word| word != 0)
                {
                    return Err(HallError::Certificate);
                }
                return Ok(());
            }

            let mut exact_neighbours = vec![0_u64; (graph.right_count as usize).div_ceil(64)];
            let mut left_total = 0_u32;
            for left in 0..graph.left_count {
                if result.deficient_left_contains(left) {
                    left_total += 1;
                    $scan!(graph, left, |right| {
                        if $out_of_range!(graph, right) {
                            continue;
                        }
                        bitmap_insert(&mut exact_neighbours, right);
                    });
                }
            }
            let right_total = exact_neighbours.iter().map(|word| word.count_ones()).sum();
            if left_total != result.deficient_left_count
                || right_total != result.deficient_right_count
                || left_total <= right_total
                || exact_neighbours.as_slice() != result.deficient_right
            {
                return Err(HallError::Certificate);
            }
            Ok(())
        }
    };
}

hall_kernel!(
    solve_dense,
    solve_dense_impl,
    augment_dense,
    deficiency_dense,
    verify_dense,
    DenseHallGraph,
    scan_dense_row,
    dense_out_of_range,
    dense_matched_right_view
);
hall_kernel!(
    solve_sparse,
    solve_sparse_impl,
    augment_sparse,
    deficiency_sparse,
    verify_sparse,
    SparseHallView<'_>,
    scan_sparse_row,
    sparse_out_of_range,
    sparse_matched_right_view
);

#[cold]
#[inline(never)]
fn mark_failed_tree(workspace: &mut HallWorkspace, left_count: usize, right_count: usize) {
    for left in 0..left_count {
        if workspace.left_seen[left] == workspace.epoch {
            bitmap_insert(&mut workspace.deficient_left, left as u32);
        }
    }
    for right in 0..right_count {
        if workspace.right_seen[right] == workspace.epoch {
            bitmap_insert(&mut workspace.deficient_right, right as u32);
        }
    }
}

#[inline]
fn augment_path(workspace: &mut HallWorkspace, mut right: u32) {
    loop {
        let left = workspace.parent_right[right as usize];
        let previous = workspace.left_match[left as usize];
        workspace.left_match[left as usize] = right;
        workspace.right_match[right as usize] = left;
        if previous == NONE {
            return;
        }
        right = previous;
    }
}

/// Independently check a matching or exact Hall-deficient neighbourhood.
pub fn verify_hall_result(
    graph: &DenseHallGraph,
    result: &HallResult<'_>,
) -> Result<(), HallError> {
    verify_dense(graph, result)
}

/// Independently check a result against a graph in either layout.
pub fn verify_hall_graph_result(
    graph: &HallGraph,
    result: &HallResult<'_>,
) -> Result<(), HallError> {
    match graph {
        HallGraph::Dense(dense) => verify_dense(dense, result),
        HallGraph::Sparse(sparse) => verify_sparse(&sparse.view(), result),
    }
}

/// Replay a streamed certificate directly from `reader` against `graph`.
pub fn verify_hall_certificate(
    graph: &DenseHallGraph,
    mut reader: impl Read,
) -> Result<(), HallReplayError> {
    let mut magic = [0_u8; 8];
    reader.read_exact(&mut magic)?;
    if magic != CERTIFICATE_MAGIC {
        return Err(HallError::Certificate.into());
    }
    let left_count = read_u32(&mut reader)?;
    let right_count = read_u32(&mut reader)?;
    let cardinality = read_u32(&mut reader)?;
    let deficient_left_count = read_u32(&mut reader)?;
    let deficient_right_count = read_u32(&mut reader)?;
    if left_count != graph.left_count || right_count != graph.right_count {
        return Err(HallError::Certificate.into());
    }

    let mut left_match = vec![NONE; left_count as usize];
    for right in &mut left_match {
        *right = read_u32(&mut reader)?;
    }
    let mut deficient_left = vec![0_u64; (left_count as usize).div_ceil(64)];
    let mut deficient_right = vec![0_u64; (right_count as usize).div_ceil(64)];
    for word in deficient_left.iter_mut().chain(&mut deficient_right) {
        let mut bytes = [0_u8; 8];
        reader.read_exact(&mut bytes)?;
        *word = u64::from_le_bytes(bytes);
    }
    let mut trailing = [0_u8; 1];
    if reader.read(&mut trailing)? != 0 {
        return Err(HallError::Certificate.into());
    }

    let result = HallResult {
        left_count,
        right_count,
        cardinality,
        left_match: &left_match,
        deficient_left: &deficient_left,
        deficient_right: &deficient_right,
        deficient_left_count,
        deficient_right_count,
    };
    verify_hall_result(graph, &result)?;
    Ok(())
}

#[inline]
fn read_u32(reader: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0_u8; 4];
    reader.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

#[inline]
fn bitmap_contains(bitmap: &[u64], bit: u32) -> bool {
    bitmap
        .get(bit as usize / 64)
        .is_some_and(|word| word & (1_u64 << (bit % 64)) != 0)
}

#[inline]
fn bitmap_insert(bitmap: &mut [u64], bit: u32) {
    bitmap[bit as usize / 64] |= 1_u64 << (bit % 64);
}

#[cfg(test)]
mod tests;
