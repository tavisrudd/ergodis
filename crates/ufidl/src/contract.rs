//! Wire contract and proof certificate types for `QF_UFIDL` refinement checks.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Maximum number of terms admitted in a single verification condition.
pub const MAX_TERMS: usize = 4096;
/// Maximum AST nodes admitted in a formula.
pub const MAX_FORMULA_NODES: usize = 8192;
/// Maximum argument arity of an uninterpreted function application.
pub const MAX_APP_ARITY: usize = 16;
/// Maximum magnitude allowed on a difference bound `|c|` to prevent `i64` overflow.
pub const MAX_BOUND_ABS: i64 = 1_000_000_000_000;
/// Maximum number of terms in a single `LinearLe` constraint.
pub const MAX_LINEAR_TERMS: usize = 128;
/// Maximum coefficient magnitude in a `LinearLe` constraint.
pub const MAX_COEFF_ABS: i64 = 1_000_000_000;

/// Definition of a term in a `QF_UFIDL` verification condition.
///
/// Term `0` is always the implicit integer constant `0` (`TermDef::Zero`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TermDef {
    /// Implicit constant `0`. Must appear only at index `0`.
    Zero,
    /// Named integer variable (e.g., `i`, `n`, `x`).
    Var { name: String },
    /// Uninterpreted function application `func(args...)` (e.g., `len(xs)`).
    App {
        name: String,
        func: String,
        args: Vec<u32>,
    },
}

/// Atomic predicate in `QF_UFLIA` (with `QF_UFIDL` fast path).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Atom {
    /// Integer difference constraint: `lhs - rhs <= bound`.
    DiffLe { lhs: u32, rhs: u32, bound: i64 },
    /// General linear integer inequality: `sum (coeff * term) <= bound`.
    LinearLe { terms: Vec<(u32, i64)>, bound: i64 },
    /// Equality: `lhs == rhs` (both EUF congruence and `lhs - rhs == 0`).
    Eq { lhs: u32, rhs: u32 },
    /// Disequality: `lhs != rhs`.
    Neq { lhs: u32, rhs: u32 },
}

/// Quantifier-free Boolean combination of `QF_UFIDL` atoms.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Formula {
    True,
    False,
    Atom {
        atom: Atom,
    },
    Not {
        inner: Box<Formula>,
    },
    And {
        items: Vec<Formula>,
    },
    Or {
        items: Vec<Formula>,
    },
    Implies {
        lhs: Box<Formula>,
        rhs: Box<Formula>,
    },
}

impl Drop for Formula {
    /// Drops nested subformulas from a heap stack, so dropping a formula of
    /// any depth never recurses. A formula whose children are all leaves
    /// returns at once without allocating.
    fn drop(&mut self) {
        if !has_compound_child(self) {
            return;
        }
        let mut stack = Vec::new();
        detach_children(self, &mut stack);
        while let Some(mut f) = stack.pop() {
            detach_children(&mut f, &mut stack);
        }
    }
}

fn is_leaf(f: &Formula) -> bool {
    matches!(f, Formula::True | Formula::False | Formula::Atom { .. })
}

fn has_compound_child(f: &Formula) -> bool {
    match f {
        Formula::Not { inner } => !is_leaf(inner),
        Formula::And { items } | Formula::Or { items } => items.iter().any(|i| !is_leaf(i)),
        Formula::Implies { lhs, rhs } => !is_leaf(lhs) || !is_leaf(rhs),
        _ => false,
    }
}

/// Move the children of `f` onto `stack`, leaving leaves in their place.
fn detach_children(f: &mut Formula, stack: &mut Vec<Formula>) {
    match f {
        Formula::Not { inner } => stack.push(std::mem::replace(&mut **inner, Formula::True)),
        Formula::And { items } | Formula::Or { items } => stack.append(items),
        Formula::Implies { lhs, rhs } => {
            stack.push(std::mem::replace(&mut **lhs, Formula::True));
            stack.push(std::mem::replace(&mut **rhs, Formula::True));
        }
        _ => {}
    }
}

/// A refinement-type verification condition: `assumptions => goal`.
///
/// The VC is valid iff `And(assumptions) /\ Not(goal)` is unsatisfiable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefinementVc {
    pub terms: Vec<TermDef>,
    pub assumptions: Vec<Formula>,
    pub goal: Formula,
}

/// Counterexample model proving a VC is invalid (i.e. `assumptions /\ !goal` is SAT).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCertificate {
    /// Concrete integer assignment for every term `0..terms.len()`, with `values[0] == 0`.
    pub values: Vec<i64>,
}

