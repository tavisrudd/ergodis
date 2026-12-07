//! A race of two CDCL(T) searches over one input, each on a thread of its
//! own. The searches share nothing but the input, so the answer and its
//! certificate are exactly those the answering search gives alone.

use super::{solo, CdclOptions, CongruenceMode};
use crate::contract::{CheckResult, CheckStats, RefinementVc, UfidlError};
use crate::solver::SolveLimits;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

/// What a race that ended without an error did. Its arms are, in order,
/// the search with the caller's options and the search in the other
/// congruence mode with the next seed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RaceReport {
    /// The congruence mode of the arm whose answer was returned; `None`
    /// when both arms ended at a limit.
    pub answered: Option<CongruenceMode>,
    /// The statistics of each arm when it ended: with the answer, at a
    /// limit, or cancelled, which it reports as a limit. Each arm ran
    /// with half of the race's learned-memory ceiling.
    pub arms: [CheckStats; 2],
    /// The elapsed time of the two threads, summed, in nanoseconds. It is
    /// the processor time of the race only when each thread had a
    /// processor to itself.
    pub thread_ns: u64,
}

/// The options of the two arms: `base`, then the other congruence mode
/// with the next seed.
fn arms(base: CdclOptions) -> [CdclOptions; 2] {
    let other = match base.congruence {
        CongruenceMode::Complete => CongruenceMode::Early,
        CongruenceMode::Early => CongruenceMode::Complete,
    };
    let second = CdclOptions {
        congruence: other,
        seed: base.seed.wrapping_add(1),
        escalate_after: None,
    };
    [base, second]
}

/// A cancel flag on a cache line of its own, so that the flags of two
/// threads never share one.
#[repr(align(64))]
#[derive(Default)]
struct CancelFlag(AtomicBool);
const _: () = assert!(align_of::<CancelFlag>() == 64 && size_of::<CancelFlag>() == 64);

/// Cancels the other arm if this arm's thread panics, so that the calling
/// thread is not left waiting for a search nobody will answer for. The
/// panic itself resumes in the calling thread when the threads are joined.
struct CancelOnPanic<'a>(&'a AtomicBool);

impl Drop for CancelOnPanic<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.store(true, Ordering::Relaxed);
        }
    }
}

/// The result of a race from the two arms' outcomes, where `first` is the
/// arm that first ended with an answer or an error, if either did. An
/// error from either arm is the race's error, also beside an answer from
/// the other: a search fails only on invalid input or a broken invariant,
/// which no answer excuses. Otherwise the first answer is the result, or
/// the first arm's limit when both ended at one.
fn conclude(
    arms: [CdclOptions; 2],
    outcomes: [Result<CheckResult, UfidlError>; 2],
    first: Option<usize>,
    thread_ns: u64,
) -> Result<(CheckResult, RaceReport), UfidlError> {
    let [a, b] = outcomes;
    let (a, b) = (a?, b?);
    let report = RaceReport {
        answered: first.map(|i| arms[i].congruence),
        arms: [a.stats(), b.stats()],
        thread_ns,
    };
    Ok((if first == Some(1) { b } else { a }, report))
}

/// Decide a [`RefinementVc`] with two searches at once: one with the
/// options `base`, and one in the other congruence mode with the next
/// seed, each on a thread of its own. The first answer is returned,
/// unchanged, and the other search is cancelled, so the answer and its
/// certificate are that search's own. Which search answers first depends
/// on timing: the model or proof may differ from run to run, the verdict
/// may not.
///
/// A race may answer sooner than one search and is not certain to. Each
/// search may hold half of `limits.max_learned_bytes`, while
/// `limits.max_branches`, `limits.max_simplex_pivots` and the deadline
/// apply to each search separately, so a race may do up to twice the work
/// those limits allow one search. Each search also builds its own copy of
/// the formulas, which a caller that budgets memory for them charges
/// twice. The two threads compete for the machine, and starting them costs
/// a fraction of a millisecond. The answer is returned once both threads
/// have ended: a cancelled search notices where it reads its deadline,
/// and then frees its memory before its thread ends, which on large
/// inputs can hold the answer back a few hundred milliseconds.
///
/// A search that only reaches a limit cancels nothing; if both do, the
/// result is [`CheckResult::BudgetExceeded`] with the first search's
/// statistics, and the report holds both. An error from either search is
/// the race's error. Where a thread cannot be started, as in browser
/// WebAssembly, the race is an error, never another kind of search.
pub fn check_vc_cdcl_race(
    vc: &RefinementVc,
    limits: SolveLimits,
    base: CdclOptions,
) -> Result<(CheckResult, RaceReport), UfidlError> {
    let limits = SolveLimits {
        max_learned_bytes: limits.max_learned_bytes / 2,
        ..limits
    };
    let arms = arms(base);
    let cancel = [CancelFlag::default(), CancelFlag::default()];
    let (send, results) = mpsc::sync_channel(2);
    thread::scope(|scope| {
        for (i, flag) in cancel.iter().enumerate() {
            let send = send.clone();
            let other = &cancel[1 - i].0;
            let spawned = thread::Builder::new().spawn_scoped(scope, move || {
                let _cancel_other = CancelOnPanic(other);
                let start = Instant::now();
                let done = solo(vc, limits, arms[i], Some(&flag.0));
                // The receiver lives until both threads have ended.
                let _ = send.send((i, done, start.elapsed()));
            });
            if let Err(e) = spawned {
                // Stop an arm already started; the scope waits for it.
                cancel[0].0.store(true, Ordering::Relaxed);
                return Err(UfidlError(format!("a race could not start a thread: {e}")));
            }
        }
        drop(send);
        let mut outcomes = [None, None];
        let (mut first, mut thread_ns) = (None, 0u64);
        while let Ok((i, done, time)) = results.recv() {
            thread_ns += u64::try_from(time.as_nanos()).unwrap_or(u64::MAX);
            if first.is_none() && !matches!(done, Ok(CheckResult::BudgetExceeded { .. })) {
                cancel[1 - i].0.store(true, Ordering::Relaxed);
                first = Some(i);
            }
            outcomes[i] = Some(done);
        }
        // An arm that sent nothing panicked, and joining it resumes that.
        let [Some(a), Some(b)] = outcomes else {
            return Err(super::internal("a race ended without both results"));
        };
        conclude(arms, [a, b], first, thread_ns)
    })
}

#[cfg(test)]
mod tests;
