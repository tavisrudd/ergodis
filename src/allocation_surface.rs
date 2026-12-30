//! Exact independent-choice minima and reusable two-resource allocation surfaces.
//! Source compilation and workspace allocation are separate from execution.

mod count_axis;
#[cfg(feature = "parallel")]
mod parallel;
mod score_axis;
pub use count_axis::CountSurface;
#[cfg(feature = "parallel")]
pub use parallel::SurfaceParallelWorkspace;
pub(crate) use score_axis::score_excess;
pub use score_axis::{score_shape, ScoreRetention, ScoreSurface};

use crate::scheduler_dominance::grow_within;
use ergodis_contract::capacity_selection::MAX_FAMILIES;
use std::alloc::{alloc_zeroed, Layout};

#[derive(Clone, Copy)]
#[repr(C)]
struct Family {
    start: u32,
    end: u32,
}
#[derive(Clone, Copy)]
#[repr(C)]
struct OptionRecord {
    cost: u64,
    a: u32,
    b: u32,
    source: u32,
    padding: [u32; 3],
}
const _: () = assert!(std::mem::size_of::<Family>() == 8 && std::mem::align_of::<Family>() == 4);
const _: () =
    assert!(std::mem::size_of::<OptionRecord>() == 32 && std::mem::align_of::<OptionRecord>() == 8);

/// A specialization can decline without changing the general solver's semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceError {
    Source,
    Shape,
    WorkspaceLimit,
    Unsupported,
    NotBuilt,
    /// A score component's extreme sums do not fit `i64`.
    ScoreRange,
    /// The predicted work exceeds the axis's work ceiling.
    WorkLimit,
    /// The system refused the memory for an admitted table or certificate.
    MemoryRefused,
    /// The caller stopped the work before its end.
    Stopped,
}

/// Admitted table dimensions, reported before any workspace is allocated.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceShape {
    pub cells: usize,
    /// Predicted transitions of a full build.
    pub updates: u64,
    pub workspace_bytes: usize,
    /// Largest dense certificate in bytes, envelope included; zero when the
    /// surface emits none.
    pub certificate_bytes: usize,
}

/// A refused table with the amount it needs and the most allowed, in `unit`.
/// A score range has no single amount, so both are zero.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Excess {
    pub error: SurfaceError,
    pub needed: u64,
    pub limit: u64,
    pub unit: &'static str,
}
impl From<Excess> for SurfaceError {
    fn from(excess: Excess) -> Self {
        excess.error
    }
}

/// Refuse `needed` above `limit`.
fn within(error: SurfaceError, needed: u64, limit: u64, unit: &'static str) -> Result<(), Excess> {
    if needed <= limit {
        return Ok(());
    }
    Err(Excess {
        error,
        needed,
        limit,
        unit,
    })
}

/// The shared workspace ceilings: cells per layer and choice cells over all
/// layers. Returns the choice cell count.
fn choice_cells(cells: usize, layers: usize) -> Result<usize, Excess> {
    let error = SurfaceError::WorkspaceLimit;
    within(error, cells as u64, 2_000_000, "entries for each group")?;
    within(
        error,
        (cells as u64).saturating_mul(layers as u64),
        32_000_000,
        "entries",
    )?;
    Ok(cells * layers)
}

/// Integers for which zero bytes are the value zero.
///
/// # Safety
///
/// Every value whose bytes are all zero must be valid.
unsafe trait ZeroBytes: Copy {}
// SAFETY: every bit pattern of an integer is a value.
unsafe impl ZeroBytes for u8 {}
// SAFETY: as above.
unsafe impl ZeroBytes for u16 {}
// SAFETY: as above.
unsafe impl ZeroBytes for i64 {}

/// A table of `cells` zeros, when the system gives the memory. It asks for
/// zeroed memory, as `vec![0; cells]` does, because new pages are zero already:
/// writing the zeros costs an ordinary selection 0.2 per cent more instructions.
fn zeros<T: ZeroBytes>(cells: usize) -> Result<Box<[T]>, SurfaceError> {
    #[cfg(test)]
    if crate::scheduler_dominance::tests::refuses_growth() {
        return Err(SurfaceError::MemoryRefused);
    }
    let layout = Layout::array::<T>(cells).map_err(|_| SurfaceError::MemoryRefused)?;
    if layout.size() == 0 {
        return Ok(Box::default());
    }
    // SAFETY: the size of `layout` is not zero.
    let start = unsafe { alloc_zeroed(layout) }.cast::<T>();
    if start.is_null() {
        return Err(SurfaceError::MemoryRefused);
    }
    // SAFETY: the global allocator gave `start` for the layout of `cells` values
    // of `T`, which is the layout that the box frees, nothing else holds it, and
    // `ZeroBytes` makes the zeroed values valid.
    Ok(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(start, cells)) })
}

