//! Test-only allocation instrumentation for solve-loop invariants, and the
//! deterministic generator and the stopping rule shared by unit tests.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

struct HotLoopCountingAllocator;

thread_local! {
    static PEAK_ACTIVE:Cell<bool> = const {Cell::new(false)};
    static LIVE:Cell<isize> = const {Cell::new(0)};
    static PEAK:Cell<isize> = const {Cell::new(0)};
}
fn live(change: isize) {
    let _ = PEAK_ACTIVE.try_with(|active| {
        if active.get() {
            LIVE.with(|v| {
                let next = v.get() + change;
                v.set(next);
                PEAK.with(|p| p.set(p.get().max(next)));
            });
        }
    });
}
/// Maximum additional live bytes above the caller's pre-call heap baseline.
/// Reallocations conservatively include old and replacement storage together.
/// Independent of allocation-event scopes, so nested hot-loop checks preserve it.
pub fn peak_bytes<T>(run: impl FnOnce() -> T) -> (T, usize) {
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            PEAK_ACTIVE.with(|v| v.set(false));
        }
    }
    LIVE.with(|v| v.set(0));
    PEAK.with(|v| v.set(0));
    PEAK_ACTIVE.with(|v| v.set(true));
    let guard = Guard;
    let result = run();
    drop(guard);
    (result, PEAK.with(|p| p.get() as usize))
}

/// The most live bytes so far in the [`peak_bytes`] that is running.
pub fn peak_so_far() -> usize {
    PEAK.with(|peak| peak.get() as usize)
}

const ALLOCATIONS: usize = 0;
const REALLOCATIONS: usize = 1;
const DEALLOCATIONS: usize = 2;
const GUARDS: usize = 3;
#[derive(Default)]
struct EventCounters([AtomicU64; 4]);

thread_local! {
    static CURRENT_MEASUREMENT: RefCell<AllocationMeasurement> = const { RefCell::new(AllocationMeasurement(None)) };
    static HOT_LOOP_MEASUREMENT: RefCell<AllocationMeasurement> = const { RefCell::new(AllocationMeasurement(None)) };
}

fn count_hot_loop_event<const EVENT: usize>() {
    let _ = HOT_LOOP_MEASUREMENT.try_with(|measurement| {
        if let Ok(measurement) = measurement.try_borrow() {
            if let Some(counters) = &measurement.0 {
                counters.0[EVENT].fetch_add(1, Ordering::Relaxed);
            }
        }
    });
}

// SAFETY: calls forward the original System pointers and layouts unchanged;
// counting uses atomics and nonallocating thread-local borrows.
unsafe impl GlobalAlloc for HotLoopCountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_hot_loop_event::<ALLOCATIONS>();
        live(layout.size() as isize);
        // SAFETY: the caller's valid layout is forwarded unchanged to System.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_hot_loop_event::<ALLOCATIONS>();
        live(layout.size() as isize);
        // SAFETY: the caller's valid layout is forwarded unchanged to System.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count_hot_loop_event::<DEALLOCATIONS>();
        live(-(layout.size() as isize));
        // SAFETY: the pointer and layout describe the original System allocation.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_hot_loop_event::<REALLOCATIONS>();
        // Conservatively include both buffers while a relocating realloc copies.
        live(new_size as isize);
        // SAFETY: the original System pointer, layout and new size are forwarded unchanged.
        let replacement = unsafe { System.realloc(ptr, layout, new_size) };
        live(
            -(if replacement.is_null() {
                new_size
            } else {
                layout.size()
            } as isize),
        );
        replacement
    }
}

#[global_allocator]
static HOT_LOOP_ALLOCATOR: HotLoopCountingAllocator = HotLoopCountingAllocator;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AllocationEvents {
    pub allocations: u64,
    pub reallocations: u64,
    pub deallocations: u64,
}

#[derive(Clone, Default)]
pub struct AllocationMeasurement(Option<Arc<EventCounters>>);

impl AllocationMeasurement {
    fn new() -> Self {
        Self(Some(Arc::new(EventCounters::default())))
    }
    fn events(&self) -> AllocationEvents {
        let counters = self.0.as_ref().expect("active allocation measurement");
        AllocationEvents {
            allocations: counters.0[ALLOCATIONS].load(Ordering::Relaxed),
            reallocations: counters.0[REALLOCATIONS].load(Ordering::Relaxed),
            deallocations: counters.0[DEALLOCATIONS].load(Ordering::Relaxed),
        }
    }
    fn enter(&self) -> MeasurementScope {
        MeasurementScope {
            previous: CURRENT_MEASUREMENT.with(|current| current.replace(self.clone())),
        }
    }
    pub fn scope<T>(&self, operation: impl FnOnce() -> T) -> T {
        let _restore = self.enter();
        operation()
    }
}

