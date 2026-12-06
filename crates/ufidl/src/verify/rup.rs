//! Reverse-unit-propagation (RUP) replay of a learned-clause trace.
//!
//! Every clause, given and learned, is stored once in a flat literal array.
//! Each active clause of two or more literals watches its first two; a
//! literal's watch list lives in a slice sized by the literal's occurrence
//! count, so propagation never allocates, and it never recurses. A watch
//! entry carries a blocker literal, so a clause the blocker satisfies is
//! passed over without reading it.
//! Assignments implied by the active clauses alone form a permanent base;
//! each learned clause is checked by assigning its negation above the base,
//! propagating to a conflict and unassigning, which leaves every watch valid.

use super::Verdict;
use crate::cnf::{lit_not, lit_var, Lit};
use crate::contract::UfidlError;
use std::time::Instant;

/// An entry of a literal's watch list. `blocker` is a literal of clause
/// `clause`, so a true blocker means the clause is satisfied: it is neither
/// unit nor falsified, and propagation may pass over it.
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Watch {
    clause: u32,
    blocker: Lit,
}

const _: () = assert!(size_of::<Watch>() == 8 && align_of::<Watch>() == 4);

struct Replay {
    /// Literals of clause `c` are `lits[start[c]..start[c + 1]]`; an active
    /// clause keeps its two watched literals first.
    start: Vec<u32>,
    lits: Vec<Lit>,
    /// Clauses watching literal `l` are
    /// `watch[watch_start[l]..watch_start[l] + watch_len[l]]`, a slice with
    /// room for every clause containing `l`.
    watch_start: Vec<u32>,
    watch_len: Vec<u32>,
    watch: Vec<Watch>,
    /// `1` true, `-1` false, `0` unassigned, per literal; a literal and
    /// its negation are assigned and unassigned together.
    values: Vec<i8>,
    trail: Vec<Lit>,
    /// Trail entries already propagated.
    qhead: usize,
}

impl Replay {
    /// Every literal of `clauses` names a variable below `n_vars`.
    fn new(n_vars: usize, clauses: &[&[Lit]]) -> Self {
        let mut start = Vec::with_capacity(clauses.len() + 1);
        let mut lits = Vec::new();
        for c in clauses {
            start.push(lits.len() as u32);
            let from = lits.len();
            lits.extend_from_slice(c);
            lits[from..].sort_unstable();
            let mut keep = from;
            for k in from..lits.len() {
                if k == from || lits[k] != lits[keep - 1] {
                    lits[keep] = lits[k];
                    keep += 1;
                }
            }
            lits.truncate(keep);
        }
        start.push(lits.len() as u32);
        let mut watch_start = vec![0u32; 2 * n_vars + 1];
        for &l in &lits {
            watch_start[l as usize + 1] += 1;
        }
        for k in 1..watch_start.len() {
            watch_start[k] += watch_start[k - 1];
        }
        Self {
            start,
            watch: vec![Watch::default(); lits.len()],
            lits,
            watch_start,
            watch_len: vec![0; 2 * n_vars],
            values: vec![0; 2 * n_vars],
            trail: Vec::with_capacity(n_vars),
            qhead: 0,
        }
    }

    fn value(&self, l: Lit) -> i8 {
        self.values[l as usize]
    }

    fn assign(&mut self, l: Lit) {
        self.values[l as usize] = 1;
        self.values[lit_not(l) as usize] = -1;
        self.trail.push(l);
    }

    /// Watch `l` for `clause`, which also contains `blocker`.
    fn add_watch(&mut self, l: Lit, clause: u32, blocker: Lit) {
        let at = self.watch_start[l as usize] + self.watch_len[l as usize];
        self.watch[at as usize] = Watch { clause, blocker };
        self.watch_len[l as usize] += 1;
    }

    /// Propagate the unpropagated trail; `true` on a conflict.
    fn propagate(&mut self) -> bool {
        while self.qhead < self.trail.len() {
            let falsified = lit_not(self.trail[self.qhead]);
            self.qhead += 1;
            let base = self.watch_start[falsified as usize] as usize;
            // A watch only ever moves to a literal that is not false, so
            // this list does not grow while it is walked.
            let len = self.watch_len[falsified as usize] as usize;
            let (mut i, mut j) = (0, 0);
            let mut conflict = false;
            while i < len {
                let entry = self.watch[base + i];
                i += 1;
                if conflict || self.value(entry.blocker) > 0 {
                    self.watch[base + j] = entry;
                    j += 1;
                    continue;
                }
                let c = entry.clause;
                let (s, e) = (
                    self.start[c as usize] as usize,
                    self.start[c as usize + 1] as usize,
                );
                if self.lits[s] == falsified {
                    self.lits.swap(s, s + 1);
                }
                let other = self.lits[s];
                if self.value(other) <= 0 {
                    if let Some(k) = (s + 2..e).find(|&k| self.value(self.lits[k]) >= 0) {
                        self.lits.swap(s + 1, k);
                        self.add_watch(self.lits[s + 1], c, other);
                        continue;
                    }
                    if self.value(other) < 0 {
                        conflict = true;
                    } else {
                        self.assign(other);
                    }
                }
                self.watch[base + j] = Watch {
                    clause: c,
                    blocker: other,
                };
                j += 1;
            }
            self.watch_len[falsified as usize] = j as u32;
            if conflict {
                return true;
            }
        }
        false
    }

