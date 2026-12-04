//! Domain-neutral execution of independent search roots.
//!
//! A kernel creates one worker-local workspace per participating thread.  The
//! hot root callback receives a stable ordinal and never touches the scheduler,
//! allocator, serializer, or another worker's state.

use thiserror::Error;

#[cfg(test)]
use ergodis_test_alloc::HotLoopAllocationGuard;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct RootOrdinal(pub u32);

const _: () = assert!(size_of::<RootOrdinal>() == 4 && align_of::<RootOrdinal>() == 4);

pub trait RootKernel: Sync {
    type Root: Sync;
    type Worker;
    type Output: Send;

    fn create_worker(&self) -> Self::Worker;
    fn evaluate(
        &self,
        worker: &mut Self::Worker,
        ordinal: RootOrdinal,
        root: &Self::Root,
    ) -> Self::Output;
}

pub fn reduce_roots<K, A, Identity, Reduce>(
    kernel: &K,
    roots: &[K::Root],
    threads: usize,
    identity: Identity,
    reduce: Reduce,
) -> Result<A, RootExecutionError>
where
    K: RootKernel<Output = A>,
    A: Send,
    Identity: Fn() -> A + Send + Sync,
    Reduce: Fn(A, A) -> A + Send + Sync,
{
    if threads == 0 {
        return Err(RootExecutionError::ZeroThreads);
    }
    check_root_ordinals(roots.len())?;
    if threads == 1 {
        return Ok(reduce_serial_roots(kernel, roots, identity, reduce));
    }
    RootExecutor::new(threads)?.reduce(kernel, roots, identity, reduce)
}

/// Owns the worker threads so repeated root reductions can reuse their pool.
/// Scratch is constructed on each participating thread before root evaluation.
pub struct RootExecutor {
    threads: usize,
    #[cfg(feature = "parallel")]
    pool: Option<rayon::ThreadPool>,
}

