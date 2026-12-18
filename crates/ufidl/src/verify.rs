//! Independent, solver-free certificate verifier for `QF_UFIDL`.
//!
//! This module depends only on [`crate::contract`] and the clause form that
//! certificates are written in, and never imports the solver.
//! Every accepted `Valid` or `Invalid` claim is replayed from scratch using
//! exact `i128` arithmetic.

use crate::cnf::{encode_vc, lit_not, AtomTable, Lit};
use crate::contract::{
    canonicalize_linear, gcd_tighten_linear, negate_atom, to_nnf, validate_atom, validate_premise,
    Atom, CheckResult, CongruenceStep, CycleEdge, FarkasTerm, Formula, ModelCertificate,
    RefinementVc, SplitKind, TermDef, TheoryLemma, UfidlError, UnsatProof,
};
use crate::rat::ExactRat;
use num_bigint::BigInt;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::Instant;

mod rup;
#[cfg(test)]
mod tests;

/// Independently verify a [`CheckResult`] against its [`RefinementVc`].
pub fn verify_result(vc: &RefinementVc, result: &CheckResult) -> Result<(), UfidlError> {
    verify_result_by(vc, result, None).map(|_| ())
}

/// Whether a check that may stop at a deadline finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Verified,
    /// The deadline passed before the check finished; nothing was decided.
    DeadlinePassed,
}

/// [`verify_result`] that stops with [`Verdict::DeadlinePassed`] once
/// `deadline` passes while it checks the lemmas or replays the clause trace
/// of a CDCL(T) refutation.
pub fn verify_result_by(
    vc: &RefinementVc,
    result: &CheckResult,
    deadline: Option<Instant>,
) -> Result<Verdict, UfidlError> {
    vc.validate()?;
    match result {
        CheckResult::Valid {
            proof:
                UnsatProof::CdclTheory {
                    lemmas,
                    splits,
                    rup_clauses,
                },
            ..
        } => verify_cdcl_theory(vc, 0, lemmas, splits, rup_clauses, deadline),
        CheckResult::Valid { proof, .. } => check_unsat(vc, proof).map(|()| Verdict::Verified),
        CheckResult::Invalid { model, .. } => check_model(vc, model).map(|()| Verdict::Verified),
        CheckResult::BudgetExceeded { .. } => Err(UfidlError(
            "BudgetExceeded carries no proof or counterexample to verify".into(),
        )),
    }
}

/// Independently check that `model` satisfies every assumption, respects
/// functional congruence on all `App` terms, and falsifies `vc.goal`.
pub fn verify_model(vc: &RefinementVc, model: &ModelCertificate) -> Result<(), UfidlError> {
    vc.validate()?;
    check_model(vc, model)
}

/// [`verify_model`] for a validated `vc`, whose limits keep the exact
/// evaluation in range. A model with wide values is evaluated in `BigInt`.
pub(crate) fn check_model(vc: &RefinementVc, model: &ModelCertificate) -> Result<(), UfidlError> {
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
    if model.wide.is_empty() {
        return check_values(vc, &model.values);
    }
    let mut values: Vec<BigInt> = model.values.iter().map(|&v| BigInt::from(v)).collect();
    let mut previous = 0;
    for (term, value) in &model.wide {
        let slot = *term as usize;
        if *term <= previous || slot >= values.len() {
            return Err(UfidlError(format!(
                "Wide model value of term {term} is out of order or out of range"
            )));
        }
        if model.values[slot] != 0 || i64::try_from(value).is_ok() {
            return Err(UfidlError(format!(
                "Wide model value of term {term} must replace 0 and must not fit i64"
            )));
        }
        values[slot] = value.clone();
        previous = *term;
    }
    check_values(vc, &values)
}

/// A model value that atoms can be evaluated on exactly.
trait Evaluable: Clone + Ord + fmt::Display {
    /// Whether `Σ coeff * vals[term] <= bound`.
    fn linear_le(terms: &[(u32, i64)], vals: &[Self], bound: i64) -> bool;
}

impl Evaluable for i64 {
    fn linear_le(terms: &[(u32, i64)], vals: &[Self], bound: i64) -> bool {
        // Validated coefficients sum to at most 2^62, so the sum fits i128.
        let mut sum: i128 = 0;
        for &(term, coeff) in terms {
            sum += i128::from(coeff) * i128::from(vals[term as usize]);
        }
        sum <= i128::from(bound)
    }
}

