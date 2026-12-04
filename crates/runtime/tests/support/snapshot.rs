use sha2::{Digest, Sha256};

fn commit(tag: u8, bytes: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update([tag]);
    hash.update(bytes);
    hash.finalize().into()
}

/// Independent one-leaf wire fixture: zero min-plus matrix, sequence seven.
pub fn snapshot() -> Vec<u8> {
    let mut material = Vec::new();
    material.extend_from_slice(&1_u32.to_le_bytes());
    material.extend_from_slice(&1_u32.to_le_bytes());
    material.extend_from_slice(b"min-plus-matrix\0");
    for n in [4_u32, 64, 1, 1] {
        material.extend_from_slice(&n.to_le_bytes());
    }
    let artifact = commit(0x13, &material);
    let leaf = commit(0x10, &[0; 68]);
    let mut root_material = Vec::from(artifact);
    root_material.extend_from_slice(&leaf);
    root_material.extend_from_slice(&7_u64.to_le_bytes());
    let root = commit(0x12, &root_material);
    let mut bytes = Vec::from(*b"ERGGSN01");
    for n in [1_u32, 1, 1, 64] {
        bytes.extend_from_slice(&n.to_le_bytes());
    }
    bytes.extend_from_slice(&7_u64.to_le_bytes());
    bytes.extend_from_slice(&artifact);
    bytes.extend_from_slice(&root);
    bytes.extend_from_slice(&[0; 64]);
    bytes
}
