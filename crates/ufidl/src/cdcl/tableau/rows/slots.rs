//! Variable-length lists in one presized pool of slots.
//!
//! Each list owns a contiguous slot range `start..start + cap`, holding its
//! `len` entries first. A list that outgrows its slots moves to the end of
//! the pool with twice the room; when the end is reached, the pool is
//! compacted in place, and when compaction cannot make room the caller gets
//! [`Stop::Exhausted`]. The pool never grows past the capacity it was built
//! with, so no list operation allocates.

use super::super::Stop;

/// Slot range of one list.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Span {
    pub(super) start: u32,
    pub(super) len: u32,
    pub(super) cap: u32,
}
const _: () = assert!(size_of::<Span>() == 12 && align_of::<Span>() == 4);

/// The entries of a pool, stored in slot order.
pub(super) trait Entries {
    /// Slots the entries were reserved for.
    fn capacity(&self) -> usize;
    /// Slots in use, free or not.
    fn len(&self) -> usize;
    /// Append `n` free slots within the capacity.
    fn extend_free(&mut self, n: usize);
    /// Drop the slots from `n` on.
    fn truncate(&mut self, n: usize);
    /// Move the entry in slot `from` to slot `to`.
    fn move_slot(&mut self, from: usize, to: usize);
}

/// Lists over one fixed pool of [`Entries`].
pub(super) struct Pool<E> {
    spans: Vec<Span>,
    /// List indices ordered by start, for compaction.
    order: Vec<u32>,
    pub(super) entries: E,
    /// The most entries a list can hold.
    max_len: u32,
    /// Whether compaction trims each list's room to its length. Lists that
    /// fill and empty again, such as the rows of a column that becomes
    /// basic, would otherwise keep their peak room and exhaust the pool.
    trim: bool,
    /// Whether a list or its entries did not fit.
    pub(super) refused: bool,
}

impl<E: Entries> Pool<E> {
    /// Room for `max_lists` lists of at most `max_len` entries over
    /// `entries`, which is reserved but empty.
    pub(super) fn new(max_lists: usize, entries: E, max_len: u32, trim: bool) -> Self {
        Self {
            spans: Vec::with_capacity(max_lists),
            order: Vec::with_capacity(max_lists),
            entries,
            max_len,
            trim,
            refused: false,
        }
    }

    /// Bytes [`Pool::new`] reserves for `max_lists` lists, apart from the
    /// entries.
    pub(super) fn bytes_for(max_lists: usize) -> usize {
        max_lists * (size_of::<Span>() + size_of::<u32>())
    }

    pub(super) fn len(&self) -> usize {
        self.spans.len()
    }

    pub(super) fn span(&self, i: usize) -> Span {
        self.spans[i]
    }

    pub(super) fn set_len(&mut self, i: usize, len: u32) {
        self.spans[i].len = len;
    }

    /// Whether another list fits.
    pub(super) fn can_add(&self) -> bool {
        self.spans.len() < self.spans.capacity()
    }

    /// Add an empty list with room for `cap` entries.
    pub(super) fn add(&mut self, cap: u32) -> Result<usize, Stop> {
        if !self.can_add() {
            self.refused = true;
            return Err(Stop::Exhausted);
        }
        let start = self.take_slots(cap)?;
        self.spans.push(Span { start, len: 0, cap });
        Ok(self.spans.len() - 1)
    }

    /// Make room in list `i` for `extra` more entries, up to the most a
    /// list holds.
    #[inline]
    pub(super) fn reserve(&mut self, i: usize, extra: u32) -> Result<(), Stop> {
        let s = self.spans[i];
        let need = (s.len + extra).min(self.max_len);
        if need <= s.cap {
            return Ok(());
        }
        self.grow(i, need)
    }

    /// Move list `i` to the end of the pool with room for `need` entries.
    #[cold]
    #[inline(never)]
    fn grow(&mut self, i: usize, need: u32) -> Result<(), Stop> {
        let cap = (2 * self.spans[i].cap).max(need).min(self.max_len);
        // Taking slots may compact the pool and move this list.
        let start = self.take_slots(cap)?;
        let s = self.spans[i];
        for k in 0..s.len {
            self.entries
                .move_slot((s.start + k) as usize, (start + k) as usize);
        }
        self.spans[i] = Span { start, cap, ..s };
        Ok(())
    }

    /// The start of `cap` free slots at the end of the pool.
    fn take_slots(&mut self, cap: u32) -> Result<u32, Stop> {
        if self.entries.len() + cap as usize > self.entries.capacity() {
            self.compact();
            if self.entries.len() + cap as usize > self.entries.capacity() {
                self.refused = true;
                return Err(Stop::Exhausted);
            }
        }
        let start = self.entries.len() as u32;
        self.entries.extend_free(cap as usize);
        Ok(start)
    }

    /// Compact the pool now, as a test that fills it needs.
    #[cfg(test)]
    pub(super) fn compact_now(&mut self) {
        self.compact();
    }

    /// Move every list's slots down over the holes moved lists left behind.
    fn compact(&mut self) {
        self.order.clear();
        self.order.extend(0..self.spans.len() as u32);
        let spans = &self.spans;
        self.order
            .sort_unstable_by_key(|&i| spans[i as usize].start);
        let mut end = 0u32;
        for &i in &self.order {
            let s = &mut self.spans[i as usize];
            if self.trim {
                s.cap = s.len;
            }
            for k in 0..s.cap {
                let (from, to) = ((s.start + k) as usize, (end + k) as usize);
                if from != to {
                    self.entries.move_slot(from, to);
                }
            }
            s.start = end;
            end += s.cap;
        }
        self.entries.truncate(end as usize);
    }
}

impl<T: Copy + Default> Entries for Vec<T> {
    fn capacity(&self) -> usize {
        Vec::capacity(self)
    }
    fn len(&self) -> usize {
        Vec::len(self)
    }
    fn extend_free(&mut self, n: usize) {
        for _ in 0..n {
            self.push(T::default());
        }
    }
    fn truncate(&mut self, n: usize) {
        Vec::truncate(self, n);
    }
    fn move_slot(&mut self, from: usize, to: usize) {
        self[to] = self[from];
    }
}
