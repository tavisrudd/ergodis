//! Incremental exact simplex for the CDCL(T) arithmetic theory (Dutertre and
//! de Moura): one tableau per input, integer bounds asserted and retracted
//! with the Boolean trail, and a check after every propagation fixpoint.
//!
//! Columns are the input terms followed by one slack per distinct linear
//! form of two or more terms, with its sign normalized so that the first
//! coefficient is positive. Every arithmetic literal is then a bound on one
//! column. Bounds only tighten between backtracks and only loosen on
//! backtrack, so the current assignment stays feasible for the nonbasic
//! columns and the tableau needs no undo.
//!
//! Rows are sparse and unsorted, in one pool sized when the tableau is built
//! (see [`rows`]): the input difference forms start with two entries, where
//! a dense tableau would touch every cell of every pivot row, and fill-in
//! rarely approaches the worst case of every nonbasic column in every row.
//! The pool, the literal tables and every other reservation are reported by
//! [`Tableau::reserved_bytes`] so the search can charge them to its memory
//! ceiling.

use super::lattice::{Lattice, MAX_UNKNOWNS};
use super::wide::{bounded_split, WideUnits};
use super::{AtomTable, Lit};
use crate::contract::{canonicalize_linear, gcd_tighten_linear, Atom, FarkasTerm};
use crate::potentials::{Potentials, Solved};
use crate::rat::ExactRat;
use crate::simplex::MAX_RAT_BITS;
use repair::{RepairLists, Repaired};
use room::{Room, Sizes};
use rows::Rows;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

mod apart;
mod repair;
mod room;
mod rows;

const NONE: u32 = u32::MAX;
/// Flag of a bound reason that is congruence-closure step `why & !CONGRUENCE`
/// rather than a literal.
const CONGRUENCE: u32 = 1 << 31;
const NO_LO: i64 = i64::MIN;
const NO_HI: i64 = i64::MAX;
/// Pivots in one check before both pivot choices follow Bland's rule.
const BLAND_AFTER: u32 = 128;
/// Pivots of one timed check between reads of the deadline; a power of two.
const DEADLINE_PIVOTS: u32 = 16;
/// Rows of one timed pivot's elimination between reads of the deadline; a
/// pivot that rewrites no more rows reads none.
const DEADLINE_ROWS: usize = 64;
/// Atoms of a timed setup between reads of the deadline; a power of two.
const DEADLINE_ATOMS: usize = 256;
/// Values beyond 64 bits computed between reads of the deadline. Each can take
/// thousands of times as long as a 64-bit one, so counting rows does not bound
/// the time.
const DEADLINE_BIG_VALUES: usize = 64;
/// Values moved with nonbasic columns between reads of the deadline.
const DEADLINE_MOVES: usize = 1 << 14;
/// Broken bounds that [`Tableau::round_values`] repairs between reads of the
/// deadline.
const DEADLINE_BROKEN: usize = 64;

/// Work on values beyond 64 bits, in 64-bit words, that a search with
/// [`Tableau::limit_big_work`] may do: some tens of milliseconds.
const BIG_WORK: u64 = 1 << 15;

/// Whether `deadline` has passed; without one the clock is never read, as
/// WebAssembly needs.
#[cold]
fn past(deadline: Option<std::time::Instant>) -> bool {
    deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline)
}
/// Form terms reserved per row a search may add.
const FORM_TERMS_PER_EXTRA_ROW: usize = 4;
/// Atoms that integer splits and case splits may add before the literal
/// tables grow.
const EXTRA_ATOMS: usize = 1 << 16;
/// Rows out of bounds at the first check that needs a pivot, at least, for
/// the potential seed to run. Each such row needs a pivot or a move of the
/// values, and a pivot rewrites the rows that hold its column, while the
/// seed costs one pass over every row and term. Difference-only inputs
/// with fewer violations decide in a few pivots, where moving every term
/// sends the search down another path for no gain.
const SEED_MIN_VIOLATED: usize = 16;
/// Input forms from which the tableau orders them once after adding them,
/// rather than keeping them in order as it adds each. Below this, moving the
/// sorted order's tail costs less than building the map.
const SORT_ONCE_FORMS: usize = 4096;
/// Spread of the potentials, at least, for every later check on the input
/// to be seeded. Each check then pays a pass over every row; below this
/// spread, pivoting through a path of differences fills at most about half
/// this squared row entries, well within the tableau's room.
const SEED_DEEP_SPAN: i64 = 1024;
/// Most rows out of bounds that a grown tableau repairs one by one before it
/// solves the whole graph: a chain asserted at once settles in one pass there,
/// where each repair would lower its whole tail.
const REPAIR_MOST: usize = 64;
/// Goldberg-Radzik passes a seed may take before the simplex decides alone.
const SEED_MAX_PASSES: u32 = 32;
/// Pivots a cube test may make, per row the tableau can hold.
const CUBE_PIVOTS_PER_ROW: usize = 2;

const KIND_NONE: u8 = 0;
const KIND_UPPER: u8 = 1;
const KIND_LOWER: u8 = 2;
const KIND_BOTH: u8 = 3;
/// A constant atom `0 <= value` with `value < 0`.
const KIND_FALSE: u8 = 4;

/// Bounds, their reasons and the basic row of one column.
#[repr(C)]
#[derive(Clone, Copy)]
struct Column {
    lo: i64,
    hi: i64,
    lo_why: u32,
    hi_why: u32,
    /// Row this column is basic in, or [`NONE`].
    row: u32,
    _pad: u32,
}
const _: () = assert!(size_of::<Column>() == 32 && align_of::<Column>() == 8);

/// The bound a literal asserts when it becomes true.
#[repr(C)]
#[derive(Clone, Copy)]
struct LitBound {
    value: i64,
    col: u32,
    kind: u8,
    _pad: [u8; 3],
}
const _: () = assert!(size_of::<LitBound>() == 16 && align_of::<LitBound>() == 8);

const NO_BOUND: LitBound = LitBound {
    value: 0,
    col: NONE,
    kind: KIND_NONE,
    _pad: [0; 3],
};

/// A replaced bound, restored on backtrack.
#[repr(C)]
#[derive(Clone, Copy)]
struct Undo {
    old: i64,
    old_why: u32,
    /// `col << 1 | upper`.
    col_side: u32,
    /// Boolean trail position of the literal that asserted the bound.
    pos: u32,
    _pad: [u32; 3],
}
const _: () = assert!(size_of::<Undo>() == 32 && align_of::<Undo>() == 8);

/// Why the asserted bounds have no rational solution.
#[derive(Clone, Copy, Debug)]
pub(super) enum Conflict {
    /// Literal `lit` is the constant atom `0 <= value`, with `value < 0`.
    Constant { lit: Lit, value: i64 },
    /// The bound `value` on `col` (upper when `upper`) with reason `why`
    /// crosses the opposite bound already asserted on `col`.
    Bound {
        col: u32,
        upper: bool,
        value: i64,
        why: u32,
    },
    /// The basic column of `row` cannot reach its lower (`below`) or upper
    /// bound while every nonbasic column stays within its bounds.
    Row { row: u32, below: bool },
    /// The asserted bounds of a cycle of differences, held by the potential
    /// seed, add up to `0 <= c` with `c < 0`.
    Cycle,
    /// The same, held by [`Tableau::repair`].
    RepairCycle,
}

/// How [`Tableau::round_values`] repairs a broken bound.
enum Repair {
    None,
    /// Move one term outside the system.
    Term(u32),
    /// Move along free direction `k` of the system.
    Direction(usize),
}

/// Passes of [`Tableau::round_values`] that repair broken bounds.
const REPAIR_PASSES: usize = 4;

/// A split `sum coeff * term <= floor` or `>= floor + 1`.
pub(super) type Split = (Vec<(u32, i64)>, i64);

/// The value of a form of [`Lattice`] at `vals`, or `None` when a
/// coefficient does not fit 64 bits or cannot be negated.
fn form_value(form: impl Iterator<Item = (u32, i128)>, vals: &[ExactRat]) -> Option<ExactRat> {
    let mut value = ExactRat::ZERO;
    for (x, c) in form {
        let c = i64::try_from(c).ok().filter(|&c| c != i64::MIN)?;
        value = &value + &(&ExactRat::from_i64(c) * &vals[x as usize]);
    }
    Some(value)
}

/// The form of column `c`, given the form of a term's column as `single`.
#[inline(always)]
fn column_form<'a>(
    c: u32,
    single: &'a [(u32, i64)],
    n_terms: u32,
    form_terms: &'a [(u32, i64)],
    form_start: &[u32],
) -> &'a [(u32, i64)] {
    if c < n_terms {
        return single;
    }
    let s = (c - n_terms) as usize;
    &form_terms[form_start[s] as usize..form_start[s + 1] as usize]
}

/// Passes over the equations in [`known_terms`]. Definitions come in order,
/// so one finds a constant and its powers; a later pass finds what an
/// earlier equation says of them.
const KNOWN_PASSES: usize = 4;

/// The terms that the equations of the columns `fixed`, whose bounds meet, fix
/// at an integer: all but one term of an equation is known, and that one has
/// coefficient 1 or -1. The passes are bounded, so some may be missed. Sets
/// `known`, which has room for a flag per term.
#[cold]
fn known_terms(
    known: &mut Vec<bool>,
    fixed: &[u32],
    n_terms: u32,
    form_terms: &[(u32, i64)],
    form_start: &[u32],
) {
    known.clear();
    known.resize(n_terms as usize, false);
    for _ in 0..KNOWN_PASSES {
        let mut found = false;
        for &c in fixed {
            let single = [(c, 1)];
            let form = column_form(c, &single, n_terms, form_terms, form_start);
            let mut open = form.iter().filter(|&&(x, _)| !known[x as usize]);
            if let (Some(&(x, 1 | -1)), None) = (open.next(), open.next()) {
                known[x as usize] = true;
                found = true;
            }
        }
        if !found {
            break;
        }
    }
}

/// The split on `form` at its fractional `value`, when both of its atoms
/// are valid over `n_terms` terms. A floor beyond the bound of an atom needs
/// `units`.
fn split_of(
    form: impl Iterator<Item = (u32, i128)>,
    value: ExactRat,
    n_terms: u32,
    units: Option<WideUnits<'_>>,
) -> Option<Split> {
    let small = form.map(|(x, c)| Some((x, i64::try_from(c).ok()?)));
    let terms = small.collect::<Option<_>>()?;
    bounded_split(terms, &value.floor(), units, n_terms)
}

