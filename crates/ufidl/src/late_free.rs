//! Freeing a large search state away from a caller that waits on a deadline.
//!
//! A search stopped by its deadline can hold millions of small allocations;
//! freeing them takes time that grows with the run, and the caller would wait
//! for it past the deadline. [`LateFree`] frees its value on a short-lived
//! background thread when it is dropped after the deadline. The thread only
//! frees memory: it holds no lock, touches no shared state and writes no
//! output, so a process may exit while it runs.

use std::ops::{Deref, DerefMut};
use std::time::Instant;

/// Owns a value; when dropped after `deadline`, frees it on a background
/// thread. Before the deadline, without one, on a target without threads, or
/// when no thread can start, it frees the value in place.
pub(crate) struct LateFree<T: Send + 'static> {
    value: Option<T>,
    deadline: Option<Instant>,
}

impl<T: Send + 'static> LateFree<T> {
    pub(crate) fn new(value: T, deadline: Option<Instant>) -> Self {
        Self {
            value: Some(value),
            deadline,
        }
    }

    /// The value, which the caller then frees.
    pub(crate) fn into_inner(mut self) -> T {
        self.value.take().expect("the value is present until drop")
    }
}

impl<T: Send + 'static> Deref for LateFree<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value
            .as_ref()
            .expect("the value is present until drop")
    }
}

impl<T: Send + 'static> DerefMut for LateFree<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.value
            .as_mut()
            .expect("the value is present until drop")
    }
}

impl<T: Send + 'static> Drop for LateFree<T> {
    fn drop(&mut self) {
        let Some(value) = self.value.take() else {
            return;
        };
        // Without a deadline the clock is never read, as WebAssembly needs.
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            free_in_background(value);
        }
    }
}

/// Free `value` on a new thread, or here where none can run.
fn free_in_background<T: Send + 'static>(value: T) {
    if cfg!(all(target_family = "wasm", target_os = "unknown")) {
        return drop(value);
    }
    // A thread that cannot start returns its closure, and the value with it,
    // to be freed here.
    let _ = std::thread::Builder::new()
        .name("ergodis-free".into())
        .spawn(move || drop(value));
}

#[cfg(test)]
mod tests;
