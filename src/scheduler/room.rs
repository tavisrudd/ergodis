//! Room for the buffers of a layered search, within a limit on all of them, and
//! with an error when the system refuses it.

use super::SchedulerError;
use crate::scheduler_dominance::reserve_within;
use ergodis_sat::outcome::{Refusal, Resource};

/// Bytes for which a buffer has room at first, at least. Up to about this size the
/// allocator of Linux is fastest.
const FIRST_BYTES: usize = 1 << 8;
/// States of a block at least.
const LEAST_STATES: usize = 16;
/// Transitions of a block of more states at most.
const BLOCK_TRANSITIONS: usize = 1 << 12;
/// Size from which a block of memory grows without a second block beside it. The
/// allocators of Linux ask the system to move the pages of large blocks, and take
/// blocks for large from this size at the latest. Smaller ones can be copied. The
/// limit is only known on Linux.
const MOVED_BYTES: u64 = 32 << 20;

/// Part of the limit that freed blocks may take before their pages are given back.
const HOLES_PART: u64 = 16;
/// How often a search gives pages back. One call can take tens of milliseconds in a
/// process with a heap of gigabytes.
const MOST_GIVEN: u32 = 64;

/// The error of a search that may not have more memory: at the limit of `limit`
/// bytes, or zero when the system refused it.
pub(super) fn refused(limit: u64) -> SchedulerError {
    SchedulerError::Refused(Refusal::capacity(Resource::WorkspaceBytes, limit))
}

/// Gives the pages of freed blocks back to the system. The allocator of glibc keeps
/// those between blocks in use, so that a process holds more than its buffers. Other
/// systems and allocators are left alone: where a program has its own allocator, that of
/// glibc has little to give.
fn give_back() {
    #[cfg(all(
        target_os = "linux",
        target_env = "gnu",
        any(feature = "cli", feature = "parallel")
    ))]
    // SAFETY: the function takes any number, may be called by any thread, and leaves all
    // blocks in use as they are.
    unsafe {
        libc::malloc_trim(0);
    }
}

fn bytes_of<T>(entries: usize) -> u64 {
    (entries as u64).saturating_mul(size_of::<T>() as u64)
}

/// The memory of a search: the capacity of its buffers, used or not, because a
/// buffer that was emptied still holds its pages.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Held {
    /// Most bytes to hold, `u64::MAX` for no limit.
    limit: u64,
    bytes: u64,
    /// Whether the search was refused room before. Its buffers then grow in small steps,
    /// so that none takes what another needs.
    pub(super) sparing: bool,
    /// Whether to free the buffers that are empty while they are counted. That is only
    /// done at a refusal, because an allocator that gets blocks back often keeps holes.
    pub(super) freeing: bool,
    /// Bytes of the blocks that the search left since it gave pages back.
    holes: u64,
    /// How often it did.
    given: u32,
}

impl Default for Held {
    fn default() -> Self {
        Self::new(u64::MAX)
    }
}

impl Held {
    pub(crate) fn new(limit: u64) -> Self {
        Self {
            limit,
            bytes: 0,
            sparing: false,
            freeing: false,
            holes: 0,
            given: 0,
        }
    }

    /// Counts `buffer`.
    pub(crate) fn with<T>(mut self, buffer: &mut Vec<T>) -> Self {
        if self.freeing && buffer.is_empty() {
            self.leave(bytes_of::<T>(buffer.capacity()));
            *buffer = Vec::new();
        }
        self.with_bytes(bytes_of::<T>(buffer.capacity()))
    }

    fn leave(&mut self, bytes: u64) {
        self.holes = self.holes.saturating_add(bytes);
    }

    /// Gives back the pages of the blocks left when they are many. A search that did so too
    /// often is refused more room.
    fn close_holes(&mut self) -> Result<(), SchedulerError> {
        if self.sparing && self.limit < u64::MAX && self.holes >= self.limit / HOLES_PART {
            if self.given == MOST_GIVEN {
                return Err(refused(self.limit));
            }
            give_back();
            self.given += 1;
            self.holes = 0;
        }
        Ok(())
    }

    pub(crate) fn with_bytes(mut self, bytes: u64) -> Self {
        self.bytes = self.bytes.saturating_add(bytes);
        self
    }

    /// Makes room for `more` entries in `buffer`, one of those counted. The capacity
    /// doubles, up to `most` entries as long as those are enough. That is refused when it
    /// passes the limit, unless the search is sparing: then the buffer grows by an
    /// eighth more than it needs, or by what it needs.
    #[inline]
    pub(crate) fn grow<T>(
        &mut self,
        buffer: &mut Vec<T>,
        more: usize,
        most: usize,
    ) -> Result<(), SchedulerError> {
        match more <= buffer.capacity() - buffer.len() {
            true => Ok(()),
            false => self.grow_now(buffer, more, most),
        }
    }

