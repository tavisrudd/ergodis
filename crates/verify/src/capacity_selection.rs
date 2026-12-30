//! Independent checking of weighted capacity selection: suffix bounds given as
//! breakpoints are tested on breakpoints only, so the work is bounded by the
//! bounds' own arrays: layer `j` costs at most 256 choices (no option and up to
//! 255 options) times `P_j + P_(j+1)` breakpoint visits, plus one binary search
//! per lower-ranked witness choice, which is linear in the bytes given. The
//! bounds are tested once; each further answer against them costs only its
//! witness and those searches.
//!
//! `check` takes a whole certificate and allocates nothing. `RowCheck` takes
//! the same layers one at a time and keeps a copy of one, so that bounds too
//! large to hold can be checked while they are made. Both make the same tests.
use ergodis_contract::capacity_selection::{
    Certificate, Error, Instance, MAX_PRIORITY, NO_OPTION, VERSION,
};
use std::ops::{Add, Range};

/// An extended value: scores, then the negated load. Words past the priority
/// count are zero, which leaves the lexicographic order unchanged.
type Words = [i64; MAX_PRIORITY as usize + 1];
/// An extended value widened so that sums over all families cannot overflow.
type Value = [i128; MAX_PRIORITY as usize + 1];
const ZERO: Value = [0; MAX_PRIORITY as usize + 1];

/// Most breakpoints compared between two questions whether to go on.
const SLICE: usize = 1 << 16;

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
    /// The budget the claim answers. `check` answers the certificate's own
    /// budget, `CheckedBounds::check_answer` and `RowCheck` the one given.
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
    /// Whether the breakpoints start at capacity 0, reach at most `top` and
    /// rise in capacity and value.
    fn rises(&self, top: u32) -> bool {
        let mut pairs = self.values.windows(2 * self.width).step_by(self.width);
        self.times[0] == 0
            && self.times.windows(2).all(|pair| pair[0] < pair[1])
            && self.times[self.times.len() - 1] <= top
            && pairs.all(|pair| pair[..self.width] < pair[self.width..])
    }
}

fn plus(left: Value, right: Words) -> Value {
    std::array::from_fn(|i| left[i] + i128::from(right[i]))
}

fn extended(instance: &Instance, option: usize) -> Words {
    let mut value = Words::default();
    for (out, &score) in value.iter_mut().zip(instance.score(option)) {
        *out = score;
    }
    value[instance.priority() as usize] = -i64::from(instance.load(option));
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
) -> impl Iterator<Item = (u64, Words)> + 'a {
    let fitting = options.filter(move |&o| instance.load(o) <= budget);
    std::iter::once((0, Words::default()))
        .chain(fitting.map(move |o| (u64::from(instance.load(o) / divisor), extended(instance, o))))
}

/// Whether `divisor` divides every load that fits `budget`.
fn divides(instance: &Instance, budget: u32, divisor: u32) -> bool {
    (0..instance.families())
        .flat_map(|j| instance.options(j))
        .all(|o| instance.load(o) > budget || instance.load(o).is_multiple_of(divisor))
}

/// Whether the sum of any two of `words` fits 64 bits: each is at least -2^62
/// and less than 2^62.
fn add_in_64_bits(words: &[i64]) -> bool {
    const HALF: i64 = 1 << 62;
    // Moved up by 2^62, exactly the other words are negative.
    let moved = words.iter().map(|word| word.wrapping_add(HALF));
    moved.fold(0, |bits, word| bits | word) >= 0
}

/// Refuse `Bound` unless the bounds `here` of the layer at `family` cover each
/// choice of the family on top of the bounds `next` of the layer after it.
/// Asks `proceed` before each slice of comparisons, with the most that it has,
/// and refuses `Stopped` when it says no.
fn covers(
    instance: &Instance,
    family: usize,
    budget: u32,
    divisor: u32,
    here: &Layer,
    next: &Layer,
    proceed: &mut impl FnMut(u64) -> bool,
) -> Result<(), Error> {
    let full = u64::from(budget / divisor);
    let small = add_in_64_bits(next.values);
    for choice in choices(instance, instance.options(family), budget, divisor) {
        // The only sums are of a word of the choice and one of `next`.
        let narrow = small && add_in_64_bits(&choice.1);
        match (narrow, next.width) {
            (true, 2) => covers_choice::<i64, 2>(choice, full, here, next, proceed),
            (true, 3) => covers_choice::<i64, 3>(choice, full, here, next, proceed),
            (true, 4) => covers_choice::<i64, 4>(choice, full, here, next, proceed),
            (true, _) => covers_choice::<i64, 5>(choice, full, here, next, proceed),
            (false, 2) => covers_choice::<i128, 2>(choice, full, here, next, proceed),
            (false, 3) => covers_choice::<i128, 3>(choice, full, here, next, proceed),
            (false, 4) => covers_choice::<i128, 4>(choice, full, here, next, proceed),
            (false, _) => covers_choice::<i128, 5>(choice, full, here, next, proceed),
        }?;
    }
    Ok(())
}