/// One congruence deduction: `t1 == t2` because both apply the same function
/// symbol and every argument pair is already equal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CongruenceStep {
    pub lhs: u32,
    pub rhs: u32,
}

/// One directed edge `lhs - rhs <= bound` participating in a negative cycle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CycleEdge {
    pub lhs: u32,
    pub rhs: u32,
    pub bound: i64,
}

/// One linear inequality weighted by a positive exact rational multiplier `num / den`
/// in a Farkas-lemma UNSAT proof.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FarkasTerm {
    pub terms: Vec<(u32, i64)>,
    pub bound: i64,
    pub num: String,
    pub den: String,
}

/// Justifies a case split in an [`UnsatProof`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SplitKind {
    /// Splitting on an explicit disjunction already active in the current branch.
    Disjunction { disjuncts: Vec<Formula> },
    /// Splitting an active `Neq(lhs, rhs)` into `lhs - rhs <= -1` and `rhs - lhs <= -1`.
    Disequality { lhs: u32, rhs: u32 },
    /// Valid integer trichotomy tautology: `lhs - rhs <= -1`, `rhs - lhs <= -1`, or `Eq(lhs, rhs)`.
    Trichotomy { lhs: u32, rhs: u32 },
    /// Valid integer branch-and-bound split: `term <= floor` or `term >= floor + 1`.
    IntegerBranch { term: u32, floor: i64 },
    /// Valid integer split on an integer linear form:
    /// `sum coeff * term <= floor` or `sum coeff * term >= floor + 1`.
    LinearBranch { terms: Vec<(u32, i64)>, floor: i64 },
}

/// One independently checkable theory-conflict lemma (`premises => False`)
/// learned during CDCL(T) search.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TheoryLemma {
    pub premises: Vec<Atom>,
    pub proof: UnsatProof,
}

/// Independently checkable proof that `assumptions /\ !goal` is unsatisfiable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "node", rename_all = "snake_case")]
pub enum UnsatProof {
    /// Direct contradiction: `False` is active in the current branch.
    DirectFalse,
    /// Negative-weight cycle in the integer difference graph after applying
    /// zero or more congruence steps.
    NegativeCycle {
        congruences: Vec<CongruenceStep>,
        edges: Vec<CycleEdge>,
    },
    /// Farkas-lemma linear combination proving `0 <= -c` (`c > 0`) after applying
    /// zero or more congruence steps.
    Farkas {
        congruences: Vec<CongruenceStep>,
        terms: Vec<FarkasTerm>,
    },
    /// Exhaustive case split whose every branch is refuted.
    CaseSplit {
        split: SplitKind,
        branches: Vec<UnsatProof>,
    },
    /// CDCL(T) refutation: independently checkable theory-conflict lemmas,
    /// the integer splits whose disjunctions were added as clauses, and the
    /// learned clauses in order, each a reverse-unit-propagation (RUP)
    /// consequence of the clause form of the input, the negated lemma
    /// premises, the splits and the clauses before it. Literals are numbered
    /// by the clause encoding of the input, followed by the split atoms in
    /// order.
    CdclTheory {
        lemmas: Vec<TheoryLemma>,
        #[serde(default)]
        splits: Vec<SplitKind>,
        rup_clauses: Vec<Vec<u32>>,
    },
}

/// Execution counters returned alongside a check result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckStats {
    pub branches_explored: u32,
    pub idl_runs: u32,
    pub simplex_pivots: u32,
    pub congruence_steps: u32,
}

/// Result of checking a [`RefinementVc`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CheckResult {
    /// The refinement obligation holds for all integer assignments and interpretations.
    Valid {
        proof: UnsatProof,
        stats: CheckStats,
    },
    /// Counterexample found where all assumptions hold and the goal is false.
    Invalid {
        model: ModelCertificate,
        stats: CheckStats,
    },
    /// Explicit search budget was reached before deciding the VC.
    BudgetExceeded { stats: CheckStats },
}

/// Errors from input validation, solving, or independent certificate verification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UfidlError(pub String);

impl fmt::Display for UfidlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UfidlError {}

