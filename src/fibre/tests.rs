use super::*;
use ergodis_test_alloc::{measure_allocations, HotLoopAllocationGuard};

const BOUNDS: DenseFibreBounds = DenseFibreBounds {
    max_keys: 16,
    max_members: 256,
};

#[test]
fn retains_every_member_in_source_order() {
    let keys = [2, 0, 2, 1, 2, 0];
    let index = compile_dense_fibres(&keys, 4, BOUNDS).unwrap();
    assert_eq!(index.fibre(0).unwrap().members(), &[1, 5]);
    assert_eq!(index.fibre(1).unwrap().members(), &[3]);
    assert_eq!(index.fibre(2).unwrap().members(), &[0, 2, 4]);
    assert!(index.fibre(3).unwrap().is_empty());
    assert!(index.fibre(4).is_none());
    assert_eq!(index.representative(2).unwrap().member(), 0);
    verify_dense_fibres(&keys, &index).unwrap();
}

#[test]
fn exhaustive_fibre_detects_a_property_missed_by_its_representative() {
    let index = compile_dense_fibres(&[0, 0], 1, BOUNDS).unwrap();
    let property = [false, true];
    assert!(!property[index.representative(0).unwrap().member() as usize]);
    assert!(index
        .fibre(0)
        .unwrap()
        .iter()
        .any(|member| property[member as usize]));
}

#[test]
fn bounded_exhaustive_oracle_matches_direct_grouping() {
    for member_count in 0..=6 {
        for key_count in 1_u32..=3 {
            let assignments = usize::pow(key_count as usize, member_count as u32);
            for mut code in 0..assignments {
                let mut keys = vec![0_u32; member_count];
                for key in &mut keys {
                    *key = (code % key_count as usize) as u32;
                    code /= key_count as usize;
                }
                let index = compile_dense_fibres(&keys, key_count, BOUNDS).unwrap();
                verify_dense_fibres(&keys, &index).unwrap();
                for key in 0..key_count {
                    let direct = keys
                        .iter()
                        .enumerate()
                        .filter_map(|(member, &source_key)| {
                            (source_key == key).then_some(member as u32)
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(index.fibre(key).unwrap().members(), direct);
                }
            }
        }
    }
}

#[test]
fn malformed_inputs_and_partitions_fail_closed() {
    assert_eq!(
        compile_dense_fibres(
            &[0],
            1,
            DenseFibreBounds {
                max_keys: 0,
                max_members: 1,
            }
        ),
        Err(DenseFibreError::EmptyBound)
    );
    assert!(matches!(
        compile_dense_fibres(&[1], 1, BOUNDS),
        Err(DenseFibreError::InvalidKey { .. })
    ));

    let keys = [0, 1];
    let mut duplicate = compile_dense_fibres(&keys, 2, BOUNDS).unwrap();
    duplicate.members[1] = 0;
    assert_eq!(
        verify_dense_fibres(&keys, &duplicate),
        Err(DenseFibreError::DuplicateMember { member: 0 })
    );

    let mut misclassified = compile_dense_fibres(&keys, 2, BOUNDS).unwrap();
    misclassified.members.swap(0, 1);
    assert!(matches!(
        verify_dense_fibres(&keys, &misclassified),
        Err(DenseFibreError::MisclassifiedMember { .. })
    ));
}

#[test]
fn repeated_queries_allocate_nothing() {
    let index = compile_dense_fibres(&[2, 0, 2, 1, 2, 0], 4, BOUNDS).unwrap();
    let (checksum, events) = measure_allocations(|| {
        let _guard = HotLoopAllocationGuard::enter();
        let mut checksum = 0_u64;
        for _ in 0..100_000 {
            for key in 0..4 {
                for member in index.fibre(key).unwrap().iter() {
                    checksum = checksum.wrapping_add(u64::from(member) + u64::from(key));
                }
            }
        }
        checksum
    });
    assert_ne!(checksum, 0);
    assert_eq!(events.allocations, 0);
    assert_eq!(events.reallocations, 0);
    assert_eq!(events.deallocations, 0);
}
