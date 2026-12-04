use super::*;
use proptest::prelude::*;

#[test]
fn finds_assignment_across_packed_block_boundary() {
    let first = OrbitOption {
        label: 7,
        residue: vec![1; 25].into_boxed_slice(),
        totals: vec![2].into_boxed_slice(),
    };
    let second = OrbitOption {
        label: 9,
        residue: vec![2; 25].into_boxed_slice(),
        totals: vec![3].into_boxed_slice(),
    };
    let result =
        ternary_orbit_syndrome_search(&[vec![first], vec![second]], &[0; 25], &[5]).unwrap();
    assert_eq!(result.choices.as_deref(), Some(&[7, 9][..]));
}

#[test]
fn product_balanced_split_accounts_for_unequal_families() {
    let family = |option_len| FamilyRecord {
        option_start: 0,
        option_len,
        _reserved: [0; 2],
    };
    assert_eq!(
        balanced_product_split(&[family(2), family(2), family(64)]),
        2
    );
    assert_eq!(
        balanced_product_split(&[family(2), family(16), family(2)]),
        2
    );
}

#[test]
fn product_balanced_split_preserves_first_witness() {
    let sizes = [2usize, 5, 2];
    let mut label = 0u32;
    let families: Vec<Vec<OrbitOption>> = sizes
        .into_iter()
        .map(|size| {
            (0..size)
                .map(|option| {
                    let answer = OrbitOption {
                        label,
                        residue: vec![(label % 3) as u8, (option % 3) as u8].into_boxed_slice(),
                        totals: Box::new([]),
                    };
                    label += 1;
                    answer
                })
                .collect()
        })
        .collect();
    for left in 0..3 {
        for right in 0..3 {
            let target = [left, right];
            let expected = ternary_orbit_syndrome_search(&families, &target, &[]).unwrap();
            let answer = ternary_orbit_syndrome_meet_in_middle(&families, &target, &[]).unwrap();
            assert_eq!(answer.choices, expected.choices);
        }
    }
}

#[test]
fn dead_memo_stops_at_its_presized_capacity() {
    let mut memo = DeadMemo::with_capacity(1, 1).unwrap();
    let maximum = memo.maximum_records;
    let record_pointer = memo.records.as_ptr();
    let word_pointer = memo.words.as_ptr();
    for family in 0..maximum as u32 + 10 {
        memo.insert(family, &[TritBlock::default()], &[]).unwrap();
    }
    assert!(memo.saturated());
    assert_eq!(memo.records.len(), maximum);
    assert_eq!(memo.records.as_ptr(), record_pointer);
    assert_eq!(memo.words.as_ptr(), word_pointer);
}

#[test]
fn iterative_search_handles_deep_singleton_products() {
    const FAMILIES: usize = 50_000;
    let option = OrbitOption {
        label: 7,
        residue: Box::new([]),
        totals: Box::new([]),
    };
    let families = vec![vec![option]; FAMILIES];
    let answer = ternary_orbit_syndrome_search(&families, &[], &[]).unwrap();
    assert_eq!(answer.states_examined, FAMILIES as u64 + 1);
    assert_eq!(answer.choices.as_ref().unwrap().len(), FAMILIES);
    assert!(!answer.memo_saturated);
}

