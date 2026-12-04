//! Allocation-free arithmetic kernels.
//!
//! Three small kernels share this module because they share a discipline
//! rather than a domain: each works on fixed-size plain data, runs iteratively
//! with no recursion, and performs no allocation, so any of them may be called
//! from inside a solve hot loop.
//!
//! - [`two_adic`] lifts a cyclic autocorrelation along `c = a + 2^k x` and
//!   synthesizes the `F_2` quadratic form behind a weighted binary orbit
//!   autocorrelation expression.
//! - [`subgroup`] decides membership in a subgroup of `(Z / 2^k)^DIM` by
//!   minimum-valuation pivoting, and reports an invertible row transform for
//!   replay.
//! - [`xor_sumset`] accumulates fixed-width `XOR` sumsets into a membership
//!   bitmap.
//!
//! [`bitmap`] holds the one word-packed membership representation these
//! kernels and the bounded subset-sum reachability rows share.

pub mod bitmap;
pub mod subgroup;
pub mod two_adic;
pub mod xor_sumset;

pub use bitmap::{get_bit, set_bit, FixedBitmap};
pub use subgroup::{
    subgroup_membership_z2k, SubgroupError, SubgroupMembership, MAX_SUBGROUP_DIMENSION,
    MAX_SUBGROUP_GENERATORS,
};
pub use two_adic::{
    autocorrelation_total_from_row_sum, lift_autocorrelation, lift_autocorrelation_slices,
    prove_binary_orbit_autocorrelation_invariant, synthesize_binary_orbit_autocorrelation_form,
    BinaryOrbitQuadraticForm, TwoAdicError, MAX_ORBIT_CLASSES,
};
pub use xor_sumset::{xor_sumset_256_into, xor_sumset_into};
