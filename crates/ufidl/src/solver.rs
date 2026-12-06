//! Proof-producing `QF_UFIDL` solver with a zero-allocation integer difference
//! logic (IDL) negative-cycle kernel.

use crate::contract::{
    canonicalize_linear, gcd_tighten_linear, to_nnf, Atom, CheckResult, CheckStats, CongruenceStep,
    CycleEdge, FarkasTerm, Formula, ModelCertificate, RefinementVc, SplitKind, TermDef, UfidlError,
    UnsatProof,
};
use crate::simplex::{solve_dual_simplex, LinearRow, SimplexOutcome};
use std::collections::{BTreeMap, BTreeSet};

/// Explicit execution limits for [`check_vc`] and [`crate::check_vc_cdcl`].
/// In a race ([`crate::check_vc_cdcl_race`]) the branch and pivot limits
/// and the deadline apply to each of the two searches, and each may hold
/// half of `max_learned_bytes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SolveLimits {
    /// Maximum number of case-split branches explored before returning `BudgetExceeded`.
    pub max_branches: u32,
    /// Maximum number of IDL relaxations per call of [`check_vc`]. The
    /// CDCL(T) search ([`crate::check_vc_cdcl`]) has no difference-logic
    /// pass, ignores this limit and leaves `CheckStats::idl_runs` at zero.
    pub max_idl_runs: u32,
    /// Maximum number of Dual Simplex pivots per call.
    pub max_simplex_pivots: u32,
    /// Estimated bytes of learned clauses, proof steps and theory lemmas the
    /// CDCL(T) search may hold before returning `BudgetExceeded`. A ceiling
    /// that is checked, never reserved.
    pub max_learned_bytes: u64,
    /// Time after which the CDCL(T) search returns `BudgetExceeded`. Checked
    /// before every theory check and every [`DEADLINE_STRIDE`] learned
    /// clauses.
    pub deadline: Option<std::time::Instant>,
}

/// Learned clauses between deadline checks; a power of two.
pub const DEADLINE_STRIDE: u32 = 256;

impl Default for SolveLimits {
    fn default() -> Self {
        Self {
            max_branches: 4096,
            max_idl_runs: 8192,
            max_simplex_pivots: 8192,
            max_learned_bytes: u64::MAX,
            deadline: None,
        }
    }
}

impl SolveLimits {
    /// Limits derived from the machine rather than fixed counts: no branch,
    /// relaxation or pivot cap (the simplex uses Bland's rule, which
    /// terminates), a learned-memory ceiling of three quarters of the memory
    /// available now, and an optional deadline. Nothing is reserved up front,
    /// so small inputs use the memory they need. Where available memory
    /// cannot be read, the ceiling is [`FALLBACK_LEARNED_BYTES`].
    pub fn governed(timeout: Option<std::time::Duration>) -> Self {
        Self::governed_with(available_memory_bytes(), timeout)
    }

    /// [`SolveLimits::governed`] for a given available memory, `None` when
    /// it is unknown.
    pub(crate) fn governed_with(
        available: Option<u64>,
        timeout: Option<std::time::Duration>,
    ) -> Self {
        Self {
            max_branches: u32::MAX,
            max_idl_runs: u32::MAX,
            max_simplex_pivots: u32::MAX,
            max_learned_bytes: available.map_or(FALLBACK_LEARNED_BYTES, |a| a / 4 * 3),
            deadline: timeout.map(|t| std::time::Instant::now() + t),
        }
    }
}

/// Learned-memory ceiling of governed limits when available memory cannot
/// be read: 1 GiB.
pub const FALLBACK_LEARNED_BYTES: u64 = 1 << 30;

/// Memory this process may still use: the smaller of `MemAvailable` and the
/// headroom under its cgroup v2 `memory.max`, read once outside any search.
fn available_memory_bytes() -> Option<u64> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kib: u64 = meminfo
        .lines()
        .find_map(|l| l.strip_prefix("MemAvailable:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    let mut available = kib.saturating_mul(1024);
    if let Some(dir) = std::fs::read_to_string("/proc/self/cgroup")
        .ok()
        .and_then(|c| {
            c.lines()
                .find_map(|l| l.strip_prefix("0::").map(str::to_owned))
        })
    {
        let base = format!("/sys/fs/cgroup{}", dir.trim());
        let read = |f: &str| -> Option<u64> {
            std::fs::read_to_string(format!("{base}/{f}"))
                .ok()?
                .trim()
                .parse()
                .ok()
        };
        if let (Some(max), Some(current)) = (read("memory.max"), read("memory.current")) {
            available = available.min(max.saturating_sub(current));
        }
    }
    Some(available)
}

/// Tiger-style contiguous difference edge: `lhs - rhs <= weight`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiffEdge {
    pub weight: i64,
    pub lhs: u32,
    pub rhs: u32,
}