/// Why sync or check stopped.
#[derive(Debug)]
pub(super) enum Stop {
    Conflict(Conflict),
    /// A reserved capacity, the pivot budget, the deadline or the rational bit
    /// width was exhausted. [`Tableau::can_grow`] says whether the rows ran out
    /// of room, which [`Tableau::grow`] can make.
    Exhausted,
    /// An internal invariant failed; the answer cannot be trusted.
    Internal(&'static str),
}

pub(super) struct Tableau {
    n_terms: u32,
    cols: Vec<Column>,
    vals: Vec<ExactRat>,
    rows: Rows,
    /// Indexed by literal.
    lit_bounds: Vec<LitBound>,
    undo: Vec<Undo>,
    /// Rows whose basic column may be out of bounds; every other basic
    /// column is within its bounds.
    queue: Vec<u32>,
    queued: Vec<bool>,
    /// Position of each column in the row being updated, or [`NONE`].
    slot: Vec<u32>,
    /// A copy of the row a pivot or a new row adds to others.
    scratch_cols: Vec<u32>,
    scratch_coeffs: Vec<ExactRat>,
    /// Next Boolean trail position to assert.
    head: usize,
    /// Normalized linear form of slack `s` (column `n_terms + s`):
    /// `form_terms[form_start[s]..form_start[s + 1]]`.
    form_terms: Vec<(u32, i64)>,
    form_start: Vec<u32>,
    /// Slacks ordered by form, for lookup.
    form_order: Vec<u32>,
    /// Row entries the pivots so far have rewritten, plus the rows scanned
    /// for an unlisted entering column: a measure of pivoting work that
    /// follows its instructions where the pivot count alone does not.
    pivot_work: u64,
    /// Difference-graph potentials that may seed a check, for an input
    /// that can be seeded; others allocate nothing for them.
    potentials: Option<Potentials>,
    /// Lists of [`Tableau::repair`], for an input that can be seeded once the
    /// tableau has grown.
    repair: RepairLists,
    /// Nodes and edges the potentials need, reserved at the first seed and
    /// counted in [`Tableau::reserved_bytes`] from the start; zero for an
    /// input that cannot be seeded.
    seed_room: (usize, usize),
    /// Whether a check may still be seeded: the input's rows are all
    /// differences and no pivot has left the initial basis of slacks.
    seed_pending: bool,
    /// Whether a seed found a long path of differences, so that later
    /// checks are seeded whatever the number of rows out of bounds.
    seeded: bool,
    /// Columns whose bounds meet, not yet joined to the system, in
    /// [`Tableau::lattice_direction`].
    fixed: Vec<u32>,
    /// The columns whose bounds met when `lattice` was last built; while
    /// they are the same, the system around any of its unknowns is too.
    built_from: Vec<u32>,
    lattice: Lattice,
    /// Whether `lattice` holds the reduced system of the last
    /// [`Tableau::lattice_direction`].
    lattice_ready: bool,
    /// Whether the last build from `built_from` did not fit the workspace.
    /// `lattice` then still holds the unknowns it reached, so the memo
    /// covers only terms of that system.
    lattice_failed: bool,
    /// Whether the equations fix each term, and the terms of one equation
    /// that they do not, on the wide route only: [`Tableau::prepare_wide`]
    /// reserves both.
    known: Vec<bool>,
    unknown: Vec<(u32, i64)>,
    /// Fractional parts of the term values and the moves of the parameters
    /// of the system, for [`Tableau::round_values`].
    fracs: Vec<ExactRat>,
    shifts: Vec<ExactRat>,
    /// The values of every column before a [`Tableau::cube_values`] trial,
    /// restored after it.
    cube_vals: Vec<ExactRat>,
    /// Each pivot of a trial as its row and the column that left the
    /// basis, undone in reverse after it. Most searches never try the cube
    /// test, so the lists are reserved at the first trial and charged then,
    /// through [`Tableau::take_cube_reservation`].
    cube_pivots: Vec<(u32, u32)>,
    /// Terms [`Tableau::settle_equalities`] has set, reserved with them.
    cube_set: Vec<bool>,
    /// Bytes the first trial reserved that the search has not charged yet.
    cube_unclaimed: usize,
    /// Time after which [`Tableau::big_values`] stops the search.
    deadline: Option<std::time::Instant>,
    /// Values computed since it last read the clock.
    big_values: usize,
    /// Values [`Tableau::update`] moved since it last read the clock.
    moved: usize,
    /// Work on values beyond 64 bits left before the search stops, in
    /// 64-bit words: see [`Tableau::limit_big_work`].
    big_room: u64,
    /// Whether a new form found no room for its row or its terms.
    no_room: bool,
    /// The pivoting work of the tableaus before this one.
    work_before: u64,
    /// How often the room for rows has doubled. Once it has, pivots enter
    /// the columns that fill in least.
    doublings: u32,
}

/// The normalized form of `atom` and the bounds its positive and negative
/// literals assert on it, or `None` when a bound or a merged coefficient
/// does not fit. Input atoms
/// are validated within `MAX_BOUND_ABS`, so only a split atom near the
/// 64-bit limits can fail, which ends the search as out of budget.
fn atom_bounds(atom: &Atom) -> Option<(Form, [Side; 2])> {
    let (form, bound, equal_side) = match atom {
        Atom::DiffLe { lhs, rhs, bound } => {
            (canonicalize_linear(&[(*lhs, 1), (*rhs, -1)])?, *bound, None)
        }
        Atom::LinearLe { terms, bound } => {
            let (t, b) = gcd_tighten_linear(terms, *bound)?;
            (t, b, None)
        }
        Atom::Eq { lhs, rhs } => (canonicalize_linear(&[(*lhs, 1), (*rhs, -1)])?, 0, Some(0)),
        Atom::Neq { lhs, rhs } => (canonicalize_linear(&[(*lhs, 1), (*rhs, -1)])?, 0, Some(1)),
    };
    let none = (KIND_NONE, 0);
    if let Some(side) = equal_side {
        let mut sides = [none; 2];
        if !form.is_empty() {
            sides[side] = (KIND_BOTH, 0);
        }
        return Some((normalize(form), sides));
    }
    let neg = bound.checked_neg()?.checked_sub(1)?;
    let flag = |b: i64| if b < 0 { (KIND_FALSE, b) } else { none };
    let sides = if form.is_empty() {
        [flag(bound), flag(neg)]
    } else if form[0].1 > 0 {
        [(KIND_UPPER, bound), (KIND_LOWER, bound.checked_add(1)?)]
    } else {
        [(KIND_LOWER, bound.checked_neg()?), (KIND_UPPER, neg)]
    };
    let fits = |&(_, b): &Side| b != NO_LO && b != NO_HI;
    sides.iter().all(fits).then(|| (normalize(form), sides))
}

/// The bound kind and value one literal of an atom asserts.
type Side = (u8, i64);
/// A linear form `sum coeff * term`, sorted by term.
type Form = Vec<(u32, i64)>;

fn normalize(mut form: Form) -> Form {
    if form.first().is_some_and(|&(_, c)| c < 0) {
        for (_, c) in &mut form {
            *c = -*c;
        }
    }
    form
}

// The integer path in `Tableau::add_scratch` skips the width test: an
// `i64` value is never too wide.
const _: () = assert!(MAX_RAT_BITS >= 64);

fn too_wide(v: &ExactRat) -> bool {
    v.max_bits() > MAX_RAT_BITS
}

/// Why a tableau was not built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unbuilt {
    /// As [`Stop::Exhausted`].
    Exhausted,
    /// The caller or the system refused the bytes to reserve.
    Memory,
}

/// Registering the atoms of a new tableau meets no conflict, so it stops only
/// where something ran out.
impl From<Stop> for Unbuilt {
    fn from(_: Stop) -> Self {
        Self::Exhausted
    }
}

impl Tableau {
    /// Build the tableau for every atom of `table`, reserving room for
    /// atoms and rows that search adds later.
    #[cfg(test)]
    pub(super) fn new(n_terms: usize, table: &AtomTable) -> Result<Self, Unbuilt> {
        Self::new_until(n_terms, table, None, |_| true)
    }

    /// [`Tableau::new`], whose setup reads the clock every
    /// [`DEADLINE_ATOMS`] atoms and stops as exhausted once `deadline` has
    /// passed, or when `admit` refuses the bytes to reserve, before any table
    /// is allocated.
    pub(super) fn new_until(
        n_terms: usize,
        table: &AtomTable,
        deadline: Option<std::time::Instant>,
        admit: impl FnOnce(usize) -> bool,
    ) -> Result<Self, Unbuilt> {
        Self::build(n_terms, table, deadline, 0, false, admit)
    }

