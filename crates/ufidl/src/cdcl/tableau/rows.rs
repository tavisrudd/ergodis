//! Sparse tableau rows and, for each column, the row entries it has.
//!
//! Rows and column lists each live in one presized [`slots::Pool`], so no
//! row or list operation allocates; their sizes are fixed when the tableau
//! is built, and running out of room is [`Stop::Exhausted`]. A row entry
//! records its index in its column's list, and a list entry records its
//! row and its position there, so either side finds the other directly.
//! Every change to a row's columns keeps both exact, except where a method
//! says the caller maintains the lists.

use super::{Stop, NONE};
use crate::rat::ExactRat;
use slots::{Entries, Pool};

mod slots;

/// A listed column holding more than `rows >> DENSE_SHIFT` entries drops
/// its list; a scan finding at most `rows >> SPARSE_SHIFT` gives it back.
/// The gap keeps a column from switching back and forth.
const DENSE_SHIFT: u32 = 2;
const SPARSE_SHIFT: u32 = 4;

/// Columns, coefficients and list indices of row entries, in slot order.
struct RowEntries {
    cols: Vec<u32>,
    coeffs: Vec<ExactRat>,
    /// Index of each entry in its column's list.
    list_at: Vec<u32>,
}

impl Entries for RowEntries {
    fn capacity(&self) -> usize {
        self.cols.capacity()
    }
    fn len(&self) -> usize {
        self.cols.len()
    }
    fn extend_free(&mut self, n: usize) {
        for _ in 0..n {
            self.cols.push(NONE);
            self.coeffs.push(ExactRat::ZERO);
            self.list_at.push(NONE);
        }
    }
    fn truncate(&mut self, n: usize) {
        self.cols.truncate(n);
        self.coeffs.truncate(n);
        self.list_at.truncate(n);
    }
    fn move_slot(&mut self, from: usize, to: usize) {
        self.cols[to] = self.cols[from];
        self.list_at[to] = self.list_at[from];
        self.coeffs.swap(to, from);
    }
}

/// Entry `k` of row `row`, in the list of that entry's column.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ListEntry {
    row: u32,
    k: u32,
}
const _: () = assert!(size_of::<ListEntry>() == 8 && align_of::<ListEntry>() == 4);

/// Rows `basic = sum coeffs[k] * cols[k]` over nonbasic columns.
pub(super) struct Rows {
    rows: Pool<RowEntries>,
    basic: Vec<u32>,
    /// List `c` holds the entries of column `c`, unordered, while column
    /// `c` is listed.
    lists: Pool<Vec<ListEntry>>,
    /// Whether each column keeps its list. A column whose list grows past
    /// a share of the rows drops it, since a scan over the rows then finds
    /// its entries for little more than the list costs to keep; it gets the
    /// list back when a scan finds it sparse or it leaves every row.
    listed: Vec<bool>,
}

/// An empty vector with room for `n` elements, or `None` when the system
/// refuses the memory.
fn reserved<T>(n: usize) -> Option<Vec<T>> {
    let mut vec = Vec::new();
    vec.try_reserve_exact(n).ok()?;
    Some(vec)
}

impl Rows {
    /// Room for `max_rows` rows and `slots` entries in all, with at most
    /// `max_len` entries in a row, over at most `max_cols` columns; `None`
    /// when the system refuses the memory for the entries.
    pub(super) fn with_capacity(
        max_rows: usize,
        slots: usize,
        max_len: u32,
        max_cols: usize,
    ) -> Option<Self> {
        let entries = RowEntries {
            cols: reserved(slots)?,
            coeffs: reserved(slots)?,
            list_at: reserved(slots)?,
        };
        // Lists hold one entry per row entry; twice the room leaves space
        // for growth between compactions, which trim the lists.
        let lists = reserved(2 * slots)?;
        Some(Self {
            rows: Pool::new(max_rows, entries, max_len, false),
            basic: Vec::with_capacity(max_rows),
            lists: Pool::new(max_cols, lists, max_rows as u32, true),
            listed: Vec::with_capacity(max_cols),
        })
    }

    /// Whether `count` entries make a column dense among the current rows.
    #[inline(always)]
    fn dense(&self, count: u32) -> bool {
        count as usize > self.rows.len() >> DENSE_SHIFT
    }

    /// The rows holding column `col`, or `u32::MAX` for an unlisted column,
    /// which many rows hold.
    #[inline(always)]
    pub(super) fn holders(&self, col: u32) -> u32 {
        let c = col as usize;
        if self.listed[c] {
            self.lists.span(c).len
        } else {
            u32::MAX
        }
    }

    /// Whether a row, an entry or a column list did not fit.
    pub(super) fn refused(&self) -> bool {
        self.rows.refused || self.lists.refused
    }

