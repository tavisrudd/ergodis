//! Values of a difference system repaired where new bounds broke them.
//!
//! While every row is a difference `x - y` and every term is nonbasic, the
//! asserted bounds are the edges of a graph over the terms: `x - y <= hi` says
//! `x` is at most `y + hi`. When the values satisfy all but a few bounds, one
//! broken bound at a time is repaired by lowering terms (Cotton and Maler):
//! the broken edge lowers its end, and each lowered term lowers the ones it
//! then breaks. Taken in the order of how far they fall, which the satisfied
//! bounds make a shortest-path order, each term is settled once. A fall that
//! comes back to where the broken edge starts closes a cycle of bounds that
//! cannot all hold.
//!
//! The work follows the terms that move and the rows that hold them, not the
//! size of the system, so a search that asserts one bound per decision pays
//! for what the bound changes.

use super::{past, Column, Stop, Tableau, DEADLINE_ROWS, NONE, NO_HI, NO_LO};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// What [`Tableau::repair`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Repaired {
    /// Every bound holds.
    Feasible,
    /// [`RepairLists::cycle`] holds bounds that cannot all hold.
    Cycle,
    /// A row is no difference of two terms, or a value left 64 bits. The
    /// values are a simplex state still.
    NotApplicable,
}

/// The lists of [`Tableau::repair`], sized before a search uses them.
#[derive(Default)]
pub(super) struct RepairLists {
    /// How far each term falls so far, zero or less.
    fall: Vec<i64>,
    settled: Vec<bool>,
    /// The bound that lowers each term, as `column << 1 | upper`, and the
    /// term it comes from.
    from: Vec<(u32, u32)>,
    heap: BinaryHeap<(Reverse<i64>, u32)>,
    /// Terms with a fall, to clear afterwards.
    touched: Vec<u32>,
    /// The bounds of the last cycle, as `column << 1 | upper`.
    pub(super) cycle: Vec<u32>,
}

impl RepairLists {
    /// Room for `terms` terms and `rows` rows: a row or term gives two edges
    /// at most, each edge adds one entry to the heap at most, and so does the
    /// broken bound at the start.
    pub(super) fn with_capacity(terms: usize, rows: usize) -> Self {
        Self {
            fall: vec![0; terms],
            settled: vec![false; terms],
            from: vec![(NONE, NONE); terms],
            heap: BinaryHeap::with_capacity(2 * (terms + rows) + 1),
            touched: Vec::with_capacity(terms),
            cycle: Vec::with_capacity(terms + 1),
        }
    }

    /// Bytes [`RepairLists::with_capacity`] reserves.
    pub(super) fn bytes_for(terms: usize, rows: usize) -> usize {
        terms * (size_of::<i64>() + size_of::<bool>() + size_of::<(u32, u32)>())
            + (2 * (terms + rows) + 1) * size_of::<(Reverse<i64>, u32)>()
            + (2 * terms + 1) * size_of::<u32>()
    }

    fn clear(&mut self) {
        for &t in &self.touched {
            self.fall[t as usize] = 0;
            self.settled[t as usize] = false;
        }
        self.touched.clear();
        self.heap.clear();
    }

    /// Let `side`, a bound from `source`, lower `t` by `fall` in all, when
    /// that is further than before.
    fn lower(&mut self, t: u32, fall: i64, side: u32, source: u32) {
        let old = self.fall[t as usize];
        if fall < old && !self.settled[t as usize] {
            if old == 0 {
                self.touched.push(t);
            }
            self.fall[t as usize] = fall;
            self.from[t as usize] = (side, source);
            self.heap.push((Reverse(fall), t));
        }
    }
}

/// The bound that `value` breaks in `col`, and whether it is the upper one.
fn broken(col: &Column, value: i64) -> Option<(i64, bool)> {
    if col.hi != NO_HI && value > col.hi {
        Some((col.hi, true))
    } else if col.lo != NO_LO && value < col.lo {
        Some((col.lo, false))
    } else {
        None
    }
}

impl Tableau {
    /// The terms of row `r` as `(x, y)` when the row is `x - y`.
    fn difference(&self, r: usize) -> Option<(u32, u32)> {
        let &[a, b] = self.rows.cols(r) else {
            return None;
        };
        let coeffs = self.rows.coeffs(r);
        let (x, y) = match (coeffs[0].to_i64_exact()?, coeffs[1].to_i64_exact()?) {
            (1, -1) => (a, b),
            (-1, 1) => (b, a),
            _ => return None,
        };
        (x < self.n_terms && y < self.n_terms).then_some((x, y))
    }

    /// Move the values so that every asserted bound holds, from values that
    /// satisfy the bounds of the terms and of every row that is not queued.
    /// Needs every term to be nonbasic.
    pub(super) fn repair(&mut self) -> Result<Repaired, Stop> {
        let mut at = 0;
        while let Some(&r) = self.queue.get(at) {
            let r = r as usize;
            let s = self.rows.basic(r);
            let Some(value) = self.vals[s as usize].to_i64_exact() else {
                return Ok(Repaired::NotApplicable);
            };
            let Some((bound, upper)) = broken(&self.cols[s as usize], value) else {
                at += 1;
                continue;
            };
            let Some((x, y)) = self.difference(r) else {
                return Ok(Repaired::NotApplicable);
            };
            // `x - y <= hi` broken lowers `x`, and `x - y >= lo` lowers `y`.
            let (start, end) = if upper { (y, x) } else { (x, y) };
            let fall = match upper {
                true => bound.checked_sub(value),
                false => value.checked_sub(bound),
            };
            let Some(fall) = fall else {
                return Ok(Repaired::NotApplicable);
            };
            // One bound can move every term, when it lowers term 0, though it
            // settles few.
            if past(self.deadline) {
                return Err(Stop::Exhausted);
            }
            self.repair.clear();
            let side = s << 1 | u32::from(upper);
            self.repair.lower(end, fall, side, start);
            match self.settle(start)? {
                Repaired::Feasible => {}
                other => return Ok(other),
            }
            // The row holds now, and the rows of the terms that moved are
            // queued behind it.
            at += 1;
        }
        Ok(Repaired::Feasible)
    }

