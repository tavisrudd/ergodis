//! Which definitions a check needs.
//!
//! Definitions outlive `pop` and refused commands, so that a term lowering
//! made stays defined wherever a cache gives it out again. A definition says
//! nothing about the terms made before its own, so a check may leave out any
//! whose term nothing else in the check names. Only a session that holds wide
//! terms does so: a large number in a popped assertion would otherwise still
//! need a value in the model of every later check.

use super::reader::NONE;
use super::SmtSession;
#[cfg(debug_assertions)]
use crate::cnf::{encode_vc, AtomTable};
#[cfg(debug_assertions)]
use crate::contract::RefinementVc;
use crate::contract::{Atom, Formula, TermDef};

/// A formula that helps define a fresh term from other terms. A term may
/// have several.
pub(super) struct Definition {
    /// The term it defines.
    pub(super) term: u32,
    /// Whether the term is one of a wide radix chain.
    pub(super) wide: bool,
    pub(super) formula: Formula,
}

impl Definition {
    pub(super) fn new(term: u32, formula: Formula) -> Self {
        Self {
            term,
            wide: false,
            formula,
        }
    }
}

/// The definitions one check needs.
pub(super) struct Needed {
    /// For each session definition, whether the check needs it.
    pub(super) definitions: Vec<bool>,
    /// Whether one of them defines a wide term.
    pub(super) wide: bool,
    /// The unit and its radix powers that the check defines, in order.
    pub(super) powers: Vec<u32>,
    /// The formulas read to find them.
    #[cfg(test)]
    pub(super) read: usize,
}

/// Call `visit` with each term that the atoms of `f` name. `open` is
/// workspace, empty before and after.
fn each_term<'a>(f: &'a Formula, open: &mut Vec<&'a Formula>, mut visit: impl FnMut(u32)) {
    open.push(f);
    while let Some(f) = open.pop() {
        match f {
            Formula::True | Formula::False => {}
            Formula::Atom { atom } => match atom {
                Atom::DiffLe { lhs, rhs, .. } | Atom::Eq { lhs, rhs } | Atom::Neq { lhs, rhs } => {
                    visit(*lhs);
                    visit(*rhs);
                }
                Atom::LinearLe { terms, .. } => terms.iter().for_each(|&(t, _)| visit(t)),
            },
            Formula::Not { inner } => open.push(inner),
            Formula::And { items } | Formula::Or { items } => open.extend(items),
            Formula::Implies { lhs, rhs } => open.extend([&**lhs, &**rhs]),
        }
    }
}

impl SmtSession {
    /// The definitions of every term that the assertions in scope name, or
    /// that an argument of a named application or a needed definition names.
    ///
    /// A definition can name a term whose own definition is stored after it,
    /// so no single pass over them in order finds all. Each formula is read
    /// once, and the rest of the work is one entry per term and definition.
    /// Only a session that holds wide terms needs the choice.
    pub(super) fn needed(&self) -> Needed {
        debug_assert!(self.is_wide());
        let mut latest = vec![NONE; self.terms.len()];
        // The definition of the same term stored before each definition.
        let earlier: Vec<u32> = (0u32..)
            .zip(&self.definitions)
            .map(|(i, d)| std::mem::replace(&mut latest[d.term as usize], i))
            .collect();
        let mut needed = Needed {
            definitions: vec![false; self.definitions.len()],
            wide: false,
            powers: Vec::new(),
            #[cfg(test)]
            read: 0,
        };
        let mut named = vec![false; self.terms.len()];
        let (mut terms, mut open) = (Vec::new(), Vec::new());
        let mut name = |t: u32, terms: &mut Vec<u32>| {
            if !std::mem::replace(&mut named[t as usize], true) {
                terms.push(t);
            }
        };
        for f in &self.assertions {
            each_term(f, &mut open, |t| name(t, &mut terms));
        }
        // A wide check also needs the units its splits are written with.
        let mut units = self.unit_powers();
        loop {
            if terms.is_empty() {
                match units.take() {
                    Some(u) if needed.wide => u[..2].iter().for_each(|&t| name(t, &mut terms)),
                    _ => break,
                };
            }
            let Some(t) = terms.pop() else { break };
            if let TermDef::App { args, .. } = &self.terms[t as usize] {
                args.iter().for_each(|&a| name(a, &mut terms));
            }
            let mut i = latest[t as usize];
            while i != NONE {
                let d = &self.definitions[i as usize];
                needed.definitions[i as usize] = true;
                needed.wide |= d.wide;
                #[cfg(test)]
                {
                    needed.read += 1;
                }
                each_term(&d.formula, &mut open, |t| name(t, &mut terms));
                i = earlier[i as usize];
            }
        }
        // Each power's definition names the one before it, so the powers
        // defined are the first ones.
        let powers = self.unit_powers().unwrap_or_default().iter().copied();
        needed
            .powers
            .extend(powers.take_while(|&t| named[t as usize]));
        needed
    }

    /// Panic unless each term that the checker of `vc` can read is a declared
    /// constant, an application or zero, or has a definition, and every
    /// definition of such a term is sent. `needed` is `None` when all are.
    /// The terms are those of the clause form the checker builds, so a fault
    /// in the walk of [`SmtSession::needed`] is not repeated here.
    #[cfg(debug_assertions)]
    pub(super) fn assert_defined(&self, vc: &RefinementVc, needed: Option<&Needed>) {
        let mut table = AtomTable::new();
        encode_vc(vc, &mut table, |_, _| {});
        let mut named = vec![false; vc.terms.len()];
        for atom in table.atoms.iter().flatten() {
            match atom {
                Atom::LinearLe { terms, .. } => {
                    terms.iter().for_each(|&(t, _)| named[t as usize] = true);
                }
                Atom::DiffLe { lhs, rhs, .. } | Atom::Eq { lhs, rhs } | Atom::Neq { lhs, rhs } => {
                    named[*lhs as usize] = true;
                    named[*rhs as usize] = true;
                }
            }
        }
        // The arguments of an application are earlier terms.
        for t in (0..vc.terms.len()).rev() {
            if let (true, TermDef::App { args, .. }) = (named[t], &vc.terms[t]) {
                args.iter().for_each(|&a| named[a as usize] = true);
            }
        }
        let mut defined = vec![false; vc.terms.len()];
        for (i, d) in self.definitions.iter().enumerate() {
            defined[d.term as usize] = true;
            let sent = needed.is_none_or(|n| n.definitions[i]);
            assert!(
                sent || !named[d.term as usize],
                "a check names term {} without its definition {i}",
                d.term
            );
        }
        for (t, def) in (0u32..).zip(&vc.terms) {
            assert!(
                !named[t as usize]
                    || !matches!(def, TermDef::Var { .. })
                    || defined[t as usize]
                    || self.declared.binary_search(&t).is_ok(),
                "a check names term {t}, which nothing defines"
            );
        }
    }
}

#[cfg(test)]
mod tests;
