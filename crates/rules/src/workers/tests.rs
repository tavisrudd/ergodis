use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

#[test]
fn a_pool_cannot_be_shared_between_controllers() {
    trait AmbiguousIfSync<Marker> {
        fn check() {}
    }
    impl<T: ?Sized> AmbiguousIfSync<()> for T {}
    struct WhenSync;
    impl<T: ?Sized + Sync> AmbiguousIfSync<WhenSync> for T {}
    // If Pool becomes Sync, these implementations are ambiguous and the
    // test fails to compile. Privacy is not what enforces this check.
    let _ = <Pool<'static> as AmbiguousIfSync<_>>::check;
}

#[test]
fn ownership_ranges_cover_extreme_counts_without_overflow() {
    for jobs in [0, 1, 23, usize::MAX] {
        for threads in [1, 2, 5, 64] {
            let mut next = 0;
            for worker in 0..threads {
                let range = job_range(jobs, threads, worker);
                assert_eq!(range.start, next);
                assert!(range.end >= range.start);
                next = range.end;
            }
            assert_eq!(next, jobs);
        }
    }
}

#[test]
fn a_phase_waits_for_a_slow_owned_range() {
    pool_with(3, Watch::with(watch::Kind::Block, 0), |pool| {
        let jobs: Vec<AtomicU64> = (0..6).map(|_| AtomicU64::new(0)).collect();
        pool.run(6, &|worker, job| {
            if worker == 2 {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            jobs[job].fetch_add(1, Relaxed);
        });
        assert!(jobs.iter().all(|job| job.load(Relaxed) == 1));
    });
}

#[test]
fn multiple_job_panics_do_not_leak_into_the_next_phase() {
    pool(3, |pool| {
        assert!(std::panic::catch_unwind(AssertUnwindSafe(|| {
            pool.run(6, &|_, job| assert!(job != 1 && job != 4));
        }))
        .is_err());
        pool.run(6, &|_, _| {});
    });
}

#[test]
fn every_job_runs_once_on_any_thread_count() {
    for threads in [1, 2, 5, 16] {
        let runs: Vec<AtomicU64> = (0..37).map(|_| AtomicU64::new(0)).collect();
        run(runs.len(), threads, &|worker, job| {
            assert!(worker < threads);
            runs[job].fetch_add(1, Ordering::Relaxed);
        });
        assert!(runs.iter().all(|r| r.load(Ordering::Relaxed) == 1));
    }
    run(0, 4, &|_, _| unreachable!());
}

#[test]
fn a_pool_runs_every_job_of_every_phase_once_without_allocating() {
    for threads in [1, 2, 5] {
        let runs: Vec<AtomicU64> = (0..23).map(|_| AtomicU64::new(0)).collect();
        pool(threads, |pool| {
            assert!(pool.threads() >= 1 && pool.threads() <= threads);
            let active_threads = pool.threads();
            let ((), allocations) = ergodis_test_alloc::counted(|| {
                for phase in 0..50u64 {
                    pool.run(runs.len() - (phase as usize % 3), &|worker, job| {
                        assert!(worker < active_threads);
                        runs[job].fetch_add(1, Ordering::Relaxed);
                    });
                }
            });
            assert_eq!(allocations, 0);
            assert_eq!(pool.worker_allocations(), 0);
        });
        for (job, run) in runs.iter().enumerate() {
            let expected = (0..50).filter(|phase| job < 23 - phase % 3).count() as u64;
            assert_eq!(run.load(Ordering::Relaxed), expected);
        }
    }
}

#[test]
fn a_panic_in_a_pool_job_reaches_the_caller_and_releases_the_workers() {
    let caught = std::panic::catch_unwind(|| {
        pool(3, |pool| {
            pool.run(16, &|_, job| assert!(job != 9, "job nine"));
        })
    });
    assert!(caught.is_err());
    // The pool still works after a phase that panicked.
    pool(3, |pool| {
        let total = AtomicU64::new(0);
        let _ = std::panic::catch_unwind(AssertUnwindSafe(|| {
            pool.run(8, &|_, job| assert!(job != 3));
        }));
        pool.run(8, &|_, job| {
            total.fetch_add(job as u64, Ordering::Relaxed);
        });
        assert_eq!(total.load(Ordering::Relaxed), 28);
    });
}

#[test]
fn a_pool_that_runs_no_phase_stops_every_worker() {
    // Workers that start after the pool has already ended must still see
    // the end.
    for watch in watches() {
        for _ in 0..200 {
            pool_with(8, watch, |pool| assert!(pool.threads() <= 8));
        }
    }
}

/// The watch kinds this processor offers, each with a short and a long
/// bound.
fn watches() -> Vec<Watch> {
    let kinds = vec![watch::Kind::Block, watch::Kind::Spin];
    #[cfg(target_arch = "x86_64")]
    let mut kinds = kinds;
    #[cfg(target_arch = "x86_64")]
    {
        if watch::has_monitorx() {
            kinds.push(watch::Kind::Mwaitx);
        }
        if watch::has_waitpkg() {
            kinds.push(watch::Kind::Umwait);
        }
    }
    kinds
        .into_iter()
        .flat_map(|kind| [Watch::with(kind, 1), Watch::with(kind, 2_000)])
        .collect()
}

#[test]
fn every_watch_runs_every_job_of_every_phase_once() {
    for watch in watches() {
        for threads in [2, 5] {
            let runs: Vec<AtomicU64> = (0..19).map(|_| AtomicU64::new(0)).collect();
            pool_with(threads, watch, |pool| {
                let active_threads = pool.threads();
                for phase in 0..200u64 {
                    // Gaps of no time, a few microseconds and longer than
                    // the short bound, so that workers both watch and
                    // block between phases.
                    let gap = std::time::Duration::from_micros([0, 5, 300][phase as usize % 3]);
                    let start = std::time::Instant::now();
                    while start.elapsed() < gap {
                        std::hint::spin_loop();
                    }
                    pool.run(runs.len(), &|worker, job| {
                        assert!(worker < active_threads);
                        runs[job].fetch_add(1, Relaxed);
                    });
                }
            });
            assert!(
                runs.iter().all(|r| r.load(Relaxed) == 200),
                "{watch:?} on {threads} threads"
            );
        }
    }
}

#[test]
fn a_watch_sees_a_write_and_gives_up_after_its_bound() {
    #[repr(C, align(64))]
    struct Line(AtomicU64);
    let kinds: Vec<watch::Kind> = watches().iter().step_by(2).map(|w| w.kind()).collect();
    for kind in kinds {
        let line = Line(AtomicU64::new(0));
        let ready = || line.0.load(Acquire) != 0;
        // Nothing writes: the watch gives up once its bound passes, at
        // once for `Block`.
        let start = std::time::Instant::now();
        assert!(!Watch::with(kind, 100).wait(&line, ready));
        let elapsed = start.elapsed();
        assert!(elapsed < std::time::Duration::from_secs(1), "{kind:?}");
        if kind != watch::Kind::Block {
            assert!(elapsed >= std::time::Duration::from_micros(100), "{kind:?}");
        }
        if kind == watch::Kind::Block {
            continue;
        }
        // Another thread writes while this one watches with a bound far
        // longer than the write takes to arrive.
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_micros(200));
                line.0.store(1, Ordering::Release);
            });
            assert!(Watch::with(kind, 10_000_000).wait(&line, ready), "{kind:?}");
        });
    }
}

