//! Independent verifier for the fixed min-plus generic-certificate wire.
//!
//! This accepts only schema-one `min-plus-matrix` snapshots and deltas made
//! with SHA-256 backend 1. It proves snapshot composition and
//! authenticated summary transitions; it does not prove how a leaf summary was
//! derived from a domain event or that an optimum has an external meaning.

use sha2::{Digest as _, Sha256};
use thiserror::Error;

use ergodis_contract::weight::{BoundedMinPlus, TransitionWeight};

type Digest = [u8; 32];

const SNAPSHOT_MAGIC: &[u8; 8] = b"ERGGSN01";
const DELTA_MAGIC: &[u8; 8] = b"ERGGDL01";
const VERSION: u32 = 1;
const BACKEND_ID: u32 = 1;
const NAME: &[u8] = b"min-plus-matrix";
const WIDTH: usize = 4;
const SUMMARY_BYTES: usize = WIDTH * WIDTH * 4;
const SNAPSHOT_HEADER_BYTES: usize = 96;
const DELTA_HEADER_BYTES: usize = 128;
const MAX_DEPTH: u32 = 31;
const ABSENT: u32 = u32::MAX;

const TAG_LEAF: u8 = 0x10;
const TAG_INTERNAL: u8 = 0x11;
const TAG_ROOT: u8 = 0x12;
const TAG_ARTIFACT: u8 = 0x13;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C, align(64))]
struct Summary {
    cost: [u32; WIDTH * WIDTH],
}

const _: () =
    assert!(std::mem::size_of::<Summary>() == 64 && std::mem::align_of::<Summary>() == 64);

impl Summary {
    fn plus(self, other: Self) -> Self {
        Self {
            cost: std::array::from_fn(|i| self.cost[i].min(other.cost[i])),
        }
    }

    fn minus(self, old: Self) -> Self {
        Self {
            cost: std::array::from_fn(|i| {
                BoundedMinPlus(self.cost[i])
                    .minus(BoundedMinPlus(old.cost[i]))
                    .0
            }),
        }
    }

    const fn identity() -> Self {
        let mut cost = [ABSENT; WIDTH * WIDTH];
        let mut index = 0;
        while index < WIDTH {
            cost[index * WIDTH + index] = 0;
            index += 1;
        }
        Self { cost }
    }

    fn decode(bytes: &[u8]) -> Self {
        let mut cost = [0_u32; WIDTH * WIDTH];
        for (index, slot) in cost.iter_mut().enumerate() {
            *slot = read_u32(bytes, index * 4);
        }
        Self { cost }
    }

    fn encode(self, out: &mut [u8; SUMMARY_BYTES]) {
        for (index, value) in self.cost.iter().enumerate() {
            out[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
    }

    fn compose(left: Self, right: Self) -> Self {
        let mut out = Self {
            cost: [ABSENT; WIDTH * WIDTH],
        };
        for from in 0..WIDTH {
            for middle in 0..WIDTH {
                let step = left.cost[from * WIDTH + middle];
                if step == ABSENT {
                    continue;
                }
                for to in 0..WIDTH {
                    let tail = right.cost[middle * WIDTH + to];
                    let candidate = if tail == ABSENT {
                        ABSENT
                    } else {
                        BoundedMinPlus(step).times(BoundedMinPlus(tail)).0
                    };
                    let slot = &mut out.cost[from * WIDTH + to];
                    if candidate < *slot {
                        *slot = candidate;
                    }
                }
            }
        }
        out
    }
}

/// Failure to validate the fixed min-plus transition wire.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("certificate is truncated or has trailing bytes")]
    Length,
    #[error("certificate magic or version does not match the fixed verifier")]
    Magic,
    #[error("certificate shape, bounds, or fixed problem identity is invalid")]
    Shape,
    #[error("snapshot has a non-identity padded leaf")]
    Padding,
    #[error("certificate allocation exceeds verifier resources")]
    Allocation,
    #[error("certificate is bound to a different compiled artifact")]
    Artifact,
    #[error("snapshot root does not match its authenticated composition")]
    SnapshotRoot,
    #[error("delta does not extend the held root")]
    StaleRoot,
    #[error("delta sequence is stale")]
    StaleSequence,
    #[error("delta does not name an authenticated leaf-to-root path")]
    SourcePath,
    #[error("delta's reconstructed previous root is invalid")]
    PreviousRoot,
    #[error("delta's reconstructed new root is invalid")]
    NewRoot,
    #[error("sequence counter overflow")]
    SequenceOverflow,
    #[error("delta does not match the caller's admitted leaf replacement")]
    LeafReplacement,
}

/// An authenticated complete snapshot, retaining its tree for future path
/// authentication. Retaining this state avoids accepting an upper sibling
/// summary whose value is masked at the old root but becomes relevant after a
/// leaf update.
#[derive(Clone, Debug)]
pub struct VerifiedSnapshot {
    artifact: Digest,
    root: Digest,
    sequence: u64,
    leaves: u32,
    capacity: u32,
    nodes: Box<[Summary]>,
    digests: Box<[Digest]>,
}

impl VerifiedSnapshot {
    #[must_use]
    pub const fn artifact(&self) -> Digest {
        self.artifact
    }

