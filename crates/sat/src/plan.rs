//! Fallible cold reservation and bounded contiguous appends.
use crate::outcome::{Refusal, Resource};

// A fixed initialized prefix becomes visible only after every store completes.
#[inline(always)]
pub fn append_fixed<T: Copy, const WIDTH: usize>(
    output: &mut Vec<T>,
    values: &[T; WIDTH],
) -> Result<(), Refusal> {
    let length = output.len();
    let limit = output.capacity() as u64 * size_of::<T>() as u64;
    let slots = output
        .spare_capacity_mut()
        .first_chunk_mut::<WIDTH>()
        .ok_or(Refusal::Capacity {
            resource: Resource::WorkspaceBytes,
            limit,
        })?;
    for (slot, &value) in slots.iter_mut().zip(values) {
        slot.write(value);
    }
    // SAFETY: the spare slice proves capacity for WIDTH elements and every
    // element in that new prefix was initialized above; the old prefix stays live.
    unsafe { output.set_len(length + WIDTH) };
    Ok(())
}

#[inline(always)]
pub fn append_literals(output: &mut Vec<i32>, clause: &[i32]) -> Result<(), Refusal> {
    let (chunks, tail) = clause.as_chunks::<8>();
    for chunk in chunks {
        append_fixed(output, chunk)?;
    }
    match tail.len() {
        0 => append_fixed(output, tail.first_chunk::<0>().unwrap()),
        1 => append_fixed(output, tail.first_chunk::<1>().unwrap()),
        2 => append_fixed(output, tail.first_chunk::<2>().unwrap()),
        3 => append_fixed(output, tail.first_chunk::<3>().unwrap()),
        4 => append_fixed(output, tail.first_chunk::<4>().unwrap()),
        5 => append_fixed(output, tail.first_chunk::<5>().unwrap()),
        6 => append_fixed(output, tail.first_chunk::<6>().unwrap()),
        7 => append_fixed(output, tail.first_chunk::<7>().unwrap()),
        _ => unreachable!(),
    }
}

/// Size overflow and allocator failure both return the caller's bound on this reservation.
pub fn reserve<T>(count: usize, refusal: Refusal) -> Result<Vec<T>, Refusal> {
    let mut result = Vec::new();
    result.try_reserve_exact(count).map_err(|_| refusal)?;
    Ok(result)
}

#[cfg(test)]
mod tests;