#[test]
fn a_slot_fills_a_cache_line() {
    assert_eq!(align_of::<Slot<u8>>(), 64);
    assert_eq!(size_of::<Slot<u8>>() % 64, 0);
}

thread_local! {
    pub(super) static AFTER_PUBLISH: Cell<Option<fn()>> = const { Cell::new(None) };
}

#[test]
fn a_controller_panic_waits_before_dropping_the_borrowed_job() {
    let completed = AtomicUsize::new(0);
    let completed_at_drop = AtomicUsize::new(0);
    // Keep the closure alive beyond the pool even on an unguarded unwind, so
    // this regression can fail without dereferencing an expired job pointer.
    let work = |worker, _| {
        if worker != 0 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            completed.fetch_add(1, Release);
        }
    };
    let result = catch_unwind(AssertUnwindSafe(|| {
        pool_with(3, Watch::with(watch::Kind::Block, 0), |pool| {
            assert_eq!(pool.threads(), 3);
            struct Borrowed<'a>(&'a AtomicUsize, &'a AtomicUsize);
            impl Drop for Borrowed<'_> {
                fn drop(&mut self) {
                    self.1.store(self.0.load(Acquire), Release);
                }
            }
            let _borrowed = Borrowed(&completed, &completed_at_drop);
            AFTER_PUBLISH.with(|hook| hook.set(Some(|| panic!("controller after publish"))));
            pool.run(3, &work);
        });
    }));
    assert!(result.is_err());
    assert_eq!(completed_at_drop.load(Acquire), 2);
}
