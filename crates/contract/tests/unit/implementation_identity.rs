use super::{implementation_identity, HASHED_SOURCES, IDENTITY_DOMAIN};
use std::sync::atomic::AtomicUsize;

#[path = "../support/implementation_identity.rs"]
mod assertions;

pub(super) static HASH_COMPUTATIONS: AtomicUsize = AtomicUsize::new(0);

#[test]
fn cached_identity_matches_fresh_hash_and_computes_once_under_repeated_calls() {
    assertions::check_identity(
        &[IDENTITY_DOMAIN.as_bytes()],
        &HASHED_SOURCES,
        implementation_identity,
        &HASH_COMPUTATIONS,
    );
}
