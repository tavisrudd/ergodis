//! Bounded beam witnesses. Discarding a state never establishes a lower bound.
use std::cmp::{Ordering, Reverse};

const LANES: usize = 4;
const TASKS: usize = 63;
const WIDTH: usize = 1024;
const CANDIDATES: usize = 131_072;
const TABLE: usize = CANDIDATES * 2;
const ATTEMPTS: u32 = 16_777_216;
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct State {
    supply: u64,
    mask: u64,
    work: u32,
    tails: u32,
    previous: u32,
    bound: u16,
    _pad: u16,
}
const _: () = assert!(std::mem::size_of::<State>() == 32 && std::mem::align_of::<State>() == 8);

impl State {
    #[inline(always)]
    fn compare(&self, other: &Self) -> Ordering {
        (
            self.bound,
            self.work,
            Reverse(self.supply),
            self.tails,
            self.mask,
        )
            .cmp(&(
                other.bound,
                other.work,
                Reverse(other.supply),
                other.tails,
                other.mask,
            ))
    }
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Trace {
    mask: u64,
    previous: u32,
    _pad: u32,
}
const _: () = assert!(std::mem::size_of::<Trace>() == 16 && std::mem::align_of::<Trace>() == 8);

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Bucket {
    index: u32,
    epoch: u32,
}
const _: () = assert!(std::mem::size_of::<Bucket>() == 8 && std::mem::align_of::<Bucket>() == 4);

#[repr(C, align(64))]
struct Frames {
    masks: [u64; TASKS + 1],
    loads: [[u32; LANES]; TASKS + 1],
    next: [u16; TASKS + 1],
    ready: [u16; TASKS + 1],
}
const _: () =
    assert!(std::mem::size_of::<Frames>() == 1792 && std::mem::align_of::<Frames>() == 64);

struct Input<'a, const DIMENSIONS: usize> {
    parents: &'a [u64],
    loads: &'a [[u32; LANES]],
    tail: &'a [u32],
    scaled: &'a [u64],
    capacity: &'a [u32; LANES],
}

impl<const DIMENSIONS: usize> Input<'_, DIMENSIONS> {
    #[inline(always)]
    fn score(&self, mask: u64, previous: u32) -> State {
        let mut mass = [0u32; LANES];
        let mut chain = 0;
        let mut tails = 0;
        let mut supply = 0;
        for task in 0..self.parents.len() {
            if mask >> task & 1 != 0 {
                continue;
            }
            chain = chain.max(self.tail[task]);
            tails += self.tail[task];
            for (value, load) in mass.iter_mut().zip(self.loads[task]) {
                *value += load;
            }
            if self.parents[task] & mask == self.parents[task] {
                supply += self.scaled[task];
            }
        }
        let mut work = 0;
        for (dimension, &load) in mass[..DIMENSIONS].iter().enumerate() {
            chain = chain.max(load.div_ceil(self.capacity[dimension]));
            work += load;
        }
        State {
            supply,
            mask,
            work,
            tails,
            previous,
            bound: chain as u16,
            _pad: 0,
        }
    }
}

/// Try a feasible schedule at `horizon`, within fixed storage and work budgets.
/// Only success changes the incumbent; exhaustion and beam truncation prove
/// nothing. Every retained state carries an original-task reconstruction.
#[cold]
#[inline(never)]
pub(super) fn schedule(
    required: &[&[u32]],
    loads: &[[u32; LANES]],
    tail: &[u32],
    capacity: &[u32; LANES],
    dimensions: usize,
    horizon: u16,
    output: &mut [u16],
) -> (bool, u32) {
    match dimensions {
        1 => beam::<1, true>(required, loads, tail, capacity, horizon, output),
        2 => beam::<2, true>(required, loads, tail, capacity, horizon, output),
        3 => beam::<3, true>(required, loads, tail, capacity, horizon, output),
        4 => beam::<4, true>(required, loads, tail, capacity, horizon, output),
        _ => (false, 0),
    }
}

