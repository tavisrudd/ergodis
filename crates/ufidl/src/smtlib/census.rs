//! A structural census of a session's assertions, filled while lowering
//! builds them.
//!
//! Lowering calls the census at points it already reaches: declarations,
//! function applications, integer equalities, `ite` terms and each asserted
//! formula's top-level conjuncts. No formula is visited twice and no update
//! made while lowering allocates: the per-term and per-function arrays grow
//! only when a declaration is read, and the undo trail is reserved when a
//! command starts. At `check-sat` the record reduces to a [`Signature`] of
//! thirteen bits, from which the plan table chooses the search settings.
//!
//! The first seven bits are settled when they first become true. The rest are
//! universal properties of the whole assertion set, settled only at the end.
//! Once the settled bits rule out every class whose choice depends on those
//! properties, the census stops gathering them: [`super::plan`] proves at
//! compile time that this never changes the plan.
//!
//! The record has two parts. The declaration part is scoped as the symbol
//! table is: `pop` restores it unless declarations are global. The assertion
//! part is restored by `pop` and by a failed command, so a command that fails
//! leaves no trace. Changes to the per-term flags and per-function tables are
//! recorded on an undo trail, and each scope or command saves only the two
//! parts' counts and the trail's length.

use super::lower::{LinearExpr, Sort, Value};
use crate::contract::{Atom, Formula};

/// Bits of a [`Signature`].
pub(super) mod bit {
    /// The check needs wide terms. Check setup adds this bit from the
    /// definitions the assertions in scope reach.
    pub(in super::super) const WIDE: u16 = 1 << 0;
    /// Some uninterpreted sort is declared.
    pub(in super::super) const SORT: u16 = 1 << 1;
    /// Some `define-fun` is declared.
    pub(in super::super) const MACRO: u16 = 1 << 2;
    /// Some Boolean constant or Boolean-valued function is declared.
    pub(in super::super) const BOOLSYM: u16 = 1 << 3;
    /// Some function has two or more arguments.
    pub(in super::super) const NONUNARY: u16 = 1 << 4;
    /// Some application has only constant arguments.
    pub(in super::super) const CONSTAPP: u16 = 1 << 5;
    /// Some `ite` has Boolean branches.
    pub(in super::super) const ITEBOOL: u16 = 1 << 6;
    /// Some top-level conjunct is the constant false.
    pub(in super::super) const TOPFALSE: u16 = 1 << 7;
    /// Every function has a complete table `f(c1, ..., ck) = c` over `[0, n)`.
    pub(in super::super) const ALLTABLED: u16 = 1 << 8;
    /// Some variable has a top-level one-of-constants domain, and the product
    /// of those domains' sizes is at most [`super::SMALL_DOMAIN`].
    pub(in super::super) const SMALLDOM: u16 = 1 << 9;
    /// As many top-level one-of-terms domains as applications whose
    /// arguments are all variables.
    pub(in super::super) const TERMDOM: u16 = 1 << 10;
    /// Every integer variable is in some top-level disequality of two
    /// variables.
    pub(in super::super) const VARCLIQUE: u16 = 1 << 11;
    /// Every integer variable has a top-level constant bound.
    pub(in super::super) const ALLBOUNDED: u16 = 1 << 12;

    /// Bits settled when they first become true.
    pub(in super::super) const SETTLED: u16 = (1 << 7) - 1;
    /// Bits the census gathers only while they can change the plan.
    pub(in super::super) const END: u16 = ALLTABLED | SMALLDOM | TERMDOM | VARCLIQUE | ALLBOUNDED;
    /// Number of signature bits.
    pub(in super::super) const COUNT: u32 = 13;
    /// Settled bits that declarations set.
    pub(in super::super) const DECLARED: u16 = SORT | MACRO | BOOLSYM | NONUNARY;
}

/// Largest product of one-of-constants domain sizes [`bit::SMALLDOM`] admits.
pub(super) const SMALL_DOMAIN: u32 = 4096;

/// The census reduced to thirteen bits; see [`bit`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Signature(pub(super) u16);

/// Flags of a term, indexed by term id: a declared integer variable, in a
/// top-level disequality of variables, bounded at top level, or an
/// application of variables counted in [`Asserted::var_apps`].
const VAR: u8 = 1;
const IN_CLIQUE: u8 = 2;
const BOUNDED: u8 = 4;
const COUNTED_APP: u8 = 8;

