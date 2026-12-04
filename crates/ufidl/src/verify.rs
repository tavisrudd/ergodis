//! Independent, solver-free certificate verifier for `QF_UFIDL`.
//!
//! This module depends only on [`crate::contract`] and never imports the solver.
//! Every accepted `Valid` or `Invalid` claim is replayed from scratch using
//! exact `i128` arithmetic.

use crate::contract::{
    to_nnf, Atom, CheckResult, CongruenceStep, CycleEdge, Formula, ModelCertificate, RefinementVc,
    SplitKind, TermDef, UfidlError, UnsatProof,
};
use std::collections::{BTreeMap, BTreeSet};

/// Independently verify a [`CheckResult`] against its [`RefinementVc`].
pub fn verify_result(vc: &RefinementVc, result: &CheckResult) -> Result<(), UfidlError> {
    vc.validate()?;
    match result {
        CheckResult::Valid { proof, .. } => verify_unsat(vc, proof),
        CheckResult::Invalid { model, .. } => verify_model(vc, model),
        CheckResult::BudgetExceeded { .. } => Err(UfidlError(
            "BudgetExceeded carries no proof or counterexample to verify".into(),
        )),
    }
}

/// Independently check that `model` satisfies every assumption, respects
/// functional congruence on all `App` terms, and falsifies `vc.goal`.
pub fn verify_model(vc: &RefinementVc, model: &ModelCertificate) -> Result<(), UfidlError> {
    if model.values.len() != vc.terms.len() {
        return Err(UfidlError(format!(
            "Model length {} does not match term count {}",
            model.values.len(),
            vc.terms.len()
        )));
    }
    if model.values[0] != 0 {
        return Err(UfidlError(format!(
            "Model must assign 0 to TermDef::Zero, got {}",
            model.values[0]
        )));
    }

    // Check functional congruence on every pair of App terms with the same symbol.
    let mut seen: BTreeMap<(&str, Vec<i64>), i64> = BTreeMap::new();
    for (idx, term) in vc.terms.iter().enumerate() {
        if let TermDef::App { func, args, .. } = term {
            let arg_vals: Vec<i64> = args.iter().map(|&a| model.values[a as usize]).collect();
            let val = model.values[idx];
            if let Some(&prev) = seen.get(&(func.as_str(), arg_vals.clone())) {
                if prev != val {
                    return Err(UfidlError(format!(
                        "Model violates congruence on {func}({arg_vals:?}): {prev} != {val}"
                    )));
                }
            } else {
                seen.insert((func.as_str(), arg_vals), val);
            }
        }
    }

    for (idx, assumption) in vc.assumptions.iter().enumerate() {
        if !eval_formula(assumption, &model.values) {
            return Err(UfidlError(format!(
                "Counterexample model falsifies assumption {idx}"
            )));
        }
    }
    if eval_formula(&vc.goal, &model.values) {
        return Err(UfidlError(
            "Counterexample model satisfies the goal instead of falsifying it".into(),
        ));
    }
    Ok(())
}

fn eval_formula(f: &Formula, vals: &[i64]) -> bool {
    match f {
        Formula::True => true,
        Formula::False => false,
        Formula::Atom { atom } => eval_atom(atom, vals),
        Formula::Not { inner } => !eval_formula(inner, vals),
        Formula::And { items } => items.iter().all(|i| eval_formula(i, vals)),
        Formula::Or { items } => items.iter().any(|i| eval_formula(i, vals)),
        Formula::Implies { lhs, rhs } => !eval_formula(lhs, vals) || eval_formula(rhs, vals),
    }
}

fn eval_atom(atom: &Atom, vals: &[i64]) -> bool {
    match *atom {
        Atom::DiffLe { lhs, rhs, bound } => {
            i128::from(vals[lhs as usize]) - i128::from(vals[rhs as usize]) <= i128::from(bound)
        }
        Atom::Eq { lhs, rhs } => vals[lhs as usize] == vals[rhs as usize],
        Atom::Neq { lhs, rhs } => vals[lhs as usize] != vals[rhs as usize],
    }
}

/// Active facts in the current branch of an UNSAT proof check.
#[derive(Clone, Default)]
struct BranchContext {
    has_false: bool,
    /// Tightest active upper bound `bound` for `lhs - rhs <= bound`.
    diffs: BTreeMap<(u32, u32), i64>,
    /// Active `Eq` pairs (symmetric).
    eqs: BTreeSet<(u32, u32)>,
    /// Active `Neq` pairs (symmetric).
    neqs: BTreeSet<(u32, u32)>,
    /// Active disjunctions normalized to NNF.
    disjunctions: Vec<Vec<Formula>>,
}

