//! Weighted score axis: the lexicographically greatest score vector under one
//! capacity, then the smaller load, witnessed by the smallest choice vector.
use super::{choice_cells, room, within, zeros, Excess, Family, SurfaceError, SurfaceShape};
use crate::selection_dense::{payload_bytes, FORMAT, MAX_BYTES};
use ergodis_contract::capacity_selection::{Error, Instance, MAX_PRIORITY, NO_OPTION};
use ergodis_verify::capacity_selection::{Checked, Claim, RowCheck};
use std::cmp::Reverse;
use std::ops::Range;

/// Word updates of one full build: transitions times the extended width.
const MAX_SCORE_WORDS: u64 = 1 << 34;
/// Every byte a score surface allocates.
const MAX_SCORE_WORKSPACE_BYTES: u64 = 256 << 20;
/// Envelope prefix plus the identifier padded to eight bytes.
const CERTIFICATE_HEADER_BYTES: u64 =
    ergodis_certificate_codec::PREFIX_BYTES as u64 + (FORMAT.len() as u64).next_multiple_of(8);
/// Score components a family can contribute.
const PRIORITIES: usize = MAX_PRIORITY as usize;
/// The number of completed families while layers are written: more than any
/// table has, so that a panic there leaves a table that answers nothing.
const TORN: usize = usize::MAX;

/// Which value layers a score surface keeps; fixed at preparation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ScoreRetention {
    /// Two rolling layers: answers and witnesses only.
    Witness,
    /// Every suffix-bound layer, for certificate emission.
    Certificate,
    /// Answers and witnesses of a table past the entry limits of the others:
    /// evenly spaced layers, from which `ScoreSurface::answers` builds the
    /// choices again, or the table of `Witness` where that is smaller.
    /// `ScoreSurface::query` refuses either.
    Checkpoints,
}

/// Where the rows of a surface lie.
#[derive(Clone, Copy)]
struct Layout {
    families: usize,
    /// Consecutive families whose choices are kept at one time.
    segment: usize,
    /// Slots of the layers kept throughout, one at the start of each segment
    /// and the final one; zero when every choice is kept.
    marks: usize,
    /// Slots of all layers. Those past `marks` are taken in turn.
    slots: usize,
}

impl Layout {
    fn whole(families: usize, slots: usize) -> Self {
        Self {
            families,
            segment: families,
            marks: 0,
            slots,
        }
    }
    fn checkpoints(families: usize, segment: usize) -> Self {
        let marks = families.div_ceil(segment) + 1;
        Self {
            families,
            segment,
            marks,
            slots: marks + 2,
        }
    }
    fn slot(self, layer: usize) -> usize {
        if self.marks > 0 && (layer == self.families || layer.is_multiple_of(self.segment)) {
            layer.div_ceil(self.segment)
        } else {
            self.marks + layer % (self.slots - self.marks)
        }
    }
    /// Bytes of the layers and choices at one capacity.
    fn cell_bytes(self, width: u64) -> u64 {
        self.slots as u64 * 8 * width + self.segment as u64
    }
}

/// A kept option: its load divided by the divisor and its index in its family.
#[derive(Clone, Copy)]
#[repr(C)]
struct ScoreOption {
    load: u32,
    source: u8,
    padding: [u8; 3],
}
const _: () =
    assert!(std::mem::size_of::<ScoreOption>() == 8 && std::mem::align_of::<ScoreOption>() == 4);

struct Admission {
    shape: SurfaceShape,
    divisor: u32,
    top: u32,
    kept: usize,
    retention: ScoreRetention,
    layout: Layout,
}

