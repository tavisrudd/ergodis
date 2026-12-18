//! Two CDCL(T) searches over one input, each on a thread of its own: a
//! race, in which both run at once, and a portfolio, in which they take
//! turns so that one runs at any moment. The searches share nothing but
//! the input. Each answer carries the answering search's certificate;
//! long portfolio searches diversify their order at root restarts.

use super::{solo, CdclOptions, CongruenceMode, Ended};
use crate::contract::{CheckResult, CheckStats, RefinementVc, UfidlError, UnknownReason};
use crate::solver::SolveLimits;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Instant;

/// Starts the error of a race whose threads the system did not start.
pub(crate) const NO_THREAD: &str = "a race could not start a thread";

/// What a race or portfolio that ended without an error did. Its arms are,
/// in order, the search with the caller's options and the search in the
/// other congruence mode with the next seed.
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
    /// the processor time of a race only when each thread had a processor
    /// to itself; for a portfolio, whose threads take turns, it is the
    /// elapsed time of the whole portfolio, or zero when the portfolio
    /// was not asked to read the clock.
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
    };
    [base, second]
}

/// What a search hears from outside: a cancel flag, read where the
/// deadline is, and for a portfolio arm the turns it shares with the other
/// arm. On a cache line of its own, so that the controls of two threads
/// never share one.
#[repr(C, align(64))]
pub(in crate::cdcl) struct Control<'t> {
    cancel: AtomicBool,
    turns: Option<(&'t Turns, usize)>,
}
const _: () = assert!(align_of::<Control<'_>>() == 64 && size_of::<Control<'_>>() == 64);

impl<'t> Control<'t> {
    pub(in crate::cdcl) fn new(turns: Option<(&'t Turns, usize)>) -> Self {
        Self {
            cancel: AtomicBool::new(false),
            turns,
        }
    }

    /// Whether the search was cancelled. A cancellation only has to be
    /// seen eventually, so the load is relaxed.
    pub(in crate::cdcl) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub(in crate::cdcl) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Offer the turn after `work`, at a restart. Returns when the search
    /// has the turn again: `None` to stop, `Some(None)` to keep its order,
    /// or `Some(Some(epoch))` to diversify once. A race keeps its order.
    pub(in crate::cdcl) fn turn(&self, work: Work) -> Option<Option<NonZeroU64>> {
        match self.turns {
            Some((turns, arm)) => turns.turn(arm, work),
            None => Some(None),
        }
    }
}

/// Counters a search keeps, read when it offers the turn.
#[derive(Clone, Copy, Debug)]
pub(in crate::cdcl) struct Work {
    pub(in crate::cdcl) decisions: u32,
    pub(in crate::cdcl) pivot_work: u64,
    pub(in crate::cdcl) congruence_steps: u32,
    pub(in crate::cdcl) learned: u32,
    /// Learned-memory bytes charged so far.
    pub(in crate::cdcl) bytes: u64,
}

/// Instructions per counted event, fitted per congruence mode on searches
/// of both modes, so that one unit of work is about one instruction in
/// either arm. Complete congruence's cost follows its decisions, pivoting
/// and learned clauses; early congruence's follows its pivoting, its
/// congruence steps and its learned clauses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Weights {
    decision: u64,
    pivot_work: u64,
    congruence_step: u64,
    learned: u64,
}

const COMPLETE_WEIGHTS: Weights = Weights {
    decision: 2_388,
    pivot_work: 272,
    congruence_step: 0,
    learned: 28_175,
};

const EARLY_WEIGHTS: Weights = Weights {
    decision: 0,
    pivot_work: 96,
    congruence_step: 166_605,
    learned: 34_872,
};

impl Weights {
    fn of(mode: CongruenceMode) -> Self {
        match mode {
            CongruenceMode::Complete => COMPLETE_WEIGHTS,
            CongruenceMode::Early => EARLY_WEIGHTS,
        }
    }

    fn units(self, w: Work) -> u64 {
        (u64::from(w.decisions).saturating_mul(self.decision))
            .saturating_add(w.pivot_work.saturating_mul(self.pivot_work))
            .saturating_add(u64::from(w.congruence_steps).saturating_mul(self.congruence_step))
            .saturating_add(u64::from(w.learned).saturating_mul(self.learned))
    }
}

/// Work units early congruence spends first, alone: inputs it decides
/// quickly end here.
const PROBE: u64 = 300_000_000;
/// Work units complete congruence then spends alone: inputs it decides by
/// then cost what they cost alone, plus the probe.
const HEAD_START: u64 = 1_500_000_000;
/// After the head start, units of early congruence per unit of complete
/// congruence.
const SHARE: u64 = 3;
/// Counted work per epoch for complete congruence (index 0) and early
/// congruence (index 1). Complete keeps its baseline path for its first
/// 12 billion units and diversifies every 12 billion units after that.
const EPOCH_WORK: [u64; 2] = [12_000_000_000, 3_000_000_000];