/// An empty list with room for exactly `length` elements.
pub(crate) fn room<T>(length: usize) -> Result<Vec<T>, SurfaceError> {
    let mut list = Vec::new();
    let given = grow_within(&mut list, length, length);
    given.then_some(list).ok_or(SurfaceError::MemoryRefused)
}

/// Immutable source-derived records. No workload-specific constants or answers.
pub struct AllocationSource {
    families: Box<[Family]>,
    options: Box<[OptionRecord]>,
    varying: Box<[usize]>,
    uniform: Box<[(usize, u32)]>,
    dimensions: usize,
}

#[cfg(test)]
mod flat_source_tests;
impl AllocationSource {
    pub fn new(families: &[Vec<Vec<u32>>], dimensions: usize) -> Result<Self, SurfaceError> {
        if dimensions == 0
            || dimensions > 16
            || families.len() > MAX_FAMILIES
            || families
                .iter()
                .any(|f| f.is_empty() || f.len() > 255 || f.iter().any(|o| o.len() != dimensions))
        {
            return Err(SurfaceError::Source);
        }
        Self::from_accessors(
            families.len(),
            dimensions,
            |i| families[i].len(),
            |i, j| &families[i][j],
        )
    }
    /// Construct from family offsets and row-major resource loads without a
    /// temporary nested source. Offsets count options, not scalar load cells.
    pub fn from_flat(
        offsets: &[u32],
        loads: &[u32],
        dimensions: usize,
    ) -> Result<Self, SurfaceError> {
        if dimensions == 0
            || dimensions > 16
            || offsets.is_empty()
            || offsets.len() > MAX_FAMILIES + 1
            || offsets[0] != 0
            || offsets
                .last()
                .and_then(|&n| (n as usize).checked_mul(dimensions))
                != Some(loads.len())
            || offsets
                .windows(2)
                .any(|w| w[1] <= w[0] || w[1] - w[0] > 255)
        {
            return Err(SurfaceError::Source);
        }
        Self::from_accessors(
            offsets.len() - 1,
            dimensions,
            |i| (offsets[i + 1] - offsets[i]) as usize,
            |i, j| {
                let start = (offsets[i] as usize + j) * dimensions;
                &loads[start..start + dimensions]
            },
        )
    }
    fn from_accessors<'a>(
        families: usize,
        dimensions: usize,
        count: impl Fn(usize) -> usize,
        option: impl Fn(usize, usize) -> &'a [u32],
    ) -> Result<Self, SurfaceError> {
        let mut varying = Vec::new();
        let mut uniform = Vec::new();
        for r in 0..dimensions {
            let q = if families == 0 { 0 } else { option(0, 0)[r] };
            if (0..families).all(|i| (0..count(i)).all(|j| option(i, j)[r] == q)) {
                if q > 0 {
                    uniform.push((r, q));
                }
            } else {
                varying.push(r);
            }
        }
        let mut records = Vec::with_capacity(families);
        let mut options = Vec::with_capacity((0..families).map(&count).sum());
        for family in 0..families {
            let start = options.len() as u32;
            for source in 0..count(family) {
                let o = option(family, source);
                options.push(OptionRecord {
                    cost: o.iter().map(|&x| u64::from(x)).sum(),
                    a: varying.first().map_or(0, |&r| o[r]),
                    b: varying.get(1).map_or(0, |&r| o[r]),
                    source: source as u32,
                    padding: [0; 3],
                });
            }
            records.push(Family {
                start,
                end: options.len() as u32,
            });
        }
        Ok(Self {
            families: records.into_boxed_slice(),
            options: options.into_boxed_slice(),
            varying: varying.into_boxed_slice(),
            uniform: uniform.into_boxed_slice(),
            dimensions,
        })
    }
    pub fn jobs(&self) -> usize {
        self.families.len()
    }
    pub fn options(&self) -> usize {
        self.options.len()
    }
    /// Every independent family is required; costs are additive unit resource loads.
    /// The caller supplies presized output. No capacity or subset optimization is implied.
    pub fn independent_minimum(&self, choices: &mut [u32]) -> Result<u64, SurfaceError> {
        if choices.len() != self.jobs() {
            return Err(SurfaceError::Shape);
        }
        let mut total = 0;
        for (family, out) in self.families.iter().zip(choices) {
            let options = &self.options[family.start as usize..family.end as usize];
            let mut best = options[0];
            for &option in &options[1..] {
                if option.cost < best.cost {
                    best = option;
                }
            }
            *out = best.source;
            total += best.cost;
        }
        Ok(total)
    }
    /// Allocate a bounded workspace. This does not build or solve the surface.
    pub fn surface(self, maxima: &[u32]) -> Result<AllocationSurface, SurfaceError> {
        if maxima.len() != self.dimensions {
            return Err(SurfaceError::Shape);
        }
        if self.varying.len() > 2 {
            return Err(SurfaceError::Unsupported);
        }
        let a = self.varying.first().map_or(0, |&r| maxima[r]) as usize;
        let b = self.varying.get(1).map_or(0, |&r| maxima[r]) as usize;
        let width = b.checked_add(1).ok_or(SurfaceError::WorkspaceLimit)?;
        let cells = a
            .checked_add(1)
            .and_then(|x| x.checked_mul(width))
            .ok_or(SurfaceError::WorkspaceLimit)?;
        let choices = choice_cells(cells, self.jobs())?;
        Ok(AllocationSurface {
            source: self,
            maxima: maxima.into(),
            a,
            b,
            width,
            previous: zeros(cells)?,
            next: zeros(cells)?,
            choices: zeros(choices)?,
            built: false,
            transitions: 0,
            completed_jobs: 0,
        })
    }
}
/// Worker-owned presized storage; a borrowed source prevents cross-plan reuse.
pub struct AllocationSurface {
    source: AllocationSource,
    maxima: Box<[u32]>,
    a: usize,
    b: usize,
    width: usize,
    /// Counts of chosen families, at most `MAX_FAMILIES`.
    previous: Box<[u16]>,
    next: Box<[u16]>,
    choices: Box<[u8]>,
    built: bool,
    transitions: u64,
    completed_jobs: usize,
}
impl AllocationSurface {
    pub fn jobs(&self) -> usize {
        self.source.jobs()
    }
    /// Build the full finite-job DP, allocation-free. Include this work in solve time.
    pub fn build(&mut self) {
        self.reset_build();
        self.advance_build(self.jobs());
    }
    /// Reset an existing workspace without allocation. No partial table is queryable.
    pub fn reset_build(&mut self) {
        self.previous.fill(0);
        self.next.fill(0);
        self.choices.fill(0);
        self.transitions = 0;
        self.completed_jobs = 0;
        self.built = false;
    }
    /// Advance whole family layers. Counters are read outside the transition loop.
    /// A layer budget is not a hard-duration deadline; dropping the owner cancels it.
    pub fn advance_build(&mut self, max_jobs: usize) -> bool {
        let cells = self.previous.len();
        let end = self
            .completed_jobs
            .saturating_add(max_jobs)
            .min(self.jobs());
        for job in self.completed_jobs..end {
            let family = &self.source.families[job];
            self.next.copy_from_slice(&self.previous);
            let choices = &mut self.choices[job * cells..(job + 1) * cells];
            for option in &self.source.options[family.start as usize..family.end as usize] {
                let a = option.a as usize;
                let b = option.b as usize;
                if a > self.a || b > self.b {
                    continue;
                }
                let delta = a * self.width + b;
                self.transitions += ((self.a - a + 1) * (self.b - b + 1)) as u64;
                for x in a..=self.a {
                    let base = x * self.width;
                    for y in b..=self.b {
                        let cell = base + y;
                        let value = self.previous[cell - delta] + 1;
                        if value > self.next[cell] {
                            self.next[cell] = value;
                            choices[cell] = (option.source + 1) as u8;
                        }
                    }
                }
            }
            std::mem::swap(&mut self.previous, &mut self.next);
        }
        self.completed_jobs = end;
        self.built = end == self.jobs();
        self.built
    }
    pub fn completed_jobs(&self) -> usize {
        self.completed_jobs
    }
    pub fn transitions(&self) -> u64 {
        self.transitions
    }
    pub fn workspace_bytes(&self) -> usize {
        self.choices.len() + 2 * (self.previous.len() + self.next.len()) + 4 * self.maxima.len()
    }
    /// Return the optimum count and fill source-local option IDs; MAX denotes skipped jobs.
    pub fn query(&self, capacity: &[u32], choices: &mut [u32]) -> Result<u32, SurfaceError> {
        if !self.built {
            return Err(SurfaceError::NotBuilt);
        }
        if capacity.len() != self.source.dimensions
            || choices.len() != self.source.jobs()
            || capacity.iter().zip(self.maxima.iter()).any(|(x, m)| x > m)
        {
            return Err(SurfaceError::Shape);
        }
        choices.fill(u32::MAX);
        let mut cell = self
            .source
            .varying
            .first()
            .map_or(0, |&r| capacity[r] as usize)
            * self.width
            + self
                .source
                .varying
                .get(1)
                .map_or(0, |&r| capacity[r] as usize);
        let mut scheduled = u32::from(self.previous[cell]);
        for &(r, q) in &self.source.uniform {
            scheduled = scheduled.min(capacity[r] / q);
        }
        let mut remaining = scheduled;
        let cells = self.previous.len();
        for (j, out) in choices.iter_mut().enumerate().rev() {
            if remaining == 0 {
                break;
            }
            let choice = self.choices[j * cells + cell];
            if choice != 0 {
                *out = u32::from(choice) - 1;
                remaining -= 1;
                let o = self.source.options[(self.source.families[j].start + *out) as usize];
                cell -= o.a as usize * self.width + o.b as usize;
            }
        }
        debug_assert_eq!(remaining, 0);
        Ok(scheduled)
    }
}

#[cfg(test)]
mod tests;