/// Whether option `o` of the family `options` enters the table. Inert options
/// (load above `maximum`), options whose extended value (scores, then the
/// negated load) is at most zero, and dominated options never appear in a
/// canonical witness. A dominator has no greater load and either comes
/// earlier with a no worse score or has a strictly greater extended value.
fn kept(instance: &Instance, options: Range<usize>, o: usize, maximum: u32) -> bool {
    let (score, load) = (instance.score(o), instance.load(o));
    load <= maximum
        && score.iter().find(|&&s| s != 0).is_some_and(|&s| s > 0)
        && !options.into_iter().any(|p| {
            let other = instance.score(p);
            instance.load(p) <= load
                && ((p < o && other >= score)
                    || (other, Reverse(instance.load(p))) > (score, Reverse(load)))
        })
}

fn admit(
    instance: &Instance,
    maximum: u32,
    retention: ScoreRetention,
) -> Result<Admission, Excess> {
    let range = Excess {
        error: SurfaceError::ScoreRange,
        needed: 0,
        limit: 0,
        unit: "",
    };
    let workspace_limit = SurfaceError::WorkspaceLimit;
    let n = instance.families();
    let k = instance.priority() as usize;
    // Every sum the build or a query forms adds at most one score per family,
    // so it lies between these extremes and the loops need no overflow checks.
    let (mut high, mut low) = ([0i64; PRIORITIES], [0i64; PRIORITIES]);
    let mut divisor = 0;
    // Kept options, and the sums of their loads and of each family's widest
    // kept load, in original units; the divisor divides every term.
    let (mut kept_options, mut loads, mut span) = (0u64, 0u64, 0u64);
    for j in 0..n {
        let (mut most, mut least) = ([0i64; PRIORITIES], [0i64; PRIORITIES]);
        let mut widest = 0;
        for o in instance.options(j) {
            let load = instance.load(o);
            if load <= maximum {
                divisor = num_integer::gcd(divisor, load);
                for (r, &s) in instance.score(o).iter().enumerate() {
                    most[r] = most[r].max(s);
                    least[r] = least[r].min(s);
                }
            }
            if kept(instance, instance.options(j), o, maximum) {
                kept_options += 1;
                loads += u64::from(load);
                widest = widest.max(load);
            }
        }
        span += u64::from(widest);
        for r in 0..k {
            high[r] = high[r].checked_add(most[r]).ok_or(range)?;
            low[r] = low[r].checked_add(least[r]).ok_or(range)?;
        }
    }
    let divisor = divisor.max(1);
    let top = (span / u64::from(divisor)).min(u64::from(maximum / divisor)) as u32;
    let width = k as u64 + 1;
    let transitions = kept_options * (u64::from(top) + 1) - loads / u64::from(divisor);
    within(
        SurfaceError::WorkLimit,
        transitions,
        MAX_SCORE_WORDS / width,
        "updates",
    )?;
    let cells = (top as usize).saturating_add(1);
    let (cells64, n64) = (u64::from(top) + 1, n as u64);
    let layout = match retention {
        ScoreRetention::Witness => Layout::whole(n, 2),
        ScoreRetention::Certificate => Layout::whole(n, n + 1),
        ScoreRetention::Checkpoints => {
            // About the length that takes the fewest bytes.
            let segment = (8 * width * n64).isqrt().clamp(1, n64.max(1));
            let checkpoints = Layout::checkpoints(n, segment as usize);
            std::cmp::min_by_key(Layout::whole(n, 2), checkpoints, |layout| {
                layout.cell_bytes(width)
            })
        }
    };
    if retention != ScoreRetention::Checkpoints {
        choice_cells(cells, n)?;
    }
    let workspace = kept_options * 8 * (1 + width) + 8 * n64 + cells64 * layout.cell_bytes(width);
    within(
        workspace_limit,
        workspace,
        MAX_SCORE_WORKSPACE_BYTES,
        "bytes",
    )?;
    let certificate = match retention {
        ScoreRetention::Witness | ScoreRetention::Checkpoints => 0,
        ScoreRetention::Certificate => {
            let payload = payload_bytes(k as u64, n64, (n64 + 1) * cells64);
            within(workspace_limit, payload, MAX_BYTES, "bytes")?;
            CERTIFICATE_HEADER_BYTES + payload
        }
    };
    Ok(Admission {
        shape: SurfaceShape {
            cells,
            updates: transitions,
            workspace_bytes: workspace as usize,
            certificate_bytes: certificate as usize,
        },
        divisor,
        top,
        kept: kept_options as usize,
        retention,
        layout,
    })
}