impl RefinementVc {
    /// Validate structural invariants and bounds before solving or verifying.
    pub fn validate(&self) -> Result<(), UfidlError> {
        if self.terms.is_empty() || self.terms.len() > MAX_TERMS {
            return Err(UfidlError(format!(
                "Term count {} out of bounds (1..={MAX_TERMS})",
                self.terms.len()
            )));
        }
        if !matches!(self.terms[0], TermDef::Zero) {
            return Err(UfidlError("Term 0 must be TermDef::Zero".into()));
        }
        let n = self.terms.len() as u32;
        for (idx, term) in self.terms.iter().enumerate() {
            match term {
                TermDef::Zero if idx != 0 => {
                    return Err(UfidlError(
                        "TermDef::Zero is allowed only at index 0".into(),
                    ));
                }
                TermDef::App { func, args, .. } => {
                    if func.is_empty() {
                        return Err(UfidlError(format!(
                            "App term {idx} has empty function name"
                        )));
                    }
                    if args.is_empty() || args.len() > MAX_APP_ARITY {
                        return Err(UfidlError(format!(
                            "App term {idx} arity {} out of bounds (1..={MAX_APP_ARITY})",
                            args.len()
                        )));
                    }
                    for &arg in args {
                        if arg >= idx as u32 {
                            return Err(UfidlError(format!(
                                "App term {idx} argument {arg} must refer to an earlier term"
                            )));
                        }
                    }
                }
                _ => {}
            }
        }
        let mut nodes = 0usize;
        for f in &self.assumptions {
            validate_formula(f, n, &mut nodes)?;
        }
        validate_formula(&self.goal, n, &mut nodes)?;
        Ok(())
    }
}

fn validate_formula(f: &Formula, n_terms: u32, nodes: &mut usize) -> Result<(), UfidlError> {
    *nodes += 1;
    if *nodes > MAX_FORMULA_NODES {
        return Err(UfidlError(format!(
            "Formula exceeds maximum node bound ({MAX_FORMULA_NODES})"
        )));
    }
    match f {
        Formula::True | Formula::False => Ok(()),
        Formula::Atom { atom } => validate_atom(atom, n_terms),
        Formula::Not { inner } => validate_formula(inner, n_terms, nodes),
        Formula::And { items } | Formula::Or { items } => {
            for item in items {
                validate_formula(item, n_terms, nodes)?;
            }
            Ok(())
        }
        Formula::Implies { lhs, rhs } => {
            validate_formula(lhs, n_terms, nodes)?;
            validate_formula(rhs, n_terms, nodes)
        }
    }
}

/// Validate an input atom: term indices in range, at most
/// `MAX_LINEAR_TERMS` terms, coefficients within `MAX_COEFF_ABS` and the
/// bound within `MAX_BOUND_ABS`, so negation and GCD tightening are exact.
pub(crate) fn validate_atom(atom: &Atom, n_terms: u32) -> Result<(), UfidlError> {
    validate_atom_within(atom, n_terms, MAX_BOUND_ABS.unsigned_abs())
}

/// [`validate_atom`] for a certificate's lemma premise. A premise may carry
/// a split bound beyond `MAX_BOUND_ABS`, so its bound is only kept off
/// `i64::MIN`, which keeps its negation exact; the other limits are the
/// input's.
pub(crate) fn validate_premise(atom: &Atom, n_terms: u32) -> Result<(), UfidlError> {
    validate_atom_within(atom, n_terms, i64::MAX.unsigned_abs())
}

fn validate_atom_within(atom: &Atom, n_terms: u32, max_bound: u64) -> Result<(), UfidlError> {
    match atom {
        Atom::DiffLe { lhs, rhs, bound } => {
            if *lhs >= n_terms || *rhs >= n_terms {
                return Err(UfidlError(format!(
                    "DiffLe term index out of range ({lhs}, {rhs} >= {n_terms})"
                )));
            }
            if bound.unsigned_abs() > max_bound {
                return Err(UfidlError(format!(
                    "DiffLe bound {bound} exceeds maximum magnitude {max_bound}"
                )));
            }
            Ok(())
        }
        Atom::LinearLe { terms, bound } => {
            if terms.len() > MAX_LINEAR_TERMS {
                return Err(UfidlError(format!(
                    "LinearLe term count {} exceeds maximum {MAX_LINEAR_TERMS}",
                    terms.len()
                )));
            }
            if bound.unsigned_abs() > max_bound {
                return Err(UfidlError(format!(
                    "LinearLe bound {bound} exceeds maximum magnitude {max_bound}"
                )));
            }
            for &(term, coeff) in terms {
                if term >= n_terms {
                    return Err(UfidlError(format!(
                        "LinearLe term index {term} out of range (>= {n_terms})"
                    )));
                }
                if coeff.unsigned_abs() > MAX_COEFF_ABS.unsigned_abs() {
                    return Err(UfidlError(format!(
                        "LinearLe coefficient {coeff} exceeds maximum magnitude {MAX_COEFF_ABS}"
                    )));
                }
            }
            Ok(())
        }
        Atom::Eq { lhs, rhs } | Atom::Neq { lhs, rhs } => {
            if *lhs >= n_terms || *rhs >= n_terms {
                return Err(UfidlError(format!(
                    "Equality term index out of range ({lhs}, {rhs} >= {n_terms})"
                )));
            }
            Ok(())
        }
    }
}