    #[must_use]
    pub const fn root(&self) -> Digest {
        self.root
    }

    #[must_use]
    pub const fn sequence(&self) -> u64 {
        self.sequence
    }

    #[must_use]
    pub const fn leaves(&self) -> u32 {
        self.leaves
    }

    /// Authenticated costs for a real leaf, excluding padding.
    ///
    /// A caller can compare these with its source interpretation without
    /// decoding certificate bytes. This does not authenticate that interpretation.
    #[must_use]
    pub fn leaf_costs(&self, leaf: u32) -> Option<[u32; WIDTH * WIDTH]> {
        (leaf < self.leaves).then(|| self.nodes[self.capacity as usize + leaf as usize].cost)
    }
}

/// Stateful verifier for authenticated summary transitions.
#[derive(Clone, Debug)]
pub struct TransitionVerifier {
    artifact: Digest,
    root: Digest,
    sequence: u64,
    leaves: u32,
    capacity: u32,
    nodes: Box<[Summary]>,
    digests: Box<[Digest]>,
}

impl TransitionVerifier {
    /// Copy authenticated snapshot state for independent transition replay.
    #[must_use]
    pub fn from_snapshot(snapshot: &VerifiedSnapshot) -> Self {
        Self {
            artifact: snapshot.artifact,
            root: snapshot.root,
            sequence: snapshot.sequence,
            leaves: snapshot.leaves,
            capacity: snapshot.capacity,
            nodes: snapshot.nodes.clone(),
            digests: snapshot.digests.clone(),
        }
    }

    #[must_use]
    pub const fn root(&self) -> Digest {
        self.root
    }

    #[must_use]
    pub const fn sequence(&self) -> u64 {
        self.sequence
    }

    /// Verify one authenticated summary transition and advance only on success.
    pub fn verify_delta(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.verify_delta_expected(bytes, None)
    }

    /// Verify a transition only if it installs the admitted costs at this leaf.
    ///
    /// The caller owns the meaning and admission of the replacement. This
    /// method binds it to the authenticated path before any state advances.
    /// Rejection, including a replacement mismatch, leaves all state unchanged.
    pub fn verify_delta_for_leaf(
        &mut self,
        bytes: &[u8],
        leaf: u32,
        expected_new: [u32; WIDTH * WIDTH],
    ) -> Result<(), Error> {
        self.verify_delta_expected(bytes, Some((leaf, expected_new)))
    }