/// Admit `instance` for budgets up to `maximum` without allocating: refuses
/// `ScoreRange`, `WorkLimit` or `WorkspaceLimit`, otherwise reports the table.
pub fn score_shape(
    instance: &Instance,
    maximum: u32,
    retention: ScoreRetention,
) -> Result<SurfaceShape, SurfaceError> {
    Ok(admit(instance, maximum, retention)?.shape)
}

/// Why `score_shape` refuses, with the amounts.
pub(crate) fn score_excess(
    instance: &Instance,
    maximum: u32,
    retention: ScoreRetention,
) -> Option<Excess> {
    admit(instance, maximum, retention).err()
}

#[inline(always)]
fn greater<const W: usize>(left: &[i64; W], right: &[i64; W]) -> bool {
    for i in 0..W {
        if left[i] != right[i] {
            return left[i] > right[i];
        }
    }
    false
}

#[inline(always)]
fn add<const W: usize>(left: &[i64; W], right: &[i64; W]) -> [i64; W] {
    std::array::from_fn(|i| left[i] + right[i])
}

/// Write the better of `base`, no option, and the family's first option, which
/// adds `value` to `from`.
///
/// The passes over one layer are functions of their own, called once for each
/// option: their loops then keep every pointer in a register.
#[inline(never)]
fn first_option<const W: usize>(
    next: &mut [[i64; W]],
    choices: &mut [u8],
    base: &[[i64; W]],
    from: &[[i64; W]],
    value: [i64; W],
) {
    let rows = base.iter().zip(from);
    for ((cell, (base, from)), choice) in next.iter_mut().zip(rows).zip(choices) {
        let candidate = add(&value, from);
        (*cell, *choice) = if greater(&candidate, base) {
            (candidate, 1)
        } else {
            (*base, 0)
        };
    }
}

/// Replace each cell by a later option, which adds `value` to `from`, where
/// that is strictly better, and its choice by `code`.
#[inline(never)]
fn later_option<const W: usize>(
    next: &mut [[i64; W]],
    choices: &mut [u8],
    from: &[[i64; W]],
    value: [i64; W],
    code: u8,
) {
    for ((cell, from), choice) in next.iter_mut().zip(from).zip(choices) {
        let candidate = add(&value, from);
        if greater(&candidate, cell) {
            *cell = candidate;
            *choice = code;
        }
    }
}

/// Presized score surface. Layer `j` holds, for each capacity `t` in divisor
/// units, the best extended value of families `j..n`; layer `n` is zero.
pub struct ScoreSurface {
    families: Box<[Family]>,
    options: Box<[ScoreOption]>,
    /// Extended value of each kept option, `priority + 1` words.
    extended: Box<[i64]>,
    /// Layer `j` occupies slot `layout.slot(j)`, `top + 1` cells of extended
    /// values.
    values: Box<[i64]>,
    /// Per family of a segment and cell, zero for no option or the kept
    /// option's rank plus one.
    choices: Box<[u8]>,
    priority: usize,
    retention: ScoreRetention,
    layout: Layout,
    maximum: u32,
    divisor: u32,
    top: u32,
    /// How many families are built, last to first, or `TORN`.
    completed: usize,
    transitions: u64,
    shape: SurfaceShape,
}