    /// Settle every term that the first fall lowers, then move them. The
    /// broken edge starts at term `start`.
    fn settle(&mut self, start: u32) -> Result<Repaired, Stop> {
        let mut count = 0;
        while let Some((Reverse(fall), t)) = self.repair.heap.pop() {
            if self.repair.settled[t as usize] || fall != self.repair.fall[t as usize] {
                continue;
            }
            self.repair.settled[t as usize] = true;
            if t == start {
                self.close_cycle(start);
                return Ok(Repaired::Cycle);
            }
            count += 1;
            if count % DEADLINE_ROWS == 0 && past(self.deadline) {
                return Err(Stop::Exhausted);
            }
            if self.lower_neighbours(t, fall).is_none() {
                return Ok(Repaired::NotApplicable);
            }
        }
        // Term 0 stands for zero: when it falls, the others rise instead.
        let zero = self.repair.fall[0];
        if zero != 0 {
            for t in 1..self.n_terms {
                let by = self.repair.fall[t as usize].checked_sub(zero);
                if !self.shift(t, by)? {
                    return Ok(Repaired::NotApplicable);
                }
            }
            return Ok(Repaired::Feasible);
        }
        for i in 0..self.repair.touched.len() {
            let t = self.repair.touched[i];
            if !self.shift(t, Some(self.repair.fall[t as usize]))? {
                return Ok(Repaired::NotApplicable);
            }
        }
        Ok(Repaired::Feasible)
    }

    /// Move term `t` by `by`; `false` when its value leaves 64 bits.
    fn shift(&mut self, t: u32, by: Option<i64>) -> Result<bool, Stop> {
        let value = self.vals[t as usize].to_i64_exact();
        let Some(to) = value.zip(by).and_then(|(v, by)| v.checked_add(by)) else {
            return Ok(false);
        };
        if by != Some(0) {
            self.update(t, to)?;
        }
        Ok(true)
    }

    /// Lower the terms that a bound from `t`, which falls by `fall`, breaks.
    /// A bound that the old values break is left for its own turn. `None`
    /// when a row is no difference or a value leaves 64 bits.
    fn lower_neighbours(&mut self, t: u32, fall: i64) -> Option<()> {
        match self.rows.listed_entries(t) {
            Some(n) => {
                for i in 0..n {
                    let (r, _) = self.rows.entry_of(t, i);
                    self.lower_across(r, t, fall)?;
                }
            }
            None => {
                for r in 0..self.rows.len() {
                    if self.rows.position(r, t).is_some() {
                        self.lower_across(r, t, fall)?;
                    }
                }
            }
        }
        // A lower bound of `t` is an edge to term 0, and an upper bound of a
        // term is an edge from it.
        if t != 0 {
            let (value, lo) = (
                self.vals[t as usize].to_i64_exact()?,
                self.cols[t as usize].lo,
            );
            if lo != NO_LO {
                let over = value.checked_sub(lo)?.checked_add(fall)?;
                self.repair.lower(0, over.min(0), t << 1, t);
            }
            return Some(());
        }
        for x in 1..self.n_terms {
            let (value, hi) = (
                self.vals[x as usize].to_i64_exact()?,
                self.cols[x as usize].hi,
            );
            if hi != NO_HI {
                let over = hi.checked_sub(value)?.checked_add(fall)?;
                self.repair.lower(x, over.min(0), x << 1 | 1, 0);
            }
        }
        Some(())
    }

    /// The edge of row `r` from term `t`, which falls by `fall`.
    fn lower_across(&mut self, r: usize, t: u32, fall: i64) -> Option<()> {
        let (x, y) = self.difference(r)?;
        let s = self.rows.basic(r);
        let c = self.cols[s as usize];
        let value = self.vals[s as usize].to_i64_exact()?;
        // How far the row is from the bound that ties the other term to `t`.
        let (other, slack, upper) = if t == y {
            (x, (c.hi != NO_HI).then(|| c.hi.checked_sub(value)), true)
        } else {
            (y, (c.lo != NO_LO).then(|| value.checked_sub(c.lo)), false)
        };
        let Some(slack) = slack else {
            return Some(());
        };
        let slack = slack?;
        if slack >= 0 {
            let fall = slack.checked_add(fall)?.min(0);
            self.repair.lower(other, fall, s << 1 | u32::from(upper), t);
        }
        Some(())
    }

    /// Record the cycle that the falls from `start` back to it close.
    fn close_cycle(&mut self, start: u32) {
        let RepairLists { from, cycle, .. } = &mut self.repair;
        cycle.clear();
        let mut t = start;
        loop {
            let (side, source) = from[t as usize];
            cycle.push(side);
            t = source;
            if t == start {
                return;
            }
        }
    }
}