    fn verify_delta_expected(
        &mut self,
        bytes: &[u8],
        replacement: Option<(u32, [u32; WIDTH * WIDTH])>,
    ) -> Result<(), Error> {
        if bytes.len() < DELTA_HEADER_BYTES {
            return Err(Error::Length);
        }
        if &bytes[0..8] != DELTA_MAGIC || read_u32(bytes, 8) != VERSION {
            return Err(Error::Magic);
        }
        if bytes[12..44] != self.artifact {
            return Err(Error::Artifact);
        }
        if bytes[44..76] != self.root {
            return Err(Error::StaleRoot);
        }
        if read_u64(bytes, 108) != self.sequence {
            return Err(Error::StaleSequence);
        }
        let leaf = read_u32(bytes, 116);
        let depth = read_u32(bytes, 120);
        if depth != self.capacity.trailing_zeros() || depth > MAX_DEPTH || leaf >= self.leaves {
            return Err(Error::Shape);
        }
        if read_u32(bytes, 124) as usize != SUMMARY_BYTES {
            return Err(Error::Shape);
        }
        let expected = DELTA_HEADER_BYTES
            .checked_add(2 * SUMMARY_BYTES)
            .and_then(|prefix| prefix.checked_add(depth as usize * (SUMMARY_BYTES + 32)))
            .ok_or(Error::Length)?;
        if bytes.len() != expected {
            return Err(Error::Length);
        }

        let old = Summary::decode(&bytes[DELTA_HEADER_BYTES..DELTA_HEADER_BYTES + SUMMARY_BYTES]);
        let new = Summary::decode(
            &bytes[DELTA_HEADER_BYTES + SUMMARY_BYTES..DELTA_HEADER_BYTES + 2 * SUMMARY_BYTES],
        );
        if let Some((expected_leaf, expected_new)) = replacement {
            if leaf != expected_leaf || new.cost != expected_new {
                return Err(Error::LeafReplacement);
            }
        }
        let leaf_node = self.capacity as usize + leaf as usize;
        if old != self.nodes[leaf_node] {
            return Err(Error::SourcePath);
        }

        let mut sibling_summaries = [Summary::identity(); MAX_DEPTH as usize];
        let mut sibling_digests = [[0_u8; 32]; MAX_DEPTH as usize];
        let levels = DELTA_HEADER_BYTES + 2 * SUMMARY_BYTES;
        let mut node = leaf_node;
        for level in 0..depth as usize {
            let sibling = node ^ 1;
            let at = levels + level * (SUMMARY_BYTES + 32);
            let summary = Summary::decode(&bytes[at..at + SUMMARY_BYTES]);
            let digest: Digest = bytes[at + SUMMARY_BYTES..at + SUMMARY_BYTES + 32]
                .try_into()
                .map_err(|_| Error::Length)?;
            if summary != self.nodes[sibling] || digest != self.digests[sibling] {
                return Err(Error::SourcePath);
            }
            sibling_summaries[level] = summary;
            sibling_digests[level] = digest;
            node /= 2;
        }

        let (old_node, old_path) =
            replay_path(leaf, depth, old, &sibling_summaries, &sibling_digests, None);
        if root_digest(&self.artifact, self.sequence, &old_node) != self.root {
            return Err(Error::PreviousRoot);
        }
        let new_sequence = self
            .sequence
            .checked_add(1)
            .ok_or(Error::SequenceOverflow)?;
        // Comparison minus describes improvements only. Mixed changes and cost
        // increases retain complete path recomposition; they must not disappear
        // as an empty delta. Authentication still runs even for unchanged costs.
        let improvement = (old.plus(new) == new).then_some((new.minus(old), &old_path));
        let (new_node, path_summaries) = replay_path(
            leaf,
            depth,
            new,
            &sibling_summaries,
            &sibling_digests,
            improvement,
        );
        let new_root = root_digest(&self.artifact, new_sequence, &new_node);
        if bytes[76..108] != new_root {
            return Err(Error::NewRoot);
        }

        // All checks above are read-only. Commit the path only after the
        // complete old/new authentication succeeds.
        self.nodes[leaf_node] = new;
        self.digests[leaf_node] = leaf_digest(leaf, new);
        let mut parent = leaf_node;
        for &summary in path_summaries.iter().take(depth as usize) {
            parent /= 2;
            self.nodes[parent] = summary;
            let left = parent * 2;
            self.digests[parent] = internal_digest(
                self.nodes[parent],
                self.digests[left],
                self.digests[left + 1],
            );
        }
        self.root = new_root;
        self.sequence = new_sequence;
        Ok(())
    }
}

/// Verify one snapshot and retain authenticated tree state for transitions.
pub fn verify_snapshot(bytes: &[u8], max_leaves: u32) -> Result<VerifiedSnapshot, Error> {
    if bytes.len() < SNAPSHOT_HEADER_BYTES {
        return Err(Error::Length);
    }
    if &bytes[0..8] != SNAPSHOT_MAGIC || read_u32(bytes, 8) != VERSION {
        return Err(Error::Magic);
    }
    let leaves = read_u32(bytes, 12);
    let capacity = read_u32(bytes, 16);
    let width = read_u32(bytes, 20) as usize;
    let sequence = read_u64(bytes, 24);
    if leaves == 0
        || leaves > max_leaves
        || capacity == 0
        || !capacity.is_power_of_two()
        || leaves.checked_next_power_of_two() != Some(capacity)
        || width != SUMMARY_BYTES
        || capacity.trailing_zeros() > MAX_DEPTH
    {
        return Err(Error::Shape);
    }
    let leaf_bytes = (capacity as usize)
        .checked_mul(SUMMARY_BYTES)
        .and_then(|size| SNAPSHOT_HEADER_BYTES.checked_add(size))
        .ok_or(Error::Length)?;
    if bytes.len() != leaf_bytes {
        return Err(Error::Length);
    }
    let artifact: Digest = bytes[32..64].try_into().map_err(|_| Error::Length)?;
    let claimed_root: Digest = bytes[64..96].try_into().map_err(|_| Error::Length)?;
    if artifact != artifact_digest(leaves, capacity) {
        return Err(Error::Artifact);
    }

    let node_count = (capacity as usize).checked_mul(2).ok_or(Error::Shape)?;
    let mut nodes = Vec::new();
    let mut digests = Vec::new();
    nodes
        .try_reserve_exact(node_count)
        .map_err(|_| Error::Allocation)?;
    digests
        .try_reserve_exact(node_count)
        .map_err(|_| Error::Allocation)?;
    nodes.resize(node_count, Summary::identity());
    digests.resize(node_count, [0_u8; 32]);
    for leaf in 0..capacity as usize {
        let at = SNAPSHOT_HEADER_BYTES + leaf * SUMMARY_BYTES;
        let summary = Summary::decode(&bytes[at..at + SUMMARY_BYTES]);
        if leaf >= leaves as usize && summary != Summary::identity() {
            return Err(Error::Padding);
        }
        let node = capacity as usize + leaf;
        nodes[node] = summary;
        digests[node] = leaf_digest(leaf as u32, summary);
    }
    for node in (1..capacity as usize).rev() {
        nodes[node] = Summary::compose(nodes[2 * node], nodes[2 * node + 1]);
        digests[node] = internal_digest(nodes[node], digests[2 * node], digests[2 * node + 1]);
    }
    let root = root_digest(&artifact, sequence, &digests[1]);
    if root != claimed_root {
        return Err(Error::SnapshotRoot);
    }
    Ok(VerifiedSnapshot {
        artifact,
        root,
        sequence,
        leaves,
        capacity,
        nodes: nodes.into_boxed_slice(),
        digests: digests.into_boxed_slice(),
    })
}

fn replay_path(
    leaf: u32,
    depth: u32,
    start: Summary,
    siblings: &[Summary; MAX_DEPTH as usize],
    sibling_digests: &[Digest; MAX_DEPTH as usize],
    mut improvement: Option<(Summary, &[Summary; MAX_DEPTH as usize])>,
) -> (Digest, [Summary; MAX_DEPTH as usize]) {
    let mut summary = start;
    let mut digest = leaf_digest(leaf, summary);
    let mut parents = [Summary::identity(); MAX_DEPTH as usize];
    for level in 0..depth as usize {
        let on_right = (leaf >> level) & 1 == 1;
        summary = if let Some((ref mut delta, old_path)) = improvement {
            // Semi-naive linear step: compose only the new contribution with
            // the unchanged sibling, then merge into the authenticated parent.
            let contribution = if on_right {
                Summary::compose(siblings[level], *delta)
            } else {
                Summary::compose(*delta, siblings[level])
            };
            *delta = contribution.minus(old_path[level]);
            old_path[level].plus(*delta)
        } else if on_right {
            Summary::compose(siblings[level], summary)
        } else {
            Summary::compose(summary, siblings[level])
        };
        digest = if on_right {
            internal_digest(summary, sibling_digests[level], digest)
        } else {
            internal_digest(summary, digest, sibling_digests[level])
        };
        parents[level] = summary;
    }
    (digest, parents)
}

fn artifact_digest(leaves: u32, capacity: u32) -> Digest {
    let mut payload = Vec::with_capacity(40);
    payload.extend_from_slice(&VERSION.to_le_bytes());
    payload.extend_from_slice(&BACKEND_ID.to_le_bytes());
    payload.extend_from_slice(NAME);
    payload.push(0);
    payload.extend_from_slice(&(WIDTH as u32).to_le_bytes());
    payload.extend_from_slice(&(SUMMARY_BYTES as u32).to_le_bytes());
    payload.extend_from_slice(&leaves.to_le_bytes());
    payload.extend_from_slice(&capacity.to_le_bytes());
    commit(TAG_ARTIFACT, &payload)
}

fn leaf_digest(leaf: u32, summary: Summary) -> Digest {
    let mut encoded = [0_u8; SUMMARY_BYTES];
    summary.encode(&mut encoded);
    let mut message = [0_u8; 4 + SUMMARY_BYTES];
    message[..4].copy_from_slice(&leaf.to_le_bytes());
    message[4..].copy_from_slice(&encoded);
    commit(TAG_LEAF, &message)
}

fn internal_digest(summary: Summary, left: Digest, right: Digest) -> Digest {
    let mut encoded = [0_u8; SUMMARY_BYTES];
    summary.encode(&mut encoded);
    let mut message = [0_u8; SUMMARY_BYTES + 64];
    message[..SUMMARY_BYTES].copy_from_slice(&encoded);
    message[SUMMARY_BYTES..SUMMARY_BYTES + 32].copy_from_slice(&left);
    message[SUMMARY_BYTES + 32..].copy_from_slice(&right);
    commit(TAG_INTERNAL, &message)
}

fn root_digest(artifact: &Digest, sequence: u64, node: &Digest) -> Digest {
    let mut message = [0_u8; 72];
    message[..32].copy_from_slice(artifact);
    message[32..64].copy_from_slice(node);
    message[64..72].copy_from_slice(&sequence.to_le_bytes());
    commit(TAG_ROOT, &message)
}

fn commit(tag: u8, message: &[u8]) -> Digest {
    let mut hasher = Sha256::new();
    hasher.update([tag]);
    hasher.update(message);
    hasher.finalize().into()
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("caller checked frame"))
}

