//! Setup and evaluation shared by the finite-domain kernels.
//!
//! Setup reads the lowered input once, at the depth of its top-level
//! conjuncts: terms fixed by top-level bounds, table entries
//! `f(c1, ..., ck) = c` over fixed arguments, domains `x = a1 | ... | x = an`,
//! `ite` terms defined by a guarded pair `c => k = t` and `!c => k = e`, and
//! variables defined by a top-level equation. It orders the computed terms
//! so each follows the terms it reads and compiles every other conjunct into
//! a three-valued postfix program. Evaluation computes every term's value
//! from the domain variables' values and the table cells held in [`Work`],
//! and the truth of each program, without allocating.

use super::census::{equated, term_eq};
use crate::cnf::conjuncts;
use crate::contract::{negate_atom, Atom, Formula, FormulaSize, RefinementVc, TermDef};
use crate::solver::UnionFind;
use std::collections::HashMap;

/// Most entries one function's dense table may have.
const MAX_TABLE: u64 = 1 << 16;
/// Most cases the kernel enumerates.
const MAX_CASES: u64 = 4096;
/// No term, or no table entry.
pub(super) const NONE: u32 = u32::MAX;
// The memory setup, the workspace and the certificate's bookkeeping hold,
// bounded from the input's size and charged before setup allocates (see
// `Setup::new`). Vectors whose final length setup knows are reserved at
// that length and charged once per element. Vectors that grow by pushing
// hold at most twice their length (and at least four elements, which the
// one-element-per-item bounds below already exceed once any is pushed),
// so their items are charged twice. Each bound is per term, per conjunct,
// per formula node or per linear entry, as each item has at most one
// element for each of those.

/// Per term, reserved at its length: class, fixed value, function slot,
/// the two bounds and zero flag read at setup, value and determined flag,
/// wait count, reader offset, cone stamp, the case its facts were last
/// established in, and at most one schedule step and ready entry.
const PER_TERM: usize = size_of::<Class>()
    + size_of::<i64>()
    + size_of::<u32>()
    + 2 * size_of::<i64>()
    + size_of::<bool>()
    + size_of::<i64>()
    + size_of::<bool>()
    + 4 * size_of::<u32>()
    + size_of::<Step>()
    + size_of::<u32>();
/// Per term, growing: a table entry, a table and a guard.
const PER_TERM_GROWN: usize = size_of::<(u32, u32)>() + size_of::<Table>() + size_of::<Guard>();
/// Per term, the function-name map's entry and control byte. A hash map
/// keeps at most eight buckets per seven entries, rounded up to a power of
/// two, so at most about 2.3 buckets per entry; charged as four.
const PER_TERM_MAP: usize = 4 * (size_of::<(&str, u32)>() + 1);
/// Per conjunct, reserved at its length: the conjunct, its consumed flag
/// and its ordered program range.
const PER_UNIT: usize = size_of::<Unit<'static>>() + size_of::<bool>() + size_of::<(u32, u32)>();
/// Per conjunct, growing: its program range before ordering, and a guarded
/// definition with its term.
const PER_UNIT_GROWN: usize =
    size_of::<(usize, u32, u32)>() + size_of::<(u32, GuardedDefinition)>();
/// Per formula node, reserved at its length: an evaluation stack slot.
const PER_NODE: usize = size_of::<Truth>();
/// Per formula node, growing: one operation, two probes and two atoms (an
/// unpaired guard's condition is probed in the first pass and again when
/// its conjunct is compiled), a domain item and a domain, a definition with
/// two rows of up to two entries, a compilation frame, and the terms a
/// probe of two terms adds to the cone and the dependency list.
const PER_NODE_GROWN: usize = size_of::<Op>()
    + 2 * size_of::<Probe>()
    + 2 * size_of::<Atom>()
    + size_of::<(i64, bool)>()
    + size_of::<Domain>()
    + size_of::<Definition>()
    + size_of::<(Row, Row)>()
    + 4 * size_of::<(u32, i64)>()
    + 4 * size_of::<usize>()
    + 4 * size_of::<u32>();
/// Per linear entry, growing: in a probe or a definition's right side, in a
/// definition's two rows, in a copied atom, and in the cone and the
/// dependency list.
const PER_ENTRY_GROWN: usize = 5 * size_of::<(u32, i64)>() + 2 * size_of::<u32>();
/// Per application argument: copied once, reserved at its length, and
/// growing in the cone and the dependency list.
const PER_ARG: usize = size_of::<u32>() + 2 * 2 * size_of::<u32>();

/// Why a finite-domain kernel left a check to the search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FiniteRefusal {
    /// A function's table would exceed [`MAX_TABLE`] entries, or an entry
    /// has a negative argument.
    TableSize,
    /// Two entries give one function different values at equal arguments.
    TableConflict,
    /// The domains' product exceeds [`MAX_CASES`], or a search domain
    /// holds a value outside `[0, 62]`.
    DomainSize,
    /// A definition reads, through others, the term it defines.
    Cycle,
    /// No conjunct is false in some case, and some conjunct or term there
    /// is not determined by the definitions.
    Undetermined,
    /// No conjunct is false in some case, and an application's argument
    /// there lies outside its function's table.
    OutsideTable,
    /// A value or a certificate multiplier exceeds 64 bits.
    Overflow,
    /// The kernel's workspace or certificate would not fit the memory
    /// budget.
    Memory,
    /// The search found no model within its node cap, or none at all.
    Exhausted,
    /// A function has more than one argument, or a term the conjuncts read
    /// has no finite domain.
    NotFinite,
    /// The kernel's model failed its own check.
    ModelRejected,
}

impl FiniteRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            FiniteRefusal::TableSize => "table-size",
            FiniteRefusal::TableConflict => "table-conflict",
            FiniteRefusal::DomainSize => "domain-size",
            FiniteRefusal::Cycle => "cycle",
            FiniteRefusal::Undetermined => "undetermined",
            FiniteRefusal::OutsideTable => "outside-table",
            FiniteRefusal::Overflow => "overflow",
            FiniteRefusal::Memory => "memory",
            FiniteRefusal::Exhausted => "exhausted",
            FiniteRefusal::NotFinite => "not-finite",
            FiniteRefusal::ModelRejected => "model-rejected",
        }
    }
}

/// How a term's value is found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Class {
    /// Nothing determines it.
    Unknown,
    /// Fixed by top-level bounds, or by `t = 0` when `zero` is set.
    Fixed { value: i64, zero: bool },
    /// Domain `d`'s item in the case.
    Domain(u32),
    /// An application, read from its function's table.
    App,
    /// Equal to definition `d`'s right side.
    Defined(u32),
    /// Guarded definition `g`.
    Guarded(u32),
}

/// One side of an equality `k = expr`: the atom asserting `k <= expr`
/// (`up`) or `k >= expr` (`down`), as the linear row `terms <= bound`
/// with `k`'s coefficient `1` or `-1`.
#[derive(Clone, Debug)]
pub(super) struct Row {
    pub(super) atom: Atom,
    pub(super) terms: Vec<(u32, i64)>,
    pub(super) bound: i64,
}

