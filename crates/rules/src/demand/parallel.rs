//! The counting sort of a static direct index on several threads.
//!
//! The one-thread build counts each key's rows into a staggered offsets array,
//! scans it, and places every row at its key's cursor; within a key, rows keep
//! fact order. Here the facts are read in contiguous chunks, each chunk by one
//! worker at a time, and the key space is cut into buckets of `2^shift`
//! consecutive keys:
//!
//! 1. **Count.** Each chunk counts its rows per bucket.
//! 2. **Count the big buckets by key.** A bucket of more than
//!    [`BUCKET_ROWS`] rows is *big*, and each chunk counts its rows of big
//!    buckets per key. Big buckets are few because each holds many rows; a
//!    skewed key space, where a few keys hold most rows, makes them.
//! 3. **Plan.** On the calling thread: each bucket's first row, each chunk's
//!    cursor into each small bucket and into each key of a big one, and the
//!    offsets of every key of a big bucket.
//! 4. **Scatter.** The controller places each chunk at its cursors, in fact order.
//!    A row of a big bucket lands in its final place; a small bucket ends up
//!    holding its rows in fact order with its keys mixed.
//! 5. **Sort the small buckets.** Each small bucket is copied into the
//!    controller's buffer and placed back by a stable counting sort over its keys,
//!    which also writes those keys' offsets.
//!
//! Chunks keep fact order among themselves through their cursors and every
//! placement is stable, so a key's rows end in fact order and the offsets and
//! the placed rows are the one-thread build's, byte for byte. The facts are
//! read three times in all whatever the worker count, and the memory beyond
//! the one-thread build's is a few tables per chunk and one bucket buffer per
//! controller. Workers write only private counting tables that start on a
//! cache line and fill whole lines. The controller writes final rows and
//! offsets after joining workers, including every partial boundary line.

use super::{key_of, MAX_ARITY};
use crate::workers::{self, Slot};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Rows below which an index is built on the calling thread: thread start-up
/// and the extra passes over the facts cost more than they save.
pub(super) const MIN_ROWS: usize = 1 << 18;

/// Buckets the key space is cut into, at most: few enough that a chunk's
/// cursors stay in its core's cache during the scatter.
const BUCKETS: usize = 1 << 12;

/// Rows a small bucket holds at most, and so the rows of each worker's
/// sorting buffer.
const BUCKET_ROWS: usize = 1 << 18;

/// Chunks of facts per worker, so that a faster core can claim more of them.
const CHUNKS_PER_WORKER: usize = 4;

/// A table of `u32` that starts on a cache line and fills whole lines, so a
/// worker writing it shares no line with another worker's table.
struct Table {
    data: Vec<u32>,
    lane: usize,
    len: usize,
}

impl Table {
    fn zeroed(len: usize) -> Self {
        let per_line = 64 / size_of::<u32>();
        let data = vec![0u32; len.next_multiple_of(per_line) + per_line];
        let lane = (64 - data.as_ptr() as usize % 64) % 64 / size_of::<u32>();
        Self { data, lane, len }
    }

    fn get(&self) -> &[u32] {
        &self.data[self.lane..self.lane + self.len]
    }

    fn get_mut(&mut self) -> &mut [u32] {
        &mut self.data[self.lane..self.lane + self.len]
    }
}

/// One worker's sorting buffer and key counts for step 5.
struct Scratch {
    records: Vec<u32>,
    counts: Vec<u32>,
}

/// `values` as atomics, so that workers can write disjoint elements of it at
/// positions only the data decides. A relaxed store of an `AtomicU32` is a
/// plain store; the scope join that ends the writes orders them before any
/// later read.
pub(super) fn as_atomic(values: &mut [u32]) -> &[AtomicU32] {
    const _: () = assert!(
        size_of::<AtomicU32>() == size_of::<u32>() && align_of::<AtomicU32>() == align_of::<u32>()
    );
    // SAFETY: `AtomicU32` has the size and bit validity of `u32`, and the
    // assertion above pins its alignment to `u32`'s, so the cast describes the
    // same memory as the same number of valid values. The exclusive borrow of
    // `values` lasts as long as the returned view, so every access to the
    // memory in that time goes through the atomics.
    unsafe { &*(values as *mut [u32] as *const [AtomicU32]) }
}

