//! Wire contract and proof certificate types for `QF_UFIDL` refinement checks.

use crate::rat::ExactRat;
use num_bigint::BigInt;
use num_integer::Integer;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Maximum number of terms admitted in a single verification condition.
/// Term ids and the tableau's column ids derived from them (about ten per
/// term) stay below the 2^31 tag the tableau reserves. Memory is governed
/// separately, from the solve limits.
pub const MAX_TERMS: usize = 1 << 24;
/// Maximum AST nodes admitted in a formula, keeping variable and literal ids
/// well inside 32 bits.
pub const MAX_FORMULA_NODES: usize = 1 << 24;
/// Maximum nesting depth of a formula, which bounds the recursion of
/// validation, negation normal form and clause conversion on a 2 MiB thread
/// stack. The SMT-LIB lowering keeps formulas within half of it.
pub const MAX_FORMULA_DEPTH: usize = 2048;
/// Maximum argument arity of an uninterpreted function application.
pub const MAX_APP_ARITY: usize = 16;
/// Maximum magnitude allowed on a difference bound `|c|` to prevent `i64` overflow.
pub const MAX_BOUND_ABS: i64 = 1_000_000_000_000;
/// Maximum sum of coefficient magnitudes in a `LinearLe` constraint. Any
/// merge of its duplicate terms then fits in `i64`, and its value at a model
/// of `i64` values, at most `2^62 * 2^63`, fits in `i128`.
pub const MAX_COEFF_SUM: u64 = 1 << 62;

/// Size of a validated verification condition's formulas, which callers use
/// to estimate the memory a solve needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FormulaSize {
    /// Formula nodes over the assumptions and the goal.
    pub nodes: usize,
    /// Term entries over all `LinearLe` atoms.
    pub linear_entries: usize,
}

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
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelCertificate {
    /// Concrete integer assignment for every term `0..terms.len()`, with `values[0] == 0`.
    /// A term listed in [`ModelCertificate::wide`] has `0` here.
    pub values: Vec<i64>,
    /// The terms whose values do not fit `i64`, in ascending term order,
    /// each with its exact value; written as decimal text.
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "decimal")]
    pub wide: Vec<(u32, BigInt)>,
}

impl ModelCertificate {
    /// A model whose values all fit `i64`.
    pub fn narrow(values: Vec<i64>) -> Self {
        Self {
            values,
            wide: Vec::new(),
        }
    }
}

/// Wide model values as `[term, "digits"]` pairs.
mod decimal {
    use num_bigint::BigInt;
    use serde::de::Error;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(super) fn serialize<S: Serializer>(
        wide: &[(u32, BigInt)],
        s: S,
    ) -> Result<S::Ok, S::Error> {
        let text: Vec<(u32, String)> = wide.iter().map(|(t, v)| (*t, v.to_string())).collect();
        text.serialize(s)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Vec<(u32, BigInt)>, D::Error> {
        let text = Vec::<(u32, String)>::deserialize(d)?;
        text.into_iter()
            .map(|(t, v)| match v.parse() {
                Ok(v) => Ok((t, v)),
                Err(_) => Err(D::Error::custom(format!("{v:?} is not a decimal integer"))),
            })
            .collect()
    }
}

/// One congruence deduction: `t1 == t2` because both apply the same function
/// symbol and every argument pair is already equal.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CongruenceStep {
    pub lhs: u32,
    pub rhs: u32,
}

/// One directed edge `lhs - rhs <= bound` participating in a negative cycle.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CycleEdge {
    pub lhs: u32,
    pub rhs: u32,
    pub bound: i64,
}

/// One linear inequality weighted by a positive exact rational multiplier
/// in a Farkas-lemma UNSAT proof. Serialized with the multiplier as decimal
/// strings `num` and `den` in lowest terms. Reading accepts any decimal pair
/// with a positive denominator and reduces it, so a certificate read with
/// `"6"` and `"4"` is written back as `"3"` and `"2"`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FarkasTerm {
    pub terms: Vec<(u32, i64)>,
    pub bound: i64,
    pub multiplier: ExactRat,
}

/// Serialized form of a [`FarkasTerm`].
#[derive(Serialize, Deserialize)]
#[serde(rename = "FarkasTerm")]
struct FarkasTermWire<T> {
    terms: T,
    bound: i64,
    num: String,
    den: String,
}

impl Serialize for FarkasTerm {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let (num, den) = self.multiplier.to_string_pair();
        let (terms, bound) = (&self.terms, self.bound);
        FarkasTermWire {
            terms,
            bound,
            num,
            den,
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for FarkasTerm {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let w = FarkasTermWire::<Vec<(u32, i64)>>::deserialize(d)?;
        let multiplier = ExactRat::parse_pair(&w.num, &w.den)
            .map_err(|e| serde::de::Error::custom(format!("invalid Farkas multiplier: {e}")))?;
        Ok(Self {
            terms: w.terms,
            bound: w.bound,
            multiplier,
        })
    }
}

/// Justifies a case split in an [`UnsatProof`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TheoryLemma {
    pub premises: Vec<Atom>,
    pub proof: UnsatProof,
}