/// `covers` for one choice, a load in divisor units and its extended value,
/// with sums in `T`, which must hold the sum of any word of the choice and any
/// of `next`. `W` is the width of both layers.
///
/// Each bound of `next` is constant between its breakpoints and `here` is
/// non-decreasing, so every inequality is tested at a breakpoint of `next`
/// shifted by the choice's load, up to the query capacity. Every breakpoint
/// lies at or below the top capacity, so a capacity past it reads each layer's
/// last breakpoint.
///
/// A function of its own, called once for each choice, so that its loop keeps
/// what it needs in registers.
#[inline(never)]
fn covers_choice<T: Copy + Ord + From<i64> + Add<Output = T>, const W: usize>(
    (load, value): (u64, Words),
    full: u64,
    here: &Layer,
    next: &Layer,
    proceed: &mut impl FnMut(u64) -> bool,
) -> Result<(), Error> {
    let value: [T; W] = std::array::from_fn(|r| value[r].into());
    let (bounds, _) = here.values.as_chunks::<W>();
    let (rest, _) = next.values.as_chunks::<W>();
    // The breakpoint of `here` that holds, and the capacity of the one after.
    let after = |cursor: usize| here.times.get(cursor + 1).map_or(u64::MAX, |&t| t.into());
    let (mut cursor, mut end) = (0, after(0));
    let slices = next.times.chunks(SLICE).zip(rest.chunks(SLICE));
    for (times, rest) in slices {
        if !proceed(times.len() as u64) {
            return Err(Error::Stopped);
        }
        for (&t, rest) in times.iter().zip(rest) {
            let target = u64::from(t) + load;
            if target > full {
                return Ok(());
            }
            while end <= target {
                cursor += 1;
                end = after(cursor);
            }
            let bound = &bounds[cursor];
            for r in 0..W {
                let (bound, needed) = (T::from(bound[r]), value[r] + rest[r].into());
                if bound < needed {
                    return Err(Error::Bound);
                }
                if bound > needed {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// An answer to check: `witness`, with its `score` and `load`, as the
/// canonical optimum at `budget`.
#[derive(Clone, Copy, Debug)]
pub struct Claim<'a> {
    pub budget: u32,
    pub score: &'a [i64],
    pub load: u64,
    pub witness: &'a [u32],
}

impl<'a> Claim<'a> {
    /// The witness's extended value, once the witness is a selection within
    /// the budget with the claimed score and load.
    fn value(&self, instance: &Instance) -> Result<Value, Error> {
        let (score, witness) = (self.score, self.witness);
        if score.len() != instance.priority() as usize || witness.len() != instance.families() {
            return Err(Error::Structure);
        }
        let (mut total, mut spent) = (ZERO, 0u64);
        for (j, &choice) in witness.iter().enumerate() {
            let options = instance.options(j);
            if choice == NO_OPTION {
                continue;
            }
            if choice as usize >= options.len() {
                return Err(Error::Witness);
            }
            total = plus(total, extended(instance, options.start + choice as usize));
            spent += u64::from(instance.load(options.start + choice as usize));
        }
        if spent > u64::from(self.budget)
            || spent != self.load
            || score.iter().zip(&total).any(|(&s, &v)| i128::from(s) != v)
        {
            return Err(Error::Witness);
        }
        Ok(total)
    }
    /// Whether a choice of `family` that ranks below option `chosen` does as
    /// well as the witness, which has `capacity` left before the family and
    /// the value `rest` from it on; `next` bounds the layer after the family.
    fn undercut(
        &self,
        instance: &Instance,
        family: usize,
        chosen: usize,
        divisor: u32,
        (capacity, rest): (u64, Value),
        next: &Layer,
    ) -> bool {
        let lower = instance.options(family).start..chosen;
        choices(instance, lower, self.budget, divisor)
            .any(|(load, value)| load <= capacity && plus(next.at(capacity - load), value) >= rest)
    }
    fn checked(self) -> Checked<'a> {
        Checked {
            budget: self.budget,
            score: self.score,
            load: self.load,
            witness: self.witness,
        }
    }
}

/// Suffix bounds this checker has proved for one instance at every budget up to
/// the certificate's own. They say nothing about the answer the certificate
/// claims. Only `check_bounds` makes this value, and it borrows the instance
/// and the certificate, so neither can be exchanged or changed afterwards.
///
/// ```compile_fail,E0451
/// use ergodis_contract::capacity_selection::{Certificate, Instance};
/// use ergodis_verify::capacity_selection::CheckedBounds;
/// fn unchecked<'a>(instance: &'a Instance<'a>, certificate: &'a Certificate) -> CheckedBounds<'a> {
///     CheckedBounds { instance, certificate }
/// }
/// ```
#[derive(Debug)]
pub struct CheckedBounds<'a> {
    instance: &'a Instance<'a>,
    certificate: &'a Certificate,
}

/// Check `certificate` against `instance` without the solver: its bounds, then
/// its own answer at its own budget.
pub fn check<'a>(instance: &Instance, certificate: &'a Certificate) -> Result<Checked<'a>, Error> {
    let c = certificate;
    check_bounds(instance, c)?.check_answer(c.budget, &c.score, c.load, &c.witness)
}

