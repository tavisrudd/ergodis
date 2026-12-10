//! Decision order of the CDCL(T) search: unassigned variables in a binary
//! max-heap keyed by conflict activity, each with the polarity it last took,
//! and the Luby restart schedule.
//!
//! Every unassigned variable is in the heap; an assigned variable may stay in
//! it until [`VarOrder::next_decision`] pops it. A variable is in the heap at
//! most once, so the heap never holds more than the variable count and
//! pushing an unassigned variable back never allocates once
//! [`VarOrder::grow`] has sized it.

use std::num::NonZeroU64;

/// Position of a variable that is not in the heap.
const ABSENT: u32 = u32::MAX;

/// Activity above which every activity and the increment are scaled down.
const RESCALE_ABOVE: f64 = 1e100;

/// Growth of the activity increment per conflict, so recent conflicts weigh
/// more than old ones.
const INC_GROWTH: f64 = 1.05;

/// Conflicts in one unit of the Luby restart schedule.
pub(super) const RESTART_UNIT: u32 = 100;

/// Variable activities, the heap of unassigned variables and saved phases.
pub(super) struct VarOrder {
    activity: Vec<f64>,
    inc: f64,
    /// Max-heap of variables by activity; ties go to the lower index.
    heap: Vec<u32>,
    /// Index of each variable in `heap`, or [`ABSENT`].
    pos: Vec<u32>,
    /// Whether each variable last took its negative literal.
    negative: Vec<bool>,
    /// Seed of the tie-breaking start activities; 0 for none.
    seed: u64,
}

/// Start activity of `var` under a nonzero `seed`: a hash of both, in
/// `[0, 1e-6)`, far below one bump, so that it orders only variables no
/// conflict has told apart.
fn start_activity(seed: u64, var: usize) -> f64 {
    let mut z = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ var as u64;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    (z >> 11) as f64 * (1e-6 / (1u64 << 53) as f64)
}

impl VarOrder {
    /// Order over `n` variables, all unassigned with a positive saved
    /// phase. Their activity is zero, so that ties go to the lower index,
    /// unless `seed` is nonzero: then each starts with a small activity
    /// drawn from the seed, which orders the ties another way. See
    /// [`VarOrder::grow`] for variables added later.
    pub(super) fn new(n: usize, seed: u64) -> Self {
        let mut order = Self {
            activity: Vec::new(),
            inc: 1.0,
            heap: Vec::new(),
            pos: Vec::new(),
            negative: Vec::new(),
            seed,
        };
        order.grow(n);
        order
    }

    /// Extend the order to `n` variables; new variables are unassigned.
    /// With a nonzero seed a new variable's start activity is scaled by
    /// the current increment. The increment grows with every conflict and
    /// shrinks with the activities when they are rescaled, so an unscaled
    /// start could outweigh real bumps after a rescale; scaled, it stays
    /// below one millionth of a current bump. A consequence is that
    /// variables added later start above older ones no conflict has
    /// bumped, whose starts were scaled by a smaller increment.
    pub(super) fn grow(&mut self, n: usize) {
        let old = self.pos.len();
        if n <= old {
            return;
        }
        self.activity.resize(n, 0.0);
        if self.seed != 0 {
            for v in old..n {
                self.activity[v] = start_activity(self.seed, v) * self.inc;
            }
        }
        self.negative.resize(n, false);
        self.pos.resize(n, ABSENT);
        self.heap.reserve_exact(n - self.heap.len());
        for v in old..n {
            self.insert(v as u32);
        }
    }

    /// Diversify at a root restart without allocating. Perturbations can
    /// reorder variables not bumped in roughly the last 280 conflicts;
    /// recent conflict activity is retained. Phases use a separate draw,
    /// and new variables still use the original seed.
    pub(super) fn diversify(&mut self, epoch: NonZeroU64) {
        let seed = self.seed ^ epoch.get().wrapping_mul(0x9e37_79b9_7f4a_7c15);
        for v in 0..self.activity.len() {
            let jitter = start_activity(seed, v);
            self.activity[v] += jitter * self.inc;
            self.negative[v] = start_activity(seed ^ 0xd1b5_4a32_d192_ed03, v) >= 0.5e-6;
        }
        for i in (0..self.heap.len() / 2).rev() {
            self.sift_down(i);
        }
    }