/// Independently checkable proof that `assumptions /\ !goal` is unsatisfiable.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

impl CheckResult {
    /// The statistics of the check, whatever its outcome.
    pub fn stats(&self) -> CheckStats {
        let (Self::Valid { stats, .. }
        | Self::Invalid { stats, .. }
        | Self::BudgetExceeded { stats }) = self;
        *stats
    }
}

/// Why a check stopped undecided.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum UnknownReason {
    /// The deadline passed.
    Timeout,
    /// The clauses and proofs the search learned passed its memory limit.
    Memory,
    /// The search needed splits beyond 64 bits more often, or further out,
    /// than it makes them.
    IntegerRange,
    /// A fixed capacity of the search ran out: the room in the simplex
    /// tableau or the clause arena, a branch or pivot limit, the size of an
    /// exact fraction, or the number of splits of a value whose parts go
    /// beyond 64 bits.
    Capacity,
    /// The two searches of a check stopped for different reasons. A search
    /// that the other cancelled, whose result is not used, also stops with
    /// this.
    NotRecorded,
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

fn ill_formed(why: &str) -> UfidlError {
    UfidlError(format!("ill-formed input: {why}"))
}

/// Why validation refuses a [`RefinementVc`]. The limits that only the size of
/// an input can exceed are apart from what its builder must keep to.
#[derive(Debug)]
pub(crate) enum Invalid {
    /// This many terms, more than [`MAX_TERMS`].
    Terms(usize),
    /// More formula nodes than [`MAX_FORMULA_NODES`].
    Nodes,
    /// A wrong form, an application with too many arguments, a formula too
    /// deep, or a number too large.
    Form(UfidlError),
}

impl From<Invalid> for UfidlError {
    fn from(invalid: Invalid) -> Self {
        match invalid {
            Invalid::Terms(count) => Self(format!(
                "Term count {count} out of bounds (1..={MAX_TERMS})"
            )),
            Invalid::Nodes => Self(format!(
                "Formula exceeds maximum node bound ({MAX_FORMULA_NODES})"
            )),
            Invalid::Form(error) => error,
        }
    }
}

impl From<UfidlError> for Invalid {
    fn from(error: UfidlError) -> Self {
        Self::Form(error)
    }
}

impl RefinementVc {
    /// Validate structural invariants and bounds before solving or verifying.
    pub fn validate(&self) -> Result<(), UfidlError> {
        self.validated_size().map(|_| ())
    }

    /// [`RefinementVc::validate`], returning the size of the formulas.
    pub fn validated_size(&self) -> Result<FormulaSize, UfidlError> {
        Ok(self.validated_within(MAX_TERMS, MAX_FORMULA_NODES)?)
    }

    /// [`RefinementVc::validated_size`] under the given term and node limits.
    pub(crate) fn validated_within(
        &self,
        max_terms: usize,
        max_nodes: usize,
    ) -> Result<FormulaSize, Invalid> {
        let formulas = self.assumptions.iter().chain([&self.goal]);
        validated_parts(&self.terms, formulas, max_terms, max_nodes)
    }
}

/// [`RefinementVc::validated_within`] for an input of `terms` and `formulas`
/// that is not built yet.
pub(crate) fn validated_parts<'a>(
    terms: &[TermDef],
    formulas: impl Iterator<Item = &'a Formula>,
    max_terms: usize,
    max_nodes: usize,
) -> Result<FormulaSize, Invalid> {
    if terms.len() > max_terms {
        return Err(Invalid::Terms(terms.len()));
    }
    if !matches!(terms.first(), Some(TermDef::Zero)) {
        return Err(ill_formed("Term 0 must be TermDef::Zero").into());
    }
    let n = terms.len() as u32;
    for (idx, term) in terms.iter().enumerate() {
        match term {
            TermDef::Zero if idx != 0 => {
                return Err(ill_formed("TermDef::Zero is allowed only at index 0").into());
            }
            TermDef::App { func, args, .. } => {
                if func.is_empty() {
                    return Err(
                        ill_formed(&format!("App term {idx} has empty function name")).into(),
                    );
                }
                if args.is_empty() || args.len() > MAX_APP_ARITY {
                    return Err(UfidlError(format!(
                        "App term {idx} arity {} out of bounds (1..={MAX_APP_ARITY})",
                        args.len()
                    ))
                    .into());
                }
                for &arg in args {
                    if arg >= idx as u32 {
                        return Err(ill_formed(&format!(
                            "App term {idx} argument {arg} must refer to an earlier term"
                        ))
                        .into());
                    }
                }
            }
            _ => {}
        }
    }
    let mut size = FormulaSize::default();
    for f in formulas {
        validate_formula(f, n, max_nodes, 1, &mut size)?;
    }
    Ok(size)
}