    /// [`Tableau::new_until`], with the room for rows doubled `doublings`
    /// times, prepared for the wide route when `wide`. When `admit` refuses the
    /// bytes to reserve, nothing is allocated for the tables; the row entries,
    /// which are most of them, are refused in the same way when the system does
    /// not give the memory. Inlined, so that a search's setup compiles as it
    /// would without the copy for growing.
    #[inline(always)]
    fn build(
        n_terms: usize,
        table: &AtomTable,
        deadline: Option<std::time::Instant>,
        doublings: u32,
        wide: bool,
        admit: impl FnOnce(usize) -> bool,
    ) -> Result<Self, Unbuilt> {
        let mut forms = BTreeSet::new();
        for (i, atom) in table.atoms.iter().flatten().enumerate() {
            if i % DEADLINE_ATOMS == DEADLINE_ATOMS - 1 && past(deadline) {
                return Err(Unbuilt::Exhausted);
            }
            let (form, _) = atom_bounds(atom).ok_or(Unbuilt::Exhausted)?;
            if form.len() > 1 {
                forms.insert(form);
            }
        }
        let input_terms: usize = forms.iter().map(Vec::len).sum();
        let Room {
            extra_rows,
            rows: max_rows,
            slots,
        } = Room::new(n_terms, forms.len(), input_terms, doublings).ok_or(Unbuilt::Exhausted)?;
        let max_form_terms = input_terms + FORM_TERMS_PER_EXTRA_ROW * extra_rows;
        let max_cols = n_terms + max_rows;
        let max_lits = 2 * (table.num_vars() + EXTRA_ATOMS);
        if max_lits >= CONGRUENCE as usize {
            return Err(Unbuilt::Exhausted);
        }
        // Only an input with enough rows, all of them differences `x - y`,
        // can be seeded. Most such inputs never are, so the potentials are
        // reserved at the first seed; their room is charged now.
        let differences = forms.len() >= SEED_MIN_VIOLATED
            && forms.iter().all(|f| matches!(f[..], [(_, 1), (_, -1)]));
        let seed_room = if differences {
            (n_terms, 2 * (forms.len() + n_terms))
        } else {
            (0, 0)
        };
        let sizes = Sizes {
            terms: n_terms,
            cols: max_cols,
            rows: max_rows,
            slots,
            lits: max_lits,
            undo: max_lits + 2 * n_terms,
            form_terms: max_form_terms,
            seed: seed_room,
            repair: differences && doublings > 0,
            wide,
        };
        if !admit(sizes.bytes()) {
            return Err(Unbuilt::Memory);
        }
        let mut cols = Vec::with_capacity(max_cols);
        let mut vals = Vec::with_capacity(max_cols);
        let mut slot = Vec::with_capacity(max_cols);
        for _ in 0..n_terms {
            cols.push(Column {
                lo: NO_LO,
                hi: NO_HI,
                lo_why: NONE,
                hi_why: NONE,
                row: NONE,
                _pad: 0,
            });
            vals.push(ExactRat::ZERO);
            slot.push(NONE);
        }
        let rows = Rows::with_capacity(max_rows, slots, n_terms as u32, max_cols)
            .ok_or(Unbuilt::Memory)?;
        let mut tableau = Self {
            n_terms: n_terms as u32,
            cols,
            vals,
            rows,
            lit_bounds: Vec::with_capacity(max_lits),
            undo: Vec::with_capacity(sizes.undo),
            queue: Vec::with_capacity(max_rows),
            queued: Vec::with_capacity(max_rows),
            slot,
            scratch_cols: Vec::with_capacity(n_terms),
            scratch_coeffs: Vec::with_capacity(n_terms),
            head: 0,
            form_terms: Vec::with_capacity(max_form_terms),
            form_start: Vec::with_capacity(max_rows + 1),
            form_order: Vec::with_capacity(max_rows),
            pivot_work: 0,
            potentials: None,
            repair: match sizes.repair {
                true => RepairLists::with_capacity(n_terms, max_rows),
                false => RepairLists::default(),
            },
            seed_room,
            seed_pending: differences,
            seeded: false,
            fixed: Vec::with_capacity(max_cols),
            built_from: Vec::with_capacity(max_cols),
            lattice: Lattice::new(n_terms),
            lattice_ready: false,
            lattice_failed: false,
            known: Vec::new(),
            unknown: Vec::new(),
            fracs: Vec::with_capacity(n_terms),
            shifts: Vec::with_capacity(MAX_UNKNOWNS),
            cube_vals: Vec::new(),
            cube_pivots: Vec::new(),
            cube_set: Vec::new(),
            cube_unclaimed: 0,
            deadline,
            big_values: 0,
            moved: 0,
            big_room: u64::MAX,
            no_room: false,
            work_before: 0,
            doublings,
        };
        if wide {
            tableau.prepare_wide();
        }
        tableau.form_start.push(0);
        // Many input forms are found through a map while they are added and
        // ordered once at the end: inserting each into the sorted order would
        // move the order's tail for every form that sorts first.
        if forms.len() < SORT_ONCE_FORMS {
            tableau.register_with(table, None, deadline)?;
        } else {
            let mut index: BTreeMap<Form, u32> = forms.into_iter().map(|f| (f, NONE)).collect();
            tableau.register_with(table, Some(&mut index), deadline)?;
            tableau.form_order.extend(index.into_values());
        }
        Ok(tableau)
    }

    /// Reserve the lists that [`Tableau::lattice_direction`] needs on the wide
    /// route.
    pub(super) fn prepare_wide(&mut self) {
        self.known.reserve_exact(self.n_terms as usize);
        self.unknown.reserve_exact(self.n_terms as usize);
    }

    /// Map the literals of atoms interned since the last call to bounds.
    pub(super) fn register(&mut self, table: &AtomTable) -> Result<(), Stop> {
        self.register_with(table, None, None)
    }

    /// [`Tableau::register`], finding and recording new forms in `index`,
    /// which maps every form of the atoms to its slack or [`NONE`], instead
    /// of the sorted order when one is given.
    fn register_with(
        &mut self,
        table: &AtomTable,
        mut index: Option<&mut BTreeMap<Form, u32>>,
        deadline: Option<std::time::Instant>,
    ) -> Result<(), Stop> {
        let lits = 2 * table.num_vars();
        if lits >= CONGRUENCE as usize {
            return Err(Stop::Exhausted);
        }
        if lits > self.lit_bounds.capacity() {
            // Split atoms beyond the reserve: grow here, on the path that
            // interns them, keeping room for one undo record per literal.
            self.lit_bounds
                .reserve(lits - self.lit_bounds.len() + 2 * EXTRA_ATOMS);
            let undo = self.lit_bounds.capacity() + 2 * self.n_terms as usize;
            self.undo.reserve(undo.saturating_sub(self.undo.len()));
        }
        for var in (self.lit_bounds.len() / 2) as u32..table.num_vars() as u32 {
            if var as usize % DEADLINE_ATOMS == DEADLINE_ATOMS - 1 && past(deadline) {
                return Err(Stop::Exhausted);
            }
            let Some(atom) = table.atom(var) else {
                self.lit_bounds.extend([NO_BOUND; 2]);
                continue;
            };
            let (form, sides) = atom_bounds(atom).ok_or(Stop::Exhausted)?;
            let col = if form.is_empty() {
                NONE
            } else {
                self.column_in(&form, index.as_deref_mut())?
            };
            for (kind, value) in sides {
                self.lit_bounds.push(LitBound {
                    value,
                    col: if kind == KIND_NONE { NONE } else { col },
                    kind,
                    _pad: [0; 3],
                });
            }
        }
        Ok(())
    }

    /// The column of a normalized form, adding a slack row for a new form
    /// within the reserved rows, pool and form terms.
    fn column(&mut self, form: &[(u32, i64)]) -> Result<u32, Stop> {
        self.column_in(form, None)
    }

    /// [`Tableau::column`], looking `form` up in `index`, and recording a
    /// new form there instead of in the sorted order, when one is given.
    fn column_in(
        &mut self,
        form: &[(u32, i64)],
        index: Option<&mut BTreeMap<Form, u32>>,
    ) -> Result<u32, Stop> {
        if let [(term, _)] = form {
            return Ok(*term);
        }
        let at = match &index {
            Some(index) => match index.get(form) {
                Some(&s) if s != NONE => return Ok(self.n_terms + s),
                _ => 0,
            },
            None => match self
                .form_order
                .binary_search_by(|&s| self.form(s).cmp(form))
            {
                Ok(i) => return Ok(self.n_terms + self.form_order[i]),
                Err(i) => i,
            },
        };
        if !self.rows.can_add() || self.form_terms.len() + form.len() > self.form_terms.capacity() {
            self.no_room = true;
            return Err(Stop::Exhausted);
        }
        let col = self.cols.len() as u32;
        // Room for the form with each basic term replaced by its row.
        let mut cap = form.len();
        for &(term, _) in form {
            let r = self.cols[term as usize].row;
            if r != NONE {
                cap += self.rows.cols(r as usize).len();
            }
        }
        let r = self.rows.add(col, cap.min(self.n_terms as usize) as u32)?;
        for &(term, c) in form {
            if self.cols[term as usize].row == NONE {
                self.rows.push(r, term, ExactRat::from_i64(c))?;
            }
        }
        // Express the row over nonbasic columns.
        for &(term, c) in form {
            let src = self.cols[term as usize].row;
            if src != NONE {
                self.copy_to_scratch(src as usize);
                self.add_scratch(r, &ExactRat::from_i64(c))?;
            }
        }
        let mut value = ExactRat::ZERO;
        for (k, &x) in self.rows.cols(r).iter().enumerate() {
            value = &value + &(&self.rows.coeffs(r)[k] * &self.vals[x as usize]);
        }
        self.cols.push(Column {
            lo: NO_LO,
            hi: NO_HI,
            lo_why: NONE,
            hi_why: NONE,
            row: r as u32,
            _pad: 0,
        });
        self.vals.push(value);
        self.slot.push(NONE);
        self.queued.push(false);
        self.form_terms.extend_from_slice(form);
        self.form_start.push(self.form_terms.len() as u32);
        match index {
            Some(index) => match index.get_mut(form) {
                Some(s) => *s = col - self.n_terms,
                None => {
                    index.insert(form.to_vec(), col - self.n_terms);
                }
            },
            None => self.form_order.insert(at, col - self.n_terms),
        }
        Ok(col)
    }

    /// Normalized form of slack `s`.
    fn form(&self, s: u32) -> &[(u32, i64)] {
        let (a, b) = (self.form_start[s as usize], self.form_start[s as usize + 1]);
        &self.form_terms[a as usize..b as usize]
    }

    /// Bytes reserved for the tableau.
    pub(super) fn reserved_bytes(&self) -> usize {
        self.sizes().bytes() + self.cube_bytes()
    }

    /// The tables as they are reserved now.
    fn sizes(&self) -> Sizes {
        Sizes {
            terms: self.n_terms as usize,
            cols: self.cols.capacity(),
            rows: self.queue.capacity(),
            slots: self.rows.slots(),
            lits: self.lit_bounds.capacity(),
            undo: self.undo.capacity(),
            form_terms: self.form_terms.capacity(),
            seed: self.seed_room,
            repair: self.seed_room != (0, 0) && self.doublings > 0,
            wide: self.known.capacity() > 0,
        }
    }

    /// The pivoting work so far: row entries rewritten plus rows scanned.
    pub(super) fn pivot_work(&self) -> u64 {
        self.pivot_work
    }

    /// Copy row `r` to the scratch row.
    fn copy_to_scratch(&mut self, r: usize) {
        self.scratch_cols.clear();
        self.scratch_coeffs.clear();
        self.scratch_cols.extend_from_slice(self.rows.cols(r));
        self.scratch_coeffs
            .extend(self.rows.coeffs(r).iter().cloned());
    }

