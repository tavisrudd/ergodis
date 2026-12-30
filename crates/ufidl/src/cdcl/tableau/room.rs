//! The room a tableau reserves for rows, and its replacement by a tableau
//! with more when a search fills it.
//!
//! A pivot never allocates: with its pool full it stops as
//! [`super::Stop::Exhausted`], possibly half done. The search then replaces the
//! tableau, outside every pivot, with one of twice the room built from the
//! same atoms. Nothing outside a tableau refers to its rows, columns or
//! basis: the trail and the clauses hold literals, a bound's reason is a
//! literal or a congruence step, and a recorded lemma holds terms. A new
//! tableau with no bounds, given the whole trail again, therefore stands for
//! the same constraints. Only the basis and the values differ, which choose
//! the path of the search and never an answer.

use super::super::lattice::{Lattice, MAX_UNKNOWNS};
use super::repair::RepairLists;
use super::rows::Rows;
use super::{AtomTable, Column, LitBound, Potentials, Tableau, Unbuilt, Undo};
use crate::rat::ExactRat;

/// Rows that search-time atoms and congruence equalities may add, per
/// input term and at least.
const EXTRA_ROWS_PER_TERM: usize = 8;
const MIN_EXTRA_ROWS: usize = 4096;
/// Row entries reserved per entry of the input rows, and at least: fill-in
/// grows rows from their two input entries. The pool is never larger than
/// the worst case, every nonbasic column in every row.
const SLOTS_PER_INPUT_ENTRY: usize = 16;
const MIN_SLOTS: usize = 1 << 20;
/// The most row entries: a pool indexes its slots with 32 bits, and the
/// column lists hold twice as many.
const MAX_SLOTS: usize = 1 << 30;

/// Row entries that pivots may rewrite for each entry of room, for a tableau
/// that has grown to grow again when it is full. The rows of the problem itself,
/// such as a long chain, fill the room as their bounds are first asserted, after
/// few rewrites, and more room lets the search go on. A long search fills it in
/// slowly by going over the same rows, and would fill the next one so too.
const REWRITES_PER_ENTRY: u64 = 16;

/// Room for rows and their entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Room {
    /// Rows beyond the input's.
    pub(super) extra_rows: usize,
    /// Rows in all.
    pub(super) rows: usize,
    /// Row entries.
    pub(super) slots: usize,
}

impl Room {
    /// The room for `forms` input rows of `entries` entries over `n_terms`
    /// terms, after `doublings` of the reserves a search can use up. `None`
    /// when a size passes what a pool can index.
    pub(super) fn new(
        n_terms: usize,
        forms: usize,
        entries: usize,
        doublings: u32,
    ) -> Option<Self> {
        let double = |n: usize| n.checked_mul(1usize.checked_shl(doublings)?);
        let extra_rows = double(MIN_EXTRA_ROWS.max(EXTRA_ROWS_PER_TERM * n_terms))?;
        let rows = forms.checked_add(extra_rows)?;
        let reserve = double(first_slots(entries))?;
        let slots = rows.checked_mul(n_terms)?.min(reserve);
        (slots <= MAX_SLOTS || doublings == 0).then_some(Self {
            extra_rows,
            rows,
            slots,
        })
    }
}

/// What a tableau reserves, in entries of its tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Sizes {
    pub(super) terms: usize,
    pub(super) cols: usize,
    pub(super) rows: usize,
    /// Row entries.
    pub(super) slots: usize,
    pub(super) lits: usize,
    pub(super) undo: usize,
    pub(super) form_terms: usize,
    /// Nodes and edges of the potentials.
    pub(super) seed: (usize, usize),
    /// Whether it has the lists of [`Tableau::repair`].
    pub(super) repair: bool,
    /// Whether [`Tableau::prepare_wide`] adds its lists.
    pub(super) wide: bool,
}