/// `values` as atomics; see [`as_atomic`].
pub(super) fn as_atomic64(values: &mut [u64]) -> &[AtomicU64] {
    const _: () = assert!(
        size_of::<AtomicU64>() == size_of::<u64>() && align_of::<AtomicU64>() == align_of::<u64>()
    );
    // SAFETY: as in `as_atomic`: same size, bit validity and alignment, and
    // the exclusive borrow outlives the view.
    unsafe { &*(values as *mut [u64] as *const [AtomicU64]) }
}

/// The key a record sorts by: the key of its tuple, read from the record
/// itself when it is the tuple, or from the facts when it is a row number.
#[inline(always)]
fn record_key<const TUPLES: bool>(
    domain: u32,
    mask: u8,
    arity: usize,
    facts: &[u32],
    record: &[u32],
) -> u32 {
    let tuple = if TUPLES {
        record
    } else {
        let row = record[0] as usize;
        &facts[row * arity..row * arity + arity]
    };
    key_of(domain, mask, tuple) as u32
}

/// The staggered offsets of the one-thread build, and the rows placed into
/// `placed`: each row's tuple at stride `arity` when `TUPLES`, its row number
/// otherwise. `workers` is at least two and `keys` at most
/// `MAX_DIRECT_KEYS`.
#[allow(clippy::too_many_arguments)]
pub(super) fn counting_sort<const TUPLES: bool>(
    domain: u32,
    mask: u8,
    keys: usize,
    arity: usize,
    facts: &[u32],
    placed: &mut [u32],
    workers: usize,
) -> Vec<u32> {
    let rows = facts.len() / arity;
    let stride = if TUPLES { arity } else { 1 };
    // Keys `0 ..= keys`: the last has no rows, and its offset, at the end of
    // the array, is the row count.
    let key_count = keys + 1;
    let mut shift = 0u32;
    while key_count.div_ceil(1 << shift) > BUCKETS {
        shift += 1;
    }
    let width = 1usize << shift;
    let low = (width - 1) as u32;
    let buckets = key_count.div_ceil(width);
    let chunks = (workers * CHUNKS_PER_WORKER).min(rows).max(1);
    let chunk = |c: usize| &facts[rows * c / chunks * arity..rows * (c + 1) / chunks * arity];
    let first_row = |c: usize| rows * c / chunks;

    // 1. Rows per bucket, per chunk: every bucket routed to its own slot.
    let mut route: Vec<(u32, u32)> = (0..buckets as u32).map(|b| (b, 0)).collect();
    let coarse: Vec<Slot<Table>> = (0..chunks)
        .map(|_| Slot::new(Table::zeroed(buckets)))
        .collect();
    workers::run(chunks, workers, &|_, c| {
        coarse[c].with(|table| {
            count(
                domain,
                mask,
                arity,
                shift,
                &route,
                chunk(c),
                table.get_mut(),
            );
        });
    });
    let coarse: Vec<Table> = coarse.into_iter().map(Slot::into_inner).collect();
    let mut first = vec![0usize; buckets + 1];
    for b in 0..buckets {
        let total: usize = coarse.iter().map(|t| t.get()[b] as usize).sum();
        first[b + 1] = first[b] + total;
    }
    debug_assert_eq!(first[buckets], rows);

    // Where a row's key counts and is placed, by its bucket: slot
    // `route[b].0 + (key & route[b].1)`. A small bucket keeps its one slot,
    // `b`; a big one gets a slot per key from `buckets + fine`, `fine`
    // counting the fine slots before it. One table lookup rather than a branch
    // on the bucket's size, which the skewed inputs that make big buckets
    // would mispredict.
    let mut fine = 0usize;
    for b in 0..buckets {
        if first[b + 1] - first[b] > BUCKET_ROWS {
            route[b] = ((buckets + fine) as u32, low);
            fine += width;
        }
    }
    let slots = buckets + fine;

    // 2. Rows per key of every big bucket, per chunk. A row of a small bucket
    //    counts into its bucket's slot of this table, which nothing reads, so
    //    the loop needs no branch.
    let fine_counts: Vec<Table> = if fine == 0 {
        Vec::new()
    } else {
        let tables: Vec<Slot<Table>> = (0..chunks)
            .map(|_| Slot::new(Table::zeroed(slots)))
            .collect();
        let route = &route;
        workers::run(chunks, workers, &|_, c| {
            tables[c].with(|table| {
                count(domain, mask, arity, shift, route, chunk(c), table.get_mut());
            });
        });
        tables.into_iter().map(Slot::into_inner).collect()
    };

    // 3. Plan: every chunk's cursor in every slot, and the offsets of the
    //    keys of big buckets. A key's offset entry, `key + 1`, ends with the
    //    number of rows whose key is at most `key`.
    let mut offsets = vec![0u32; keys + 2];
    let mut cursors: Vec<Table> = (0..chunks).map(|_| Table::zeroed(slots)).collect();
    for b in 0..buckets {
        let (base, select) = route[b];
        let mut next = first[b];
        if select == 0 {
            for (cursor, count) in cursors.iter_mut().zip(&coarse) {
                cursor.get_mut()[b] = next as u32;
                next += count.get()[b] as usize;
            }
        } else {
            for k in 0..width.min(key_count - b * width) {
                let slot = base as usize + k;
                for (cursor, count) in cursors.iter_mut().zip(&fine_counts) {
                    cursor.get_mut()[slot] = next as u32;
                    next += count.get()[slot] as usize;
                }
                offsets[b * width + k + 1] = next as u32;
            }
        }
        debug_assert_eq!(next, first[b + 1]);
    }
    drop(fine_counts);
    drop(coarse);

    // Final output intervals can meet inside a cache line. The controller
    // owns every final scatter write, while counting remains worker-private.
    {
        let output = as_atomic(placed);
        for (c, cursor) in cursors.iter_mut().enumerate() {
            scatter::<TUPLES>(
                domain,
                mask,
                arity,
                shift,
                &route,
                chunk(c),
                first_row(c),
                cursor.get_mut(),
                output,
            );
        }
    }

    // 5. Sort each small bucket by key, stably, and write its offsets. Split
    //    `placed` and `offsets` into one contiguous bucket range per worker so
    //    workers sort disjoint slices in parallel without per-bucket mutexes.
    let mut jobs: Vec<(usize, &mut [u32], &mut [u32])> = Vec::with_capacity(buckets);
    let mut rest_placed = &mut placed[..];
    let mut rest_offsets = &mut offsets[1..];
    for b in 0..buckets {
        let (records, tail) = rest_placed.split_at_mut((first[b + 1] - first[b]) * stride);
        let (entries, tail_offsets) = rest_offsets.split_at_mut(width.min(key_count - b * width));
        if route[b].1 == 0 {
            jobs.push((b, records, entries));
        }
        rest_placed = tail;
        rest_offsets = tail_offsets;
    }
    let job_count = jobs.len();
    if job_count > 0 {
        let active = workers.min(job_count).max(1);
        let per_worker = job_count.div_ceil(active);
        let first_ref = &first;
        std::thread::scope(|scope| {
            let mut rest_jobs = jobs.as_mut_slice();
            for _ in 0..active {
                let take = rest_jobs.len().min(per_worker);
                let (mine, tail) = rest_jobs.split_at_mut(take);
                rest_jobs = tail;
                if mine.is_empty() {
                    break;
                }
                scope.spawn(move || {
                    let mut scratch = Scratch {
                        records: vec![0u32; BUCKET_ROWS * stride],
                        counts: vec![0u32; width + 1],
                    };
                    for (b, records, entries) in mine.iter_mut() {
                        sort_bucket::<TUPLES>(
                            domain,
                            mask,
                            arity,
                            facts,
                            (*b * width) as u32,
                            first_ref[*b] as u32,
                            records,
                            entries,
                            &mut scratch,
                        );
                    }
                });
            }
        });
    }
    offsets
}