/// An equality defining a term `k` as `k = constant + sum coeff * term`
/// over `lin[start..start + len]`; its rows are in
/// [`Setup::definition_rows`].
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Definition {
    constant: i64,
    start: u32,
    len: u32,
}
const _: () = assert!(size_of::<Definition>() == 16 && align_of::<Definition>() == 8);

/// A term defined by `lit => k = then`, `!lit => k = other`, where `lit`
/// is probe `cond` (an atom) taken positively.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct Guard {
    pub(super) cond: u32,
    pub(super) then: u32,
    pub(super) other: u32,
}
const _: () = assert!(size_of::<Guard>() == 12 && align_of::<Guard>() == 4);

/// A domain over variable `var`: item `i` sets it to `values[start + i]`,
/// as `var = 0` when that value's `zero` flag is set and as two bounds
/// otherwise.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct Domain {
    pub(super) var: u32,
    pub(super) start: u32,
    pub(super) len: u32,
    /// The top-level conjunct it is.
    pub(super) unit: u32,
}
const _: () = assert!(size_of::<Domain>() == 16 && align_of::<Domain>() == 4);

/// One function's dense table over arguments in `[0, size)`.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct Table {
    arity: u32,
    pub(super) size: u32,
    /// First cell in [`Setup::cells`].
    pub(super) base: u32,
}
const _: () = assert!(size_of::<Table>() == 12 && align_of::<Table>() == 4);

/// A table cell's value, known when the cell has an entry.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct Cell {
    pub(super) value: i64,
    pub(super) known: bool,
}
const _: () = assert!(size_of::<Cell>() == 16 && align_of::<Cell>() == 8);

/// A cell with no entry.
pub(super) const NO_CELL: Cell = Cell {
    value: 0,
    known: false,
};

/// The cell of `table` at the arguments `args` whose values `val` holds, or
/// `None` when an argument lies outside `[0, size)`, and whether `known`
/// holds for every argument.
#[inline(always)]
pub(super) fn cell_of(
    table: Table,
    args: &[u32],
    val: &[i64],
    known: impl Fn(u32) -> bool,
) -> (Option<usize>, bool) {
    let mut cell = 0u64;
    let (mut inside, mut ok) = (true, true);
    for &a in args {
        let v = val[a as usize];
        ok &= known(a);
        inside &= (0..i64::from(table.size)).contains(&v);
        cell = cell
            .wrapping_mul(u64::from(table.size))
            .wrapping_add(v as u64);
    }
    (inside.then(|| (u64::from(table.base) + cell) as usize), ok)
}

/// What a [`Probe`] compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum ProbeKind {
    /// `a - b <= bound`.
    Diff,
    /// `lin[a..a + len] <= bound`.
    Linear,
    /// `a = b`.
    Eq,
    /// `a != b`.
    Neq,
}

/// An atom compiled for evaluation.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Probe {
    bound: i64,
    a: u32,
    b: u32,
    kind: ProbeKind,
    len: u32,
}
const _: () = assert!(size_of::<Probe>() == 24 && align_of::<Probe>() == 8);

/// Where a [`Step`] reads its term's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
enum StepKind {
    /// Application cells of function `a`, arguments `args[b..]`.
    App,
    /// Definition `a`.
    Defined,
    /// Guard `a`.
    Guarded,
}

/// One evaluation step: `term`'s value.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct Step {
    pub(super) term: u32,
    kind: StepKind,
    a: u32,
    b: u32,
}
const _: () = assert!(size_of::<Step>() == 16 && align_of::<Step>() == 4);

/// What an [`Op`] does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum OpKind {
    /// Probe `arg`.
    Atom,
    /// Conjunction of the `arg` subprograms before it.
    And,
    /// Disjunction of the `arg` subprograms before it.
    Or,
    /// True when `arg` is 1.
    Const,
}

/// One operation of a conjunct's postfix program. `start` is the first
/// operation of its subprogram.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct Op {
    pub(super) kind: OpKind,
    pub(super) arg: u32,
    pub(super) start: u32,
}
const _: () = assert!(size_of::<Op>() == 12 && align_of::<Op>() == 4);

/// A three-valued truth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Truth {
    False,
    True,
    Unknown,
}

impl Truth {
    fn of(b: bool) -> Self {
        if b {
            Truth::True
        } else {
            Truth::False
        }
    }
}

/// One guarded definition: its conjunct, its condition probe, whether the
/// condition is taken positively, and the definition's two rows.
struct GuardedDefinition {
    unit: u32,
    cond: u32,
    positive: bool,
    up: Row,
    down: Row,
}

/// Guarded definitions with the term each defines, in conjunct order.
type Guarded = Vec<(u32, GuardedDefinition)>;

/// One of the input's [`conjuncts`]: a formula taken positively or
/// negated.
type Unit<'a> = (&'a Formula, bool);

/// Add `bytes` to `charged`, refusing past `budget`.
fn charge(charged: &mut u64, budget: u64, bytes: u64) -> Result<(), FiniteRefusal> {
    *charged = charged.saturating_add(bytes);
    if *charged > budget {
        return Err(FiniteRefusal::Memory);
    }
    Ok(())
}

/// What setup reads for the search over table cells
/// ([`Setup::distinct`]): disequality cliques and one-of-terms domains, both
/// consumed as conjuncts, and the fresh value.
#[derive(Default)]
pub(super) struct Shape {
    /// Members of every group, and each group's range in them.
    pub(super) members: Vec<u32>,
    pub(super) groups: Vec<(u32, u32)>,
    /// Per term, its group, or [`NONE`].
    pub(super) group: Vec<u32>,
    /// Per term, the last checked conjunct whose program reads it, or
    /// [`NONE`].
    pub(super) cone: Vec<u32>,
    /// Per term, its one-of range in `oneof_terms`, or an empty range.
    pub(super) oneof: Vec<(u32, u32)>,
    pub(super) oneof_terms: Vec<u32>,
    /// One above the largest domain value; every table spans `[0, fresh]`.
    pub(super) fresh: i64,
}

/// What setup read from one check.
pub(super) struct Setup<'a> {
    pub(super) vc: &'a RefinementVc,
    /// The memory budget, and the bytes setup and the workspace charged.
    budget: u64,
    pub(super) charged: u64,
    pub(super) class: Vec<Class>,
    /// Values fixed at setup, in term order.
    fixed: Vec<i64>,
    pub(super) domains: Vec<Domain>,
    /// Domain item values and whether each is written `var = 0`.
    pub(super) values: Vec<(i64, bool)>,
    pub(super) tables: Vec<Table>,
    /// Function slot of each application term.
    pub(super) func: Vec<u32>,
    /// Table entry term of each cell, or [`NONE`].
    pub(super) cells: Vec<u32>,
    definitions: Vec<Definition>,
    /// The `up` and `down` rows of each definition, for certificates.
    pub(super) definition_rows: Vec<(Row, Row)>,
    pub(super) guards: Vec<Guard>,
    /// Linear entries of probes and definitions.
    lin: Vec<(u32, i64)>,
    probes: Vec<Probe>,
    /// The atom of each probe, for certificates.
    pub(super) atoms: Vec<Atom>,
    pub(super) steps: Vec<Step>,
    /// Application arguments of each step.
    args: Vec<u32>,
    pub(super) ops: Vec<Op>,
    /// Checked conjuncts as the operation range `start..=end` of each
    /// program, in order of cone size.
    pub(super) checks: Vec<(u32, u32)>,
    pub(super) cases: u32,
}

