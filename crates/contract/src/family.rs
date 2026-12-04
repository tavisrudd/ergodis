//! Bounded complete Boolean support-family records and elementary set operations.
use serde::{Deserialize, Serialize};

pub const SCHEMA: &str = "finite-boolean-support-families.v1";
pub const MAX_NODES: usize = 524_288;
pub const MAX_IDS: usize = 2_097_152;
pub const MAX_WIDTH: usize = 8;
pub const MAX_FAMILY: usize = 1024;
pub const MAX_PRODUCTS: u64 = 16_777_216;
pub const BASE: u32 = u32::MAX;

/// A proof node's head is a row in the complete model, concatenated in relation
/// order. Premises are one-based earlier node references; unused slots are zero.
/// For a base node, `premises[0]` is the one-based source fact ID instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[repr(C)]
pub struct Node {
    pub head: u32,
    pub rule: u32,
    pub premises: [u32; 4],
    pub start: u32,
    pub length: u32,
}
const _: () = assert!(size_of::<Node>() == 32 && align_of::<Node>() == 4);

/// `members` selects the final antichains from the retained proof DAG, sorted
/// by head, then lexicographically by support. Dominated proof nodes may remain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Certificate {
    pub schema: String,
    pub source_id: [u8; 32],
    pub nodes: Vec<Node>,
    pub ids: Vec<u32>,
    pub members: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The checker's own admission of the source failed.
    Admission(crate::datalog::AdmissionRefusal),
    Binding,
    Bound,
    Proof,
    Antichain,
    Incomplete,
}

impl From<crate::datalog::AdmissionRefusal> for Error {
    fn from(refusal: crate::datalog::AdmissionRefusal) -> Self {
        Self::Admission(refusal)
    }
}

/// Shared absorption predicate for minimal antichains of either packed masks
/// or sorted original-fact sets. Equality is absorption too.
#[inline]
pub fn absorbed<T>(
    candidate: &T,
    old: impl Iterator<Item = T>,
    subset: impl Fn(&T, &T) -> bool,
) -> bool {
    old.into_iter().any(|value| subset(&value, candidate))
}

#[inline(always)]
pub fn subset(left: &[u32], right: &[u32]) -> bool {
    let mut at = 0;
    for &value in left {
        while at < right.len() && right[at] < value {
            at += 1;
        }
        if at == right.len() || right[at] != value {
            return false;
        }
        at += 1;
    }
    true
}

/// Presized temporary union; exhaustion refuses the bounded family claim.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C, align(64))]
pub struct Set {
    values: [u32; MAX_WIDTH],
    length: u32,
}
const _: () = assert!(size_of::<Set>() == 64 && align_of::<Set>() == 64);
impl Set {
    pub fn as_slice(&self) -> &[u32] {
        &self.values[..self.length as usize]
    }
    #[inline(always)]
    pub fn extend(&mut self, values: &[u32]) -> Result<(), Error> {
        for &value in values {
            let mut at = 0;
            while at < self.length as usize && self.values[at] < value {
                at += 1;
            }
            if at < self.length as usize && self.values[at] == value {
                continue;
            }
            if self.length as usize == MAX_WIDTH {
                return Err(Error::Bound);
            }
            let mut end = self.length as usize;
            while end > at {
                self.values[end] = self.values[end - 1];
                end -= 1;
            }
            self.values[at] = value;
            self.length += 1;
        }
        Ok(())
    }
}

impl Certificate {
    #[inline(always)]
    pub fn support(&self, reference: u32) -> Result<&[u32], Error> {
        let node = self
            .nodes
            .get(reference.checked_sub(1).ok_or(Error::Proof)? as usize)
            .ok_or(Error::Proof)?;
        if node.length as usize > MAX_WIDTH {
            return Err(Error::Bound);
        }
        self.ids
            .get(node.start as usize..)
            .and_then(|tail| tail.get(..node.length as usize))
            .ok_or(Error::Proof)
    }
}