#[test]
fn iterative_product_loop_allocates_nothing() {
    let families = (0..8)
        .map(|family| {
            vec![
                OrbitOption {
                    label: 2 * family,
                    residue: vec![0, 0].into_boxed_slice(),
                    totals: Box::new([]),
                },
                OrbitOption {
                    label: 2 * family + 1,
                    residue: vec![1, 1].into_boxed_slice(),
                    totals: Box::new([]),
                },
            ]
        })
        .collect::<Vec<_>>();
    let (result, events) =
        measure_allocations(|| ternary_orbit_syndrome_search(&families, &[0, 1], &[]));
    let answer = result.unwrap();
    assert!(!answer.feasible());
    assert!(answer.states_examined > families.len() as u64);
    assert!(answer.memo_states > 0);
    assert_eq!(events, Default::default());
    let (_, events) = measure_allocations(|| {
        for _ in 0..3 {
            let balanced = ternary_orbit_syndrome_meet_in_middle(&families, &[0, 1], &[]).unwrap();
            let count_split =
                ternary_orbit_syndrome_meet_in_middle_count_split(&families, &[0, 1], &[]).unwrap();
            assert_eq!(balanced, count_split);
            assert!(!balanced.feasible());
            assert_eq!(balanced.right_assignments, 16);
            assert_eq!(balanced.unique_right_states, 3);
        }
    });
    assert_eq!(events, Default::default());
}

#[test]
fn meet_in_middle_rejects_oversized_table_before_enumeration() {
    let option = |label| OrbitOption {
        label,
        residue: Box::new([]),
        totals: Box::new([]),
    };
    let families = (0..50)
        .map(|family| vec![option(2 * family), option(2 * family + 1)])
        .collect::<Vec<_>>();
    assert_eq!(
        ternary_orbit_syndrome_meet_in_middle(&families, &[], &[]),
        Err(OrbitError::TooLarge)
    );
}

#[test]
fn prepared_meet_enumeration_never_grows_even_when_full() {
    let families = [FamilyRecord {
        option_start: 0,
        option_len: 17,
        _reserved: [0; 2],
    }];
    let options = (0..17)
        .map(|label| PackedOptionRecord {
            label,
            residue_start: 0,
            totals_start: label,
            _reserved: 0,
        })
        .collect::<Vec<_>>();
    let residues = [TritBlock::default()];
    let option_totals = (0..17).collect::<Vec<i64>>();
    for reservation in [0, 1, 17] {
        for _ in 0..3 {
            let mut table = MeetTable::new(2, 1, reservation).unwrap();
            let mut packed = [TritBlock::default()];
            let mut totals = [0];
            let mut choices = Vec::with_capacity(1);
            let mut assignments = 0;
            let (result, events) = measure_allocations(|| {
                enumerate_right::<true>(
                    0,
                    1,
                    &families,
                    &options,
                    &residues,
                    &option_totals,
                    1,
                    1,
                    &mut packed,
                    &mut totals,
                    &mut choices,
                    &mut table,
                    &mut assignments,
                )
            });
            assert_eq!(events, Default::default());
            assert_eq!(table.records.len(), reservation);
            assert_eq!(table.words.len(), 2 * reservation);
            assert_eq!(table.choices.len(), reservation);
            if reservation == 17 {
                assert_eq!(result, Ok(()));
                assert_eq!(assignments, 17);
                for label in 0..17 {
                    assert_eq!(table.get(&residues, &[label]), Some(&[label as u32][..]));
                }
            } else {
                assert_eq!(result, Err(OrbitError::TooLarge));
                assert_eq!(assignments, reservation as u64 + 1);
            }
        }
    }
}

#[test]
fn prepared_meet_table_preserves_collision_chains_and_first_choices_at_capacity() {
    let packed = [TritBlock::default()];
    let mut table = MeetTable::new(2, 1, 2).unwrap();
    table.insert::<true>(&packed, &[3], &[7]).unwrap();
    // Place the unequal full key in the next key's bucket to force a collision.
    let first_hash = MeetTable::hash(&packed, &[3]);
    let second_hash = MeetTable::hash(&packed, &[4]);
    table.heads.remove(&first_hash);
    table.heads.insert(second_hash, 0);
    table.insert::<true>(&packed, &[4], &[9]).unwrap();
    assert_eq!(table.records[1].next_same_hash, 0);
    table.insert::<true>(&packed, &[4], &[99]).unwrap();
    assert_eq!(table.get(&packed, &[4]), Some(&[9][..]));
    assert_eq!(table.records.len(), 2);
    table.heads.insert(first_hash, 0);
    assert_eq!(table.get(&packed, &[3]), Some(&[7][..]));
    assert_eq!(
        table.insert::<true>(&packed, &[5], &[11]),
        Err(OrbitError::TooLarge)
    );
    assert_eq!(table.records.len(), 2);
    assert_eq!(table.words.len(), 4);
    assert_eq!(table.choices.len(), 2);
}

