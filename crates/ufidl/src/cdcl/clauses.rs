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

/// Capacity to give `vec` so that it holds `more` more elements: what it has
/// while they fit, else twice that, but by no more than `room` bytes beyond
/// what they need.
fn target<T>(vec: &Vec<T>, more: usize, room: usize) -> usize {
    let (need, cap) = (vec.len() + more, vec.capacity());
    if need <= cap {
        return cap;
    }
    need.max(cap + cap.min(room / std::mem::size_of::<T>()))
}

/// Bytes of capacity [`reserve`] adds.
fn growth<T>(vec: &Vec<T>, more: usize, room: usize) -> usize {
    (target(vec, more, room) - vec.capacity()) * std::mem::size_of::<T>()
}

/// Grow `vec` to its [`target`]; `false` when the system refuses the memory.
#[must_use]
fn reserve<T>(vec: &mut Vec<T>, more: usize, room: usize) -> bool {
    let target = target(vec, more, room);
    target == vec.capacity() || vec.try_reserve_exact(target - vec.len()).is_ok()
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
    /// `room` bytes; see [`target`].
    pub(super) fn growth(&self, len: usize, room: usize) -> usize {
        growth(&self.words, len + 1, room)
    }

    /// Add that capacity; `false` when the system refuses the memory.
    #[must_use]
    pub(super) fn reserve(&mut self, len: usize, room: usize) -> bool {
        reserve(&mut self.words, len + 1, room)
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
    /// arena's largest offset or its length would not fit in a `u32`.
    /// [`ClauseArena::reserve`] makes room for it first; without that the
    /// arena grows as a vector does.
    pub(super) fn push(&mut self, clause: &[Lit]) -> Option<ClauseRef> {
        let len = u32::try_from(clause.len()).ok()?;
        let offset = u32::try_from(self.words.len())
            .ok()
            .filter(|&o| o <= self.max_offset)?;
        let c = ClauseRef(NonZeroU32::new(offset)?);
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
    /// The room for the literals when `room` is left for a clause: the
    /// lengths keep room for their own least growth.
    fn lits_room(&self, room: usize) -> usize {
        room.saturating_sub(growth(&self.lens, 1, 0))
    }

    /// Bytes of capacity appending a clause of `len` literals adds within
    /// `room` bytes; see [`target`].
    pub(super) fn growth(&self, len: usize, room: usize) -> usize {
        let lits = growth(&self.lits, len, self.lits_room(room));
        lits + growth(&self.lens, 1, room.saturating_sub(lits))
    }

    /// Add that capacity; `false` when the system refuses the memory.
    #[must_use]
    pub(super) fn reserve(&mut self, len: usize, room: usize) -> bool {
        let lits_room = self.lits_room(room);
        let lits = growth(&self.lits, len, lits_room);
        reserve(&mut self.lits, len, lits_room)
            && reserve(&mut self.lens, 1, room.saturating_sub(lits))
    }

    /// Append `clause`. [`ClauseTrace::reserve`] makes room for it first;
    /// without that the trace grows as a vector does. A clause holds at most
    /// one literal per variable, so its length fits in a `u32`.
    pub(super) fn push(&mut self, clause: &[Lit]) {
        debug_assert!(u32::try_from(clause.len()).is_ok());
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
