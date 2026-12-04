//! Scoped workers with deterministic, private job ownership.
//!
//! Each phase assigns a fixed contiguous range to each worker. Publication is
//! written only by the controller; completion and waiting state belong to one
//! worker each. A phase waits for every assigned worker, including late wakes.
//! The persistent pool reserves all control storage before running any phase.

mod watch;

use std::any::Any;
use std::cell::{Cell, UnsafeCell};
use std::marker::PhantomData;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release, SeqCst};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::{Condvar, Mutex};

use watch::Watch;

/// One job's private state, isolated from every neighboring job's writes.
#[repr(C, align(64))]
pub(crate) struct Slot<T>(Mutex<T>);

impl<T> Slot<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(Mutex::new(value))
    }
    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard)
    }
    pub(crate) fn into_inner(self) -> T {
        self.0.into_inner().unwrap_or_else(|e| e.into_inner())
    }
}

fn job_range(jobs: usize, threads: usize, worker: usize) -> std::ops::Range<usize> {
    let each = jobs / threads;
    let extra = jobs % threads;
    let first = each * worker + extra.min(worker);
    first..first + each + usize::from(worker < extra)
}

/// Run disjoint job ranges on scoped threads. If spawning stops, the
/// controller runs the unstarted ranges; no started range is reassigned.
pub(crate) fn run(jobs: usize, threads: usize, work: &(dyn Fn(usize, usize) + Sync)) {
    let threads = threads.max(1).min(jobs.max(1));
    std::thread::scope(|scope| {
        let mut started = 1;
        for id in 1..threads {
            if std::thread::Builder::new()
                .spawn_scoped(scope, move || {
                    for job in job_range(jobs, threads, id) {
                        work(id, job);
                    }
                })
                .is_err()
            {
                break;
            }
            started += 1;
        }
        for id in std::iter::once(0).chain(started..threads) {
            for job in job_range(jobs, threads, id) {
                work(id, job);
            }
        }
    });
}