/// The kernel's mutable workspace, sized at setup.
pub(super) struct Work {
    pub(super) val: Vec<i64>,
    pub(super) known: Vec<bool>,
    /// The value of each table cell, from its entry.
    pub(super) cell_values: Vec<Cell>,
    /// Item of each domain in the current case.
    pub(super) digits: Vec<u32>,
    stack: Vec<Truth>,
    /// The false conjunct of each case, as an index into [`Setup::checks`].
    pub(super) refuting: Vec<u32>,
    /// Why terms of the current case are undetermined.
    pub(super) flags: Flags,
}

/// The linear row `terms <= bound` of an inequality or an equality's first
/// side, without term 0.
pub(super) fn row_of(atom: &Atom) -> Option<(Vec<(u32, i64)>, i64)> {
    match *atom {
        Atom::DiffLe { lhs, rhs, bound } => Some((
            [(lhs, 1), (rhs, -1)]
                .into_iter()
                .filter(|&(t, _)| t != 0)
                .collect(),
            bound,
        )),
        Atom::LinearLe {
            ref terms, bound, ..
        } => Some((
            terms.iter().copied().filter(|&(t, _)| t != 0).collect(),
            bound,
        )),
        Atom::Eq { lhs, rhs } => Some((
            [(lhs, 1), (rhs, -1)]
                .into_iter()
                .filter(|&(t, _)| t != 0)
                .collect(),
            0,
        )),
        Atom::Neq { .. } => None,
    }
}

/// `atom`, negated when `negated` is set.
pub(super) fn literal(atom: &Atom, negated: bool) -> Atom {
    if negated {
        negate_atom(atom)
    } else {
        atom.clone()
    }
}

/// The rows `a - b <= 0` and `b - a <= 0` of the equality `a = b`, without
/// term 0.
fn eq_rows(a: u32, b: u32) -> (Row, Row) {
    let atom = Atom::Eq { lhs: a, rhs: b };
    let row = |x: u32, y: u32| Row {
        atom: atom.clone(),
        terms: [(x, 1), (y, -1)].into_iter().filter(|e| e.0 != 0).collect(),
        bound: 0,
    };
    (row(a, b), row(b, a))
}

/// An equality formula `k = expr` (an `Eq` atom, or two opposite
/// inequalities) defining its highest variable term with a unit
/// coefficient: that term and the definition's rows.
fn definition(vc: &RefinementVc, f: &Formula) -> Option<(u32, Row, Row)> {
    let (first, second) = match f {
        Formula::Atom {
            atom: Atom::Eq { lhs, rhs },
        } => eq_rows(*lhs, *rhs),
        Formula::And { items } => match items.as_slice() {
            [Formula::Atom { atom: x }, Formula::Atom { atom: y }] => {
                let (tx, bx) = row_of(x)?;
                let (ty, by) = row_of(y)?;
                let opposite = tx.len() == ty.len()
                    && tx
                        .iter()
                        .all(|&(t, c)| ty.contains(&(t, c.checked_neg().unwrap_or(0))));
                if matches!(x, Atom::Eq { .. })
                    || matches!(y, Atom::Eq { .. })
                    || !opposite
                    || bx.checked_neg() != Some(by)
                {
                    return None;
                }
                let a = Row {
                    atom: x.clone(),
                    terms: tx,
                    bound: bx,
                };
                let b = Row {
                    atom: y.clone(),
                    terms: ty,
                    bound: by,
                };
                (a, b)
            }
            _ => return None,
        },
        _ => return None,
    };
    let &(k, c) = first
        .terms
        .iter()
        .filter(|&&(t, c)| c.abs() == 1 && matches!(vc.terms[t as usize], TermDef::Var { .. }))
        .max_by_key(|&&(t, _)| t)?;
    if first.terms.iter().any(|&(t, _)| t > k) {
        return None;
    }
    Some(if c == 1 {
        (k, first, second)
    } else {
        (k, second, first)
    })
}

/// The variable and the items of a disjunction `x = a1 | ... | x = an` of
/// two or more items over one variable: each item's constant, and whether
/// it is written `x = 0`.
fn domain(vc: &RefinementVc, items: &[Formula]) -> Option<(u32, Vec<(i64, bool)>)> {
    let (var, ..) = equated(items.first()?)?;
    if items.len() < 2 || !matches!(vc.terms[var as usize], TermDef::Var { .. }) {
        return None;
    }
    let items = items
        .iter()
        .map(|i| {
            equated(i)
                .filter(|e| e.0 == var)
                .map(|(_, c, zero)| (c, zero))
        })
        .collect::<Option<_>>()?;
    Some((var, items))
}

impl<'a> Setup<'a> {
    /// Read `vc`, whose formulas have `size`, refusing when the workspace
    /// would exceed `budget` bytes. Before charging, setup allocates only
    /// the stack the conjunct walk uses to count the conjuncts, at most one
    /// entry per formula node; everything else is charged first.
    pub(super) fn new(
        vc: &'a RefinementVc,
        size: FormulaSize,
        budget: u64,
    ) -> Result<Self, FiniteRefusal> {
        Self::read(vc, size, budget, None)
    }

    /// Read `vc` for the search over table cells: every variable with two
    /// top-level bounds gets its interval as a domain, disequality cliques
    /// and one-of-terms domains are read into the [`Shape`], and every
    /// table is unary and spans `[0, fresh]`. Cases are not counted.
    pub(super) fn distinct(
        vc: &'a RefinementVc,
        size: FormulaSize,
        budget: u64,
    ) -> Result<(Self, Shape), FiniteRefusal> {
        let mut shape = Shape::default();
        let k = Self::read(vc, size, budget, Some(&mut shape))?;
        Ok((k, shape))
    }