impl BranchContext {
    fn add_nnf(&mut self, f: &Formula) {
        match f {
            Formula::True => {}
            Formula::False => self.has_false = true,
            Formula::Atom { atom } => match *atom {
                Atom::DiffLe { lhs, rhs, bound } => {
                    self.diffs
                        .entry((lhs, rhs))
                        .and_modify(|b| {
                            if bound < *b {
                                *b = bound;
                            }
                        })
                        .or_insert(bound);
                }
                Atom::Eq { lhs, rhs } => {
                    self.eqs.insert((lhs, rhs));
                    self.eqs.insert((rhs, lhs));
                    self.diffs
                        .entry((lhs, rhs))
                        .and_modify(|b| *b = (*b).min(0))
                        .or_insert(0);
                    self.diffs
                        .entry((rhs, lhs))
                        .and_modify(|b| *b = (*b).min(0))
                        .or_insert(0);
                }
                Atom::Neq { lhs, rhs } => {
                    self.neqs.insert((lhs, rhs));
                    self.neqs.insert((rhs, lhs));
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
                // Always normalized via to_nnf before calling add_nnf.
                unreachable!("non-NNF formula passed to BranchContext::add_nnf");
            }
        }
    }
}

/// Independently verify an [`UnsatProof`] for `assumptions /\ !goal`.
pub fn verify_unsat(vc: &RefinementVc, proof: &UnsatProof) -> Result<(), UfidlError> {
    let mut ctx = BranchContext::default();
    for a in &vc.assumptions {
        ctx.add_nnf(&to_nnf(a, false));
    }
    ctx.add_nnf(&to_nnf(&vc.goal, true));
    verify_branch(vc, &ctx, proof, 0)
}

const MAX_PROOF_DEPTH: usize = 512;

fn verify_branch(
    vc: &RefinementVc,
    ctx: &BranchContext,
    proof: &UnsatProof,
    depth: usize,
) -> Result<(), UfidlError> {
    if depth > MAX_PROOF_DEPTH {
        return Err(UfidlError(
            "UNSAT proof exceeds maximum nesting depth".into(),
        ));
    }
    match proof {
        UnsatProof::DirectFalse => {
            if ctx.has_false {
                Ok(())
            } else {
                Err(UfidlError(
                    "DirectFalse proof used in a branch where False is not active".into(),
                ))
            }
        }
        UnsatProof::NegativeCycle { congruences, edges } => {
            verify_negative_cycle(vc, ctx, congruences, edges)
        }
        UnsatProof::CaseSplit { split, branches } => {
            let branch_formulas: Vec<Formula> = match split {
                SplitKind::Disjunction { disjuncts } => {
                    if !ctx.disjunctions.iter().any(|d| d == disjuncts) {
                        return Err(UfidlError(
                            "CaseSplit references a disjunction not active in this branch".into(),
                        ));
                    }
                    disjuncts.clone()
                }
                SplitKind::Disequality { lhs, rhs } => {
                    if !ctx.neqs.contains(&(*lhs, *rhs)) {
                        return Err(UfidlError(format!(
                            "Disequality split ({lhs} != {rhs}) not active in this branch"
                        )));
                    }
                    vec![
                        Formula::Atom {
                            atom: Atom::DiffLe {
                                lhs: *lhs,
                                rhs: *rhs,
                                bound: -1,
                            },
                        },
                        Formula::Atom {
                            atom: Atom::DiffLe {
                                lhs: *rhs,
                                rhs: *lhs,
                                bound: -1,
                            },
                        },
                    ]
                }
                SplitKind::Trichotomy { lhs, rhs } => {
                    let n = vc.terms.len() as u32;
                    if *lhs >= n || *rhs >= n {
                        return Err(UfidlError(format!(
                            "Trichotomy split term out of range ({lhs}, {rhs})"
                        )));
                    }
                    vec![
                        Formula::Atom {
                            atom: Atom::DiffLe {
                                lhs: *lhs,
                                rhs: *rhs,
                                bound: -1,
                            },
                        },
                        Formula::Atom {
                            atom: Atom::DiffLe {
                                lhs: *rhs,
                                rhs: *lhs,
                                bound: -1,
                            },
                        },
                        Formula::Atom {
                            atom: Atom::Eq {
                                lhs: *lhs,
                                rhs: *rhs,
                            },
                        },
                    ]
                }
            };

            if branches.len() != branch_formulas.len() {
                return Err(UfidlError(format!(
                    "CaseSplit expected {} branches, got {}",
                    branch_formulas.len(),
                    branches.len()
                )));
            }
            for (extra, sub_proof) in branch_formulas.iter().zip(branches.iter()) {
                let mut child = ctx.clone();
                child.add_nnf(&to_nnf(extra, false));
                verify_branch(vc, &child, sub_proof, depth + 1)?;
            }
            Ok(())
        }
    }
}

/// Simple union-find used solely by the independent verifier to check equality
/// transitivity and congruence steps.
struct VerifyUf {
    parent: Vec<u32>,
}

impl VerifyUf {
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