/// What the census knows of one declared function.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Table {
    /// The epoch in which the trail last saved this table.
    saved: u64,
    /// Table entries `f(c1, ..., ck) = c` seen.
    entries: u32,
    /// Largest constant argument of an entry, saturated.
    largest: u32,
    arity: u32,
    /// Some entry has a negative argument.
    negative: bool,
}

impl Table {
    /// Whether the entries cover `[0, largest]` to the power `arity`.
    fn complete(&self) -> bool {
        !self.negative
            && u32::try_from(u64::from(self.largest) + 1)
                .ok()
                .and_then(|n| n.checked_pow(self.arity))
                == Some(self.entries)
    }
}

/// The latest application whose arguments are all constants.
#[derive(Clone, Copy, Debug)]
struct ConstApp {
    term: u32,
    func: u32,
    largest: u32,
    negative: bool,
}

const NO_APP: ConstApp = ConstApp {
    term: 0,
    func: 0,
    largest: 0,
    negative: false,
};

/// What an application's arguments are, for the census.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Arguments {
    /// All constants: the largest (saturated), and whether one is negative.
    Constants {
        largest: u32,
        negative: bool,
    },
    /// All declared integer variables.
    Variables,
    Other,
}

/// The declaration part.
#[derive(Clone, Copy, Debug, Default)]
struct Declared {
    bits: u16,
    int_vars: u32,
    funcs: u32,
}

/// The assertion part.
#[derive(Clone, Copy, Debug)]
struct Asserted {
    bits: u16,
    clique_vars: u32,
    bounded_vars: u32,
    /// Top-level disjunctions equating one term to each of several others.
    term_domains: u32,
    /// Top-level disjunctions equating one variable to each of several
    /// constants, and the saturated product of their sizes.
    const_domains: u32,
    domain_product: u32,
    /// Functions whose table is complete.
    complete_tables: u32,
    /// Applications whose arguments are all declared variables, each
    /// counted once while its count is in scope.
    var_apps: u32,
    latest: ConstApp,
}

const NOTHING_ASSERTED: Asserted = Asserted {
    bits: 0,
    clique_vars: 0,
    bounded_vars: 0,
    term_domains: 0,
    const_domains: 0,
    domain_product: 1,
    complete_tables: 0,
    var_apps: 0,
    latest: NO_APP,
};

/// One change to the per-term flags or the per-function tables.
#[derive(Clone, Copy, Debug)]
enum Undo {
    Flags { term: u32, old: u8 },
    Table { slot: u32, old: Table },
}

/// The census when a scope or command began.
#[derive(Clone, Copy, Debug)]
pub(super) struct Mark {
    declared: Declared,
    asserted: Asserted,
    trail: usize,
    tables: usize,
}

/// A session's census.
#[derive(Debug)]
pub(super) struct Census {
    declared: Declared,
    asserted: Asserted,
    /// Whether the end facts can still change the plan.
    gather: bool,
    /// [`VAR`], [`IN_CLIQUE`], [`BOUNDED`] and [`COUNTED_APP`] per term
    /// id. Sized at the declarations, and grown when an application of
    /// variables has a term id past the end, as the session's own terms
    /// grow.
    vars: Vec<u8>,
    /// Per declared function, by the slot [`Census::next_slot`] gave it.
    tables: Vec<Table>,
    trail: Vec<Undo>,
    /// Counts each command and scope, so a table is saved on the trail at
    /// most once in each.
    epoch: u64,
    /// The mark of each open `push`, with the number of scopes it opened.
    scopes: Vec<(u64, Mark)>,
    global: bool,
}

impl Default for Census {
    fn default() -> Self {
        Self {
            declared: Declared::default(),
            asserted: NOTHING_ASSERTED,
            gather: true,
            vars: Vec::new(),
            tables: Vec::new(),
            trail: Vec::new(),
            epoch: 0,
            scopes: Vec::new(),
            global: false,
        }
    }
}

impl Census {
    fn seen(&self) -> u16 {
        self.declared.bits | self.asserted.bits
    }

    /// Record settled signature bits, or [`bit::TOPFALSE`].
    pub(super) fn note(&mut self, bits: u16) {
        if self.seen() & bits == bits {
            return;
        }
        let declared = bits & bit::DECLARED;
        self.declared.bits |= declared;
        self.asserted.bits |= bits & !declared;
        self.gather = super::plan::gathers(self.seen());
    }

