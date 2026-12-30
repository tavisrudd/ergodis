//! Incremental CDCL(T) Boolean core with 1-UIP conflict learning, theory-lemma
//! injection, and solver-free RUP (Reverse Unit Propagation) proof emission.

use crate::cnf::{encode_vc_until, lit_val};
pub use crate::cnf::{
    lit_is_neg, lit_neg, lit_not, lit_pos, lit_var, AtomTable, Lit, TseitinEncoder,
};
use crate::contract::{
    negate_atom, validate_atom, Atom, CheckResult, CheckStats, CongruenceStep, FarkasTerm,
    ModelCertificate, RefinementVc, SplitKind, TermDef, TheoryLemma, UfidlError, UnknownReason,
    UnsatProof, MAX_BOUND_ABS,
};
use crate::late_free::LateFree;
use crate::simplex::MAX_RAT_BITS;
use crate::solver::{SolveLimits, DEADLINE_STRIDE, FALLBACK_LEARNED_BYTES};
use std::collections::BTreeSet;

mod clauses;
mod congruence;
mod lattice;
mod order;
mod race;
mod signature;
mod tableau;
mod wide;
use clauses::{ClauseArena, ClauseRef, ClauseTrace};
use congruence::EqualityGraph;
use order::{luby, VarOrder, RESTART_UNIT};
pub(crate) use race::{check_vc_cdcl_portfolio, elapsed_ns, race, NO_THREAD};
pub use race::{check_vc_cdcl_race, RaceReport};
use race::{Control, Work};
use signature::Signatures;
use tableau::{Conflict, Stop, Tableau, Unbuilt};
pub(crate) use wide::WideUnits;

/// Assign the unassigned `lit` at `level` with `reason` and append it to the
/// trail. Takes the fields apart so propagation can call it while it holds a
/// watch list.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn assign(
    assigns: &mut [i8],
    values: &mut [i8],
    levels: &mut [u32],
    reasons: &mut [Option<ClauseRef>],
    trail: &mut Vec<Lit>,
    lit: Lit,
    level: u32,
    reason: Option<ClauseRef>,
) {
    let var = lit_var(lit) as usize;
    assigns[var] = if lit_is_neg(lit) { -1 } else { 1 };
    values[lit as usize] = 1;
    values[lit_not(lit) as usize] = -1;
    levels[var] = level;
    reasons[var] = reason;
    trail.push(lit);
}

/// Compact CDCL Boolean solver with 1-UIP learning, non-chronological backjumping,
/// and RUP learned-clause recording.
struct CdclState {
    clauses: ClauseArena,
    assigns: Vec<i8>,
    /// Value of each literal: 1 true, -1 false, 0 unassigned. It mirrors
    /// `assigns`, so propagation reads a literal's value with one load.
    values: Vec<i8>,
    levels: Vec<u32>,
    reasons: Vec<Option<ClauseRef>>,
    trail: Vec<Lit>,
    trail_lim: Vec<usize>,
    qhead: usize,
    order: VarOrder,
    rup_trace: ClauseTrace,
    /// The clause [`CdclState::analyze`] learned last, asserting literal
    /// first; its capacity is kept at the variable count.
    learned: Vec<Lit>,
    /// Clauses watching each literal; a clause of two or more literals
    /// watches its first two.
    watches: Vec<Vec<ClauseRef>>,
    /// Clauses containing each literal. Every watch list's capacity is kept
    /// at least this large, so moving a watch never allocates.
    occurrences: Vec<u32>,
    /// Conflict found when a clause was attached, reported by the next
    /// [`CdclState::propagate`].
    pending_conflict: Option<ClauseRef>,
    /// Conflict-analysis marks, all false between analyses.
    seen: Vec<bool>,
    /// Lowest trail length reached by a backjump since the arithmetic
    /// theory last read the trail, or `usize::MAX`.
    theory_mark: usize,
}

impl CdclState {
    /// State over `n_vars` variables whose arena holds `clause_words` words
    /// before it grows.
    fn new(n_vars: usize, seed: u64, clause_words: usize) -> Self {
        Self {
            clauses: ClauseArena::with_capacity(clause_words),
            assigns: vec![0; n_vars],
            values: vec![0; 2 * n_vars],
            levels: vec![0; n_vars],
            reasons: vec![None; n_vars],
            trail: Vec::with_capacity(n_vars),
            trail_lim: Vec::new(),
            qhead: 0,
            order: VarOrder::new(n_vars, seed),
            rup_trace: ClauseTrace::default(),
            learned: Vec::with_capacity(n_vars),
            watches: vec![Vec::new(); 2 * n_vars],
            occurrences: vec![0; 2 * n_vars],
            pending_conflict: None,
            seen: vec![false; n_vars],
            theory_mark: usize::MAX,
        }
    }

    fn ensure_var(&mut self, var: u32) {
        let need = var as usize + 1;
        if self.assigns.len() < need {
            self.assigns.resize(need, 0);
            self.values.resize(2 * need, 0);
            self.levels.resize(need, 0);
            self.reasons.resize(need, None);
            self.order.grow(need);
            self.seen.resize(need, false);
            self.learned.reserve(need - self.learned.len());
            self.watches.resize(2 * need, Vec::new());
            self.occurrences.resize(2 * need, 0);
        }
    }

    /// Bytes charged for storing a clause of `len` literals with `room`
    /// bytes left under the memory ceiling: its watch-list entries at twice
    /// their size, as the lists grow by doubling, and the capacity it adds
    /// to the arena and, when `traced`, to the trace, each grown by no more
    /// than the room left.
    fn clause_bytes(&self, len: usize, traced: bool, room: usize) -> usize {
        let (watches, arena_room, trace_room) = self.clause_rooms(len, traced, room);
        let trace = match traced {
            true => self.rup_trace.growth(len, trace_room),
            false => 0,
        };
        watches + self.clauses.growth(len, arena_room) + trace
    }

    /// The bytes [`CdclState::clause_bytes`] charges for watch lists, and the
    /// room it gives the arena and the trace.
    fn clause_rooms(&self, len: usize, traced: bool, room: usize) -> (usize, usize, usize) {
        let watches = 2 * len * std::mem::size_of::<ClauseRef>();
        let room = room.saturating_sub(watches);
        // The arena keeps room for the trace's least growth.
        let trace_least = match traced {
            true => self.rup_trace.growth(len, 0),
            false => 0,
        };
        let arena_room = room.saturating_sub(trace_least);
        let arena = self.clauses.growth(len, arena_room);
        (watches, arena_room, room.saturating_sub(arena))
    }

    /// Charge a clause of `len` literals and `others` bytes learned with it to
    /// `governor`, and grow the arena and, when `traced`, the trace by what was
    /// charged for them, so that storing the clause allocates nothing there.
    /// The error is why the search stops.
    fn admit_clause(
        &mut self,
        governor: &mut Governor<'_>,
        others: usize,
        len: usize,
        traced: bool,
    ) -> Result<(), UnknownReason> {
        let room = governor.room().saturating_sub(others);
        if governor.charge(others + self.clause_bytes(len, traced, room)) {
            return Err(governor.cause());
        }
        let (_, arena_room, trace_room) = self.clause_rooms(len, traced, room);
        let reserved = self.clauses.reserve(len, arena_room)
            && (!traced || self.rup_trace.reserve(len, trace_room));
        reserved.then_some(()).ok_or(UnknownReason::Memory)
    }

    /// Bytes of capacity the watch lists hold.
    fn watch_bytes(&self) -> usize {
        let entries: usize = self.watches.iter().map(Vec::capacity).sum();
        entries * std::mem::size_of::<ClauseRef>()
    }

    /// The learned-clause trace, dropping the rest of the state first so
    /// that the clauses are not held three times while the trace becomes
    /// the certificate's list.
    fn into_trace(self) -> ClauseTrace {
        self.rup_trace
    }

    /// Whether every literal's value matches its variable's assignment.
    fn values_mirror_assigns(&self) -> bool {
        self.assigns.iter().enumerate().all(|(var, &a)| {
            self.values[lit_pos(var as u32) as usize] == a
                && self.values[lit_neg(var as u32) as usize] == -a
        })
    }

    fn decision_level(&self) -> u32 {
        self.trail_lim.len() as u32
    }

    fn enqueue(&mut self, lit: Lit, reason: Option<ClauseRef>) -> bool {
        let v = self.values[lit as usize];
        if v != 0 {
            return v > 0;
        }
        let level = self.decision_level();
        let Self {
            assigns,
            values,
            levels,
            reasons,
            trail,
            ..
        } = self;
        assign(assigns, values, levels, reasons, trail, lit, level, reason);
        true
    }

    /// Store `clause` and act on it as [`CdclState::attach`] does.
    fn add_clause(&mut self, mut clause: Vec<Lit>) -> Added {
        // Register every variable first: a theory split such as
        // `t <= c \/ t >= c + 1` is the propositional tautology `x \/ !x`, and
        // its atom must still become a decision variable.
        for &l in &clause {
            self.ensure_var(lit_var(l));
        }
        // Deduplicate & check tautology.
        clause.sort_unstable();
        clause.dedup();
        for w in clause.windows(2) {
            if w[0] == lit_not(w[1]) {
                return Added::Tautology;
            }
        }
        if clause.is_empty() {
            return Added::Refuted;
        }
        if clause.len() == 1 {
            // A one-literal clause is never watched, so its literal is
            // asserted at level 0, where no backjump can retract it.
            self.backjump(0);
        }
        let Some(c) = self.clauses.push(&clause) else {
            return Added::Full;
        };
        if clause.len() == 1 {
            if !self.enqueue(clause[0], Some(c)) {
                return Added::Refuted;
            }
            return Added::Stored(c);
        }
        self.attach(c);
        Added::Stored(c)
    }

