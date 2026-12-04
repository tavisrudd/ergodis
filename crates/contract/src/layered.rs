//! Source-built positive layers and their witness-only proof payloads.

use crate::datalog::{PreparedRelation, PreparedRule, PreparedSource};
use crate::weighted::TypedValue;

/// Frozen source rows, with a nonzero tuple stride.
#[derive(Clone, Copy, Debug)]
pub struct Root<'a> {
    pub arity: u8,
    pub tuples: &'a [u32],
}

/// A root or an already checked positive-layer relation.
#[derive(Clone, Copy, Debug)]
pub enum RowsRef {
    Root(u32),
    LayerClosure { layer: u32, relation: u32 },
}

/// IDs selected by a singleton, the dictionary, or independent column unions.
#[derive(Clone, Copy, Debug)]
pub enum Domain<'a> {
    Singleton(u32),
    Dictionary,
    Columns(&'a [(RowsRef, u8)]),
}

/// One origin per relation; computed/copied inputs cannot be rule heads.
#[derive(Clone, Copy, Debug)]
pub enum Origin<'a> {
    Root(u32),
    Copy(RowsRef),
    Domain(Domain<'a>),
}

/// Positive declarations and one initial-fact origin per relation.
#[derive(Clone, Copy, Debug)]
pub struct Layer<'a> {
    pub relations: &'a [PreparedRelation<'a>],
    pub rules: &'a [PreparedRule<'a>],
    pub origins: &'a [Origin<'a>],
}

impl<'a> Layer<'a> {
    /// Assemble a borrowed view; admission owns validation of its shape.
    pub fn prepare<'b>(&'b self, domain: u32, facts: &'b [&'b [u32]]) -> PreparedSource<'b> {
        PreparedSource {
            domain,
            relations: self.relations,
            rules: self.rules,
            facts,
        }
    }
}

/// Authoritative typed dictionary, frozen root pool and ordered positive layers.
/// Unused roots are permitted and contribute no facts, but are still validated.
/// These are caller-built statement data, never certificate fields. Positive
/// proofs bind the dictionary length through the domain, not its payloads;
/// the caller is responsible for binding those payloads to its source.
#[derive(Clone, Copy, Debug)]
pub struct Statement<'a> {
    pub values: &'a [TypedValue],
    pub roots: &'a [Root<'a>],
    pub layers: &'a [Layer<'a>],
}

/// Canonical compact round-block proofs, in positive-layer order.
#[derive(Clone, Copy, Debug)]
pub struct Witnesses<'a> {
    pub round_blocks: &'a [&'a [u8]],
}