    /// Whether declarations outlive `pop`.
    pub(super) fn set_global(&mut self, global: bool) {
        self.global = global;
    }

    /// The census before a command; reserves the trail for the most changes
    /// one command can make, so lowering never grows it.
    pub(super) fn mark(&mut self) -> Mark {
        self.epoch = self.epoch.wrapping_add(1);
        // A command sets at most two flags per variable and saves each
        // table at most once. Counting an application of variables records
        // one more change; those are not bounded ahead and may grow the
        // trail, as their term ids grow `vars`.
        let most = 2 * self.declared.int_vars as usize + self.tables.len() + 1;
        self.trail.reserve(most);
        Mark {
            declared: self.declared,
            asserted: self.asserted,
            trail: self.trail.len(),
            tables: self.tables.len(),
        }
    }

    /// A command finished: with no scope open, nothing can undo it.
    pub(super) fn commit(&mut self) {
        if self.scopes.is_empty() {
            self.trail.clear();
        }
    }

    /// A command failed: undo what it recorded.
    pub(super) fn fail(&mut self, mark: Mark) {
        self.undo_to(mark.trail);
        self.asserted = mark.asserted;
        self.gather = super::plan::gathers(self.seen());
    }

    fn undo_to(&mut self, len: usize) {
        while self.trail.len() > len {
            match self.trail.pop() {
                Some(Undo::Flags { term, old }) => self.vars[term as usize] = old,
                Some(Undo::Table { slot, old }) => {
                    if let Some(t) = self.tables.get_mut(slot as usize) {
                        *t = old;
                    }
                }
                None => {}
            }
        }
    }

    /// Open `count` scopes.
    pub(super) fn push(&mut self, count: u64) {
        if count > 0 {
            let mark = self.mark();
            self.scopes.push((count, mark));
        }
    }

    /// Close the `count` innermost scopes; the caller has checked that they
    /// are open.
    pub(super) fn pop(&mut self, mut count: u64) {
        while count > 0 {
            let Some(&mut (ref mut opened, mark)) = self.scopes.last_mut() else {
                return;
            };
            if count < *opened {
                *opened -= count;
                count = 0;
            } else {
                count -= *opened;
                self.scopes.pop();
            }
            self.undo_to(mark.trail);
            self.asserted = mark.asserted;
            if !self.global {
                self.declared = mark.declared;
                self.tables.truncate(mark.tables);
            }
        }
        self.gather = super::plan::gathers(self.seen());
    }

    /// Change the flags of term `t`, recording the old ones.
    fn set_flags(&mut self, t: u32, flags: u8, record: bool) {
        let f = &mut self.vars[t as usize];
        if record {
            self.trail.push(Undo::Flags { term: t, old: *f });
        }
        *f |= flags;
    }

    pub(super) fn declare_sort(&mut self) {
        self.note(bit::SORT);
    }

    pub(super) fn declare_macro(&mut self) {
        self.note(bit::MACRO);
    }

    /// A declared constant whose value is term `term`.
    pub(super) fn declare_const(&mut self, term: u32, sort: Sort) {
        if sort == Sort::Bool {
            self.note(bit::BOOLSYM);
            return;
        }
        if !self.gather {
            return;
        }
        self.declared.int_vars = self.declared.int_vars.saturating_add(1);
        let t = term as usize;
        if self.vars.len() <= t {
            self.vars.resize(t + 1, 0);
        }
        let record = !self.global;
        self.set_flags(term, VAR, record);
    }

    /// The slot the next declared function takes; [`Census::declare_func`]
    /// gives it once the declaration has succeeded.
    pub(super) fn next_slot(&self) -> u32 {
        self.tables.len() as u32
    }

    /// The function in slot [`Census::next_slot`] is declared.
    pub(super) fn declare_func(&mut self, arity: u32, sort: Sort) {
        if sort == Sort::Bool {
            self.note(bit::BOOLSYM);
        }
        if arity >= 2 {
            self.note(bit::NONUNARY);
        }
        self.declared.funcs = self.declared.funcs.saturating_add(1);
        self.tables.push(Table {
            entries: 0,
            largest: 0,
            arity,
            saved: self.epoch,
            negative: false,
        });
    }

    pub(super) fn bool_ite(&mut self) {
        self.note(bit::ITEBOOL);
    }

