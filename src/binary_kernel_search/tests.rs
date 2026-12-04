use super::*;
use ergodis_test_alloc::{measure_allocations, AllocationEvents};

#[test]
fn maximum_weight_witness_is_present_even_without_a_target_hit() {
    let maximum = BinaryKernelSearchSummary::from_witness_weight(7, Some(u16::MAX), 0);
    assert!(maximum.has_witness());
    assert!(!maximum.target_hit());
    assert_eq!(maximum.best_weight, u16::MAX);
    assert_eq!(maximum.completed_trials, 7);

    let hit = BinaryKernelSearchSummary::from_witness_weight(7, Some(u16::MAX), u16::MAX);
    assert!(hit.has_witness());
    assert!(hit.target_hit());
    assert_eq!(hit.best_weight, u16::MAX);

    let absent = BinaryKernelSearchSummary::from_witness_weight(7, None, u16::MAX);
    assert!(!absent.has_witness());
    assert!(!absent.target_hit());
    assert_eq!(absent.best_weight, u16::MAX);

    let below = BinaryKernelSearchSummary::from_witness_weight(7, Some(u16::MAX - 1), u16::MAX);
    assert!(below.has_witness());
    assert!(below.target_hit());
    assert_eq!(below.best_weight, u16::MAX - 1);
}

fn pack(rows: &[&[u16]], columns: usize) -> Vec<u64> {
    let words = columns.div_ceil(64);
    let mut packed = vec![0_u64; rows.len() * words];
    for (row, support) in rows.iter().enumerate() {
        for &coordinate in *support {
            packed[row * words + usize::from(coordinate) / 64] |=
                1_u64 << (usize::from(coordinate) % 64);
        }
    }
    packed
}

#[test]
fn targeted_and_best_effort_find_and_replay_nontrivial_words() {
    let physical = pack(&[&[0, 1]], 3);
    let logical = pack(&[&[2]], 3);
    let compiled = CompiledBinaryKernelSearch::compile(3, &physical, 1, &logical, 1).unwrap();
    let options = BinaryKernelTrialOptions::new(1, 2, 16).unwrap();
    let mut workspace = compiled.workspace(7).unwrap();
    let targeted = workspace.search_targeted(&compiled, 10, options).unwrap();
    assert!(targeted.target_hit());
    assert_eq!(targeted.best_weight, 1);
    compiled.verify_support(workspace.witness()).unwrap();

    workspace.reseed(7);
    let exhaustive = workspace
        .search_best_effort(&compiled, 10, options)
        .unwrap();
    assert_eq!(exhaustive.completed_trials, 10);
    assert_eq!(exhaustive.best_weight, 1);
    compiled.verify_support(workspace.witness()).unwrap();
}

#[test]
fn order_two_can_beat_every_systematic_basis_row() {
    let physical = pack(&[&[0, 2, 3], &[1, 2, 3]], 4);
    let logical = pack(&[&[2]], 4);
    let compiled = CompiledBinaryKernelSearch::compile(4, &physical, 2, &logical, 1).unwrap();
    let witness = (1..1000).find_map(|seed| {
        let mut order_one = compiled.workspace(seed).unwrap();
        let one = order_one
            .search_targeted(
                &compiled,
                1,
                BinaryKernelTrialOptions::new(2, 1, 4).unwrap(),
            )
            .unwrap();
        if one.has_witness() {
            return None;
        }
        let mut order_two = compiled.workspace(seed).unwrap();
        let two = order_two
            .search_targeted(
                &compiled,
                1,
                BinaryKernelTrialOptions::new(2, 2, 4).unwrap(),
            )
            .unwrap();
        two.has_witness().then(|| order_two.witness().to_vec())
    });
    assert_eq!(witness, Some(vec![2, 3]));
}

fn trial_problem(columns: u16) -> CompiledBinaryKernelSearch {
    let physical = pack(
        &[&[0, 1, 2, 3], &[1, 2, 4, 5], &[0, 3, 4, 5]],
        usize::from(columns),
    );
    let logical = pack(&[&[0, 2, 4, 6], &[1, 3, 5, 7]], usize::from(columns));
    CompiledBinaryKernelSearch::compile(columns, &physical, 3, &logical, 2).unwrap()
}

#[test]
fn hot_trial_loop_allocates_nothing() {
    let compiled = trial_problem(8);
    let mut workspace = compiled.workspace(17).unwrap();
    for order in [1, 2] {
        let options = BinaryKernelTrialOptions::new(0, order, 8).unwrap();
        for retain_best in [false, true] {
            let (_, events) = measure_allocations(|| {
                for _ in 0..4 {
                    if retain_best {
                        workspace
                            .search_best_effort(&compiled, 256, options)
                            .unwrap();
                    } else {
                        workspace.search_targeted(&compiled, 256, options).unwrap();
                    }
                }
            });
            assert_eq!(events, AllocationEvents::default());
        }
    }
}