    /// Store the clause [`CdclState::analyze`] learned, after backjumping,
    /// and assert its first literal; `false` when the arena is full.
    #[must_use]
    fn add_learned(&mut self) -> bool {
        let Some(c) = self.clauses.push(&self.learned) else {
            return false;
        };
        if self.learned.len() == 1 {
            self.enqueue(self.learned[0], Some(c));
        } else {
            self.attach(c);
        }
        true
    }

    /// Watch the two best literals of clause `c` (true, then unassigned,
    /// then false at the highest level) and act on its state: assert the
    /// first literal of a unit clause, or record an all-false clause as the
    /// pending conflict.
    fn attach(&mut self, c: ClauseRef) {
        let rank = |values: &[i8], levels: &[u32], l: Lit| -> u32 {
            match values[l as usize] {
                v if v > 0 => u32::MAX,
                0 => u32::MAX - 1,
                _ => levels[lit_var(l) as usize],
            }
        };
        let clause = self.clauses.lits_mut(c);
        for slot in 0..2 {
            let mut best = slot;
            for k in slot + 1..clause.len() {
                if rank(&self.values, &self.levels, clause[k])
                    > rank(&self.values, &self.levels, clause[best])
                {
                    best = k;
                }
            }
            clause.swap(slot, best);
        }
        for &l in clause.iter() {
            let l = l as usize;
            self.occurrences[l] += 1;
            let list = &mut self.watches[l];
            list.reserve(self.occurrences[l] as usize - list.len());
        }
        let (w0, w1) = (clause[0], clause[1]);
        self.watches[w0 as usize].push(c);
        self.watches[w1 as usize].push(c);
        match (self.values[w0 as usize], self.values[w1 as usize]) {
            (v, _) if v > 0 => {}
            (0, v) if v < 0 => {
                self.enqueue(w0, Some(c));
            }
            (v, _) if v < 0 => self.pending_conflict = Some(c),
            _ => {}
        }
    }

    fn backjump(&mut self, level: u32) {
        while self.decision_level() > level {
            let lim = self.trail_lim.pop().expect("trail_lim non-empty");
            while self.trail.len() > lim {
                let l = self.trail.pop().expect("trail non-empty");
                let var = lit_var(l) as usize;
                self.assigns[var] = 0;
                self.values[l as usize] = 0;
                self.values[lit_not(l) as usize] = 0;
                self.levels[var] = 0;
                self.reasons[var] = None;
                self.order.unassign(var as u32, lit_is_neg(l));
            }
        }
        // Literals still queued below `level` keep their place in the queue.
        self.qhead = self.qhead.min(self.trail.len());
        self.theory_mark = self.theory_mark.min(self.trail.len());
    }

    /// Unit propagation over watched literals, returning the index of a
    /// conflicting clause if any. Visits only the clauses watching a literal
    /// that became false, and never allocates: every watch list already has
    /// capacity for all clauses containing its literal.
    fn propagate(&mut self) -> Option<ClauseRef> {
        if let Some(c) = self.pending_conflict.take() {
            return Some(c);
        }
        let level = self.decision_level();
        let Self {
            clauses,
            assigns,
            values,
            levels,
            reasons,
            trail,
            qhead,
            watches,
            ..
        } = self;
        while *qhead < trail.len() {
            let false_lit = lit_not(trail[*qhead]);
            *qhead += 1;
            let mut ws = std::mem::take(&mut watches[false_lit as usize]);
            let (mut i, mut j) = (0, 0);
            let mut conflict = None;
            while i < ws.len() {
                let ci = ws[i];
                i += 1;
                let clause = clauses.lits_mut(ci);
                if clause[0] == false_lit {
                    clause.swap(0, 1);
                }
                let first = clause[0];
                if values[first as usize] > 0 {
                    ws[j] = ci;
                    j += 1;
                    continue;
                }
                let mut moved = false;
                for k in 2..clause.len() {
                    if values[clause[k] as usize] >= 0 {
                        clause.swap(1, k);
                        watches[clause[1] as usize].push(ci);
                        moved = true;
                        break;
                    }
                }
                if moved {
                    continue;
                }
                ws[j] = ci;
                j += 1;
                if values[first as usize] < 0 {
                    conflict = Some(ci);
                    while i < ws.len() {
                        ws[j] = ws[i];
                        j += 1;
                        i += 1;
                    }
                } else {
                    assign(
                        assigns,
                        values,
                        levels,
                        reasons,
                        trail,
                        first,
                        level,
                        Some(ci),
                    );
                }
            }
            ws.truncate(j);
            watches[false_lit as usize] = ws;
            if conflict.is_some() {
                return conflict;
            }
        }
        None
    }

    /// 1-UIP conflict analysis: leaves the learned clause in
    /// [`CdclState::learned`] and returns the backjump level.
    fn analyze(&mut self, mut confl: ClauseRef) -> u32 {
        let cur_level = self.decision_level();
        // The buffer's capacity is the variable count and the clause holds
        // one literal per variable, so it never grows here.
        let mut learned = std::mem::take(&mut self.learned);
        learned.clear();
        learned.push(0); // Slot 0 reserved for asserting UIP literal.
        let mut counter = 0usize;
        let mut trail_idx = self.trail.len();
        let mut p: Option<Lit> = None;

        loop {
            let clause = self.clauses.lits(confl);
            for &q in clause {
                if Some(q) == p {
                    continue;
                }
                let qv = lit_var(q) as usize;
                if !self.seen[qv] && self.levels[qv] > 0 {
                    self.seen[qv] = true;
                    self.order.bump(qv as u32);
                    if self.levels[qv] >= cur_level {
                        counter += 1;
                    } else {
                        learned.push(q);
                    }
                }
            }
            // Walk back on trail to find the next seen literal at current level.
            loop {
                trail_idx -= 1;
                let t = self.trail[trail_idx];
                if self.seen[lit_var(t) as usize] {
                    p = Some(t);
                    break;
                }
            }
            let pivot = p.expect("pivot exists on trail");
            let pv = lit_var(pivot) as usize;
            self.seen[pv] = false;
            counter -= 1;
            if counter == 0 {
                learned[0] = lit_not(pivot);
                break;
            }
            confl = self.reasons[pv].expect("non-decision literal has reason");
        }

        // Only the lower-level literals of the learned clause remain marked.
        for &l in &learned[1..] {
            self.seen[lit_var(l) as usize] = false;
        }
        self.order.decay();
        let bj_level = if learned.len() == 1 {
            0
        } else {
            learned[1..]
                .iter()
                .map(|&l| self.levels[lit_var(l) as usize])
                .max()
                .unwrap_or(0)
        };
        self.learned = learned;
        bj_level
    }

    /// The literal of the next decision: the most active unassigned
    /// variable in the polarity it last took.
    fn pick_branch_lit(&mut self) -> Option<Lit> {
        self.order
            .next_decision(&self.assigns)
            .map(|(var, negative)| if negative { lit_neg(var) } else { lit_pos(var) })
    }

    /// Add a theory-valid clause found at the current assignment without
    /// leaving the current decision level unless the clause is falsified.
    /// A propositional tautology, such as an integer split over one atom,
    /// only registers its atom as a decision variable. A falsified clause
    /// backjumps to its highest level first, so it reaches propagation as a
    /// conflict with a literal at the current level.
    fn add_theory_clause(&mut self, clause: Vec<Lit>) -> Learned {
        let mut falsified_at = Some(0);
        for &l in &clause {
            self.ensure_var(lit_var(l));
            falsified_at = match falsified_at {
                Some(level) if lit_val(&self.assigns, l) < 0 => {
                    Some(level.max(self.levels[lit_var(l) as usize]))
                }
                _ => None,
            };
        }
        if let Some(level) = falsified_at {
            self.backjump(level);
        }
        // Only a one-literal clause false at level 0 fails to attach, short
        // of a full arena.
        match self.add_clause(clause) {
            Added::Stored(_) | Added::Tautology => Learned::Searching,
            Added::Refuted => {
                self.rup_trace.push(&[]);
                Learned::Refuted
            }
            Added::Full => Learned::Stopped(UnknownReason::Capacity),
        }
    }
}

/// Union-find over terms. With `UNDO` it can retract its latest unions:
/// it unites by size without path compression, so each union changes one
/// parent link. Without, it compresses paths and is reset as a whole.
struct UnionFind<const UNDO: bool> {
    parent: Vec<u32>,
    /// With `UNDO`: the size of each root's class, the occurrences of its
    /// terms as application arguments, and the root each union attached to
    /// another, in order.
    size: Vec<u32>,
    uses: Vec<u32>,
    merged: Vec<u32>,
}