    /// Unassign the trail above `len`.
    fn undo(&mut self, len: usize) {
        while self.trail.len() > len {
            let l = self.trail.pop().unwrap_or_default();
            self.values[l as usize] = 0;
            self.values[lit_not(l) as usize] = 0;
        }
        self.qhead = self.qhead.min(len);
    }

    /// Add clause `c` to the base; `true` when the base reaches a conflict.
    fn activate(&mut self, c: usize) -> bool {
        let (s, e) = (self.start[c] as usize, self.start[c + 1] as usize);
        // Move up to two literals that are not false to the front. A false
        // literal here is false in the base, permanently.
        let mut open = 0;
        for k in s..e {
            if open < 2 && self.value(self.lits[k]) >= 0 {
                self.lits.swap(s + open, k);
                open += 1;
            }
        }
        if open == 0 {
            return true;
        }
        if open == 1 && self.value(self.lits[s]) == 0 {
            self.assign(self.lits[s]);
        }
        if e - s >= 2 {
            self.add_watch(self.lits[s], c as u32, self.lits[s + 1]);
            self.add_watch(self.lits[s + 1], c as u32, self.lits[s]);
        }
        self.propagate()
    }

    /// Whether clause `c` follows from the base by unit propagation.
    fn implied(&mut self, c: usize) -> bool {
        let base = self.trail.len();
        let mut holds = false;
        for k in self.start[c] as usize..self.start[c + 1] as usize {
            match self.value(self.lits[k]) {
                1 => holds = true,
                0 => self.assign(lit_not(self.lits[k])),
                _ => {}
            }
        }
        holds = holds || self.propagate();
        self.undo(base);
        holds
    }
}

/// Check that `trace` refutes `given`, whose literals name variables below
/// `n_vars`: each trace clause is a RUP consequence of `given` and the trace
/// clauses before it, and unit propagation over all of them reaches a
/// conflict. A trace literal naming any other variable is refused, so the
/// replay tables are sized by the formula, never by the certificate. Stops
/// with [`Verdict::DeadlinePassed`] once `deadline` passes.
pub(super) fn check(
    n_vars: usize,
    given: Vec<Vec<Lit>>,
    trace: &[Vec<Lit>],
    deadline: Option<Instant>,
) -> Result<Verdict, UfidlError> {
    for (idx, clause) in trace.iter().enumerate() {
        if clause.iter().any(|&l| lit_var(l) as usize >= n_vars) {
            return Err(UfidlError(format!(
                "CdclTheory learned clause {idx} names a variable outside the formula"
            )));
        }
    }
    let all: Vec<&[Lit]> = given.iter().chain(trace).map(Vec::as_slice).collect();
    if all.iter().map(|c| c.len() as u64).sum::<u64>() > u64::from(u32::MAX) {
        return Err(UfidlError(
            "CdclTheory clause trace has too many literals to replay".into(),
        ));
    }
    let verdict = replay(n_vars, given.len(), &all, deadline);
    #[cfg(test)]
    if deadline.is_none() {
        let expected = reference::check(n_vars, &given, trace);
        assert_eq!(verdict.clone().map(|_| ()).map_err(|e| e.0), expected);
    }
    verdict
}

/// Replay `all`, whose first `n_given` clauses are given and the rest
/// learned in order.
fn replay(
    n_vars: usize,
    n_given: usize,
    all: &[&[Lit]],
    deadline: Option<Instant>,
) -> Result<Verdict, UfidlError> {
    let mut r = Replay::new(n_vars, all);
    for c in 0..n_given {
        if r.activate(c) {
            return Ok(Verdict::Verified);
        }
    }
    for (idx, c) in (n_given..all.len()).enumerate() {
        if idx % DEADLINE_CLAUSES == 0 && super::passed(deadline) {
            return Ok(Verdict::DeadlinePassed);
        }
        if !r.implied(c) {
            return Err(UfidlError(format!(
                "CdclTheory learned clause {idx} is not a RUP consequence"
            )));
        }
        if r.activate(c) {
            return Ok(Verdict::Verified);
        }
    }
    Err(UfidlError(
        "CdclTheory clause trace does not end in a conflict".into(),
    ))
}

/// Trace clauses replayed between deadline checks.
const DEADLINE_CLAUSES: usize = 256;

#[cfg(test)]
mod reference;
#[cfg(test)]
mod tests;
