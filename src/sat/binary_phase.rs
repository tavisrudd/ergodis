//! Bounded signed-binary incidence and phase propagation with caller-owned scratch.
use super::StructuredSatError;

pub type BinaryPhaseArc = [i32; 2];
const _: () = assert!(size_of::<BinaryPhaseArc>() == 8 && align_of::<BinaryPhaseArc>() == 4);

/// Build two-way signed arcs. Endpoints are one-based; the last offset is a sentinel.
pub fn build_binary_phase_incidence(
    binary: &[[i32; 2]],
    arcs: &mut Vec<BinaryPhaseArc>,
    offsets: &mut [u32],
) -> Result<(), StructuredSatError> {
    let needed = binary
        .len()
        .checked_mul(2)
        .ok_or(StructuredSatError::Capacity)?;
    if offsets.len() < 2 || needed > arcs.capacity() || needed > u32::MAX as usize {
        return Err(StructuredSatError::Capacity);
    }
    arcs.clear();
    offsets.fill(0);
    #[cfg(test)]
    let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    for &[a, b] in binary {
        for literal in [a, b] {
            let v = literal.unsigned_abs() as usize;
            if v == 0 || v + 1 >= offsets.len() {
                return Err(StructuredSatError::Format);
            }
        }
        arcs.push([a, b]);
        arcs.push([b, a]);
    }
    arcs.sort_unstable_by_key(|a| a[0].unsigned_abs());
    for arc in arcs.iter() {
        offsets[arc[0].unsigned_abs() as usize + 1] += 1;
    }
    for i in 1..offsets.len() {
        offsets[i] += offsets[i - 1];
    }
    Ok(())
}

/// Extend a seeded queue using s(b) = s(a) sign(a_literal) sign(b_literal).
/// Phases are -1, 0 (unknown), or +1. The caller reserves a slot per variable.
pub fn propagate_binary_phases(
    signs: &mut [i8],
    arcs: &[BinaryPhaseArc],
    offsets: &[u32],
    queue: &mut Vec<u32>,
) -> Result<(), StructuredSatError> {
    if offsets.len() != signs.len() + 1 || queue.capacity() < signs.len() {
        return Err(StructuredSatError::Capacity);
    }
    #[cfg(test)]
    let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    let mut head = 0;
    while head < queue.len() {
        let variable = queue[head] as usize;
        head += 1;
        if variable == 0 || variable >= signs.len() || !matches!(signs[variable], -1 | 1) {
            return Err(StructuredSatError::Format);
        }
        let rows = arcs
            .get(offsets[variable] as usize..offsets[variable + 1] as usize)
            .ok_or(StructuredSatError::Format)?;
        for &[a, b] in rows {
            if a.unsigned_abs() as usize != variable || b == 0 {
                return Err(StructuredSatError::Format);
            }
            let other = b.unsigned_abs() as usize;
            let sign = signs[variable] * a.signum() as i8 * b.signum() as i8;
            let slot = signs.get_mut(other).ok_or(StructuredSatError::Format)?;
            if *slot == 0 {
                if queue.len() == queue.capacity() {
                    return Err(StructuredSatError::Capacity);
                }
                *slot = sign;
                queue.push(other as u32);
            } else if *slot != sign {
                return Err(StructuredSatError::Encoding);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