impl<const UNDO: bool> UnionFind<UNDO> {
    /// Singleton classes of `n` terms, none used as an argument.
    fn new(n: usize) -> Self {
        let m = if UNDO { n } else { 0 };
        Self {
            parent: (0..n as u32).collect(),
            size: vec![1; m],
            uses: vec![0; m],
            merged: Vec::with_capacity(m),
        }
    }
    fn reset(&mut self) {
        for (i, p) in self.parent.iter_mut().enumerate() {
            *p = i as u32;
        }
    }
    fn find(&mut self, mut x: u32) -> u32 {
        if UNDO {
            return class_root(&self.parent, x);
        }
        while self.parent[x as usize] != x {
            let p = self.parent[x as usize];
            self.parent[x as usize] = self.parent[p as usize];
            x = p;
        }
        x
    }
    fn union(&mut self, a: u32, b: u32) -> bool {
        let (mut ra, mut rb) = (self.find(a), self.find(b));
        if ra == rb {
            return false;
        }
        if UNDO {
            if self.size[ra as usize] < self.size[rb as usize] {
                std::mem::swap(&mut ra, &mut rb);
            }
            self.size[ra as usize] += self.size[rb as usize];
            self.uses[ra as usize] += self.uses[rb as usize];
            self.merged.push(rb);
        }
        self.parent[rb as usize] = ra;
        true
    }
    /// Retract every union after the first `unions`.
    fn undo_to(&mut self, unions: usize) {
        while self.merged.len() > unions {
            let Some(rb) = self.merged.pop() else { break };
            let ra = self.parent[rb as usize] as usize;
            self.size[ra] -= self.size[rb as usize];
            self.uses[ra] -= self.uses[rb as usize];
            self.parent[rb as usize] = rb;
        }
    }
    #[cfg(test)]
    fn same(&mut self, a: u32, b: u32) -> bool {
        self.find(a) == self.find(b)
    }
}

/// The root of `x`'s class under the parent links `parent`, which it leaves
/// unchanged.
fn class_root(parent: &[u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        x = parent[x as usize];
    }
    x
}

/// When the CDCL(T) search runs congruence closure.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CongruenceMode {
    /// At each complete Boolean assignment, from scratch.
    #[default]
    Complete,
    /// After each propagation fixpoint, kept across checks and retracted
    /// with the trail, so congruence conflicts are found before the
    /// assignment is complete.
    Early,
}

/// How the CDCL(T) search runs. No two choices give different answers;
/// they differ in the path the search takes, and so in its time and in
/// whether it reaches a limit first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CdclOptions {
    pub congruence: CongruenceMode,
    /// Seed of the decision order: it breaks ties between variables of
    /// equal activity. Seed 0 breaks them by variable index.
    pub seed: u64,
}

/// Decide a [`RefinementVc`] as [`check_vc_cdcl_with`] does with the default
/// [`CdclOptions`].
pub fn check_vc_cdcl(vc: &RefinementVc, limits: SolveLimits) -> Result<CheckResult, UfidlError> {
    check_vc_cdcl_with(vc, limits, CdclOptions::default())
}

/// Decide a [`RefinementVc`] using full CDCL(T) Boolean learning + `QF_UFLIA`
/// theory checking, returning either a verified counterexample model or an
/// independently checkable [`UnsatProof::CdclTheory`].
pub fn check_vc_cdcl_with(
    vc: &RefinementVc,
    limits: SolveLimits,
    options: CdclOptions,
) -> Result<CheckResult, UfidlError> {
    Ok(single(vc, limits, options)?.result)
}

/// [`check_vc_cdcl_with`], with the reason when there is no answer.
pub(crate) fn single(
    vc: &RefinementVc,
    limits: SolveLimits,
    options: CdclOptions,
) -> Result<Ended, UfidlError> {
    solo(vc, limits, options, None)
}

/// The result of a check, with the reason when it has no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ended {
    pub(crate) result: CheckResult,
    pub(crate) unknown: Option<UnknownReason>,
}

impl Ended {
    /// `result`, which has no answer only because of `reason`.
    pub(crate) fn new(result: CheckResult, reason: UnknownReason) -> Self {
        let unknown = matches!(result, CheckResult::BudgetExceeded { .. }).then_some(reason);
        Self { result, unknown }
    }
}

/// What ends a search without an answer.
enum Halt {
    Stopped(CheckStats, UnknownReason),
    Failed(UfidlError),
}

impl Halt {
    /// A failed internal invariant of the search.
    fn internal(why: &'static str) -> Self {
        Self::Failed(internal(why))
    }
}

/// A search on the wide route, whose integer splits beyond
/// [`MAX_BOUND_ABS`] are written with `units`.
pub(crate) fn check_vc_cdcl_wide(
    vc: &RefinementVc,
    limits: SolveLimits,
    options: CdclOptions,
    units: WideUnits<'_>,
) -> Result<Ended, UfidlError> {
    run(vc, limits, options, None, Some(units))
}

/// One search over narrow integers from setup to its answer or limit. A
/// `control`'s cancel flag ends it as a passed deadline does and is read where
/// the deadline is; a cancelled search records no reason, and the caller that
/// set the flag has the other's answer. A control that takes turns with
/// another search is offered the turn at each restart.
fn solo(
    vc: &RefinementVc,
    limits: SolveLimits,
    options: CdclOptions,
    control: Option<&Control<'_>>,
) -> Result<Ended, UfidlError> {
    run(vc, limits, options, control, None)
}

fn run(
    vc: &RefinementVc,
    limits: SolveLimits,
    options: CdclOptions,
    control: Option<&Control<'_>>,
    wide: Option<WideUnits<'_>>,
) -> Result<Ended, UfidlError> {
    let (result, unknown) = match search(vc, limits, options, control, wide) {
        Ok(result) => (result, None),
        Err(Halt::Stopped(stats, why)) => (CheckResult::BudgetExceeded { stats }, Some(why)),
        Err(Halt::Failed(error)) => return Err(error),
    };
    Ok(Ended { result, unknown })
}

/// Everything one search builds, owned together so that a search ended past
/// its deadline frees it on one background thread.
struct Store {
    atoms: AtomTable,
    cdcl: CdclState,
    lemmas: Vec<TheoryLemma>,
    splits: Vec<SplitKind>,
    theory: Option<Tableau>,
    euf: Option<Euf>,
    order: Vec<u32>,
}

impl Store {
    /// The learned-clause trace, dropping the rest of the state first, as
    /// [`CdclState::into_trace`] does.
    fn into_trace(self) -> ClauseTrace {
        let Self { cdcl, .. } = self;
        cdcl.into_trace()
    }
}

/// Encode `vc`, add its clauses and build the tableau, and return the search
/// state; the error is the search's result when the setup already ends it.
/// The deadline is read between formulas, every [`SETUP_CLAUSES`] clauses
/// and through the tableau's setup, and past it what was built is freed on a
/// background thread. Kept out of [`search`] so that the search loop's code
/// does not change with it.
#[inline(never)]
fn setup(
    vc: &RefinementVc,
    limits: SolveLimits,
    options: CdclOptions,
    governor: &Governor<'_>,
    stats: &mut CheckStats,
) -> Result<LateFree<Store>, Result<CheckResult, Halt>> {
    let stopped = |stats: &CheckStats, reason| Err(Err(Halt::Stopped(*stats, reason)));
    // Intern all atoms from assumptions /\ !goal first so atom vars are 0..n_atoms.
    let mut atoms = AtomTable::new();
    let Some(init_clauses) = encode_vc_until(vc, &mut atoms, |_, _| {}, limits.deadline) else {
        drop(LateFree::new(atoms, limits.deadline));
        return stopped(stats, governor.cause());
    };
    let total_vars = atoms.num_vars();

    // The arena holds the input clauses without growing; it is charged
    // here, and each learned clause is charged for the capacity it adds.
    let clause_words = init_clauses.iter().map(|c| c.len() + 1).sum();
    // The whole search state is freed on one background thread when a search
    // ends past its deadline, so the caller's answer does not wait for it.
    let mut store = LateFree::new(
        Store {
            atoms,
            cdcl: CdclState::new(total_vars, options.seed, clause_words),
            lemmas: Vec::new(),
            splits: Vec::new(),
            theory: None,
            euf: None,
            order: Vec::new(),
        },
        limits.deadline,
    );
    let Store {
        atoms: table,
        cdcl,
        theory,
        ..
    } = &mut *store;
    let mut add = |c| match cdcl.add_clause(c) {
        Added::Stored(_) | Added::Tautology => None,
        Added::Full => Some(stopped(stats, UnknownReason::Capacity)),
        Added::Refuted => Some(Err(Ok(CheckResult::Valid {
            proof: UnsatProof::CdclTheory {
                lemmas: Vec::new(),
                splits: Vec::new(),
                rup_clauses: vec![Vec::new()],
            },
            stats: *stats,
        }))),
    };
    let mut clauses = init_clauses.into_iter();
    if limits.deadline.is_none() {
        for c in clauses.by_ref() {
            if let Some(done) = add(c) {
                return done;
            }
        }
    } else {
        for (i, c) in clauses.by_ref().enumerate() {
            if let Some(done) = add(c) {
                return done;
            }
            if i % SETUP_CLAUSES == SETUP_CLAUSES - 1 && governor.expired() {
                drop(LateFree::new(clauses, limits.deadline));
                return stopped(stats, governor.cause());
            }
        }
    }
    // The emptied clause list goes before the tableau allocates, as the
    // allocator's later work depends on the order.
    drop(clauses);

    // Build theory state after initial clauses so their refutation never builds it.
    // The search charges the tableau with the clauses once it is built. One
    // that will not fit is refused here, before it is allocated.
    let held = cdcl.clauses.capacity_bytes() + cdcl.watch_bytes();
    let admit = |bytes: usize| bytes.saturating_add(held) <= governor.room();
    let tableau = match Tableau::new_until(vc.terms.len(), table, limits.deadline, admit) {
        Ok(tableau) => tableau,
        Err(Unbuilt::Exhausted) => return stopped(stats, exhausted(governor)),
        Err(Unbuilt::Memory) => return stopped(stats, UnknownReason::Memory),
    };
    *theory = Some(tableau);
    Ok(store)
}