/// Which arm, of complete congruence (0) and early congruence (1), works
/// next, from the units each has done and whether each is still open.
fn next_arm(units: [u64; 2], open: [bool; 2]) -> usize {
    match open {
        [_, false] => 0,
        [false, true] => 1,
        [true, true] if units[1] < PROBE => 1,
        [true, true] if units[0] < HEAD_START => 0,
        [true, true] => {
            let early = units[1] - PROBE;
            let complete = units[0] - HEAD_START;
            usize::from(early < complete.saturating_mul(SHARE))
        }
    }
}

/// The turns two portfolio arms share. The schedule depends only on each
/// arm's counted work, so a portfolio runs the same way every time.
pub(in crate::cdcl) struct Turns {
    state: Mutex<TurnState>,
    changed: Condvar,
    weights: [Weights; 2],
    /// The learned-memory ceiling both arms share.
    max_bytes: u64,
}

struct TurnState {
    /// The arm whose turn it is.
    holder: usize,
    units: [u64; 2],
    bytes: [u64; 2],
    /// Last epoch offered to each arm, kept outside the solve loop.
    epochs: [Option<NonZeroU64>; 2],
    /// Whether each arm may still run: neither answered, and it has not
    /// ended at a limit or been dropped.
    open: [bool; 2],
    /// Whether early congruence was dropped at the shared memory ceiling,
    /// and then whether complete congruence was still running.
    dropped: Option<bool>,
}

impl Turns {
    fn new(weights: [Weights; 2], max_bytes: u64) -> Self {
        let (units, open) = ([0; 2], [true; 2]);
        Self {
            state: Mutex::new(TurnState {
                holder: next_arm(units, open),
                units,
                bytes: [0; 2],
                epochs: [None; 2],
                open,
                dropped: None,
            }),
            changed: Condvar::new(),
            weights,
            max_bytes,
        }
    }

    /// The state, also after a thread panicked holding it: every update
    /// leaves it consistent.
    fn lock(&self) -> MutexGuard<'_, TurnState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wait until `arm` has the turn; `true` if it is to stop instead.
    fn wait<'g>(&self, mut state: MutexGuard<'g, TurnState>, arm: usize) -> bool {
        while state.holder != arm && state.open[arm] {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        !state.open[arm]
    }

    /// Wait for `arm`'s first turn, before it builds anything; `true` if it
    /// is never to run.
    fn start(&self, arm: usize) -> bool {
        self.wait(self.lock(), arm)
    }

    /// Record `arm`'s work and pass the turn when the schedule says so.
    /// Early congruence is dropped once the two arms' learned memory
    /// reaches the ceiling, and complete congruence goes on alone. Returns
    /// `None` to stop, `Some(None)` to keep the order, or a newly offered
    /// epoch as `Some(Some(epoch))` after the arm regains its turn.
    fn turn(&self, arm: usize, work: Work) -> Option<Option<NonZeroU64>> {
        let mut state = self.lock();
        state.units[arm] = self.weights[arm].units(work);
        state.bytes[arm] = work.bytes;
        if state.open[1] && state.bytes[0].saturating_add(state.bytes[1]) >= self.max_bytes {
            state.open[1] = false;
            state.dropped = Some(state.open[0]);
        }
        let epoch = NonZeroU64::new(state.units[arm] / EPOCH_WORK[arm]);
        let epoch = if epoch > state.epochs[arm] {
            state.epochs[arm] = epoch;
            epoch
        } else {
            None
        };
        let next = next_arm(state.units, state.open);
        if next != state.holder {
            state.holder = next;
            self.changed.notify_all();
        }
        (!self.wait(state, arm)).then_some(epoch)
    }

    /// `arm` ended: with an answer or an error, which ends the other arm
    /// too, or at a limit, which leaves the other to go on alone.
    fn finish(&self, arm: usize, conclusive: bool) {
        let mut state = self.lock();
        state.open[arm] = false;
        if conclusive {
            state.open[1 - arm] = false;
        }
        state.holder = 1 - arm;
        self.changed.notify_all();
    }
}

/// The reason two searches that both stopped have in common. Otherwise the
/// check has no one reason: what stopped one did not stop the other.
fn agreed(first: Option<UnknownReason>, second: Option<UnknownReason>) -> UnknownReason {
    match first {
        Some(reason) if first == second => reason,
        _ => UnknownReason::NotRecorded,
    }
}

