//! Sparse tableau rows in one presized pool.
//!
//! Each row owns a contiguous slot range `start..start + cap` of the pool,
//! holding its `len` entries first. A row that outgrows its slots moves to
//! the end of the pool with twice the room; when the end is reached, the
//! pool is compacted in place, and when compaction cannot make room the
//! caller gets [`Stop::Exhausted`]. The pool never grows, so no row
//! operation allocates, and its size is fixed when the tableau is built.

use super::{Stop, NONE};
use crate::rat::ExactRat;

/// Slot range and basic column of one row.
#[repr(C)]
#[derive(Clone, Copy)]
struct Meta {
    start: u32,
    len: u32,
    cap: u32,
    basic: u32,
}
const _: () = assert!(size_of::<Meta>() == 16 && align_of::<Meta>() == 4);

/// Rows `basic = sum coeffs[k] * cols[k]` over nonbasic columns.
pub(super) struct Rows {
    meta: Vec<Meta>,
    cols: Vec<u32>,
    coeffs: Vec<ExactRat>,
    /// Row indices ordered by start, for compaction.
    order: Vec<u32>,
    /// The most entries a row can hold: one per nonbasic column.
    max_len: u32,
}

impl Rows {
    /// Room for `max_rows` rows and `slots` entries in all, with at most
    /// `max_len` entries in a row.
    pub(super) fn with_capacity(max_rows: usize, slots: usize, max_len: u32) -> Self {
        Self {
            meta: Vec::with_capacity(max_rows),
            cols: Vec::with_capacity(slots),
            coeffs: Vec::with_capacity(slots),
            order: Vec::with_capacity(max_rows),
            max_len,
        }
    }

    /// Bytes reserved for rows and entries.
    pub(super) fn reserved_bytes(&self) -> usize {
        self.meta.capacity() * (size_of::<Meta>() + size_of::<u32>())
            + self.cols.capacity() * (size_of::<u32>() + size_of::<ExactRat>())
    }

    pub(super) fn len(&self) -> usize {
        self.meta.len()
    }

    pub(super) fn basic(&self, r: usize) -> u32 {
        self.meta[r].basic
    }

    pub(super) fn set_basic(&mut self, r: usize, basic: u32) {
        self.meta[r].basic = basic;
    }

    pub(super) fn cols(&self, r: usize) -> &[u32] {
        let m = self.meta[r];
        &self.cols[m.start as usize..(m.start + m.len) as usize]
    }

    pub(super) fn coeffs(&self, r: usize) -> &[ExactRat] {
        let m = self.meta[r];
        &self.coeffs[m.start as usize..(m.start + m.len) as usize]
    }

    /// Columns and coefficients of row `r`, the coefficients mutable.
    pub(super) fn entries_mut(&mut self, r: usize) -> (&mut [u32], &mut [ExactRat]) {
        let m = self.meta[r];
        let range = m.start as usize..(m.start + m.len) as usize;
        (&mut self.cols[range.clone()], &mut self.coeffs[range])
    }

    /// Entry of column `col` in row `r`.
    pub(super) fn position(&self, r: usize, col: u32) -> Option<usize> {
        self.cols(r).iter().position(|&c| c == col)
    }

    /// Whether a new row with room for `cap` entries fits.
    pub(super) fn can_add(&self) -> bool {
        self.meta.len() < self.meta.capacity()
    }

    /// Add an empty row with basic column `basic` and room for `cap` entries.
    pub(super) fn add(&mut self, basic: u32, cap: u32) -> Result<usize, Stop> {
        if !self.can_add() {
            return Err(Stop::Exhausted);
        }
        let start = self.take_slots(cap)?;
        self.meta.push(Meta {
            start,
            len: 0,
            cap,
            basic,
        });
        Ok(self.meta.len() - 1)
    }

    /// Make room in row `r` for `extra` more entries, up to the row's
    /// maximum length.
    pub(super) fn reserve(&mut self, r: usize, extra: u32) -> Result<(), Stop> {
        let m = self.meta[r];
        let need = (m.len + extra).min(self.max_len);
        if need <= m.cap {
            return Ok(());
        }
        let cap = (2 * m.cap).max(need).min(self.max_len);
        // Taking slots may compact the pool and move this row.
        let start = self.take_slots(cap)?;
        let m = self.meta[r];
        for i in 0..m.len {
            let from = (m.start + i) as usize;
            let to = (start + i) as usize;
            self.cols[to] = self.cols[from];
            self.coeffs.swap(to, from);
        }
        self.meta[r] = Meta { start, cap, ..m };
        Ok(())
    }

    /// Append an entry to row `r`, which [`Rows::reserve`] made room for.
    ///
    /// # Panics
    ///
    /// On an entry beyond the row's reserved slots, which would otherwise
    /// overwrite the next row.
    pub(super) fn push(&mut self, r: usize, col: u32, coeff: ExactRat) {
        let m = &mut self.meta[r];
        assert!(m.len < m.cap, "row entry beyond its reserved slots");
        let at = (m.start + m.len) as usize;
        m.len += 1;
        self.cols[at] = col;
        self.coeffs[at] = coeff;
    }

    /// Remove entry `k` of row `r`, moving the last entry into its place.
    pub(super) fn swap_remove(&mut self, r: usize, k: usize) -> ExactRat {
        let m = &mut self.meta[r];
        m.len -= 1;
        let (at, last) = (m.start as usize + k, (m.start + m.len) as usize);
        self.cols.swap(at, last);
        self.coeffs.swap(at, last);
        std::mem::replace(&mut self.coeffs[last], ExactRat::ZERO)
    }

    /// Drop the zero coefficients of row `r`.
    pub(super) fn drop_zeros(&mut self, r: usize) {
        let m = self.meta[r];
        let mut kept = 0;
        for i in 0..m.len {
            let at = (m.start + i) as usize;
            if !self.coeffs[at].is_zero() {
                let to = (m.start + kept) as usize;
                self.cols.swap(at, to);
                self.coeffs.swap(at, to);
                kept += 1;
            }
        }
        self.meta[r].len = kept;
    }

    /// The start of `cap` free slots at the end of the pool.
    fn take_slots(&mut self, cap: u32) -> Result<u32, Stop> {
        if self.cols.len() + cap as usize > self.cols.capacity() {
            self.compact();
            if self.cols.len() + cap as usize > self.cols.capacity() {
                return Err(Stop::Exhausted);
            }
        }
        let start = self.cols.len() as u32;
        for _ in 0..cap {
            self.cols.push(NONE);
            self.coeffs.push(ExactRat::ZERO);
        }
        Ok(start)
    }

    /// Move every row's slots down over the holes moved rows left behind.
    fn compact(&mut self) {
        self.order.clear();
        self.order.extend(0..self.meta.len() as u32);
        let meta = &self.meta;
        self.order.sort_unstable_by_key(|&r| meta[r as usize].start);
        let mut end = 0u32;
        for &r in &self.order {
            let m = &mut self.meta[r as usize];
            for i in 0..m.cap {
                let (from, to) = ((m.start + i) as usize, (end + i) as usize);
                if from != to {
                    self.cols[to] = self.cols[from];
                    self.coeffs.swap(to, from);
                }
            }
            m.start = end;
            end += m.cap;
        }
        self.cols.truncate(end as usize);
        self.coeffs.truncate(end as usize);
    }
}

#[cfg(test)]
mod tests;