fn read_u64(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("caller checked frame"))
}

#[cfg(test)]
mod semi_naive_tests {
    use super::*;

    fn reference(left: Summary, right: Summary) -> Summary {
        let mut cost = [ABSENT; 16];
        for i in 0..4 {
            for j in 0..4 {
                cost[4 * i + j] = (0..4)
                    .map(|k| {
                        (u64::from(left.cost[4 * i + k]) + u64::from(right.cost[4 * k + j]))
                            .min(u64::from(ABSENT)) as u32
                    })
                    .min()
                    .unwrap();
            }
        }
        Summary { cost }
    }

    fn snapshot(leaves: [Summary; 4], sequence: u64) -> VerifiedSnapshot {
        let mut nodes = vec![Summary::identity(); 8];
        let mut digests = vec![[0; 32]; 8];
        for (i, leaf) in leaves.iter().copied().enumerate() {
            nodes[4 + i] = leaf;
            digests[4 + i] = leaf_digest(i as u32, leaf);
        }
        for i in (1..4).rev() {
            nodes[i] = reference(nodes[2 * i], nodes[2 * i + 1]);
            digests[i] = internal_digest(nodes[i], digests[2 * i], digests[2 * i + 1]);
        }
        let artifact = artifact_digest(4, 4);
        let root = root_digest(&artifact, sequence, &digests[1]);
        let mut bytes = Vec::from(*SNAPSHOT_MAGIC);
        for value in [VERSION, 4, 4, SUMMARY_BYTES as u32] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(sequence.to_le_bytes());
        bytes.extend(artifact);
        bytes.extend(root);
        for leaf in leaves {
            let mut encoded = [0; SUMMARY_BYTES];
            leaf.encode(&mut encoded);
            bytes.extend(encoded);
        }
        verify_snapshot(&bytes, 4).unwrap()
    }