impl ScoreSurface {
    /// Admit through `score_shape`, then allocate, or refuse `MemoryRefused`
    /// when the system does not give the memory. This does not build.
    pub fn new(
        instance: &Instance,
        maximum: u32,
        retention: ScoreRetention,
    ) -> Result<Self, SurfaceError> {
        Self::allocate(instance, maximum, admit(instance, maximum, retention)?)
    }
    fn allocate(
        instance: &Instance,
        maximum: u32,
        admission: Admission,
    ) -> Result<Self, SurfaceError> {
        let n = instance.families();
        let width = instance.priority() as usize + 1;
        let mut families = Vec::with_capacity(n);
        let mut options = Vec::with_capacity(admission.kept);
        let mut extended = Vec::with_capacity(admission.kept * width);
        for j in 0..n {
            let range = instance.options(j);
            let start = options.len() as u32;
            for o in range.clone() {
                if kept(instance, range.clone(), o, maximum) {
                    options.push(ScoreOption {
                        load: instance.load(o) / admission.divisor,
                        source: (o - range.start) as u8,
                        padding: [0; 3],
                    });
                    extended.extend_from_slice(instance.score(o));
                    extended.push(-i64::from(instance.load(o)));
                }
            }
            families.push(Family {
                start,
                end: options.len() as u32,
            });
        }
        let (cells, layout) = (admission.shape.cells, admission.layout);
        Ok(Self {
            families: families.into_boxed_slice(),
            options: options.into_boxed_slice(),
            extended: extended.into_boxed_slice(),
            values: zeros(layout.slots * cells * width)?,
            choices: zeros(layout.segment * cells)?,
            priority: width - 1,
            retention: admission.retention,
            layout,
            maximum,
            divisor: admission.divisor,
            top: admission.top,
            completed: 0,
            transitions: 0,
            shape: admission.shape,
        })
    }
    pub fn jobs(&self) -> usize {
        self.families.len()
    }
    pub fn completed_jobs(&self) -> usize {
        match self.completed {
            TORN => 0,
            completed => completed,
        }
    }
    pub fn transitions(&self) -> u64 {
        self.transitions
    }
    pub fn shape(&self) -> SurfaceShape {
        self.shape
    }
    pub fn build(&mut self) {
        self.reset_build();
        self.advance_build(self.jobs());
    }
    /// `build`, which asks `proceed` before each slice of the work whether to go
    /// on, with the number of cells to come: one option at each capacity of one
    /// family. When it says no, this refuses `Stopped` and leaves the table as
    /// `reset_build` does.
    pub fn build_while(
        &mut self,
        mut proceed: impl FnMut(u64) -> bool,
    ) -> Result<(), SurfaceError> {
        self.reset_build();
        self.advance(self.jobs(), &mut proceed)
    }
    /// Zero the final layer and the counters without allocating; every other
    /// cell is written before it is read. No partial table is queryable.
    pub fn reset_build(&mut self) {
        let len = (self.top as usize + 1) * (self.priority + 1);
        let at = self.layout.slot(self.jobs()) * len;
        self.values[at..at + len].fill(0);
        self.completed = 0;
        self.transitions = 0;
    }
    /// Advance at most `layers` families, last to first; true when built. After
    /// a panic of a `proceed` nothing is built until `reset_build`.
    pub fn advance_build(&mut self, layers: usize) -> bool {
        let advanced = self.advance(layers, &mut |_| true);
        advanced.is_ok() && self.completed == self.jobs()
    }
    fn advance(
        &mut self,
        layers: usize,
        proceed: &mut impl FnMut(u64) -> bool,
    ) -> Result<(), SurfaceError> {
        let n = self.jobs();
        if self.completed > n {
            return Err(SurfaceError::NotBuilt);
        }
        let end = self.completed.saturating_add(layers).min(n);
        self.transitions += self.fill(n - end..n - self.completed, 0, self.top, proceed)?;
        self.completed = end;
        Ok(())
    }
    /// Build the layers and choices of `families`, last to first, from the
    /// layer after them: the first of them at the capacities `low..=high`, and
    /// each later one also as far below as the options before it can lead.
    /// Returns the cells updated. When `proceed` stops it, a kept layer may be
    /// half written, so the whole table then counts as not built.
    fn fill(
        &mut self,
        families: Range<usize>,
        low: u32,
        high: u32,
        proceed: &mut impl FnMut(u64) -> bool,
    ) -> Result<u64, SurfaceError> {
        let completed = std::mem::replace(&mut self.completed, TORN);
        let updates = match self.priority {
            1 => self.fill_layers::<2>(families, low, high, proceed),
            2 => self.fill_layers::<3>(families, low, high, proceed),
            3 => self.fill_layers::<4>(families, low, high, proceed),
            _ => self.fill_layers::<5>(families, low, high, proceed),
        };
        match updates {
            Some(_) => self.completed = completed,
            None => self.reset_build(),
        }
        updates.ok_or(SurfaceError::Stopped)
    }
    fn fill_layers<const W: usize>(
        &mut self,
        families: Range<usize>,
        low: u32,
        high: u32,
        proceed: &mut impl FnMut(u64) -> bool,
    ) -> Option<u64> {
        let cells = self.top as usize + 1;
        let (extended, _) = self.extended.as_chunks::<W>();
        let range = |family: Family| family.start as usize..family.end as usize;
        let widest = |family: Family| {
            let options = self.options[range(family)].iter();
            options
                .map(|option| u64::from(option.load))
                .max()
                .unwrap_or(0)
        };
        // How far below `low` the families before a layer can lead.
        let mut reach: u64 = self.families[families.clone()]
            .iter()
            .map(|&f| widest(f))
            .sum();
        let first = |reach: u64| u64::from(low).saturating_sub(reach) as usize;
        let mut updates = 0;
        for j in families.rev() {
            let family = self.families[j];
            let below = first(reach);
            reach -= widest(family);
            // `lead` cells of the previous layer lie below the next one's first.
            let lead = first(reach) - below;
            let layer = |j: usize, first: usize| {
                let at = self.layout.slot(j) * cells;
                (at + first) * W..(at + high as usize + 1) * W
            };
            let [next, previous] = self
                .values
                .get_disjoint_mut([layer(j, below + lead), layer(j + 1, below)])
                .expect("consecutive layers occupy distinct slots");
            let (next, _) = next.as_chunks_mut::<W>();
            let (previous, _) = previous.as_chunks::<W>();
            let at = j % self.layout.segment * cells;
            let choices = &mut self.choices[at + below + lead..at + high as usize + 1];
            let options = &self.options[range(family)];
            let extended = &extended[range(family)];
            // The cells an option does not fit, and the layer it adds to.
            let width = next.len();
            let skip = |load: u32| (load as usize).saturating_sub(lead).min(width);
            let origin = |load: u32| &previous[lead.saturating_sub(load as usize)..];
            if !proceed(width as u64) {
                return None;
            }
            let Some((first, rest)) = options.split_first() else {
                next.copy_from_slice(&previous[lead..]);
                choices.fill(0);
                continue;
            };
            let base = &previous[lead..];
            let u = skip(first.load);
            let (unfit, fit) = next.split_at_mut(u);
            let (unfit_choices, fit_choices) = choices.split_at_mut(u);
            for ((cell, &base), choice) in unfit.iter_mut().zip(base).zip(unfit_choices) {
                *cell = base;
                *choice = 0;
            }
            let from = origin(first.load);
            first_option(fit, fit_choices, &base[u..], from, extended[0]);
            for (rank, (option, value)) in rest.iter().zip(&extended[1..]).enumerate() {
                if !proceed(width as u64) {
                    return None;
                }
                let u = skip(option.load);
                let (fit, choices) = (&mut next[u..], &mut choices[u..]);
                later_option(fit, choices, origin(option.load), *value, rank as u8 + 2);
            }
            updates += options
                .iter()
                .map(|o| (width - skip(o.load)) as u64)
                .sum::<u64>();
        }
        Some(updates)
    }
    /// The divisor and the top capacity `min(budget / divisor, top)` of
    /// `budget`'s certificate. Refuses a partial build (`NotBuilt`), witness
    /// retention (`Unsupported`), and a budget above the maximum or an input of
    /// another shape (`Shape`).
    pub(crate) fn certificate_top(
        &self,
        instance: &Instance,
        budget: u32,
    ) -> Result<(u32, u32), SurfaceError> {
        if self.completed != self.jobs() {
            return Err(SurfaceError::NotBuilt);
        }
        if self.retention != ScoreRetention::Certificate {
            return Err(SurfaceError::Unsupported);
        }
        if budget > self.maximum
            || instance.families() != self.jobs()
            || instance.priority() as usize != self.priority
        {
            return Err(SurfaceError::Shape);
        }
        Ok((self.divisor, (budget / self.divisor).min(self.top)))
    }
    /// Layer `layer`'s breakpoints up to the capacity `top`: each capacity
    /// whose bound differs from the one below it, with that bound. The layer
    /// must be one that is kept or the last one built.
    pub(crate) fn breakpoints(
        &self,
        layer: usize,
        top: u32,
    ) -> impl Iterator<Item = (u32, &[i64])> {
        let width = self.priority + 1;
        let at = self.layout.slot(layer) * (self.top as usize + 1) * width;
        let rows = &self.values[at..][..(top as usize + 1) * width];
        let mut before: &[i64] = &[];
        (0..)
            .zip(rows.chunks_exact(width))
            .filter(move |&(_, bound)| {
                // Compared word by word: a comparison of slices of this unknown but
                // small length would call the C library for each capacity.
                let rises = before.is_empty() || bound.iter().zip(before).any(|(a, b)| a != b);
                before = bound;
                rises
            })
    }
    /// The first capacity of `budget`'s walk through the families, in divisor
    /// units. Refuses a partial build and a budget above the maximum.
    fn capacity(&self, budget: u32) -> Result<u32, SurfaceError> {
        if self.completed != self.jobs() {
            return Err(SurfaceError::NotBuilt);
        }
        if budget > self.maximum {
            return Err(SurfaceError::Shape);
        }
        Ok((budget / self.divisor).min(self.top))
    }
    /// The first layer's extended value at `capacity`.
    fn value(&self, capacity: u32) -> &[i64] {
        let width = self.priority + 1;
        &self.values[capacity as usize * width..][..width]
    }
    /// The load of the answer at `budget`.
    pub(crate) fn load(&self, budget: u32) -> Result<u32, SurfaceError> {
        let value = self.value(self.capacity(budget)?);
        Ok(value[self.priority].unsigned_abs() as u32)
    }
    /// Write the choices of `families`, whose rows are in place, from the
    /// capacity `t` before them, and return the capacity after them.
    fn walk(&self, families: Range<usize>, t: u32, choices: &mut [u32]) -> u32 {
        let cells = self.top as usize + 1;
        let mut t = t as usize;
        let families = choices.iter_mut().zip(&self.families[families]);
        for (row, (out, family)) in families.enumerate() {
            let code = self.choices[row * cells + t] as usize;
            *out = if code == 0 {
                NO_OPTION
            } else {
                let option = self.options[family.start as usize + code - 1];
                t -= option.load as usize;
                u32::from(option.source)
            };
        }
        t as u32
    }
    /// Write the optimal score and the canonical witness (original option
    /// indices, `NO_OPTION` for none) and return the load. Refuses
    /// `Unsupported` for a surface of `ScoreRetention::Checkpoints`, whatever
    /// its size; see `answers`.
    pub fn query(
        &self,
        budget: u32,
        score: &mut [i64],
        choices: &mut [u32],
    ) -> Result<u32, SurfaceError> {
        let t = self.capacity(budget)?;
        if self.retention == ScoreRetention::Checkpoints {
            return Err(SurfaceError::Unsupported);
        }
        if score.len() != self.priority || choices.len() != self.jobs() {
            return Err(SurfaceError::Shape);
        }
        score.copy_from_slice(&self.value(t)[..self.priority]);
        self.walk(0..self.jobs(), t, choices);
        self.load(budget)
    }
    /// The answers of `query` at each of `budgets`, for a surface of any
    /// retention: a load for each budget, and a row of scores and of choices.
    /// A surface that keeps only checkpoints builds the choices again, once
    /// for all budgets. Returns the cells updated for that, at most as many as
    /// the build updated.
    ///
    /// `proceed` is asked as by `build_while`. After `Stopped` the buffers hold
    /// no answers, and the table must be built again.
    pub fn answers(
        &mut self,
        budgets: &[u32],
        scores: &mut [i64],
        loads: &mut [u32],
        choices: &mut [u32],
        mut proceed: impl FnMut(u64) -> bool,
    ) -> Result<u64, SurfaceError> {
        let (n, count) = (self.jobs(), budgets.len());
        if loads.len() != count
            || scores.len() != count * self.priority
            || choices.len() != count * n
        {
            return Err(SurfaceError::Shape);
        }
        // Until the end `loads` holds the capacity that each walk has left.
        for ((t, score), &budget) in loads
            .iter_mut()
            .zip(scores.chunks_exact_mut(self.priority))
            .zip(budgets)
        {
            *t = self.capacity(budget)?;
            score.copy_from_slice(&self.value(*t)[..self.priority]);
        }
        let mut repeated = 0;
        for start in (0..n).step_by(self.layout.segment.max(1)) {
            let families = start..(start + self.layout.segment).min(n);
            if self.layout.marks > 0 {
                // Overwrites what this segment must build before it reads it,
                // so that a read of a stale row gives a wrong answer in tests.
                #[cfg(test)]
                self.poison();
                let low = loads.iter().copied().min().unwrap_or(0);
                let high = loads.iter().copied().max().unwrap_or(0);
                repeated += self.fill(families.clone(), low, high, &mut proceed)?;
            }
            for (t, choices) in loads.iter_mut().zip(choices.chunks_exact_mut(n)) {
                *t = self.walk(families.clone(), *t, &mut choices[families.clone()]);
            }
        }
        for (load, &budget) in loads.iter_mut().zip(budgets) {
            *load = self.load(budget)?;
        }
        Ok(repeated)
    }