    /// Whether term `term` is a declared integer variable in scope.
    pub(super) fn is_var(&self, term: u32) -> bool {
        self.vars.get(term as usize).copied().unwrap_or(0) & VAR != 0
    }

    /// What the arguments `args` of an application are.
    pub(super) fn arguments(&self, args: &[Value]) -> Arguments {
        let (mut consts, mut vars) = (true, true);
        let (mut largest, mut negative) = (0u32, false);
        for v in args {
            match v {
                Value::I(l) if l.is_constant() => {
                    vars = false;
                    let c = l.constant_part();
                    negative |= c < 0;
                    largest = largest.max(u32::try_from(c).unwrap_or(u32::MAX));
                }
                Value::I(l) => {
                    consts = false;
                    vars &= l.single_term().is_some_and(|t| self.is_var(t));
                }
                Value::U(_, t) => {
                    consts = false;
                    vars &= self.is_var(*t);
                }
                Value::B(_) => (consts, vars) = (false, false),
            }
        }
        if consts {
            Arguments::Constants { largest, negative }
        } else if vars {
            Arguments::Variables
        } else {
            Arguments::Other
        }
    }

    /// Application `app` of the function in slot `slot`, with arguments
    /// `args`.
    pub(super) fn application(&mut self, app: u32, slot: u32, args: Arguments) {
        match args {
            Arguments::Constants { largest, negative } => {
                self.note(bit::CONSTAPP);
                self.asserted.latest = ConstApp {
                    term: app,
                    func: slot,
                    largest,
                    negative,
                };
            }
            Arguments::Variables if self.gather => {
                let t = app as usize;
                if self.vars.len() <= t {
                    self.vars.resize(t + 1, 0);
                }
                if self.vars[t] & COUNTED_APP == 0 {
                    self.set_flags(app, COUNTED_APP, true);
                    let n = &mut self.asserted.var_apps;
                    *n = n.saturating_add(1);
                }
            }
            _ => {}
        }
    }

    /// An integer equality of `items`: when it equates the latest
    /// application of constants with a constant, an entry of that
    /// function's table.
    pub(super) fn int_equality(&mut self, items: &[LinearExpr]) {
        let t = self.asserted.latest.term;
        if !self.gather || t == 0 {
            return;
        }
        let [a, b] = items else {
            return;
        };
        if !((a.is_term(t) && b.is_constant()) || (b.is_term(t) && a.is_constant())) {
            return;
        }
        let app = std::mem::replace(&mut self.asserted.latest, NO_APP);
        let epoch = self.epoch;
        let Some(table) = self.tables.get_mut(app.func as usize) else {
            return;
        };
        let old = *table;
        if old.saved != epoch {
            self.trail.push(Undo::Table {
                slot: app.func,
                old,
            });
            table.saved = epoch;
        }
        table.entries = table.entries.saturating_add(1);
        table.largest = table.largest.max(app.largest);
        table.negative |= app.negative;
        let (was, is) = (old.complete(), table.complete());
        let n = &mut self.asserted.complete_tables;
        if is && !was {
            *n = n.saturating_add(1);
        } else if was && !is {
            *n = n.saturating_sub(1);
        }
    }

    /// The asserted formula `f`, just lowered.
    pub(super) fn assert(&mut self, f: &Formula) {
        match f {
            Formula::And { items } => {
                for item in items {
                    self.conjunct(item);
                }
            }
            f => self.conjunct(f),
        }
    }

    /// One top-level conjunct. Only it and its immediate items are read.
    fn conjunct(&mut self, f: &Formula) {
        if matches!(f, Formula::False) {
            self.note(bit::TOPFALSE);
            return;
        }
        if !self.gather {
            return;
        }
        match f {
            Formula::Atom { atom } => match *atom {
                Atom::Neq { lhs, rhs } => self.disequal(lhs, rhs),
                Atom::DiffLe { lhs, rhs: 0, .. }
                | Atom::DiffLe {
                    lhs: 0, rhs: lhs, ..
                } => self.bound(lhs),
                Atom::LinearLe { ref terms, .. } if terms.len() == 1 => self.bound(terms[0].0),
                _ => {}
            },
            Formula::Not { inner } => {
                if let Formula::Atom {
                    atom: Atom::Eq { lhs, rhs },
                } = **inner
                {
                    self.disequal(lhs, rhs);
                }
            }
            Formula::Or { items } if items.len() >= 2 => self.disjunction(items),
            _ => {}
        }
    }