const _: () =
    assert!(std::mem::size_of::<DiffEdge>() == 16 && std::mem::align_of::<DiffEdge>() == 8);

/// Outcome of one zero-allocation IDL check on [`IdlWorkspace`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdlOutcome {
    /// Feasible integer potentials are stored in `workspace.dist()`.
    Feasible,
    /// A negative cycle was found; its edge indices are stored in `workspace.cycle_edges()`.
    NegativeCycle,
}

/// Pre-allocated workspace for zero-allocation Bellman-Ford / SPFA negative-cycle detection.
pub struct IdlWorkspace {
    n_terms: usize,
    dist: Vec<i64>,
    pred_edge: Vec<u32>,
    in_queue: Vec<u8>,
    visit_count: Vec<u32>,
    queue: Vec<u32>,
    head_offset: Vec<u32>,
    adj_edges: Vec<u32>,
    cycle_mark: Vec<u8>,
    cycle_buf: Vec<u32>,
}

const NO_EDGE: u32 = u32::MAX;

impl IdlWorkspace {
    /// Allocate workspace buffers for up to `n_terms` vertices and `max_edges` edges.
    pub fn new(n_terms: usize, max_edges: usize) -> Self {
        let queue_cap = (n_terms + 1).max(2);
        Self {
            n_terms,
            dist: vec![0; n_terms],
            pred_edge: vec![NO_EDGE; n_terms],
            in_queue: vec![0; n_terms],
            visit_count: vec![0; n_terms],
            queue: vec![0; queue_cap],
            head_offset: vec![0; n_terms + 1],
            adj_edges: vec![0; max_edges],
            cycle_mark: vec![0; n_terms],
            cycle_buf: Vec::with_capacity(n_terms),
        }
    }

    /// Ensure edge-adjacency capacity without allocating inside `solve_idl`.
    pub fn reserve_edges(&mut self, edge_count: usize) {
        if self.adj_edges.len() < edge_count {
            self.adj_edges.resize(edge_count, 0);
        }
    }

    /// Feasible integer potentials after `IdlOutcome::Feasible`, shifted so `val[0] == 0`.
    pub fn potentials(&self) -> &[i64] {
        &self.dist[..self.n_terms]
    }

    /// Edge indices forming the simple negative cycle after `IdlOutcome::NegativeCycle`.
    pub fn cycle_edge_indices(&self) -> &[u32] {
        &self.cycle_buf
    }