struct MeasurementScope {
    previous: AllocationMeasurement,
}

impl Drop for MeasurementScope {
    fn drop(&mut self) {
        let _ = CURRENT_MEASUREMENT
            .try_with(|current| current.replace(std::mem::take(&mut self.previous)));
    }
}

pub fn current_measurement() -> AllocationMeasurement {
    CURRENT_MEASUREMENT.with(|current| current.borrow().clone())
}

pub struct HotLoopAllocationGuard {
    previous: AllocationMeasurement,
}

impl HotLoopAllocationGuard {
    pub fn enter() -> Self {
        Self::enter_for(&current_measurement())
    }

    pub fn enter_for(measurement: &AllocationMeasurement) -> Self {
        if let Some(counters) = &measurement.0 {
            counters.0[GUARDS].fetch_add(1, Ordering::Relaxed);
        }
        Self {
            previous: HOT_LOOP_MEASUREMENT.with(|current| current.replace(measurement.clone())),
        }
    }
}

impl Drop for HotLoopAllocationGuard {
    fn drop(&mut self) {
        let _ = HOT_LOOP_MEASUREMENT
            .try_with(|current| current.replace(std::mem::take(&mut self.previous)));
    }
}

/// Count events inside the hot-loop guards `operation` enters; panics when it
/// enters none, because the measurement would then count nothing.
pub fn measure_allocations<T>(operation: impl FnOnce() -> T) -> (T, AllocationEvents) {
    let measurement = AllocationMeasurement::new();
    let result = measurement.scope(operation);
    let counters = measurement
        .0
        .as_ref()
        .expect("active allocation measurement");
    assert_ne!(
        counters.0[GUARDS].load(Ordering::Relaxed),
        0,
        "no hot-loop allocation guard was entered"
    );
    (result, measurement.events())
}

/// Measure one caller-thread region. Worker threads explicitly enter the
/// same measurement with [`HotLoopAllocationGuard::enter_for`].
pub fn measure_current_thread_allocations<T>(
    operation: impl FnOnce() -> T,
) -> (T, AllocationEvents) {
    measure_allocations(|| {
        let _guard = HotLoopAllocationGuard::enter();
        operation()
    })
}

pub fn counted<T>(operation: impl FnOnce() -> T) -> (T, usize) {
    let (value, events) = measure_current_thread_allocations(operation);
    (value, (events.allocations + events.reallocations) as usize)
}

thread_local! {
    static TRACKING: RefCell<Option<(AllocationMeasurement, MeasurementScope, HotLoopAllocationGuard)>> = const { RefCell::new(None) };
}

/// Select the same measurement engine for callers with separate boundaries.
pub fn begin_tracking() {
    end_tracking();
    let measurement = AllocationMeasurement::new();
    let scope = measurement.enter();
    let guard = HotLoopAllocationGuard::enter_for(&measurement);
    TRACKING.with(|tracking| tracking.replace(Some((measurement, scope, guard))));
}

pub fn end_tracking() -> usize {
    TRACKING
        .with(|tracking| tracking.take())
        .map_or(0, |(measurement, scope, guard)| {
            let events = measurement.events();
            drop(guard);
            drop(scope);
            (events.allocations + events.reallocations) as usize
        })
}

/// Deterministic 64-bit xorshift generator (shifts 13, 7, 17) for reproducible
/// unit-test inputs. The field is the state: start it from any nonzero seed,
/// which gives the full period of `2^64 - 1`. Zero is a fixed point, so a zero
/// seed yields only zeros.
///
/// Linking this crate installs its counting global allocator, so code that
/// measures time, instructions or memory must not take the generator from here.
pub struct XorShift(pub u64);

impl XorShift {
    /// Advance the state and return it; never zero for a nonzero seed.
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A value in `0..n`, by remainder; `n` must be nonzero.
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
}

/// For work that asks whether to go on, with the size of what comes next: says
/// yes `questions` times and then no. Asked again, it fails the test.
pub fn stop_after(questions: usize) -> impl FnMut(u64) -> bool {
    let mut answers = std::iter::repeat_n(true, questions).chain([false]);
    move |_| answers.next().expect("asked again after a no")
}

#[cfg(test)]
mod tests;