    fn read(
        vc: &'a RefinementVc,
        size: FormulaSize,
        budget: u64,
        mut shape: Option<&mut Shape>,
    ) -> Result<Self, FiniteRefusal> {
        let n = vc.terms.len();
        let unit_count = conjuncts(vc).count();
        let args: usize = vc
            .terms
            .iter()
            .map(|t| match t {
                TermDef::App { args, .. } => args.len(),
                _ => 0,
            })
            .sum();
        let per = |count: usize, bytes: usize| (count as u64).saturating_mul(bytes as u64);
        let bound = [
            per(n, PER_TERM),
            per(n, 2 * PER_TERM_GROWN),
            per(n, PER_TERM_MAP),
            per(unit_count, PER_UNIT),
            per(unit_count, 2 * PER_UNIT_GROWN),
            per(size.nodes, PER_NODE),
            per(size.nodes, 2 * PER_NODE_GROWN),
            per(size.linear_entries, 2 * PER_ENTRY_GROWN),
            per(args, PER_ARG),
        ]
        .into_iter()
        .fold(0u64, u64::saturating_add);
        let mut charged = 0;
        charge(&mut charged, budget, bound)?;
        let mut units: Vec<Unit<'a>> = Vec::with_capacity(unit_count);
        units.extend(conjuncts(vc));
        let mut k = Setup {
            budget,
            charged,
            vc,
            class: vec![Class::Unknown; n],
            fixed: vec![0; n],
            domains: Vec::new(),
            values: Vec::new(),
            tables: Vec::new(),
            func: vec![NONE; n],
            cells: Vec::new(),
            definitions: Vec::new(),
            definition_rows: Vec::new(),
            guards: Vec::new(),
            lin: Vec::new(),
            probes: Vec::new(),
            atoms: Vec::new(),
            steps: Vec::new(),
            args: Vec::new(),
            ops: Vec::new(),
            checks: Vec::new(),
            cases: 1,
        };
        // Phase 1: bounds, domains and guarded definitions.
        let (mut up, mut lo) = (vec![i64::MAX; n], vec![i64::MIN; n]);
        let mut zero = vec![false; n];
        let mut consumed = vec![false; units.len()];
        let mut guarded = Guarded::new();
        for (u, &(f, neg)) in units.iter().enumerate() {
            match f {
                Formula::Atom { atom } => match literal(atom, neg) {
                    Atom::DiffLe { lhs, rhs: 0, bound } if lhs != 0 => {
                        up[lhs as usize] = up[lhs as usize].min(bound);
                    }
                    Atom::DiffLe { lhs: 0, rhs, bound } if rhs != 0 => {
                        lo[rhs as usize] = lo[rhs as usize].max(bound.saturating_neg());
                    }
                    Atom::Eq { lhs: t, rhs: 0 } | Atom::Eq { lhs: 0, rhs: t } if t != 0 => {
                        zero[t as usize] = true;
                    }
                    _ => {}
                },
                Formula::Or { items } if !neg => {
                    let Some((var, items)) = domain(vc, items) else {
                        continue;
                    };
                    if k.domains.iter().any(|d| d.var == var) {
                        continue;
                    }
                    k.domains.push(Domain {
                        var,
                        start: k.values.len() as u32,
                        len: items.len() as u32,
                        unit: u as u32,
                    });
                    k.values.extend(items);
                }
                Formula::Implies { lhs, rhs } if !neg => {
                    let (mut cond, mut positive) = (&**lhs, true);
                    while let Formula::Not { inner } = cond {
                        (cond, positive) = (inner, !positive);
                    }
                    let (Formula::Atom { atom }, Some((t, up, down))) = (cond, definition(vc, rhs))
                    else {
                        continue;
                    };
                    let cond = k.probe(atom);
                    guarded.push((
                        t,
                        GuardedDefinition {
                            unit: u as u32,
                            cond,
                            positive,
                            up,
                            down,
                        },
                    ));
                }
                _ => {}
            }
        }
        if let Some(shape) = shape.as_deref_mut() {
            shape.fresh = k.intervals(&up, &lo)?;
        }
        let entries = k.classify(&zero, &up, &lo);
        k.pair_guards(guarded, &mut consumed)?;
        k.consume(&units, &mut consumed);
        k.define_by_equations(&units, &mut consumed)?;
        if let Some(shape) = shape.as_deref_mut() {
            k.shape(&units, &mut consumed, shape)?;
        }
        k.tabulate(&entries)?;
        k.schedule()?;
        let cone = k.compile(&units, &consumed);
        if let Some(shape) = shape {
            if k.class[1..].contains(&Class::Unknown) {
                return Err(FiniteRefusal::NotFinite);
            }
            shape.cone = cone;
            k.cases = 0;
            k.charge(k.domains.len() as u64 * size_of::<u32>() as u64)?;
            return Ok(k);
        }
        let mut cases = 1u64;
        for d in &k.domains {
            cases = cases.saturating_mul(u64::from(d.len));
        }
        if cases > MAX_CASES {
            return Err(FiniteRefusal::DomainSize);
        }
        k.cases = cases as u32;
        // The workspace's per-case slot and per-domain digit.
        k.charge((u64::from(k.cases) + k.domains.len() as u64) * size_of::<u32>() as u64)?;
        Ok(k)
    }

    /// Charge `bytes` to the workspace before allocating them.
    fn charge(&mut self, bytes: u64) -> Result<(), FiniteRefusal> {
        charge(&mut self.charged, self.budget, bytes)
    }

    /// Classify the terms in order, so arguments come first, from the
    /// value `zero`, `up` and `lo` fix for each; return the table entries
    /// as `(term, slot)`. A domain on a fixed variable is dropped, to be
    /// checked as a conjunct.
    fn classify(&mut self, zero: &[bool], up: &[i64], lo: &[i64]) -> Vec<(u32, u32)> {
        let (vc, n) = (self.vc, zero.len());
        let k = self;
        let mut entries: Vec<(u32, u32)> = Vec::new();
        let mut slots: HashMap<&str, u32> = HashMap::new();
        k.class[0] = Class::Fixed {
            value: 0,
            zero: true,
        };
        for t in 1..n {
            let value = if zero[t] {
                Some(0)
            } else if up[t] == lo[t] {
                Some(up[t])
            } else {
                None
            };
            k.class[t] = match &vc.terms[t] {
                TermDef::Zero => Class::Fixed {
                    value: 0,
                    zero: true,
                },
                TermDef::Var { .. } => match value {
                    Some(value) => Class::Fixed {
                        value,
                        zero: zero[t],
                    },
                    None => match k.domains.iter().position(|d| d.var as usize == t) {
                        Some(d) => Class::Domain(d as u32),
                        None => Class::Unknown,
                    },
                },
                TermDef::App { func, args, .. } => {
                    let next = slots.len() as u32;
                    let slot = *slots.entry(func.as_str()).or_insert(next);
                    if slot == next {
                        k.tables.push(Table {
                            arity: args.len() as u32,
                            size: 0,
                            base: 0,
                        });
                    }
                    k.func[t] = slot;
                    let ground = args
                        .iter()
                        .all(|&a| a == 0 || matches!(k.class[a as usize], Class::Fixed { .. }));
                    match value {
                        Some(value) if ground => {
                            entries.push((t as u32, slot));
                            Class::Fixed {
                                value,
                                zero: zero[t],
                            }
                        }
                        _ => Class::App,
                    }
                }
            };
            if let Class::Fixed { value, .. } = k.class[t] {
                k.fixed[t] = value;
            }
        }
        let mut kept = Vec::new();
        for d in std::mem::take(&mut k.domains) {
            if matches!(k.class[d.var as usize], Class::Domain(_)) {
                let i = kept.len() as u32;
                kept.push(d);
                k.class[d.var as usize] = Class::Domain(i);
            }
        }
        k.domains = kept;
        entries
    }