    /// Have the verifier check `claims`, such as the results of `answers`,
    /// against the bounds of every layer. This builds the table a second time,
    /// so that no more layers are kept than the retention keeps: each layer
    /// goes to the verifier as it is made. Beside the surface it allocates two
    /// layers of `12 + 8 * priority` bytes for each capacity, one of them the
    /// verifier's own copy, or refuses `Memory`. After an accepted proof the
    /// surface answers as before; after a refusal, build it again. `instance`
    /// must be the one that the surface was prepared from; another one's claims
    /// are refused, or are right.
    ///
    /// `proceed` is asked as by `build_while` and `RowCheck::layer`, and before
    /// each layer is read. It is not asked after the last comparison, so a
    /// proof that is complete is never `Stopped`.
    pub fn prove<'a>(
        &mut self,
        instance: &'a Instance<'a>,
        claims: &[Claim<'a>],
        mut proceed: impl FnMut(u64) -> bool,
    ) -> Result<Vec<Checked<'a>>, Error> {
        let points = self.top as usize + 1;
        let mut times = room(points).map_err(|_| Error::Memory)?;
        let mut values = room(points * (self.priority + 1)).map_err(|_| Error::Memory)?;
        let mut check = RowCheck::new(instance, self.maximum, self.divisor, self.top, claims)?;
        self.reset_build();
        for layer in (0..=self.jobs()).rev() {
            // The final layer is there before any family is built.
            if layer < self.jobs() {
                let built = self.advance(1, &mut proceed);
                built.map_err(|_| Error::Stopped)?;
            }
            if !proceed(points as u64) {
                return Err(Error::Stopped);
            }
            times.clear();
            values.clear();
            for (t, bound) in self.breakpoints(layer, self.top) {
                times.push(t);
                values.extend(bound.iter().copied());
            }
            check.layer(&times, &values, &mut proceed)?;
        }
        check.finish()
    }
}

#[cfg(test)]
mod tests;