/// Validate `f` at nesting `depth`, counting it into `size`.
fn validate_formula(
    f: &Formula,
    n_terms: u32,
    max_nodes: usize,
    depth: usize,
    size: &mut FormulaSize,
) -> Result<(), Invalid> {
    size.nodes += 1;
    if size.nodes > max_nodes {
        return Err(Invalid::Nodes);
    }
    if depth > MAX_FORMULA_DEPTH {
        return Err(UfidlError(format!(
            "Formula exceeds maximum depth ({MAX_FORMULA_DEPTH})"
        ))
        .into());
    }
    let depth = depth + 1;
    match f {
        Formula::True | Formula::False => Ok(()),
        Formula::Atom { atom } => {
            if let Atom::LinearLe { terms, .. } = atom {
                size.linear_entries += terms.len();
            }
            Ok(validate_atom(atom, n_terms)?)
        }
        Formula::Not { inner } => validate_formula(inner, n_terms, max_nodes, depth, size),
        Formula::And { items } | Formula::Or { items } => {
            for item in items {
                validate_formula(item, n_terms, max_nodes, depth, size)?;
            }
            Ok(())
        }
        Formula::Implies { lhs, rhs } => {
            validate_formula(lhs, n_terms, max_nodes, depth, size)?;
            validate_formula(rhs, n_terms, max_nodes, depth, size)
        }
    }
}

/// Validate an input atom: term indices in range, coefficient magnitudes
/// summing to at most `MAX_COEFF_SUM` and the bound within `MAX_BOUND_ABS`,
/// so negation, merging, GCD tightening and model evaluation are exact.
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
                return Err(ill_formed(&format!(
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
            if bound.unsigned_abs() > max_bound {
                return Err(UfidlError(format!(
                    "LinearLe bound {bound} exceeds maximum magnitude {max_bound}"
                )));
            }
            let mut magnitude = 0u64;
            for &(term, coeff) in terms {
                if term >= n_terms {
                    return Err(ill_formed(&format!(
                        "LinearLe term index {term} out of range (>= {n_terms})"
                    )));
                }
                magnitude = magnitude
                    .checked_add(coeff.unsigned_abs())
                    .filter(|&m| m <= MAX_COEFF_SUM)
                    .ok_or_else(|| {
                        UfidlError(format!(
                            "LinearLe coefficient magnitudes sum past the maximum {MAX_COEFF_SUM}"
                        ))
                    })?;
            }
            Ok(())
        }
        Atom::Eq { lhs, rhs } | Atom::Neq { lhs, rhs } => {
            if *lhs >= n_terms || *rhs >= n_terms {
                return Err(ill_formed(&format!(
                    "Equality term index out of range ({lhs}, {rhs} >= {n_terms})"
                )));
            }
            Ok(())
        }
    }
}

/// Canonicalize a linear combination by dropping `term == 0`, summing duplicate
/// variable coefficients, dropping zero sums, and sorting ascending by term index.
///
/// `None` when a summed coefficient overflows `i64`; the sums are checked so
/// a wrapped coefficient never stands for the input form.
pub fn canonicalize_linear(terms: &[(u32, i64)]) -> Option<Vec<(u32, i64)>> {
    let mut map = std::collections::BTreeMap::<u32, i64>::new();
    for &(term, coeff) in terms {
        if term == 0 || coeff == 0 {
            continue;
        }
        let sum = map.entry(term).or_insert(0);
        *sum = sum.checked_add(coeff)?;
    }
    Some(map.into_iter().filter(|&(_, c)| c != 0).collect())
}

/// Exact integer GCD tightening: if all coefficients share `g >= 2`, divide
/// coefficients by `g` and tighten `bound` to `floor(bound / g)`. `None`
/// when [`canonicalize_linear`] overflows.
pub fn gcd_tighten_linear(terms: &[(u32, i64)], bound: i64) -> Option<(Vec<(u32, i64)>, i64)> {
    let canon = canonicalize_linear(terms)?;
    if canon.is_empty() {
        return Some((canon, bound));
    }
    let g = canon
        .iter()
        .fold(0u64, |g, &(_, c)| g.gcd(&c.unsigned_abs()));
    // `g` is `2^63` only when every coefficient is `i64::MIN`, which
    // validation refuses; such a form is left as it is.
    let Ok(gi) = i64::try_from(g) else {
        return Some((canon, bound));
    };
    if gi <= 1 {
        return Some((canon, bound));
    }
    let tightened: Vec<(u32, i64)> = canon.into_iter().map(|(t, c)| (t, c / gi)).collect();
    Some((tightened, bound.div_euclid(gi)))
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
