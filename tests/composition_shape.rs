use ergodis::composition_shape::{CompositionShape, ShapeError};

#[test]
fn computes_a_small_padded_heap_independently() {
    let shape = CompositionShape::new(5, 16).expect("five leaves fit sixteen heap slots");
    assert_eq!(shape.leaves(), 5);
    assert_eq!(shape.capacity(), 8);
    // Slot zero is deliberately included in the vector-backed heap.
    assert_eq!(shape.node_count(), 16);
    assert_eq!(shape.path_length(), 4);
    assert_eq!(shape.storage_bytes(12, 192), Ok(192));
}

#[test]
fn accepts_power_of_two_leaves_without_extra_padding() {
    let shape = CompositionShape::new(8, 16).expect("exact capacity fits");
    assert_eq!(shape.capacity(), 8);
    assert_eq!(shape.node_count(), 16);
    assert_eq!(shape.path_length(), 4);
}

#[test]
fn rejects_zero_and_u32_maximum_leaf_counts() {
    assert_eq!(
        CompositionShape::new(0, u32::MAX),
        Err(ShapeError::ZeroLeaves)
    );
    assert_eq!(
        CompositionShape::new(u32::MAX, u32::MAX),
        Err(ShapeError::CapacityOverflow)
    );
    assert_eq!(
        CompositionShape::new(1 << 31, u32::MAX),
        Err(ShapeError::NodeOverflow)
    );
}

#[test]
fn validates_node_and_byte_budgets_without_imposing_kernel_limits() {
    assert_eq!(
        CompositionShape::new(5, 15),
        Err(ShapeError::NodeBudget {
            required: 16,
            maximum: 15,
        })
    );

    let shape = CompositionShape::new(2, 4).expect("small shape");
    assert_eq!(
        shape.storage_bytes(17, 67),
        Err(ShapeError::StorageBudget {
            required: 68,
            maximum: 67,
        })
    );
}

#[test]
fn detects_inline_storage_multiplication_overflow() {
    let shape = CompositionShape::new(2, 4).expect("small shape");
    assert_eq!(
        shape.storage_bytes(u64::MAX, u64::MAX),
        Err(ShapeError::StorageOverflow)
    );
}