#[derive(Clone, Copy)]
struct Work(*const (dyn Fn(usize, usize) + Sync + 'static));

#[repr(C, align(64))]
struct Phase {
    word: AtomicU64,
}
const CLOSED: u64 = 1;

/// Controller-written phase metadata. Workers only read it after publication.
#[repr(C, align(64))]
struct Published {
    work: UnsafeCell<Option<Work>>,
    jobs: AtomicUsize,
    threads: AtomicUsize,
    stop: AtomicBool,
}

/// One worker's completion line; every other thread only reads it.
#[repr(C, align(64))]
struct Completion {
    done: AtomicU64,
    #[cfg(test)]
    allocations: AtomicUsize,
    worker_parked: AtomicBool,
}

const _: () = assert!(size_of::<Phase>() == 64 && align_of::<Phase>() == 64);
const _: () = assert!(size_of::<Published>() == 64 && align_of::<Published>() == 64);
const _: () = assert!(size_of::<Completion>() == 64 && align_of::<Completion>() == 64);

/// Cold blocking and panic state. Only this worker and the controller use it.
#[repr(C, align(64))]
struct Wait {
    lock: Mutex<()>,
    opened: Condvar,
    completed: Condvar,
    panic: Mutex<Option<Box<dyn Any + Send>>>,
    controller_parked: AtomicBool,
}

// Apple synchronization primitives occupy more cold storage than Linux's.
#[cfg(target_vendor = "apple")]
const _: () = assert!(size_of::<Wait>() == 128 && align_of::<Wait>() == 64);
#[cfg(not(target_vendor = "apple"))]
const _: () = assert!(size_of::<Wait>() == 64 && align_of::<Wait>() == 64);

struct Shared {
    phase: Phase,
    published: Published,
    completions: Box<[Completion]>,
    waits: Box<[Wait]>,
    watch: Watch,
}

// SAFETY: the controller changes `published.work` only between phases, after
// every assigned worker acknowledges completion. A worker reads it only after
// acquiring the new phase and before publishing its private completion word.
unsafe impl Sync for Shared {}

pub(crate) struct Pool<'a> {
    shared: &'a Shared,
    threads: usize,
    // A phase has one controller. A shared reference cannot enter another
    // thread or be captured by a Sync job that recursively opens a phase.
    _controller: PhantomData<Cell<()>>,
}

pub(crate) fn pool<R>(threads: usize, body: impl FnOnce(&Pool<'_>) -> R) -> R {
    pool_with(threads, Watch::detect(), body)
}

fn pool_with<R>(threads: usize, watch: Watch, body: impl FnOnce(&Pool<'_>) -> R) -> R {
    let threads = threads.max(1);
    let shared = Shared {
        phase: Phase {
            word: AtomicU64::new(CLOSED),
        },
        published: Published {
            work: UnsafeCell::new(None),
            jobs: AtomicUsize::new(0),
            threads: AtomicUsize::new(1),
            stop: AtomicBool::new(false),
        },
        completions: (0..threads)
            .map(|_| Completion {
                done: AtomicU64::new(CLOSED),
                #[cfg(test)]
                allocations: AtomicUsize::new(0),
                worker_parked: AtomicBool::new(false),
            })
            .collect(),
        waits: (0..threads)
            .map(|_| Wait {
                lock: Mutex::new(()),
                opened: Condvar::new(),
                completed: Condvar::new(),
                panic: Mutex::new(None),
                controller_parked: AtomicBool::new(false),
            })
            .collect(),
        watch,
    };
    std::thread::scope(|scope| {
        let mut started = 1;
        for id in 1..threads {
            let shared = &shared;
            if std::thread::Builder::new()
                .spawn_scoped(scope, move || worker(shared, id))
                .is_err()
            {
                break;
            }
            started += 1;
        }
        shared.published.threads.store(started, Relaxed);
        struct Stop<'a>(&'a Shared, usize);
        impl Drop for Stop<'_> {
            fn drop(&mut self) {
                self.0.published.stop.store(true, Relaxed);
                let word = self.0.phase.word.load(Relaxed);
                self.0.phase.word.store((word | 1) + 1, Release);
                for wait in &self.0.waits[1..self.1] {
                    let _guard = wait.lock.lock().unwrap_or_else(|e| e.into_inner());
                    wait.opened.notify_one();
                }
            }
        }
        let _stop = Stop(&shared, started);
        body(&Pool {
            shared: &shared,
            threads: started,
            _controller: PhantomData,
        })
    })
}

fn await_open(shared: &Shared, id: usize, seen: u64) -> u64 {
    let open = |word: u64| word != seen && word & 1 == 0;
    let mut word = seen;
    // Before the first phase there is no preceding job to keep warm. Park
    // until publication; subsequent phases retain the bounded watch.
    if seen != CLOSED
        && shared.watch.wait(&shared.phase, || {
            word = shared.phase.word.load(Acquire);
            open(word)
        })
    {
        return word;
    }
    let wait = &shared.waits[id];
    let completion = &shared.completions[id];
    let mut guard = wait.lock.lock().unwrap_or_else(|e| e.into_inner());
    completion.worker_parked.store(true, SeqCst);
    loop {
        word = shared.phase.word.load(SeqCst);
        if open(word) {
            completion.worker_parked.store(false, Relaxed);
            return word;
        }
        guard = wait.opened.wait(guard).unwrap_or_else(|e| e.into_inner());
    }
}

fn worker(shared: &Shared, id: usize) {
    let mut seen = CLOSED;
    loop {
        let phase = await_open(shared, id, seen);
        seen = phase;
        if shared.published.stop.load(Relaxed) {
            return;
        }
        // SAFETY: publication precedes the acquiring phase read. The
        // controller waits for this worker's completion before changing it.
        let work = unsafe { *shared.published.work.get() }.expect("an open phase has work");
        // SAFETY: the borrowed job outlives this worker's completion word.
        let work = unsafe { &*work.0 };
        #[cfg(test)]
        {
            let ((), allocations) = ergodis_test_alloc::counted(|| perform(shared, id, work));
            shared.completions[id]
                .allocations
                .fetch_add(allocations, Relaxed);
        }
        #[cfg(not(test))]
        perform(shared, id, work);
        shared.completions[id].done.store(phase, SeqCst);
        let wait = &shared.waits[id];
        if wait.controller_parked.load(SeqCst) {
            let _guard = wait.lock.lock().unwrap_or_else(|e| e.into_inner());
            wait.completed.notify_one();
        }
    }
}

fn perform(shared: &Shared, id: usize, work: &(dyn Fn(usize, usize) + Sync)) {
    let jobs = shared.published.jobs.load(Relaxed);
    let threads = shared.published.threads.load(Relaxed);
    for job in job_range(jobs, threads, id) {
        if let Err(panic) = catch_unwind(AssertUnwindSafe(|| work(id, job))) {
            shared.waits[id]
                .panic
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_or_insert(panic);
        }
    }
}

/// Retains the borrowed job until every published worker has finished, even
/// when the controller unwinds before waking them.
struct FinishPhase<'a> {
    pool: &'a Pool<'a>,
    phase: u64,
}

