//! Validated input and certificate records of weighted selection under one
//! capacity: each family takes at most one option, every option has a load and
//! a score vector, and the objective is the lexicographic score, then the
//! smaller load.
use sha2::{Digest as _, Sha256};
use std::ops::Range;

pub const MAX_PRIORITY: u32 = 4;
/// The most families, so that a count of chosen families fits `u16`.
pub const MAX_FAMILIES: usize = 65_535;
pub const MAX_OPTIONS: u32 = 255;
pub const VERSION: u32 = 1;
/// Witness entry of a family that takes no option.
pub const NO_OPTION: u32 = u32::MAX;
const SOURCE_DOMAIN: &[u8] = b"capacity-selection-source-v1";

/// Typed refusals of the input and of the certificate checker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The priority count is outside `1..=MAX_PRIORITY`.
    Priority,
    /// Offsets, loads and scores do not describe one family list.
    Shape,
    /// The family or per-family option count exceeds its limit.
    Limit,
    /// The certificate names another input or budget.
    Binding,
    /// The certificate's fields or breakpoint arrays are malformed.
    Structure,
    /// The divisor does not divide a feasible load.
    Divisor,
    /// A suffix bound violates a bound inequality.
    Bound,
    /// The witness is infeasible or does not attain the claimed value.
    Witness,
    /// A lower-ranked choice attains the witness's value.
    Canonical,
    /// The system refused the memory that a check of rows keeps.
    Memory,
    /// The caller stopped a check of rows before its end. This says nothing
    /// about what was checked.
    Stopped,
}

/// Families of options as flat arrays: family `j` owns options
/// `offsets[j]..offsets[j + 1]`, and option `o` has load `loads[o]` and scores
/// `scores[o * priority..(o + 1) * priority]`. Empty families are allowed.
#[derive(Clone, Debug)]
pub struct Instance<'a> {
    priority: u32,
    offsets: &'a [u32],
    loads: &'a [u32],
    scores: &'a [i64],
    /// Source identity prefix, hashed once; every budget extends a copy.
    prefix: Sha256,
}

impl<'a> Instance<'a> {
    pub fn new(
        priority: u32,
        offsets: &'a [u32],
        loads: &'a [u32],
        scores: &'a [i64],
    ) -> Result<Self, Error> {
        if !(1..=MAX_PRIORITY).contains(&priority) {
            return Err(Error::Priority);
        }
        if offsets.len() > MAX_FAMILIES + 1 {
            return Err(Error::Limit);
        }
        if offsets.first() != Some(&0)
            || offsets.last().map(|&end| end as usize) != Some(loads.len())
            || loads.len().checked_mul(priority as usize) != Some(scores.len())
            || offsets.windows(2).any(|pair| pair[1] < pair[0])
        {
            return Err(Error::Shape);
        }
        if offsets
            .windows(2)
            .any(|pair| pair[1] - pair[0] > MAX_OPTIONS)
        {
            return Err(Error::Limit);
        }
        let mut prefix = Sha256::new();
        prefix.update(SOURCE_DOMAIN);
        prefix.update(priority.to_le_bytes());
        prefix.update(((offsets.len() - 1) as u32).to_le_bytes());
        let width = priority as usize;
        for pair in offsets.windows(2) {
            let (start, end) = (pair[0] as usize, pair[1] as usize);
            prefix.update((pair[1] - pair[0]).to_le_bytes());
            let rows = scores[start * width..end * width].chunks_exact(width);
            for (load, row) in loads[start..end].iter().zip(rows) {
                prefix.update(load.to_le_bytes());
                for score in row {
                    prefix.update(score.to_le_bytes());
                }
            }
        }
        Ok(Self {
            priority,
            offsets,
            loads,
            scores,
            prefix,
        })
    }

    pub fn priority(&self) -> u32 {
        self.priority
    }
    pub fn families(&self) -> usize {
        self.offsets.len() - 1
    }
    /// Flat indices of family `family`'s options, in input order.
    pub fn options(&self, family: usize) -> Range<usize> {
        self.offsets[family] as usize..self.offsets[family + 1] as usize
    }
    pub fn load(&self, option: usize) -> u32 {
        self.loads[option]
    }
    pub fn score(&self, option: usize) -> &'a [i64] {
        let at = option * self.priority as usize;
        &self.scores[at..at + self.priority as usize]
    }

    /// SHA-256 of the canonical source bytes, little-endian without padding:
    /// the domain text, k, n, then per family its option count and each
    /// option's load and k scores, then the budget.
    pub fn source_identity(&self, budget: u32) -> [u8; 32] {
        let mut hash = self.prefix.clone();
        hash.update(budget.to_le_bytes());
        hash.finalize().into()
    }
}

/// A decoded suffix-bound certificate for one budget, as plain fields; only
/// the checker confers authority. Layer `j = 0..=n` owns `layers[j]`
/// breakpoints in order, each a capacity in `times` and `priority + 1` values
/// (scores, then the negated load) in `values`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Certificate {
    pub source_id: [u8; 32],
    pub version: u32,
    pub priority: u32,
    pub families: u32,
    pub budget: u32,
    pub divisor: u32,
    pub top: u32,
    pub load: u64,
    pub breakpoints: u32,
    pub reserved: u32,
    pub score: Vec<i64>,
    pub witness: Vec<u32>,
    pub layers: Vec<u32>,
    pub times: Vec<u32>,
    pub values: Vec<i64>,
}