    /// Row `r` += `b` times the scratch row, dropping zero entries.
    fn add_scratch(&mut self, r: usize, b: &ExactRat) -> Result<(), Stop> {
        self.rows.reserve(r, self.scratch_cols.len() as u32)?;
        for (k, &c) in self.rows.cols(r).iter().enumerate() {
            self.slot[c as usize] = k as u32;
        }
        let mut zero = false;
        let mut bits = 0;
        let b_int = b.to_i64_exact();
        for (i, &c) in self.scratch_cols.iter().enumerate() {
            let k = self.slot[c as usize];
            // Integer coefficients combine in `i64` when the product fits,
            // and for an existing entry the sum too: the values `Mul` and
            // `Add` give, and never too wide.
            if let Some(add) = b_int
                .zip(self.scratch_coeffs[i].to_i64_exact())
                .and_then(|(x, y)| x.checked_mul(y))
            {
                if k == NONE {
                    self.slot[c as usize] = self.rows.cols(r).len() as u32;
                    self.rows.push(r, c, ExactRat::from_i64(add))?;
                    continue;
                }
                let coeff = &mut self.rows.coeffs_mut(r)[k as usize];
                if let Some(sum) = coeff.to_i64_exact().and_then(|old| old.checked_add(add)) {
                    zero |= sum == 0;
                    *coeff = ExactRat::from_i64(sum);
                    continue;
                }
            }
            let add = b * &self.scratch_coeffs[i];
            if k != NONE {
                let coeffs = self.rows.coeffs_mut(r);
                let sum = &coeffs[k as usize] + &add;
                zero |= sum.is_zero();
                if let Some(big) = sum.big_bits() {
                    bits = bits.max(big);
                }
                coeffs[k as usize] = sum;
            } else {
                if let Some(big) = add.big_bits() {
                    bits = bits.max(big);
                }
                self.slot[c as usize] = self.rows.cols(r).len() as u32;
                self.rows.push(r, c, add)?;
            }
        }
        for &c in self.rows.cols(r) {
            self.slot[c as usize] = NONE;
        }
        if bits > 0 {
            self.count_big(self.scratch_cols.len(), bits)?;
        }
        if zero {
            self.rows.drop_zeros(r);
        }
        Ok(())
    }

    /// Retract the bounds of trail positions at or after `low`, then assert
    /// the bounds of every literal of `trail` not yet asserted.
    pub(super) fn sync(&mut self, trail: &[Lit], low: usize) -> Result<(), Stop> {
        if low < self.head {
            self.undo_while(|u| u.pos as usize >= low);
            self.head = low;
        }
        while self.head < trail.len() {
            let lit = trail[self.head];
            let Some(&b) = self.lit_bounds.get(lit as usize) else {
                return Err(Stop::Internal("a literal's atom was never registered"));
            };
            let pos = self.head as u32;
            match b.kind {
                KIND_UPPER => self.assert_bound(b.col, true, b.value, lit, pos)?,
                KIND_LOWER => self.assert_bound(b.col, false, b.value, lit, pos)?,
                KIND_BOTH => {
                    // A literal that conflicts leaves no undo record, so a
                    // later retraction to this position has nothing to undo.
                    // That holds here because both sides assert the one
                    // value 0: the upper side records only if 0 is within
                    // the lower bound, and then the lower side cannot cross.
                    self.assert_bound(b.col, true, b.value, lit, pos)?;
                    self.assert_bound(b.col, false, b.value, lit, pos)?;
                }
                KIND_FALSE => {
                    return Err(Stop::Conflict(Conflict::Constant {
                        lit,
                        value: b.value,
                    }))
                }
                _ => {}
            }
            self.head += 1;
        }
        Ok(())
    }

    /// Number of recorded bound changes, for [`Tableau::undo_to`].
    pub(super) fn mark(&self) -> usize {
        self.undo.len()
    }

    /// Retract every bound asserted since `mark`.
    pub(super) fn undo_to(&mut self, mark: usize) {
        let mut n = self.undo.len().saturating_sub(mark);
        self.undo_while(|_| {
            let more = n > 0;
            n = n.saturating_sub(1);
            more
        });
    }

    fn undo_while(&mut self, mut pred: impl FnMut(&Undo) -> bool) {
        while let Some(u) = self.undo.last().copied() {
            if !pred(&u) {
                break;
            }
            self.undo.pop();
            let c = &mut self.cols[(u.col_side >> 1) as usize];
            if u.col_side & 1 == 1 {
                c.hi = u.old;
                c.hi_why = u.old_why;
            } else {
                c.lo = u.old;
                c.lo_why = u.old_why;
            }
        }
    }

    /// Assert `lhs - rhs = 0` for terms proven equal by congruence-closure
    /// step `step`, which follows from the literals asserted so far: the
    /// bound is retracted with the last of them.
    pub(super) fn assert_equal(&mut self, lhs: u32, rhs: u32, step: u32) -> Result<(), Stop> {
        if lhs == rhs {
            return Ok(());
        }
        let (a, b) = (lhs.min(rhs), lhs.max(rhs));
        let (pair, single) = ([(a, 1), (b, -1)], [(b, 1)]);
        let col = self.column(if a == 0 { &single } else { &pair })?;
        let (pos, why) = ((self.head as u32).saturating_sub(1), CONGRUENCE | step);
        self.assert_bound(col, true, 0, why, pos)?;
        self.assert_bound(col, false, 0, why, pos)
    }

    fn assert_bound(
        &mut self,
        col: u32,
        upper: bool,
        v: i64,
        why: u32,
        pos: u32,
    ) -> Result<(), Stop> {
        let c = self.cols[col as usize];
        let (old, old_why, opposite_crossed) = if upper {
            if v >= c.hi {
                return Ok(());
            }
            (c.hi, c.hi_why, v < c.lo)
        } else {
            if v <= c.lo {
                return Ok(());
            }
            (c.lo, c.lo_why, v > c.hi)
        };
        if opposite_crossed {
            return Err(Stop::Conflict(Conflict::Bound {
                col,
                upper,
                value: v,
                why,
            }));
        }
        if self.undo.len() == self.undo.capacity() {
            return Err(Stop::Exhausted);
        }
        self.undo.push(Undo {
            old,
            old_why,
            col_side: col << 1 | u32::from(upper),
            pos,
            _pad: [0; 3],
        });
        let c = &mut self.cols[col as usize];
        if upper {
            c.hi = v;
            c.hi_why = why;
        } else {
            c.lo = v;
            c.lo_why = why;
        }
        if c.row != NONE {
            let r = c.row;
            self.enqueue(r);
        } else {
            let outside = self.vals[col as usize].cmp_int(v);
            if (upper && outside == Ordering::Greater) || (!upper && outside == Ordering::Less) {
                self.update(col, v)?;
            }
        }
        Ok(())
    }

    fn enqueue(&mut self, r: u32) {
        if !self.queued[r as usize] {
            self.queued[r as usize] = true;
            self.queue.push(r);
        }
    }

    /// While every row is a difference `x - y` of two terms and every
    /// term is still nonbasic, move the terms to potentials that satisfy
    /// every asserted bound, if there are any. Pivoting a chain of
    /// differences fills its rows in quadratically, while the potentials
    /// need no pivot. Any values of the nonbasic columns within their
    /// bounds are a simplex state, so this changes where the check starts
    /// and never what it answers. A seed needs at least
    /// [`SEED_MIN_VIOLATED`] rows out of bounds, until one finds potentials
    /// spread over [`SEED_DEEP_SPAN`] or more; then every check with a row
    /// out of bounds is seeded. In a tableau that has grown every such check
    /// is, and few broken bounds are repaired from the values it has
    /// ([`Tableau::repair`]) instead of solving the whole graph again. `true`
    /// when the values moved; a cycle of differences whose bounds cannot all hold is a
    /// [`Conflict::Cycle`]. A row that is not a difference, or potentials
    /// that do not fit, end seeding for the input.
    #[cold]
    #[inline(never)]
    fn seed(&mut self) -> Result<bool, Stop> {
        let violated = self
            .queue
            .iter()
            .filter(|&&r| {
                let x = self.rows.basic(r as usize) as usize;
                let (c, v) = (self.cols[x], &self.vals[x]);
                (c.lo != NO_LO && v.cmp_int(c.lo) == Ordering::Less)
                    || (c.hi != NO_HI && v.cmp_int(c.hi) == Ordering::Greater)
            })
            .count();
        let few = violated < SEED_MIN_VIOLATED && !self.seeded && self.doublings == 0;
        if violated == 0 || few {
            return Ok(false);
        }
        // A seed passes over every row and can make no pivot, and a search can
        // seed at every decision, so the clock is read here on its own.
        if past(self.deadline) {
            return Err(Stop::Exhausted);
        }
        if self.doublings > 0 && violated <= REPAIR_MOST {
            self.seed_pending = self.repaired()?;
            return Ok(self.seed_pending);
        }
        let mut moved = self.seed_values()?;
        if !moved && self.doublings > 0 {
            moved = self.repaired()?;
        }
        self.seed_pending = moved;
        if moved {
            let d = self.potentials.as_ref().map_or(&[][..], Potentials::dist);
            let (lo, hi) = (d.iter().min(), d.iter().max());
            let span = hi.zip(lo).and_then(|(h, l)| h.checked_sub(*l));
            self.seeded |= span.is_some_and(|s| s >= SEED_DEEP_SPAN);
        }
        Ok(moved)
    }

    /// Whether [`Tableau::repair`] made every bound hold; a cycle is a
    /// [`Conflict::RepairCycle`].
    fn repaired(&mut self) -> Result<bool, Stop> {
        if self.seed_room == (0, 0) {
            return Ok(false);
        }
        match self.repair()? {
            Repaired::Feasible => Ok(true),
            Repaired::Cycle => Err(Stop::Conflict(Conflict::RepairCycle)),
            Repaired::NotApplicable => Ok(false),
        }
    }

    /// The potentials of [`Tableau::seed`], written to the values; `false`
    /// when they cannot be.
    fn seed_values(&mut self) -> Result<bool, Stop> {
        if self.cols.len() > (u32::MAX >> 1) as usize {
            return Ok(false);
        }
        let side = |col: u32, upper: bool| col << 1 | u32::from(upper);
        if self.seed_room == (0, 0) {
            return Ok(false);
        }
        // The one reservation of the input's potentials, charged at setup,
        // at the first seed and outside the pivot loop.
        let (nodes, edges) = self.seed_room;
        let p = self
            .potentials
            .get_or_insert_with(|| Potentials::with_capacity(nodes, edges));
        p.clear();
        for r in 0..self.rows.len() {
            let (cols, coeffs) = (self.rows.cols(r), self.rows.coeffs(r));
            let &[a, b] = cols else {
                return Ok(false);
            };
            let (x, y) = match (coeffs[0].to_i64_exact(), coeffs[1].to_i64_exact()) {
                (Some(1), Some(-1)) => (a, b),
                (Some(-1), Some(1)) => (b, a),
                _ => return Ok(false),
            };
            if x >= self.n_terms || y >= self.n_terms {
                return Ok(false);
            }
            // `s = x - y <= hi` is `d[x] <= d[y] + hi`, and `s >= lo` is
            // `d[y] <= d[x] - lo`.
            let s = self.rows.basic(r);
            let c = self.cols[s as usize];
            if c.hi != NO_HI && !p.push(y, x, c.hi, side(s, true)) {
                return Ok(false);
            }
            if c.lo != NO_LO && !p.push(x, y, -c.lo, side(s, false)) {
                return Ok(false);
            }
        }
        // Term 0 is the constant zero: `x <= hi` is `d[x] <= d[0] + hi`.
        for x in 0..self.n_terms {
            let c = self.cols[x as usize];
            if c.hi != NO_HI && !p.push(0, x, c.hi, side(x, true)) {
                return Ok(false);
            }
            if c.lo != NO_LO && !p.push(x, 0, -c.lo, side(x, false)) {
                return Ok(false);
            }
        }
        let deadline = self.deadline;
        match p.solve_until(SEED_MAX_PASSES, || past(deadline)) {
            Solved::Feasible => {}
            Solved::Cycle => return Err(Stop::Conflict(Conflict::Cycle)),
            Solved::GaveUp if past(deadline) => return Err(Stop::Exhausted),
            Solved::GaveUp => return Ok(false),
        }
        let dist = p.dist();
        let base = dist[0];
        let row_value = |r: usize| {
            let (cols, coeffs) = (self.rows.cols(r), self.rows.coeffs(r));
            let (x, y) = if coeffs[0].is_positive() {
                (cols[0], cols[1])
            } else {
                (cols[1], cols[0])
            };
            dist[x as usize].checked_sub(dist[y as usize])
        };
        if dist.iter().any(|d| d.checked_sub(base).is_none())
            || (0..self.rows.len()).any(|r| row_value(r).is_none())
        {
            return Ok(false);
        }
        for r in 0..self.rows.len() {
            let s = self.rows.basic(r) as usize;
            self.vals[s] = ExactRat::from_i64(row_value(r).unwrap_or(0));
            if !self.queued[r] {
                self.queued[r] = true;
                self.queue.push(r as u32);
            }
        }
        for (x, &d) in dist.iter().enumerate() {
            self.vals[x] = ExactRat::from_i64(d - base);
        }
        Ok(true)
    }

