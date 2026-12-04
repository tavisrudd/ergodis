use super::*;
use ergodis_test_alloc::measure_current_thread_allocations;

const BOUNDS: StructuredSetBounds = StructuredSetBounds {
    maximum_modulus: 256,
    maximum_holes: 64,
    maximum_span: 10_000,
};

#[test]
fn interval_residue_hole_membership_and_cardinality_are_exact() {
    let set = StructuredIntegerSet::compile(-8, 13, 5, &[1, 3], &[-7, 6], BOUNDS).unwrap();
    let expected = (-8_i64..=13)
        .filter(|&value| matches!(value.rem_euclid(5), 1 | 3) && value != -7 && value != 6)
        .collect::<Vec<_>>();
    assert_eq!(set.cardinality(), expected.len() as u64);
    assert_eq!(set.iter().collect::<Vec<_>>(), expected);
    for value in -20..=20 {
        assert_eq!(set.contains(value), expected.contains(&value));
    }
}

#[test]
fn sum_certificate_matches_flat_oracle_and_rejects_forgery() {
    let left = StructuredIntegerSet::compile(-20, 40, 7, &[0, 2, 5], &[-14, 9], BOUNDS).unwrap();
    let right = StructuredIntegerSet::compile(-10, 30, 6, &[1, 4], &[7, 22], BOUNDS).unwrap();
    let flat_left = (-20_i64..=40)
        .filter(|&value| matches!(value.rem_euclid(7), 0 | 2 | 5) && ![-14, 9].contains(&value))
        .collect::<Vec<_>>();
    let flat_right = (-10_i64..=30)
        .filter(|&value| matches!(value.rem_euclid(6), 1 | 4) && ![7, 22].contains(&value))
        .collect::<Vec<_>>();
    for target in -40..=75 {
        let expected = flat_left
            .iter()
            .filter(|&&value| {
                let complement = i128::from(target) - i128::from(value);
                i64::try_from(complement)
                    .is_ok_and(|value| flat_right.binary_search(&value).is_ok())
            })
            .count() as u64;
        let certificate = left.sum_certificate(&right, target);
        assert_eq!(certificate.pair_count, expected);
        assert_eq!(certificate.witness.is_some(), expected != 0);
        left.verify_sum_certificate(&right, certificate).unwrap();
        let mut forged = certificate;
        forged.pair_count = forged.pair_count.saturating_add(1);
        assert_eq!(
            left.verify_sum_certificate(&right, forged),
            Err(StructuredSetError::InvalidCertificate)
        );
    }
}

#[test]
fn small_residue_presentations_match_direct_enumeration() {
    for modulus in 1_u16..=5 {
        for mask in 1_u16..(1_u16 << modulus) {
            let residues = (0..modulus)
                .filter(|&residue| mask & (1 << residue) != 0)
                .collect::<Vec<_>>();
            let base = (-7_i64..=9)
                .filter(|&value| residues.contains(&(value.rem_euclid(i64::from(modulus)) as u16)))
                .collect::<Vec<_>>();
            let holes = base
                .get(base.len() / 2)
                .copied()
                .into_iter()
                .collect::<Vec<_>>();
            let expected = base
                .iter()
                .copied()
                .filter(|value| holes.binary_search(value).is_err())
                .collect::<Vec<_>>();
            let set =
                StructuredIntegerSet::compile(-7, 9, modulus, &residues, &holes, BOUNDS).unwrap();
            assert_eq!(set.cardinality(), expected.len() as u64);
            assert_eq!(set.iter().collect::<Vec<_>>(), expected);
        }
    }
}

#[test]
fn hot_membership_and_sum_replay_allocate_nothing() {
    let left =
        StructuredIntegerSet::compile(-200, 300, 11, &[0, 3, 7], &[-198, 77], BOUNDS).unwrap();
    let right =
        StructuredIntegerSet::compile(-100, 250, 13, &[1, 4, 9], &[17, 108], BOUNDS).unwrap();
    let (checksum, events) = measure_current_thread_allocations(|| {
        let mut checksum = 0_u64;
        for target in -250..250 {
            let certificate = left.sum_certificate(&right, target);
            left.verify_sum_certificate(&right, certificate).unwrap();
            checksum = checksum.wrapping_add(certificate.pair_count);
        }
        checksum
    });
    assert_ne!(checksum, 0);
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
    assert_eq!(events.deallocations, 0);
}

#[test]
fn malformed_presentations_fail_closed() {
    assert_eq!(
        StructuredIntegerSet::compile(0, 10, 3, &[1, 1], &[], BOUNDS),
        Err(StructuredSetError::InvalidResidues)
    );
    assert_eq!(
        StructuredIntegerSet::compile(0, 10, 3, &[1], &[2], BOUNDS),
        Err(StructuredSetError::InvalidHoles)
    );
    assert_eq!(
        StructuredIntegerSet::compile(
            i64::MIN,
            i64::MAX,
            1,
            &[0],
            &[],
            StructuredSetBounds {
                maximum_span: u64::MAX,
                ..BOUNDS
            },
        ),
        Err(StructuredSetError::InvalidInterval)
    );
}
