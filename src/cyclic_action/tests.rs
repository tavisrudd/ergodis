use super::*;
use std::convert::Infallible;

struct HalfTurn;

impl FinitePermutationAction for HalfTurn {
    type Error = Infallible;

    fn point_count(&self) -> u32 {
        6
    }

    fn generator_count(&self) -> u32 {
        1
    }

    fn apply(&self, generator: u32, point: u32) -> Result<u32, Self::Error> {
        assert_eq!(generator, 0);
        Ok((point + 3) % 6)
    }
}

#[test]
fn half_turn_has_expected_lock_counts() {
    let locks = CyclicOrbitLocks::compile(&HalfTurn).unwrap();
    assert_eq!(locks.orbit_sizes(), &[2, 2, 2]);
    let mut counts = [0_u32; 6];
    assert!(locks.write_locked_counts(&mut counts));
    assert_eq!(counts, [6, 0, 0, 6, 0, 0]);
    assert_eq!(locks.joint_change_upper_bound(3, 2), Some(0));
    assert_eq!(locks.excludes_joint_change(3, 2, 1), Some(true));
}
