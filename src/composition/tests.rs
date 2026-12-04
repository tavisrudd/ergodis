use super::*;

#[test]
fn literal_block_composition_retains_labels() {
    let inner = CostTable::from_entries::<2>(
        1,
        1,
        [
            (Matrix::new::<2>(1, 1, vec![0]).unwrap(), 0),
            (Matrix::new::<2>(1, 1, vec![1]).unwrap(), 1),
        ],
    )
    .unwrap();
    let blocks = [
        Matrix::new::<2>(1, 1, vec![1]).unwrap(),
        Matrix::new::<2>(1, 1, vec![1]).unwrap(),
    ];
    let table = CompositionTable::compose::<2>(&blocks, &inner).unwrap();
    let answer = table
        .answer::<2>(&Matrix::new::<2>(1, 1, vec![1]).unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(answer.cost, 1);
    assert_eq!(answer.local_labels[0].as_slice(), &[0]);
    assert_eq!(answer.local_labels[1].as_slice(), &[1]);
}

#[test]
fn gf4_composition_retains_extension_field_labels() {
    use crate::field::Gf4;

    let inner = CostTable::from_entries_field::<Gf4>(
        1,
        1,
        [
            (Matrix::new_field::<Gf4>(1, 1, vec![0]).unwrap(), 0),
            (Matrix::new_field::<Gf4>(1, 1, vec![1]).unwrap(), 1),
            (Matrix::new_field::<Gf4>(1, 1, vec![2]).unwrap(), 2),
            (Matrix::new_field::<Gf4>(1, 1, vec![3]).unwrap(), 3),
        ],
    )
    .unwrap();
    let blocks = [
        Matrix::new_field::<Gf4>(1, 1, vec![2]).unwrap(),
        Matrix::new_field::<Gf4>(1, 1, vec![1]).unwrap(),
    ];
    let table = CompositionTable::compose_field::<Gf4>(&blocks, &inner).unwrap();
    let target = Matrix::new_field::<Gf4>(1, 1, vec![3]).unwrap();
    let answer = table.answer_field::<Gf4>(&target).unwrap().unwrap();
    assert_eq!(answer.cost, 2);
    assert_eq!(answer.local_labels[0].as_slice(), &[1]);
    assert_eq!(answer.local_labels[1].as_slice(), &[1]);
}

#[test]
fn cost_and_composition_tables_reject_cross_field_labels() {
    use crate::field::Gf4;

    let quaternary = Matrix::new_field::<Gf4>(1, 1, vec![1]).unwrap();
    let binary = Matrix::new::<2>(1, 1, vec![1]).unwrap();
    let table = CostTable::from_entries_field::<Gf4>(1, 1, [(quaternary, 0)]).unwrap();
    assert!(table.cost(&binary).is_none());
    assert!(matches!(
        table.entries::<2>(),
        Err(CompositionError::Matrix(MatrixError::FieldMismatch))
    ));
    assert!(matches!(
        CostTable::from_entries_field::<Gf4>(1, 1, [(binary.clone(), 0)]),
        Err(CompositionError::Matrix(MatrixError::FieldMismatch))
    ));
    assert!(matches!(
        CompositionTable::compose_field::<Gf4>(&[binary], &table),
        Err(CompositionError::Matrix(MatrixError::FieldMismatch))
    ));
}

#[test]
fn gf4_scalar_composition_matches_exhaustive_two_block_oracle() {
    use crate::field::Gf4;

    for costs in [[0, 3, 1, 2], [4, 0, 4, 1], [2, 2, 2, 2]] {
        let inner = CostTable::from_entries_field::<Gf4>(
            1,
            1,
            costs.into_iter().enumerate().map(|(label, cost)| {
                (
                    Matrix::new_field::<Gf4>(1, 1, vec![label as u8]).unwrap(),
                    cost,
                )
            }),
        )
        .unwrap();
        for left_factor in 0..4 {
            for right_factor in 0..4 {
                let blocks = [
                    Matrix::new_field::<Gf4>(1, 1, vec![left_factor]).unwrap(),
                    Matrix::new_field::<Gf4>(1, 1, vec![right_factor]).unwrap(),
                ];
                let table = CompositionTable::compose_field::<Gf4>(&blocks, &inner).unwrap();
                for target_value in 0..4 {
                    let target = Matrix::new_field::<Gf4>(1, 1, vec![target_value]).unwrap();
                    let answer = table.answer_field::<Gf4>(&target).unwrap();
                    let mut expected = None;
                    for left_label in 0..4 {
                        for right_label in 0..4 {
                            let value = Gf4::add(
                                Gf4::mul(left_factor, left_label),
                                Gf4::mul(right_factor, right_label),
                            );
                            if value != target_value {
                                continue;
                            }
                            let candidate = (
                                costs[left_label as usize] + costs[right_label as usize],
                                left_label,
                                right_label,
                            );
                            if expected.is_none_or(|incumbent| candidate < incumbent) {
                                expected = Some(candidate);
                            }
                        }
                    }
                    match (answer, expected) {
                        (None, None) => {}
                        (Some(answer), Some((cost, left_label, right_label))) => {
                            assert_eq!(answer.cost, cost);
                            assert_eq!(answer.local_labels[0].as_slice(), &[left_label]);
                            assert_eq!(answer.local_labels[1].as_slice(), &[right_label]);
                        }
                        mismatch => {
                            panic!("composition/oracle feasibility mismatch: {mismatch:?}")
                        }
                    }
                }
            }
        }
    }
}

#[cfg(feature = "parallel")]
#[test]
fn gf4_parallel_composition_matches_sequential_witnesses() {
    use crate::field::Gf4;
    let (inner, blocks) = quaternary_composition_fixture();
    let sequential = CompositionTable::compose_field::<Gf4>(&blocks, &inner).unwrap();
    let parallel = CompositionTable::compose_parallel_field::<Gf4>(&blocks, &inner).unwrap();
    assert_eq!(parallel.transitions(), sequential.transitions());
    for encoded in [0u8, 1, 2, 3, 27, 108, 255] {
        let target = Matrix::new_field::<Gf4>(
            4,
            1,
            (0..4)
                .map(|shift| (encoded >> (2 * shift)) & 3)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let sequential_answer = sequential.answer_field::<Gf4>(&target).unwrap().unwrap();
        let parallel_answer = parallel.answer_field::<Gf4>(&target).unwrap().unwrap();
        assert_eq!(parallel_answer.cost, sequential_answer.cost);
        assert_eq!(parallel_answer.local_labels, sequential_answer.local_labels);
    }
}

#[cfg(feature = "parallel")]
#[test]
fn target_aware_parallel_composition_matches_sequential_witnesses() {
    use crate::field::Gf4;
    let (ordinary, blocks) = quaternary_composition_fixture();
    let target = CostTable::from_entries_field::<Gf4>(
        4,
        1,
        ordinary
            .entries_field::<Gf4>()
            .unwrap()
            .into_iter()
            .map(|(label, cost)| (label, 4 - cost)),
    )
    .unwrap();
    let sequential =
        CompositionTable::compose_with_target_field::<Gf4>(&blocks, &ordinary, &target, 0).unwrap();
    let parallel =
        CompositionTable::compose_with_target_parallel_field::<Gf4>(&blocks, &ordinary, &target, 0)
            .unwrap();
    assert_eq!(parallel.transitions(), sequential.transitions());
    for encoded in [0u8, 1, 2, 3, 27, 108, 255] {
        let label = Matrix::new_field::<Gf4>(
            4,
            1,
            (0..4)
                .map(|shift| (encoded >> (2 * shift)) & 3)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let sequential_answer = sequential.answer_field::<Gf4>(&label).unwrap().unwrap();
        let parallel_answer = parallel.answer_field::<Gf4>(&label).unwrap().unwrap();
        assert_eq!(parallel_answer.cost, sequential_answer.cost);
        assert_eq!(parallel_answer.local_labels, sequential_answer.local_labels);
    }
}

#[test]
fn target_aware_tables_compose_through_two_levels_with_witnesses() {
    let ordinary = CostTable::from_entries::<2>(
        1,
        1,
        [
            (Matrix::new::<2>(1, 1, vec![0]).unwrap(), 0),
            (Matrix::new::<2>(1, 1, vec![1]).unwrap(), 1),
        ],
    )
    .unwrap();
    let target = CostTable::from_entries::<2>(
        1,
        1,
        [
            (Matrix::new::<2>(1, 1, vec![0]).unwrap(), 2),
            (Matrix::new::<2>(1, 1, vec![1]).unwrap(), 0),
        ],
    )
    .unwrap();
    let blocks = [
        Matrix::new::<2>(1, 1, vec![1]).unwrap(),
        Matrix::new::<2>(1, 1, vec![1]).unwrap(),
    ];
    let ordinary_level_one = CompositionTable::compose::<2>(&blocks, &ordinary).unwrap();
    let target_level_one =
        CompositionTable::compose_with_target_field::<Prime<2>>(&blocks, &ordinary, &target, 0)
            .unwrap();
    let ordinary_table = ordinary_level_one.cost_table_field::<Prime<2>>().unwrap();
    let target_table = target_level_one.cost_table_field::<Prime<2>>().unwrap();
    let target_label = Matrix::new::<2>(1, 1, vec![1]).unwrap();
    assert_eq!(ordinary_table.cost(&target_label), Some(1));
    assert_eq!(target_table.cost(&target_label), Some(0));
    let level_two = CompositionTable::compose_with_target_field::<Prime<2>>(
        &blocks,
        &ordinary_table,
        &target_table,
        0,
    )
    .unwrap();
    let answer = level_two.answer::<2>(&target_label).unwrap().unwrap();
    assert_eq!(answer.cost, 0);
    assert_eq!(answer.local_labels[0].as_slice(), &[1]);
    assert_eq!(answer.local_labels[1].as_slice(), &[0]);
    let expanded_target = target_level_one
        .answer::<2>(&answer.local_labels[0])
        .unwrap()
        .unwrap();
    assert_eq!(expanded_target.cost, 0);
    assert_eq!(expanded_target.local_labels[0].as_slice(), &[1]);
    assert_eq!(expanded_target.local_labels[1].as_slice(), &[0]);
}

#[test]
fn tower_expands_canonical_labels_to_a_budgeted_replay_tree() {
    let ordinary = CostTable::from_entries::<2>(
        1,
        1,
        [
            (Matrix::new::<2>(1, 1, vec![0]).unwrap(), 0),
            (Matrix::new::<2>(1, 1, vec![1]).unwrap(), 1),
        ],
    )
    .unwrap();
    let target = CostTable::from_entries::<2>(
        1,
        1,
        [
            (Matrix::new::<2>(1, 1, vec![0]).unwrap(), 2),
            (Matrix::new::<2>(1, 1, vec![1]).unwrap(), 0),
        ],
    )
    .unwrap();
    let blocks = || {
        vec![
            Matrix::new::<2>(1, 1, vec![1]).unwrap(),
            Matrix::new::<2>(1, 1, vec![1]).unwrap(),
        ]
        .into_boxed_slice()
    };
    let tower = CompositionTower::compile::<2>(
        &ordinary,
        &target,
        &[
            TowerLevel {
                outer_blocks: blocks(),
                target_block: 0,
            },
            TowerLevel {
                outer_blocks: blocks(),
                target_block: 0,
            },
        ],
    )
    .unwrap();
    let label = Matrix::new::<2>(1, 1, vec![1]).unwrap();
    let answer = tower.answer_target::<2>(&label, 7).unwrap().unwrap();
    assert_eq!(answer.cost, 0);
    assert_eq!(answer.witness_nodes, 7);
    assert!(answer.witness.target_normalized);
    assert!(answer.witness.children[0].target_normalized);
    assert!(!answer.witness.children[1].target_normalized);
    assert!(answer.witness.children[0].children[0].target_normalized);
    assert!(!answer.witness.children[0].children[1].target_normalized);
    let mut eager = Vec::new();
    fn flatten(
        witness: &TowerWitness,
        level_from_base: usize,
        output: &mut Vec<(usize, Vec<u8>, u32, bool, usize)>,
    ) {
        output.push((
            level_from_base,
            witness.label.as_slice().to_vec(),
            witness.cost,
            witness.target_normalized,
            witness.children.len(),
        ));
        for child in &witness.children {
            flatten(child, level_from_base - 1, output);
        }
    }
    flatten(&answer.witness, 2, &mut eager);
    let mut streamed = Vec::new();
    let summary = tower
        .replay_target_witness::<2>(&label, 7, |visit| {
            streamed.push((
                visit.level_from_base,
                visit.label_data.to_vec(),
                visit.cost,
                visit.target_normalized,
                visit.child_count,
            ));
        })
        .unwrap()
        .unwrap();
    assert_eq!(summary.cost, answer.cost);
    assert_eq!(summary.witness_nodes, answer.witness_nodes);
    assert_eq!(streamed, eager);
    assert!(matches!(
        tower.answer_target::<2>(&label, 6),
        Err(CompositionError::WitnessBudget {
            required: 7,
            budget: 6
        })
    ));
    assert!(matches!(
        tower.replay_target_witness::<2>(&label, 6, |_| {}),
        Err(CompositionError::WitnessBudget {
            required: 7,
            budget: 6
        })
    ));
}

#[test]
fn tower_rejects_recursion_unsafe_depth() {
    let table = CostTable::from_entries::<2>(1, 1, [(Matrix::new::<2>(1, 1, vec![0]).unwrap(), 0)])
        .unwrap();
    let levels = (0..=MAX_TOWER_DEPTH)
        .map(|_| TowerLevel {
            outer_blocks: Box::new([]),
            target_block: 0,
        })
        .collect::<Vec<_>>();
    assert!(matches!(
        CompositionTower::compile::<2>(&table, &table, &levels),
        Err(CompositionError::TowerDepth {
            depth: 257,
            limit: 256
        })
    ));
}

#[cfg(feature = "parallel")]
#[test]
fn parallel_composition_matches_costs_and_canonical_witnesses() {
    let entries = (0u16..256)
        .map(|bits| {
            let data = (0..8)
                .map(|shift| ((bits >> shift) & 1) as u8)
                .collect::<Vec<_>>();
            (Matrix::new::<2>(8, 1, data).unwrap(), bits.count_ones())
        })
        .collect::<Vec<_>>();
    let inner = CostTable::from_entries::<2>(8, 1, entries).unwrap();
    let identity = Matrix::new::<2>(
        8,
        8,
        (0..64)
            .map(|index| u8::from(index / 8 == index % 8))
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let blocks = [
        identity.clone(),
        identity.clone(),
        identity.clone(),
        identity,
    ];
    let sequential = CompositionTable::compose::<2>(&blocks, &inner).unwrap();
    assert_eq!(sequential.transitions(), 256 + 3 * 256 * 256);
    for workers in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .build()
            .unwrap();
        let parallel =
            pool.install(|| CompositionTable::compose_parallel::<2>(&blocks, &inner).unwrap());
        assert_eq!(parallel.transitions(), sequential.transitions());
        assert_eq!(parallel.len(), sequential.len());
        for bits in 0u16..256 {
            let target = Matrix::new::<2>(
                8,
                1,
                (0..8)
                    .map(|shift| ((bits >> shift) & 1) as u8)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            let sequential_answer = sequential.answer::<2>(&target).unwrap().unwrap();
            let parallel_answer = parallel.answer::<2>(&target).unwrap().unwrap();
            assert_eq!(parallel_answer.cost, sequential_answer.cost);
            assert_eq!(parallel_answer.cost, bits.count_ones());
            assert_eq!(parallel_answer.local_labels.len(), blocks.len());
            assert!(parallel_answer.local_labels[..blocks.len() - 1]
                .iter()
                .all(|label| label.as_slice().iter().all(|&value| value == 0)));
            assert_eq!(parallel_answer.local_labels.last().unwrap(), &target);
            for (parallel_label, sequential_label) in parallel_answer
                .local_labels
                .iter()
                .zip(&sequential_answer.local_labels)
            {
                assert_eq!(parallel_label, sequential_label);
            }
        }
    }
}

fn tie_witnesses() -> (Vec<CompositionWitnessNode>, u32, u32, u32) {
    let mut witnesses = Vec::new();
    let mut parent = ROOT_WITNESS;
    for block in 0..31 {
        parent = push_witness(&mut witnesses, parent, 0, block).unwrap();
    }
    let left = push_witness(&mut witnesses, parent, 1, 31).unwrap();
    let right = push_witness(&mut witnesses, parent, 2, 31).unwrap();
    let incumbent = push_witness(&mut witnesses, right, 3, 32).unwrap();
    (witnesses, left, right, incumbent)
}

fn compare_ties(
    witnesses: &[CompositionWitnessNode],
    left: u32,
    right: u32,
    incumbent: u32,
    parallel: bool,
    paths: (&mut [u32], &mut [u32]),
) -> bool {
    #[cfg(feature = "parallel")]
    if parallel {
        return pending_is_better(
            witnesses,
            PendingComposition {
                cost: 0,
                parent: left,
                choice: 3,
            },
            PendingComposition {
                cost: 0,
                parent: right,
                choice: 3,
            },
            paths,
        )
        .unwrap();
    }
    let _ = (right, parallel);
    path_is_lex_smaller(witnesses, left, 3, incumbent, paths).unwrap()
}

#[test]
fn tie_comparisons_do_not_allocate() {
    let (witnesses, left, right, incumbent) = tie_witnesses();
    let mut candidate_path = [0u32; 33];
    let mut incumbent_path = [0u32; 33];
    for parallel in [false, true] {
        let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            for _ in 0..256 {
                assert!(compare_ties(
                    &witnesses,
                    left,
                    right,
                    incumbent,
                    parallel,
                    (&mut candidate_path, &mut incumbent_path),
                ));
            }
        });
        assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    }
}

#[test]
fn prepared_tie_paths_preserve_order_and_refuse_wrong_depths() {
    let (witnesses, _, _, _) = tie_witnesses();
    for (incumbent, node) in witnesses.iter().enumerate() {
        let expected = path_choices(&witnesses, incumbent as u32);
        let mut candidate_path = vec![0u32; expected.len()];
        let mut incumbent_path = vec![0u32; expected.len()];
        for choice in 0..=4 {
            let mut candidate = path_choices(&witnesses, node.parent);
            candidate.push(choice);
            let better = candidate < expected;
            assert_eq!(
                path_is_lex_smaller(
                    &witnesses,
                    node.parent,
                    choice,
                    incumbent as u32,
                    (&mut candidate_path, &mut incumbent_path)
                )
                .unwrap(),
                better,
            );
            #[cfg(feature = "parallel")]
            for cost in [0, 1, 2] {
                assert_eq!(
                    pending_is_better(
                        &witnesses,
                        PendingComposition {
                            cost,
                            parent: node.parent,
                            choice
                        },
                        PendingComposition {
                            cost: 1,
                            parent: node.parent,
                            choice: node.choice
                        },
                        (&mut candidate_path, &mut incumbent_path)
                    )
                    .unwrap(),
                    cost < 1 || (cost == 1 && better)
                );
            }
        }
        assert!(matches!(
            virtual_path(
                &witnesses,
                node.parent,
                node.choice,
                &mut candidate_path[..expected.len() - 1]
            ),
            Err(CompositionError::Shape)
        ));
        candidate_path.push(0);
        assert!(matches!(
            virtual_path(&witnesses, node.parent, node.choice, &mut candidate_path),
            Err(CompositionError::Shape)
        ));
    }
}

#[test]
#[ignore = "retained counter and profile probe"]
fn tie_comparison_counter_guard() {
    let (witnesses, left, right, incumbent) = tie_witnesses();
    let mut candidate_path = [0u32; 33];
    let mut incumbent_path = [0u32; 33];
    let repeats: usize = std::env::var("ERGODIS_TIE_REPEATS")
        .unwrap()
        .parse()
        .unwrap();
    let parallel = std::env::var("ERGODIS_TIE_PARALLEL").unwrap() == "1";
    let mut accepted = 0;
    for _ in 0..repeats {
        accepted += usize::from(compare_ties(
            std::hint::black_box(&witnesses),
            left,
            right,
            incumbent,
            parallel,
            (&mut candidate_path, &mut incumbent_path),
        ));
    }
    assert_eq!(accepted, repeats);
    println!("READOUT depth=33 accepted_per_comparison=1");
}

#[cfg(feature = "parallel")]
fn quaternary_composition_fixture() -> (CostTable, [Matrix; 2]) {
    use crate::field::Gf4;

    let entries = (0u16..256)
        .map(|encoded| {
            let data = (0..4)
                .map(|shift| ((encoded >> (2 * shift)) & 3) as u8)
                .collect::<Vec<_>>();
            let cost = data.iter().map(|&entry| u32::from(entry != 0)).sum();
            (Matrix::new_field::<Gf4>(4, 1, data).unwrap(), cost)
        })
        .collect::<Vec<_>>();
    let inner = CostTable::from_entries_field::<Gf4>(4, 1, entries).unwrap();
    let identity = Matrix::new_field::<Gf4>(
        4,
        4,
        (0..16)
            .map(|index| u8::from(index / 4 == index % 4))
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let blocks = [identity.clone(), identity];
    (inner, blocks)
}

#[cfg(feature = "parallel")]
#[test]
#[ignore = "transition pools still allocate"]
fn composition_transitions_do_not_allocate() {
    use crate::field::Gf4;
    let (inner, blocks) = quaternary_composition_fixture();
    for workers in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .build()
            .unwrap();
        pool.broadcast(|_| {});
        for parallel in [false, true] {
            let (_, events) = ergodis_test_alloc::measure_allocations(|| {
                let measurement = ergodis_test_alloc::current_measurement();
                for _ in 0..3 {
                    let table = pool
                        .install(|| {
                            measurement.scope(|| {
                                CompositionTable::compose_impl::<Gf4>(
                                    &blocks, &inner, None, parallel, true,
                                )
                            })
                        })
                        .unwrap();
                    assert_eq!(table.transitions(), 65_792);
                    assert_eq!(table.len(), 256);
                }
            });
            assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
        }
    }
}

#[cfg(feature = "parallel")]
#[test]
#[ignore = "retained transition counter and profile probe"]
fn composition_transition_counter_guard() {
    use crate::field::Gf4;
    let (inner, blocks) = quaternary_composition_fixture();
    let target = CostTable::from_entries_field::<Gf4>(
        4,
        1,
        inner
            .entries_field::<Gf4>()
            .unwrap()
            .into_iter()
            .map(|(label, cost)| (label, 4 - cost)),
    )
    .unwrap();
    let repeats: usize = std::env::var("ERGODIS_COMPOSITION_REPEATS")
        .unwrap()
        .parse()
        .unwrap();
    let parallel = std::env::var("ERGODIS_COMPOSITION_PARALLEL").unwrap() == "1";
    let targeted = std::env::var("ERGODIS_COMPOSITION_TARGET").unwrap() == "1";
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(std::env::var("RAYON_NUM_THREADS").unwrap().parse().unwrap())
        .build()
        .unwrap();
    pool.broadcast(|_| {});
    let mut last = None;
    let mut work = 0;
    for _ in 0..repeats {
        let table = pool
            .install(|| {
                CompositionTable::compose_impl::<Gf4>(
                    &blocks,
                    &inner,
                    targeted.then_some((&target, 0)),
                    parallel,
                    false,
                )
            })
            .unwrap();
        work += table.transitions();
        last = Some(table);
    }
    let table = last.unwrap();
    let mut digest = blake3::Hasher::new();
    let mut choices = vec![0; blocks.len()];
    for record in &table.records {
        digest.update(table.labels.get(record.label).data);
        digest.update(&record.cost.to_le_bytes());
        fill_path_choices(&table.witnesses, record.witness, &mut choices).unwrap();
        for choice in &choices {
            digest.update(&choice.to_le_bytes());
        }
    }
    assert_eq!(work / repeats as u64, 65_792);
    println!(
        "READOUT transitions={} labels={} fingerprint={}",
        work / repeats as u64,
        table.len(),
        digest.finalize().to_hex()
    );
}
