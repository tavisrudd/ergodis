//! Incremental CDCL(T) Boolean core with 1-UIP conflict learning, theory-lemma
//! injection, and solver-free RUP (Reverse Unit Propagation) proof emission.

use crate::cnf::lit_val;
pub use crate::cnf::{
    lit_is_neg, lit_neg, lit_not, lit_pos, lit_var, AtomTable, Lit, TseitinEncoder,
};
use crate::contract::{
    negate_atom, to_nnf, validate_atom, Atom, CheckResult, CheckStats, CongruenceStep, FarkasTerm,
    ModelCertificate, RefinementVc, SplitKind, TermDef, TheoryLemma, UfidlError, UnsatProof,
};
use crate::solver::{SolveLimits, DEADLINE_STRIDE};
use std::collections::{BTreeMap, BTreeSet};

mod congruence;
mod order;
mod tableau;
use congruence::EqualityGraph;
use order::{luby, VarOrder, RESTART_UNIT};
use tableau::{Conflict, Stop, Tableau};

/// Assign the unassigned `lit` at `level` with `reason` and append it to the
/// trail. Takes the fields apart so propagation can call it while it holds a
/// watch list.
#[inline(always)]
fn assign(
    assigns: &mut [i8],
    levels: &mut [u32],
    reasons: &mut [Option<usize>],
    trail: &mut Vec<Lit>,
    lit: Lit,
    level: u32,
    reason: Option<usize>,
) {
    let var = lit_var(lit) as usize;
    assigns[var] = if lit_is_neg(lit) { -1 } else { 1 };
    levels[var] = level;
    reasons[var] = reason;
    trail.push(lit);
}

/// Compact CDCL Boolean solver with 1-UIP learning, non-chronological backjumping,
/// and RUP learned-clause recording.
struct CdclState {
    clauses: Vec<Vec<Lit>>,
    assigns: Vec<i8>,
    levels: Vec<u32>,
    reasons: Vec<Option<usize>>,
    trail: Vec<Lit>,
    trail_lim: Vec<usize>,
    qhead: usize,
    order: VarOrder,
    rup_trace: Vec<Vec<Lit>>,
    /// Clauses watching each literal; a clause of two or more literals
    /// watches its first two.
    watches: Vec<Vec<u32>>,
    /// Clauses containing each literal. Every watch list's capacity is kept
    /// at least this large, so moving a watch never allocates.
    occurrences: Vec<u32>,
    /// Conflict found when a clause was attached, reported by the next
    /// [`CdclState::propagate`].
    pending_conflict: Option<usize>,
    /// Conflict-analysis marks, all false between analyses.
    seen: Vec<bool>,
    /// Lowest trail length reached by a backjump since the arithmetic
    /// theory last read the trail, or `usize::MAX`.
    theory_mark: usize,
}

impl CdclState {
    fn new(n_vars: usize) -> Self {
        Self {
            clauses: Vec::new(),
            assigns: vec![0; n_vars],
            levels: vec![0; n_vars],
            reasons: vec![None; n_vars],
            trail: Vec::with_capacity(n_vars),
            trail_lim: Vec::new(),
            qhead: 0,
            order: VarOrder::new(n_vars),
            rup_trace: Vec::new(),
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
            self.levels.resize(need, 0);
            self.reasons.resize(need, None);
            self.order.grow(need);
            self.seen.resize(need, false);
            self.watches.resize(2 * need, Vec::new());
            self.occurrences.resize(2 * need, 0);
        }
    }

    fn decision_level(&self) -> u32 {
        self.trail_lim.len() as u32
    }

    fn enqueue(&mut self, lit: Lit, reason: Option<usize>) -> bool {
        let v = lit_val(&self.assigns, lit);
        if v != 0 {
            return v > 0;
        }
        let level = self.decision_level();
        let Self {
            assigns,
            levels,
            reasons,
            trail,
            ..
        } = self;
        assign(assigns, levels, reasons, trail, lit, level, reason);
        true
    }

