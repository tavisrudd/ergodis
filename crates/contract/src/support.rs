//! Support certificates for finite polynomial programs over an admitted
//! carrier: the record a producer emits and the derivation that builds it.
//!
//! A valuation is the least fixed point in information order exactly when it
//! is locally fixed and every coordinate is supported: the additive zero, the
//! base fact, or the product of one listed rule whose two factors have
//! strictly smaller rank. The rank excludes unsupported cycles, which are
//! fixed but not least. Checking such a certificate is one pass over the
//! coordinates and one over the rules and does not replay the iteration, so
//! its cost is independent of the round count; the check itself is
//! `ergodis_verify::support`. The argument uses only the idempotent-semiring
//! laws, so the same record serves bounded min-plus and Boolean reachability.
//! The formal statement and its proof live in the Lean `WeightedRules.Support`
//! module. Wire decoding of certificate values is the caller's obligation.

use crate::composition_graph::ProductRule;
use crate::weight::TransitionWeight;
use serde::{Deserialize, Serialize};

pub const SUPPORT_SCHEMA: &str = "finite-min-plus-support-certificate.v1";
pub const BOOLEAN_SUPPORT_SCHEMA: &str = "finite-boolean-support-certificate.v1";

/// Witness `0` names the base fact (or zero); witness `k + 1` names product `k`.
/// Values use the wire encoding of the source's declared carrier.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SupportCertificate {
    pub schema: String,
    pub source_id: [u8; 32],
    pub scalar_count: u32,
    pub values: Vec<u32>,
    pub ranks: Vec<u32>,
    pub witnesses: Vec<u32>,
}

const UNRANKED: u32 = u32::MAX;

/// Derive ranks and witnesses for a least solution. Coordinates at zero or at
/// their base fact have rank zero; every other coordinate takes the first
/// listed product that reproduces its value from already ranked factors.
/// Returns `None` if some coordinate cannot be supported, which does not
/// happen for a least solution of the given equations. Malformed dimensions
/// or product endpoints are refused before deriving any ranks.
pub fn derive<W: TransitionWeight>(
    inputs: &[W],
    products: &[ProductRule],
    values: &[W],
) -> Option<(Vec<u32>, Vec<u32>)> {
    let n = inputs.len();
    if values.len() != n
        || products.iter().any(|rule| {
            rule.output as usize >= n || rule.left as usize >= n || rule.right as usize >= n
        })
    {
        return None;
    }
    let mut ranks = vec![UNRANKED; n];
    let mut witnesses = vec![0u32; n];
    let mut pending = 0usize;
    for i in 0..n {
        if values[i] == W::zero() || values[i] == inputs[i] {
            ranks[i] = 0;
        } else {
            pending += 1;
        }
    }
    while pending > 0 {
        let before = pending;
        for (k, rule) in products.iter().enumerate() {
            let (o, l, r) = (
                rule.output as usize,
                rule.left as usize,
                rule.right as usize,
            );
            if ranks[o] != UNRANKED || ranks[l] == UNRANKED || ranks[r] == UNRANKED {
                continue;
            }
            if values[l].times(values[r]) == values[o] {
                ranks[o] = ranks[l].max(ranks[r]) + 1;
                witnesses[o] = k as u32 + 1;
                pending -= 1;
            }
        }
        if pending == before {
            return None;
        }
    }
    Some((ranks, witnesses))
}