#[test]
fn worker_thread_trial_loops_allocate_nothing() {
    let compiled = trial_problem(8);
    let options = BinaryKernelTrialOptions::new(1, 2, 8).unwrap();
    let mut workspaces = [
        compiled.workspace(17).unwrap(),
        compiled.workspace(29).unwrap(),
    ];
    let (_, events) = measure_allocations(|| {
        let measurement = ergodis_test_alloc::current_measurement();
        std::thread::scope(|scope| {
            for workspace in &mut workspaces {
                scope.spawn(|| {
                    measurement.scope(|| {
                        for order in [1, 2] {
                            let options = BinaryKernelTrialOptions {
                                osd_order: order,
                                ..options
                            };
                            for _ in 0..4 {
                                workspace
                                    .search_best_effort(&compiled, 256, options)
                                    .unwrap();
                                workspace.search_targeted(&compiled, 256, options).unwrap();
                            }
                        }
                    })
                });
            }
        });
    });
    assert_eq!(events, AllocationEvents::default());
}

#[test]
fn systematic_order_two_agrees_with_an_independent_exhaustive_oracle() {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    for columns in 3_u16..=8 {
        for case in 0..64_u64 {
            let rank = columns - 2;
            let mut physical = vec![0_u64; usize::from(rank)];
            for row in 0..rank {
                state ^= state >> 12;
                state ^= state << 25;
                state ^= state >> 27;
                physical[usize::from(row)] = (1_u64 << row) | ((state & 3) << rank);
            }
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            let logical = [state & ((1_u64 << columns) - 1)];
            let compiled =
                CompiledBinaryKernelSearch::compile(columns, &physical, rank, &logical, 1).unwrap();
            let expected = (1_u64..1_u64 << columns)
                .filter(|&word| {
                    physical
                        .iter()
                        .all(|&row| (row & word).count_ones() & 1 == 0)
                })
                .filter(|&word| (logical[0] & word).count_ones() & 1 != 0)
                .map(u64::count_ones)
                .min()
                .map(|weight| weight as u16);
            let mut workspace = compiled.workspace(case + u64::from(columns)).unwrap();
            let summary = workspace
                .search_best_effort(
                    &compiled,
                    1,
                    BinaryKernelTrialOptions::new(columns, 2, 2).unwrap(),
                )
                .unwrap();
            assert_eq!(
                summary.has_witness().then_some(summary.best_weight),
                expected
            );
            if expected.is_some() {
                compiled.verify_support(workspace.witness()).unwrap();
            }
        }
    }
}

#[test]
fn malformed_rows_options_workspaces_and_supports_fail_closed() {
    assert!(matches!(
        CompiledBinaryKernelSearch::compile(3, &[0b1000], 1, &[1], 1),
        Err(BinaryKernelSearchError::NonCanonicalRow)
    ));
    assert_eq!(
        BinaryKernelTrialOptions::new(1, 3, 1),
        Err(BinaryKernelSearchError::InvalidOptions)
    );
    let left = CompiledBinaryKernelSearch::compile(3, &[0b11], 1, &[0b100], 1).unwrap();
    let right = CompiledBinaryKernelSearch::compile(4, &[0b11], 1, &[0b100], 1).unwrap();
    let mut workspace = left.workspace(1).unwrap();
    assert_eq!(
        workspace.search_targeted(&right, 1, BinaryKernelTrialOptions::new(1, 1, 1).unwrap()),
        Err(BinaryKernelSearchError::WorkspaceMismatch)
    );
    assert_eq!(
        left.verify_support(&[0]),
        Err(BinaryKernelSearchError::PhysicalViolation)
    );
    assert_eq!(
        left.verify_support(&[0, 0]),
        Err(BinaryKernelSearchError::InvalidSupport)
    );
    assert_eq!(
        left.verify_support(&[0, 1]),
        Err(BinaryKernelSearchError::TrivialSupport)
    );
}

#[test]
fn seeded_trial_transcript_preserves_modes_and_incumbents() {
    use sha2::{Digest, Sha256};

    let mut transcript = Sha256::new();
    for columns in [8, 130] {
        let compiled = trial_problem(columns);
        for order in [1, 2] {
            for retain_best in [false, true] {
                for target in [0, 1, 3] {
                    for seed in [0, 7, 17, 29] {
                        let options = BinaryKernelTrialOptions::new(target, order, 8).unwrap();
                        let mut workspace = compiled.workspace(seed).unwrap();
                        for trials in [0, 1, 7, 1] {
                            let summary = if retain_best {
                                workspace
                                    .search_best_effort(&compiled, trials, options)
                                    .unwrap()
                            } else {
                                workspace
                                    .search_targeted(&compiled, trials, options)
                                    .unwrap()
                            };
                            transcript.update(summary.completed_trials.to_le_bytes());
                            transcript.update(summary.best_weight.to_le_bytes());
                            transcript.update([summary.target_hit, summary.witness_present]);
                            transcript.update(workspace.rng.0.to_le_bytes());
                            for values in [
                                &*workspace.work,
                                &*workspace.kernel_rows,
                                &*workspace.kernel_logicals,
                            ] {
                                for value in values {
                                    transcript.update(value.to_le_bytes());
                                }
                            }
                            for values in [
                                &*workspace.order,
                                &*workspace.pivots,
                                &*workspace.kernel_weights,
                                &*workspace.kernel_order,
                                workspace.witness(),
                            ] {
                                for value in values {
                                    transcript.update(value.to_le_bytes());
                                }
                            }
                            transcript.update(&*workspace.pivot_marker);
                            if summary.has_witness() {
                                compiled.verify_support(workspace.witness()).unwrap();
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(
        format!("{:x}", transcript.finalize()),
        "589f34acbde11b0726eac75b35e3f19c8c266d9c2b3732fa3897296322a72242"
    );
}