#[cold]
#[inline(never)]
pub(super) fn beam<const DIMENSIONS: usize, const WHOLE_READY: bool>(
    required: &[&[u32]],
    loads: &[[u32; LANES]],
    tail: &[u32],
    capacity: &[u32; LANES],
    horizon: u16,
    output: &mut [u16],
) -> (bool, u32) {
    let tasks = required.len();
    if tasks == 0 || tasks > TASKS || horizon == 0 || horizon as usize > TASKS {
        return (false, 0);
    }
    let parents: Vec<u64> = required
        .iter()
        .map(|row| row.iter().fold(0, |mask, &p| mask | (1u64 << p)))
        .collect();
    let scaled: Vec<u64> = loads
        .iter()
        .map(|row| {
            (0..DIMENSIONS)
                .map(|d| (u64::from(row[d]) << 16) / u64::from(capacity[d]))
                .sum()
        })
        .collect();
    let input = Input::<DIMENSIONS> {
        parents: &parents,
        loads,
        tail,
        scaled: &scaled,
        capacity,
    };
    let mut current = vec![State::default(); WIDTH];
    let mut candidates = vec![State::default(); CANDIDATES];
    let mut table = vec![Bucket::default(); TABLE];
    let mut traces = vec![Trace::default(); WIDTH * (TASKS + 1) + 1];
    traces[0].previous = NONE;
    let mut trace_count = 1;
    current[0].previous = 0;
    let mut width = 1;
    let all = (1u64 << tasks) - 1;
    let mut attempts = 0;
    let mut frames = Frames {
        masks: [0; TASKS + 1],
        loads: [[0; LANES]; TASKS + 1],
        next: [0; TASKS + 1],
        ready: [0; TASKS + 1],
    };
    #[cfg(test)]
    let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    for depth in 1..=horizon {
        let mut count = 0usize;
        for state in &current[..width] {
            let mut ready_count = 0;
            let mut ready_mask = 0u64;
            let mut ready_load = [0u64; LANES];
            for (task, &parent) in parents.iter().enumerate() {
                if state.mask >> task & 1 == 0 && parent & state.mask == parent {
                    frames.ready[ready_count] = task as u16;
                    ready_count += 1;
                    if WHOLE_READY {
                        ready_mask |= 1u64 << task;
                        for (sum, &load) in ready_load.iter_mut().zip(&loads[task]) {
                            *sum += u64::from(load);
                        }
                    }
                }
            }
            let whole = WHOLE_READY
                && ready_count > 0
                && ready_load
                    .iter()
                    .zip(capacity)
                    .all(|(load, cap)| *load <= u64::from(*cap));
            frames.masks[0] = 0;
            frames.loads[0] = [0; LANES];
            frames.next[0] = 0;
            let mut level = 0;
            loop {
                let (at, used, batch) = if whole {
                    if attempts == ATTEMPTS {
                        return (false, attempts);
                    }
                    attempts += 1;
                    (ready_count, ready_load.map(|load| load as u32), ready_mask)
                } else {
                    let at = usize::from(frames.next[level]);
                    if at >= ready_count {
                        if level == 0 {
                            break;
                        }
                        level -= 1;
                        continue;
                    }
                    frames.next[level] += 1;
                    if attempts == ATTEMPTS {
                        return (false, attempts);
                    }
                    attempts += 1;
                    let task = usize::from(frames.ready[at]);
                    let mut used = frames.loads[level];
                    let mut fits = true;
                    for ((value, load), &cap) in used.iter_mut().zip(loads[task]).zip(capacity) {
                        let sum = u64::from(*value) + u64::from(load);
                        fits &= sum <= u64::from(cap);
                        *value = sum as u32;
                    }
                    if !fits {
                        continue;
                    }
                    (at, used, frames.masks[level] | (1u64 << task))
                };
                let mut maximal = true;
                if !whole {
                    for &other in &frames.ready[..ready_count] {
                        let other = usize::from(other);
                        if batch >> other & 1 == 0
                            && (0..LANES).all(|d| {
                                u64::from(used[d]) + u64::from(loads[other][d])
                                    <= u64::from(capacity[d])
                            })
                        {
                            maximal = false;
                            break;
                        }
                    }
                }
                if maximal {
                    let mask = state.mask | batch;
                    #[cfg(test)]
                    tests::record_candidate(depth, mask);
                    if mask == all {
                        for (task, value) in output[..tasks].iter_mut().enumerate() {
                            if batch >> task & 1 != 0 {
                                *value = depth - 1;
                            }
                        }
                        let mut cursor = state.previous;
                        let mut slot = depth - 1;
                        while traces[cursor as usize].previous != NONE {
                            let trace = traces[cursor as usize];
                            let earlier = traces[trace.previous as usize].mask;
                            slot -= 1;
                            for (task, value) in output[..tasks].iter_mut().enumerate() {
                                if (trace.mask & !earlier) >> task & 1 != 0 {
                                    *value = slot;
                                }
                            }
                            cursor = trace.previous;
                        }
                        return (true, attempts);
                    }
                    let mut bucket = (mask.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 46) as usize;
                    while table[bucket].epoch == u32::from(depth)
                        && candidates[table[bucket].index as usize].mask != mask
                    {
                        bucket = (bucket + 1) & (TABLE - 1);
                    }
                    if table[bucket].epoch != u32::from(depth) {
                        let candidate = input.score(mask, state.previous);
                        if u32::from(depth) + u32::from(candidate.bound) <= u32::from(horizon) {
                            if count == CANDIDATES {
                                return (false, attempts);
                            }
                            table[bucket] = Bucket {
                                index: count as u32,
                                epoch: u32::from(depth),
                            };
                            candidates[count] = candidate;
                            count += 1;
                        }
                    }
                }
                if whole {
                    break;
                }
                level += 1;
                frames.masks[level] = batch;
                frames.loads[level] = used;
                frames.next[level] = (at + 1) as u16;
            }
        }
        if count == 0 {
            return (false, attempts);
        }
        width = count.min(WIDTH);
        // Selection is a round boundary, outside candidate enumeration.
        if count > WIDTH {
            candidates[..count].select_nth_unstable_by(WIDTH - 1, State::compare);
        }
        candidates[..width].sort_unstable_by(State::compare);
        for (target, candidate) in current[..width].iter_mut().zip(&candidates[..width]) {
            if trace_count == traces.len() {
                return (false, attempts);
            }
            traces[trace_count] = Trace {
                mask: candidate.mask,
                previous: candidate.previous,
                _pad: 0,
            };
            *target = *candidate;
            target.previous = trace_count as u32;
            trace_count += 1;
        }
    }
    (false, attempts)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use tests::take_candidate_trace as candidate_trace;