impl Turns {
    /// Why neither arm answered, from what stopped each. An arm dropped at
    /// the shared memory ceiling stopped for that; while complete congruence
    /// could go on alone, only what then stopped it counts.
    fn reason(&self, arms: [Option<UnknownReason>; 2]) -> UnknownReason {
        match self.lock().dropped {
            Some(true) => arms[0].unwrap_or(UnknownReason::NotRecorded),
            Some(false) => agreed(arms[0], Some(UnknownReason::Memory)),
            None => agreed(arms[0], arms[1]),
        }
    }
}

/// Ends a portfolio arm's turns when its thread ends without reporting,
/// so that the other arm is not left waiting for a turn.
struct FinishOnPanic<'a>(&'a Turns, usize);

impl Drop for FinishOnPanic<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.finish(self.1, true);
        }
    }
}

/// Cancels the other arm if this arm's thread panics, so that the calling
/// thread is not left waiting for a search nobody will answer for. The
/// calling thread then panics once the scope has waited for both threads;
/// the original panic message is not kept.
struct CancelOnPanic<'a>(&'a Control<'a>);

impl Drop for CancelOnPanic<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.cancel();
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
    outcomes: [Result<Ended, UfidlError>; 2],
    first: Option<usize>,
    thread_ns: u64,
) -> Result<(Ended, RaceReport), UfidlError> {
    let [a, b] = outcomes;
    let (a, b) = (a?, b?);
    let reason = agreed(a.unknown, b.unknown);
    let report = RaceReport {
        answered: first.map(|i| arms[i].congruence),
        arms: [a.result.stats(), b.result.stats()],
        thread_ns,
    };
    let ended = if first == Some(1) { b } else { a };
    Ok((Ended::new(ended.result, reason), report))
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
    let (ended, report) = race(vc, limits, base)?;
    Ok((ended.result, report))
}

