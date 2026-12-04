//! Incremental CDCL(T) Boolean core with 1-UIP conflict learning, theory-lemma
//! injection, and solver-free RUP (Reverse Unit Propagation) proof emission.

use crate::contract::{
    canonicalize_linear, gcd_tighten_linear, to_nnf, Atom, CheckResult, CheckStats, CongruenceStep,
    CycleEdge, FarkasTerm, Formula, ModelCertificate, RefinementVc, TermDef, TheoryLemma,
    UfidlError, UnsatProof,
};
use crate::simplex::{solve_dual_simplex, LinearRow, SimplexOutcome};
use crate::solver::{DiffEdge, IdlOutcome, IdlWorkspace, SolveLimits};
use std::collections::{BTreeMap, BTreeSet};

/// Boolean literal encoded as `(var << 1) | sign` (`0` = positive, `1` = negative).
pub type Lit = u32;

#[inline]
pub fn lit_pos(var: u32) -> Lit {
    var << 1
}

#[inline]
pub fn lit_neg(var: u32) -> Lit {
    (var << 1) | 1
}

#[inline]
pub fn lit_var(lit: Lit) -> u32 {
    lit >> 1
}

#[inline]
pub fn lit_is_neg(lit: Lit) -> bool {
    (lit & 1) != 0
}

#[inline]
pub fn lit_not(lit: Lit) -> Lit {
    lit ^ 1
}

/// Assignment state of a Boolean variable: `0` = unassigned, `1` = true, `-1` = false.
#[inline]
fn lit_val(assigns: &[i8], lit: Lit) -> i8 {
    let v = assigns[lit_var(lit) as usize];
    if lit_is_neg(lit) {
        -v
    } else {
        v
    }
}

/// Atom interning table mapping canonical `QF_UFLIA` atoms to Boolean literals.
#[derive(Default)]
pub struct AtomTable {
    atoms: BTreeMap<u32, Atom>,
    index: BTreeMap<Atom, Lit>,
    next_var: u32,
}

impl AtomTable {
    pub fn new() -> Self {
        Self {
            atoms: BTreeMap::new(),
            index: BTreeMap::new(),
            next_var: 0,
        }
    }

    pub fn alloc_aux(&mut self) -> u32 {
        let v = self.next_var;
        self.next_var += 1;
        v
    }

    pub fn intern(&mut self, atom: Atom) -> Lit {
        let canon = canonicalize_atom(atom);
        if let Some(&lit) = self.index.get(&canon) {
            return lit;
        }
        let neg = canonicalize_atom(crate::contract::negate_atom(&canon));
        if let Some(&neg_lit) = self.index.get(&neg) {
            return lit_not(neg_lit);
        }
        let var = self.next_var;
        self.next_var += 1;
        self.atoms.insert(var, canon.clone());
        let lit = lit_pos(var);
        self.index.insert(canon, lit);
        lit
    }

    pub fn atom_of(&self, lit: Lit) -> Option<Atom> {
        let var = lit_var(lit);
        let base = self.atoms.get(&var)?;
        if lit_is_neg(lit) {
            Some(crate::contract::negate_atom(base))
        } else {
            Some(base.clone())
        }
    }

    pub fn num_vars(&self) -> usize {
        self.next_var as usize
    }
}

fn canonicalize_atom(atom: Atom) -> Atom {
    match atom {
        Atom::DiffLe { lhs, rhs, bound } => Atom::DiffLe { lhs, rhs, bound },
        Atom::LinearLe { terms, bound } => {
            let (t, b) = gcd_tighten_linear(&terms, bound);
            Atom::LinearLe { terms: t, bound: b }
        }
        Atom::Eq { lhs, rhs } => {
            if lhs <= rhs {
                Atom::Eq { lhs, rhs }
            } else {
                Atom::Eq { lhs: rhs, rhs: lhs }
            }
        }
        Atom::Neq { lhs, rhs } => {
            if lhs <= rhs {
                Atom::Neq { lhs, rhs }
            } else {
                Atom::Neq { lhs: rhs, rhs: lhs }
            }
        }
    }
}

/// Tseitin-encode a list of NNF formulas into CNF clauses over `table`.
/// Auxiliary Tseitin variables start at `table.len()`.
pub struct TseitinEncoder<'a> {
    pub table: &'a mut AtomTable,
    pub clauses: Vec<Vec<Lit>>,
}