    fn delta(before: &VerifiedSnapshot, after: &VerifiedSnapshot, leaf: usize) -> Vec<u8> {
        let mut bytes = Vec::from(*DELTA_MAGIC);
        bytes.extend(VERSION.to_le_bytes());
        bytes.extend(before.artifact);
        bytes.extend(before.root);
        bytes.extend(after.root);
        bytes.extend(before.sequence.to_le_bytes());
        for value in [leaf as u32, 2, SUMMARY_BYTES as u32] {
            bytes.extend(value.to_le_bytes());
        }
        for summary in [before.nodes[4 + leaf], after.nodes[4 + leaf]] {
            let mut encoded = [0; SUMMARY_BYTES];
            summary.encode(&mut encoded);
            bytes.extend(encoded);
        }
        let mut node = 4 + leaf;
        for _ in 0..2 {
            let sibling = node ^ 1;
            let mut encoded = [0; SUMMARY_BYTES];
            before.nodes[sibling].encode(&mut encoded);
            bytes.extend(encoded);
            bytes.extend(before.digests[sibling]);
            node /= 2;
        }
        bytes
    }

    #[test]
    fn tree_wire_improvements_retractions_and_authentication() {
        let samples = [0, 1, 5, u32::MAX / 2, u32::MAX - 1, ABSENT];
        for seed in 0..72 {
            let leaves = std::array::from_fn(|leaf| Summary {
                cost: std::array::from_fn(|i| {
                    samples[(seed + leaf * 3 + i * 5 + i / 4) % samples.len()]
                }),
            });
            let before = snapshot(leaves, 8);
            for leaf in 0..4 {
                for mode in 0..4 {
                    let mut changed = leaves;
                    changed[leaf].cost = std::array::from_fn(|i| match mode {
                        0 => leaves[leaf].cost[i].min(2),             // improvement
                        1 => leaves[leaf].cost[i].saturating_add(11), // retraction
                        2 => samples[(seed + i) % samples.len()],     // mixed
                        _ => leaves[leaf].cost[i],                    // no-op still authenticates
                    });
                    let after = snapshot(changed, 9);
                    let wire = delta(&before, &after, leaf);
                    let mut verifier = TransitionVerifier::from_snapshot(&before);
                    let mut forged = wire.clone();
                    forged[DELTA_HEADER_BYTES + 2 * SUMMARY_BYTES] ^= 1;
                    assert_eq!(verifier.verify_delta(&forged), Err(Error::SourcePath));
                    assert_eq!(verifier.root(), before.root);
                    let mut forged_root = wire.clone();
                    forged_root[76] ^= 1;
                    assert_eq!(verifier.verify_delta(&forged_root), Err(Error::NewRoot));
                    assert_eq!(verifier.sequence(), 8);
                    verifier
                        .verify_delta_for_leaf(&wire, leaf as u32, changed[leaf].cost)
                        .unwrap();
                    assert_eq!(verifier.nodes, after.nodes);
                    assert_eq!(verifier.root(), after.root);
                    assert_eq!(verifier.verify_delta(&wire), Err(Error::StaleRoot));
                }
            }
        }
    }

