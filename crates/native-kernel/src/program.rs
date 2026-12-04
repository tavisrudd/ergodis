//! Borrowed, forward-only virtual word programs.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Fixed strip lanes XOR the broadcast scalar Gray block word.
    Input,
    Constant,
    Add,
    Sub,
    Xor,
    And,
    RotateRight,
    ShiftLeft,
    ShiftRight,
    /// Immediate is the truth table indexed by (a << 2) | (b << 1) | c.
    Ternary,
}
#[repr(C)]
#[derive(Clone, Copy, Debug)]
/// Constant stores its literal in args[0]; other live arguments are earlier value IDs.
pub struct Step {
    pub args: [u32; 3],
    pub op: Op,
    /// Shift/rotate count in 0..32, or the ternary truth table.
    pub immediate: u8,
}
impl Step {
    pub fn inputs(&self) -> &[u32] {
        let arity = match self.op {
            Op::Input | Op::Constant => 0,
            Op::RotateRight | Op::ShiftLeft | Op::ShiftRight => 1,
            Op::Ternary => 3,
            _ => 2,
        };
        &self.args[..arity]
    }
}
const _: () = assert!(size_of::<Step>() == 16 && align_of::<Step>() == 4);
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Assertion {
    pub value: u32,
    pub mask: u32,
    pub expected: u32,
}
const _: () = assert!(size_of::<Assertion>() == 12 && align_of::<Assertion>() == 4);
pub struct Program<'a> {
    pub(crate) steps: &'a [Step],
    pub(crate) assertions: &'a [Assertion],
    pub(crate) lanes: &'a [[u32; 16]; 4],
    pub(crate) deltas: &'a [u32; 32],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Footprint {
    pub code_bytes: usize,
    pub planner_bytes: usize,
    pub scratch_bytes: usize,
}
impl<'a> Program<'a> {
    /// Fixed phase/lane words and per-bit Gray block XOR deltas.
    pub fn new(
        steps: &'a [Step],
        assertions: &'a [Assertion],
        lanes: &'a [[u32; 16]; 4],
        deltas: &'a [u32; 32],
    ) -> Option<Self> {
        if steps.len() > u32::MAX as usize {
            return None;
        }
        for (id, step) in steps.iter().enumerate() {
            if step.inputs().iter().any(|&v| v as usize >= id)
                || (matches!(step.op, Op::RotateRight | Op::ShiftLeft | Op::ShiftRight)
                    && step.immediate > 31)
            {
                return None;
            }
        }
        if assertions
            .iter()
            .any(|a| a.value as usize >= steps.len() || a.expected & !a.mask != 0)
        {
            return None;
        }
        Some(Self {
            steps,
            assertions,
            lanes,
            deltas,
        })
    }
    /// Conservative input-sized reservations, including two scratch guard pages.
    pub fn footprint(&self) -> Option<Footprint> {
        let n = self.steps.len().checked_add(self.assertions.len())?;
        let round = |n: usize| n.checked_add(4095).map(|n| n & !4095);
        let fixed = size_of_val(self.lanes) + size_of_val(self.deltas) + 4096;
        let slots = self
            .steps
            .len()
            .checked_mul(Scan::BLOCKS)?
            .checked_add(16)?;
        Some(Footprint {
            code_bytes: round(n.checked_mul(256)?.checked_add(fixed)?)?,
            planner_bytes: n.checked_mul(128)?,
            scratch_bytes: round(slots.checked_mul(64)?)?.checked_add(8192)?,
        })
    }
}
#[cfg(test)]
mod tests;

/// Complete cohorts consumed and masks in increasing physical block order.
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scan {
    pub next_block: u64,
    pub cohorts: u64,
    pub masks: [u64; Scan::BLOCKS],
    pub(crate) padding: [u64; 6 - Scan::BLOCKS],
}
impl Scan {
    /// Gray blocks per cohort, one per vector strip.
    pub const BLOCKS: usize = 2;
}
const _: () = assert!(
    size_of::<Scan>() == 64 && align_of::<Scan>() == 64 && std::mem::offset_of!(Scan, masks) == 16
);
