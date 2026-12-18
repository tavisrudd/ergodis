//! Clause form shared by the CDCL(T) solver and the certificate verifier:
//! Boolean literals, the canonical atom table and the Tseitin encoding.
//!
//! A `CdclTheory` certificate names literals by the variables this encoding
//! assigns, so the verifier re-encodes its input with the same code and
//! interns the atoms the certificate introduces in the same order.

use crate::contract::{gcd_tighten_linear, negate_atom, to_nnf, Atom, Formula, RefinementVc};
use std::collections::HashMap;
use std::ops::Range;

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
pub(crate) fn lit_val(assigns: &[i8], lit: Lit) -> i8 {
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
    /// The atom of each variable; `None` for a Tseitin auxiliary.
    pub(crate) atoms: Vec<Option<Atom>>,
    index: HashMap<Atom, Lit>,
    /// Variables whose atom is an equality or a disequality.
    pub(crate) equalities: Vec<u32>,
    /// The literal `lhs - rhs <= 0` of each directed pair that has one.
    zero_diffs: HashMap<(u32, u32), Lit>,
    /// `(a - b <= 0, b - a <= 0, a, b)` for every pair with both literals.
    pub(crate) zero_pairs: Vec<(Lit, Lit, u32, u32)>,
}

impl AtomTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn alloc_aux(&mut self) -> u32 {
        self.atoms.push(None);
        self.atoms.len() as u32 - 1
    }

    pub fn intern(&mut self, atom: Atom) -> Lit {
        let canon = canonicalize_atom(atom);
        if let Some(&lit) = self.index.get(&canon) {
            return lit;
        }
        let neg = canonicalize_atom(negate_atom(&canon));
        if let Some(&neg_lit) = self.index.get(&neg) {
            return lit_not(neg_lit);
        }
        let var = self.atoms.len() as u32;
        let lit = lit_pos(var);
        match canon {
            Atom::Eq { .. } | Atom::Neq { .. } => self.equalities.push(var),
            Atom::DiffLe { lhs, rhs, bound } if lhs != rhs => {
                if bound == 0 {
                    self.add_zero_diff(lhs, rhs, lit);
                } else if bound == -1 {
                    self.add_zero_diff(rhs, lhs, lit_not(lit));
                }
            }
            _ => {}
        }
        self.atoms.push(Some(canon.clone()));
        self.index.insert(canon, lit);
        lit
    }

    fn add_zero_diff(&mut self, a: u32, b: u32, lit: Lit) {
        self.zero_diffs.insert((a, b), lit);
        if let Some(&rev) = self.zero_diffs.get(&(b, a)) {
            self.zero_pairs.push((lit, rev, a, b));
        }
    }

    /// The atom of variable `var`, if it has one.
    pub(crate) fn atom(&self, var: u32) -> Option<&Atom> {
        self.atoms.get(var as usize)?.as_ref()
    }

    pub fn atom_of(&self, lit: Lit) -> Option<Atom> {
        let base = self.atom(lit_var(lit))?;
        if lit_is_neg(lit) {
            Some(negate_atom(base))
        } else {
            Some(base.clone())
        }
    }

    pub fn num_vars(&self) -> usize {
        self.atoms.len()
    }
}

fn canonicalize_atom(atom: Atom) -> Atom {
    match atom {
        Atom::DiffLe { lhs, rhs, bound } => Atom::DiffLe { lhs, rhs, bound },
        // A form whose merged coefficients overflow keeps its input terms,
        // which mean the same; the theory then refuses it as out of budget.
        Atom::LinearLe { terms, bound } => match gcd_tighten_linear(&terms, bound) {
            Some((t, b)) => Atom::LinearLe { terms: t, bound: b },
            None => Atom::LinearLe { terms, bound },
        },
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

/// The top-level conjuncts of `vc`'s input, `assumptions /\ !goal`, in
/// order: each formula with whether it is taken negated, below every `And`
/// of the input's negation normal form. No conjunct's normal form is an
/// `And`.
pub fn conjuncts(vc: &RefinementVc) -> Conjuncts<'_> {
    let mut stack = vec![(&vc.goal, true)];
    stack.extend(vc.assumptions.iter().rev().map(|a| (a, false)));
    Conjuncts { stack }
}

/// The iterator [`conjuncts`] returns.
pub struct Conjuncts<'a> {
    stack: Vec<(&'a Formula, bool)>,
}

impl<'a> Iterator for Conjuncts<'a> {
    type Item = (&'a Formula, bool);

    fn next(&mut self) -> Option<Self::Item> {
        while let Some((f, negated)) = self.stack.pop() {
            match (f, negated) {
                (Formula::And { items }, false) | (Formula::Or { items }, true) => {
                    self.stack.extend(items.iter().rev().map(|i| (i, negated)));
                }
                (Formula::Not { inner }, _) => self.stack.push((inner, !negated)),
                (Formula::Implies { lhs, rhs }, true) => {
                    self.stack.push((rhs, true));
                    self.stack.push((lhs, false));
                }
                _ => return Some((f, negated)),
            }
        }
        None
    }
}

/// The clause form of `vc`'s input over `table`: the encoding a
/// `CdclTheory` certificate numbers its literals by. Each of the
/// [`conjuncts`], in normal form, is passed to `at` in order with the range
/// of the clauses it produced; each normal form is built and dropped in
/// turn.
pub fn encode_vc(
    vc: &RefinementVc,
    table: &mut AtomTable,
    at: impl FnMut(&Formula, Range<usize>),
) -> Vec<Vec<Lit>> {
    encode_vc_until(vc, table, at, None).unwrap_or_default()
}

/// [`encode_vc`], reading the clock before each conjunct when there is a
/// `deadline`; `None` once it has passed.
pub(crate) fn encode_vc_until(
    vc: &RefinementVc,
    table: &mut AtomTable,
    mut at: impl FnMut(&Formula, Range<usize>),
    deadline: Option<std::time::Instant>,
) -> Option<Vec<Vec<Lit>>> {
    let mut enc = TseitinEncoder::new(table);
    for (f, negated) in conjuncts(vc) {
        if deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline) {
            // The clauses built so far are freed on a background thread.
            drop(crate::late_free::LateFree::new(enc.clauses, deadline));
            return None;
        }
        let nnf = to_nnf(f, negated);
        let start = enc.clauses.len();
        enc.assert_nnf(&nnf);
        at(&nnf, start..enc.clauses.len());
    }
    Some(enc.clauses)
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

#[cfg(test)]
mod tests;