    fn union(&mut self, a: u32, b: u32) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[rb as usize] = ra;
        }
    }

    fn same(&mut self, a: u32, b: u32) -> bool {
        self.find(a) == self.find(b)
    }
}

fn verify_negative_cycle(
    vc: &RefinementVc,
    ctx: &BranchContext,
    congruences: &[CongruenceStep],
    edges: &[CycleEdge],
) -> Result<(), UfidlError> {
    if edges.is_empty() {
        return Err(UfidlError("NegativeCycle has no edges".into()));
    }
    let n = vc.terms.len();
    let mut uf = VerifyUf::new(n);

    // Seed equivalence relation with active Eq atoms and tight zero-diff pairs.
    for &(a, b) in &ctx.eqs {
        uf.union(a, b);
    }
    for (&(a, b), &bound) in &ctx.diffs {
        if bound <= 0 {
            if let Some(&rev) = ctx.diffs.get(&(b, a)) {
                if rev <= 0 && bound == 0 && rev == 0 {
                    uf.union(a, b);
                }
            }
        }
    }

    // Replay each claimed congruence step in order.
    for step in congruences {
        let (a, b) = (step.lhs as usize, step.rhs as usize);
        if a >= n || b >= n {
            return Err(UfidlError(format!(
                "CongruenceStep term out of range ({a}, {b})"
            )));
        }
        match (&vc.terms[a], &vc.terms[b]) {
            (
                TermDef::App {
                    func: fa,
                    args: args_a,
                    ..
                },
                TermDef::App {
                    func: fb,
                    args: args_b,
                    ..
                },
            ) if fa == fb && args_a.len() == args_b.len() => {
                for (&xa, &xb) in args_a.iter().zip(args_b.iter()) {
                    if !uf.same(xa, xb) {
                        return Err(UfidlError(format!(
                            "CongruenceStep ({a} == {b}) unjustified: args {xa} and {xb} are not proven equal"
                        )));
                    }
                }
                uf.union(step.lhs, step.rhs);
            }
            _ => {
                return Err(UfidlError(format!(
                    "CongruenceStep ({a} == {b}) does not match two compatible App terms"
                )));
            }
        }
    }

    // Verify each cycle edge is justified, forms a closed cycle, and sums to < 0.
    let mut sum: i128 = 0;
    for (idx, edge) in edges.iter().enumerate() {
        if (edge.lhs as usize) >= n || (edge.rhs as usize) >= n {
            return Err(UfidlError(format!(
                "CycleEdge {idx} term out of range ({}, {})",
                edge.lhs, edge.rhs
            )));
        }
        let next = &edges[(idx + 1) % edges.len()];
        if edge.rhs != next.lhs {
            return Err(UfidlError(format!(
                "CycleEdge {idx} does not chain to edge {}: {} != {}",
                (idx + 1) % edges.len(),
                edge.rhs,
                next.lhs
            )));
        }
        let justified = match ctx.diffs.get(&(edge.lhs, edge.rhs)) {
            Some(&active_bound) if active_bound <= edge.bound => true,
            _ => edge.bound >= 0 && uf.same(edge.lhs, edge.rhs),
        };
        if !justified {
            return Err(UfidlError(format!(
                "CycleEdge {idx} ({} - {} <= {}) is not justified by active constraints or proven equalities",
                edge.lhs, edge.rhs, edge.bound
            )));
        }
        sum += i128::from(edge.bound);
    }

    if sum >= 0 {
        return Err(UfidlError(format!(
            "Cycle weight sum {sum} is not negative"
        )));
    }
    Ok(())
}