    /// Allocation-free SPFA negative-cycle detection over `edges` (`lhs - rhs <= weight`).
    ///
    /// Precondition: `self.adj_edges.len() >= edges.len()` and every edge endpoint `< n_terms`.
    pub fn solve_idl(&mut self, edges: &[DiffEdge]) -> IdlOutcome {
        let n = self.n_terms;
        debug_assert!(self.adj_edges.len() >= edges.len());

        // Build CSR adjacency indexed by `rhs` (edge `rhs -> lhs` relaxes `dist[lhs]`).
        for off in &mut self.head_offset[..=n] {
            *off = 0;
        }
        for e in edges {
            self.head_offset[e.rhs as usize + 1] += 1;
        }
        for i in 1..=n {
            self.head_offset[i] += self.head_offset[i - 1];
        }
        // Temporarily reuse `visit_count` as write cursor for CSR fill.
        for i in 0..n {
            self.visit_count[i] = self.head_offset[i];
        }
        for (idx, e) in edges.iter().enumerate() {
            let slot = self.visit_count[e.rhs as usize] as usize;
            self.adj_edges[slot] = idx as u32;
            self.visit_count[e.rhs as usize] += 1;
        }

        // Initialize all vertices to 0 (super-source) and enqueue all vertices.
        let q_cap = self.queue.len();
        for i in 0..n {
            self.dist[i] = 0;
            self.pred_edge[i] = NO_EDGE;
            self.in_queue[i] = 1;
            self.visit_count[i] = 0;
            self.queue[i] = i as u32;
        }
        let mut q_head = 0usize;
        let mut q_tail = n % q_cap;
        let mut q_len = n;

        while q_len > 0 {
            let v = self.queue[q_head] as usize;
            q_head += 1;
            if q_head == q_cap {
                q_head = 0;
            }
            q_len -= 1;
            self.in_queue[v] = 0;

            let start = self.head_offset[v] as usize;
            let end = self.head_offset[v + 1] as usize;
            let dv = self.dist[v];

            for pos in start..end {
                let e_idx = self.adj_edges[pos];
                let e = edges[e_idx as usize];
                let u = e.lhs as usize;
                let cand = dv.saturating_add(e.weight);
                if cand < self.dist[u] {
                    self.dist[u] = cand;
                    self.pred_edge[u] = e_idx;
                    if self.in_queue[u] == 0 {
                        self.visit_count[u] += 1;
                        if self.visit_count[u] as usize >= n {
                            self.extract_cycle(u, edges);
                            return IdlOutcome::NegativeCycle;
                        }
                        self.in_queue[u] = 1;
                        self.queue[q_tail] = u as u32;
                        q_tail += 1;
                        if q_tail == q_cap {
                            q_tail = 0;
                        }
                        q_len += 1;
                    }
                }
            }
        }

        // Shift potentials so `dist[0] == 0`.
        let base = self.dist[0];
        for d in &mut self.dist[..n] {
            *d = d.saturating_sub(base);
        }
        IdlOutcome::Feasible
    }

    fn extract_cycle(&mut self, start_node: usize, edges: &[DiffEdge]) {
        let n = self.n_terms;
        let mut cur = start_node;
        for _ in 0..n {
            let e_idx = self.pred_edge[cur];
            debug_assert!(e_idx != NO_EDGE);
            cur = edges[e_idx as usize].rhs as usize;
        }
        for m in &mut self.cycle_mark[..n] {
            *m = 0;
        }
        self.cycle_buf.clear();
        let mut p = cur;
        loop {
            if self.cycle_mark[p] != 0 {
                // Trim any prefix before the repeated vertex `p`.
                let mut trim = 0usize;
                while trim < self.cycle_buf.len()
                    && edges[self.cycle_buf[trim] as usize].lhs as usize != p
                {
                    trim += 1;
                }
                if trim > 0 {
                    self.cycle_buf.copy_within(trim.., 0);
                    self.cycle_buf.truncate(self.cycle_buf.len() - trim);
                }
                break;
            }
            self.cycle_mark[p] = 1;
            let e_idx = self.pred_edge[p];
            self.cycle_buf.push(e_idx);
            p = edges[e_idx as usize].rhs as usize;
        }
    }
}

#[derive(Clone, Default)]
struct BranchState {
    has_false: bool,
    diffs: BTreeMap<(u32, u32), i64>,
    linears: BTreeMap<Vec<(u32, i64)>, i64>,
    eqs: BTreeSet<(u32, u32)>,
    neqs: Vec<(u32, u32)>,
    disjunctions: Vec<Vec<Formula>>,
}

