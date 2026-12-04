//! Derivation certificates for positive Boolean Datalog: the record a
//! producer emits, its premise layout, and the refusals a checker returns.
//!
//! The grounded support certificate (`support.rs`) names a witness by grounded
//! product index and therefore presupposes the full product list. Here a
//! derived tuple's witness is its rule and its premise tuples, each a program
//! fact or an earlier derivation. Ranks are the positions in the derivation
//! list: a premise must precede the tuple it justifies, which is the
//! well-foundedness obligation of `WeightedRules.Support` in list form. Each
//! derived tuple has exactly one witness because a tuple listed twice is
//! rejected.
//!
//! A derivation names one premise per body atom, in body order, so a rule of
//! three or four atoms is witnessed exactly as a rule of two is and nothing
//! about the certificate's meaning changes with the body length; only the width
//! of one derivation's premise block does, which [`premise_stride`] defines.
//!
//! The check is `ergodis_verify::derivation`.

use crate::rule_contract::Error;
use serde::{Deserialize, Serialize};

pub const DERIVATION_SCHEMA: &str = "finite-boolean-derivation-certificate.v1";

/// Premise slots one derivation of a rule with `body` body atoms occupies in
/// [`DerivationCertificate::premises`]: one per atom, and never fewer than the
/// two the format has always reserved.
///
/// The floor is what keeps a certificate of a one- or two-atom rule byte for
/// byte what it was before bodies longer than two atoms existed: a one-atom
/// rule has always written a zero into its unused second slot. It is the one
/// definition of that width, and the producer and both checkers read it.
pub const fn premise_stride(body: usize) -> usize {
    if body < 2 {
        2
    } else {
        body
    }
}

/// A premise reference is `0` for an unused slot of a body shorter than two
/// atoms, `1 ..= fact_count` for program fact `reference - 1`, and
/// `fact_count + 1 + i` for derivation `i`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DerivationCertificate {
    pub schema: String,
    pub source_id: [u8; 32],
    /// Facts the source declares, which a certificate binds to. On the wire
    /// path that is `Program::facts.len()`, duplicates and absent facts
    /// included; on the prepared path the source's facts are exactly the
    /// admitted, deduplicated present facts, so it is `Admitted::facts.len()`.
    pub fact_count: u32,
    /// The rule index of each derivation.
    pub rules: Vec<u32>,
    /// One premise reference per body atom of each derivation's rule, in body
    /// order, in blocks of [`premise_stride`] of that rule's body length. The
    /// blocks are variable width, so the certificate is read by walking the
    /// rules and not by indexing.
    pub premises: Vec<u32>,
    /// The derived tuples, concatenated; each has the arity of its rule's head.
    pub tuples: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// The checker's own admission of the source failed.
    Admission(crate::datalog::AdmissionRefusal),
    /// The schema, identity or fact count does not bind the source.
    Binding,
    /// List lengths disagree with the derivation count or the head arities.
    Coverage,
    /// The rule index is not a rule of the source.
    Rule(u32),
    /// A premise reference is absent, dangling, or names an absent fact.
    Premise(u32),
    /// A premise refers to this or a later derivation.
    Rank(u32),
    /// A premise tuple does not unify with its body atom, or two premises
    /// disagree on a shared variable.
    Unification(u32),
    /// The listed tuple is not the head the premises derive.
    Head(u32),
    /// The tuple is a fact or an earlier derivation.
    Duplicate(u32),
    /// The listed relations are not closed under the rule.
    Incomplete(u32),
}

impl From<Rejection> for Error {
    fn from(rejection: Rejection) -> Self {
        Error::Derivation(rejection)
    }
}

impl From<crate::datalog::AdmissionRefusal> for Rejection {
    fn from(refusal: crate::datalog::AdmissionRefusal) -> Self {
        Self::Admission(refusal)
    }
}

/// Largest derivation or ranked certificate the decoders read, in bytes.
///
/// It is not `rule_contract::MAX_BYTES`, which bounds a program. A derivation
/// certificate lists, per derived tuple, a rule index, one premise per body
/// atom and the head's values — some forty bytes of JSON for a binary rule —
/// so a closure of a million tuples needs tens of megabytes; a ranked
/// certificate is smaller but of the same order. The bound is the prepared
/// source's own, `datalog::MAX_PREPARED_BYTES`, so a checker that reads a
/// prepared source of some size also reads a certificate of that order.
pub const MAX_CERTIFICATE_BYTES: usize = crate::datalog::MAX_PREPARED_BYTES;

/// Decode a derivation certificate; input above [`MAX_CERTIFICATE_BYTES`] is
/// `Error::Budget`.
pub fn decode_derivation_certificate(bytes: &[u8]) -> Result<DerivationCertificate, Error> {
    if bytes.len() > MAX_CERTIFICATE_BYTES {
        return Err(Error::Budget);
    }
    serde_json::from_slice(bytes).map_err(|_| Error::Source)
}
