//! Independent checking of weighted capacity selection: suffix bounds given as
//! breakpoints are tested on breakpoints only, so the checker allocates nothing
//! and its work is bounded by the certificate's own arrays: layer `j` costs at
//! most 256 choices (no option and up to 255 options) times `P_j + P_(j+1)`
//! breakpoint visits, plus one binary search per lower-ranked witness choice,
//! which is linear in the bytes the caller holds.
use ergodis_contract::capacity_selection::{
    Certificate, Error, Instance, MAX_PRIORITY, NO_OPTION, VERSION,
};
use std::ops::Range;

/// An extended value (scores, then the negated load) widened so that sums of
/// two stored values cannot overflow. Words past the priority count are zero,
/// which leaves the lexicographic order unchanged.
type Value = [i128; MAX_PRIORITY as usize + 1];
const ZERO: Value = [0; MAX_PRIORITY as usize + 1];

/// A claim this checker has proved: the score and load of the canonical
/// optimal witness for `budget`.
#[derive(Debug)]
pub struct Checked<'a> {
    budget: u32,
    score: &'a [i64],
    load: u64,
    witness: &'a [u32],
}
impl<'a> Checked<'a> {
    /// The budget the claim answers; the source identity binds it.
    pub fn budget(&self) -> u32 {
        self.budget
    }
    pub fn score(&self) -> &'a [i64] {
        self.score
    }
    pub fn load(&self) -> u64 {
        self.load
    }
    /// Each family's option index, or `NO_OPTION`.
    pub fn witness(&self) -> &'a [u32] {
        self.witness
    }
}

/// One bound layer: breakpoint capacities, each with `width` values.
struct Layer<'a> {
    times: &'a [u32],
    values: &'a [i64],
    width: usize,
}
impl<'a> Layer<'a> {
    fn new(certificate: &'a Certificate, start: usize, count: u32) -> Self {
        let width = certificate.priority as usize + 1;
        let end = start + count as usize;
        Self {
            times: &certificate.times[start..end],
            values: &certificate.values[start * width..end * width],
            width,
        }
    }
    fn value(&self, breakpoint: usize) -> Value {
        let mut value = ZERO;
        let words = &self.values[breakpoint * self.width..(breakpoint + 1) * self.width];
        for (out, &word) in value.iter_mut().zip(words) {
            *out = word.into();
        }
        value
    }
    /// The bound at `capacity`: the value of the last breakpoint at or below it.
    fn at(&self, capacity: u64) -> Value {
        self.value(self.times.partition_point(|&t| u64::from(t) <= capacity) - 1)
    }
}

fn plus(left: Value, right: Value) -> Value {
    std::array::from_fn(|i| left[i] + right[i])
}

fn extended(instance: &Instance, option: usize) -> Value {
    let mut value = ZERO;
    for (out, &score) in value.iter_mut().zip(instance.score(option)) {
        *out = score.into();
    }
    value[instance.priority() as usize] = -i128::from(instance.load(option));
    value
}

/// "No option", then each option of `options` that fits `budget`, as its load
/// in divisor units and its extended value. The divisor divides every load
/// yielded once the divisor test has passed.
fn choices<'a>(
    instance: &'a Instance,
    options: Range<usize>,
    budget: u32,
    divisor: u32,
) -> impl Iterator<Item = (u64, Value)> + 'a {
    let fitting = options.filter(move |&o| instance.load(o) <= budget);
    std::iter::once((0, ZERO))
        .chain(fitting.map(move |o| (u64::from(instance.load(o) / divisor), extended(instance, o))))
}