impl RootExecutor {
    pub fn new(threads: usize) -> Result<Self, RootExecutionError> {
        if threads == 0 {
            return Err(RootExecutionError::ZeroThreads);
        }
        #[cfg(feature = "parallel")]
        {
            let pool = if threads == 1 {
                None
            } else {
                Some(
                    rayon::ThreadPoolBuilder::new()
                        .num_threads(threads)
                        .build()
                        .map_err(|error| RootExecutionError::ThreadPool(error.to_string()))?,
                )
            };
            Ok(Self { threads, pool })
        }
        #[cfg(not(feature = "parallel"))]
        {
            if threads > 1 {
                return Err(RootExecutionError::ParallelFeatureRequired);
            }
            Ok(Self { threads })
        }
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Combines outputs in root-ordinal order. The reducer must be associative
    /// with `identity()` as its identity element; commutativity is not required.
    pub fn reduce<K, A, Identity, Reduce>(
        &mut self,
        kernel: &K,
        roots: &[K::Root],
        identity: Identity,
        reduce: Reduce,
    ) -> Result<A, RootExecutionError>
    where
        K: RootKernel<Output = A>,
        A: Send,
        Identity: Fn() -> A + Send + Sync,
        Reduce: Fn(A, A) -> A + Send + Sync,
    {
        check_root_ordinals(roots.len())?;
        if self.threads == 1 {
            return Ok(reduce_serial_roots(kernel, roots, identity, reduce));
        }
        #[cfg(feature = "parallel")]
        {
            reduce_parallel_roots(
                self.pool.as_ref().expect("parallel executor pool"),
                kernel,
                roots,
                identity,
                reduce,
            )
        }
        #[cfg(not(feature = "parallel"))]
        Err(RootExecutionError::ParallelFeatureRequired)
    }
}

fn check_root_ordinals(count: usize) -> Result<(), RootExecutionError> {
    if count > u32::MAX as usize {
        return Err(RootExecutionError::TooManyRoots(count));
    }
    Ok(())
}

fn reduce_serial_roots<K, A, Identity, Reduce>(
    kernel: &K,
    roots: &[K::Root],
    identity: Identity,
    reduce: Reduce,
) -> A
where
    K: RootKernel<Output = A>,
    Identity: Fn() -> A,
    Reduce: Fn(A, A) -> A,
{
    let mut worker = kernel.create_worker();
    let mut aggregate = identity();
    for (ordinal, root) in roots.iter().enumerate() {
        let output = {
            #[cfg(test)]
            let _allocation_guard = HotLoopAllocationGuard::enter();
            kernel.evaluate(&mut worker, RootOrdinal(ordinal as u32), root)
        };
        aggregate = reduce(aggregate, output);
    }
    aggregate
}

// Keep scheduler stack alignment and setup out of serial reductions.
#[cfg(feature = "parallel")]
#[inline(never)]
fn reduce_parallel_roots<K, A, Identity, Reduce>(
    pool: &rayon::ThreadPool,
    kernel: &K,
    roots: &[K::Root],
    identity: Identity,
    reduce: Reduce,
) -> Result<A, RootExecutionError>
where
    K: RootKernel<Output = A>,
    A: Send,
    Identity: Fn() -> A + Send + Sync,
    Reduce: Fn(A, A) -> A + Send + Sync,
{
    use std::sync::atomic::Ordering;
    if roots.is_empty() {
        return Ok(identity());
    }
    // Resolve coarse partitioning once. More chunks than workers keep
    // uneven roots balanced without moving or reconstructing scratch.
    let chunk_size = roots
        .len()
        .div_ceil(pool.current_num_threads().saturating_mul(8));
    let chunk_count = roots.len().div_ceil(chunk_size);
    let next = ChunkCursor(std::sync::atomic::AtomicUsize::new(0));
    let ready = std::sync::Barrier::new(pool.current_num_threads());
    #[cfg(test)]
    let allocation_measurement = ergodis_test_alloc::current_measurement();
    let partials = pool.broadcast(|_| {
        let prepared = WorkerSetup(&ready);
        let mut worker = kernel.create_worker();
        let mut partials = Vec::with_capacity(chunk_count);
        // All scratch and output capacity exists before any root runs.
        drop(prepared);
        {
            #[cfg(test)]
            let _allocation_guard = HotLoopAllocationGuard::enter_for(&allocation_measurement);
            loop {
                // Only chunk boundaries claim work; callbacks touch no
                // scheduler state. Each result stays in its owner's vector.
                let chunk = next.0.fetch_add(1, Ordering::Relaxed);
                if chunk >= chunk_count {
                    break;
                }
                let start = chunk * chunk_size;
                let end = start + chunk_size.min(roots.len() - start);
                let mut aggregate = identity();
                for (offset, root) in roots[start..end].iter().enumerate() {
                    let output =
                        kernel.evaluate(&mut worker, RootOrdinal((start + offset) as u32), root);
                    aggregate = reduce(aggregate, output);
                }
                partials.push((start, aggregate));
            }
        }
        partials
    });
    let mut ordered: Vec<_> = partials.into_iter().flatten().collect();
    ordered.sort_unstable_by_key(|(ordinal, _)| *ordinal);
    Ok(ordered
        .into_iter()
        .fold(identity(), |aggregate, (_, output)| {
            reduce(aggregate, output)
        }))
}

// The scheduler's single chunk-claim line shares no worker-written data.
#[cfg(feature = "parallel")]
#[repr(C, align(64))]
struct ChunkCursor(std::sync::atomic::AtomicUsize);

#[cfg(feature = "parallel")]
const _: () = assert!(size_of::<ChunkCursor>() == 64 && align_of::<ChunkCursor>() == 64);

// Arrive even if a worker factory unwinds, so the other pool threads can exit.
#[cfg(feature = "parallel")]
struct WorkerSetup<'a>(&'a std::sync::Barrier);

#[cfg(feature = "parallel")]
impl Drop for WorkerSetup<'_> {
    fn drop(&mut self) {
        self.0.wait();
    }
}

#[derive(Debug, Error)]
pub enum RootExecutionError {
    #[error("thread count must be positive")]
    ZeroThreads,
    #[error("root count {0} exceeds the stable u32 ordinal space")]
    TooManyRoots(usize),
    #[cfg(feature = "parallel")]
    #[error("cannot create root worker pool: {0}")]
    ThreadPool(String),
    #[cfg(not(feature = "parallel"))]
    #[error("thread counts above one require the parallel feature")]
    ParallelFeatureRequired,
}

#[cfg(test)]
mod tests;