/// Canonicalize a linear combination by dropping `term == 0`, summing duplicate
/// variable coefficients, dropping zero sums, and sorting ascending by term index.
pub fn canonicalize_linear(terms: &[(u32, i64)]) -> Vec<(u32, i64)> {
    let mut map = std::collections::BTreeMap::<u32, i64>::new();
    for &(term, coeff) in terms {
        if term == 0 || coeff == 0 {
            continue;
        }
        *map.entry(term).or_insert(0) += coeff;
    }
    map.into_iter().filter(|&(_, c)| c != 0).collect()
}

/// Exact integer GCD tightening: if all coefficients share `g >= 2`, divide
/// coefficients by `g` and tighten `bound` to `floor(bound / g)`.
pub fn gcd_tighten_linear(terms: &[(u32, i64)], bound: i64) -> (Vec<(u32, i64)>, i64) {
    let canon = canonicalize_linear(terms);
    if canon.is_empty() {
        return (canon, bound);
    }
    let mut g: u64 = 0;
    for &(_, c) in &canon {
        let a = c.unsigned_abs();
        g = if g == 0 { a } else { gcd_u64(g, a) };
    }
    // `g` is `2^63` only when every coefficient is `i64::MIN`, which
    // validation refuses; such a form is left as it is.
    let Ok(gi) = i64::try_from(g) else {
        return (canon, bound);
    };
    if gi <= 1 {
        return (canon, bound);
    }
    let tightened: Vec<(u32, i64)> = canon.into_iter().map(|(t, c)| (t, c / gi)).collect();
    (tightened, bound.div_euclid(gi))
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

/// Convert a [`Formula`] to negation normal form over `True`, `False`, `Atom`, `And`, `Or`.
///
/// Exact over integers: `!(lhs - rhs <= c)` becomes `rhs - lhs <= -c - 1`.
pub fn to_nnf(formula: &Formula, negated: bool) -> Formula {
    match formula {
        Formula::True => {
            if negated {
                Formula::False
            } else {
                Formula::True
            }
        }
        Formula::False => {
            if negated {
                Formula::True
            } else {
                Formula::False
            }
        }
        Formula::Atom { atom } => {
            if !negated {
                Formula::Atom { atom: atom.clone() }
            } else {
                Formula::Atom {
                    atom: negate_atom(atom),
                }
            }
        }
        Formula::Not { inner } => to_nnf(inner, !negated),
        Formula::And { items } => {
            let mapped = items.iter().map(|i| to_nnf(i, negated)).collect();
            if negated {
                Formula::Or { items: mapped }
            } else {
                Formula::And { items: mapped }
            }
        }
        Formula::Or { items } => {
            let mapped = items.iter().map(|i| to_nnf(i, negated)).collect();
            if negated {
                Formula::And { items: mapped }
            } else {
                Formula::Or { items: mapped }
            }
        }
        Formula::Implies { lhs, rhs } => {
            if !negated {
                Formula::Or {
                    items: vec![to_nnf(lhs, true), to_nnf(rhs, false)],
                }
            } else {
                Formula::And {
                    items: vec![to_nnf(lhs, false), to_nnf(rhs, true)],
                }
            }
        }
    }
}

/// Exact integer negation of a `QF_UFLIA` atom.
///
/// The negated bound `-bound - 1` is `!bound`, exact for every `i64`. A
/// coefficient of `i64::MIN` has no negation; validation refuses it.
pub fn negate_atom(atom: &Atom) -> Atom {
    match atom {
        Atom::DiffLe { lhs, rhs, bound } => Atom::DiffLe {
            lhs: *rhs,
            rhs: *lhs,
            bound: !*bound,
        },
        Atom::LinearLe { terms, bound } => Atom::LinearLe {
            terms: terms.iter().map(|&(t, c)| (t, -c)).collect(),
            bound: !*bound,
        },
        Atom::Eq { lhs, rhs } => Atom::Neq {
            lhs: *lhs,
            rhs: *rhs,
        },
        Atom::Neq { lhs, rhs } => Atom::Eq {
            lhs: *lhs,
            rhs: *rhs,
        },
    }
}

#[cfg(test)]
mod tests;