impl<'a> TseitinEncoder<'a> {
    pub fn new(table: &'a mut AtomTable) -> Self {
        Self {
            table,
            clauses: Vec::new(),
        }
    }

    fn alloc_aux(&mut self) -> u32 {
        self.table.alloc_aux()
    }

    pub fn assert_nnf(&mut self, f: &Formula) {
        match f {
            Formula::True => {}
            Formula::False => self.clauses.push(Vec::new()),
            Formula::Atom { atom } => {
                let lit = self.table.intern(atom.clone());
                self.clauses.push(vec![lit]);
            }
            Formula::And { items } => {
                for item in items {
                    self.assert_nnf(item);
                }
            }
            Formula::Or { items } => {
                let mut clause = Vec::with_capacity(items.len());
                for item in items {
                    match self.encode_sub(item) {
                        Some(lit) => clause.push(lit),
                        None => return, // Sub-formula is True, whole Or is satisfied.
                    }
                }
                self.clauses.push(clause);
            }
            Formula::Not { .. } | Formula::Implies { .. } => {
                unreachable!("non-NNF formula passed to TseitinEncoder");
            }
        }
    }

    /// Returns `None` if `f` is identically `True`.
    fn encode_sub(&mut self, f: &Formula) -> Option<Lit> {
        match f {
            Formula::True => None,
            Formula::False => {
                let v = self.alloc_aux();
                self.clauses.push(vec![lit_neg(v)]);
                Some(lit_pos(v))
            }
            Formula::Atom { atom } => Some(self.table.intern(atom.clone())),
            Formula::And { items } => {
                let v = self.alloc_aux();
                let pos_v = lit_pos(v);
                let neg_v = lit_neg(v);
                for item in items {
                    if let Some(sub) = self.encode_sub(item) {
                        // v => sub  (i.e. !v \/ sub)
                        self.clauses.push(vec![neg_v, sub]);
                    }
                }
                Some(pos_v)
            }
            Formula::Or { items } => {
                let v = self.alloc_aux();
                let pos_v = lit_pos(v);
                let neg_v = lit_neg(v);
                let mut clause = vec![neg_v];
                for item in items {
                    match self.encode_sub(item) {
                        Some(sub) => clause.push(sub),
                        None => return None,
                    }
                }
                self.clauses.push(clause);
                Some(pos_v)
            }
            Formula::Not { .. } | Formula::Implies { .. } => unreachable!(),
        }
    }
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
    activity: Vec<f64>,
    var_inc: f64,
    rup_trace: Vec<Vec<Lit>>,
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
            activity: vec![0.0; n_vars],
            var_inc: 1.0,
            rup_trace: Vec::new(),
        }
    }

    fn ensure_var(&mut self, var: u32) {
        let need = var as usize + 1;
        if self.assigns.len() < need {
            self.assigns.resize(need, 0);
            self.levels.resize(need, 0);
            self.reasons.resize(need, None);
            self.activity.resize(need, 0.0);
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
        let var = lit_var(lit) as usize;
        self.assigns[var] = if lit_is_neg(lit) { -1 } else { 1 };
        self.levels[var] = self.decision_level();
        self.reasons[var] = reason;
        self.trail.push(lit);
        true
    }

    fn add_clause(&mut self, mut clause: Vec<Lit>) -> Result<usize, ()> {
        // Deduplicate & check tautology.
        clause.sort_unstable();
        clause.dedup();
        for w in clause.windows(2) {
            if w[0] == lit_not(w[1]) {
                return Ok(usize::MAX); // Tautology.
            }
        }
        for &l in &clause {
            self.ensure_var(lit_var(l));
        }
        if clause.is_empty() {
            return Err(());
        }
        if clause.len() == 1 {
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
        Ok(idx)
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
            }
        }
        self.qhead = self.trail.len();
    }

    /// Unit propagation returning the index of a conflicting clause if any.
    fn propagate(&mut self) -> Option<usize> {
        loop {
            let mut progressed = false;
            for c_idx in 0..self.clauses.len() {
                let mut sat = false;
                let mut undef_count = 0usize;
                let mut unit_lit = 0u32;
                for &lit in &self.clauses[c_idx] {
                    let v = lit_val(&self.assigns, lit);
                    if v > 0 {
                        sat = true;
                        break;
                    }
                    if v == 0 {
                        undef_count += 1;
                        unit_lit = lit;
                    }
                }
                if sat {
                    continue;
                }
                if undef_count == 0 {
                    return Some(c_idx);
                }
                if undef_count == 1 {
                    self.enqueue(unit_lit, Some(c_idx));
                    progressed = true;
                }
            }
            if !progressed {
                return None;
            }
        }
    }

    fn bump_var(&mut self, var: u32) {
        let v = var as usize;
        self.activity[v] += self.var_inc;
        if self.activity[v] > 1e100 {
            for a in &mut self.activity {
                *a *= 1e-100;
            }
            self.var_inc *= 1e-100;
        }
    }

    /// 1-UIP conflict analysis returning `(learned_clause, backjump_level)`.
    fn analyze(&mut self, mut confl_idx: usize) -> (Vec<Lit>, u32) {
        let cur_level = self.decision_level();
        let mut seen = vec![false; self.assigns.len()];
        let mut learned = vec![0u32]; // Slot 0 reserved for asserting UIP literal.
        let mut counter = 0usize;
        let mut trail_idx = self.trail.len();
        let mut p: Option<Lit> = None;

        loop {
            let clause = self.clauses[confl_idx].clone();
            for &q in &clause {
                if Some(q) == p {
                    continue;
                }
                let qv = lit_var(q) as usize;
                if !seen[qv] && self.levels[qv] > 0 {
                    seen[qv] = true;
                    self.bump_var(qv as u32);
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
                if seen[lit_var(t) as usize] {
                    p = Some(t);
                    break;
                }
            }
            let pivot = p.expect("pivot exists on trail");
            let pv = lit_var(pivot) as usize;
            seen[pv] = false;
            counter -= 1;
            if counter == 0 {
                learned[0] = lit_not(pivot);
                break;
            }
            confl_idx = self.reasons[pv].expect("non-decision literal has reason");
        }

        self.var_inc *= 1.05;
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

    fn pick_branch_var(&self) -> Option<u32> {
        let mut best: Option<(u32, f64)> = None;
        for (v, &a) in self.assigns.iter().enumerate() {
            if a == 0 {
                let score = self.activity[v];
                match best {
                    None => best = Some((v as u32, score)),
                    Some((_, best_score)) if score > best_score => best = Some((v as u32, score)),
                    _ => {}
                }
            }
        }
        best.map(|(v, _)| v)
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
    let app_indices: Vec<u32> = vc
        .terms
        .iter()
        .enumerate()
        .filter_map(|(i, t)| matches!(t, TermDef::App { .. }).then_some(i as u32))
        .collect();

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
    let mut workspace = IdlWorkspace::new(n_terms, 256);
    let mut edge_buf = Vec::with_capacity(256);
    let mut theory_lemmas: Vec<TheoryLemma> = Vec::new();

    for c in init_clauses {
        if cdcl.add_clause(c).is_err() {
            return Ok(CheckResult::Valid {
                proof: UnsatProof::CdclTheory {
                    lemmas: theory_lemmas,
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
                        rup_clauses: cdcl.rup_trace,
                    },
                    stats,
                });
            }
            let (learned, bj) = cdcl.analyze(confl);
            cdcl.rup_trace.push(learned.clone());
            cdcl.backjump(bj);
            let asserting = learned[0];
            let c_idx = cdcl.clauses.len();
            cdcl.clauses.push(learned);
            cdcl.enqueue(asserting, Some(c_idx));
            continue;
        }

        if let Some(var) = cdcl.pick_branch_var() {
            stats.branches_explored += 1;
            if stats.branches_explored > limits.max_branches {
                return Ok(CheckResult::BudgetExceeded { stats });
            }
            cdcl.trail_lim.push(cdcl.trail.len());
            cdcl.enqueue(lit_pos(var), None);
            continue;
        }

        // Complete Boolean model found! Check active theory literals in QF_UFLIA + EUF.
        let active_lits: Vec<(Lit, Atom)> = table
            .atoms
            .keys()
            .filter_map(|&v| {
                let a = *cdcl.assigns.get(v as usize).unwrap_or(&0);
                if a == 0 {
                    return None;
                }
                let lit = if a > 0 { lit_pos(v) } else { lit_neg(v) };
                table.atom_of(lit).map(|atom| (lit, atom))
            })
            .collect();

        match check_theory_conjunction(
            vc,
            &app_indices,
            &active_lits,
            &mut table,
            &mut workspace,
            &mut edge_buf,
            limits,
            &mut stats,
        ) {
            TheoryCheck::Sat(model) => return Ok(CheckResult::Invalid { model, stats }),
            TheoryCheck::BudgetExceeded => return Ok(CheckResult::BudgetExceeded { stats }),
            TheoryCheck::Conflict {
                blocking_clause,
                lemma,
            } => {
                theory_lemmas.push(lemma);
                // Backjump to the highest level among literals in the blocking clause (or 0).
                let max_lvl = blocking_clause
                    .iter()
                    .map(|&l| cdcl.levels[lit_var(l) as usize])
                    .max()
                    .unwrap_or(0);
                if max_lvl == 0 {
                    // Conflict at level 0!
                    cdcl.rup_trace.push(Vec::new());
                    return Ok(CheckResult::Valid {
                        proof: UnsatProof::CdclTheory {
                            lemmas: theory_lemmas,
                            rup_clauses: cdcl.rup_trace,
                        },
                        stats,
                    });
                }
                cdcl.backjump(max_lvl.saturating_sub(1));
                if cdcl.add_clause(blocking_clause).is_err() {
                    return Ok(CheckResult::Valid {
                        proof: UnsatProof::CdclTheory {
                            lemmas: theory_lemmas,
                            rup_clauses: cdcl.rup_trace,
                        },
                        stats,
                    });
                }
            }
            TheoryCheck::TautologyClause(clause) => {
                // E.g. Ackermann trichotomy or IntegerBranch tautology: add to CDCL and continue!
                cdcl.backjump(0);
                let _ = cdcl.add_clause(clause);
            }
        }
    }
}

enum TheoryCheck {
    Sat(ModelCertificate),
    Conflict {
        blocking_clause: Vec<Lit>,
        lemma: TheoryLemma,
    },
    TautologyClause(Vec<Lit>),
    BudgetExceeded,
}

#[allow(clippy::too_many_arguments)]
fn check_theory_conjunction(
    vc: &RefinementVc,
    app_indices: &[u32],
    active: &[(Lit, Atom)],
    table: &mut AtomTable,
    workspace: &mut IdlWorkspace,
    edge_buf: &mut Vec<DiffEdge>,
    limits: SolveLimits,
    stats: &mut CheckStats,
) -> TheoryCheck {
    let mut diffs: BTreeMap<(u32, u32), (i64, Lit)> = BTreeMap::new();
    let mut linears: BTreeMap<Vec<(u32, i64)>, (i64, Lit)> = BTreeMap::new();
    let mut eq_lits: Vec<(u32, u32, Lit)> = Vec::new();
    let mut neq_lits: Vec<(u32, u32, Lit)> = Vec::new();

    for &(lit, ref atom) in active {
        match atom {
            Atom::DiffLe { lhs, rhs, bound } => {
                diffs
                    .entry((*lhs, *rhs))
                    .and_modify(|e| {
                        if *bound < e.0 {
                            *e = (*bound, lit);
                        }
                    })
                    .or_insert((*bound, lit));
            }
            Atom::LinearLe { terms, bound } => {
                let (t, b) = gcd_tighten_linear(terms, *bound);
                linears
                    .entry(t)
                    .and_modify(|e| {
                        if b < e.0 {
                            *e = (b, lit);
                        }
                    })
                    .or_insert((b, lit));
            }
            Atom::Eq { lhs, rhs } => {
                eq_lits.push((*lhs, *rhs, lit));
                diffs
                    .entry((*lhs, *rhs))
                    .and_modify(|e| {
                        if 0 < e.0 {
                            *e = (0, lit);
                        }
                    })
                    .or_insert((0, lit));
                diffs
                    .entry((*rhs, *lhs))
                    .and_modify(|e| {
                        if 0 < e.0 {
                            *e = (0, lit);
                        }
                    })
                    .or_insert((0, lit));
            }
            Atom::Neq { lhs, rhs } => {
                neq_lits.push((*lhs, *rhs, lit));
            }
        }
    }

    // 1. Congruence closure.
    let mut uf = UnionFind::new(vc.terms.len());
    let mut eq_premise_lits: BTreeSet<Lit> = BTreeSet::new();
    for &(a, b, lit) in &eq_lits {
        uf.union(a, b);
        eq_premise_lits.insert(lit);
    }
    for (&(a, b), &(bound, lit)) in &diffs {
        if bound == 0 {
            if let Some(&(rev, rev_lit)) = diffs.get(&(b, a)) {
                if rev == 0 {
                    uf.union(a, b);
                    eq_premise_lits.insert(lit);
                    eq_premise_lits.insert(rev_lit);
                }
            }
        }
    }

    let mut congruences = Vec::new();
    loop {
        let mut changed = false;
        for i in 0..app_indices.len() {
            let a = app_indices[i];
            let TermDef::App {
                func: fa,
                args: args_a,
                ..
            } = &vc.terms[a as usize]
            else {
                continue;
            };
            for &b in &app_indices[i + 1..] {
                if uf.same(a, b) {
                    continue;
                }
                let TermDef::App {
                    func: fb,
                    args: args_b,
                    ..
                } = &vc.terms[b as usize]
                else {
                    continue;
                };
                if fa == fb
                    && args_a.len() == args_b.len()
                    && args_a
                        .iter()
                        .zip(args_b.iter())
                        .all(|(&xa, &xb)| uf.same(xa, xb))
                {
                    uf.union(a, b);
                    congruences.push(CongruenceStep { lhs: a, rhs: b });
                    stats.congruence_steps += 1;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }

    // 2. Arithmetic check (IDL fast path vs. Dual Simplex).
    let vals: Vec<i64> = if linears.is_empty() {
        edge_buf.clear();
        let mut edge_lits: Vec<Option<Lit>> = Vec::new();
        for (&(lhs, rhs), &(weight, lit)) in &diffs {
            edge_buf.push(DiffEdge { weight, lhs, rhs });
            edge_lits.push(Some(lit));
        }
        for step in &congruences {
            edge_buf.push(DiffEdge {
                weight: 0,
                lhs: step.lhs,
                rhs: step.rhs,
            });
            edge_lits.push(None);
            edge_buf.push(DiffEdge {
                weight: 0,
                lhs: step.rhs,
                rhs: step.lhs,
            });
            edge_lits.push(None);
        }

        stats.idl_runs += 1;
        if stats.idl_runs > limits.max_idl_runs {
            return TheoryCheck::BudgetExceeded;
        }
        workspace.reserve_edges(edge_buf.len());
        if workspace.solve_idl(edge_buf) == IdlOutcome::NegativeCycle {
            let mut conflict_lits: BTreeSet<Lit> = BTreeSet::new();
            let mut used_congruence = false;
            let mut edges = Vec::new();
            for &idx in workspace.cycle_edge_indices() {
                let e = edge_buf[idx as usize];
                edges.push(CycleEdge {
                    lhs: e.lhs,
                    rhs: e.rhs,
                    bound: e.weight,
                });
                if let Some(l) = edge_lits[idx as usize] {
                    conflict_lits.insert(l);
                } else {
                    used_congruence = true;
                }
            }
            if used_congruence {
                for &l in &eq_premise_lits {
                    conflict_lits.insert(l);
                }
            }
            let blocking_clause: Vec<Lit> = conflict_lits.iter().map(|&l| lit_not(l)).collect();
            let premise_atoms: Vec<Atom> = conflict_lits
                .iter()
                .filter_map(|&l| table.atom_of(l))
                .collect();
            return TheoryCheck::Conflict {
                blocking_clause,
                lemma: TheoryLemma {
                    premises: premise_atoms,
                    proof: UnsatProof::NegativeCycle {
                        congruences: if used_congruence {
                            congruences
                        } else {
                            Vec::new()
                        },
                        edges,
                    },
                },
            };
        }
        workspace.potentials().to_vec()
    } else {
        let mut rows: Vec<LinearRow> = Vec::new();
        let mut row_lits: Vec<Option<Lit>> = Vec::new();
        for (&(lhs, rhs), &(bound, lit)) in &diffs {
            rows.push(LinearRow {
                terms: canonicalize_linear(&[(lhs, 1), (rhs, -1)]),
                bound,
            });
            row_lits.push(Some(lit));
        }
        for (terms, &(bound, lit)) in &linears {
            rows.push(LinearRow {
                terms: terms.clone(),
                bound,
            });
            row_lits.push(Some(lit));
        }
        for step in &congruences {
            rows.push(LinearRow {
                terms: canonicalize_linear(&[(step.lhs, 1), (step.rhs, -1)]),
                bound: 0,
            });
            row_lits.push(None);
            rows.push(LinearRow {
                terms: canonicalize_linear(&[(step.rhs, 1), (step.lhs, -1)]),
                bound: 0,
            });
            row_lits.push(None);
        }

        match solve_dual_simplex(
            vc.terms.len(),
            &rows,
            limits.max_simplex_pivots,
            &mut stats.simplex_pivots,
        ) {
            SimplexOutcome::BudgetExceeded => return TheoryCheck::BudgetExceeded,
            SimplexOutcome::Unsat(farkas) => {
                let mut conflict_lits: BTreeSet<Lit> = BTreeSet::new();
                let mut used_congruence = false;
                let mut terms = Vec::with_capacity(farkas.len());
                for (row_idx, lambda) in farkas {
                    let (num, den) = lambda.to_string_pair();
                    terms.push(FarkasTerm {
                        terms: rows[row_idx].terms.clone(),
                        bound: rows[row_idx].bound,
                        num,
                        den,
                    });
                    if let Some(l) = row_lits[row_idx] {
                        conflict_lits.insert(l);
                    } else {
                        used_congruence = true;
                    }
                }
                if used_congruence {
                    for &l in &eq_premise_lits {
                        conflict_lits.insert(l);
                    }
                }
                let blocking_clause: Vec<Lit> = conflict_lits.iter().map(|&l| lit_not(l)).collect();
                let premise_atoms: Vec<Atom> = conflict_lits
                    .iter()
                    .filter_map(|&l| table.atom_of(l))
                    .collect();
                return TheoryCheck::Conflict {
                    blocking_clause,
                    lemma: TheoryLemma {
                        premises: premise_atoms,
                        proof: UnsatProof::Farkas {
                            congruences: if used_congruence {
                                congruences
                            } else {
                                Vec::new()
                            },
                            terms,
                        },
                    },
                };
            }
            SimplexOutcome::Feasible(rat_vals) => {
                let mut int_vals = Vec::with_capacity(rat_vals.len());
                for (t_idx, rv) in rat_vals.iter().enumerate() {
                    if let Some(iv) = rv.to_i64_exact() {
                        int_vals.push(iv);
                    } else {
                        let Some(floor) = rv.floor_i64() else {
                            return TheoryCheck::BudgetExceeded;
                        };
                        let Some(ceil_neg) = floor.checked_add(1).and_then(i64::checked_neg) else {
                            return TheoryCheck::BudgetExceeded;
                        };
                        let l1 = table.intern(Atom::DiffLe {
                            lhs: t_idx as u32,
                            rhs: 0,
                            bound: floor,
                        });
                        let l2 = table.intern(Atom::DiffLe {
                            lhs: 0,
                            rhs: t_idx as u32,
                            bound: ceil_neg,
                        });
                        return TheoryCheck::TautologyClause(vec![l1, l2]);
                    }
                }
                int_vals
            }
        }
    };

    // 3. Disequalities: if `vals[lhs] == vals[rhs]`, add lemma `!(lhs != rhs) \/ (lhs < rhs) \/ (rhs < lhs)`.
    for &(lhs, rhs, neq_lit) in &neq_lits {
        if vals[lhs as usize] == vals[rhs as usize] {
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
            return TheoryCheck::TautologyClause(vec![lit_not(neq_lit), lt, gt]);
        }
    }

    // 4. Ackermann congruence check on all App pairs.
    for i in 0..app_indices.len() {
        let a = app_indices[i];
        let TermDef::App {
            func: fa,
            args: args_a,
            ..
        } = &vc.terms[a as usize]
        else {
            continue;
        };
        for &b in &app_indices[i + 1..] {
            if vals[a as usize] == vals[b as usize] {
                continue;
            }
            let TermDef::App {
                func: fb,
                args: args_b,
                ..
            } = &vc.terms[b as usize]
            else {
                continue;
            };
            if fa == fb
                && args_a.len() == args_b.len()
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
                    return TheoryCheck::TautologyClause(vec![lt, gt, eq_ab]);
                }
            }
        }
    }

    TheoryCheck::Sat(ModelCertificate { values: vals })
}

#[cfg(test)]
mod tests;