/// Check everything in `certificate` except its answer: its structure, its
/// binding to the input and budget, the divisor and the suffix-bound
/// inequalities.
///
/// Together they prove, from the last layer back, that layer `j` at each whole
/// capacity `t` up to `budget / divisor` is at least the extended value of
/// every selection from families `j..` whose load is at most `t` divisors.
pub fn check_bounds<'a>(
    instance: &'a Instance<'a>,
    certificate: &'a Certificate,
) -> Result<CheckedBounds<'a>, Error> {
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
        if !Layer::new(c, start, count).rises(c.top) {
            return Err(Error::Structure);
        }
        start += count as usize;
    }
    if c.source_id != instance.source_identity(c.budget) {
        return Err(Error::Binding);
    }
    if !divides(instance, c.budget, c.divisor) {
        return Err(Error::Divisor);
    }
    // Layers are non-decreasing, so the final layer is at least zero when its
    // first value is.
    let mut next_start = points - c.layers[n] as usize;
    if Layer::new(c, next_start, c.layers[n]).value(0) < ZERO {
        return Err(Error::Bound);
    }
    for j in (0..n).rev() {
        let here_start = next_start - c.layers[j] as usize;
        let here = Layer::new(c, here_start, c.layers[j]);
        let next = Layer::new(c, next_start, c.layers[j + 1]);
        covers(instance, j, c.budget, c.divisor, &here, &next, &mut |_| {
            true
        })?;
        next_start = here_start;
    }
    Ok(CheckedBounds {
        instance,
        certificate,
    })
}

impl CheckedBounds<'_> {
    /// Check that `witness`, with its claimed `score` and `load`, is the
    /// canonical optimum of the instance at `budget`. `Binding` refuses a
    /// budget above the certificate's own, which the bounds do not cover.
    ///
    /// A selection within `budget` uses only options that fit the certificate's
    /// budget, so the divisor divides their loads and the selection fits
    /// `budget / divisor` divisors: the bounds there cover it.
    pub fn check_answer<'a>(
        &self,
        budget: u32,
        score: &'a [i64],
        load: u64,
        witness: &'a [u32],
    ) -> Result<Checked<'a>, Error> {
        let (instance, c) = (self.instance, self.certificate);
        if budget > c.budget {
            return Err(Error::Binding);
        }
        let claim = Claim {
            budget,
            score,
            load,
            witness,
        };
        let total = claim.value(instance)?;
        let full = u64::from(budget / c.divisor);
        if total != Layer::new(c, 0, c.layers[0]).at(full) {
            return Err(Error::Witness);
        }
        // Walk the witness forward with its remaining capacity and value: every
        // lower-ranked choice that fits must fall strictly below that value.
        let (mut capacity, mut rest, mut start) = (full, total, 0);
        for (j, &choice) in witness.iter().enumerate() {
            start += c.layers[j] as usize;
            if choice == NO_OPTION {
                continue;
            }
            let next = Layer::new(c, start, c.layers[j + 1]);
            let chosen = instance.options(j).start + choice as usize;
            if claim.undercut(instance, j, chosen, c.divisor, (capacity, rest), &next) {
                return Err(Error::Canonical);
            }
            let value = extended(instance, chosen);
            rest = std::array::from_fn(|i| rest[i] - i128::from(value[i]));
            capacity -= u64::from(instance.load(chosen) / c.divisor);
        }
        Ok(claim.checked())
    }
}

