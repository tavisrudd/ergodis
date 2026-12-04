use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct SumKernel {
    constructions: AtomicUsize,
}

impl RootKernel for SumKernel {
    type Root = u32;
    type Worker = u64;
    type Output = u64;

    fn create_worker(&self) -> Self::Worker {
        self.constructions.fetch_add(1, Ordering::Relaxed);
        0
    }

    fn evaluate(
        &self,
        worker: &mut Self::Worker,
        ordinal: RootOrdinal,
        root: &Self::Root,
    ) -> Self::Output {
        *worker += 1;
        u64::from(*root) + u64::from(ordinal.0)
    }
}

#[test]
fn stable_ordinals_survive_parallel_regrouping() {
    let roots = [10, 20, 30, 40, 50];
    let serial = reduce_roots(&SumKernel::default(), &roots, 1, || 0, |a, b| a + b).unwrap();
    assert_eq!(serial, 160);
    #[cfg(feature = "parallel")]
    assert_eq!(
        reduce_roots(&SumKernel::default(), &roots, 4, || 0, |a, b| a + b).unwrap(),
        serial
    );
}

#[cfg(feature = "parallel")]
#[test]
fn serial_and_parallel_root_callbacks_allocate_nothing() {
    let roots = [10, 20, 30, 40, 50];
    let ((serial, parallel), events) = ergodis_test_alloc::measure_allocations(|| {
        let serial = reduce_roots(&SumKernel::default(), &roots, 1, || 0, |a, b| a + b).unwrap();
        let parallel = reduce_roots(&SumKernel::default(), &roots, 3, || 0, |a, b| a + b).unwrap();
        (serial, parallel)
    });
    assert_eq!(serial, parallel);
    assert_eq!(events, Default::default());
}

#[cfg(feature = "parallel")]
#[test]
fn worker_constructions_are_bounded_by_threads() {
    let kernel = SumKernel::default();
    let roots = [1; 768];
    reduce_roots(&kernel, &roots, 4, || 0, |a, b| a + b).unwrap();
    let constructions = kernel.constructions.load(Ordering::Relaxed);
    assert!(
        constructions <= 4,
        "constructed {constructions} workers for four threads"
    );
}

struct OrderedKernel;

impl RootKernel for OrderedKernel {
    type Root = u32;
    type Worker = (std::thread::ThreadId, std::rc::Rc<std::cell::Cell<u64>>);
    type Output = [u64; 2];

    fn create_worker(&self) -> Self::Worker {
        (std::thread::current().id(), std::rc::Rc::default())
    }

    fn evaluate(
        &self,
        worker: &mut Self::Worker,
        ordinal: RootOrdinal,
        root: &Self::Root,
    ) -> Self::Output {
        assert_eq!(worker.0, std::thread::current().id());
        worker.1.set(worker.1.get() + 1);
        // Deliberately uneven useful work; the output stays independent of
        // which worker claims a root and of previous roots on that worker.
        let mut value = u64::from(*root);
        for _ in 0..*root {
            value = std::hint::black_box(value.wrapping_mul(3).wrapping_add(1));
        }
        [value.wrapping_add(u64::from(ordinal.0)), 31]
    }
}

fn concatenate(left: [u64; 2], right: [u64; 2]) -> [u64; 2] {
    [
        left[0].wrapping_mul(right[1]).wrapping_add(right[0]),
        left[1].wrapping_mul(right[1]),
    ]
}

#[test]
fn associative_noncommutative_reduction_preserves_root_order() {
    let roots: Vec<_> = (0..257).map(|ordinal| (ordinal * 13) % 31).collect();
    let serial = reduce_roots(&OrderedKernel, &roots, 1, || [0, 1], concatenate).unwrap();
    assert_ne!(concatenate([2, 31], [3, 31]), concatenate([3, 31], [2, 31]));
    #[cfg(feature = "parallel")]
    for threads in [2, 3, 4, 8] {
        let mut executor = RootExecutor::new(threads).unwrap();
        for _ in 0..4 {
            assert_eq!(
                executor
                    .reduce(&OrderedKernel, &roots, || [0, 1], concatenate)
                    .unwrap(),
                serial
            );
        }
    }
    assert_ne!(serial, [0, 1]);
}

#[cfg(feature = "parallel")]
#[test]
fn repeated_parallel_loops_allocate_nothing_after_worker_setup() {
    let roots = [7; 257];
    let mut executor = RootExecutor::new(4).unwrap();
    let kernel = OrderedKernel;
    let expected = reduce_roots(&kernel, &roots, 1, || [0, 1], concatenate).unwrap();
    let (_, events) = ergodis_test_alloc::measure_allocations(|| {
        for _ in 0..8 {
            assert_eq!(
                executor
                    .reduce(&kernel, &roots, || [0, 1], concatenate)
                    .unwrap(),
                expected
            );
        }
    });
    assert_eq!(events, Default::default());
}

#[test]
fn empty_and_small_root_sets_keep_identity_and_ordinals() {
    for threads in [1, 4] {
        #[cfg(not(feature = "parallel"))]
        if threads != 1 {
            continue;
        }
        for roots in [&[][..], &[10][..], &[10, 20][..]] {
            let kernel = SumKernel::default();
            let expected = roots
                .iter()
                .enumerate()
                .map(|(i, &value)| u64::from(value) + i as u64)
                .sum::<u64>();
            assert_eq!(
                reduce_roots(&kernel, roots, threads, || 0, |a, b| a + b).unwrap(),
                expected
            );
            assert!(kernel.constructions.load(Ordering::Relaxed) <= threads);
        }
    }
    assert!(matches!(
        RootExecutor::new(0),
        Err(RootExecutionError::ZeroThreads)
    ));
    #[cfg(not(feature = "parallel"))]
    assert!(matches!(
        RootExecutor::new(2),
        Err(RootExecutionError::ParallelFeatureRequired)
    ));
}

#[cfg(feature = "parallel")]
#[test]
fn worker_setup_unwind_releases_other_threads() {
    struct FailingKernel(AtomicUsize);
    impl RootKernel for FailingKernel {
        type Root = u32;
        type Worker = ();
        type Output = u64;
        fn create_worker(&self) {
            assert_ne!(
                self.0.fetch_add(1, Ordering::Relaxed),
                0,
                "worker setup failure"
            );
        }
        fn evaluate(&self, _: &mut (), _: RootOrdinal, _: &u32) -> u64 {
            1
        }
    }
    assert!(std::panic::catch_unwind(|| {
        reduce_roots(
            &FailingKernel(AtomicUsize::new(0)),
            &[0; 8],
            4,
            || 0,
            |a, b| a + b,
        )
    })
    .is_err());
}