    /// Move nonbasic column `col` to `v`, updating every basic column. Stops as
    /// exhausted past the deadline, read every [`DEADLINE_MOVES`] values:
    /// asserting a trail can move one term again and again, each time with
    /// every row that holds it, before any check.
    fn update(&mut self, col: u32, v: i64) -> Result<(), Stop> {
        let target = ExactRat::from_i64(v);
        let delta = &target - &self.vals[col as usize];
        self.vals[col as usize] = target;
        // Ascending rows enqueue in the order a scan over all rows would.
        let listed = self.rows.listed_entries(col);
        self.moved += 1 + listed.unwrap_or(self.rows.len());
        if self.moved >= DEADLINE_MOVES {
            self.moved = 0;
            if past(self.deadline) {
                return Err(Stop::Exhausted);
            }
        }
        if let Some(n) = listed {
            for i in 0..n {
                let (r, k) = self.rows.entry_of(col, i);
                self.update_row(r, k, &delta)?;
            }
            return Ok(());
        }
        let mut found = 0;
        for r in 0..self.rows.len() {
            if let Some(k) = self.rows.position(r, col) {
                self.update_row(r, k, &delta)?;
                found += 1;
            }
        }
        self.rows.scanned(col, found)
    }

    /// Move the basic column of row `r` by `delta` times entry `k`.
    #[inline(always)]
    fn update_row(&mut self, r: usize, k: usize, delta: &ExactRat) -> Result<(), Stop> {
        let b = self.rows.basic(r) as usize;
        let next = &self.vals[b] + &(&self.rows.coeffs(r)[k] * delta);
        if let Some(bits) = next.big_bits() {
            self.count_big(1, bits)?;
        }
        self.vals[b] = next;
        self.enqueue(r as u32);
        Ok(())
    }

    /// Count `count` values computed of up to `bits` bits, none within 64 bits, and
    /// stop when one is too wide, or when the deadline has passed.
    #[cold]
    #[inline(never)]
    fn count_big(&mut self, count: usize, bits: u64) -> Result<(), Stop> {
        if bits > MAX_RAT_BITS {
            return Err(Stop::Exhausted);
        }
        let words = count as u64 * bits.div_ceil(u64::BITS.into());
        self.big_room = match self.big_room {
            u64::MAX => u64::MAX,
            room => room.checked_sub(words).ok_or(Stop::Exhausted)?,
        };
        self.big_values += count;
        if self.big_values >= DEADLINE_BIG_VALUES {
            self.big_values = 0;
            if past(self.deadline) {
                return Err(Stop::Exhausted);
            }
        }
        Ok(())
    }

    /// Stop the search, as exhausted, after a fixed amount of work on values
    /// beyond 64 bits. For an input that fixes a term at a number too wide
    /// for the search: it has no model the search can reach, so what is left
    /// is a refutation that does not need the number, found early or not at
    /// all, while the pivots on a row with a digit for every 32 bits of
    /// the number take seconds before one reaches the width.
    pub(super) fn limit_big_work(&mut self) {
        self.big_room = BIG_WORK;
    }

    /// [`Tableau::check_until`] without a deadline.
    #[cfg(test)]
    pub(super) fn check(&mut self, pivots: &mut u32, max_pivots: u32) -> Result<(), Stop> {
        self.check_until(pivots, max_pivots, None)
    }

    /// Pivot until every basic column is within its bounds or a row proves
    /// the bounds infeasible. Counts pivots in `pivots` against `max_pivots`.
    /// Past `deadline`, read every [`DEADLINE_PIVOTS`] pivots, every
    /// [`DEADLINE_ROWS`] rows a pivot rewrites, and every
    /// [`DEADLINE_BIG_VALUES`] values beyond 64 bits, the check stops as
    /// exhausted and can leave a pivot half done, so the tableau must not be
    /// checked again.
    #[inline]
    pub(super) fn check_until(
        &mut self,
        pivots: &mut u32,
        max_pivots: u32,
        deadline: Option<std::time::Instant>,
    ) -> Result<(), Stop> {
        if self.seed_pending {
            self.seed()?;
        }
        let before = *pivots;
        // Without a deadline the pivoting carries no clock reads at all.
        let checked = if self.doublings > 0 {
            // Its rows are many, and a search can make a few pivots at each of
            // thousands of decisions, too few in any check to read the clock.
            if past(deadline) {
                return Err(Stop::Exhausted);
            }
            self.pivot_to_bounds::<false, true, true>(pivots, max_pivots, deadline)
        } else if deadline.is_some() {
            self.pivot_to_bounds::<false, true, false>(pivots, max_pivots, deadline)
        } else {
            self.pivot_to_bounds::<false, false, false>(pivots, max_pivots, None)
        };
        // A pivot made a term basic: the potentials no longer apply.
        if *pivots != before {
            self.seed_pending = false;
        }
        checked
    }

    /// The pivoting of [`Tableau::check`], kept apart from the seed so that
    /// the seed's call does not take registers from its loops.
    /// With `LOG`, each pivot is recorded in `cube_pivots`, whose room
    /// `max_pivots` must not exceed.
    ///
    /// The entering column is the first of its row that can move, or with
    /// `FILL` the one the fewest rows hold, since those are the rows the pivot
    /// fills in. `FILL` can cycle, as the choice of the leaving column can,
    /// so both last a bounded number of pivots: [`BLAND_AFTER`], or with
    /// `FILL` the number of rows when that is more. After them the leaving and
    /// the entering column are the lowest-numbered that qualify, which is
    /// Bland's rule: from any basis it repeats none, and there are finitely
    /// many. So every check ends.
    #[inline(never)]
    fn pivot_to_bounds<const LOG: bool, const TIMED: bool, const FILL: bool>(
        &mut self,
        pivots: &mut u32,
        max_pivots: u32,
        deadline: Option<std::time::Instant>,
    ) -> Result<(), Stop> {
        let mut local = 0u32;
        let bland_after = if FILL {
            BLAND_AFTER.max(self.rows.len() as u32)
        } else {
            BLAND_AFTER
        };
        loop {
            let bland = local >= bland_after;
            let mut best: Option<(u32, bool, f64)> = None;
            let mut i = 0;
            while i < self.queue.len() {
                let r = self.queue[i];
                let x = self.rows.basic(r as usize) as usize;
                let c = self.cols[x];
                let v = &self.vals[x];
                let below = c.lo != NO_LO && v.cmp_int(c.lo) == Ordering::Less;
                if !below && (c.hi == NO_HI || v.cmp_int(c.hi) != Ordering::Greater) {
                    self.queued[r as usize] = false;
                    self.queue.swap_remove(i);
                    continue;
                }
                let key = if bland {
                    x as f64
                } else if below {
                    c.lo as f64 - v.to_f64()
                } else {
                    v.to_f64() - c.hi as f64
                };
                if best.is_none_or(|b| key < b.2) {
                    best = Some((r, below, key));
                }
                i += 1;
            }
            let Some((r, below, _)) = best else {
                return Ok(());
            };
            let (row_cols, row_coeffs) = (self.rows.cols(r as usize), self.rows.coeffs(r as usize));
            let mut enter: Option<(usize, u32)> = None;
            // With `FILL`: the rows that hold the entering column so far.
            let mut fewest = u32::MAX;
            for (k, &x) in row_cols.iter().enumerate() {
                let c = self.cols[x as usize];
                let v = &self.vals[x as usize];
                let free = if below == row_coeffs[k].is_positive() {
                    c.hi == NO_HI || v.cmp_int(c.hi) == Ordering::Less
                } else {
                    c.lo == NO_LO || v.cmp_int(c.lo) == Ordering::Greater
                };
                if FILL {
                    let key = if bland { 0 } else { self.rows.holders(x) };
                    let (_, e) = enter.unwrap_or((0, u32::MAX));
                    if free && (key, x) < (fewest, e) {
                        enter = Some((k, x));
                        fewest = key;
                    }
                } else if free && enter.is_none_or(|(_, e)| x < e) {
                    enter = Some((k, x));
                }
            }
            let Some((k, j)) = enter else {
                return Err(Stop::Conflict(Conflict::Row { row: r, below }));
            };
            if TIMED && local % DEADLINE_PIVOTS == DEADLINE_PIVOTS - 1 && past(deadline) {
                return Err(Stop::Exhausted);
            }
            local += 1;
            *pivots = pivots.saturating_add(1);
            if *pivots > max_pivots {
                return Err(Stop::Exhausted);
            }
            let x = self.rows.basic(r as usize) as usize;
            let target = if below {
                self.cols[x].lo
            } else {
                self.cols[x].hi
            };
            // The log has room for `max_pivots` pivots, so this never
            // grows it.
            if LOG {
                if let Some(slot) = self.cube_pivots.get_mut(*pivots as usize - 1) {
                    *slot = (r, x as u32);
                }
            }
            self.pivot::<true, TIMED>(r as usize, k, j, target, deadline)?;
        }
    }

