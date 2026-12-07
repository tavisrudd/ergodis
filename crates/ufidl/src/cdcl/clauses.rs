//! Flat clause storage for the CDCL(T) search: the clause database and the
//! trace of learned clauses each live in a few contiguous vectors, so the
//! search holds no vector per clause and dropping it frees a few blocks.

use super::Lit;
use std::num::NonZeroU32;

/// A stored clause: the offset of its length word in its [`ClauseArena`].
/// Only the arena makes one, and the arena's first word is padding, so the
/// offset is never zero and `Option<ClauseRef>` takes four bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub(super) struct ClauseRef(NonZeroU32);

const _: () = assert!(std::mem::size_of::<Option<ClauseRef>>() == 4);

/// Bytes of capacity `vec` adds to hold `more` more elements, and with
/// `apply` the growth itself: none while they fit, else it doubles, but by
/// no more than `room` bytes beyond what they need.
fn grow<T>(vec: &mut Vec<T>, more: usize, room: usize, apply: bool) -> usize {
    let (len, cap) = (vec.len(), vec.capacity());
    let need = len + more;
    if need <= cap {
        return 0;
    }
    let target = need.max(cap + cap.min(room / std::mem::size_of::<T>()));
    if apply {
        vec.reserve_exact(target - len);
    }
    (target - cap) * std::mem::size_of::<T>()
}

/// Every stored clause, back to back in one array as its length followed
/// by its literals, after one word of padding. A clause is named by the
/// [`ClauseRef`] of its length word; watch lists and reasons hold it.
/// Propagation reorders a clause's literals in place.
pub(super) struct ClauseArena {
    words: Vec<u32>,
    /// Largest offset a clause may start at.
    max_offset: u32,
}

impl ClauseArena {
    /// An empty arena with room for `words` words of clauses before it
    /// grows.
    pub(super) fn with_capacity(words: usize) -> Self {
        Self::with_max_offset(words, u32::MAX)
    }

    /// As [`ClauseArena::with_capacity`], refusing clauses past `max_offset`.
    pub(super) fn with_max_offset(words: usize, max_offset: u32) -> Self {
        let mut arena = Vec::with_capacity(words + 1);
        arena.push(0);
        Self {
            words: arena,
            max_offset,
        }
    }

    /// Bytes of capacity storing a clause of `len` literals adds within
    /// `room` bytes, and with `apply` the growth itself; see [`grow`].
    pub(super) fn grow(&mut self, len: usize, room: usize, apply: bool) -> usize {
        grow(&mut self.words, len + 1, room, apply)
    }

    /// Bytes the arena's words take, without spare capacity.
    #[cfg(test)]
    pub(super) fn len_bytes(&self) -> usize {
        self.words.len() * std::mem::size_of::<u32>()
    }

    /// Bytes of capacity the arena holds.
    pub(super) fn capacity_bytes(&self) -> usize {
        self.words.capacity() * std::mem::size_of::<u32>()
    }

    /// Store `clause` and name it, or `None` when it would start past the
    /// arena's largest offset or its length would not fit in a `u32`. The
    /// arena grows as [`ClauseArena::grow`] does without a budget, unless
    /// that has already made room.
    pub(super) fn push(&mut self, clause: &[Lit]) -> Option<ClauseRef> {
        let len = u32::try_from(clause.len()).ok()?;
        let offset = u32::try_from(self.words.len())
            .ok()
            .filter(|&o| o <= self.max_offset)?;
        let c = ClauseRef(NonZeroU32::new(offset)?);
        grow(&mut self.words, clause.len() + 1, usize::MAX, true);
        self.words.push(len);
        self.words.extend_from_slice(clause);
        Some(c)
    }

    /// The literals of clause `c`.
    #[inline(always)]
    pub(super) fn lits(&self, c: ClauseRef) -> &[Lit] {
        let offset = c.0.get() as usize;
        let len = self.words[offset] as usize;
        &self.words[offset + 1..offset + 1 + len]
    }

    /// The literals of clause `c`, to reorder.
    #[inline(always)]
    pub(super) fn lits_mut(&mut self, c: ClauseRef) -> &mut [Lit] {
        let offset = c.0.get() as usize;
        let len = self.words[offset] as usize;
        &mut self.words[offset + 1..offset + 1 + len]
    }
}

/// The learned clauses of a search in the order they were learned, each as
/// it was learned, concatenated with their lengths alongside.
#[derive(Default)]
pub(super) struct ClauseTrace {
    lits: Vec<Lit>,
    lens: Vec<u32>,
}

impl ClauseTrace {
    /// Bytes of capacity appending a clause of `len` literals adds within
    /// `room` bytes, and with `apply` the growth itself; see [`grow`].
    pub(super) fn grow(&mut self, len: usize, room: usize, apply: bool) -> usize {
        // The lengths keep room for their own least growth.
        let lens_least = grow(&mut self.lens, 1, 0, false);
        let lits = grow(&mut self.lits, len, room.saturating_sub(lens_least), apply);
        lits + grow(&mut self.lens, 1, room.saturating_sub(lits), apply)
    }

    /// Append `clause`, growing as [`ClauseTrace::grow`] does without a
    /// budget unless that has already made room. A clause holds at most one
    /// literal per variable, so its length fits in a `u32`.
    pub(super) fn push(&mut self, clause: &[Lit]) {
        debug_assert!(u32::try_from(clause.len()).is_ok());
        self.grow(clause.len(), usize::MAX, true);
        self.lits.extend_from_slice(clause);
        self.lens.push(clause.len() as u32);
    }

    /// The clauses as the certificate lists them.
    pub(super) fn into_clauses(self) -> Vec<Vec<Lit>> {
        let mut start = 0;
        self.lens
            .iter()
            .map(|&len| {
                let clause = self.lits[start..start + len as usize].to_vec();
                start += len as usize;
                clause
            })
            .collect()
    }

    /// Bytes the trace's clauses take, without spare capacity.
    #[cfg(test)]
    pub(super) fn len_bytes(&self) -> usize {
        (self.lits.len() + self.lens.len()) * std::mem::size_of::<u32>()
    }

    /// Bytes of capacity the trace holds.
    #[cfg(test)]
    pub(super) fn capacity_bytes(&self) -> usize {
        (self.lits.capacity() + self.lens.capacity()) * std::mem::size_of::<u32>()
    }

    /// The last clause appended, if any.
    #[cfg(test)]
    pub(super) fn last(&self) -> Option<&[Lit]> {
        let len = *self.lens.last()? as usize;
        Some(&self.lits[self.lits.len() - len..])
    }
}

#[cfg(test)]
mod tests;
