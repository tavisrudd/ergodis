//! Checked mapping of signed integer operand pairs into presized output.
use super::{ARITH_ADD, ARITH_MULTIPLY, ARITH_SUBTRACT};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    OutputLength,
    Overflow,
}

const _: () =
    assert!(std::mem::size_of::<[i64; 2]>() == 16 && std::mem::align_of::<[i64; 2]>() == 8);

/// Maps each pair exactly or refuses at the first overflowing operation.
/// The caller discards all output on refusal; no partial result is authoritative.
#[inline(never)]
pub fn map_pairs<const OP: u8>(pairs: &[[i64; 2]], output: &mut [i64]) -> Result<(), Refusal> {
    const {
        assert!(OP == ARITH_ADD || OP == ARITH_SUBTRACT || OP == ARITH_MULTIPLY);
    }
    if output.len() != pairs.len() {
        return Err(Refusal::OutputLength);
    }
    for (pair, result) in pairs.iter().zip(output.iter_mut()) {
        *result = if OP == ARITH_ADD {
            pair[0].checked_add(pair[1])
        } else if OP == ARITH_SUBTRACT {
            pair[0].checked_sub(pair[1])
        } else {
            pair[0].checked_mul(pair[1])
        }
        .ok_or(Refusal::Overflow)?;
    }
    Ok(())
}