/// Check `certificate` against `instance` without the solver: its structure,
/// its binding to the input and budget, the divisor, the suffix-bound
/// inequalities, the witness's value and its canonicality.
pub fn check<'a>(instance: &Instance, certificate: &'a Certificate) -> Result<Checked<'a>, Error> {
    let c = certificate;
    let (k, n) = (instance.priority() as usize, instance.families());
    let points = c.breakpoints as usize;
    if c.version != VERSION
        || c.reserved != 0
        || c.priority as usize != k
        || c.families as usize != n
        || c.score.len() != k
        || c.witness.len() != n
        || c.layers.len() != n + 1
        || c.divisor == 0
        || c.top > c.budget / c.divisor
        || c.layers.contains(&0)
        || c.layers.iter().map(|&p| u64::from(p)).sum::<u64>() != u64::from(c.breakpoints)
        || c.times.len() != points
        || points.checked_mul(k + 1) != Some(c.values.len())
    {
        return Err(Error::Structure);
    }
    let mut start = 0;
    for &count in &c.layers {
        let layer = Layer::new(c, start, count);
        let mut pairs = layer.values.windows(2 * layer.width).step_by(layer.width);
        if layer.times[0] != 0
            || layer.times.windows(2).any(|pair| pair[0] >= pair[1])
            || layer.times[layer.times.len() - 1] > c.top
            || pairs.any(|pair| pair[..layer.width] >= pair[layer.width..])
        {
            return Err(Error::Structure);
        }
        start += count as usize;
    }
    if c.source_id != instance.source_identity(c.budget) {
        return Err(Error::Binding);
    }
    if (0..n)
        .flat_map(|j| instance.options(j))
        .any(|o| instance.load(o) <= c.budget && !instance.load(o).is_multiple_of(c.divisor))
    {
        return Err(Error::Divisor);
    }
    // Layers are non-decreasing, so the final layer is at least zero when its
    // first value is.
    let full = u64::from(c.budget / c.divisor);
    let mut next_start = points - c.layers[n] as usize;
    if Layer::new(c, next_start, c.layers[n]).value(0) < ZERO {
        return Err(Error::Bound);
    }
    // Each bound of layer `j + 1` is constant between its breakpoints and layer
    // `j` is non-decreasing, so every inequality is tested at a breakpoint of
    // layer `j + 1` shifted by the choice's load, up to the query capacity.
    // Every breakpoint lies at or below the top capacity, so a capacity past
    // it reads each layer's last breakpoint.
    for j in (0..n).rev() {
        let here_start = next_start - c.layers[j] as usize;
        let here = Layer::new(c, here_start, c.layers[j]);
        let next = Layer::new(c, next_start, c.layers[j + 1]);
        for (load, value) in choices(instance, instance.options(j), c.budget, c.divisor) {
            let mut cursor = 0;
            for (i, &t) in next.times.iter().enumerate() {
                let target = u64::from(t) + load;
                if target > full {
                    break;
                }
                while cursor + 1 < here.times.len() && u64::from(here.times[cursor + 1]) <= target {
                    cursor += 1;
                }
                if here.value(cursor) < plus(value, next.value(i)) {
                    return Err(Error::Bound);
                }
            }
        }
        next_start = here_start;
    }
    let (mut total, mut load) = (ZERO, 0u64);
    for (j, &choice) in c.witness.iter().enumerate() {
        let options = instance.options(j);
        if choice == NO_OPTION {
            continue;
        }
        if choice as usize >= options.len() {
            return Err(Error::Witness);
        }
        total = plus(total, extended(instance, options.start + choice as usize));
        load += u64::from(instance.load(options.start + choice as usize));
    }
    if load > u64::from(c.budget)
        || load != c.load
        || total != Layer::new(c, 0, c.layers[0]).at(full)
        || c.score
            .iter()
            .zip(&total)
            .any(|(&s, &v)| i128::from(s) != v)
    {
        return Err(Error::Witness);
    }
    // Walk the witness forward with its remaining capacity and value: every
    // lower-ranked choice that fits must fall strictly below that value.
    let (mut capacity, mut rest, mut start) = (full, total, 0);
    for (j, &choice) in c.witness.iter().enumerate() {
        start += c.layers[j] as usize;
        if choice == NO_OPTION {
            continue;
        }
        let next = Layer::new(c, start, c.layers[j + 1]);
        let chosen = instance.options(j).start + choice as usize;
        let lower = instance.options(j).start..chosen;
        for (load, value) in choices(instance, lower, c.budget, c.divisor) {
            if load <= capacity && plus(value, next.at(capacity - load)) >= rest {
                return Err(Error::Canonical);
            }
        }
        let value = extended(instance, chosen);
        rest = std::array::from_fn(|i| rest[i] - value[i]);
        capacity -= u64::from(instance.load(chosen) / c.divisor);
    }
    Ok(Checked {
        budget: c.budget,
        score: &c.score,
        load,
        witness: &c.witness,
    })
}