fn search(
    vc: &RefinementVc,
    limits: SolveLimits,
    options: CdclOptions,
    control: Option<&Control<'_>>,
    wide: Option<WideUnits<'_>>,
) -> Result<CheckResult, Halt> {
    vc.validate().map_err(Halt::Failed)?;
    let n_terms = vc.terms.len();

    let mut governor = Governor::new(limits, control);
    let mut stats = CheckStats::default();
    let mut store = match setup(vc, limits, options, &governor, &mut stats) {
        Ok(store) => store,
        Err(done) => return done,
    };
    let Store {
        atoms: table,
        cdcl,
        lemmas: theory_lemmas,
        splits,
        theory: theory_slot,
        euf: euf_slot,
        order,
    } = &mut *store;
    let mut restarts = 0u32;
    let mut conflicts_to_restart = RESTART_UNIT;
    let theory = theory_slot.as_mut().expect("setup builds the tableau");
    if wide.is_some() {
        theory.prepare_wide();
    }
    // The powers of 2^32 that a check defines reach its longest constant.
    if wide.is_some_and(|w| 32 * (w.powers.len() as u64 - 1) >= MAX_RAT_BITS) {
        theory.limit_big_work();
    }
    // The congruence mode is chosen here, once for the run.
    let euf = euf_slot.insert(Euf::new(vc, table, options.congruence));
    *order = Vec::with_capacity(if wide.is_some() { n_terms } else { 0 });
    let mut tracked_bytes = 0;
    if let Congruence::Early(kept) = &mut euf.closure {
        tracked_bytes = kept.track(table);
    }

    // The tableau's rows, pool and literal tables, the input clause arena
    // and the input clauses' watch lists are charged once, at setup.
    let setup = theory.reserved_bytes() + tracked_bytes + order.capacity() * size_of::<u32>();
    if governor.charge(setup + cdcl.clauses.capacity_bytes() + cdcl.watch_bytes()) {
        return Err(Halt::Stopped(stats, governor.cause()));
    }

    loop {
        if let Some(confl) = cdcl.propagate() {
            if cdcl.decision_level() == 0 {
                return Ok(CheckResult::Valid {
                    proof: UnsatProof::CdclTheory {
                        lemmas: std::mem::take(theory_lemmas),
                        splits: std::mem::take(splits),
                        rup_clauses: LateFree::into_inner(store).into_trace().into_clauses(),
                    },
                    stats,
                });
            }
            let bj = cdcl.analyze(confl);
            if let Err(why) = cdcl.admit_clause(&mut governor, 0, cdcl.learned.len(), true) {
                return Err(Halt::Stopped(stats, why));
            }
            cdcl.rup_trace.push(&cdcl.learned);
            conflicts_to_restart = conflicts_to_restart.saturating_sub(1);
            cdcl.backjump(bj);
            if !cdcl.add_learned() {
                return Err(Halt::Stopped(stats, UnknownReason::Capacity));
            }
            continue;
        }

        // Assert the bounds of newly assigned literals and check them, then
        // in early mode the equalities congruence closure derives from them.
        let low = std::mem::replace(&mut cdcl.theory_mark, usize::MAX);
        if let Congruence::Early(kept) = &mut euf.closure {
            kept.undo(low);
        }
        let mut outcome = theory.sync(&cdcl.trail, low).and_then(|()| {
            theory.check_until(
                &mut stats.simplex_pivots,
                limits.max_simplex_pivots,
                limits.deadline,
            )
        });
        if let (Congruence::Early(kept), true) = (&mut euf.closure, outcome.is_ok()) {
            outcome = kept.step(
                &mut euf.sigs,
                &cdcl.trail,
                &cdcl.assigns,
                theory,
                &mut stats,
                limits,
            );
        }
        match outcome {
            Ok(()) => {}
            Err(Stop::Exhausted) => match make_room(theory, table, cdcl, &mut governor) {
                None => continue,
                Some(why) => return Err(Halt::Stopped(stats, why)),
            },
            Err(Stop::Internal(why)) => return Err(Halt::internal(why)),
            Err(Stop::Conflict(c)) => {
                // Bounds asserted from literals need no congruence steps;
                // only early mode holds congruence equalities here.
                let (clause, lemma) =
                    theory_conflict(theory, c, table, |used, lits| match &euf.closure {
                        Congruence::Early(kept) => {
                            kept.graph.explain(vc, &kept.congruences, used, lits)
                        }
                        Congruence::Complete(_) => None,
                    })
                    .map_err(Halt::internal)?;
                conflicts_to_restart = conflicts_to_restart.saturating_sub(1);
                match learn_theory_conflict(cdcl, &mut governor, theory_lemmas, clause, lemma) {
                    Learned::Stopped(why) => return Err(Halt::Stopped(stats, why)),
                    Learned::Refuted => {
                        return Ok(CheckResult::Valid {
                            proof: UnsatProof::CdclTheory {
                                lemmas: std::mem::take(theory_lemmas),
                                splits: std::mem::take(splits),
                                rup_clauses: LateFree::into_inner(store)
                                    .into_trace()
                                    .into_clauses(),
                            },
                            stats,
                        })
                    }
                    Learned::Searching => continue,
                }
            }
        }

        if conflicts_to_restart == 0 {
            restarts += 1;
            conflicts_to_restart = luby(restarts) * RESTART_UNIT;
            cdcl.backjump(0);
            // A search that takes turns with another offers the turn here,
            // at level 0, and goes on when it has the turn again.
            if let Some(control) = governor.control {
                let work = Work {
                    decisions: stats.branches_explored,
                    pivot_work: theory.pivot_work(),
                    congruence_steps: stats.congruence_steps,
                    learned: governor.learned,
                    bytes: governor.bytes,
                };
                let Some(epoch) = control.turn(work) else {
                    return Err(Halt::Stopped(stats, UnknownReason::NotRecorded));
                };
                if let Some(epoch) = epoch {
                    cdcl.order.diversify(epoch);
                }
            }
        }

        if let Some(lit) = cdcl.pick_branch_lit() {
            stats.branches_explored = stats.branches_explored.saturating_add(1);
            if stats.branches_explored > limits.max_branches {
                return Err(Halt::Stopped(stats, UnknownReason::Capacity));
            }
            cdcl.trail_lim.push(cdcl.trail.len());
            cdcl.enqueue(lit, None);
            continue;
        }

        // Complete Boolean model: the bounds are feasible; check congruence,
        // integrality, disequalities and functional consistency.
        debug_assert!(cdcl.values_mirror_assigns());
        if governor.expired() {
            return Err(Halt::Stopped(stats, governor.cause()));
        }
        let check = check_assignment(
            wide,
            vc,
            &cdcl.assigns,
            table,
            theory,
            euf,
            order,
            limits,
            &mut stats,
        );
        match check {
            TheoryCheck::Sat => {
                let model = ModelCertificate::narrow(euf.vals.clone());
                return Ok(CheckResult::Invalid { model, stats });
            }
            TheoryCheck::WideModel(model) => return Ok(CheckResult::Invalid { model, stats }),
            TheoryCheck::Stopped(UnknownReason::Capacity) => {
                match make_room(theory, table, cdcl, &mut governor) {
                    None => continue,
                    Some(why) => return Err(Halt::Stopped(stats, why)),
                }
            }
            TheoryCheck::Stopped(reason) => return Err(Halt::Stopped(stats, reason)),
            TheoryCheck::Internal(why) => return Err(Halt::internal(why)),
            TheoryCheck::Conflict {
                blocking_clause,
                lemma,
            } => {
                conflicts_to_restart = conflicts_to_restart.saturating_sub(1);
                match learn_theory_conflict(
                    cdcl,
                    &mut governor,
                    theory_lemmas,
                    blocking_clause,
                    lemma,
                ) {
                    Learned::Stopped(why) => return Err(Halt::Stopped(stats, why)),
                    Learned::Refuted => {
                        return Ok(CheckResult::Valid {
                            proof: UnsatProof::CdclTheory {
                                lemmas: std::mem::take(theory_lemmas),
                                splits: std::mem::take(splits),
                                rup_clauses: LateFree::into_inner(store)
                                    .into_trace()
                                    .into_clauses(),
                            },
                            stats,
                        })
                    }
                    Learned::Searching => {}
                }
            }
            TheoryCheck::TautologyClause { clause, split } => {
                // An integer split, disequality trichotomy or congruence case
                // split: valid in the theory, so the search continues here.
                // Charge the split, its new atoms and any literal tables the
                // tableau grows for them. New rows come from the tableau's
                // pool, which was charged when it was built.
                let mut reserved = theory.reserved_bytes();
                if theory.register(table).is_err() {
                    // A larger tableau has the split's atoms already, and is
                    // charged.
                    if let Some(why) = make_room(theory, table, cdcl, &mut governor) {
                        return Err(Halt::Stopped(stats, why));
                    }
                    reserved = theory.reserved_bytes();
                }
                let mut bytes = split_bytes(&split, table, cdcl.assigns.len())
                    + theory.reserved_bytes().saturating_sub(reserved);
                if let Congruence::Early(kept) = &mut euf.closure {
                    bytes += kept.track(table);
                }
                splits.push(split);
                if let Err(why) = cdcl.admit_clause(&mut governor, bytes, clause.len(), false) {
                    return Err(Halt::Stopped(stats, why));
                }
                match cdcl.add_theory_clause(clause) {
                    Learned::Searching => {}
                    Learned::Stopped(why) => return Err(Halt::Stopped(stats, why)),
                    Learned::Refuted => {
                        return Ok(CheckResult::Valid {
                            proof: UnsatProof::CdclTheory {
                                lemmas: std::mem::take(theory_lemmas),
                                splits: std::mem::take(splits),
                                rup_clauses: LateFree::into_inner(store)
                                    .into_trace()
                                    .into_clauses(),
                            },
                            stats,
                        })
                    }
                }
            }
        }
        // The cube test reserves its lists at its first trial. A check that
        // ended the search has returned already, so only a search that goes
        // on is charged for them.
        let reserved = theory.take_cube_reservation();
        if reserved > 0 && governor.reserve(reserved) {
            return Err(Halt::Stopped(stats, governor.cause()));
        }
    }
}