#[test]
fn meet_table_rejects_unaddressable_preparation() {
    assert!(matches!(
        MeetTable::new(usize::MAX, 1, 2),
        Err(OrbitError::TooLarge)
    ));
    assert!(matches!(
        MeetTable::new(1, usize::MAX, 2),
        Err(OrbitError::TooLarge)
    ));
    if let Some(unaddressable) = (u32::MAX as usize).checked_add(1) {
        assert!(matches!(
            MeetTable::new(0, 0, unaddressable),
            Err(OrbitError::TooLarge)
        ));
    }
}

proptest! {
    #[test]
    fn packed_search_matches_four_choice_brute_force(
        width in 0usize..50,
        seed in any::<u64>(),
        target_total in -2i32..7,
    ) {
        let mut state = seed;
        let mut digit = || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            ((state >> 32) % 3) as u8
        };
        let residues: Vec<Vec<u8>> = (0..4)
            .map(|_| (0..width).map(|_| digit()).collect())
            .collect();
        let totals = [
            (seed % 4) as i32 - 1,
            ((seed >> 4) % 4) as i32 - 1,
            ((seed >> 8) % 4) as i32 - 1,
            ((seed >> 12) % 4) as i32 - 1,
        ];
        let target: Vec<u8> = (0..width).map(|_| digit()).collect();
        let families = vec![
            vec![
                OrbitOption { label: 0, residue: residues[0].clone().into(), totals: vec![totals[0]].into() },
                OrbitOption { label: 1, residue: residues[1].clone().into(), totals: vec![totals[1]].into() },
            ],
            vec![
                OrbitOption { label: 2, residue: residues[2].clone().into(), totals: vec![totals[2]].into() },
                OrbitOption { label: 3, residue: residues[3].clone().into(), totals: vec![totals[3]].into() },
            ],
        ];
        let expected = [(0usize, 2usize), (0, 3), (1, 2), (1, 3)]
            .iter()
            .find(|&&(left, right)| {
                totals[left] + totals[right] == target_total
                    && (0..width).all(|coordinate| {
                        (residues[left][coordinate] + residues[right][coordinate]) % 3
                            == target[coordinate]
                    })
            })
            .map(|&(left, right)| [left as u32, right as u32]);
        let answer = ternary_orbit_syndrome_search(&families, &target, &[target_total]).unwrap();
        let correlated = ternary_orbit_syndrome_search_correlated(
            &families,
            &target,
            &[target_total],
            8,
        )
        .unwrap();
        let meet = ternary_orbit_syndrome_meet_in_middle(
            &families,
            &target,
            &[target_total],
        )
        .unwrap();
        let diagnostic = ternary_orbit_syndrome_meet_in_middle_unreserved(
            &families, &target, &[target_total],
        ).unwrap();
        let count_split = ternary_orbit_syndrome_meet_in_middle_count_split(
            &families, &target, &[target_total],
        ).unwrap();
        prop_assert_eq!(&diagnostic, &meet);
        prop_assert_eq!(&count_split.choices, &meet.choices);
        prop_assert_eq!(answer.feasible(), expected.is_some());
        prop_assert_eq!(&correlated.choices, &answer.choices);
        prop_assert_eq!(&meet.choices, &answer.choices);
        prop_assert!(correlated.correlated_suffix_states > 0);
        if let Some(expected) = expected {
            prop_assert_eq!(answer.choices.as_deref(), Some(&expected[..]));
        }
    }
}