    fn add_clause(&mut self, mut clause: Vec<Lit>) -> Result<usize, ()> {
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
                return Ok(usize::MAX); // Tautology.
            }
        }
        if clause.is_empty() {
            return Err(());
        }
        if clause.len() == 1 {
            // A one-literal clause is never watched, so its literal is
            // asserted at level 0, where no backjump can retract it.
            self.backjump(0);
            let l = clause[0];
            let idx = self.clauses.len();
            self.clauses.push(clause);
            if !self.enqueue(l, Some(idx)) {
                return Err(());
            }
            return Ok(idx);
        }
        let idx = self.clauses.len();
        self.clauses.push(clause);
        self.attach(idx);
        Ok(idx)
    }

    /// Store a learned clause after backjumping and assert its first literal.
    fn add_learned(&mut self, clause: Vec<Lit>) {
        let idx = self.clauses.len();
        let first = clause[0];
        self.clauses.push(clause);
        if self.clauses[idx].len() == 1 {
            self.enqueue(first, Some(idx));
        } else {
            self.attach(idx);
        }
    }

    /// Watch the two best literals of clause `idx` (true, then unassigned,
    /// then false at the highest level) and act on its state: assert the
    /// first literal of a unit clause, or record an all-false clause as the
    /// pending conflict.
    fn attach(&mut self, idx: usize) {
        let rank = |assigns: &[i8], levels: &[u32], l: Lit| -> u32 {
            match lit_val(assigns, l) {
                v if v > 0 => u32::MAX,
                0 => u32::MAX - 1,
                _ => levels[lit_var(l) as usize],
            }
        };
        let clause = &mut self.clauses[idx];
        for slot in 0..2 {
            let mut best = slot;
            for k in slot + 1..clause.len() {
                if rank(&self.assigns, &self.levels, clause[k])
                    > rank(&self.assigns, &self.levels, clause[best])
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
        self.watches[w0 as usize].push(idx as u32);
        self.watches[w1 as usize].push(idx as u32);
        match (lit_val(&self.assigns, w0), lit_val(&self.assigns, w1)) {
            (v, _) if v > 0 => {}
            (0, v) if v < 0 => {
                self.enqueue(w0, Some(idx));
            }
            (v, _) if v < 0 => self.pending_conflict = Some(idx),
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
    fn propagate(&mut self) -> Option<usize> {
        if let Some(c) = self.pending_conflict.take() {
            return Some(c);
        }
        let level = self.decision_level();
        let Self {
            clauses,
            assigns,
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
                let clause = &mut clauses[ci as usize];
                if clause[0] == false_lit {
                    clause.swap(0, 1);
                }
                let first = clause[0];
                if lit_val(assigns, first) > 0 {
                    ws[j] = ci;
                    j += 1;
                    continue;
                }
                let mut moved = false;
                for k in 2..clause.len() {
                    if lit_val(assigns, clause[k]) >= 0 {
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
                if lit_val(assigns, first) < 0 {
                    conflict = Some(ci as usize);
                    while i < ws.len() {
                        ws[j] = ws[i];
                        j += 1;
                        i += 1;
                    }
                } else {
                    assign(
                        assigns,
                        levels,
                        reasons,
                        trail,
                        first,
                        level,
                        Some(ci as usize),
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

    /// 1-UIP conflict analysis returning `(learned_clause, backjump_level)`.
    fn analyze(&mut self, mut confl_idx: usize) -> (Vec<Lit>, u32) {
        let cur_level = self.decision_level();
        let mut learned = vec![0u32]; // Slot 0 reserved for asserting UIP literal.
        let mut counter = 0usize;
        let mut trail_idx = self.trail.len();
        let mut p: Option<Lit> = None;

        loop {
            for k in 0..self.clauses[confl_idx].len() {
                let q = self.clauses[confl_idx][k];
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
            confl_idx = self.reasons[pv].expect("non-decision literal has reason");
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
        (learned, bj_level)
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
        // Only a one-literal clause false at level 0 fails to attach.
        if self.add_clause(clause).is_err() {
            self.rup_trace.push(Vec::new());
            return Learned::Refuted;
        }
        Learned::Searching
    }
}

struct UnionFind {
    parent: Vec<u32>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n as u32).collect(),
        }
    }
    fn reset(&mut self) {
        for (i, p) in self.parent.iter_mut().enumerate() {
            *p = i as u32;
        }
    }
    fn find(&mut self, mut x: u32) -> u32 {
        while self.parent[x as usize] != x {
            let p = self.parent[x as usize];
            self.parent[x as usize] = self.parent[p as usize];
            x = p;
        }
        x
    }
    fn union(&mut self, a: u32, b: u32) -> bool {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return false;
        }
        self.parent[rb as usize] = ra;
        true
    }
    fn same(&mut self, a: u32, b: u32) -> bool {
        self.find(a) == self.find(b)
    }
}

/// Decide a [`RefinementVc`] using full CDCL(T) Boolean learning + `QF_UFLIA`
/// theory checking, returning either a verified counterexample model or an
/// independently checkable [`UnsatProof::CdclTheory`].
pub fn check_vc_cdcl(vc: &RefinementVc, limits: SolveLimits) -> Result<CheckResult, UfidlError> {
    vc.validate()?;
    let n_terms = vc.terms.len();

    // Pre-pass: intern all atoms from assumptions /\ !goal first so atom vars are 0..n_atoms.
    let mut nnfs = Vec::with_capacity(vc.assumptions.len() + 1);
    for a in &vc.assumptions {
        nnfs.push(to_nnf(a, false));
    }
    nnfs.push(to_nnf(&vc.goal, true));

    let mut table = AtomTable::new();
    let mut enc = TseitinEncoder::new(&mut table);
    for f in &nnfs {
        enc.assert_nnf(f);
    }
    let init_clauses = enc.clauses;
    let total_vars = table.num_vars();

    let mut cdcl = CdclState::new(total_vars);
    let mut stats = CheckStats::default();
    let Ok(mut theory) = Tableau::new(n_terms, &table) else {
        return Ok(CheckResult::BudgetExceeded { stats });
    };
    let mut euf = Euf::new(vc, &table);
    let mut theory_lemmas: Vec<TheoryLemma> = Vec::new();
    let mut splits: Vec<SplitKind> = Vec::new();
    let mut governor = Governor::new(limits);
    // The tableau's rows, pool and literal tables are reserved up front.
    if governor.charge(theory.reserved_bytes()) {
        return Ok(CheckResult::BudgetExceeded { stats });
    }
    let mut restarts = 0u32;
    let mut conflicts_to_restart = RESTART_UNIT;

    for c in init_clauses {
        if cdcl.add_clause(c).is_err() {
            return Ok(CheckResult::Valid {
                proof: UnsatProof::CdclTheory {
                    lemmas: theory_lemmas,
                    splits,
                    rup_clauses: vec![Vec::new()],
                },
                stats,
            });
        }
    }

    loop {
        if let Some(confl) = cdcl.propagate() {
            if cdcl.decision_level() == 0 {
                return Ok(CheckResult::Valid {
                    proof: UnsatProof::CdclTheory {
                        lemmas: theory_lemmas,
                        splits,
                        rup_clauses: cdcl.rup_trace,
                    },
                    stats,
                });
            }
            let (learned, bj) = cdcl.analyze(confl);
            if governor.charge(2 * clause_bytes(learned.len())) {
                return Ok(CheckResult::BudgetExceeded { stats });
            }
            cdcl.rup_trace.push(learned.clone());
            conflicts_to_restart = conflicts_to_restart.saturating_sub(1);
            cdcl.backjump(bj);
            cdcl.add_learned(learned);
            continue;
        }

        // Assert the bounds of newly assigned literals and check them.
        let low = std::mem::replace(&mut cdcl.theory_mark, usize::MAX);
        let outcome = theory
            .sync(&cdcl.trail, low)
            .and_then(|()| theory.check(&mut stats.simplex_pivots, limits.max_simplex_pivots));
        match outcome {
            Ok(()) => {}
            Err(Stop::Exhausted) => return Ok(CheckResult::BudgetExceeded { stats }),
            Err(Stop::Internal(why)) => return Err(internal(why)),
            Err(Stop::Conflict(c)) => {
                // Bounds asserted from literals need no congruence steps.
                let (clause, lemma) =
                    theory_conflict(&theory, c, &table, |_, _| None).map_err(internal)?;
                conflicts_to_restart = conflicts_to_restart.saturating_sub(1);
                match learn_theory_conflict(
                    &mut cdcl,
                    &mut governor,
                    &mut theory_lemmas,
                    clause,
                    lemma,
                ) {
                    Learned::OverBudget => return Ok(CheckResult::BudgetExceeded { stats }),
                    Learned::Refuted => {
                        return Ok(CheckResult::Valid {
                            proof: UnsatProof::CdclTheory {
                                lemmas: theory_lemmas,
                                splits,
                                rup_clauses: cdcl.rup_trace,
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
        }

        if let Some(lit) = cdcl.pick_branch_lit() {
            stats.branches_explored = stats.branches_explored.saturating_add(1);
            if stats.branches_explored > limits.max_branches {
                return Ok(CheckResult::BudgetExceeded { stats });
            }
            cdcl.trail_lim.push(cdcl.trail.len());
            cdcl.enqueue(lit, None);
            continue;
        }

        // Complete Boolean model: the bounds are feasible; check congruence,
        // integrality, disequalities and functional consistency.
        if governor.expired() {
            return Ok(CheckResult::BudgetExceeded { stats });
        }
        match check_theory_conjunction(
            vc,
            &cdcl.assigns,
            &mut table,
            &mut theory,
            &mut euf,
            limits,
            &mut stats,
        ) {
            TheoryCheck::Sat => {
                let model = ModelCertificate {
                    values: euf.vals.clone(),
                };
                return Ok(CheckResult::Invalid { model, stats });
            }
            TheoryCheck::BudgetExceeded => return Ok(CheckResult::BudgetExceeded { stats }),
            TheoryCheck::Internal(why) => return Err(internal(why)),
            TheoryCheck::Conflict {
                blocking_clause,
                lemma,
            } => {
                conflicts_to_restart = conflicts_to_restart.saturating_sub(1);
                match learn_theory_conflict(
                    &mut cdcl,
                    &mut governor,
                    &mut theory_lemmas,
                    blocking_clause,
                    lemma,
                ) {
                    Learned::OverBudget => return Ok(CheckResult::BudgetExceeded { stats }),
                    Learned::Refuted => {
                        return Ok(CheckResult::Valid {
                            proof: UnsatProof::CdclTheory {
                                lemmas: theory_lemmas,
                                splits,
                                rup_clauses: cdcl.rup_trace,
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
                // pool, which was charged at setup.
                let reserved = theory.reserved_bytes();
                if theory.register(&table).is_err() {
                    return Ok(CheckResult::BudgetExceeded { stats });
                }
                let bytes = split_bytes(&split, clause.len(), &table, cdcl.assigns.len())
                    + theory.reserved_bytes().saturating_sub(reserved);
                splits.push(split);
                if governor.charge(bytes) {
                    return Ok(CheckResult::BudgetExceeded { stats });
                }
                if cdcl.add_theory_clause(clause) == Learned::Refuted {
                    return Ok(CheckResult::Valid {
                        proof: UnsatProof::CdclTheory {
                            lemmas: theory_lemmas,
                            splits,
                            rup_clauses: cdcl.rup_trace,
                        },
                        stats,
                    });
                }
            }
        }
    }
}

/// What learning a theory clause did to the search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Learned {
    /// The search goes on.
    Searching,
    /// The clause is false at level 0: the input is refuted, and the
    /// clause trace ends in the empty clause.
    Refuted,
    /// The learned-memory ceiling or the deadline was reached.
    OverBudget,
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
    governor: &mut Governor,
    lemmas: &mut Vec<TheoryLemma>,
    clause: Vec<Lit>,
    lemma: TheoryLemma,
) -> Learned {
    if governor.charge(lemma_bytes(&lemma, clause.len())) {
        return Learned::OverBudget;
    }
    lemmas.push(lemma);
    let top = clause
        .iter()
        .map(|&l| cdcl.levels[lit_var(l) as usize])
        .max()
        .unwrap_or(0);
    if top == 0 {
        cdcl.rup_trace.push(Vec::new());
        return Learned::Refuted;
    }
    cdcl.backjump(top - 1);
    if cdcl.add_clause(clause).is_err() {
        cdcl.rup_trace.push(Vec::new());
        return Learned::Refuted;
    }
    Learned::Searching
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

/// Bytes a stored clause of `len` literals occupies, including its vector header.
fn clause_bytes(len: usize) -> usize {
    len * std::mem::size_of::<Lit>() + std::mem::size_of::<Vec<Lit>>()
}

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

/// Bytes a split with a clause of `clause_len` literals adds: the clause,
/// stored and traced; the split record, at twice its size because the list
/// grows by doubling, with its term list; and each atom variable from
/// `first_new_var` on, with its term list stored and indexed.
fn split_bytes(
    split: &SplitKind,
    clause_len: usize,
    table: &AtomTable,
    first_new_var: usize,
) -> usize {
    let split_heap = match split {
        SplitKind::LinearBranch { terms, .. } => terms_bytes(terms),
        _ => 0,
    };
    let atoms: usize = (first_new_var..table.num_vars())
        .map(|var| 2 * VAR_BYTES + 2 * table.atom(var as u32).map_or(0, atom_heap_bytes))
        .sum();
    2 * clause_bytes(clause_len) + 2 * std::mem::size_of::<SplitKind>() + split_heap + atoms
}

/// Bytes a theory lemma with a clause of `clause_len` literals adds: the
/// clause, stored and traced; the lemma record, at twice its size because
/// the list grows by doubling; its premises; and its Farkas proof, with each
/// term's list and multiplier strings. Every list is counted at capacity.
fn lemma_bytes(lemma: &TheoryLemma, clause_len: usize) -> usize {
    let premises = lemma.premises.capacity() * std::mem::size_of::<Atom>()
        + lemma.premises.iter().map(atom_heap_bytes).sum::<usize>();
    let proof = match &lemma.proof {
        UnsatProof::Farkas { congruences, terms } => {
            congruences.capacity() * std::mem::size_of::<CongruenceStep>()
                + terms.capacity() * std::mem::size_of::<FarkasTerm>()
                + terms
                    .iter()
                    .map(|t| terms_bytes(&t.terms) + t.num.capacity() + t.den.capacity())
                    .sum::<usize>()
        }
        _ => 0,
    };
    2 * clause_bytes(clause_len) + 2 * std::mem::size_of::<TheoryLemma>() + premises + proof
}

/// Learned-memory ceiling and deadline from [`SolveLimits`], charged when a
/// clause or lemma is learned and checked before each theory check, never
/// inside propagation.
struct Governor {
    bytes: u64,
    max_bytes: u64,
    learned: u32,
    deadline: Option<std::time::Instant>,
}

impl Governor {
    fn new(limits: SolveLimits) -> Self {
        Self {
            bytes: 0,
            max_bytes: limits.max_learned_bytes,
            learned: 0,
            deadline: limits.deadline,
        }
    }

    /// Whether the deadline has passed.
    fn expired(&self) -> bool {
        self.deadline
            .is_some_and(|d| std::time::Instant::now() >= d)
    }

    /// Record `bytes` of learned storage; `true` when a limit is reached.
    #[inline]
    fn charge(&mut self, bytes: usize) -> bool {
        self.bytes = self.bytes.saturating_add(bytes as u64);
        if self.bytes > self.max_bytes {
            return true;
        }
        self.learned = self.learned.wrapping_add(1);
        match self.deadline {
            Some(d) if self.learned & (DEADLINE_STRIDE - 1) == 0 => std::time::Instant::now() >= d,
            _ => false,
        }
    }
}

enum TheoryCheck {
    /// Every theory holds; the model is the workspace's values.
    Sat,
    Conflict {
        blocking_clause: Vec<Lit>,
        lemma: TheoryLemma,
    },
    /// A clause valid in integer arithmetic: the disjuncts of `split`.
    TautologyClause {
        clause: Vec<Lit>,
        split: SplitKind,
    },
    BudgetExceeded,
    /// An internal invariant failed.
    Internal(&'static str),
}

/// Check a complete assignment whose arithmetic bounds `theory` holds and
/// has found feasible: assert the equalities congruence closure derives,
/// then check integrality, disequalities and functional consistency of the
/// resulting values.
fn check_theory_conjunction(
    vc: &RefinementVc,
    assigns: &[i8],
    table: &mut AtomTable,
    theory: &mut Tableau,
    euf: &mut Euf,
    limits: SolveLimits,
    stats: &mut CheckStats,
) -> TheoryCheck {
    let value = |lit: Lit| lit_val(assigns, lit) > 0;

    // 1. Congruence closure over the true equalities and the pairs with
    // `a - b <= 0` and `b - a <= 0` both true.
    let Euf {
        apps,
        funcs,
        uf,
        graph,
        congruences,
        vals,
        split_counts,
    } = euf;
    uf.reset();
    graph.clear(table.equalities.len() + table.zero_pairs.len());
    congruences.clear();
    for &var in &table.equalities {
        if let Some(&Atom::Eq { lhs, rhs }) = table.atom(var) {
            if value(lit_pos(var)) {
                uf.union(lhs, rhs);
                graph.add_lits(lhs, rhs, lit_pos(var), Lit::MAX);
            }
        } else if let Some(&Atom::Neq { lhs, rhs }) = table.atom(var) {
            if value(lit_neg(var)) {
                uf.union(lhs, rhs);
                graph.add_lits(lhs, rhs, lit_neg(var), Lit::MAX);
            }
        }
    }
    for &(ab, ba, a, b) in &table.zero_pairs {
        if value(ab) && value(ba) {
            uf.union(a, b);
            graph.add_lits(a, b, ab, ba);
        }
    }

    loop {
        let mut changed = false;
        for i in 0..apps.len() {
            let a = apps[i];
            let TermDef::App { args: args_a, .. } = &vc.terms[a as usize] else {
                continue;
            };
            for j in i + 1..apps.len() {
                let b = apps[j];
                if funcs[i] != funcs[j] || uf.same(a, b) {
                    continue;
                }
                let TermDef::App { args: args_b, .. } = &vc.terms[b as usize] else {
                    continue;
                };
                if args_a.len() == args_b.len()
                    && args_a
                        .iter()
                        .zip(args_b.iter())
                        .all(|(&xa, &xb)| uf.same(xa, xb))
                {
                    uf.union(a, b);
                    let step = CongruenceStep { lhs: a, rhs: b };
                    graph.add_step(&step);
                    congruences.push(step);
                    stats.congruence_steps += 1;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }

    // 2. Arithmetic with the congruence equalities, retracted afterwards.
    let mark = theory.mark();
    let mut outcome = Ok(());
    for (k, step) in congruences.iter().enumerate() {
        outcome = theory.assert_equal(step.lhs, step.rhs, k as u32);
        if outcome.is_err() {
            break;
        }
    }
    if outcome.is_ok() {
        outcome = theory.check(&mut stats.simplex_pivots, limits.max_simplex_pivots);
    }
    vals.clear();
    let mut fractional = None;
    if outcome.is_ok() {
        for t in 0..vc.terms.len() as u32 {
            let v = theory.value(t);
            match v.to_i64_exact() {
                Some(iv) => vals.push(iv),
                None => {
                    fractional = Some((t, v.floor_i64()));
                    break;
                }
            }
        }
    }
    let conflict = match outcome {
        Ok(()) => None,
        Err(Stop::Exhausted) => Some(TheoryCheck::BudgetExceeded),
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
    if let Some((t_idx, floor)) = fractional {
        // A term split repeatedly may be compensated by others in its row:
        // branch on the row's integer part instead.
        split_counts[t_idx as usize] += 1;
        if split_counts[t_idx as usize] > PLAIN_SPLITS {
            if let Some((terms, floor)) = theory.row_direction(t_idx) {
                let le = Atom::LinearLe {
                    terms: terms.clone(),
                    bound: floor,
                };
                let ge = negate_atom(&le);
                let n = vc.terms.len() as u32;
                if validate_atom(&le, n).is_ok() && validate_atom(&ge, n).is_ok() {
                    let clause = vec![table.intern(le), table.intern(ge)];
                    return TheoryCheck::TautologyClause {
                        clause,
                        split: SplitKind::LinearBranch { terms, floor },
                    };
                }
            }
        }
        let Some(floor) = floor else {
            return TheoryCheck::BudgetExceeded;
        };
        let Some(ceil_neg) = floor.checked_add(1).and_then(i64::checked_neg) else {
            return TheoryCheck::BudgetExceeded;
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
        let (neq_lit, lhs, rhs) = match table.atom(var) {
            Some(&Atom::Neq { lhs, rhs }) => (lit_pos(var), lhs, rhs),
            Some(&Atom::Eq { lhs, rhs }) => (lit_neg(var), lhs, rhs),
            _ => return None,
        };
        (value(neq_lit) && vals[lhs as usize] == vals[rhs as usize]).then_some((neq_lit, lhs, rhs))
    });
    if let Some((neq_lit, lhs, rhs)) = equal_neq {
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

    // 4. Ackermann congruence check on all App pairs.
    for i in 0..apps.len() {
        let a = apps[i];
        let TermDef::App { args: args_a, .. } = &vc.terms[a as usize] else {
            continue;
        };
        for j in i + 1..apps.len() {
            let b = apps[j];
            if funcs[i] != funcs[j] || vals[a as usize] == vals[b as usize] {
                continue;
            }
            let TermDef::App { args: args_b, .. } = &vc.terms[b as usize] else {
                continue;
            };
            if args_a.len() == args_b.len()
                && args_a
                    .iter()
                    .zip(args_b.iter())
                    .all(|(&xa, &xb)| vals[xa as usize] == vals[xb as usize])
            {
                if let Some((&xa, &xb)) = args_a
                    .iter()
                    .zip(args_b.iter())
                    .find(|(&xa, &xb)| !uf.same(xa, xb))
                {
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
            }
        }
    }

    TheoryCheck::Sat
}

/// Workspace of the complete-assignment check, sized at setup.
struct Euf {
    /// Application terms, and an interned function symbol for each.
    apps: Vec<u32>,
    funcs: Vec<u32>,
    uf: UnionFind,
    graph: EqualityGraph,
    congruences: Vec<CongruenceStep>,
    /// Integer value of each term.
    vals: Vec<i64>,
    /// Integer splits on each term so far.
    split_counts: Vec<u32>,
}

/// Splits on one term before it branches on its row's integer part.
const PLAIN_SPLITS: u32 = 2;

impl Euf {
    fn new(vc: &RefinementVc, table: &AtomTable) -> Self {
        let n = vc.terms.len();
        let mut symbols = BTreeMap::new();
        let (mut apps, mut funcs) = (Vec::new(), Vec::new());
        for (i, t) in vc.terms.iter().enumerate() {
            if let TermDef::App { func, .. } = t {
                let next = symbols.len() as u32;
                apps.push(i as u32);
                funcs.push(*symbols.entry(func.as_str()).or_insert(next));
            }
        }
        Self {
            apps,
            funcs,
            uf: UnionFind::new(n),
            graph: EqualityGraph::new(n, table.equalities.len() + table.zero_pairs.len()),
            congruences: Vec::with_capacity(n),
            vals: Vec::with_capacity(n),
            split_counts: vec![0; n],
        }
    }
}

#[cfg(test)]
mod tests;