impl Drop for FinishPhase<'_> {
    fn drop(&mut self) {
        let shared = self.pool.shared;
        let phase = self.phase;
        if std::thread::panicking() {
            for wait in &shared.waits[1..self.pool.threads] {
                let _guard = wait.lock.lock().unwrap_or_else(|e| e.into_inner());
                wait.opened.notify_one();
            }
        }
        for id in 1..self.pool.threads {
            let completion = &shared.completions[id];
            let ready = || completion.done.load(Acquire) == phase;
            if !ready() && !shared.watch.wait(completion, ready) {
                let wait = &shared.waits[id];
                let mut guard = wait.lock.lock().unwrap_or_else(|e| e.into_inner());
                wait.controller_parked.store(true, SeqCst);
                while completion.done.load(SeqCst) != phase {
                    guard = wait
                        .completed
                        .wait(guard)
                        .unwrap_or_else(|e| e.into_inner());
                }
                wait.controller_parked.store(false, Relaxed);
            }
        }
        shared.phase.word.store(phase + 1, Release);
    }
}

impl Pool<'_> {
    pub(crate) fn threads(&self) -> usize {
        self.threads
    }
    pub(crate) fn run(&self, jobs: usize, work: &(dyn Fn(usize, usize) + Sync)) {
        if jobs == 0 {
            return;
        }
        if self.threads == 1 || jobs == 1 {
            for job in 0..jobs {
                work(0, job);
            }
            return;
        }
        let shared = self.shared;
        let erased: *const (dyn Fn(usize, usize) + Sync + '_) = work;
        // SAFETY: the job's borrow ends only after every assigned worker has
        // acknowledged the phase. FinishPhase enforces this during unwind too.
        let erased = unsafe {
            std::mem::transmute::<
                *const (dyn Fn(usize, usize) + Sync + '_),
                *const (dyn Fn(usize, usize) + Sync + 'static),
            >(erased)
        };
        // SAFETY: every worker of the preceding phase has completed.
        unsafe { *shared.published.work.get() = Some(Work(erased)) };
        shared.published.jobs.store(jobs, Relaxed);
        let phase = shared.phase.word.load(Relaxed) + 1;
        let finish = FinishPhase { pool: self, phase };
        shared.phase.word.store(phase, SeqCst);
        #[cfg(test)]
        tests::AFTER_PUBLISH.with(|hook| {
            if let Some(hook) = hook.take() {
                hook();
            }
        });
        for id in 1..self.threads {
            if shared.completions[id].worker_parked.load(SeqCst) {
                let wait = &shared.waits[id];
                let _guard = wait.lock.lock().unwrap_or_else(|e| e.into_inner());
                wait.opened.notify_one();
            }
        }
        perform(shared, 0, work);
        drop(finish);
        let mut first_panic = None;
        for wait in &shared.waits[..self.threads] {
            let panic = wait.panic.lock().unwrap_or_else(|e| e.into_inner()).take();
            if first_panic.is_none() {
                first_panic = panic;
            }
        }
        if let Some(panic) = first_panic {
            resume_unwind(panic);
        }
    }
    #[cfg(test)]
    pub(crate) fn worker_allocations(&self) -> usize {
        self.shared
            .completions
            .iter()
            .map(|c| c.allocations.load(Relaxed))
            .sum()
    }
}

#[cfg(test)]
mod tests;