impl Evaluable for BigInt {
    fn linear_le(terms: &[(u32, i64)], vals: &[Self], bound: i64) -> bool {
        let mut sum = BigInt::from(0);
        for &(term, coeff) in terms {
            sum += &vals[term as usize] * coeff;
        }
        sum <= BigInt::from(bound)
    }
}

/// Check that `vals` satisfies every assumption, respects functional
/// congruence on all `App` terms, and falsifies `vc.goal`.
fn check_values<V: Evaluable>(vc: &RefinementVc, vals: &[V]) -> Result<(), UfidlError> {
    // Check functional congruence on every pair of App terms with the same symbol.
    let mut seen: BTreeMap<(&str, Vec<&V>), &V> = BTreeMap::new();
    for (idx, term) in vc.terms.iter().enumerate() {
        if let TermDef::App { func, args, .. } = term {
            let arg_vals: Vec<&V> = args.iter().map(|&a| &vals[a as usize]).collect();
            let val = &vals[idx];
            if let Some(&prev) = seen.get(&(func.as_str(), arg_vals.clone())) {
                if prev != val {
                    let shown: Vec<String> = arg_vals.iter().map(ToString::to_string).collect();
                    return Err(UfidlError(format!(
                        "Model violates congruence on {func}([{}]): {prev} != {val}",
                        shown.join(", ")
                    )));
                }
            } else {
                seen.insert((func.as_str(), arg_vals), val);
            }
        }
    }

    for (idx, assumption) in vc.assumptions.iter().enumerate() {
        if !eval_formula(assumption, vals) {
            return Err(UfidlError(format!(
                "Counterexample model falsifies assumption {idx}"
            )));
        }
    }
    if eval_formula(&vc.goal, vals) {
        return Err(UfidlError(
            "Counterexample model satisfies the goal instead of falsifying it".into(),
        ));
    }
    Ok(())
}