/// [`check_vc_cdcl_race`], with the reason when neither search answered.
pub(crate) fn race(
    vc: &RefinementVc,
    limits: SolveLimits,
    base: CdclOptions,
) -> Result<(Ended, RaceReport), UfidlError> {
    let limits = SolveLimits {
        max_learned_bytes: limits.max_learned_bytes / 2,
        ..limits
    };
    let arms = arms(base);
    let controls = [Control::new(None), Control::new(None)];
    let (send, results) = mpsc::sync_channel(2);
    thread::scope(|scope| {
        for (i, control) in controls.iter().enumerate() {
            let send = send.clone();
            let other = &controls[1 - i];
            let spawned = thread::Builder::new().spawn_scoped(scope, move || {
                let _cancel_other = CancelOnPanic(other);
                let start = Instant::now();
                let done = solo(vc, limits, arms[i], Some(control));
                // The receiver lives until both threads have ended.
                let _ = send.send((i, done, start.elapsed()));
            });
            if let Err(e) = spawned {
                // Stop an arm already started; the scope waits for it.
                controls[0].cancel();
                return Err(UfidlError(format!("{NO_THREAD}: {e}")));
            }
        }
        drop(send);
        let mut outcomes = [None, None];
        let (mut first, mut thread_ns) = (None, 0u64);
        while let Ok((i, done, time)) = results.recv() {
            thread_ns += u64::try_from(time.as_nanos()).unwrap_or(u64::MAX);
            if first.is_none() && !undecided(&done) {
                controls[1 - i].cancel();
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

/// Decide a [`RefinementVc`] with a portfolio of two searches that take
/// turns, so that one runs at any moment: complete congruence with the
/// options `base` on the calling thread, and early congruence with the
/// next seed on a second thread. The first answer is returned unchanged,
/// so the answer and its certificate are that search's own. At each
/// counted-work epoch, a root restart deterministically diversifies saved
/// phases and activities without discarding learned clauses or proofs.
/// Activity perturbations can reorder variables not bumped in roughly
/// the last 280 conflicts; recent conflict activity is retained.
///
/// Early congruence first works alone for a short probe, building its
/// search only then. Complete congruence then works alone for a head
/// start, and after that early congruence gets three units of work for
/// each of complete congruence's. Work is counted from each search's
/// decisions, pivoting, congruence steps and learned clauses, and turns
/// pass only at restarts, so the schedule, and with it the answer, is the
/// same on every run.
///
/// Both searches run under `limits.max_learned_bytes` together: complete
/// congruence may use all of it, and early congruence is dropped once the
/// two reach it. The deadline applies to the portfolio as a whole;
/// `limits.max_branches` and `limits.max_simplex_pivots` apply to each
/// search, so a portfolio may do up to twice the work those limits allow
/// one search. A search that reaches a limit leaves the other to go on
/// alone; if both do, the result is [`CheckResult::BudgetExceeded`] with
/// complete congruence's statistics. An error from either search is the
/// portfolio's error. Where the second thread cannot start, as in browser
/// WebAssembly, complete congruence runs alone with the same epoch policy.
/// It keeps short solo results, but has no early-congruence arm. A panic
/// in the second search makes the caller panic once both searches have
/// ended, without the original message; a panic in the first reaches the
/// caller unchanged.
///
/// The report's [`RaceReport::thread_ns`] is read from the clock only when
/// `timing` is on, and is zero otherwise, because browser WebAssembly has
/// no clock and reading it there traps.
pub(crate) fn check_vc_cdcl_portfolio(
    vc: &RefinementVc,
    limits: SolveLimits,
    base: CdclOptions,
    timing: bool,
) -> Result<(Ended, RaceReport), UfidlError> {
    let complete = CdclOptions {
        congruence: CongruenceMode::Complete,
        ..base
    };
    let arms = arms(complete);
    let turns = Turns::new(
        arms.map(|a| Weights::of(a.congruence)),
        limits.max_learned_bytes,
    );
    let controls = [
        Control::new(Some((&turns, 0))),
        Control::new(Some((&turns, 1))),
    ];
    let start = timing.then(Instant::now);
    let Some([first, second]) =
        take_turns(&turns, |i| solo(vc, limits, arms[i], Some(&controls[i])))
    else {
        return without_second_thread(vc, limits, arms[0], &turns, &controls[0], start);
    };
    let (a, b) = (first?, second?);
    let answered = [&a, &b].iter().position(|ended| ended.unknown.is_none());
    let reason = turns.reason([a.unknown, b.unknown]);
    let report = RaceReport {
        answered: answered.map(|i| arms[i].congruence),
        arms: [a.result.stats(), b.result.stats()],
        thread_ns: elapsed_ns(start),
    };
    let ended = if answered == Some(1) { b } else { a };
    Ok((Ended::new(ended.result, reason), report))
}

fn without_second_thread(
    vc: &RefinementVc,
    limits: SolveLimits,
    options: CdclOptions,
    turns: &Turns,
    control: &Control<'_>,
    start: Option<Instant>,
) -> Result<(Ended, RaceReport), UfidlError> {
    // No second thread: the remaining arm never waits for a turn.
    turns.finish(1, false);
    let done = solo(vc, limits, options, Some(control))?;
    let report = RaceReport {
        answered: done.unknown.is_none().then_some(CongruenceMode::Complete),
        arms: [done.result.stats(), CheckStats::default()],
        thread_ns: elapsed_ns(start),
    };
    Ok((done, report))
}

/// Run a portfolio's two searches in `turns`: `search(1)` on a second
/// scoped thread and `search(0)` on the calling thread, each from its
/// first turn. An arm that is never to run, because the other answered
/// first, ends at a limit with empty statistics. `None` when the second
/// thread cannot start, before either search ran. If the second search
/// panics, so does the caller, once the scope has waited for the thread;
/// the original panic message is not kept.
fn take_turns<F>(turns: &Turns, search: F) -> Option<[Result<Ended, UfidlError>; 2]>
where
    F: Fn(usize) -> Result<Ended, UfidlError> + Sync,
{
    let arm = |i: usize| {
        let _finish = FinishOnPanic(turns, i);
        let done = if turns.start(i) {
            let stats = CheckStats::default();
            let never_ran = CheckResult::BudgetExceeded { stats };
            Ok(Ended::new(never_ran, UnknownReason::NotRecorded))
        } else {
            search(i)
        };
        turns.finish(i, !undecided(&done));
        done
    };
    // The second search's result comes back over a channel and its thread
    // is joined when the scope ends, as a race's are. Joining its handle
    // would import `pthread_join`, which every start of the program would
    // then resolve; that saving holds only while no other code in the
    // program joins a thread handle.
    let (send, result) = mpsc::sync_channel(1);
    thread::scope(|scope| {
        let arm = &arm;
        let spawned = thread::Builder::new().spawn_scoped(scope, move || {
            // The receiver lives until this thread has ended.
            let _ = send.send(arm(1));
        });
        if spawned.is_err() {
            return None;
        }
        let first = arm(0);
        // A second search that sent nothing panicked; the scope waits for
        // its thread and then resumes this panic.
        let Ok(second) = result.recv() else {
            panic!("the second search of a portfolio panicked");
        };
        Some([first, second])
    })
}

/// Whether a search ended at a limit, with neither an answer nor an error.
fn undecided(done: &Result<Ended, UfidlError>) -> bool {
    done.as_ref().is_ok_and(|ended| ended.unknown.is_some())
}

/// The nanoseconds since `start`, or zero when the clock was not read.
pub(crate) fn elapsed_ns(start: Option<Instant>) -> u64 {
    start.map_or(0, |s| {
        u64::try_from(s.elapsed().as_nanos()).unwrap_or(u64::MAX)
    })
}

#[cfg(test)]
mod tests;