    /// Move the basic column of row `r` to `target` by changing nonbasic
    /// column `j` (entry `k` of the row), then exchange the two. Without
    /// `MOVE` only the basis changes and every value stays as it is, which
    /// leaves the basic values inconsistent until the caller restores them.
    /// A value or a coefficient of row `r` that leaves the rational range,
    /// or a column list with no room for row `r`'s new entry, is found
    /// before the basis changes and leaves the tableau as it was, with `x`
    /// still basic in row `r`; a failure while the other rows are rewritten
    /// leaves no basis to return to, and `j` basic in row `r`.
    #[inline(always)]
    fn pivot<const MOVE: bool, const TIMED: bool>(
        &mut self,
        r: usize,
        k: usize,
        j: u32,
        target: i64,
        deadline: Option<std::time::Instant>,
    ) -> Result<(), Stop> {
        let x = self.rows.basic(r);
        let a = self.rows.coeffs(r)[k].clone();
        let theta = if MOVE {
            let target = ExactRat::from_i64(target);
            let theta = &(&target - &self.vals[x as usize]) / &a;
            let vj = &self.vals[j as usize] + &theta;
            if too_wide(&vj) || too_wide(&theta) {
                return Err(Stop::Exhausted);
            }
            self.vals[x as usize] = target;
            self.vals[j as usize] = vj;
            theta
        } else {
            ExactRat::ZERO
        };
        // `j = x / a - sum (c / a) * other`.
        let inv = &ExactRat::ONE / &a;
        let neg_inv = -&inv;
        for (i, coeff) in self.rows.coeffs_mut(r).iter_mut().enumerate() {
            *coeff = if i == k {
                inv.clone()
            } else {
                &*coeff * &neg_inv
            };
            if too_wide(coeff) {
                return Err(self.undo_pivot::<MOVE>(
                    r,
                    k,
                    j,
                    i,
                    false,
                    &a,
                    &theta,
                    Stop::Exhausted,
                ));
            }
        }
        // Sorting `j`'s list rewrites its entries' back indices, so it comes
        // before entry `k` of row `r` stops being `j`'s.
        let listed = self.rows.listed_entries(j);
        if let Err(e) = self.rows.rename(r, k, x) {
            let last = self.rows.coeffs(r).len() - 1;
            return Err(self.undo_pivot::<MOVE>(r, k, j, last, true, &a, &theta, e));
        }
        self.rows.set_basic(r, j);
        self.cols[x as usize].row = NONE;
        self.cols[j as usize].row = r as u32;
        self.copy_to_scratch(r);
        // Every other row holding `j` takes it out, in ascending order as
        // in [`Tableau::update`]; adding the pivot row never adds `j` back.
        // Rows other than `q` keep their entry positions while `q` changes.
        // The pivoting work is counted before the rows are rewritten, so
        // no count is live across the elimination loops; eliminating changes
        // neither the scratch row nor the number of rows. A failed
        // elimination ends the search before the count is read again, so
        // counting first is safe then too. An unlisted column is dense:
        // every row counts as rewritten.
        let rewritten = match listed {
            Some(n) => n,
            None => self.rows.len(),
        };
        self.pivot_work += (1 + rewritten as u64) * self.scratch_cols.len() as u64;
        // A pivot that rewrites at most one block of rows takes the plain
        // loop; the read every few pivots still bounds its time.
        if TIMED && listed.unwrap_or(self.rows.len()) > DEADLINE_ROWS {
            self.eliminate_timed::<MOVE>(r, j, listed, &theta, deadline)?;
        } else {
            match listed {
                Some(n) => {
                    for i in 0..n {
                        let (q, p) = self.rows.entry_of(j, i);
                        if q != r {
                            self.eliminate::<MOVE>(q, p, &theta)?;
                        }
                    }
                }
                None => {
                    for q in 0..self.rows.len() {
                        if let Some(p) = self.rows.position(q, j) {
                            self.eliminate::<MOVE>(q, p, &theta)?;
                        }
                    }
                }
            }
        }
        self.rows.clear_entries_of(j);
        self.enqueue(r as u32);
        Ok(())
    }

    /// The elimination of a pivot with a deadline: the rows in blocks of
    /// [`DEADLINE_ROWS`], with a clock read between blocks, so no row pays
    /// for a branch. A stop leaves the pivot half done.
    fn eliminate_timed<const MOVE: bool>(
        &mut self,
        r: usize,
        j: u32,
        listed: Option<usize>,
        theta: &ExactRat,
        deadline: Option<std::time::Instant>,
    ) -> Result<(), Stop> {
        let total = listed.unwrap_or(self.rows.len());
        let mut start = 0;
        while start < total {
            let end = (start + DEADLINE_ROWS).min(total);
            match listed {
                Some(_) => {
                    for i in start..end {
                        let (q, p) = self.rows.entry_of(j, i);
                        if q != r {
                            self.eliminate::<MOVE>(q, p, theta)?;
                        }
                    }
                }
                None => {
                    for q in start..end {
                        if let Some(p) = self.rows.position(q, j) {
                            self.eliminate::<MOVE>(q, p, theta)?;
                        }
                    }
                }
            }
            start = end;
            if start < total && past(deadline) {
                return Err(Stop::Exhausted);
            }
        }
        Ok(())
    }