/// Steps 1 and 2 for one chunk: count each tuple of `tuples` into the slot
/// `route` gives its key's bucket.
fn count(
    domain: u32,
    mask: u8,
    arity: usize,
    shift: u32,
    route: &[(u32, u32)],
    tuples: &[u32],
    counts: &mut [u32],
) {
    for tuple in tuples.chunks_exact(arity) {
        let key = key_of(domain, mask, tuple) as u32;
        let (base, select) = route[(key >> shift) as usize];
        counts[(base + (key & select)) as usize] += 1;
    }
}

/// Step 4 for one chunk, whose first row is `first_row`: place each row of
/// `tuples` at its slot's cursor and advance the cursor.
// Keep the tuple loop's register scope separate from the allocation/planning
// caller; one entry call per chunk precedes the row loop.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn scatter<const TUPLES: bool>(
    domain: u32,
    mask: u8,
    arity: usize,
    shift: u32,
    route: &[(u32, u32)],
    tuples: &[u32],
    first_row: usize,
    cursors: &mut [u32],
    output: &[AtomicU32],
) {
    for (offset, tuple) in tuples.chunks_exact(arity).enumerate() {
        let key = key_of(domain, mask, tuple) as u32;
        let (base, select) = route[(key >> shift) as usize];
        let cursor = &mut cursors[(base + (key & select)) as usize];
        let at = *cursor as usize;
        *cursor += 1;
        if TUPLES {
            // An element loop over a bounded array rather than a slice copy,
            // which over a runtime arity lowers to a libc `memcpy` per tuple.
            let destination = &output[at * arity..at * arity + arity];
            for column in 0..MAX_ARITY {
                if column < arity {
                    destination[column].store(tuple[column], Ordering::Relaxed);
                }
            }
        } else {
            output[at].store((first_row + offset) as u32, Ordering::Relaxed);
        }
    }
}

