use super::{implementation_identity, HASHED_SOURCES, IDENTITY_DOMAIN};
use std::sync::atomic::AtomicUsize;

#[path = "../../../contract/tests/support/implementation_identity.rs"]
mod assertions;

pub(super) static HASH_COMPUTATIONS: AtomicUsize = AtomicUsize::new(0);

#[test]
fn cached_identity_matches_fresh_hash_and_computes_once_under_repeated_calls() {
    assertions::check_identity(
        &[
            super::binary_composition::RULE_ID.as_bytes(),
            &super::binary_composition::RULE_VERSION.to_le_bytes(),
            IDENTITY_DOMAIN.as_bytes(),
        ],
        &HASHED_SOURCES,
        implementation_identity,
        &HASH_COMPUTATIONS,
    );
}