    #[test]
    fn scalar_zero_stability_does_not_transfer_to_matrix_identity() {
        let mut edge = Summary { cost: [ABSENT; 16] };
        edge.cost[1] = 2;
        assert_ne!(Summary::identity().plus(edge), Summary::identity());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admitted_replacement_is_checked_before_any_commit() {
        let old = Summary::identity();
        let new = Summary { cost: [3; 16] };
        let artifact = [17; 32];
        let old_digest = leaf_digest(0, old);
        let snapshot = VerifiedSnapshot {
            artifact,
            root: root_digest(&artifact, 0, &old_digest),
            sequence: 0,
            leaves: 1,
            capacity: 1,
            nodes: vec![old, old].into_boxed_slice(),
            digests: vec![[0; 32], old_digest].into_boxed_slice(),
        };
        assert_eq!(snapshot.leaf_costs(0), Some(old.cost));
        assert_eq!(snapshot.leaf_costs(1), None);
        assert_eq!(snapshot.leaf_costs(u32::MAX), None);
        let mut delta = vec![0; 256];
        delta[..8].copy_from_slice(DELTA_MAGIC);
        delta[8..12].copy_from_slice(&VERSION.to_le_bytes());
        delta[12..44].copy_from_slice(&artifact);
        delta[44..76].copy_from_slice(&snapshot.root);
        let root = root_digest(&artifact, 1, &leaf_digest(0, new));
        delta[76..108].copy_from_slice(&root);
        delta[124..128].copy_from_slice(&64_u32.to_le_bytes());
        let mut encoded = [0; 64];
        old.encode(&mut encoded);
        delta[128..192].copy_from_slice(&encoded);
        new.encode(&mut encoded);
        delta[192..256].copy_from_slice(&encoded);
        let mut verifier = TransitionVerifier::from_snapshot(&snapshot);
        for (leaf, costs) in [(1, new.cost), (0, old.cost)] {
            assert_eq!(
                verifier.verify_delta_for_leaf(&delta, leaf, costs),
                Err(Error::LeafReplacement)
            );
            assert_eq!(verifier.root(), snapshot.root);
            assert_eq!(verifier.sequence(), 0);
            assert_eq!(verifier.nodes, snapshot.nodes);
            assert_eq!(verifier.digests, snapshot.digests);
        }
        verifier.verify_delta_for_leaf(&delta, 0, new.cost).unwrap();
        assert_eq!(verifier.root(), root);
        assert_eq!(verifier.sequence(), 1);
    }
}