    /// Make each term with exactly two guarded definitions of one
    /// condition, taken both ways, a guarded term, and mark those two
    /// conjuncts consumed.
    fn pair_guards(
        &mut self,
        mut guarded: Guarded,
        consumed: &mut [bool],
    ) -> Result<(), FiniteRefusal> {
        let k = self;
        // Stable, so each term's definitions keep their conjunct order.
        guarded.sort_by_key(|g| g.0);
        let mut defs = guarded.into_iter().peekable();
        while let Some((t, d1)) = defs.next() {
            let mut same_term = Vec::new();
            while let Some((_, d)) = defs.next_if(|g| g.0 == t) {
                same_term.push(d);
            }
            let Ok([d2]) = <[GuardedDefinition; 1]>::try_from(same_term) else {
                continue;
            };
            let same = k.atoms[d1.cond as usize] == k.atoms[d2.cond as usize];
            if !same || d1.positive == d2.positive || k.class[t as usize] != Class::Unknown {
                continue;
            }
            let (cond, positive) = (d1.cond, d1.positive);
            consumed[d1.unit as usize] = true;
            consumed[d2.unit as usize] = true;
            let first = k.define(d1.up, d1.down, t)?;
            let second = k.define(d2.up, d2.down, t)?;
            let (then, other) = if positive {
                (first, second)
            } else {
                (second, first)
            };
            k.class[t as usize] = Class::Guarded(k.guards.len() as u32);
            k.guards.push(Guard { cond, then, other });
        }
        Ok(())
    }

    /// Mark consumed the conjuncts setup has read besides guarded
    /// definitions: domains, and bounds that hold at a fixed term's value.
    fn consume(&self, units: &[Unit<'a>], consumed: &mut [bool]) {
        let k = self;
        for (u, &(f, neg)) in units.iter().enumerate() {
            match f {
                Formula::Or { .. } => {
                    consumed[u] = k.domains.iter().any(|d| d.unit as usize == u);
                }
                Formula::Atom { atom } => {
                    let fixed = |t: u32| match k.class[t as usize] {
                        Class::Fixed { value, .. } => Some(value),
                        _ => None,
                    };
                    consumed[u] = match literal(atom, neg) {
                        Atom::DiffLe { lhs, rhs: 0, bound } if lhs != 0 => {
                            fixed(lhs).is_some_and(|v| v <= bound)
                        }
                        Atom::DiffLe { lhs: 0, rhs, bound } if rhs != 0 => {
                            fixed(rhs).is_some_and(|v| v.checked_neg().is_some_and(|n| n <= bound))
                        }
                        Atom::Eq { lhs: t, rhs: 0 } | Atom::Eq { lhs: 0, rhs: t } => {
                            fixed(t) == Some(0)
                        }
                        _ => false,
                    };
                }
                _ => {}
            }
        }
    }

    /// An equation defines a variable nothing else determines, in order.
    fn define_by_equations(
        &mut self,
        units: &[Unit<'a>],
        consumed: &mut [bool],
    ) -> Result<(), FiniteRefusal> {
        let vc = self.vc;
        let k = self;
        for (u, &(f, neg)) in units.iter().enumerate() {
            let Formula::Atom {
                atom: Atom::Eq { lhs, rhs },
            } = f
            else {
                continue;
            };
            if neg || *lhs == 0 || *rhs == 0 || consumed[u] {
                continue;
            }
            let free = |t: u32| {
                k.class[t as usize] == Class::Unknown
                    && matches!(vc.terms[t as usize], TermDef::Var { .. })
            };
            let (t, s) = if free(*lhs) {
                (*lhs, *rhs)
            } else if free(*rhs) {
                (*rhs, *lhs)
            } else {
                continue;
            };
            let (a, b) = eq_rows(t, s);
            k.class[t as usize] = Class::Defined(k.define(a, b, t)?);
            consumed[u] = true;
        }
        Ok(())
    }

    /// A probe for `atom`.
    fn probe(&mut self, atom: &Atom) -> u32 {
        let p = match *atom {
            Atom::DiffLe { lhs, rhs, bound } => Probe {
                bound,
                a: lhs,
                b: rhs,
                kind: ProbeKind::Diff,
                len: 0,
            },
            Atom::LinearLe { ref terms, bound } => {
                let a = self.lin.len() as u32;
                self.lin.extend_from_slice(terms);
                Probe {
                    bound,
                    a,
                    b: 0,
                    kind: ProbeKind::Linear,
                    len: terms.len() as u32,
                }
            }
            Atom::Eq { lhs, rhs } => Probe {
                bound: 0,
                a: lhs,
                b: rhs,
                kind: ProbeKind::Eq,
                len: 0,
            },
            Atom::Neq { lhs, rhs } => Probe {
                bound: 0,
                a: lhs,
                b: rhs,
                kind: ProbeKind::Neq,
                len: 0,
            },
        };
        self.probes.push(p);
        self.atoms.push(atom.clone());
        self.probes.len() as u32 - 1
    }

    /// Record the definition of `t` whose rows are `up` and `down`.
    fn define(&mut self, up: Row, down: Row, t: u32) -> Result<u32, FiniteRefusal> {
        let start = self.lin.len() as u32;
        for &(s, c) in &up.terms {
            if s != t {
                self.lin
                    .push((s, c.checked_neg().ok_or(FiniteRefusal::Overflow)?));
            }
        }
        self.definitions.push(Definition {
            constant: up.bound,
            start,
            len: self.lin.len() as u32 - start,
        });
        self.definition_rows.push((up, down));
        Ok(self.definitions.len() as u32 - 1)
    }

    /// Fill the dense tables from the entries `(term, slot)`.
    fn tabulate(&mut self, entries: &[(u32, u32)]) -> Result<(), FiniteRefusal> {
        for &(t, slot) in entries {
            for &a in self.app_args(t) {
                let v = self.fixed[a as usize];
                let size = u32::try_from(v).ok().and_then(|v| v.checked_add(1));
                let table = &mut self.tables[slot as usize];
                table.size = table.size.max(size.ok_or(FiniteRefusal::TableSize)?);
            }
        }
        let mut base = 0u64;
        for table in &mut self.tables {
            let cells = u64::from(table.size).saturating_pow(table.arity);
            if cells > MAX_TABLE {
                return Err(FiniteRefusal::TableSize);
            }
            table.base = base as u32;
            base += cells;
        }
        // At most MAX_TABLE cells per function applied in the input, each
        // table sized by the largest constant argument its entries write:
        // an entry term here and a value in the workspace.
        self.charge(base.saturating_mul((size_of::<u32>() + size_of::<Cell>()) as u64))?;
        let cells = usize::try_from(base).map_err(|_| FiniteRefusal::TableSize)?;
        self.cells = vec![NONE; cells];
        for &(t, slot) in entries {
            let table = self.tables[slot as usize];
            let cell = cell_of(table, self.app_args(t), &self.fixed, |_| true)
                .0
                .expect("each table is sized by its entries' arguments");
            let c = &mut self.cells[cell];
            if *c != NONE && self.fixed[*c as usize] != self.fixed[t as usize] {
                return Err(FiniteRefusal::TableConflict);
            }
            if *c == NONE {
                *c = t;
            }
        }
        Ok(())
    }

    /// The arguments of application `t`, or none.
    pub(super) fn app_args(&self, t: u32) -> &'a [u32] {
        match &self.vc.terms[t as usize] {
            TermDef::App { args, .. } => args,
            _ => &[],
        }
    }

    /// The terms probe `p` reads.
    fn probe_terms(&self, p: u32) -> impl Iterator<Item = u32> + '_ {
        let p = self.probes[p as usize];
        let (linear, pair) = match p.kind {
            ProbeKind::Linear => (&self.lin[p.a as usize..(p.a + p.len) as usize], None),
            ProbeKind::Diff | ProbeKind::Eq | ProbeKind::Neq => (&[][..], Some([p.a, p.b])),
        };
        linear.iter().map(|e| e.0).chain(pair.into_iter().flatten())
    }

