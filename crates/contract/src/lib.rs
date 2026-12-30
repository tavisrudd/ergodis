#![cfg_attr(not(test), forbid(unsafe_code))]

//! The producer-facing contract of the Ergodis finite rule formats.
//!
//! This package holds what a producer of a source or a certificate builds
//! against and what a checker reads: the wire `Program` and its schema
//! constants, the admitted scalar carriers, the shared error type, the
//! admission budgets, the grounded and demand-driven admitted forms, and the
//! certificate records of every capability, and the solve mode. It decides
//! nothing: no function here evaluates a program, replays an iteration or
//! accepts a claim.
//!
//! Dependencies run one way. This package depends on no other package of the
//! workspace, so an evaluator can build a plan and a certificate against the
//! formats without depending on the checkers that read them. `ergodis-verify`
//! depends on this package and holds the checkers.

pub mod capacity_selection;
pub mod composition_graph;
pub mod datalog;
pub mod derivation;
pub mod family;
pub mod layered;
pub mod ranked;
pub mod rule_contract;
pub mod support;
pub mod unlisted;
pub mod weight;
pub mod weighted;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::sync::OnceLock;

/// Selects whether a search requires proof-generating admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchMode {
    ProofGenerating,
    Heuristic,
}

/// Domain separation of the contract identity. It names the hashed list's
/// composition, so a list that gains or loses a module takes a new tag.
const IDENTITY_DOMAIN: &str = "ergodis/finite-rule-contract/v5";

/// Every source file of this package, with the bytes each contributes to the
/// implementation identity. `implementation_identity` hashes them in this
/// order and `sources_are_complete` fails when `src/` holds a module the list
/// does not name.
const HASHED_SOURCES: [(&str, &[u8]); 13] = [
    ("lib.rs", include_bytes!("lib.rs")),
    ("weight.rs", include_bytes!("weight.rs")),
    (
        "composition_graph.rs",
        include_bytes!("composition_graph.rs"),
    ),
    ("rule_contract.rs", include_bytes!("rule_contract.rs")),
    ("support.rs", include_bytes!("support.rs")),
    ("unlisted.rs", include_bytes!("unlisted.rs")),
    ("datalog.rs", include_bytes!("datalog.rs")),
    ("derivation.rs", include_bytes!("derivation.rs")),
    ("family.rs", include_bytes!("family.rs")),
    ("ranked.rs", include_bytes!("ranked.rs")),
    ("weighted.rs", include_bytes!("weighted.rs")),
    ("layered.rs", include_bytes!("layered.rs")),
    (
        "capacity_selection.rs",
        include_bytes!("capacity_selection.rs"),
    ),
];

/// Identity of all source that implements the present contract package.
/// It identifies source provenance only, not a compiler, dependency graph, or
/// toolchain attestation.
pub fn implementation_identity() -> [u8; 32] {
    static IDENTITY: OnceLock<[u8; 32]> = OnceLock::new();
    *IDENTITY.get_or_init(|| {
        #[cfg(test)]
        identity_tests::HASH_COMPUTATIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut hash = Sha256::new();
        hash.update(IDENTITY_DOMAIN.as_bytes());
        for (_, bytes) in HASHED_SOURCES {
            hash.update(bytes);
        }
        hash.finalize().into()
    })
}

#[cfg(test)]
#[path = "../tests/unit/source_inventory.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/implementation_identity.rs"]
mod identity_tests;