    /// Bytes [`Rows::with_capacity`] reserves for rows, entries and column
    /// lists.
    pub(super) fn bytes_for(max_rows: usize, slots: usize, max_cols: usize) -> usize {
        Pool::<RowEntries>::bytes_for(max_rows)
            + Pool::<Vec<ListEntry>>::bytes_for(max_cols)
            + max_rows * size_of::<u32>()
            + slots * (2 * size_of::<u32>() + size_of::<ExactRat>())
            + 2 * slots * size_of::<ListEntry>()
            + max_cols * size_of::<bool>()
    }

    /// Row entries reserved.
    pub(super) fn slots(&self) -> usize {
        self.rows.entries.cols.capacity()
    }

    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn basic(&self, r: usize) -> u32 {
        self.basic[r]
    }

    pub(super) fn set_basic(&mut self, r: usize, basic: u32) {
        self.basic[r] = basic;
    }

    pub(super) fn cols(&self, r: usize) -> &[u32] {
        let s = self.rows.span(r);
        &self.rows.entries.cols[s.start as usize..(s.start + s.len) as usize]
    }

    pub(super) fn coeffs(&self, r: usize) -> &[ExactRat] {
        let s = self.rows.span(r);
        &self.rows.entries.coeffs[s.start as usize..(s.start + s.len) as usize]
    }

    /// The coefficients of row `r`, mutable.
    pub(super) fn coeffs_mut(&mut self, r: usize) -> &mut [ExactRat] {
        let s = self.rows.span(r);
        &mut self.rows.entries.coeffs[s.start as usize..(s.start + s.len) as usize]
    }

    /// Whether a new row fits.
    pub(super) fn can_add(&self) -> bool {
        self.rows.can_add()
    }

    /// Add an empty row with basic column `basic` and room for `cap` entries.
    pub(super) fn add(&mut self, basic: u32, cap: u32) -> Result<usize, Stop> {
        let r = self.rows.add(cap)?;
        self.basic.push(basic);
        Ok(r)
    }

    /// Make room in row `r` for `extra` more entries, up to the row's
    /// maximum length.
    pub(super) fn reserve(&mut self, r: usize, extra: u32) -> Result<(), Stop> {
        self.rows.reserve(r, extra)
    }

    /// Append an entry to row `r`, which [`Rows::reserve`] made room for.
    ///
    /// # Panics
    ///
    /// On an entry beyond the row's reserved slots, which would otherwise
    /// overwrite the next row.
    pub(super) fn push(&mut self, r: usize, col: u32, coeff: ExactRat) -> Result<(), Stop> {
        let s = self.rows.span(r);
        assert!(s.len < s.cap, "row entry beyond its reserved slots");
        let at = (s.start + s.len) as usize;
        self.rows.set_len(r, s.len + 1);
        self.rows.entries.coeffs[at] = coeff;
        self.set_col(r, s.len as usize, col)
    }

    /// Give entry `k` of row `r` back its column `old` after a failed
    /// [`Rows::rename`], whose list entry still points at it.
    pub(super) fn unrename(&mut self, r: usize, k: usize, old: u32) {
        let at = self.rows.span(r).start as usize + k;
        self.rows.entries.cols[at] = old;
    }

    /// Give entry `k` of row `r` the column `col`, leaving the old column's
    /// list to the caller. Inlined into the pivot of each simplex step.
    #[inline(always)]
    pub(super) fn rename(&mut self, r: usize, k: usize, col: u32) -> Result<(), Stop> {
        self.set_col(r, k, col)
    }

    /// Remove entry `k` of row `r`, moving the last entry into its place,
    /// and leave the column's list to the caller.
    pub(super) fn swap_remove(&mut self, r: usize, k: usize) -> ExactRat {
        let s = self.rows.span(r);
        self.rows.set_len(r, s.len - 1);
        let last = (s.len - 1) as usize;
        self.move_entry(r, last, k);
        let at = s.start as usize + last;
        std::mem::replace(&mut self.rows.entries.coeffs[at], ExactRat::ZERO)
    }

    /// Drop the zero coefficients of row `r`.
    pub(super) fn drop_zeros(&mut self, r: usize) {
        let s = self.rows.span(r);
        let mut kept = 0;
        for i in 0..s.len as usize {
            let at = s.start as usize + i;
            if self.rows.entries.coeffs[at].is_zero() {
                let (col, list_at) = (self.rows.entries.cols[at], self.rows.entries.list_at[at]);
                self.entry_removed(col, list_at as usize);
            } else {
                if kept != i {
                    self.move_entry(r, i, kept);
                }
                kept += 1;
            }
        }
        self.rows.set_len(r, kept as u32);
    }

    /// Sort a listed column `col`'s list by row and return its length, or
    /// `None` for an unlisted column, whose entries a scan finds.
    pub(super) fn listed_entries(&mut self, col: u32) -> Option<usize> {
        let c = col as usize;
        if c >= self.lists.len() {
            return Some(0);
        }
        if !self.listed[c] {
            return None;
        }
        let s = self.lists.span(c);
        let list = &mut self.lists.entries[s.start as usize..(s.start + s.len) as usize];
        list.sort_unstable_by_key(|e| e.row);
        for (i, e) in list.iter().enumerate() {
            let at = self.rows.span(e.row as usize).start + e.k;
            self.rows.entries.list_at[at as usize] = i as u32;
        }
        Some(s.len as usize)
    }