/// Go on after `theory` ran out of something. When that was room for its rows
/// ([`Tableau::can_grow`]) it gets twice as much ([`Tableau::grow`]), and the
/// next theory check asserts the whole trail in it; in early mode it also
/// closes the equalities of the trail again, so that their steps are asserted
/// too. The trail, the clauses, the lemmas and every count stay as they are.
///
/// Otherwise returns why the search stops. The new room is charged to the
/// memory ceiling before it is reserved, and a caller that set no ceiling gets
/// a tableau of at most [`FALLBACK_LEARNED_BYTES`], since a reservation past
/// the memory there is would end the process. One function for every such
/// stop, kept out of the search loop, whose propagation has no register to
/// spare.
#[cold]
#[inline(never)]
fn make_room(
    theory: &mut Tableau,
    table: &AtomTable,
    cdcl: &mut CdclState,
    governor: &mut Governor<'_>,
) -> Option<UnknownReason> {
    let held = theory.reserved_bytes();
    let unbounded = governor.max_bytes == u64::MAX;
    if !theory.can_grow() || governor.expired() {
        return Some(exhausted(governor));
    }
    let mut bounded = true;
    let admit = |bytes: usize| {
        bounded = !unbounded || bytes as u64 <= FALLBACK_LEARNED_BYTES;
        bounded && !governor.reserve(bytes.saturating_sub(held))
    };
    match theory.grow(table, admit) {
        Ok(()) => {}
        Err(Unbuilt::Memory) if bounded => return Some(UnknownReason::Memory),
        Err(_) => return Some(exhausted(governor)),
    }
    cdcl.theory_mark = 0;
    None
}

/// What storing a clause did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Added {
    /// Stored; asserted if it is unit, a pending conflict if it is false.
    Stored(ClauseRef),
    /// Not stored: it holds a literal and its negation.
    Tautology,
    /// Empty, or a unit clause false at level 0: the input is refuted.
    Refuted,
    /// Not stored: the arena has no offset left for it.
    Full,
}

/// What learning a theory clause did to the search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Learned {
    /// The search goes on.
    Searching,
    /// The clause is false at level 0: the input is refuted, and the
    /// clause trace ends in the empty clause.
    Refuted,
    /// The clause was not stored, for this reason: a limit was reached, the
    /// system refused the memory, or the arena is full, which is no limit the
    /// caller set.
    Stopped(UnknownReason),
}

/// Record a theory lemma and learn its clause, which every current
/// assignment falsifies, by backjumping one level below the clause's
/// highest level: a clause with one literal there becomes unit, and one
/// with several leaves them open to the next decisions. Every literal of
/// the clause is false, so the highest level is defined; after the
/// backjump the literals below it stay false and the clause is unit or has
/// two open watches. The watched clause blocks the same assignment from
/// recurring, so the search makes progress without analysing the clause
/// as a conflict.
fn learn_theory_conflict(
    cdcl: &mut CdclState,
    governor: &mut Governor<'_>,
    lemmas: &mut Vec<TheoryLemma>,
    clause: Vec<Lit>,
    lemma: TheoryLemma,
) -> Learned {
    let bytes = lemma_bytes(&lemma);
    if let Err(why) = cdcl.admit_clause(governor, bytes, clause.len(), false) {
        return Learned::Stopped(why);
    }
    lemmas.push(lemma);
    let top = clause
        .iter()
        .map(|&l| cdcl.levels[lit_var(l) as usize])
        .max()
        .unwrap_or(0);
    if top == 0 {
        cdcl.rup_trace.push(&[]);
        return Learned::Refuted;
    }
    cdcl.backjump(top - 1);
    match cdcl.add_clause(clause) {
        Added::Stored(_) | Added::Tautology => Learned::Searching,
        Added::Refuted => {
            cdcl.rup_trace.push(&[]);
            Learned::Refuted
        }
        Added::Full => Learned::Stopped(UnknownReason::Capacity),
    }
}

/// The blocking clause and Farkas lemma of an arithmetic conflict.
/// `congruences` turns the congruence steps whose equalities the conflict
/// uses into the steps to replay, adding their premise literals.
fn theory_conflict(
    theory: &Tableau,
    conflict: Conflict,
    table: &AtomTable,
    congruences: impl FnOnce(&BTreeSet<u32>, &mut BTreeSet<Lit>) -> Option<Vec<CongruenceStep>>,
) -> Result<(Vec<Lit>, TheoryLemma), &'static str> {
    let (mut lits, mut steps) = (BTreeSet::new(), BTreeSet::new());
    let terms = theory.explain(conflict, &mut lits, &mut steps);
    let congruences = if steps.is_empty() {
        Vec::new()
    } else {
        congruences(&steps, &mut lits).ok_or("a congruence step has no explanation")?
    };
    let clause = lits.iter().map(|&l| lit_not(l)).collect();
    let premises = lits.iter().filter_map(|&l| table.atom_of(l)).collect();
    Ok((
        clause,
        TheoryLemma {
            premises,
            proof: UnsatProof::Farkas { congruences, terms },
        },
    ))
}

/// The error for a failed internal invariant of the CDCL(T) search.
fn internal(why: &'static str) -> UfidlError {
    UfidlError(format!("internal error in the CDCL(T) search: {why}"))
}

/// Bytes one split atom adds across the atom table, the Boolean state and
/// the tableau's literal tables, rounded up: its atom twice (stored and
/// indexed), two watch lists, and per-variable and per-literal records.
/// Vectors and maps that grow by doubling may hold twice this.
const VAR_BYTES: usize =
    2 * std::mem::size_of::<Atom>() + 2 * std::mem::size_of::<Vec<u32>>() + 160;

/// Heap bytes of a linear term list, at capacity.
fn terms_bytes(terms: &Vec<(u32, i64)>) -> usize {
    terms.capacity() * std::mem::size_of::<(u32, i64)>()
}

/// Heap bytes of an atom, at capacity.
fn atom_heap_bytes(atom: &Atom) -> usize {
    match atom {
        Atom::LinearLe { terms, .. } => terms_bytes(terms),
        _ => 0,
    }
}

/// Bytes a split adds apart from its clause, which
/// [`CdclState::clause_bytes`] charges: the split record, at twice its size because the list
/// grows by doubling, with its term list; and each atom variable from
/// `first_new_var` on, with its term list stored and indexed.
fn split_bytes(split: &SplitKind, table: &AtomTable, first_new_var: usize) -> usize {
    let split_heap = match split {
        SplitKind::LinearBranch { terms, .. } => terms_bytes(terms),
        _ => 0,
    };
    let atoms: usize = (first_new_var..table.num_vars())
        .map(|var| 2 * VAR_BYTES + 2 * table.atom(var as u32).map_or(0, atom_heap_bytes))
        .sum();
    2 * std::mem::size_of::<SplitKind>() + split_heap + atoms
}

/// Bytes a theory lemma adds apart from its clause, which
/// [`CdclState::clause_bytes`] charges: the lemma record, at twice its size because
/// the list grows by doubling; its premises; and its Farkas proof, with each
/// term's list and the digits of a multiplier too large for 64 bits. Every
/// list is counted at capacity; multiplier digits are counted at length,
/// which is exact for the freshly built multipliers a lemma holds.
pub(crate) fn lemma_bytes(lemma: &TheoryLemma) -> usize {
    let premises = lemma.premises.capacity() * std::mem::size_of::<Atom>()
        + lemma.premises.iter().map(atom_heap_bytes).sum::<usize>();
    let proof = match &lemma.proof {
        UnsatProof::Farkas { congruences, terms } => {
            congruences.capacity() * std::mem::size_of::<CongruenceStep>()
                + terms.capacity() * std::mem::size_of::<FarkasTerm>()
                + terms
                    .iter()
                    .map(|t| terms_bytes(&t.terms) + t.multiplier.heap_bytes())
                    .sum::<usize>()
        }
        _ => 0,
    };
    2 * std::mem::size_of::<TheoryLemma>() + premises + proof
}

/// Input clauses added between reads of the deadline; a power of two.
const SETUP_CLAUSES: usize = 1 << 12;

/// Why a theory check that ran out of room stopped: past the deadline, which
/// the tableau reads between pivots, the governor's cause; otherwise
/// capacity.
#[cold]
fn exhausted(governor: &Governor<'_>) -> UnknownReason {
    if governor.expired() {
        governor.cause()
    } else {
        UnknownReason::Capacity
    }
}

/// Learned-memory ceiling and deadline from [`SolveLimits`], charged when a
/// clause or lemma is learned and checked before each theory check, never
/// inside propagation. A control's cancel flag, when there is one, is read
/// wherever the deadline is.
struct Governor<'a> {
    bytes: u64,
    max_bytes: u64,
    learned: u32,
    deadline: Option<std::time::Instant>,
    control: Option<&'a Control<'a>>,
}

impl<'a> Governor<'a> {
    fn new(limits: SolveLimits, control: Option<&'a Control<'a>>) -> Self {
        Self {
            bytes: 0,
            max_bytes: limits.max_learned_bytes,
            learned: 0,
            deadline: limits.deadline,
            control,
        }
    }

    /// Whether the search was cancelled or the deadline has passed. A
    /// cancellation only has to be seen eventually, so the load is relaxed.
    fn expired(&self) -> bool {
        self.control.is_some_and(Control::cancelled)
            || self
                .deadline
                .is_some_and(|d| std::time::Instant::now() >= d)
    }

