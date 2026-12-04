use sha2::{Digest as _, Sha256};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn check_identity(
    prefixes: &[&[u8]],
    sources: &[(&str, &[u8])],
    cached: fn() -> [u8; 32],
    computations: &AtomicUsize,
) {
    let mut hash = Sha256::new();
    for prefix in prefixes {
        hash.update(prefix);
    }
    for (_, bytes) in sources {
        hash.update(bytes);
    }
    let expected: [u8; 32] = hash.finalize().into();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..128 {
                    assert_eq!(cached(), expected);
                }
            });
        }
    });
    assert_eq!(computations.load(Ordering::Relaxed), 1);
}