    /// Undo a pivot of row `r` on entry `k`, column `j`, that failed with
    /// `e` before the basis changed: give the entry `j` back when the rename
    /// had begun (`renamed`), undo the first `last + 1` coefficients of the
    /// row, and, with `MOVE`, move the two values back by `theta`, the
    /// change the pivot made to `j`'s value. Returns `e`.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn undo_pivot<const MOVE: bool>(
        &mut self,
        r: usize,
        k: usize,
        j: u32,
        last: usize,
        renamed: bool,
        a: &ExactRat,
        theta: &ExactRat,
        e: Stop,
    ) -> Stop {
        if renamed {
            self.rows.unrename(r, k, j);
        }
        self.unscale_row(r, k, last, a);
        if MOVE {
            let x = self.rows.basic(r) as usize;
            self.vals[j as usize] = &self.vals[j as usize] - theta;
            self.vals[x] = &self.vals[x] - &(theta * a);
        }
        e
    }

    /// Undo the first `last + 1` coefficients a pivot of row `r` on entry `k`
    /// rewrote, with `a` that entry's coefficient before: each other entry
    /// was multiplied by `-1 / a`, and entry `k` became `1 / a`.
    #[cold]
    #[inline(never)]
    fn unscale_row(&mut self, r: usize, k: usize, last: usize, a: &ExactRat) {
        let neg_a = -a;
        for (i, coeff) in self.rows.coeffs_mut(r)[..=last].iter_mut().enumerate() {
            *coeff = if i == k { a.clone() } else { &*coeff * &neg_a };
        }
    }

    /// Replace entry `p` of row `q`, the entering column of a pivot that
    /// moved it by `theta`, with the scratch copy of the pivot row.
    #[inline(always)]
    fn eliminate<const MOVE: bool>(
        &mut self,
        q: usize,
        p: usize,
        theta: &ExactRat,
    ) -> Result<(), Stop> {
        let b = self.rows.swap_remove(q, p);
        if MOVE {
            let basic = self.rows.basic(q) as usize;
            let next = &self.vals[basic] + &(&b * theta);
            if too_wide(&next) {
                return Err(Stop::Exhausted);
            }
            self.vals[basic] = next;
        }
        self.add_scratch(q, &b)?;
        self.enqueue(q as u32);
        Ok(())
    }

    /// Bytes the cube test's lists hold.
    fn cube_bytes(&self) -> usize {
        self.cube_vals.capacity() * size_of::<ExactRat>()
            + self.cube_pivots.capacity() * size_of::<(u32, u32)>()
            + self.cube_set.capacity() * size_of::<bool>()
    }

    /// The bytes the cube test's first trial reserved, once; zero before it
    /// and after.
    pub(super) fn take_cube_reservation(&mut self) -> usize {
        std::mem::take(&mut self.cube_unclaimed)
    }

    /// Integer values of the terms that satisfy every asserted bound, from
    /// the cube test (Bromberger and Weidenbach): every bound of a row's
    /// slack that is not an equality is tightened by half the sum of the
    /// magnitudes of its form's coefficients, rounded up, the bounds are
    /// solved, and each term is rounded to the nearest integer. Rounding
    /// moves a form by at most that half sum, so a solution of the tightened
    /// bounds rounds to integer values within the asserted ones. (Rounding
    /// the half sum down is sound too, since the forms and bounds are
    /// integral; it has not been measured.) An equality has no room to
    /// tighten and is kept: a term it defines with a unit coefficient is set
    /// from the others after rounding ([`Tableau::settle_equalities`]), and
    /// the rounded values are checked against every bound before they are
    /// given. The trial makes at most `max_pivots` pivots, which are counted
    /// in `pivots`. Its bounds, pivots and values are undone afterwards, so
    /// the search goes on from the basis and values it had, exactly up to
    /// the order of the entries within each row. `Ok(false)`, with `out`
    /// unspecified, when the tightened bounds are infeasible or do not fit,
    /// the pivots run out, a value or a pivot row's coefficient leaves the
    /// rational range or a column list has no room before the basis
    /// changes, a value is not a small
    /// rational, or a rounded value breaks a bound. An error ends the
    /// search: a value left the rational range while a pivot rewrote the
    /// other rows, which leaves no basis to return to.
    pub(super) fn cube_values(
        &mut self,
        out: &mut Vec<i64>,
        pivots: &mut u32,
        max_pivots: u32,
        deadline: Option<std::time::Instant>,
    ) -> Result<bool, Stop> {
        // A trial starts from a checked state, with every row within bounds,
        // and copies small values only, which needs no allocation.
        let small = |v: &ExactRat| matches!(v.parts(), crate::rat::RatParts::Small(..));
        if !self.queue.is_empty() || !self.vals.iter().all(small) {
            return Ok(false);
        }
        if self.cube_vals.capacity() == 0 {
            self.cube_vals.reserve_exact(self.cols.capacity());
            let room = CUBE_PIVOTS_PER_ROW * self.queue.capacity();
            self.cube_pivots.reserve_exact(room);
            self.cube_pivots.resize(room, (0, 0));
            self.cube_set.reserve_exact(self.n_terms as usize);
            self.cube_unclaimed = self.cube_bytes();
        }
        self.cube_vals.clear();
        self.cube_vals.extend(self.vals.iter().cloned());
        let mark = self.undo.len();
        let (feasible, made) = self.cube_trial(max_pivots, deadline)?;
        let mut rounded = feasible;
        if feasible {
            let half = ExactRat::from_ratio_i128(1, 2);
            out.clear();
            for v in &self.vals[..self.n_terms as usize] {
                let Some(r) = (v + &half).floor_i64() else {
                    rounded = false;
                    break;
                };
                out.push(r);
            }
        }
        *pivots = pivots.saturating_add(made as u32);
        self.undo_to(mark);
        // Undoing each pivot in reverse returns every row to its basic
        // column; a basis fixes the coefficients of its rows.
        for i in (0..made).rev() {
            if i % DEADLINE_PIVOTS as usize == 0 && past(deadline) {
                return Err(Stop::Exhausted);
            }
            let (r, x) = self.cube_pivots[i];
            let k = self
                .rows
                .position(r as usize, x)
                .ok_or(Stop::Internal("a trial pivot's column left its row"))?;
            self.pivot::<false, false>(r as usize, k, x, 0, None)?;
        }
        for (v, saved) in self.vals.iter_mut().zip(&self.cube_vals) {
            v.clone_from(saved);
        }
        for &r in &self.queue {
            self.queued[r as usize] = false;
        }
        self.queue.clear();
        Ok(rounded && self.settle_equalities(out) && self.holds_bounds(out))
    }

    /// Restore the equalities that rounding broke where a term has
    /// coefficient 1 or -1: such a term is set from the others. Of the terms
    /// not set yet, the last in the form is chosen, since a term an equality
    /// defines, such as an `ite`, comes after the terms it is defined from.
    /// Passes repeat while one sets a term; each term is set at most once, so
    /// the passes end. Setting a term may break an equality an earlier pass
    /// restored; the next pass sees it, and the caller's check of every bound
    /// catches one left broken. `false` when a broken equality has no unset
    /// unit term or a value leaves the 64-bit range.
    fn settle_equalities(&mut self, out: &mut [i64]) -> bool {
        let n = self.n_terms as usize;
        self.cube_set.clear();
        self.cube_set.resize(n, false);
        loop {
            // Each pass goes over every form, and there can be one per term.
            if past(self.deadline) {
                return false;
            }
            let mut moved = false;
            for c in n..self.cols.len() {
                let col = self.cols[c];
                if col.lo != col.hi {
                    continue;
                }
                let form = &self.form_terms
                    [self.form_start[c - n] as usize..self.form_start[c - n + 1] as usize];
                let value = |skip: u32| {
                    form.iter()
                        .filter(|&&(y, _)| y != skip)
                        .try_fold(0i128, |acc, &(y, b)| {
                            i128::from(b)
                                .checked_mul(i128::from(out[y as usize]))?
                                .checked_add(acc)
                        })
                };
                match value(NONE) {
                    Some(v) if v == i128::from(col.lo) => continue,
                    Some(_) => {}
                    None => return false,
                }
                let set = &self.cube_set;
                let Some(&(x, a)) = form
                    .iter()
                    .rev()
                    .find(|&&(x, a)| x != 0 && a.unsigned_abs() == 1 && !set[x as usize])
                else {
                    return false;
                };
                // `a x + rest = lo` with `a` = 1 or -1 gives `x = a (lo - rest)`.
                let v = value(x)
                    .and_then(|rest| i128::from(col.lo).checked_sub(rest))
                    .map(|v| v * i128::from(a));
                let Some(v) = v.and_then(|v| i64::try_from(v).ok()) else {
                    return false;
                };
                out[x as usize] = v;
                self.cube_set[x as usize] = true;
                moved = true;
            }
            if !moved {
                return true;
            }
        }
    }

    /// Tighten the bounds of [`Tableau::cube_values`] and solve them with at
    /// most `max_pivots` pivots, logging each; whether they were solved,
    /// and the pivots made.
    fn cube_trial(
        &mut self,
        max_pivots: u32,
        deadline: Option<std::time::Instant>,
    ) -> Result<(bool, usize), Stop> {
        let n = self.n_terms as usize;
        let pos = self.head as u32;
        for c in n..self.cols.len() {
            let col = self.cols[c];
            if col.lo == col.hi {
                continue;
            }
            let sum = self
                .form((c - n) as u32)
                .iter()
                .map(|&(_, a)| a.unsigned_abs() as u128)
                .sum::<u128>();
            let Ok(d) = i64::try_from(sum.div_ceil(2)) else {
                return Ok((false, 0));
            };
            for (upper, bound) in [(true, col.hi), (false, col.lo)] {
                if bound == if upper { NO_HI } else { NO_LO } {
                    continue;
                }
                let tight = if upper {
                    bound.checked_sub(d)
                } else {
                    bound.checked_add(d)
                };
                let Some(tight) = tight.filter(|&t| t != NO_LO && t != NO_HI) else {
                    return Ok((false, 0));
                };
                match self.assert_bound(c as u32, upper, tight, NONE, pos) {
                    Ok(()) => {}
                    Err(Stop::Conflict(_) | Stop::Exhausted) => return Ok((false, 0)),
                    Err(e @ Stop::Internal(_)) => return Err(e),
                }
            }
        }
        let room = u32::try_from(self.cube_pivots.len())
            .unwrap_or(u32::MAX)
            .min(max_pivots);
        let mut count = 0u32;
        // The trial's pivots read the deadline as a check's do. The undo
        // pivots after it read it only in `count_big`, and a stop there ends
        // the search like any other.
        let result = match deadline {
            Some(_) => self.pivot_to_bounds::<true, true, false>(&mut count, room, deadline),
            None => self.pivot_to_bounds::<true, false, false>(&mut count, room, None),
        };
        let made = count as usize;
        // Past the deadline a pivot can be half done, so nothing is undone:
        // the stop ends the search.
        if matches!(result, Err(Stop::Exhausted)) && past(deadline) {
            return Err(Stop::Exhausted);
        }
        match result {
            Ok(()) => Ok((true, made)),
            Err(Stop::Conflict(_)) => Ok((false, made)),
            // The room ran out before a pivot began.
            Err(Stop::Exhausted) if count > room => Ok((false, room as usize)),
            // The last pivot failed before the basis changed, which leaves
            // its leaving column basic in its row: it was not made.
            Err(Stop::Exhausted) => match made.checked_sub(1) {
                Some(last)
                    if self.rows.basic(self.cube_pivots[last].0 as usize)
                        == self.cube_pivots[last].1 =>
                {
                    Ok((false, last))
                }
                _ => Err(Stop::Exhausted),
            },
            Err(e) => Err(e),
        }
    }

    /// Whether integer values `out` of the terms satisfy every asserted
    /// bound, each row's through its form.
    fn holds_bounds(&self, out: &[i64]) -> bool {
        let n = self.n_terms as usize;
        self.cols.iter().enumerate().all(|(c, col)| {
            let v = if c < n {
                Some(i128::from(out[c]))
            } else {
                self.form((c - n) as u32)
                    .iter()
                    .try_fold(0i128, |acc, &(x, a)| {
                        i128::from(a)
                            .checked_mul(i128::from(out[x as usize]))?
                            .checked_add(acc)
                    })
            };
            v.is_some_and(|v| {
                (col.lo == NO_LO || v >= i128::from(col.lo))
                    && (col.hi == NO_HI || v <= i128::from(col.hi))
            })
        })
    }

    /// The integer part of basic term `t`'s row and its floor: with row
    /// `t = sum a_j x_j`, the form `t - sum_{a_j integer} a_j x_j` over
    /// terms, whose value is fractional when `t`'s is, since nonbasic
    /// columns hold integers. `None` when `t` is nonbasic or the value is
    /// integral.
    pub(super) fn row_direction(&self, t: u32) -> Option<(Vec<(u32, i64)>, i64)> {
        let r = self.cols[t as usize].row;
        if r == NONE {
            return None;
        }
        let (row_cols, row_coeffs) = (self.rows.cols(r as usize), self.rows.coeffs(r as usize));
        let mut terms = vec![(t, 1i64)];
        let mut value = self.vals[t as usize].clone();
        for (k, &c) in row_cols.iter().enumerate() {
            let Some(a) = row_coeffs[k].to_i64_exact() else {
                continue;
            };
            value = &value - &(&row_coeffs[k] * &self.vals[c as usize]);
            if c < self.n_terms {
                terms.push((c, a.checked_neg()?));
            } else {
                for &(x, f) in self.form(c - self.n_terms) {
                    terms.push((x, a.checked_neg()?.checked_mul(f)?));
                }
            }
        }
        let terms = canonicalize_linear(&terms)?;
        // The branch negates its form before validating it, and `i64::MIN`
        // has no negation.
        if terms.is_empty() || value.is_integer() || terms.iter().any(|&(_, c)| c == i64::MIN) {
            return None;
        }
        Some((terms, value.floor_i64()?))
    }

    /// A split on the integer solutions of the equalities around term `t`.
    /// The equations of the columns whose bounds meet, connected to `t`
    /// through shared terms, give the forms of [`Lattice`]. When a form the
    /// equations fix is fractional they have no integer solution: with `cut`
    /// that form is the split, flagged `true`, and both of its sides fail;
    /// without it there is none. Otherwise the split is on the first free
    /// form whose parameter moves `t` and whose value is fractional, flagged
    /// `false`; when `t` is fractional one of these is. `None` also when `t`
    /// is in no equation, the system does not fit the workspace, or no form
    /// is valid as an atom. A system that fits stays reduced for
    /// [`Tableau::round_values`]. On the wide route the system leaves out the
    /// terms with one possible value ([`known_terms`]), and a split beyond the
    /// bound of an atom is written with `units`.
    pub(super) fn lattice_direction(
        &mut self,
        t: u32,
        cut: bool,
        units: Option<WideUnits<'_>>,
    ) -> Option<(Split, bool)> {
        let Self {
            n_terms,
            cols,
            vals,
            form_terms,
            form_start,
            fixed,
            built_from,
            lattice,
            lattice_ready,
            lattice_failed,
            known,
            unknown,
            deadline,
            ..
        } = self;
        let n_terms = *n_terms;
        fixed.clear();
        for (c, col) in cols.iter().enumerate().skip(1) {
            if col.lo == col.hi {
                fixed.push(c as u32);
            }
        }
        // The search reaches this check again and again with the same
        // equalities: reuse the reduced system then.
        // A system that did not fit is not built again from the same
        // equalities for a term it reached; another term's system may fit.
        if *lattice_failed && fixed == built_from && lattice.has(t) {
            return None;
        }
        let reuse = *lattice_ready && lattice.has(t) && fixed == built_from;
        if !reuse {
            *lattice_ready = false;
            *lattice_failed = true;
            built_from.clear();
            built_from.extend_from_slice(fixed);
            lattice.clear();
            // The digits of a wide constant and the powers they multiply
            // would leave the 128-bit range of the reduction. Only the
            // coefficients of an equation matter to the forms, so a term the
            // equations fix at an integer drops out as a constant does.
            if units.is_some() {
                known_terms(known, fixed, n_terms, form_terms, form_start);
            }
            let mut seeded = false;
            // Grow the component of `t` until no equation joins it.
            loop {
                if past(*deadline) {
                    return None;
                }
                let mut grew = false;
                let mut i = 0;
                while i < fixed.len() {
                    let c = fixed[i];
                    let single = [(c, 1)];
                    let mut form = column_form(c, &single, n_terms, form_terms, form_start);
                    if units.is_some() {
                        unknown.clear();
                        unknown.extend(form.iter().filter(|&&(x, _)| !known[x as usize]));
                        form = unknown;
                    }
                    let joins = form
                        .iter()
                        .any(|&(x, _)| x == t || (seeded && lattice.has(x)));
                    if joins {
                        lattice.add_equation(form).ok()?;
                        seeded = true;
                        fixed.swap_remove(i);
                        grew = true;
                    } else {
                        i += 1;
                    }
                }
                if !grew {
                    break;
                }
            }
            if !seeded {
                *lattice_failed = false;
                return None;
            }
            lattice.reduce().ok()?;
            *lattice_failed = false;
            *lattice_ready = true;
        }
        // Equalities without integer solutions are left to the other splits.
        for k in 0..lattice.rank() {
            let value = form_value(lattice.form(k), vals)?;
            if !value.is_integer() {
                if !cut {
                    return None;
                }
                return split_of(lattice.form(k), value, n_terms, units).map(|s| (s, true));
            }
        }
        for k in (lattice.rank()..lattice.len()).filter(|&k| lattice.moves(k, t)) {
            let Some(value) = form_value(lattice.form(k), vals) else {
                continue;
            };
            if value.is_integer() {
                continue;
            }
            if let Some(split) = split_of(lattice.form(k), value, n_terms, units) {
                return Some((split, false));
            }
        }
        None
    }

    /// Integer values of the terms that satisfy every asserted bound, from
    /// rounding the current values: the unknowns of the system of the last
    /// [`Tableau::lattice_direction`] through its parameters, so that they
    /// still satisfy its equations, and every other term to the nearest
    /// integer. A bound that rounding breaks is repaired, up to
    /// [`REPAIR_PASSES`] passes over the bounds, by moving the term outside
    /// the system or the free direction of the system that changes its form
    /// most per step. `false`, with `out`
    /// unspecified, when the system was not reduced, a fixed form is
    /// fractional, a value leaves the 64-bit range or a bound stays broken.
    pub(super) fn round_values(&mut self, out: &mut Vec<i64>) -> bool {
        if !self.lattice_ready {
            return false;
        }
        let half = ExactRat::from_ratio_i128(1, 2);
        out.clear();
        for v in &self.vals[..self.n_terms as usize] {
            let Some(r) = (v + &half).floor_i64() else {
                return false;
            };
            out.push(r);
        }
        let lattice = &self.lattice;
        // Rounding moves parameter `k` by `-frac` when its fractional part
        // `frac` is below a half and by `1 - frac` otherwise. The fractional
        // part of `sum c x` is that of `sum c frac(x)` for integer `c`, which
        // stays small where the values and the forms are large.
        self.fracs.clear();
        for v in &self.vals[..self.n_terms as usize] {
            let Some(f) = v.floor_i64() else {
                return false;
            };
            self.fracs.push(v - &ExactRat::from_i64(f));
        }
        self.shifts.clear();
        for k in 0..lattice.len() {
            let mut sum = ExactRat::ZERO;
            for (x, c) in lattice.form(k) {
                sum = &sum + &(&ExactRat::from_i128(c) * &self.fracs[x as usize]);
            }
            let Some(f) = sum.floor_i64() else {
                return false;
            };
            let frac = &sum - &ExactRat::from_i64(f);
            if k < lattice.rank() && !frac.is_zero() {
                return false;
            }
            self.shifts.push(if frac < half {
                &ExactRat::ZERO - &frac
            } else {
                &ExactRat::ONE - &frac
            });
        }
        // `x = U y`, so the unknowns move by `U` times the parameter shifts
        // and stay solutions of the equations.
        for i in 0..lattice.len() {
            let t = lattice.term(i) as usize;
            let mut x = self.vals[t].clone();
            for (k, shift) in self.shifts.iter().enumerate() {
                let u = lattice.transform(i, k);
                if u != 0 && !shift.is_zero() {
                    x = &x + &(&ExactRat::from_i128(u) * shift);
                }
            }
            let Some(x) = x.to_i64_exact() else {
                return false;
            };
            out[t] = x;
        }
        // Every bound holds at the rounded values, once terms outside the
        // system have moved to repair the bounds that rounding broke.
        let n = self.n_terms as usize;
        let mut repairs = 0;
        for pass in 0..=REPAIR_PASSES {
            let mut broken = false;
            for (c, col) in self.cols.iter().enumerate().skip(1) {
                if col.lo == NO_LO && col.hi == NO_HI {
                    continue;
                }
                let single = [(c as u32, 1i64)];
                let form = if c < n {
                    &single[..]
                } else {
                    let s = c - n;
                    &self.form_terms[self.form_start[s] as usize..self.form_start[s + 1] as usize]
                };
                let mut value = 0i128;
                for &(x, k) in form {
                    match i128::from(k)
                        .checked_mul(i128::from(out[x as usize]))
                        .and_then(|p| p.checked_add(value))
                    {
                        Some(v) => value = v,
                        None => return false,
                    }
                }
                let (lo, hi) = (i128::from(col.lo), i128::from(col.hi));
                if (lo..=hi).contains(&value) {
                    continue;
                }
                broken = true;
                if pass == REPAIR_PASSES {
                    return false;
                }
                repairs += 1;
                if repairs % DEADLINE_BROKEN == 0 && past(self.deadline) {
                    return false;
                }
                // Move the outside term or the free direction of the system
                // that changes the form most per step, by the fewest steps
                // that bring the form within its bounds; a free direction
                // keeps the equations.
                let mut best = (0i128, Repair::None);
                for &(x, k) in form {
                    if !lattice.has(x) && i128::from(k).abs() > best.0.abs() {
                        best = (i128::from(k), Repair::Term(x));
                    }
                }
                for dir in lattice.rank()..lattice.len() {
                    let mut effect = 0i128;
                    for &(x, k) in form {
                        let Some(i) = lattice.position(x) else {
                            continue;
                        };
                        match i128::from(k)
                            .checked_mul(lattice.transform(i, dir))
                            .and_then(|p| p.checked_add(effect))
                        {
                            Some(e) => effect = e,
                            None => return false,
                        }
                    }
                    if effect.checked_abs().is_some_and(|e| e > best.0.abs()) {
                        best = (effect, Repair::Direction(dir));
                    }
                }
                let (effect, repair) = best;
                let gap = if value > hi { value - hi } else { lo - value };
                let Some(a) = effect.checked_abs().filter(|&a| a > 0) else {
                    return false;
                };
                let steps = gap / a + i128::from(gap % a != 0);
                let steps = if (value < lo) == (effect > 0) {
                    steps
                } else {
                    -steps
                };
                let shift = |out: &mut Vec<i64>, x: u32, by: i128| {
                    let moved = steps
                        .checked_mul(by)
                        .and_then(|d| d.checked_add(i128::from(out[x as usize])))
                        .and_then(|v| i64::try_from(v).ok());
                    moved.map(|v| out[x as usize] = v).is_some()
                };
                let moved = match repair {
                    Repair::None => false,
                    Repair::Term(x) => shift(out, x, 1),
                    Repair::Direction(dir) => (0..lattice.len())
                        .all(|i| shift(out, lattice.term(i), lattice.transform(i, dir))),
                };
                if !moved {
                    return false;
                }
            }
            if !broken {
                return true;
            }
        }
        false
    }

    /// The current value of term `t`.
    pub(super) fn value(&self, t: u32) -> &ExactRat {
        &self.vals[t as usize]
    }

    /// The Farkas terms refuting `conflict`, adding the literal reasons of
    /// its bounds to `lits` and the congruence-closure steps to `steps`.
    pub(super) fn explain(
        &self,
        conflict: Conflict,
        lits: &mut BTreeSet<Lit>,
        steps: &mut BTreeSet<u32>,
    ) -> Vec<FarkasTerm> {
        let mut out = Vec::new();
        let mut add = |col: u32, upper: bool, value: i64, why: u32, multiplier: ExactRat| {
            if why & CONGRUENCE != 0 {
                steps.insert(why & !CONGRUENCE);
            } else {
                lits.insert(why);
            }
            let sign = if upper { 1 } else { -1 };
            let terms = if col < self.n_terms {
                vec![(col, sign)]
            } else {
                self.form(col - self.n_terms)
                    .iter()
                    .map(|&(t, c)| (t, sign * c))
                    .collect()
            };
            out.push(FarkasTerm {
                terms,
                bound: sign * value,
                multiplier,
            });
        };
        match conflict {
            Conflict::Constant { lit, value } => {
                lits.insert(lit);
                out.push(FarkasTerm {
                    terms: Vec::new(),
                    bound: value,
                    multiplier: ExactRat::ONE,
                });
            }
            Conflict::Bound {
                col,
                upper,
                value,
                why,
            } => {
                let c = self.cols[col as usize];
                add(col, upper, value, why, ExactRat::ONE);
                if upper {
                    add(col, false, c.lo, c.lo_why, ExactRat::ONE);
                } else {
                    add(col, true, c.hi, c.hi_why, ExactRat::ONE);
                }
            }
            Conflict::Row { row, below } => {
                let (basic, row_cols, row_coeffs) = (
                    self.rows.basic(row as usize),
                    self.rows.cols(row as usize),
                    self.rows.coeffs(row as usize),
                );
                let bound = |x: u32, upper: bool| {
                    let c = self.cols[x as usize];
                    if upper {
                        (c.hi, c.hi_why)
                    } else {
                        (c.lo, c.lo_why)
                    }
                };
                let (v, why) = bound(basic, !below);
                add(basic, !below, v, why, ExactRat::ONE);
                for (k, &x) in row_cols.iter().enumerate() {
                    let a = &row_coeffs[k];
                    let upper = below == a.is_positive();
                    let (v, why) = bound(x, upper);
                    let mult = if a.is_negative() { -a } else { a.clone() };
                    add(x, upper, v, why, mult);
                }
            }
            Conflict::Cycle | Conflict::RepairCycle => {
                let cycle = match conflict {
                    Conflict::RepairCycle => &self.repair.cycle[..],
                    _ => self.potentials.as_ref().map_or(&[][..], Potentials::cycle),
                };
                for &side in cycle {
                    let (col, upper) = (side >> 1, side & 1 == 1);
                    let c = self.cols[col as usize];
                    let (v, why) = if upper {
                        (c.hi, c.hi_why)
                    } else {
                        (c.lo, c.lo_why)
                    };
                    add(col, upper, v, why, ExactRat::ONE);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
