//! Small pools, so that tests fill them early in a search.

use std::cell::Cell;

thread_local! {
    /// Entries reserved beyond the input's on this thread, instead of the
    /// usual reserve.
    pub(super) static SPARE: Cell<Option<usize>> = const { Cell::new(None) };
    /// Tableaus replaced on this thread.
    pub(super) static GROWN: Cell<u32> = const { Cell::new(0) };
}
