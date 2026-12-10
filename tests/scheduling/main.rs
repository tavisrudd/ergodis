#[path = "../support/dense.rs"]
mod dense;

#[cfg(feature = "parallel")]
#[path = "../allocation_surface_properties.rs"]
mod allocation_surface_properties;
#[path = "../capacity_selection.rs"]
mod capacity_selection;
#[path = "../scheduler_cardinality.rs"]
mod scheduler_cardinality;
#[path = "../scheduler_dominance_dense.rs"]
mod scheduler_dominance_dense;
#[path = "../scheduler_dominance_lanes.rs"]
mod scheduler_dominance_lanes;
#[path = "../scheduler_dominance_suffix.rs"]
mod scheduler_dominance_suffix;
#[path = "../scheduler_dual_arithmetic.rs"]
mod scheduler_dual_arithmetic;
#[path = "../scheduling_dense.rs"]
mod scheduling_dense;
#[path = "../subset_dense.rs"]
mod subset_dense;
