//! Weighted score axis: the lexicographically greatest score vector under one
//! capacity, then the smaller load, witnessed by the smallest choice vector.
use super::{choice_cells, within, Excess, Family, SurfaceError, SurfaceShape};
use crate::selection_dense::{payload_bytes, FORMAT, MAX_BYTES};
use ergodis_contract::capacity_selection::{Instance, MAX_PRIORITY, NO_OPTION};
use std::cmp::Reverse;
use std::ops::Range;

/// Word updates of one full build: transitions times the extended width.
const MAX_SCORE_WORDS: u64 = 1 << 32;
/// Every byte a score surface allocates.
const MAX_SCORE_WORKSPACE_BYTES: u64 = 256 << 20;
/// Envelope prefix plus the identifier padded to eight bytes.
const CERTIFICATE_HEADER_BYTES: u64 =
    ergodis_certificate_codec::PREFIX_BYTES as u64 + (FORMAT.len() as u64).next_multiple_of(8);
/// Score components a family can contribute.
const PRIORITIES: usize = MAX_PRIORITY as usize;

/// Which value layers a score surface keeps; fixed at preparation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScoreRetention {
    /// Two rolling layers: answers and witnesses only.
    Witness,
    /// Every suffix-bound layer, for certificate emission.
    Certificate,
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
    slots: usize,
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
    let choices = choice_cells(cells, n)? as u64;
    let (cells64, n64) = (cells as u64, n as u64);
    let slots = match retention {
        ScoreRetention::Witness => 2,
        ScoreRetention::Certificate => n + 1,
    };
    let workspace =
        kept_options * 8 * (1 + width) + 8 * n64 + choices + slots as u64 * cells64 * 8 * width;
    within(
        workspace_limit,
        workspace,
        MAX_SCORE_WORKSPACE_BYTES,
        "bytes",
    )?;
    let certificate = match retention {
        ScoreRetention::Witness => 0,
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
        slots,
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

/// Presized score surface. Layer `j` holds, for each capacity `t` in divisor
/// units, the best extended value of families `j..n`; layer `n` is zero.
pub struct ScoreSurface {
    families: Box<[Family]>,
    options: Box<[ScoreOption]>,
    /// Extended value of each kept option, `priority + 1` words.
    extended: Box<[i64]>,
    /// Layer `j` occupies slot `j % slots`, `top + 1` cells of extended values.
    values: Box<[i64]>,
    /// Per layer and cell, zero for no option or the kept option's rank plus one.
    choices: Box<[u8]>,
    priority: usize,
    slots: usize,
    maximum: u32,
    divisor: u32,
    top: u32,
    completed: usize,
    transitions: u64,
    shape: SurfaceShape,
}

impl ScoreSurface {
    /// Admit through `score_shape`, then allocate. This does not build.
    pub fn new(
        instance: &Instance,
        maximum: u32,
        retention: ScoreRetention,
    ) -> Result<Self, SurfaceError> {
        let admission = admit(instance, maximum, retention)?;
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
        let (cells, slots) = (admission.shape.cells, admission.slots);
        Ok(Self {
            families: families.into_boxed_slice(),
            options: options.into_boxed_slice(),
            extended: extended.into_boxed_slice(),
            values: vec![0; slots * cells * width].into_boxed_slice(),
            choices: vec![0; n * cells].into_boxed_slice(),
            priority: width - 1,
            slots,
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
        self.completed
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
    /// Zero the final layer and the counters without allocating; every other
    /// cell is written before it is read. No partial table is queryable.
    pub fn reset_build(&mut self) {
        let len = (self.top as usize + 1) * (self.priority + 1);
        let at = self.jobs() % self.slots * len;
        self.values[at..at + len].fill(0);
        self.completed = 0;
        self.transitions = 0;
    }
    /// Advance at most `layers` families, last to first; true when built.
    pub fn advance_build(&mut self, layers: usize) -> bool {
        let end = self.completed.saturating_add(layers).min(self.jobs());
        match self.priority {
            1 => self.advance::<2>(end),
            2 => self.advance::<3>(end),
            3 => self.advance::<4>(end),
            _ => self.advance::<5>(end),
        }
        self.completed = end;
        end == self.jobs()
    }
    fn advance<const W: usize>(&mut self, end: usize) {
        let n = self.jobs();
        let cells = self.top as usize + 1;
        let (extended, _) = self.extended.as_chunks::<W>();
        for done in self.completed..end {
            let j = n - 1 - done;
            let layer = |j: usize| j % self.slots * cells * W..(j % self.slots + 1) * cells * W;
            let [next, previous] = self
                .values
                .get_disjoint_mut([layer(j), layer(j + 1)])
                .expect("consecutive layers occupy distinct slots");
            let (next, _) = next.as_chunks_mut::<W>();
            let (previous, _) = previous.as_chunks::<W>();
            let choices = &mut self.choices[j * cells..(j + 1) * cells];
            let family = self.families[j];
            let options = &self.options[family.start as usize..family.end as usize];
            let extended = &extended[family.start as usize..family.end as usize];
            let Some((first, rest)) = options.split_first() else {
                next.copy_from_slice(previous);
                choices.fill(0);
                continue;
            };
            // The first option's pass also writes the no-option baseline.
            let (u, value) = (first.load as usize, &extended[0]);
            let (low, high) = next.split_at_mut(u);
            let (low_choices, high_choices) = choices.split_at_mut(u);
            for ((cell, &base), choice) in low.iter_mut().zip(previous).zip(low_choices) {
                *cell = base;
                *choice = 0;
            }
            let rows = previous[u..].iter().zip(previous);
            for ((cell, (base, from)), choice) in high.iter_mut().zip(rows).zip(high_choices) {
                let candidate = add(value, from);
                (*cell, *choice) = if greater(&candidate, base) {
                    (candidate, 1)
                } else {
                    (*base, 0)
                };
            }
            for (rank, (option, value)) in rest.iter().zip(&extended[1..]).enumerate() {
                let u = option.load as usize;
                let code = rank as u8 + 2;
                for ((cell, from), choice) in
                    next[u..].iter_mut().zip(previous).zip(&mut choices[u..])
                {
                    let candidate = add(value, from);
                    if greater(&candidate, cell) {
                        *cell = candidate;
                        *choice = code;
                    }
                }
            }
            self.transitions += options
                .iter()
                .map(|o| (cells - o.load as usize) as u64)
                .sum::<u64>();
        }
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
        // Only certificate retention reports certificate bytes.
        if self.shape.certificate_bytes == 0 {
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
    /// Layer `layer`'s suffix bounds, `priority + 1` words per capacity.
    pub(crate) fn bounds(&self, layer: usize) -> &[i64] {
        let len = (self.top as usize + 1) * (self.priority + 1);
        &self.values[layer % self.slots * len..][..len]
    }
    /// Write the optimal score and the canonical witness (original option
    /// indices, `NO_OPTION` for none) and return the load.
    pub fn query(
        &self,
        budget: u32,
        score: &mut [i64],
        choices: &mut [u32],
    ) -> Result<u32, SurfaceError> {
        if self.completed != self.jobs() {
            return Err(SurfaceError::NotBuilt);
        }
        if budget > self.maximum || score.len() != self.priority || choices.len() != self.jobs() {
            return Err(SurfaceError::Shape);
        }
        let cells = self.top as usize + 1;
        let width = self.priority + 1;
        let mut t = (budget / self.divisor).min(self.top) as usize;
        let value = &self.values[t * width..(t + 1) * width];
        score.copy_from_slice(&value[..self.priority]);
        for (j, (out, family)) in choices.iter_mut().zip(&self.families).enumerate() {
            let code = self.choices[j * cells + t] as usize;
            *out = if code == 0 {
                NO_OPTION
            } else {
                let option = self.options[family.start as usize + code - 1];
                t -= option.load as usize;
                u32::from(option.source)
            };
        }
        Ok(value[self.priority].unsigned_abs() as u32)
    }
}

#[cfg(test)]
mod tests;