    /// Entry of column `col` in row `r`.
    pub(super) fn position(&self, r: usize, col: u32) -> Option<usize> {
        self.cols(r).iter().position(|&c| c == col)
    }

    /// Record that a scan found unlisted column `col` in `n` rows, giving
    /// the column its list back when that makes it sparse.
    pub(super) fn scanned(&mut self, col: u32, n: u32) -> Result<(), Stop> {
        let c = col as usize;
        if n as usize > self.rows.len() >> SPARSE_SHIFT {
            return Ok(());
        }
        self.lists.set_len(c, 0);
        self.lists.reserve(c, n)?;
        let start = self.lists.span(c).start as usize;
        let mut found = 0;
        for r in 0..self.rows.len() {
            if found == n {
                break;
            }
            if let Some(k) = self.position(r, col) {
                self.lists.entries[start + found as usize] = ListEntry {
                    row: r as u32,
                    k: k as u32,
                };
                let at = self.rows.span(r).start as usize + k;
                self.rows.entries.list_at[at] = found;
                found += 1;
            }
        }
        self.lists.set_len(c, n);
        self.listed[c] = true;
        Ok(())
    }

    /// Row and entry of the `i`-th entry of column `col`'s list.
    pub(super) fn entry_of(&self, col: u32, i: usize) -> (usize, usize) {
        let e = self.lists.entries[self.lists.span(col as usize).start as usize + i];
        (e.row as usize, e.k as usize)
    }

    /// Forget column `col`'s entries, once the caller has removed them; the
    /// column is listed again, with an empty list.
    pub(super) fn clear_entries_of(&mut self, col: u32) {
        let c = col as usize;
        if c < self.lists.len() {
            self.lists.set_len(c, 0);
            self.listed[c] = true;
        }
    }

    /// Make entry `k` of row `r` column `col`'s, appending it to the list
    /// while the column is listed and sparse. When the list has no room the
    /// entry already names `col`, and nothing else has changed; the caller
    /// may put the old column back ([`Rows::unrename`]).
    #[inline(always)]
    fn set_col(&mut self, r: usize, k: usize, col: u32) -> Result<(), Stop> {
        let c = col as usize;
        if self.lists.len() <= c {
            self.add_lists(c)?;
        }
        let at = self.rows.span(r).start as usize + k;
        self.rows.entries.cols[at] = col;
        if !self.listed[c] {
            return Ok(());
        }
        if self.dense(self.lists.span(c).len + 1) {
            self.listed[c] = false;
            self.lists.set_len(c, 0);
            return Ok(());
        }
        self.lists.reserve(c, 1)?;
        let s = self.lists.span(c);
        self.lists.entries[(s.start + s.len) as usize] = ListEntry {
            row: r as u32,
            k: k as u32,
        };
        self.lists.set_len(c, s.len + 1);
        self.rows.entries.list_at[at] = s.len;
        Ok(())
    }

    /// Use up the room of the column lists, so that the next list that
    /// grows finds the pool full.
    #[cfg(test)]
    pub(super) fn fill_lists(&mut self) {
        self.lists.compact_now();
        self.lists.entries.shrink_to_fit();
    }

    /// Add empty lists through column `c`'s.
    #[cold]
    #[inline(never)]
    fn add_lists(&mut self, c: usize) -> Result<(), Stop> {
        while self.lists.len() <= c {
            self.lists.add(0)?;
            self.listed.push(true);
        }
        Ok(())
    }

    /// Move entry `from` of row `r` to entry `to`, swapping the two, and
    /// point the moved entry's list entry at its new place.
    #[inline(always)]
    fn move_entry(&mut self, r: usize, from: usize, to: usize) {
        if from == to {
            return;
        }
        let start = self.rows.span(r).start as usize;
        let e = &mut self.rows.entries;
        e.cols.swap(start + from, start + to);
        e.coeffs.swap(start + from, start + to);
        e.list_at.swap(start + from, start + to);
        let (col, list_at) = (e.cols[start + to], e.list_at[start + to]);
        if self.listed[col as usize] {
            let l = self.lists.span(col as usize).start + list_at;
            self.lists.entries[l as usize].k = to as u32;
        }
    }

    /// Account for a removed entry of column `col`, removing entry `i` of
    /// its list, if listed, by moving the list's last entry into its place.
    #[inline]
    fn entry_removed(&mut self, col: u32, i: usize) {
        let c = col as usize;
        if !self.listed[c] {
            return;
        }
        let s = self.lists.span(c);
        let last = s.len as usize - 1;
        if i != last {
            let base = s.start as usize;
            let e = self.lists.entries[base + last];
            self.lists.entries[base + i] = e;
            let at = self.rows.span(e.row as usize).start + e.k;
            self.rows.entries.list_at[at as usize] = i as u32;
        }
        self.lists.set_len(c, last as u32);
    }
}

#[cfg(test)]
pub(super) mod tests;
