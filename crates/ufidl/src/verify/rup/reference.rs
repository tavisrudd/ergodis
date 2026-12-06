//! The replay as it was before watch entries carried a blocker literal,
//! kept for tests only: the production replay must accept and refuse
//! exactly what this one does.

use crate::cnf::{lit_is_neg, lit_not, lit_val, lit_var, Lit};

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
    watch: Vec<u32>,
    /// `1` true, `-1` false, `0` unassigned, per variable.
    assigns: Vec<i8>,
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
            watch: vec![0; lits.len()],
            lits,
            watch_start,
            watch_len: vec![0; 2 * n_vars],
            assigns: vec![0; n_vars],
            trail: Vec::with_capacity(n_vars),
            qhead: 0,
        }
    }

    fn value(&self, l: Lit) -> i8 {
        lit_val(&self.assigns, l)
    }

    fn assign(&mut self, l: Lit) {
        self.assigns[lit_var(l) as usize] = if lit_is_neg(l) { -1 } else { 1 };
        self.trail.push(l);
    }

    fn add_watch(&mut self, l: Lit, c: u32) {
        let at = self.watch_start[l as usize] + self.watch_len[l as usize];
        self.watch[at as usize] = c;
        self.watch_len[l as usize] += 1;
    }

    /// Propagate the unpropagated trail; `true` on a conflict.
    fn propagate(&mut self) -> bool {
        while self.qhead < self.trail.len() {
            let falsified = lit_not(self.trail[self.qhead]);
            self.qhead += 1;
            let base = self.watch_start[falsified as usize] as usize;
            let (mut i, mut j) = (0, 0);
            let mut conflict = false;
            while i < self.watch_len[falsified as usize] as usize {
                let c = self.watch[base + i];
                i += 1;
                let (s, e) = (
                    self.start[c as usize] as usize,
                    self.start[c as usize + 1] as usize,
                );
                if self.lits[s] == falsified {
                    self.lits.swap(s, s + 1);
                }
                let other = self.lits[s];
                if !conflict && self.value(other) <= 0 {
                    if let Some(k) = (s + 2..e).find(|&k| self.value(self.lits[k]) >= 0) {
                        self.lits.swap(s + 1, k);
                        self.add_watch(self.lits[s + 1], c);
                        continue;
                    }
                    if self.value(other) < 0 {
                        conflict = true;
                    } else {
                        self.assign(other);
                    }
                }
                self.watch[base + j] = c;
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
            self.assigns[lit_var(l) as usize] = 0;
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
            self.add_watch(self.lits[s], c as u32);
            self.add_watch(self.lits[s + 1], c as u32);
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

/// The outcome of replaying `trace` over `given` with no deadline: the
/// error text of a refusal.
pub(super) fn check(n_vars: usize, given: &[Vec<Lit>], trace: &[Vec<Lit>]) -> Result<(), String> {
    let all: Vec<&[Lit]> = given.iter().chain(trace).map(Vec::as_slice).collect();
    let mut r = Replay::new(n_vars, &all);
    for c in 0..given.len() {
        if r.activate(c) {
            return Ok(());
        }
    }
    for (idx, c) in (given.len()..all.len()).enumerate() {
        if !r.implied(c) {
            return Err(format!(
                "CdclTheory learned clause {idx} is not a RUP consequence"
            ));
        }
        if r.activate(c) {
            return Ok(());
        }
    }
    Err("CdclTheory clause trace does not end in a conflict".into())
}