impl BranchState {
    fn add_nnf(&mut self, f: &Formula) {
        match f {
            Formula::True => {}
            Formula::False => self.has_false = true,
            Formula::Atom { atom } => match atom {
                Atom::DiffLe { lhs, rhs, bound } => {
                    self.diffs
                        .entry((*lhs, *rhs))
                        .and_modify(|b| {
                            if *bound < *b {
                                *b = *bound;
                            }
                        })
                        .or_insert(*bound);
                }
                Atom::LinearLe { terms, bound } => {
                    // An overflowing merge keeps the input terms, which the
                    // exact simplex reads with the same meaning.
                    let (tight, tb) =
                        gcd_tighten_linear(terms, *bound).unwrap_or((terms.clone(), *bound));
                    self.linears
                        .entry(tight)
                        .and_modify(|b| *b = (*b).min(tb))
                        .or_insert(tb);
                }
                Atom::Eq { lhs, rhs } => {
                    self.eqs.insert((*lhs, *rhs));
                    self.eqs.insert((*rhs, *lhs));
                    self.diffs
                        .entry((*lhs, *rhs))
                        .and_modify(|b| *b = (*b).min(0))
                        .or_insert(0);
                    self.diffs
                        .entry((*rhs, *lhs))
                        .and_modify(|b| *b = (*b).min(0))
                        .or_insert(0);
                }
                Atom::Neq { lhs, rhs } => {
                    let pair = if *lhs <= *rhs {
                        (*lhs, *rhs)
                    } else {
                        (*rhs, *lhs)
                    };
                    if !self.neqs.contains(&pair) {
                        self.neqs.push(pair);
                    }
                }
            },
            Formula::And { items } => {
                for item in items {
                    self.add_nnf(item);
                }
            }
            Formula::Or { items } => {
                if items.is_empty() {
                    self.has_false = true;
                } else {
                    self.disjunctions.push(items.clone());
                }
            }
            Formula::Not { .. } | Formula::Implies { .. } => {
                unreachable!("non-NNF formula passed to BranchState::add_nnf");
            }
        }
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

fn eval_nnf(f: &Formula, vals: &[i64]) -> bool {
    match f {
        Formula::True => true,
        Formula::False => false,
        Formula::Atom { atom } => match atom {
            Atom::DiffLe { lhs, rhs, bound } => {
                i128::from(vals[*lhs as usize]) - i128::from(vals[*rhs as usize])
                    <= i128::from(*bound)
            }
            Atom::LinearLe { terms, bound } => {
                let mut sum: i128 = 0;
                for &(term, coeff) in terms {
                    sum += i128::from(coeff) * i128::from(vals[term as usize]);
                }
                sum <= i128::from(*bound)
            }
            Atom::Eq { lhs, rhs } => vals[*lhs as usize] == vals[*rhs as usize],
            Atom::Neq { lhs, rhs } => vals[*lhs as usize] != vals[*rhs as usize],
        },
        Formula::And { items } => items.iter().all(|i| eval_nnf(i, vals)),
        Formula::Or { items } => items.iter().any(|i| eval_nnf(i, vals)),
        Formula::Not { .. } | Formula::Implies { .. } => unreachable!(),
    }
}

/// Decide a [`RefinementVc`] under explicit search limits.
pub fn check_vc(vc: &RefinementVc, limits: SolveLimits) -> Result<CheckResult, UfidlError> {
    vc.validate()?;
    let n = vc.terms.len();
    let mut app_indices = Vec::new();
    for (idx, t) in vc.terms.iter().enumerate() {
        if matches!(t, TermDef::App { .. }) {
            app_indices.push(idx as u32);
        }
    }

    let mut root = BranchState::default();
    for a in &vc.assumptions {
        root.add_nnf(&to_nnf(a, false));
    }
    root.add_nnf(&to_nnf(&vc.goal, true));

    let mut workspace = IdlWorkspace::new(n, 256);
    let mut edge_buf = Vec::with_capacity(256);
    let mut stats = CheckStats::default();

    match search_branch(
        vc,
        &app_indices,
        &root,
        &mut workspace,
        &mut edge_buf,
        limits,
        &mut stats,
        0,
    ) {
        BranchOutcome::Unsat(proof) => Ok(CheckResult::Valid { proof, stats }),
        BranchOutcome::Sat(model) => Ok(CheckResult::Invalid { model, stats }),
        BranchOutcome::BudgetExceeded => Ok(CheckResult::BudgetExceeded { stats }),
    }
}

enum BranchOutcome {
    Unsat(UnsatProof),
    Sat(ModelCertificate),
    BudgetExceeded,
}

const MAX_SEARCH_DEPTH: usize = 256;

#[allow(clippy::too_many_arguments)]
fn search_branch(
    vc: &RefinementVc,
    app_indices: &[u32],
    state: &BranchState,
    workspace: &mut IdlWorkspace,
    edge_buf: &mut Vec<DiffEdge>,
    limits: SolveLimits,
    stats: &mut CheckStats,
    depth: usize,
) -> BranchOutcome {
    if depth > MAX_SEARCH_DEPTH {
        return BranchOutcome::BudgetExceeded;
    }
    stats.branches_explored = stats.branches_explored.saturating_add(1);
    if stats.branches_explored > limits.max_branches {
        return BranchOutcome::BudgetExceeded;
    }
    if state.has_false {
        return BranchOutcome::Unsat(UnsatProof::DirectFalse);
    }

    // 1. Congruence closure over active equalities and tight zero-diff pairs.
    let mut uf = UnionFind::new(vc.terms.len());
    for &(a, b) in &state.eqs {
        uf.union(a, b);
    }
    for (&(a, b), &bound) in &state.diffs {
        if bound == 0 && state.diffs.get(&(b, a)) == Some(&0) {
            uf.union(a, b);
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

    // 2. Solve arithmetic relaxation:
    //    - Stage 0 fast path (QF_UFIDL): zero-alloc SPFA when no general `LinearLe` is active.
    //    - Stage 1+2 (QF_UFLIA): exact-rational Dual Simplex + integer branch-and-bound.
    let vals: Vec<i64> = if state.linears.is_empty() {
        edge_buf.clear();
        for (&(lhs, rhs), &weight) in &state.diffs {
            edge_buf.push(DiffEdge { weight, lhs, rhs });
        }
        for step in &congruences {
            edge_buf.push(DiffEdge {
                weight: 0,
                lhs: step.lhs,
                rhs: step.rhs,
            });
            edge_buf.push(DiffEdge {
                weight: 0,
                lhs: step.rhs,
                rhs: step.lhs,
            });
        }

        stats.idl_runs = stats.idl_runs.saturating_add(1);
        if stats.idl_runs > limits.max_idl_runs {
            return BranchOutcome::BudgetExceeded;
        }
        workspace.reserve_edges(edge_buf.len());
        if workspace.solve_idl(edge_buf) == IdlOutcome::NegativeCycle {
            let edges = workspace
                .cycle_edge_indices()
                .iter()
                .map(|&idx| {
                    let e = edge_buf[idx as usize];
                    CycleEdge {
                        lhs: e.lhs,
                        rhs: e.rhs,
                        bound: e.weight,
                    }
                })
                .collect();
            return BranchOutcome::Unsat(UnsatProof::NegativeCycle { congruences, edges });
        }
        workspace.potentials().to_vec()
    } else {
        let mut rows: Vec<LinearRow> =
            Vec::with_capacity(state.diffs.len() + state.linears.len() + congruences.len() * 2);
        // Unit differences cannot overflow; `None` ends the branch as out of budget.
        let difference = |a: u32, b: u32| canonicalize_linear(&[(a, 1), (b, -1)]);
        for (&(lhs, rhs), &bound) in &state.diffs {
            let Some(terms) = difference(lhs, rhs) else {
                return BranchOutcome::BudgetExceeded;
            };
            rows.push(LinearRow { terms, bound });
        }
        for (terms, &bound) in &state.linears {
            rows.push(LinearRow {
                terms: terms.clone(),
                bound,
            });
        }
        for step in &congruences {
            let (Some(ab), Some(ba)) = (
                difference(step.lhs, step.rhs),
                difference(step.rhs, step.lhs),
            ) else {
                return BranchOutcome::BudgetExceeded;
            };
            rows.push(LinearRow {
                terms: ab,
                bound: 0,
            });
            rows.push(LinearRow {
                terms: ba,
                bound: 0,
            });
        }

        match solve_dual_simplex(
            vc.terms.len(),
            &rows,
            limits.max_simplex_pivots,
            &mut stats.simplex_pivots,
        ) {
            SimplexOutcome::BudgetExceeded => return BranchOutcome::BudgetExceeded,
            SimplexOutcome::Unsat(farkas) => {
                let terms = farkas
                    .into_iter()
                    .map(|(row_idx, lambda)| {
                        let (num, den) = lambda.to_string_pair();
                        FarkasTerm {
                            terms: rows[row_idx].terms.clone(),
                            bound: rows[row_idx].bound,
                            num,
                            den,
                        }
                    })
                    .collect();
                return BranchOutcome::Unsat(UnsatProof::Farkas { congruences, terms });
            }
            SimplexOutcome::Feasible(rat_vals) => {
                // Check integrality: if any term `t >= 1` is fractional, branch `t <= floor` vs `t >= floor + 1`.
                let mut int_vals = Vec::with_capacity(rat_vals.len());
                for (t_idx, rv) in rat_vals.iter().enumerate() {
                    if let Some(iv) = rv.to_i64_exact() {
                        int_vals.push(iv);
                    } else {
                        let Some(floor) = rv.floor_i64() else {
                            return BranchOutcome::BudgetExceeded;
                        };
                        let Some(ceil_neg) = floor.checked_add(1).and_then(i64::checked_neg) else {
                            return BranchOutcome::BudgetExceeded;
                        };
                        let term = t_idx as u32;
                        return run_split(
                            vc,
                            app_indices,
                            state,
                            SplitKind::IntegerBranch { term, floor },
                            vec![
                                Formula::Atom {
                                    atom: Atom::DiffLe {
                                        lhs: term,
                                        rhs: 0,
                                        bound: floor,
                                    },
                                },
                                Formula::Atom {
                                    atom: Atom::DiffLe {
                                        lhs: 0,
                                        rhs: term,
                                        bound: ceil_neg,
                                    },
                                },
                            ],
                            workspace,
                            edge_buf,
                            limits,
                            stats,
                            depth,
                        );
                    }
                }
                int_vals
            }
        }
    };

    // 3. Check if any active Neq is violated by `vals` (split into `<` vs `>`).
    for (n_idx, &(lhs, rhs)) in state.neqs.iter().enumerate() {
        if vals[lhs as usize] == vals[rhs as usize] {
            let mut next_state = state.clone();
            next_state.neqs.swap_remove(n_idx);
            return run_split(
                vc,
                app_indices,
                &next_state,
                SplitKind::Disequality { lhs, rhs },
                vec![
                    Formula::Atom {
                        atom: Atom::DiffLe {
                            lhs,
                            rhs,
                            bound: -1,
                        },
                    },
                    Formula::Atom {
                        atom: Atom::DiffLe {
                            lhs: rhs,
                            rhs: lhs,
                            bound: -1,
                        },
                    },
                ],
                workspace,
                edge_buf,
                limits,
                stats,
                depth,
            );
        }
    }

    // 4. Check if any active disjunction is currently unsatisfied by `vals`.
    for (d_idx, disj) in state.disjunctions.iter().enumerate() {
        if !disj.iter().any(|d| eval_nnf(d, &vals)) {
            let mut next_state = state.clone();
            let chosen = next_state.disjunctions.swap_remove(d_idx);
            return run_split(
                vc,
                app_indices,
                &next_state,
                SplitKind::Disjunction {
                    disjuncts: chosen.clone(),
                },
                chosen,
                workspace,
                edge_buf,
                limits,
                stats,
                depth,
            );
        }
    }

    // 5. Nelson-Oppen / Ackermann check: if two App terms have equal arg values
    // under `vals` but unequal term values, split trichotomy on an arg pair not yet Eq.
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
                    return run_split(
                        vc,
                        app_indices,
                        state,
                        SplitKind::Trichotomy { lhs: xa, rhs: xb },
                        vec![
                            Formula::Atom {
                                atom: Atom::DiffLe {
                                    lhs: xa,
                                    rhs: xb,
                                    bound: -1,
                                },
                            },
                            Formula::Atom {
                                atom: Atom::DiffLe {
                                    lhs: xb,
                                    rhs: xa,
                                    bound: -1,
                                },
                            },
                            Formula::Atom {
                                atom: Atom::Eq { lhs: xa, rhs: xb },
                            },
                        ],
                        workspace,
                        edge_buf,
                        limits,
                        stats,
                        depth,
                    );
                }
            }
        }
    }