impl Sizes {
    /// The bytes of all tables, with the most that a seed and one
    /// [`Tableau::move_apart`] with its list of pairs hold. The search is
    /// charged for them before they are allocated.
    pub(super) fn bytes(&self) -> usize {
        let rat = size_of::<ExactRat>();
        let form_term = size_of::<(u32, i64)>();
        Rows::bytes_for(self.rows, self.slots, self.cols)
            + self.cols * (size_of::<Column>() + rat + 3 * size_of::<u32>())
            + self.rows * (size_of::<u32>() + size_of::<bool>())
            + (self.rows + 1) * 2 * size_of::<u32>()
            + self.terms * (size_of::<u32>() + 2 * rat)
            + MAX_UNKNOWNS * rat
            + self.lits * size_of::<LitBound>()
            + self.undo * size_of::<Undo>()
            + self.form_terms * form_term
            + match self.seed {
                (0, 0) => 0,
                (nodes, edges) => Potentials::bytes_for(nodes, edges),
            }
            + usize::from(self.repair) * RepairLists::bytes_for(self.terms, self.rows)
            + Lattice::reserved_bytes(self.terms)
            + usize::from(self.wide) * self.terms * (size_of::<bool>() + form_term)
            + self.apart_bytes()
    }

    /// The most bytes one [`Tableau::move_apart`] and its list of pairs hold.
    pub(super) fn apart_bytes(&self) -> usize {
        // Each term: two list starts and their copies, and its value.
        let term = 4 * size_of::<u32>() + size_of::<i64>();
        // Each pair, at most one per variable: the pair, an entry with each
        // of its terms, and a value taken by a neighbour.
        let pair = size_of::<(u32, u32)>() + 2 * size_of::<u32>() + size_of::<i128>();
        (self.terms + 1) * term
            + self.cols * size_of::<i128>()
            + self.form_terms * size_of::<(u32, i64)>()
            + self.lits / 2 * pair
    }
}

/// The row entries reserved for `entries` input entries before any doubling.
fn first_slots(entries: usize) -> usize {
    #[cfg(test)]
    if let Some(spare) = small::SPARE.get() {
        return entries + spare;
    }
    MIN_SLOTS.max(SLOTS_PER_INPUT_ENTRY * entries)
}

#[cfg(test)]
mod small;

impl Tableau {
    /// Whether the rows, their entries, the column lists or the forms have
    /// been refused room, and more is worth its cost: always the first time,
    /// and then while the room filled within [`REWRITES_PER_ENTRY`]. A cube
    /// test can go on after a refusal, so a later stop for another reason can
    /// find this set; growing then costs a new tableau, in which that stop
    /// comes back.
    pub(in super::super) fn can_grow(&self) -> bool {
        let rewritten = self.pivot_work - self.work_before;
        let quickly = rewritten <= REWRITES_PER_ENTRY * self.rows.slots() as u64;
        #[cfg(test)]
        let quickly = quickly || small::SPARE.get().is_some();
        (self.no_room || self.rows.refused()) && (self.doublings == 0 || quickly)
    }

    /// Replace the tableau by one with twice the room for the atoms of
    /// `table`, with no bound asserted: the caller asserts the whole trail
    /// again. Its pivots enter the columns that fill in least. `admit` is asked
    /// for the bytes of the new tableau before it is allocated. An error ends
    /// the search, since the rows are gone.
    #[cold]
    #[inline(never)]
    pub(in super::super) fn grow(
        &mut self,
        table: &AtomTable,
        admit: impl FnOnce(usize) -> bool,
    ) -> Result<(), Unbuilt> {
        // The old pools go before the new ones are reserved.
        self.rows = Rows::with_capacity(0, 0, 0, 0).ok_or(Unbuilt::Memory)?;
        let mut next = Self::build(
            self.n_terms as usize,
            table,
            self.deadline,
            self.doublings + 1,
            self.known.capacity() > 0,
            admit,
        )?;
        next.pivot_work = self.pivot_work;
        next.work_before = self.pivot_work;
        next.big_room = self.big_room;
        *self = next;
        #[cfg(test)]
        small::GROWN.set(small::GROWN.get() + 1);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
