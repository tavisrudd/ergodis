//! Shared canonical representation of stratified Rel evidence.

use ergodis_rel_frontend::lower::BodyPolicy;
use sha2::{Digest, Sha256};

const EVIDENCE_DOMAIN: &[u8] = b"ergodis.rel-stratified.evidence.v1/";

pub(crate) fn body_policy_code(policy: BodyPolicy) -> u8 {
    match policy {
        BodyPolicy::Binarize => 0,
        BodyPolicy::Nary => 1,
    }
}

pub(crate) fn body_policy(code: u8) -> Option<BodyPolicy> {
    match code {
        0 => Some(BodyPolicy::Binarize),
        1 => Some(BodyPolicy::Nary),
        _ => None,
    }
}

pub(crate) fn evidence_digest(kind: &[u8], payload: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(EVIDENCE_DOMAIN);
    hash.update(kind);
    hash.update([0]);
    hash.update((payload.len() as u64).to_le_bytes());
    hash.update(payload);
    hash.finalize().into()
}

pub(crate) fn input_digest(name: &str, arity: u8, rows: u32, tuples: &[u32]) -> [u8; 32] {
    let tuple_bytes = (tuples.len() as u64).saturating_mul(4);
    let payload_bytes = 4u64
        .saturating_add(name.len() as u64)
        .saturating_add(1)
        .saturating_add(4)
        .saturating_add(8)
        .saturating_add(tuple_bytes);
    let mut hash = Sha256::new();
    hash.update(EVIDENCE_DOMAIN);
    hash.update(b"input\0");
    hash.update(payload_bytes.to_le_bytes());
    hash.update((name.len() as u32).to_le_bytes());
    hash.update(name.as_bytes());
    hash.update([arity]);
    hash.update(rows.to_le_bytes());
    hash.update(tuple_bytes.to_le_bytes());
    for &value in tuples {
        hash.update(value.to_le_bytes());
    }
    hash.finalize().into()
}

pub(crate) fn record_digest(kind: &[u8], name: &str, arity: u8, tuples: &[u32]) -> [u8; 32] {
    let width = usize::from(arity).max(1);
    let rows = (tuples.len() / width) as u32;
    let tuple_bytes = (tuples.len() as u64).saturating_mul(4);
    let payload_bytes = 1u64
        .saturating_add(kind.len() as u64)
        .saturating_add(4)
        .saturating_add(name.len() as u64)
        .saturating_add(1)
        .saturating_add(4)
        .saturating_add(8)
        .saturating_add(tuple_bytes);
    let mut hash = Sha256::new();
    hash.update(EVIDENCE_DOMAIN);
    hash.update(b"record\0");
    hash.update(payload_bytes.to_le_bytes());
    hash.update([kind.len() as u8]);
    hash.update(kind);
    hash.update((name.len() as u32).to_le_bytes());
    hash.update(name.as_bytes());
    hash.update([arity]);
    hash.update(rows.to_le_bytes());
    hash.update(tuple_bytes.to_le_bytes());
    for &value in tuples {
        hash.update(value.to_le_bytes());
    }
    hash.finalize().into()
}

pub(crate) fn canonical_rows(flat: &[u32], arity: usize) -> Vec<u32> {
    let mut rows = flat.to_vec();
    dedup_rows(&mut rows, arity.max(1));
    rows
}

/// Sorts and deduplicates one relation's rows in place, so that a closure is a
/// set and not a list however it was assembled.
pub(crate) fn dedup_rows(rows: &mut Vec<u32>, width: usize) {
    if width == 0 || rows.len() <= width {
        return;
    }
    let mut tuples: Vec<&[u32]> = rows.chunks(width).collect();
    tuples.sort_unstable();
    tuples.dedup();
    let flat: Vec<u32> = tuples.into_iter().flatten().copied().collect();
    *rows = flat;
}