    // All assumptions, disjunctions, disequalities, and congruences hold!
    BranchOutcome::Sat(ModelCertificate { values: vals })
}

#[allow(clippy::too_many_arguments)]
fn run_split(
    vc: &RefinementVc,
    app_indices: &[u32],
    state: &BranchState,
    split: SplitKind,
    branch_extras: Vec<Formula>,
    workspace: &mut IdlWorkspace,
    edge_buf: &mut Vec<DiffEdge>,
    limits: SolveLimits,
    stats: &mut CheckStats,
    depth: usize,
) -> BranchOutcome {
    let mut proofs = Vec::with_capacity(branch_extras.len());
    for extra in branch_extras {
        let mut child = state.clone();
        child.add_nnf(&to_nnf(&extra, false));
        match search_branch(
            vc,
            app_indices,
            &child,
            workspace,
            edge_buf,
            limits,
            stats,
            depth + 1,
        ) {
            BranchOutcome::Unsat(p) => proofs.push(p),
            BranchOutcome::Sat(m) => return BranchOutcome::Sat(m),
            BranchOutcome::BudgetExceeded => return BranchOutcome::BudgetExceeded,
        }
    }
    BranchOutcome::Unsat(UnsatProof::CaseSplit {
        split,
        branches: proofs,
    })
}

#[cfg(test)]
mod tests;