    /// Bytes left under the memory ceiling.
    fn room(&self) -> usize {
        usize::try_from(self.max_bytes.saturating_sub(self.bytes)).unwrap_or(usize::MAX)
    }

    /// Add `bytes` of workspace reserved during the search, which is not a
    /// learned clause, so neither the clause count nor the clock is read;
    /// `true` when the ceiling is passed.
    fn reserve(&mut self, bytes: usize) -> bool {
        self.bytes = self.bytes.saturating_add(bytes as u64);
        self.bytes > self.max_bytes
    }

    /// Record `bytes` of learned storage; `true` when a limit is reached.
    #[inline]
    fn charge(&mut self, bytes: usize) -> bool {
        self.bytes = self.bytes.saturating_add(bytes as u64);
        if self.bytes > self.max_bytes {
            return true;
        }
        self.learned = self.learned.wrapping_add(1);
        self.learned & (DEADLINE_STRIDE - 1) == 0 && self.expired()
    }

    /// Why [`Governor::charge`] or [`Governor::expired`] stopped the search.
    /// Only this search adds to `bytes`, and `charge` reads the clock only
    /// while they are within the ceiling, so neither cause can become the
    /// other by the time this is called. A cancel flag is never taken back.
    /// One set since the deadline passed hides the timeout, of a search
    /// whose result is not used.
    #[cold]
    fn cause(&self) -> UnknownReason {
        if self.bytes > self.max_bytes {
            UnknownReason::Memory
        } else if self.control.is_some_and(Control::cancelled) {
            UnknownReason::NotRecorded
        } else {
            UnknownReason::Timeout
        }
    }
}

