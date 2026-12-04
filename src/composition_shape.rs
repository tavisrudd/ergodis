//! Validated geometry for a padded binary retained-composition tree.
//!
//! This is cold planning metadata. It counts only the inline tree slots; a
//! caller remains responsible for any allocations owned by its summary type.

use thiserror::Error;

/// A validated padded binary heap shape.
///
/// Slot zero is unused. Real leaves occupy `capacity..capacity + leaves`; the
/// remaining leaf slots contain the composition identity. Consequently the
/// allocated slot count is exactly `2 * capacity`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompositionShape {
    leaves: u32,
    capacity: u32,
    node_count: u32,
}

/// Failure to represent or admit a retained-composition tree shape.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum ShapeError {
    #[error("a composition tree needs at least one leaf")]
    ZeroLeaves,
    #[error("the padded composition-tree capacity exceeds u32")]
    CapacityOverflow,
    #[error("the padded composition-tree node count exceeds u32")]
    NodeOverflow,
    #[error("the composition tree needs {required} slots, exceeding its {maximum} slot budget")]
    NodeBudget { required: u32, maximum: u32 },
    #[error("the composition-tree inline storage size overflows u64")]
    StorageOverflow,
    #[error(
        "the composition tree needs {required} inline bytes, exceeding its {maximum} byte budget"
    )]
    StorageBudget { required: u64, maximum: u64 },
}

impl CompositionShape {
    /// Validate the padded heap for `leaves` real leaves within `max_nodes`.
    pub fn new(leaves: u32, max_nodes: u32) -> Result<Self, ShapeError> {
        if leaves == 0 {
            return Err(ShapeError::ZeroLeaves);
        }
        let capacity = leaves
            .checked_next_power_of_two()
            .ok_or(ShapeError::CapacityOverflow)?;
        let node_count = capacity.checked_mul(2).ok_or(ShapeError::NodeOverflow)?;
        if node_count > max_nodes {
            return Err(ShapeError::NodeBudget {
                required: node_count,
                maximum: max_nodes,
            });
        }
        Ok(Self {
            leaves,
            capacity,
            node_count,
        })
    }

    /// Number of real leaves supplied by the caller.
    #[must_use]
    pub const fn leaves(self) -> u32 {
        self.leaves
    }

    /// Padded power-of-two leaf capacity.
    #[must_use]
    pub const fn capacity(self) -> u32 {
        self.capacity
    }

    /// Total allocated heap slots, including the unused zero slot.
    #[must_use]
    pub const fn node_count(self) -> u32 {
        self.node_count
    }

    /// Nodes repaired after one leaf replacement, including the leaf itself.
    #[must_use]
    pub const fn path_length(self) -> u32 {
        self.capacity.trailing_zeros() + 1
    }

    /// Validate bytes for inline storage with `stride` bytes per heap slot.
    ///
    /// This does not estimate or cap allocations owned by a summary stored in a
    /// slot; callers must account for those separately.
    pub fn storage_bytes(self, stride: u64, max_bytes: u64) -> Result<u64, ShapeError> {
        let required = u64::from(self.node_count)
            .checked_mul(stride)
            .ok_or(ShapeError::StorageOverflow)?;
        if required > max_bytes {
            return Err(ShapeError::StorageBudget {
                required,
                maximum: max_bytes,
            });
        }
        Ok(required)
    }
}
