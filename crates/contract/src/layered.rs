//! Source-built positive layers and their witness-only proof payloads.

use crate::datalog::{PreparedRelation, PreparedRule, PreparedSource};
use crate::weighted::TypedValue;

/// Positive declarations and frozen roots, before fixing a dictionary epoch.
#[derive(Clone, Copy, Debug)]
pub struct Layer<'a> {
    pub relations: &'a [PreparedRelation<'a>],
    pub rules: &'a [PreparedRule<'a>],
    pub facts: &'a [&'a [u32]],
}

impl<'a> Layer<'a> {
    /// Assemble a borrowed view; admission owns validation of its shape.
    pub fn prepare(&self, domain: u32) -> PreparedSource<'a> {
        PreparedSource {
            domain,
            relations: self.relations,
            rules: self.rules,
            facts: self.facts,
        }
    }
}

/// Authoritative typed dictionary and ordered positive layer declarations.
/// These are caller-built statement data, never certificate fields. Positive
/// proofs bind the dictionary length through the domain, not its payloads;
/// the caller is responsible for binding those payloads to its source.
#[derive(Clone, Copy, Debug)]
pub struct Statement<'a> {
    pub values: &'a [TypedValue],
    pub layers: &'a [Layer<'a>],
}

/// Canonical compact round-block proofs, in positive-layer order.
#[derive(Clone, Copy, Debug)]
pub struct Witnesses<'a> {
    pub round_blocks: &'a [&'a [u8]],
}