enum TheoryCheck {
    /// Every theory holds; the model is the workspace's values.
    Sat,
    /// As `Sat`, with values that do not all fit `i64`.
    WideModel(ModelCertificate),
    Conflict {
        blocking_clause: Vec<Lit>,
        lemma: TheoryLemma,
    },
    /// A clause valid in integer arithmetic: the disjuncts of `split`.
    TautologyClause { clause: Vec<Lit>, split: SplitKind },
    /// The search cannot go on, unless the tableau can grow.
    Stopped(UnknownReason),
    /// An internal invariant failed.
    Internal(&'static str),
}

/// Check a complete assignment whose arithmetic bounds `theory` holds and
/// has found feasible: assert the equalities congruence closure derives
/// (in early mode [`Closure::step`] has asserted them already), then
/// check integrality, disequalities and functional consistency of the
/// resulting values.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn check_assignment(
    wide: Option<WideUnits<'_>>,
    vc: &RefinementVc,
    assigns: &[i8],
    table: &mut AtomTable,
    theory: &mut Tableau,
    euf: &mut Euf,
    order: &mut Vec<u32>,
    limits: SolveLimits,
    stats: &mut CheckStats,
) -> TheoryCheck {
    match wide {
        Some(units) => check_theory_conjunction::<true>(
            vc,
            assigns,
            table,
            theory,
            euf,
            order,
            limits,
            stats,
            Some(units),
        ),
        None => check_theory_conjunction::<false>(
            vc, assigns, table, theory, euf, order, limits, stats, None,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn check_theory_conjunction<const WIDE: bool>(
    vc: &RefinementVc,
    assigns: &[i8],
    table: &mut AtomTable,
    theory: &mut Tableau,
    euf: &mut Euf,
    order: &mut Vec<u32>,
    limits: SolveLimits,
    stats: &mut CheckStats,
    units: Option<WideUnits<'_>>,
) -> TheoryCheck {
    let value = |lit: Lit| lit_val(assigns, lit) > 0;

    let Euf {
        sigs,
        closure,
        vals,
        split_counts,
        trichotomies,
        apart_at,
    } = euf;
    let mark = theory.mark();
    // 1. Congruence closure over the true equalities and the pairs with
    // `a - b <= 0` and `b - a <= 0` both true, then
    // 2. arithmetic with the congruence equalities, retracted afterwards.
    // Early mode holds both already. The rest reads either closure through
    // the parts they share.
    let (outcome, parent, graph, congruences) = match closure {
        Congruence::Complete(c) => {
            c.rebuild(assigns, table, sigs, stats);
            let outcome = c.assert_from(0, theory, stats, limits);
            (outcome, &c.uf.parent[..], &c.graph, &c.congruences[..])
        }
        Congruence::Early(c) => (Ok(()), &c.uf.parent[..], &c.graph, &c.congruences[..]),
    };
    vals.clear();
    let mut fractional = None;
    let mut wide_model = false;
    let mut wide_certificate = None;
    if outcome.is_ok() {
        for t in 0..vc.terms.len() as u32 {
            let v = theory.value(t);
            match v.to_i64_exact() {
                Some(iv) => vals.push(iv),
                None if WIDE && v.is_integer() => {
                    wide_model = true;
                    vals.push(0);
                }
                None => {
                    // A wide search splits a fraction of big parts in `wide::big_fraction`.
                    let big = WIDE && matches!(v.parts(), crate::rat::RatParts::Big(..));
                    fractional = Some((t, v.floor_i64(), big));
                    break;
                }
            }
        }
        if WIDE && wide_model && fractional.is_none() {
            wide_certificate = Some(wide_model_certificate(theory, vals));
            number_values(theory, order, vals);
        }
    }
    // A term split repeatedly, or far from zero, in an equality: rounding
    // the parameters of the integer solutions of the equalities around it
    // may give integer values within every bound, which end the check here,
    // and otherwise a parameter gives a split. A wide search does so for a
    // value of big parts too, and splits as `wide` says when no form does.
    let mut lattice = None;
    // A term split repeatedly: the cube test may give integer values within
    // every bound, which end the check here. At four splits of the term and
    // every doubling after, before the lattice path at the same counts.
    // Values that a disequality or a function then splits on count as a
    // split of the term, so that the next check does not repeat the trial.
    // The trial refuses a tableau that holds a value beyond 64 bits.
    if let (Some((t_idx, _, false)), Ok(())) = (fractional, &outcome) {
        let count = split_counts[t_idx as usize];
        if count >= CUBE_SPLITS && count.is_power_of_two() {
            let room = limits
                .max_simplex_pivots
                .saturating_sub(stats.simplex_pivots);
            match theory.cube_values(vals, &mut stats.simplex_pivots, room, limits.deadline) {
                Ok(true) => {
                    split_counts[t_idx as usize] += 1;
                    fractional = None;
                }
                Ok(false) => {}
                Err(Stop::Internal(why)) => return TheoryCheck::Internal(why),
                Err(_) => return TheoryCheck::Stopped(UnknownReason::Capacity),
            }
        }
    }
    if let Some((t_idx, floor, big)) = fractional.filter(|f| WIDE || !f.2) {
        let count = split_counts[t_idx as usize];
        let far = big || floor.is_none_or(|f| f.unsigned_abs() >= LATTICE_FAR);
        // At eight splits of the term and every doubling after, so the
        // work stays logarithmic in the splits of a long search.
        if (count >= LATTICE_SPLITS && count.is_power_of_two()) || far {
            // A wide value is split far from zero, where splits on single
            // terms rarely end, so a wide search cuts at once.
            lattice = theory.lattice_direction(t_idx, WIDE || count >= CUT_SPLITS, units);
            if lattice.as_ref().is_some_and(|l| !l.1) && theory.round_values(vals) {
                fractional = None;
            }
        }
    }
    // Disequalities that have split often: move the terms apart at once, if
    // their bounds let them. The congruence equalities are still asserted, so
    // the values keep them too.
    if !WIDE && fractional.is_none() && outcome.is_ok() && *trichotomies >= *apart_at {
        let mut pairs = Vec::with_capacity(table.equalities.len());
        pairs.extend(table.equalities.iter().filter_map(|&var| {
            let (neq_lit, lhs, rhs) = disequality(table, var)?;
            value(neq_lit).then_some((lhs, rhs))
        }));
        let equal = |&(a, b): &(u32, u32)| vals[a as usize] == vals[b as usize];
        if pairs.iter().any(equal) {
            *apart_at = trichotomies.saturating_mul(2);
            theory.move_apart(vals, &pairs);
        }
    }
    let conflict = match outcome {
        Ok(()) => None,
        Err(Stop::Exhausted) => Some(TheoryCheck::Stopped(UnknownReason::Capacity)),
        Err(Stop::Internal(why)) => Some(TheoryCheck::Internal(why)),
        Err(Stop::Conflict(c)) => Some(
            match theory_conflict(theory, c, table, |used, lits| {
                graph.explain(vc, congruences, used, lits)
            }) {
                Ok((blocking_clause, lemma)) => TheoryCheck::Conflict {
                    blocking_clause,
                    lemma,
                },
                Err(why) => TheoryCheck::Internal(why),
            },
        ),
    };
    theory.undo_to(mark);
    if let Some(result) = conflict {
        return result;
    }
    if let Some((t_idx, floor, big)) = fractional {
        // A wide search takes a split of the equalities around the term that
        // refutes them. One on a free form takes turns with the split on the
        // term, since either alone can go on without end where the other
        // closes the search; a value beyond 64 bits has only a few splits on
        // the term, so it takes the form whenever there is one.
        if WIDE {
            let turn = split_counts[t_idx as usize].is_multiple_of(2);
            let split = lattice.take().filter(|l| l.1 || turn || floor.is_none());
            if let Some(((terms, floor), _)) = split {
                if let Some(split) = linear_branch(table, vc.terms.len() as u32, terms, floor) {
                    split_counts[t_idx as usize] += 1;
                    return split;
                }
            }
        }
        // Both sides of the split, `floor` and `floor + 1`, must be in range.
        if WIDE && !floor.is_some_and(|f| (-MAX_BOUND_ABS..MAX_BOUND_ABS).contains(&f)) {
            split_counts[t_idx as usize] += 1;
            let splits = split_counts[t_idx as usize];
            return wide::split(t_idx, splits, theory, units, table, vc.terms.len());
        }
        if big {
            let splits = &mut split_counts[t_idx as usize];
            let n = vc.terms.len();
            if let Some(check) = wide::big_fraction(t_idx, splits, theory, units, table, n) {
                return check;
            }
        }
        let n = vc.terms.len() as u32;
        // A form that the equalities around the term fix at a fraction
        // refutes them at once.
        if let Some(((terms, floor), true)) = lattice.take_if(|l| l.1) {
            if let Some(split) = linear_branch(table, n, terms, floor) {
                return split;
            }
        }
        // A term split repeatedly may be compensated by others in its row
        // or move with the parameters of its equalities: branch on the row's
        // integer part, or on a parameter when the row has no other term.
        split_counts[t_idx as usize] += 1;
        let count = split_counts[t_idx as usize];
        if count > PLAIN_SPLITS {
            // A row whose integer part is the term alone splits as the term
            // does, which an equality around it can undo without end; a
            // parameter of the equalities splits instead, once the term has
            // split as often as starts the lattice path.
            let lattice = lattice.filter(|_| count > LATTICE_SPLITS);
            let row = theory.row_direction(t_idx).filter(|(terms, _)| {
                lattice.is_none() || !matches!(terms[..], [(x, _)] if x == t_idx)
            });
            if let Some((terms, floor)) = row {
                if let Some(split) = linear_branch(table, n, terms, floor) {
                    return split;
                }
            }
            if let Some(((terms, floor), _)) = lattice {
                if let Some(split) = linear_branch(table, n, terms, floor) {
                    return split;
                }
            }
        }
        let Some(floor) = floor else {
            return TheoryCheck::Stopped(UnknownReason::IntegerRange);
        };
        let Some(ceil_neg) = floor.checked_add(1).and_then(i64::checked_neg) else {
            return TheoryCheck::Stopped(UnknownReason::IntegerRange);
        };
        let l1 = table.intern(Atom::DiffLe {
            lhs: t_idx,
            rhs: 0,
            bound: floor,
        });
        let l2 = table.intern(Atom::DiffLe {
            lhs: 0,
            rhs: t_idx,
            bound: ceil_neg,
        });
        return TheoryCheck::TautologyClause {
            clause: vec![l1, l2],
            split: SplitKind::IntegerBranch { term: t_idx, floor },
        };
    }

    // 3. Disequalities: if `vals[lhs] == vals[rhs]`, add lemma `!(lhs != rhs) \/ (lhs < rhs) \/ (rhs < lhs)`.
    let equal_neq = table.equalities.iter().find_map(|&var| {
        let (neq_lit, lhs, rhs) = disequality(table, var)?;
        (value(neq_lit) && vals[lhs as usize] == vals[rhs as usize]).then_some((neq_lit, lhs, rhs))
    });
    if let Some((neq_lit, lhs, rhs)) = equal_neq {
        *trichotomies = trichotomies.saturating_add(1);
        let lt = table.intern(Atom::DiffLe {
            lhs,
            rhs,
            bound: -1,
        });
        let gt = table.intern(Atom::DiffLe {
            lhs: rhs,
            rhs: lhs,
            bound: -1,
        });
        return TheoryCheck::TautologyClause {
            clause: vec![lit_not(neq_lit), lt, gt],
            split: SplitKind::Trichotomy { lhs, rhs },
        };
    }

    // 4. Functional consistency: applications with equal symbols and
    // argument values but different values split on an argument pair that
    // congruence has not merged.
    if let Some((i, j)) = sigs.inconsistent(vals) {
        let pair = sigs
            .args(i)
            .iter()
            .zip(sigs.args(j))
            .find(|(&xa, &xb)| class_root(parent, xa) != class_root(parent, xb));
        if let Some((&xa, &xb)) = pair {
            let lt = table.intern(Atom::DiffLe {
                lhs: xa,
                rhs: xb,
                bound: -1,
            });
            let gt = table.intern(Atom::DiffLe {
                lhs: xb,
                rhs: xa,
                bound: -1,
            });
            let eq_ab = table.intern(Atom::Eq { lhs: xa, rhs: xb });
            return TheoryCheck::TautologyClause {
                clause: vec![lt, gt, eq_ab],
                split: SplitKind::Trichotomy { lhs: xa, rhs: xb },
            };
        }
        // Congruence merged every argument pair, so the two applications
        // were asserted equal and cannot differ.
        return TheoryCheck::Internal("congruent applications have different values");
    }

    if let Some(model) = wide_certificate {
        return TheoryCheck::WideModel(model);
    }
    TheoryCheck::Sat
}

/// The literal of equality variable `var` that makes its two terms differ,
/// and the terms.
#[inline(always)]
fn disequality(table: &AtomTable, var: u32) -> Option<(Lit, u32, u32)> {
    match table.atom(var) {
        Some(&Atom::Neq { lhs, rhs }) => Some((lit_pos(var), lhs, rhs)),
        Some(&Atom::Eq { lhs, rhs }) => Some((lit_neg(var), lhs, rhs)),
        _ => None,
    }
}

/// The split `sum coeff * term <= floor` or `>= floor + 1`, when both atoms
/// are valid over `n` terms.
fn linear_branch(
    table: &mut AtomTable,
    n: u32,
    terms: Vec<(u32, i64)>,
    floor: i64,
) -> Option<TheoryCheck> {
    let le = Atom::LinearLe {
        terms: terms.clone(),
        bound: floor,
    };
    let ge = negate_atom(&le);
    if validate_atom(&le, n).is_err() || validate_atom(&ge, n).is_err() {
        return None;
    }
    let clause = vec![table.intern(le), table.intern(ge)];
    Some(TheoryCheck::TautologyClause {
        clause,
        split: SplitKind::LinearBranch { terms, floor },
    })
}

/// The model of integral tableau values whose narrow ones are `values`.
#[cold]
fn wide_model_certificate(theory: &Tableau, values: &[i64]) -> ModelCertificate {
    let wide = (0..values.len() as u32)
        .filter_map(|t| match theory.value(t).parts() {
            crate::rat::RatParts::Big(num, _) => Some((t, num.clone())),
            crate::rat::RatParts::Small(..) => None,
        })
        .collect();
    ModelCertificate {
        values: values.to_vec(),
        wide,
    }
}

/// Number integral tableau values without copying their wide representations.
fn number_values(theory: &Tableau, order: &mut Vec<u32>, values: &mut [i64]) {
    let compare = |a, b| theory.value(a).cmp(theory.value(b));
    order.clear();
    order.extend(0..values.len() as u32);
    order.sort_unstable_by(|&a, &b| compare(a, b));
    let mut label = 0i64;
    for (i, &term) in order.iter().enumerate() {
        if i > 0 && compare(order[i - 1], term) != std::cmp::Ordering::Equal {
            label += 1;
        }
        values[term as usize] = label;
    }
}

/// An equality of terms `a` and `b` that a true literal makes, once
/// `other` (the second literal of a zero-difference pair, or [`Lit::MAX`])
/// is true too.
#[repr(C)]
#[derive(Clone, Copy)]
struct Merge {
    a: u32,
    b: u32,
    other: Lit,
}
const _: () = assert!(size_of::<Merge>() == 12 && align_of::<Merge>() == 4);

/// No merge: the literal is not an equality.
const NO_MERGE: Merge = Merge {
    a: u32::MAX,
    b: u32::MAX,
    other: Lit::MAX,
};

/// Run `$body` for every equality and zero-difference pair of `$table`
/// after the first `$from.0` equalities and `$from.1` pairs, in table
/// order, with `$lit` bound to its literal, `$a` and `$b` to its terms and
/// `$other` to the pair's second literal or [`Lit::MAX`]. A pair is given
/// once, by its first literal. A macro, so that the body is compiled into
/// each loop with `$other` known for the equalities.
macro_rules! for_each_merge {
    ($table:expr, $from:expr, |$lit:ident, $a:ident, $b:ident, $other:ident| $body:block) => {{
        let (table, from): (&AtomTable, (usize, usize)) = ($table, $from);
        for &var in &table.equalities[from.0..] {
            if let Some(&Atom::Eq { lhs, rhs }) = table.atom(var) {
                let ($lit, $a, $b, $other) = (lit_pos(var), lhs, rhs, Lit::MAX);
                $body
            } else if let Some(&Atom::Neq { lhs, rhs }) = table.atom(var) {
                let ($lit, $a, $b, $other) = (lit_neg(var), lhs, rhs, Lit::MAX);
                $body
            }
        }
        for &($lit, $other, $a, $b) in &table.zero_pairs[from.1..] $body
    }};
}

/// One [`Closure::step`]: it read trail positions `start..len`, after
/// `merges` unions and `steps` congruence steps. `len` is at least 1, so
/// that a step over an empty trail is retracted with the first trail
/// position, as the tableau retracts its bounds.
#[repr(C)]
#[derive(Clone, Copy)]
struct Batch {
    start: u32,
    len: u32,
    merges: u32,
    steps: u32,
}
const _: () = assert!(size_of::<Batch>() == 16 && align_of::<Batch>() == 4);

/// No batch.
const NO_BATCH: u32 = u32::MAX;

/// Workspace of the theory checks beyond the tableau, sized at setup.
struct Euf {
    /// Application terms with their symbols and arguments.
    sigs: Signatures,
    closure: Congruence,
    /// Integer value of each term.
    vals: Vec<i64>,
    /// Integer splits on each term so far.
    split_counts: Vec<u32>,
    /// Splits on disequalities of equal values so far, and the count from
    /// which the next check tries [`Tableau::move_apart`] first.
    trichotomies: u32,
    apart_at: u32,
}

/// The congruence closure of the run's mode.
enum Congruence {
    /// Rebuilt at each complete assignment.
    Complete(Closure<false>),
    /// Kept across checks and retracted with the trail.
    Early(Closure<true>),
}

/// Splits on disequalities before a check tries to move their terms apart,
/// and again each time the count has doubled, so the tries stay logarithmic.
const APART_SPLITS: u32 = 64;
/// Splits on one term before it branches on its row's integer part.
const PLAIN_SPLITS: u32 = 2;
/// Splits on one term before its check tries the cube test.
const CUBE_SPLITS: u32 = 4;
/// Splits on one term in an equality before its check reduces the
/// equalities around it, rounds their parameters and may split on one.
const LATTICE_SPLITS: u32 = 8;
/// A fractional value at least this far from zero takes the lattice path
/// at once: a split there would leave the range of integers the search
/// splits, which ends the search.
const LATTICE_FAR: u64 = MAX_BOUND_ABS.unsigned_abs();
/// Splits on one term before a form fixed at a fraction by the equalities
/// around it gives a split whose both sides fail.
const CUT_SPLITS: u32 = 16;

impl Euf {
    fn new(vc: &RefinementVc, table: &AtomTable, mode: CongruenceMode) -> Self {
        let n = vc.terms.len();
        let mut sigs = Signatures::new(vc);
        let literal_merges = table.equalities.len() + table.zero_pairs.len();
        let closure = match mode {
            CongruenceMode::Complete => {
                Congruence::Complete(Closure::new(vc, &mut sigs, literal_merges))
            }
            // Every edge of a kept closure is one union.
            CongruenceMode::Early => Congruence::Early(Closure::new(vc, &mut sigs, 0)),
        };
        Self {
            sigs,
            closure,
            vals: Vec::with_capacity(n),
            split_counts: vec![0; n],
            trichotomies: 0,
            apart_at: APART_SPLITS,
        }
    }
}

/// A congruence closure over the terms: the classes, why each pair of
/// terms was merged, and the congruence steps in order. Without `UNDO` it
/// is rebuilt from an assignment by [`Closure::rebuild`]. With `UNDO` it is
/// kept across theory checks: [`Closure::step`] extends it with the
/// equalities of newly assigned literals and [`Closure::undo`] retracts it
/// with the trail.
struct Closure<const UNDO: bool> {
    uf: UnionFind<UNDO>,
    graph: EqualityGraph,
    congruences: Vec<CongruenceStep>,
    /// With `UNDO`: the merge of each literal, for the equalities and
    /// zero-difference pairs of the atom table counted in `tracked`.
    merges: Vec<Merge>,
    tracked: (usize, usize),
    batches: Vec<Batch>,
    /// Next trail position [`Closure::step`] reads.
    head: usize,
    /// Whether some applications are congruent before any merge.
    twins: bool,
    /// The batch that closed those applications, or [`NO_BATCH`] while the
    /// next step still has to.
    twins_closed: u32,
}

impl<const UNDO: bool> Closure<UNDO> {
    /// A closure with room in its graph for `literal_merges` merges by
    /// literals beside one per term. Kept out of line: inlined into the
    /// search's setup it worsens register allocation in the search loop,
    /// and it runs once per search, so the call costs nothing.
    #[inline(never)]
    fn new(vc: &RefinementVc, sigs: &mut Signatures, literal_merges: usize) -> Self {
        let n = vc.terms.len();
        let mut uf = UnionFind::new(n);
        let mut twins = false;
        if UNDO {
            for term in &vc.terms {
                if let TermDef::App { args, .. } = term {
                    for &x in args {
                        uf.uses[x as usize] += 1;
                    }
                }
            }
            sigs.close(&mut uf, |_, _| twins = true);
            uf.undo_to(0);
        }
        Self {
            uf,
            graph: EqualityGraph::new(n, literal_merges),
            congruences: Vec::with_capacity(n),
            merges: Vec::new(),
            tracked: (0, 0),
            batches: Vec::with_capacity(if UNDO { n + 1 } else { 0 }),
            head: 0,
            twins,
            twins_closed: NO_BATCH,
        }
    }

    /// Close under congruence, recording each step.
    fn close(&mut self, sigs: &mut Signatures, stats: &mut CheckStats) {
        let Self {
            uf,
            graph,
            congruences,
            ..
        } = self;
        sigs.close(uf, |lhs, rhs| {
            let step = CongruenceStep { lhs, rhs };
            graph.add_step(&step);
            congruences.push(step);
            stats.congruence_steps += 1;
        });
    }

    /// Assert the congruence steps from `first` on in `theory` and check it.
    fn assert_from(
        &self,
        first: usize,
        theory: &mut Tableau,
        stats: &mut CheckStats,
        limits: SolveLimits,
    ) -> Result<(), Stop> {
        for (k, step) in self.congruences[first..].iter().enumerate() {
            theory.assert_equal(step.lhs, step.rhs, (first + k) as u32)?;
        }
        theory.check_until(
            &mut stats.simplex_pivots,
            limits.max_simplex_pivots,
            limits.deadline,
        )
    }
}

impl Closure<false> {
    /// Rebuild the closure from the equalities `assigns` makes true.
    fn rebuild(
        &mut self,
        assigns: &[i8],
        table: &AtomTable,
        sigs: &mut Signatures,
        stats: &mut CheckStats,
    ) {
        let value = |lit: Lit| lit_val(assigns, lit) > 0;
        self.uf.reset();
        self.graph
            .clear(table.equalities.len() + table.zero_pairs.len());
        self.congruences.clear();
        for_each_merge!(table, (0, 0), |lit, a, b, other| {
            if value(lit) && (other == Lit::MAX || value(other)) {
                self.uf.union(a, b);
                self.graph.add_lits(a, b, lit, other);
            }
        });
        self.close(sigs, stats);
    }
}

impl Closure<true> {
    /// Prepare [`Closure::step`] for the equality atoms `table` gained
    /// since the last call, and return the bytes the literal table grew
    /// by. Allocates, so it runs at setup and after a split interns atoms,
    /// never inside a step.
    fn track(&mut self, table: &AtomTable) -> usize {
        let reserved = self.merges.capacity();
        self.merges.resize(2 * table.num_vars(), NO_MERGE);
        for_each_merge!(table, self.tracked, |lit, a, b, other| {
            self.merges[lit as usize] = Merge { a, b, other };
            if other != Lit::MAX {
                self.merges[other as usize] = Merge { a, b, other: lit };
            }
        });
        self.tracked = (table.equalities.len(), table.zero_pairs.len());
        (self.merges.capacity() - reserved) * size_of::<Merge>()
    }

    /// Retract the steps that read trail positions at or after `low`.
    fn undo(&mut self, low: usize) {
        while let Some(&batch) = self.batches.last() {
            if batch.len as usize <= low {
                break;
            }
            self.batches.pop();
            if self.batches.len() as u32 == self.twins_closed {
                self.twins_closed = NO_BATCH;
            }
            self.uf.undo_to(batch.merges as usize);
            self.graph
                .truncate(batch.merges as usize, batch.steps as usize);
            self.congruences.truncate(batch.steps as usize);
            self.head = self.head.min(batch.start as usize);
        }
        self.head = self.head.min(low);
    }

    /// Merge the equalities of the literals of `trail` not yet read, close
    /// under congruence when a merge joins two classes that both hold an
    /// application argument (no other merge makes two applications
    /// congruent) or when applications congruent before any merge are
    /// still open, and assert each new congruence in `theory`, which holds
    /// the bounds of all of `trail`. Every recorded edge is one union, so
    /// the union count also counts the graph's edges. Does not allocate:
    /// every batch but the one that closes those applications holds a
    /// union, and the terms allow fewer unions than there are terms.
    fn step(
        &mut self,
        sigs: &mut Signatures,
        trail: &[Lit],
        assigns: &[i8],
        theory: &mut Tableau,
        stats: &mut CheckStats,
        limits: SolveLimits,
    ) -> Result<(), Stop> {
        let open_twins = self.twins && self.twins_closed == NO_BATCH;
        let mut close = open_twins;
        if self.head >= trail.len() && !close {
            return Ok(());
        }
        let batch = Batch {
            start: self.head as u32,
            len: trail.len().max(1) as u32,
            merges: self.uf.merged.len() as u32,
            steps: self.congruences.len() as u32,
        };
        for &lit in &trail[self.head..] {
            let m = self.merges[lit as usize];
            if m.a == u32::MAX || (m.other != Lit::MAX && lit_val(assigns, m.other) <= 0) {
                continue;
            }
            let (ra, rb) = (self.uf.find(m.a), self.uf.find(m.b));
            if ra != rb {
                close |= self.uf.uses[ra as usize] > 0 && self.uf.uses[rb as usize] > 0;
                self.uf.union(ra, rb);
                self.graph.add_lits(m.a, m.b, lit, m.other);
            }
        }
        self.head = trail.len();
        if !close && self.uf.merged.len() as u32 == batch.merges {
            return Ok(());
        }
        if open_twins {
            self.twins_closed = self.batches.len() as u32;
        }
        self.batches.push(batch);
        if !close {
            return Ok(());
        }
        self.close(sigs, stats);
        if self.congruences.len() as u32 == batch.steps {
            return Ok(());
        }
        self.assert_from(batch.steps as usize, theory, stats, limits)
    }
}

#[cfg(test)]
mod tests;