    /// The terms term `t`'s value is computed from.
    fn reads(&self, t: u32, out: &mut Vec<u32>) {
        let def = |d: u32, out: &mut Vec<u32>| {
            let d = &self.definitions[d as usize];
            out.extend(
                self.lin[d.start as usize..(d.start + d.len) as usize]
                    .iter()
                    .map(|e| e.0),
            );
        };
        match self.class[t as usize] {
            Class::App => out.extend_from_slice(self.app_args(t)),
            Class::Defined(d) => def(d, out),
            Class::Guarded(g) => {
                let g = self.guards[g as usize];
                out.extend(self.probe_terms(g.cond));
                def(g.then, out);
                def(g.other, out);
            }
            _ => {}
        }
    }

    /// Write each variable with two top-level bounds within `[0, 62]` and no
    /// domain as a domain of its interval's values; return one above the
    /// largest domain value. A wider interval refuses.
    fn intervals(&mut self, up: &[i64], lo: &[i64]) -> Result<i64, FiniteRefusal> {
        let (vc, domains) = (self.vc, &self.domains);
        let interval = |t: usize| {
            matches!(vc.terms[t], TermDef::Var { .. })
                && lo[t] < up[t]
                && up[t] != i64::MAX
                && lo[t] != i64::MIN
                && !domains.iter().any(|d| d.var as usize == t)
        };
        let ts: Vec<usize> = (1..up.len()).filter(|&t| interval(t)).collect();
        let mut items = 0u64;
        for &t in &ts {
            if lo[t] < 0 || up[t] > 62 {
                return Err(FiniteRefusal::DomainSize);
            }
            items += (up[t] - lo[t] + 1) as u64;
        }
        // The variable list, and both vectors grown by pushing, at most
        // twice their length.
        let per = size_of::<usize>() as u64 + 2 * size_of::<Domain>() as u64;
        self.charge(2 * items * size_of::<(i64, bool)>() as u64 + up.len() as u64 * per)?;
        for t in ts {
            self.domains.push(Domain {
                var: t as u32,
                start: self.values.len() as u32,
                len: (up[t] - lo[t] + 1) as u32,
                unit: NONE,
            });
            self.values.extend((lo[t]..=up[t]).map(|v| (v, false)));
        }
        let largest = self.values.iter().map(|v| v.0).max().unwrap_or(0);
        if self.values.iter().any(|v| v.0 < 0) || largest > 62 {
            return Err(FiniteRefusal::DomainSize);
        }
        Ok(largest + 1)
    }