/// Step 5 for one small bucket: `records` holds its rows in fact order, keys
/// mixed; leave them grouped by key, each key's rows still in fact order, and
/// set each key's offset entry in `entries`, which starts at the bucket's
/// first key, `first_key`. The bucket starts at output row `first_row`.
// This entry is one bucket, with its buffer prepared before the row loops.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn sort_bucket<const TUPLES: bool>(
    domain: u32,
    mask: u8,
    arity: usize,
    facts: &[u32],
    first_key: u32,
    first_row: u32,
    records: &mut [u32],
    entries: &mut [u32],
    scratch: &mut Scratch,
) {
    let stride = if TUPLES { arity } else { 1 };
    let copy = &mut scratch.records[..records.len()];
    copy.copy_from_slice(records);
    // `counts[k + 1]` counts key `first_key + k`; the scan then leaves
    // `counts[k]` at the first local row of that key.
    let counts = &mut scratch.counts[..entries.len() + 1];
    counts.fill(0);
    for record in copy.chunks_exact(stride) {
        let key = record_key::<TUPLES>(domain, mask, arity, facts, record) - first_key;
        counts[key as usize + 1] += 1;
    }
    for k in 1..counts.len() {
        counts[k] += counts[k - 1];
    }
    for (entry, &end) in entries.iter_mut().zip(&counts[1..]) {
        *entry = first_row + end;
    }
    for record in copy.chunks_exact(stride) {
        let key = record_key::<TUPLES>(domain, mask, arity, facts, record) - first_key;
        let cursor = &mut counts[key as usize];
        let at = *cursor as usize * stride;
        *cursor += 1;
        let destination = &mut records[at..at + stride];
        for column in 0..MAX_ARITY {
            if column < stride {
                destination[column] = record[column];
            }
        }
    }
}

#[cfg(test)]
mod tests;