    #[cold]
    #[inline(never)]
    fn grow_now<T>(
        &mut self,
        buffer: &mut Vec<T>,
        more: usize,
        most: usize,
    ) -> Result<(), SchedulerError> {
        #[cfg(test)]
        if tests::refuses() {
            return Err(refused(0));
        }
        let needed = buffer.len().saturating_add(more);
        let left = self.left_for(buffer);
        let (least, wanted) = match self.sparing {
            true => (needed, needed.saturating_add(needed / 8)),
            false => {
                let doubled = buffer.capacity().saturating_mul(2);
                let first = FIRST_BYTES / size_of::<T>().max(1);
                let wanted = doubled.max(first).min(most).max(needed);
                (wanted, wanted)
            }
        };
        if least > left {
            return Err(refused(self.limit));
        }
        let old = bytes_of::<T>(buffer.capacity());
        let given = reserve_within(buffer, needed, wanted.min(left));
        let new = bytes_of::<T>(buffer.capacity());
        self.bytes = self.bytes.saturating_sub(old).saturating_add(new);
        #[cfg(test)]
        tests::judge(self.limit);
        if old < MOVED_BYTES {
            self.leave(old);
        }
        self.close_holes()?;
        given.then_some(()).ok_or(refused(0))
    }

    /// Most entries that `buffer` may get. Its old block stays beside the new one while
    /// it is copied, so an empty buffer gives it up first.
    fn left_for<T>(&mut self, buffer: &mut Vec<T>) -> usize {
        let own = bytes_of::<T>(buffer.capacity());
        let mut beside = self.bytes;
        if buffer.is_empty() {
            *buffer = Vec::new();
            self.leave(own);
            self.bytes = self.bytes.saturating_sub(own);
            beside = self.bytes;
        } else if own >= MOVED_BYTES {
            beside = beside.saturating_sub(own);
        }
        let left = self.limit.saturating_sub(beside) / (size_of::<T>() as u64).max(1);
        usize::try_from(left).unwrap_or(usize::MAX)
    }
}

/// The buffers of a layered search, which get their room before the loops that fill
/// them.
pub(super) trait Buffers {
    /// The limit on the buffers and whether the search is sparing, with nothing counted.
    fn budget(&mut self) -> &mut Held;

    /// Counts every buffer that grows with the search. One that is missing here can
    /// take the search past its limit. Those that the search does not need until they are
    /// filled again must be empty, so that they can be freed.
    fn count_in(&mut self, held: Held) -> Held;

    /// Makes room for all that `more` transitions can add, each a state and a node at
    /// most.
    fn grow_layer(&mut self, held: &mut Held, more: usize) -> Result<(), SchedulerError>;

    /// The memory of the search, which need not be counted without a limit.
    fn held(&mut self) -> Held {
        let budget = *self.budget();
        match budget.limit {
            u64::MAX => budget,
            _ => self.count_in(budget),
        }
    }

    /// Runs `reserve`, which makes room. When that is refused, frees the empty buffers
    /// and tries once more, sparingly from then on. What was reserved may be freed by the
    /// next call as long as it is empty, so all the room for a loop is made in one.
    fn room<T>(
        &mut self,
        mut reserve: impl FnMut(&mut Self, &mut Held) -> Result<T, SchedulerError>,
    ) -> Result<T, SchedulerError> {
        let mut held = self.held();
        let mut result = reserve(self, &mut held);
        if result.is_err() {
            held.bytes = 0;
            (held.sparing, held.freeing) = (true, true);
            held = self.count_in(held);
            result = held.close_holes().and_then(|()| reserve(self, &mut held));
        }
        *self.budget() = Held {
            bytes: 0,
            freeing: false,
            ..held
        };
        result
    }

    /// [`Self::room`] that the search can do without.
    fn optional_room(
        &mut self,
        reserve: impl FnMut(&mut Self, &mut Held) -> Result<(), SchedulerError>,
    ) -> Result<(), SchedulerError> {
        #[cfg(test)]
        if crate::scheduler_dominance::tests::refuses_growth() {
            return Err(refused(0));
        }
        self.room(reserve)
    }

    /// Makes room for a block of states, of which `states` are left with `options`
    /// options each, and returns its size: enough to make it seldom, or the fewest that
    /// are worth it for a search that is short of memory.
    // Kept out of line, so that it takes no registers from the search's loops.
    #[inline(never)]
    fn begin_block(&mut self, states: usize, options: usize) -> Result<usize, SchedulerError> {
        let few = states.min((BLOCK_TRANSITIONS / options.max(1)).max(LEAST_STATES));
        let mut block = |states: usize| {
            let more = states.saturating_mul(options);
            (self.room(|buffers, held| buffers.grow_layer(held, more))).map(|()| states)
        };
        block(few).or_else(|_| block(states.min(LEAST_STATES)))
    }
}

#[cfg(test)]
pub(super) mod tests;