    /// Raise `var`'s activity by the current increment.
    pub(super) fn bump(&mut self, var: u32) {
        let v = var as usize;
        self.activity[v] += self.inc;
        if self.activity[v] > RESCALE_ABOVE {
            for a in &mut self.activity {
                *a *= 1.0 / RESCALE_ABOVE;
            }
            self.inc *= 1.0 / RESCALE_ABOVE;
        }
        let p = self.pos[v];
        if p != ABSENT {
            self.sift_up(p as usize);
        }
    }

    /// Grow the increment after a conflict.
    pub(super) fn decay(&mut self) {
        self.inc *= INC_GROWTH;
    }

    /// Record that `var` was unassigned after taking the negative literal
    /// when `negative`, and make it a decision candidate again.
    pub(super) fn unassign(&mut self, var: u32, negative: bool) {
        self.negative[var as usize] = negative;
        if self.pos[var as usize] == ABSENT {
            self.insert(var);
        }
    }

    /// The most active unassigned variable and its saved phase (`true` for
    /// the negative literal), removing assigned variables met on the way.
    pub(super) fn next_decision(&mut self, assigns: &[i8]) -> Option<(u32, bool)> {
        while let Some(&top) = self.heap.first() {
            self.remove_top();
            if assigns[top as usize] == 0 {
                return Some((top, self.negative[top as usize]));
            }
        }
        None
    }

    fn insert(&mut self, var: u32) {
        let i = self.heap.len();
        self.heap.push(var);
        self.pos[var as usize] = i as u32;
        self.sift_up(i);
    }

    fn remove_top(&mut self) {
        let top = self.heap[0];
        let last = self.heap.pop().expect("heap is non-empty");
        self.pos[top as usize] = ABSENT;
        if !self.heap.is_empty() {
            self.heap[0] = last;
            self.pos[last as usize] = 0;
            self.sift_down(0);
        }
    }

    /// Whether `a` comes before `b`: higher activity, then lower index.
    fn before(&self, a: u32, b: u32) -> bool {
        let (x, y) = (self.activity[a as usize], self.activity[b as usize]);
        x > y || (x == y && a < b)
    }

    fn sift_up(&mut self, mut i: usize) {
        let var = self.heap[i];
        while i > 0 {
            let parent = (i - 1) / 2;
            let p = self.heap[parent];
            if !self.before(var, p) {
                break;
            }
            self.heap[i] = p;
            self.pos[p as usize] = i as u32;
            i = parent;
        }
        self.heap[i] = var;
        self.pos[var as usize] = i as u32;
    }

    #[inline(always)]
    fn sift_down(&mut self, mut i: usize) {
        let var = self.heap[i];
        let n = self.heap.len();
        loop {
            let left = 2 * i + 1;
            if left >= n {
                break;
            }
            let right = left + 1;
            let child = if right < n && self.before(self.heap[right], self.heap[left]) {
                right
            } else {
                left
            };
            let c = self.heap[child];
            if !self.before(c, var) {
                break;
            }
            self.heap[i] = c;
            self.pos[c as usize] = i as u32;
            i = child;
        }
        self.heap[i] = var;
        self.pos[var as usize] = i as u32;
    }
}

/// Term `i` (from 1) of the Luby sequence 1, 1, 2, 1, 1, 2, 4, 1, ...
pub(super) fn luby(mut i: u32) -> u32 {
    loop {
        let mut k = 1u32;
        while (1u64 << k) - 1 < u64::from(i) {
            k += 1;
        }
        if (1u64 << k) - 1 == u64::from(i) {
            return 1 << (k - 1);
        }
        i -= (1 << (k - 1)) - 1;
    }
}

#[cfg(test)]
mod tests;
