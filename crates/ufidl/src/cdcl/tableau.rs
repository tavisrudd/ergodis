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

use super::{AtomTable, Lit};
use crate::contract::{canonicalize_linear, gcd_tighten_linear, Atom, FarkasTerm};
use crate::rat::ExactRat;
use crate::simplex::MAX_RAT_BITS;
use rows::Rows;
use std::cmp::Ordering;
use std::collections::BTreeSet;

mod rows;

const NONE: u32 = u32::MAX;
/// Flag of a bound reason that is congruence-closure step `why & !CONGRUENCE`
/// rather than a literal.
const CONGRUENCE: u32 = 1 << 31;
const NO_LO: i64 = i64::MIN;
const NO_HI: i64 = i64::MAX;
/// Pivots in one check before both pivot choices follow Bland's rule.
const BLAND_AFTER: u32 = 128;
/// Rows that search-time atoms and congruence equalities may add, per
/// input term and at least.
const EXTRA_ROWS_PER_TERM: usize = 8;
const MIN_EXTRA_ROWS: usize = 4096;
/// Row entries reserved per entry of the input rows, and at least: fill-in
/// grows rows from their two input entries. The pool is never larger than
/// the worst case, every nonbasic column in every row.
const SLOTS_PER_INPUT_ENTRY: usize = 16;
const MIN_SLOTS: usize = 1 << 20;
/// Form terms reserved per row a search may add.
const FORM_TERMS_PER_EXTRA_ROW: usize = 4;
/// Atoms that integer splits and case splits may add before the literal
/// tables grow.
const EXTRA_ATOMS: usize = 1 << 16;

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
}

