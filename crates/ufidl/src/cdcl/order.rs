//! Decision order of the CDCL(T) search: unassigned variables in a binary
//! max-heap keyed by conflict activity, each with the polarity it last took,
//! and the Luby restart schedule.
//!
//! Every unassigned variable is in the heap; an assigned variable may stay in
//! it until [`VarOrder::next_decision`] pops it. A variable is in the heap at
//! most once, so the heap never holds more than the variable count and
//! pushing an unassigned variable back never allocates once
//! [`VarOrder::grow`] has sized it.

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
}

impl VarOrder {
    /// Order over `n` variables, all unassigned with zero activity and a
    /// positive saved phase.
    pub(super) fn new(n: usize) -> Self {
        let mut order = Self {
            activity: Vec::new(),
            inc: 1.0,
            heap: Vec::new(),
            pos: Vec::new(),
            negative: Vec::new(),
        };
        order.grow(n);
        order
    }

    /// Extend the order to `n` variables; new variables are unassigned.
    pub(super) fn grow(&mut self, n: usize) {
        let old = self.pos.len();
        if n <= old {
            return;
        }
        self.activity.resize(n, 0.0);
        self.negative.resize(n, false);
        self.pos.resize(n, ABSENT);
        self.heap.reserve_exact(n - self.heap.len());
        for v in old..n {
            self.insert(v as u32);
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