    fn disequal(&mut self, a: u32, b: u32) {
        if self.is_var(a) && self.is_var(b) {
            self.mark_var(a, IN_CLIQUE);
            self.mark_var(b, IN_CLIQUE);
        }
    }

    fn bound(&mut self, v: u32) {
        if self.is_var(v) {
            self.mark_var(v, BOUNDED);
        }
    }

    fn mark_var(&mut self, v: u32, flag: u8) {
        if self.vars[v as usize] & flag != 0 {
            return;
        }
        self.set_flags(v, flag, true);
        let a = &mut self.asserted;
        let n = if flag == IN_CLIQUE {
            &mut a.clique_vars
        } else {
            &mut a.bounded_vars
        };
        *n = n.saturating_add(1);
    }

    /// A top-level disjunction: a domain when every item equates one
    /// variable to a constant, or one term to another term.
    fn disjunction(&mut self, items: &[Formula]) {
        let n = items.len() as u32;
        let a = &mut self.asserted;
        if let Some(v) = equated_var(&items[0]) {
            if self.vars.get(v as usize).is_some_and(|f| f & VAR != 0)
                && items[1..].iter().all(|f| equated_var(f) == Some(v))
            {
                a.const_domains = a.const_domains.saturating_add(1);
                a.domain_product = a.domain_product.saturating_mul(n);
                return;
            }
        }
        let Some((x, y)) = term_eq(&items[0]) else {
            return;
        };
        let shared = |t: u32| {
            items[1..]
                .iter()
                .all(|f| term_eq(f).is_some_and(|(p, q)| p == t || q == t))
        };
        if shared(x) || shared(y) {
            a.term_domains = a.term_domains.saturating_add(1);
        }
    }

    /// The signature of the assertions in scope.
    pub(super) fn signature(&self) -> Signature {
        let (d, a) = (&self.declared, &self.asserted);
        let mut s = self.seen();
        if d.funcs > 0 && a.complete_tables == d.funcs {
            s |= bit::ALLTABLED;
        }
        if a.const_domains > 0 && a.domain_product <= SMALL_DOMAIN {
            s |= bit::SMALLDOM;
        }
        // Counts of different things: applications and domains. A domain
        // over some other term can make them agree by coincidence, which
        // can only change the plan, never an answer.
        if a.var_apps > 0 && a.term_domains == a.var_apps {
            s |= bit::TERMDOM;
        }
        if d.int_vars > 0 && a.clique_vars == d.int_vars {
            s |= bit::VARCLIQUE;
        }
        if d.int_vars > 0 && a.bounded_vars == d.int_vars {
            s |= bit::ALLBOUNDED;
        }
        Signature(s)
    }
}

/// The variable `v` of an item `v = c` with constant `c`.
fn equated_var(f: &Formula) -> Option<u32> {
    equated(f).map(|(v, ..)| v)
}

/// The variable `v` and constant `c` of an item `v = c`, and whether it is
/// written `v = 0`: lowering writes `v = 0` as an equality with term 0, and
/// any other `v = c` as the pair of bounds `v - 0 <= c` and `0 - v <= -c`.
pub(super) fn equated(f: &Formula) -> Option<(u32, i64, bool)> {
    match f {
        Formula::Atom {
            atom: Atom::Eq { lhs, rhs: 0 },
        } if *lhs != 0 => Some((*lhs, 0, true)),
        Formula::And { items } => match items.as_slice() {
            [Formula::Atom {
                atom:
                    Atom::DiffLe {
                        lhs: v,
                        rhs: 0,
                        bound: hi,
                    },
            }, Formula::Atom {
                atom:
                    Atom::DiffLe {
                        lhs: 0,
                        rhs: w,
                        bound: lo,
                    },
            }] if v == w && *v != 0 && hi.checked_neg() == Some(*lo) => Some((*v, *hi, false)),
            _ => None,
        },
        _ => None,
    }
}

/// The two terms of an item `a = b` of two terms, neither of them zero.
pub(super) fn term_eq(f: &Formula) -> Option<(u32, u32)> {
    match f {
        Formula::Atom {
            atom: Atom::Eq { lhs, rhs },
        } if *lhs != 0 && *rhs != 0 => Some((*lhs, *rhs)),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