/// Why sync or check stopped.
#[derive(Debug)]
pub(super) enum Stop {
    Conflict(Conflict),
    /// A reserved capacity, the pivot budget or the rational bit width
    /// was exhausted.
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

impl Tableau {
    /// Build the tableau for every atom of `table`, reserving room for
    /// atoms and rows that search adds later.
    pub(super) fn new(n_terms: usize, table: &AtomTable) -> Result<Self, Stop> {
        let mut forms = BTreeSet::new();
        for atom in table.atoms.iter().flatten() {
            let (form, _) = atom_bounds(atom).ok_or(Stop::Exhausted)?;
            if form.len() > 1 {
                forms.insert(form);
            }
        }
        let extra_rows = MIN_EXTRA_ROWS.max(EXTRA_ROWS_PER_TERM * n_terms);
        let max_rows = forms.len() + extra_rows;
        let input_terms: usize = forms.iter().map(Vec::len).sum();
        let slots = (max_rows * n_terms).min(MIN_SLOTS.max(SLOTS_PER_INPUT_ENTRY * input_terms));
        let max_form_terms = input_terms + FORM_TERMS_PER_EXTRA_ROW * extra_rows;
        let max_cols = n_terms + max_rows;
        let max_lits = 2 * (table.num_vars() + EXTRA_ATOMS);
        if max_lits >= CONGRUENCE as usize {
            return Err(Stop::Exhausted);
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
        let mut tableau = Self {
            n_terms: n_terms as u32,
            cols,
            vals,
            rows: Rows::with_capacity(max_rows, slots, n_terms as u32, max_cols),
            lit_bounds: Vec::with_capacity(max_lits),
            undo: Vec::with_capacity(max_lits + 2 * n_terms),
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
        };
        tableau.form_start.push(0);
        tableau.register(table)?;
        Ok(tableau)
    }

    /// Map the literals of atoms interned since the last call to bounds.
    pub(super) fn register(&mut self, table: &AtomTable) -> Result<(), Stop> {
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
            let Some(atom) = table.atom(var) else {
                self.lit_bounds.extend([NO_BOUND; 2]);
                continue;
            };
            let (form, sides) = atom_bounds(atom).ok_or(Stop::Exhausted)?;
            let col = if form.is_empty() {
                NONE
            } else {
                self.column(&form)?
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
        if let [(term, _)] = form {
            return Ok(*term);
        }
        let at = match self
            .form_order
            .binary_search_by(|&s| self.form(s).cmp(form))
        {
            Ok(i) => return Ok(self.n_terms + self.form_order[i]),
            Err(i) => i,
        };
        if !self.rows.can_add() || self.form_terms.len() + form.len() > self.form_terms.capacity() {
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
        self.form_order.insert(at, col - self.n_terms);
        Ok(col)
    }

    /// Normalized form of slack `s`.
    fn form(&self, s: u32) -> &[(u32, i64)] {
        let (a, b) = (self.form_start[s as usize], self.form_start[s as usize + 1]);
        &self.form_terms[a as usize..b as usize]
    }

    /// Bytes reserved for the tableau.
    pub(super) fn reserved_bytes(&self) -> usize {
        self.rows.reserved_bytes()
            + self.cols.capacity() * (size_of::<Column>() + size_of::<ExactRat>())
            + self.slot.capacity() * size_of::<u32>()
            + self.queue.capacity() * (size_of::<u32>() + size_of::<bool>())
            + self.scratch_cols.capacity() * (size_of::<u32>() + size_of::<ExactRat>())
            + self.lit_bounds.capacity() * size_of::<LitBound>()
            + self.undo.capacity() * size_of::<Undo>()
            + self.form_terms.capacity() * size_of::<(u32, i64)>()
            + self.form_start.capacity() * 2 * size_of::<u32>()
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
        let mut wide = false;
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
                wide |= too_wide(&sum);
                coeffs[k as usize] = sum;
            } else {
                wide |= too_wide(&add);
                self.slot[c as usize] = self.rows.cols(r).len() as u32;
                self.rows.push(r, c, add)?;
            }
        }
        for &c in self.rows.cols(r) {
            self.slot[c as usize] = NONE;
        }
        if wide {
            return Err(Stop::Exhausted);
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

    /// Move nonbasic column `col` to `v`, updating every basic column.
    fn update(&mut self, col: u32, v: i64) -> Result<(), Stop> {
        let target = ExactRat::from_i64(v);
        let delta = &target - &self.vals[col as usize];
        self.vals[col as usize] = target;
        // Ascending rows enqueue in the order a scan over all rows would.
        if let Some(n) = self.rows.listed_entries(col) {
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
        if too_wide(&next) {
            return Err(Stop::Exhausted);
        }
        self.vals[b] = next;
        self.enqueue(r as u32);
        Ok(())
    }

    /// Pivot until every basic column is within its bounds or a row proves
    /// the bounds infeasible. Counts pivots in `pivots` against `max_pivots`.
    pub(super) fn check(&mut self, pivots: &mut u32, max_pivots: u32) -> Result<(), Stop> {
        let mut local = 0u32;
        loop {
            let bland = local >= BLAND_AFTER;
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
            for (k, &x) in row_cols.iter().enumerate() {
                let c = self.cols[x as usize];
                let v = &self.vals[x as usize];
                let free = if below == row_coeffs[k].is_positive() {
                    c.hi == NO_HI || v.cmp_int(c.hi) == Ordering::Less
                } else {
                    c.lo == NO_LO || v.cmp_int(c.lo) == Ordering::Greater
                };
                if free && enter.is_none_or(|(_, e)| x < e) {
                    enter = Some((k, x));
                }
            }
            let Some((k, j)) = enter else {
                return Err(Stop::Conflict(Conflict::Row { row: r, below }));
            };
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
            self.pivot(r as usize, k, j, target)?;
        }
    }

    /// Move the basic column of row `r` to `target` by changing nonbasic
    /// column `j` (entry `k` of the row), then exchange the two.
    fn pivot(&mut self, r: usize, k: usize, j: u32, target: i64) -> Result<(), Stop> {
        let x = self.rows.basic(r);
        let a = self.rows.coeffs(r)[k].clone();
        let target = ExactRat::from_i64(target);
        let theta = &(&target - &self.vals[x as usize]) / &a;
        self.vals[x as usize] = target;
        let vj = &self.vals[j as usize] + &theta;
        if too_wide(&vj) || too_wide(&theta) {
            return Err(Stop::Exhausted);
        }
        self.vals[j as usize] = vj;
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
                return Err(Stop::Exhausted);
            }
        }
        // Sorting `j`'s list rewrites its entries' back indices, so it comes
        // before entry `k` of row `r` stops being `j`'s.
        let listed = self.rows.listed_entries(j);
        self.rows.rename(r, k, x)?;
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
        match listed {
            Some(n) => {
                for i in 0..n {
                    let (q, p) = self.rows.entry_of(j, i);
                    if q != r {
                        self.eliminate(q, p, &theta)?;
                    }
                }
            }
            None => {
                for q in 0..self.rows.len() {
                    if let Some(p) = self.rows.position(q, j) {
                        self.eliminate(q, p, &theta)?;
                    }
                }
            }
        }
        self.rows.clear_entries_of(j);
        self.enqueue(r as u32);
        Ok(())
    }

    /// Replace entry `p` of row `q`, the entering column of a pivot that
    /// moved it by `theta`, with the scratch copy of the pivot row.
    #[inline(always)]
    fn eliminate(&mut self, q: usize, p: usize, theta: &ExactRat) -> Result<(), Stop> {
        let b = self.rows.swap_remove(q, p);
        let basic = self.rows.basic(q) as usize;
        let next = &self.vals[basic] + &(&b * theta);
        if too_wide(&next) {
            return Err(Stop::Exhausted);
        }
        self.vals[basic] = next;
        self.add_scratch(q, &b)?;
        self.enqueue(q as u32);
        Ok(())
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
        }
        out
    }
}

#[cfg(test)]
mod tests;