fn eval_formula<V: Evaluable>(f: &Formula, vals: &[V]) -> bool {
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

fn eval_atom<V: Evaluable>(atom: &Atom, vals: &[V]) -> bool {
    match atom {
        Atom::DiffLe { lhs, rhs, bound } => V::linear_le(&[(*lhs, 1), (*rhs, -1)], vals, *bound),
        Atom::LinearLe { terms, bound } => V::linear_le(terms, vals, *bound),
        Atom::Eq { lhs, rhs } => vals[*lhs as usize] == vals[*rhs as usize],
        Atom::Neq { lhs, rhs } => vals[*lhs as usize] != vals[*rhs as usize],
    }
}

/// Active facts in the current branch of an UNSAT proof check.
#[derive(Clone, Default)]
struct BranchContext {
    has_false: bool,
    /// Tightest active upper bound `bound` for `lhs - rhs <= bound`.
    diffs: BTreeMap<(u32, u32), i64>,
    /// Tightest active upper bound for canonical (and GCD-tightened) linear constraints.
    linears: BTreeMap<Vec<(u32, i64)>, i64>,
    /// Active `Eq` pairs (symmetric).
    eqs: BTreeSet<(u32, u32)>,
    /// Active `Neq` pairs (symmetric).
    neqs: BTreeSet<(u32, u32)>,
    /// Active disjunctions normalized to NNF.
    disjunctions: Vec<Vec<Formula>>,
}

impl BranchContext {
    /// Record an active constraint. A form whose merged coefficients
    /// overflow is left out, which only removes justification.
    fn record_linear(&mut self, terms: &[(u32, i64)], bound: i64) {
        let Some(canon) = canonicalize_linear(terms) else {
            return;
        };
        self.linears
            .entry(canon)
            .and_modify(|b| *b = (*b).min(bound))
            .or_insert(bound);
        let Some((tight_terms, tight_bound)) = gcd_tighten_linear(terms, bound) else {
            return;
        };
        self.linears
            .entry(tight_terms)
            .and_modify(|b| *b = (*b).min(tight_bound))
            .or_insert(tight_bound);
    }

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
                    self.record_linear(&[(*lhs, 1), (*rhs, -1)], *bound);
                }
                Atom::LinearLe { terms, bound } => {
                    self.record_linear(terms, *bound);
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
                    self.record_linear(&[(*lhs, 1), (*rhs, -1)], 0);
                    self.record_linear(&[(*rhs, 1), (*lhs, -1)], 0);
                }
                Atom::Neq { lhs, rhs } => {
                    self.neqs.insert((*lhs, *rhs));
                    self.neqs.insert((*rhs, *lhs));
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
    vc.validate()?;
    check_unsat(vc, proof)
}

/// [`verify_unsat`] for a validated `vc`.
fn check_unsat(vc: &RefinementVc, proof: &UnsatProof) -> Result<(), UfidlError> {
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
        UnsatProof::Farkas { congruences, terms } => verify_farkas(vc, ctx, congruences, terms),
        UnsatProof::CdclTheory {
            lemmas,
            splits,
            rup_clauses,
        } => verify_cdcl_theory(vc, depth, lemmas, splits, rup_clauses, None).map(|_| ()),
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
                SplitKind::Trichotomy { .. }
                | SplitKind::IntegerBranch { .. }
                | SplitKind::LinearBranch { .. } => tautology_atoms(vc, split)?
                    .into_iter()
                    .map(|atom| Formula::Atom { atom })
                    .collect(),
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

/// The atoms of a split that holds for every integer assignment, so its
/// disjunction is valid: `lhs < rhs`, `rhs < lhs` or `lhs = rhs`, or
/// `term <= floor` or `term >= floor + 1`, for a term or an integer linear form.
fn tautology_atoms(vc: &RefinementVc, split: &SplitKind) -> Result<Vec<Atom>, UfidlError> {
    let n = vc.terms.len() as u32;
    match *split {
        SplitKind::LinearBranch { ref terms, floor } => {
            let le = Atom::LinearLe {
                terms: terms.clone(),
                bound: floor,
            };
            validate_atom(&le, n)?;
            let ge = negate_atom(&le);
            validate_atom(&ge, n)?;
            Ok(vec![le, ge])
        }
        SplitKind::Trichotomy { lhs, rhs } => {
            if lhs >= n || rhs >= n {
                return Err(UfidlError(format!(
                    "Trichotomy split term out of range ({lhs}, {rhs})"
                )));
            }
            Ok(vec![
                Atom::DiffLe {
                    lhs,
                    rhs,
                    bound: -1,
                },
                Atom::DiffLe {
                    lhs: rhs,
                    rhs: lhs,
                    bound: -1,
                },
                Atom::Eq { lhs, rhs },
            ])
        }
        SplitKind::IntegerBranch { term, floor } => {
            if term >= n {
                return Err(UfidlError(format!(
                    "IntegerBranch term out of range ({term} >= {n})"
                )));
            }
            let ceil_neg = floor
                .checked_add(1)
                .and_then(i64::checked_neg)
                .ok_or_else(|| UfidlError("IntegerBranch floor overflow".into()))?;
            Ok(vec![
                Atom::DiffLe {
                    lhs: term,
                    rhs: 0,
                    bound: floor,
                },
                Atom::DiffLe {
                    lhs: 0,
                    rhs: term,
                    bound: ceil_neg,
                },
            ])
        }
        _ => Err(UfidlError(
            "CdclTheory splits must be trichotomy, integer-branch or linear-branch splits".into(),
        )),
    }
}

/// Check a CDCL(T) refutation: each lemma's theory proof, then its clause
/// trace.
fn verify_cdcl_theory(
    vc: &RefinementVc,
    depth: usize,
    lemmas: &[TheoryLemma],
    splits: &[SplitKind],
    rup_clauses: &[Vec<Lit>],
    deadline: Option<Instant>,
) -> Result<Verdict, UfidlError> {
    let n = vc.terms.len() as u32;
    for (idx, lemma) in lemmas.iter().enumerate() {
        if passed(deadline) {
            return Ok(Verdict::DeadlinePassed);
        }
        let mut lctx = BranchContext::default();
        for atom in &lemma.premises {
            validate_premise(atom, n)
                .map_err(|e| UfidlError(format!("CdclTheory lemma {idx} premise: {e}")))?;
            lctx.add_nnf(&Formula::Atom { atom: atom.clone() });
        }
        verify_branch(vc, &lctx, &lemma.proof, depth + 1)
            .map_err(|e| UfidlError(format!("CdclTheory lemma {idx} failed verification: {e}")))?;
    }
    verify_clause_trace(vc, lemmas, splits, rup_clauses, deadline)
}

fn passed(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|d| Instant::now() >= d)
}

/// Check that the learned clauses of a CDCL(T) certificate refute the
/// input. The clause database is the clause form of `assumptions /\ !goal`,
/// each split's disjunction and each lemma's negated premises; every
/// learned clause must follow from the clauses before it by reverse unit
/// propagation, and the database must end in a unit-propagation conflict.
fn verify_clause_trace(
    vc: &RefinementVc,
    lemmas: &[TheoryLemma],
    splits: &[SplitKind],
    rup_clauses: &[Vec<Lit>],
    deadline: Option<Instant>,
) -> Result<Verdict, UfidlError> {
    let mut table = AtomTable::new();
    let mut clauses = encode_vc(vc, &mut table, |_, _| {});
    for split in splits {
        let clause = tautology_atoms(vc, split)?
            .into_iter()
            .map(|atom| table.intern(atom))
            .collect();
        clauses.push(clause);
    }
    for lemma in lemmas {
        let clause = lemma
            .premises
            .iter()
            .map(|atom| lit_not(table.intern(atom.clone())))
            .collect();
        clauses.push(clause);
    }
    rup::check(table.num_vars(), clauses, rup_clauses, deadline)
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

fn replay_congruences(
    vc: &RefinementVc,
    ctx: &BranchContext,
    congruences: &[CongruenceStep],
) -> Result<VerifyUf, UfidlError> {
    let n = vc.terms.len();
    let mut uf = VerifyUf::new(n);
    for &(a, b) in &ctx.eqs {
        uf.union(a, b);
    }
    for (&(a, b), &bound) in &ctx.diffs {
        if bound == 0 && ctx.diffs.get(&(b, a)) == Some(&0) {
            uf.union(a, b);
        }
    }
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
    Ok(uf)
}

fn verify_farkas(
    vc: &RefinementVc,
    ctx: &BranchContext,
    congruences: &[CongruenceStep],
    terms: &[FarkasTerm],
) -> Result<(), UfidlError> {
    if terms.is_empty() {
        return Err(UfidlError(
            "Farkas proof has no weighted constraints".into(),
        ));
    }
    let n = vc.terms.len() as u32;
    let mut uf = replay_congruences(vc, ctx, congruences)?;

    let mut var_sums: BTreeMap<u32, ExactRat> = BTreeMap::new();
    let mut rhs_sum = ExactRat::ZERO;

    for (idx, ft) in terms.iter().enumerate() {
        let lambda = &ft.multiplier;
        // `ExactRat`'s constructors keep it canonical, so this cannot fail
        // today. It is a second line of defence in trusted checking code,
        // whose sign test below relies on the form; do not remove it as
        // unreachable.
        if !lambda.is_canonical() {
            return Err(UfidlError(format!(
                "FarkasTerm {idx} multiplier is not in canonical form"
            )));
        }
        if !lambda.is_positive() {
            return Err(UfidlError(format!(
                "FarkasTerm {idx} multiplier must be strictly positive"
            )));
        }
        for &(t, _) in &ft.terms {
            if t >= n {
                return Err(UfidlError(format!(
                    "FarkasTerm {idx} term index {t} out of range (>= {n})"
                )));
            }
        }
        let canon = canonicalize_linear(&ft.terms).ok_or_else(|| {
            UfidlError(format!(
                "FarkasTerm {idx} coefficients overflow 64 bits when merged"
            ))
        })?;
        let justified = match ctx.linears.get(&canon) {
            Some(&active_bound) if active_bound <= ft.bound => true,
            _ => {
                // Also accept `a - b <= 0` / `b - a <= 0` for any proven equality `uf.same(a, b)`.
                ft.bound >= 0
                    && match canon.as_slice() {
                        [(a, 1), (b, -1)] | [(a, -1), (b, 1)] => uf.same(*a, *b),
                        [(a, 1)] | [(a, -1)] => uf.same(*a, 0),
                        [] => true,
                        _ => false,
                    }
            }
        };
        if !justified {
            return Err(UfidlError(format!(
                "FarkasTerm {idx} ({canon:?} <= {}) is not justified by active constraints or proven equalities",
                ft.bound
            )));
        }

        for &(t, c) in &canon {
            let addend = lambda * &ExactRat::from_i64(c);
            let entry = var_sums.entry(t).or_insert(ExactRat::ZERO);
            *entry = &*entry + &addend;
        }
        let rhs_add = lambda * &ExactRat::from_i64(ft.bound);
        rhs_sum = &rhs_sum + &rhs_add;
    }

    for (term, sum) in &var_sums {
        if !sum.is_zero() {
            return Err(UfidlError(format!(
                "Farkas proof failed to cancel variable {term}: residual coefficient {sum}"
            )));
        }
    }
    if !rhs_sum.is_negative() {
        return Err(UfidlError(format!(
            "Farkas proof RHS sum {rhs_sum} is not strictly negative"
        )));
    }
    Ok(())
}
