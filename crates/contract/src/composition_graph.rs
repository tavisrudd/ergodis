//! The grounded equation system a replay checker is handed: one ordered
//! product per contribution, the admission limits a caller declares, and the
//! refusals a replay can return.
//!
//! A graph means `x[i] = input[i] + sum(x[left] * x[right])`, with one
//! contribution per rule targeting i. Leaf constants occupy input slots;
//! unused slots contain zero. Matrices lower to scalar coordinate equations.
//! No topological order is required.

use thiserror::Error;

/// One ordered product contributing to the output's alternative sum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct ProductRule {
    pub output: u32,
    pub left: u32,
    pub right: u32,
    reserved: u32,
}
const _: () =
    assert!(std::mem::size_of::<ProductRule>() == 16 && std::mem::align_of::<ProductRule>() == 4);

impl ProductRule {
    pub const fn new(output: u32, left: u32, right: u32) -> Self {
        Self {
            output,
            left,
            right,
            reserved: 0,
        }
    }
}

/// Caller-selected admission limits. A round scans all supplied rules once;
/// the final scan establishing that no delta remains counts toward this limit.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_variables: u32,
    pub max_rules: u32,
    pub max_rounds: u32,
}

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("graph shape or rule index is invalid")]
    Shape,
    #[error("graph exceeds admitted size or replay budget")]
    Budget,
    #[error("unable to allocate bounded verifier state")]
    Allocation,
    #[error("claim differs from the replayed least summary")]
    Claim,
    #[error("input replacement does not match held input or sequence")]
    Stale,
    #[error("sequence overflow")]
    SequenceOverflow,
    /// The variable is derivable, but its exact value collapses into the
    /// carrier's zero, so the least summary would call it absent.
    #[error("the value of variable {0} is too large for the carrier")]
    Saturated(u32),
}