    /// Read the disequality cliques and one-of-terms domains into `shape`,
    /// consuming their conjuncts, and size every table to `[0, fresh]`.
    /// A clique's members are domain variables and applications; a one-of
    /// domain belongs to an application, at most one each.
    fn shape(
        &mut self,
        units: &[Unit<'a>],
        consumed: &mut [bool],
        shape: &mut Shape,
    ) -> Result<(), FiniteRefusal> {
        let n = self.class.len();
        for table in &mut self.tables {
            if table.arity != 1 {
                return Err(FiniteRefusal::NotFinite);
            }
            table.size = (shape.fresh + 1) as u32;
        }
        let edge = |f: &Formula, neg: bool| match f {
            Formula::Atom { atom } => match literal(atom, neg) {
                Atom::Neq { lhs, rhs } => Some((lhs, rhs)),
                _ => None,
            },
            _ => None,
        };
        let member =
            |t: u32| matches!(self.class[t as usize], Class::Domain(_) | Class::App) && t != 0;
        let pair = |f: &Formula, neg: bool| {
            edge(f, neg).filter(|&(a, b)| member(a) && member(b) && a != b)
        };
        // Components of the distinct edges between members; a component
        // is a clique when its distinct edges number s(s - 1) / 2. Per
        // term: the union-find, the term and edge counts, the group, and
        // twice over the members, sorted and pushed; per conjunct, twice
        // over an edge.
        let per = 6 * size_of::<u32>() + 2 * size_of::<(u32, u32)>();
        let edges = 2 * size_of::<(u32, u32)>() * units.len();
        charge(&mut self.charged, self.budget, (n * per + edges) as u64)?;
        let mut edges: Vec<(u32, u32)> = units
            .iter()
            .filter_map(|&(f, neg)| pair(f, neg))
            .map(|(a, b)| (a.min(b), a.max(b)))
            .collect();
        edges.sort_unstable();
        edges.dedup();
        let mut uf = UnionFind::new(n);
        let (mut terms, mut count) = (vec![0u32; n], vec![0u32; n]);
        for &(a, b) in &edges {
            for t in [a, b] {
                if terms[t as usize] == 0 {
                    terms[t as usize] = 1;
                }
            }
            let (ra, rb) = (uf.find(a), uf.find(b));
            if uf.union(ra, rb) {
                terms[ra as usize] += terms[rb as usize];
                count[ra as usize] += count[rb as usize];
            }
            count[ra as usize] += 1;
        }
        let mut clique = |t: u32| {
            let r = uf.find(t);
            let s = u64::from(terms[r as usize]);
            (s > 1 && u64::from(count[r as usize]) == s * (s - 1) / 2).then_some(r)
        };
        // Groups from the members sorted by their component's root.
        let mut placed: Vec<(u32, u32)> = (0..n as u32)
            .filter(|&t| terms[t as usize] > 0)
            .filter_map(|t| clique(t).map(|r| (r, t)))
            .collect();
        placed.sort_unstable();
        shape.group = vec![NONE; n];
        for (i, &(r, t)) in placed.iter().enumerate() {
            if i == 0 || placed[i - 1].0 != r {
                shape.groups.push((i as u32, 0));
            }
            let g = shape.groups.len() - 1;
            shape.groups[g].1 += 1;
            shape.group[t as usize] = g as u32;
            shape.members.push(t);
        }
        // One-of domains `f(x) = t1 | ... | f(x) = tk` on applications.
        shape.oneof = vec![(0, 0); n];
        // Bounds on a variable whose interval is its domain hold by
        // construction: the interval is the tightest of its bounds.
        let interval = |t: u32| match self.class[t as usize] {
            Class::Domain(d) => self.domains[d as usize].unit == NONE,
            _ => false,
        };
        for (u, &(f, neg)) in units.iter().enumerate() {
            if let Formula::Atom { atom } = f {
                if let Atom::DiffLe { lhs, rhs, .. } = literal(atom, neg) {
                    if (rhs == 0 && interval(lhs)) || (lhs == 0 && interval(rhs)) {
                        consumed[u] = true;
                        continue;
                    }
                }
            }
            if let Some((a, _)) = pair(f, neg) {
                consumed[u] |= clique(a).is_some();
                continue;
            }
            if edge(f, neg).is_some() {
                continue;
            }
            let Formula::Or { items } = f else { continue };
            let (Some((a, b)), false) = (items.first().and_then(term_eq), neg) else {
                continue;
            };
            let shared = |t: u32| {
                items
                    .iter()
                    .all(|i| term_eq(i).is_some_and(|(p, q)| p == t || q == t))
            };
            let app = if shared(a) {
                a
            } else if shared(b) {
                b
            } else {
                continue;
            };
            if self.class[app as usize] != Class::App || shape.oneof[app as usize].1 > 0 {
                continue;
            }
            let start = shape.oneof_terms.len() as u32;
            charge(
                &mut self.charged,
                self.budget,
                items.len() as u64 * size_of::<u32>() as u64 * 2,
            )?;
            shape
                .oneof_terms
                .extend(items.iter().filter_map(term_eq).map(
                    |(p, q)| {
                        if p == app {
                            q
                        } else {
                            p
                        }
                    },
                ));
            shape.oneof[app as usize] = (start, items.len() as u32);
            consumed[u] = true;
        }
        Ok(())
    }

    /// Order the computed terms so each follows the terms it reads.
    fn schedule(&mut self) -> Result<(), FiniteRefusal> {
        let n = self.class.len();
        let computed = |c: Class| matches!(c, Class::App | Class::Defined(_) | Class::Guarded(_));
        let mut readers = Vec::new();
        // The readers of each computed term, in one array indexed by
        // `first`: counted in one pass and placed in a second.
        let mut waiting = vec![0u32; n];
        let mut first = vec![0u32; n + 1];
        let mut deps = Vec::new();
        for pass in 0..2 {
            for t in 0..n as u32 {
                if !computed(self.class[t as usize]) {
                    continue;
                }
                deps.clear();
                self.reads(t, &mut deps);
                for &d in &deps {
                    if !computed(self.class[d as usize]) {
                        continue;
                    }
                    if pass == 0 {
                        waiting[t as usize] += 1;
                        first[d as usize + 1] += 1;
                    } else {
                        let slot = &mut first[d as usize];
                        readers[*slot as usize] = t;
                        *slot += 1;
                    }
                }
            }
            if pass == 0 {
                for t in 0..n {
                    first[t + 1] += first[t];
                }
                self.charge(u64::from(first[n]) * size_of::<u32>() as u64)?;
                readers = vec![0u32; first[n] as usize];
            } else {
                // Each slot now holds the next term's start; shift back.
                first.copy_within(0..n, 1);
                first[0] = 0;
            }
        }
        let computed_terms = (0..n as u32).filter(|&t| computed(self.class[t as usize]));
        let total = computed_terms.clone().count();
        let app_args: usize = computed_terms
            .clone()
            .filter(|&t| self.class[t as usize] == Class::App)
            .map(|t| self.app_args(t).len())
            .sum();
        // Each computed term is ready and stepped once.
        let mut ready = Vec::with_capacity(total);
        self.steps.reserve_exact(total);
        self.args.reserve_exact(app_args);
        ready.extend(computed_terms.filter(|&t| waiting[t as usize] == 0));
        while let Some(t) = ready.pop() {
            let step = match self.class[t as usize] {
                Class::App => {
                    let b = self.args.len() as u32;
                    self.args.extend_from_slice(self.app_args(t));
                    Step {
                        term: t,
                        kind: StepKind::App,
                        a: self.func[t as usize],
                        b,
                    }
                }
                Class::Defined(d) => Step {
                    term: t,
                    kind: StepKind::Defined,
                    a: d,
                    b: 0,
                },
                Class::Guarded(g) => Step {
                    term: t,
                    kind: StepKind::Guarded,
                    a: g,
                    b: 0,
                },
                _ => unreachable!("only computed terms are scheduled"),
            };
            self.steps.push(step);
            for &r in &readers[first[t as usize] as usize..first[t as usize + 1] as usize] {
                waiting[r as usize] -= 1;
                if waiting[r as usize] == 0 {
                    ready.push(r);
                }
            }
        }
        if self.steps.len() < total {
            return Err(FiniteRefusal::Cycle);
        }
        Ok(())
    }

    /// Compile every unconsumed conjunct into a postfix program, the
    /// programs ordered by the number of computed terms each reads.
    /// Return, per term, the last conjunct whose program reads it through
    /// the computed terms, or [`NONE`].
    fn compile(&mut self, units: &[Unit<'a>], consumed: &[bool]) -> Vec<u32> {
        #[derive(Clone, Copy)]
        enum Frame<'f> {
            Enter(&'f Formula, bool),
            Exit { and: bool, n: u32, start: u32 },
        }
        let mut programs: Vec<(usize, u32, u32)> = Vec::new();
        let mut stamp = vec![u32::MAX; self.class.len()];
        let (mut stack, mut deps, mut cone) = (Vec::new(), Vec::new(), Vec::new());
        for (u, &(f, neg)) in units.iter().enumerate() {
            if consumed[u] {
                continue;
            }
            let first_probe = self.probes.len();
            let begin = self.ops.len() as u32;
            stack.push(Frame::Enter(f, neg));
            while let Some(frame) = stack.pop() {
                let start = self.ops.len() as u32;
                match frame {
                    Frame::Enter(Formula::Atom { atom }, neg) => {
                        let arg = self.probe(&literal(atom, neg));
                        self.ops.push(Op {
                            kind: OpKind::Atom,
                            arg,
                            start,
                        });
                    }
                    Frame::Enter(Formula::True, neg) | Frame::Enter(Formula::False, neg) => {
                        let truth = matches!(frame, Frame::Enter(Formula::True, _)) != neg;
                        self.ops.push(Op {
                            kind: OpKind::Const,
                            arg: u32::from(truth),
                            start,
                        });
                    }
                    Frame::Enter(Formula::Not { inner }, neg) => {
                        stack.push(Frame::Enter(inner, !neg))
                    }
                    Frame::Enter(Formula::And { items }, neg)
                    | Frame::Enter(Formula::Or { items }, neg) => {
                        let and = matches!(frame, Frame::Enter(Formula::And { .. }, _)) != neg;
                        stack.push(Frame::Exit {
                            and,
                            n: items.len() as u32,
                            start,
                        });
                        stack.extend(items.iter().rev().map(|i| Frame::Enter(i, neg)));
                    }
                    Frame::Enter(Formula::Implies { lhs, rhs }, neg) => {
                        stack.push(Frame::Exit {
                            and: neg,
                            n: 2,
                            start,
                        });
                        stack.push(Frame::Enter(rhs, neg));
                        stack.push(Frame::Enter(lhs, !neg));
                    }
                    Frame::Exit { and, n, start } => self.ops.push(Op {
                        kind: if and { OpKind::And } else { OpKind::Or },
                        arg: n,
                        start,
                    }),
                }
            }
            // The cone: computed terms the probes read, transitively.
            cone.clear();
            for p in first_probe..self.probes.len() {
                cone.extend(self.probe_terms(p as u32));
            }
            let mut size = 0;
            while let Some(t) = cone.pop() {
                if stamp[t as usize] == u as u32 {
                    continue;
                }
                stamp[t as usize] = u as u32;
                size += 1;
                deps.clear();
                self.reads(t, &mut deps);
                cone.extend_from_slice(&deps);
            }
            programs.push((size, begin, self.ops.len() as u32 - 1));
        }
        programs.sort_by_key(|p| p.0);
        self.checks = programs
            .into_iter()
            .map(|(_, start, end)| (start, end))
            .collect();
        stamp
    }

    /// The value of every term in the current case, and why any term is
    /// left undetermined.
    pub(super) fn evaluate(&self, work: &mut Work) {
        let Work {
            val,
            known,
            cell_values,
            digits,
            flags,
            ..
        } = work;
        for (d, dom) in self.domains.iter().enumerate() {
            val[dom.var as usize] = self.values[(dom.start + digits[d]) as usize].0;
        }
        self.compute(val, known, cell_values, flags);
    }

    /// The value of every computed term from the terms and cells it reads,
    /// and why any is left undetermined.
    #[inline(always)]
    pub(super) fn compute(
        &self,
        val: &mut [i64],
        known: &mut [bool],
        cell_values: &[Cell],
        flags: &mut Flags,
    ) {
        *flags = Flags::default();
        for step in &self.steps {
            let d = match step.kind {
                StepKind::App => {
                    let table = self.tables[step.a as usize];
                    let args = &self.args[step.b as usize..(step.b + table.arity) as usize];
                    let (cell, ok) = cell_of(table, args, val, |a| known[a as usize]);
                    let entry = match cell {
                        Some(cell) if ok => cell_values[cell],
                        _ => NO_CELL,
                    };
                    flags.outside |= ok && !entry.known;
                    let t = step.term as usize;
                    (val[t], known[t]) = (entry.value, entry.known);
                    continue;
                }
                StepKind::Defined => step.a,
                StepKind::Guarded => {
                    let g = self.guards[step.a as usize];
                    match self.probe_value(g.cond, val, known, flags) {
                        Truth::True => g.then,
                        Truth::False => g.other,
                        Truth::Unknown => NONE,
                    }
                }
            };
            let value = match d {
                NONE => None,
                d => self.linear(d, val, known, flags),
            };
            val[step.term as usize] = value.unwrap_or(0);
            known[step.term as usize] = value.is_some();
        }
    }

    /// Definition `d`'s right side, or `None` when a term it reads is
    /// undetermined or the value exceeds 64 bits (noted in `flags`).
    #[inline(always)]
    fn linear(&self, d: u32, val: &[i64], known: &[bool], flags: &mut Flags) -> Option<i64> {
        let d = self.definitions[d as usize];
        let entries = &self.lin[d.start as usize..(d.start + d.len) as usize];
        let sum = weighted_sum(entries, i128::from(d.constant), val, known, flags)?;
        let value = i64::try_from(sum).ok();
        flags.overflow |= value.is_none();
        value
    }

    /// The truth of probe `p`; an overflowing sum is noted in `flags`.
    pub(super) fn probe_value(
        &self,
        p: u32,
        val: &[i64],
        known: &[bool],
        flags: &mut Flags,
    ) -> Truth {
        let p = self.probes[p as usize];
        let (a, b) = (p.a as usize, p.b as usize);
        if p.kind == ProbeKind::Linear {
            let entries = &self.lin[a..a + p.len as usize];
            return match weighted_sum(entries, 0, val, known, flags) {
                Some(sum) => Truth::of(sum <= i128::from(p.bound)),
                None => Truth::Unknown,
            };
        }
        if !known[a] || !known[b] {
            return Truth::Unknown;
        }
        Truth::of(match p.kind {
            ProbeKind::Diff => i128::from(val[a]) - i128::from(val[b]) <= i128::from(p.bound),
            ProbeKind::Eq => val[a] == val[b],
            ProbeKind::Neq => val[a] != val[b],
            ProbeKind::Linear => unreachable!("handled above"),
        })
    }

    /// The truth of the program `ops[from..=end]`.
    pub(super) fn run(&self, work: &mut Work, from: u32, end: u32) -> Truth {
        let Work {
            val,
            known,
            stack,
            flags,
            ..
        } = work;
        let mut sp = 0;
        for op in &self.ops[from as usize..=end as usize] {
            let v = match op.kind {
                OpKind::Atom => self.probe_value(op.arg, val, known, flags),
                OpKind::Const => Truth::of(op.arg == 1),
                OpKind::And | OpKind::Or => {
                    let n = op.arg as usize;
                    sp -= n;
                    let items = &stack[sp..sp + n];
                    let (absorb, unit) = if op.kind == OpKind::And {
                        (Truth::False, Truth::True)
                    } else {
                        (Truth::True, Truth::False)
                    };
                    if items.contains(&absorb) {
                        absorb
                    } else if items.contains(&Truth::Unknown) {
                        Truth::Unknown
                    } else {
                        unit
                    }
                }
            };
            stack[sp] = v;
            sp += 1;
        }
        stack[0]
    }
}

/// Why terms of a case are undetermined.
#[derive(Clone, Copy, Default)]
pub(super) struct Flags {
    /// An application's arguments are determined but have no table entry.
    pub(super) outside: bool,
    /// A definition's value exceeds 64 bits, or a sum 128 bits.
    pub(super) overflow: bool,
}

/// `constant + sum coeff * val[term]` over `entries`, or `None` when a
/// term is undetermined or the sum overflows, which is noted in `flags`.
fn weighted_sum(
    entries: &[(u32, i64)],
    constant: i128,
    val: &[i64],
    known: &[bool],
    flags: &mut Flags,
) -> Option<i128> {
    let mut sum = constant;
    for &(t, c) in entries {
        if !known[t as usize] {
            return None;
        }
        let next = i128::from(c)
            .checked_mul(i128::from(val[t as usize]))
            .and_then(|p| sum.checked_add(p));
        flags.overflow |= next.is_none();
        sum = next?;
    }
    Some(sum)
}

impl Work {
    pub(super) fn new(k: &Setup<'_>) -> Self {
        let n = k.class.len();
        let known = (0..n)
            .map(|t| t == 0 || matches!(k.class[t], Class::Fixed { .. } | Class::Domain(_)))
            .collect();
        Self {
            val: k.fixed.clone(),
            known,
            cell_values: k
                .cells
                .iter()
                .map(|&e| match e {
                    NONE => NO_CELL,
                    e => Cell {
                        value: k.fixed[e as usize],
                        known: true,
                    },
                })
                .collect(),
            digits: vec![0; k.domains.len()],
            stack: vec![Truth::Unknown; k.ops.len().max(1)],
            refuting: vec![NONE; k.cases as usize],
            flags: Flags::default(),
        }
    }
}

#[cfg(test)]
mod tests;