/// A claim and its walk, which `RowCheck` makes from the last family back.
struct Walk<'a> {
    claim: Claim<'a>,
    /// The witness's value from the families whose layers have come.
    rest: Value,
    /// The capacity left before those families.
    capacity: u64,
    /// Whether no lower-ranked choice did as well as the witness so far.
    canonical: bool,
}

/// A check of claims against suffix bounds that come one layer at a time, from
/// the last to the first. It accepts the claims that `check_bounds` and
/// `CheckedBounds::check_answer` accept from a certificate of the same layers.
///
/// It trusts nothing about where the layers come from. It keeps a copy of the
/// last layer it accepted and tests the next one against that copy, so a layer
/// that its maker changes later has no effect. A refused layer changes nothing
/// here, and the maker may give another. After a stop, or a panic of `proceed`,
/// it refuses everything. It counts the layers: `finish` refuses fewer than the
/// families plus one, and `layer` refuses one more. `divisor` and `top` have the
/// meaning of a certificate's fields and are tested; wrong ones lead to a
/// refusal, never to a wrong acceptance.
///
/// The same layer may be given for two families. That is sound: it must then
/// satisfy the inequalities of both, which is all that the proof asks of the
/// bounds, and it counts twice.
pub struct RowCheck<'a> {
    instance: &'a Instance<'a>,
    budget: u32,
    divisor: u32,
    top: u32,
    /// The last accepted layer.
    times: Vec<u32>,
    values: Vec<i64>,
    /// How many layers were accepted, or `STOPPED`, also while one is tested.
    accepted: usize,
    walks: Vec<Walk<'a>>,
}

