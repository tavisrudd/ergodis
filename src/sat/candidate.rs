//! Explicit unchecked decision transport for external verification.
use std::io::{self, Write};

/// No variant establishes a checked answer. SAT carries a full assignment;
/// UNSAT has no refutation. A miss asserts no verdict.
#[derive(Debug, PartialEq, Eq)]
pub enum Candidate {
    Sat(Box<[u8]>),
    Unsat,
    Miss,
}

impl Candidate {
    /// Resource and encoding refusals assert no verdict. Malformed input and
    /// certificate faults remain errors rather than being hidden as misses.
    pub fn from_refusal(
        error: super::StructuredSatError,
    ) -> Result<Self, super::StructuredSatError> {
        match error {
            super::StructuredSatError::Capacity
            | super::StructuredSatError::Refused(_)
            | super::StructuredSatError::Width(_)
            | super::StructuredSatError::Encoding => Ok(Self::Miss),
            error => Err(error),
        }
    }

    /// Write a labelled line and, for SAT, one bit per variable on the next
    /// line. The elapsed nanoseconds cover the native decision only.
    pub fn write(&self, mut output: impl Write, elapsed_ns: u128) -> io::Result<()> {
        let verdict = match self {
            Self::Sat(_) => "SAT",
            Self::Unsat => "UNSAT-UNCERTIFIED",
            Self::Miss => "MISS",
        };
        writeln!(
            output,
            "comparison unchecked-candidate {verdict} {elapsed_ns}"
        )?;
        if let Self::Sat(assignment) = self {
            for &bit in assignment {
                output.write_all(&[b'0' + bit])?;
            }
            writeln!(output)?;
        }
        output.flush()
    }
}

#[cfg(test)]
mod tests;