impl<'a> RowCheck<'a> {
    /// A check of `claims`, at budgets up to `budget`, that has seen no layer.
    /// Reserves the memory for one layer of `top + 1` breakpoints, or refuses
    /// `Memory`; nothing is allocated afterwards until `finish`.
    pub fn new(
        instance: &'a Instance<'a>,
        budget: u32,
        divisor: u32,
        top: u32,
        claims: &[Claim<'a>],
    ) -> Result<Self, Error> {
        if divisor == 0 || top > budget / divisor {
            return Err(Error::Structure);
        }
        if !divides(instance, budget, divisor) {
            return Err(Error::Divisor);
        }
        let mut walks = reserved(claims.len() as u64)?;
        for &claim in claims {
            if claim.budget > budget {
                return Err(Error::Binding);
            }
            claim.value(instance)?;
            // The divisor divides the load of each option within the budget.
            let left = u64::from(claim.budget / divisor) - claim.load / u64::from(divisor);
            walks.push(Walk {
                claim,
                rest: ZERO,
                capacity: left,
                canonical: true,
            });
        }
        let points = u64::from(top) + 1;
        Ok(Self {
            instance,
            budget,
            divisor,
            top,
            times: reserved(points)?,
            values: reserved(points * (u64::from(instance.priority()) + 1))?,
            accepted: 0,
            walks,
        })
    }
    /// Test the next layer, given as a certificate gives it: breakpoint
    /// capacities `times`, each with `priority + 1` words in `values`.
    ///
    /// `proceed` is asked whether to go on before each slice of comparisons,
    /// with the most that it has, at most 65,536. It is also asked before the
    /// step of each claim that has a choice here, with the number of options
    /// to look at, each by a binary search. It does not hear of the tests of
    /// the layer by itself and of its copy, which are linear in its length.
    /// When it says no, this refuses `Stopped`, and so ends the whole check.
    pub fn layer(
        &mut self,
        times: &[u32],
        values: &[i64],
        mut proceed: impl FnMut(u64) -> bool,
    ) -> Result<(), Error> {
        // Until the outcome is known this holds no valid count, so that a panic
        // of `proceed` ends the check as a stop does.
        let accepted = std::mem::replace(&mut self.accepted, STOPPED);
        let found = self.test(accepted, times, values, &mut proceed);
        match found {
            Ok(()) => self.accepted = accepted + 1,
            Err(Error::Stopped) => {}
            Err(_) => self.accepted = accepted,
        }
        found
    }
    /// `layer`, after `accepted` layers. Changes nothing before a refusal other
    /// than `Stopped`.
    fn test(
        &mut self,
        accepted: usize,
        times: &[u32],
        values: &[i64],
        proceed: &mut impl FnMut(u64) -> bool,
    ) -> Result<(), Error> {
        let (instance, divisor) = (self.instance, self.divisor);
        let width = instance.priority() as usize + 1;
        let here = Layer {
            times,
            values,
            width,
        };
        if accepted > instance.families()
            || times.is_empty()
            || times.len().checked_mul(width) != Some(values.len())
            || !here.rises(self.top)
        {
            return Err(Error::Structure);
        }
        if accepted == 0 {
            if here.value(0) < ZERO {
                return Err(Error::Bound);
            }
        } else {
            let family = instance.families() - accepted;
            let next = Layer {
                times: &self.times,
                values: &self.values,
                width,
            };
            covers(
                instance,
                family,
                self.budget,
                divisor,
                &here,
                &next,
                proceed,
            )?;
            for walk in &mut self.walks {
                let choice = walk.claim.witness[family];
                if choice == NO_OPTION {
                    continue;
                }
                if !proceed(u64::from(choice) + 1) {
                    return Err(Error::Stopped);
                }
                let chosen = instance.options(family).start + choice as usize;
                walk.rest = plus(walk.rest, extended(instance, chosen));
                walk.capacity += u64::from(instance.load(chosen) / divisor);
                let left = (walk.capacity, walk.rest);
                walk.canonical = walk.canonical
                    && !(walk.claim).undercut(instance, family, chosen, divisor, left, &next);
            }
        }
        // The layer rises to at most `top`, so it fits the reserved memory.
        self.times.clear();
        self.times.extend_from_slice(times);
        self.values.clear();
        self.values.extend_from_slice(values);
        Ok(())
    }
    /// The claims, in order, once every layer has been accepted and proves
    /// them all.
    pub fn finish(self) -> Result<Vec<Checked<'a>>, Error> {
        if self.accepted != self.instance.families() + 1 {
            return Err(Error::Structure);
        }
        let first = Layer {
            times: &self.times,
            values: &self.values,
            width: self.instance.priority() as usize + 1,
        };
        let mut checked = reserved(self.walks.len() as u64)?;
        for walk in &self.walks {
            if walk.rest != first.at(walk.capacity) {
                return Err(Error::Witness);
            }
            if !walk.canonical {
                return Err(Error::Canonical);
            }
            checked.push(walk.claim.checked());
        }
        Ok(checked)
    }
}

/// Counts as too many layers for any instance, so nothing is accepted after a
/// stop or a panic, which may leave some claims a family further than others.
const STOPPED: usize = usize::MAX;

/// An empty list with room for `length` elements.
fn reserved<T>(length: u64) -> Result<Vec<T>, Error> {
    let mut list = Vec::new();
    let length = usize::try_from(length).map_err(|_| Error::Memory)?;
    list.try_reserve_exact(length).map_err(|_| Error::Memory)?;
    Ok(list)
}

/// The most comparisons that a check of `answers` claims against layers of at
/// most `points` breakpoints makes, at budgets up to `budget`: for each choice
/// of a family that fits, no option included, one for each breakpoint and one
/// for each claim.
pub fn comparisons(instance: &Instance, budget: u32, points: u64, answers: u64) -> u64 {
    let options = (0..instance.families()).flat_map(|j| instance.options(j));
    let fitting = options.filter(|&o| instance.load(o) <= budget).count();
    (instance.families() as u64 + fitting as u64).saturating_mul(points.saturating_add(answers))
}

#[cfg(test)]
#[path = "../tests/unit/capacity_selection.rs"]
mod tests;
