use super::*;

#[test]
fn layered_oracle_compiler_matches_generic_minimization() {
    let counts = [4_u32, 5, 3];
    let layered_generators = [
        LayeredGeneratorSpec {
            source_sort: 0,
            target_sort: 1,
        },
        LayeredGeneratorSpec {
            source_sort: 0,
            target_sort: 1,
        },
        LayeredGeneratorSpec {
            source_sort: 1,
            target_sort: 2,
        },
        LayeredGeneratorSpec {
            source_sort: 0,
            target_sort: 2,
        },
    ];
    let local_transition = |generator: u32, state: u32| match generator {
        0 => (state + 1) % 5,
        1 => (2 * state + 1) % 5,
        2 => (state + 1) % 3,
        3 => (2 * state) % 3,
        _ => unreachable!(),
    };
    let observation = |sort: u32, state: u32| (sort + state * state) % 3;
    let direct =
        compile_layered_observational(&counts, &layered_generators, observation, local_transition)
            .unwrap();
    verify_layered_observational(
        &counts,
        &layered_generators,
        observation,
        local_transition,
        &direct,
    )
    .unwrap();
    let mut corrupted = direct.clone();
    corrupted.generator_transitions[0] = u32::MAX;
    assert!(verify_layered_observational(
        &counts,
        &layered_generators,
        observation,
        local_transition,
        &corrupted,
    )
    .is_err());
    let chain_generators = &layered_generators[..3];
    let expected_frozen =
        compile_layered_observational(&counts, chain_generators, observation, local_transition)
            .unwrap()
            .into_frozen(&counts, &[0])
            .unwrap();
    let direct_frozen = compile_layered_frozen_chain_observational(
        &counts,
        chain_generators,
        &[0],
        observation,
        local_transition,
    )
    .unwrap();
    assert_eq!(direct_frozen, expected_frozen);
    let mut chain_audit = Vec::new();
    let audited_frozen = compile_layered_frozen_chain_audited(
        &counts,
        chain_generators,
        &[0],
        observation,
        local_transition,
        &mut chain_audit,
    )
    .unwrap();
    assert_eq!(audited_frozen, direct_frozen);
    verify_frozen_layered_chain_audit(&audited_frozen, &mut std::io::Cursor::new(&chain_audit))
        .unwrap();
    let mut corrupted_chain_audit = chain_audit.clone();
    let last = corrupted_chain_audit.len() - 1;
    corrupted_chain_audit[last] ^= 1;
    assert!(verify_frozen_layered_chain_audit(
        &audited_frozen,
        &mut std::io::Cursor::new(corrupted_chain_audit),
    )
    .is_err());
    let mut full_transition_calls = 0_usize;
    compile_layered_observational(
        &counts,
        &layered_generators,
        observation,
        |generator, state| {
            full_transition_calls += 1;
            local_transition(generator, state)
        },
    )
    .unwrap();
    assert_eq!(full_transition_calls, 17);
    let mut chain_transition_calls = 0_usize;
    compile_layered_frozen_chain_observational(
        &counts,
        chain_generators,
        &[0],
        observation,
        |generator, state| {
            chain_transition_calls += 1;
            local_transition(generator, state)
        },
    )
    .unwrap();
    assert_eq!(chain_transition_calls, 13);
    let expected_dag_frozen = direct.clone().into_frozen(&counts, &[0, 1]).unwrap();
    let (dag_frozen, frontier) = compile_layered_frozen_observational(
        &counts,
        &layered_generators,
        &[0, 1],
        observation,
        local_transition,
    )
    .unwrap();
    assert_eq!(dag_frozen, expected_dag_frozen);
    assert_eq!(
        frontier,
        LayeredFrontierMetrics {
            peak_live_state_classes: 12,
            peak_live_class_maps: 3,
            peak_signature_words: 16,
        }
    );
    let mut dag_audit = Vec::new();
    let (audited_dag_frozen, audited_frontier) = compile_layered_frozen_dag_audited(
        &counts,
        &layered_generators,
        &[0, 1],
        observation,
        local_transition,
        &mut dag_audit,
    )
    .unwrap();
    assert_eq!(audited_dag_frozen, dag_frozen);
    assert_eq!(audited_frontier, frontier);
    verify_frozen_layered_dag_audit(&audited_dag_frozen, &mut std::io::Cursor::new(&dag_audit))
        .unwrap();
    let mut corrupted_dag_audit = dag_audit.clone();
    corrupted_dag_audit[0] ^= 1;
    assert!(verify_frozen_layered_dag_audit(
        &audited_dag_frozen,
        &mut std::io::Cursor::new(corrupted_dag_audit),
    )
    .is_err());
    assert!(compile_layered_frozen_chain_observational(
        &counts,
        &layered_generators,
        &[0],
        observation,
        local_transition,
    )
    .is_err());

    let raw_ranges = [0_u32, 4, 9];
    let observations = counts
        .iter()
        .enumerate()
        .flat_map(|(sort, &count)| (0..count).map(move |state| observation(sort as u32, state)))
        .collect::<Vec<_>>();
    let generators = layered_generators
        .iter()
        .enumerate()
        .map(|(generator, spec)| GeneratorSpec {
            source_sort: spec.source_sort,
            target_sort: spec.target_sort,
            transitions: (0..counts[spec.source_sort as usize])
                .map(|state| {
                    raw_ranges[spec.target_sort as usize]
                        + local_transition(generator as u32, state)
                })
                .collect(),
        })
        .collect::<Vec<_>>();
    let presentation = FinitePresentation::new(counts, observations, generators).unwrap();
    let generic =
        compile_observational_with_policy(&presentation, CertificatePolicy::QuotientOnly).unwrap();
    assert_eq!(direct.metrics().classes, generic.metrics().classes);
    for (sort, range) in presentation.sorts().iter().enumerate() {
        let class_range = direct.class_ranges()[sort];
        for left in range.start..range.end() {
            assert!(
                class_range.contains(direct.state_classes()[left as usize]),
                "sort={sort} state={left} class={}",
                direct.state_classes()[left as usize]
            );
            for right in range.start..range.end() {
                assert_eq!(
                    direct.state_classes()[left as usize] == direct.state_classes()[right as usize],
                    generic.state_classes()[left as usize]
                        == generic.state_classes()[right as usize]
                );
            }
        }
    }
    for (class, &representative) in direct.class_representatives().iter().enumerate() {
        assert_eq!(
            direct.state_classes()[representative as usize],
            class as u32,
            "class={class} representative={representative}"
        );
    }
    verify_compilation(&presentation, &direct).unwrap();
    let mut audit = Vec::new();
    write_layered_audit(
        &counts,
        &layered_generators,
        observation,
        local_transition,
        &direct,
        &mut audit,
    )
    .unwrap();
    let frozen = direct.into_frozen(&counts, &[0]).unwrap();
    verify_frozen_layered_audit(&frozen, &mut std::io::Cursor::new(&audit)).unwrap();
    let limits = FrozenObservationLimits {
        maximum_sorts: 3,
        maximum_states: 12,
        maximum_entry_states: 4,
        maximum_classes: generic.metrics().classes,
        maximum_generators: layered_generators.len(),
        maximum_transitions: generic.storage().quotient_bytes,
    };
    let mut frozen_bytes = Vec::new();
    write_frozen_observation(&frozen, &mut frozen_bytes).unwrap();
    let mut unreferenced_transition = frozen.clone();
    let mut transitions =
        std::mem::take(&mut unreferenced_transition.generator_transitions).into_vec();
    transitions.push(unreferenced_transition.class_ranges[1].start);
    unreferenced_transition.generator_transitions = transitions.into_boxed_slice();
    assert!(write_frozen_observation(&unreferenced_transition, &mut Vec::new()).is_err());
    let loaded = read_frozen_observation(&mut std::io::Cursor::new(&frozen_bytes), limits).unwrap();
    assert_eq!(loaded.storage(), frozen.storage());
    let original_fingerprint = frozen_observation_fingerprint(&loaded).unwrap();
    let mut changed_entry = loaded.clone();
    let entry_class = &mut changed_entry.entry_classes[0];
    let entry_range = changed_entry.class_ranges[0];
    assert!(entry_range.len > 1);
    *entry_class = entry_range.start + (*entry_class - entry_range.start + 1) % entry_range.len;
    assert_ne!(
        frozen_observation_fingerprint(&changed_entry).unwrap(),
        original_fingerprint
    );
    let mut changed_metrics = loaded.clone();
    changed_metrics.metrics.refinement_rounds += 1;
    assert_ne!(
        frozen_observation_fingerprint(&changed_metrics).unwrap(),
        original_fingerprint
    );
    verify_frozen_layered_audit(&loaded, &mut std::io::Cursor::new(&audit)).unwrap();
    let too_small = FrozenObservationLimits {
        maximum_classes: limits.maximum_classes - 1,
        ..limits
    };
    assert!(read_frozen_observation(&mut std::io::Cursor::new(&frozen_bytes), too_small).is_err());
    let mut corrupted_frozen = frozen_bytes.clone();
    let last = corrupted_frozen.len() - 1;
    corrupted_frozen[last] ^= 1;
    assert!(read_frozen_observation(&mut std::io::Cursor::new(corrupted_frozen), limits).is_err());
    let mut overlong_frozen = frozen_bytes.clone();
    overlong_frozen[8] |= 0x80;
    overlong_frozen.insert(9, 0);
    assert!(read_frozen_observation(&mut std::io::Cursor::new(overlong_frozen), limits).is_err());
    let mut corrupted_audit = audit.clone();
    corrupted_audit[0] ^= 1;
    assert!(
        verify_frozen_layered_audit(&frozen, &mut std::io::Cursor::new(corrupted_audit)).is_err()
    );
    let mut corrupted_record = audit.clone();
    let last = corrupted_record.len() - 1;
    corrupted_record[last] ^= 1;
    assert!(
        verify_frozen_layered_audit(&frozen, &mut std::io::Cursor::new(corrupted_record)).is_err()
    );
    let mut truncated_audit = audit.clone();
    truncated_audit.pop();
    assert!(
        verify_frozen_layered_audit(&frozen, &mut std::io::Cursor::new(truncated_audit)).is_err()
    );
    let mut trailing_audit = audit;
    trailing_audit.push(0);
    assert!(
        verify_frozen_layered_audit(&frozen, &mut std::io::Cursor::new(trailing_audit)).is_err()
    );
    assert_eq!(frozen.storage().entry_states, counts[0] as usize);
    assert!(frozen.storage().payload_bytes < generic.storage().quotient_bytes);
    for state in 0..counts[0] {
        let class = frozen.entry_class(0, state).unwrap();
        assert_eq!(class, generic.state_classes()[state as usize]);
        let target = frozen.transition(0, class).unwrap();
        assert_eq!(
            frozen.output(target),
            Some(generic.class_outputs()[target as usize])
        );
        assert!(frozen.representative(target).is_some());
    }
}

#[test]
fn dag_frontier_compiler_matches_random_small_presentations() {
    for seed in 0_u32..48 {
        let sort_count = 2 + seed as usize % 5;
        let counts = (0..sort_count)
            .map(|sort| 1 + (seed.wrapping_mul(17) + sort as u32 * 11) % 6)
            .collect::<Vec<_>>();
        let mut generators = Vec::new();
        let mut random = seed.wrapping_add(0x9e37_79b9);
        for source in 0..sort_count {
            for target in source + 1..sort_count {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                if random & 3 != 0 {
                    continue;
                }
                for _ in 0..=random as usize % 2 {
                    generators.push(LayeredGeneratorSpec {
                        source_sort: source as u32,
                        target_sort: target as u32,
                    });
                }
            }
        }
        let observation = |sort: u32, state: u32| (seed + sort * 3 + state * state) % 5;
        let transition = |generator: u32, state: u32| {
            let spec = generators[generator as usize];
            let target_count = counts[spec.target_sort as usize];
            (state
                .wrapping_mul(7 + generator * 2)
                .wrapping_add(seed + spec.source_sort + spec.target_sort))
                % target_count
        };
        let entry_sorts = (0..sort_count as u32).collect::<Vec<_>>();
        let expected = compile_layered_observational(&counts, &generators, observation, transition)
            .unwrap()
            .into_frozen(&counts, &entry_sorts)
            .unwrap();
        let mut audit = Vec::new();
        let (actual, frontier) = compile_layered_frozen_dag_audited(
            &counts,
            &generators,
            &entry_sorts,
            observation,
            transition,
            &mut audit,
        )
        .unwrap();
        assert_eq!(actual, expected, "seed={seed}");
        assert!(frontier.peak_live_state_classes <= counts.iter().sum::<u32>() as usize);
        verify_frozen_layered_dag_audit(&actual, &mut std::io::Cursor::new(audit)).unwrap();

        let plan = plan_layered_greedy_schedule(&counts, &generators).unwrap();
        for spec in &generators {
            assert!(
                plan.original_to_scheduled[spec.source_sort as usize]
                    < plan.original_to_scheduled[spec.target_sort as usize]
            );
        }
        let scheduled_counts = plan
            .order
            .iter()
            .map(|&original| counts[original as usize])
            .collect::<Vec<_>>();
        let scheduled_generators = generators
            .iter()
            .map(|spec| LayeredGeneratorSpec {
                source_sort: plan.original_to_scheduled[spec.source_sort as usize],
                target_sort: plan.original_to_scheduled[spec.target_sort as usize],
            })
            .collect::<Vec<_>>();
        let scheduled_entries = (0..sort_count as u32).collect::<Vec<_>>();
        let (_, scheduled_frontier) = compile_layered_frozen_observational(
            &scheduled_counts,
            &scheduled_generators,
            &scheduled_entries,
            |scheduled_sort, state| observation(plan.order[scheduled_sort as usize], state),
            transition,
        )
        .unwrap();
        assert_eq!(scheduled_frontier, plan.frontier, "seed={seed}");
    }

    let counts = [0_u32, 0, 0];
    let generators = [
        LayeredGeneratorSpec {
            source_sort: 0,
            target_sort: 2,
        },
        LayeredGeneratorSpec {
            source_sort: 1,
            target_sort: 2,
        },
    ];
    let mut audit = Vec::new();
    let (frozen, frontier) = compile_layered_frozen_dag_audited(
        &counts,
        &generators,
        &[0, 1, 2],
        |_, _| unreachable!(),
        |_, _| unreachable!(),
        &mut audit,
    )
    .unwrap();
    assert_eq!(
        frontier,
        LayeredFrontierMetrics {
            peak_live_state_classes: 0,
            peak_live_class_maps: 2,
            peak_signature_words: 0,
        }
    );
    verify_frozen_layered_dag_audit(&frozen, &mut std::io::Cursor::new(audit)).unwrap();

    assert!(plan_layered_greedy_schedule(
        &[1, 1],
        &[
            LayeredGeneratorSpec {
                source_sort: 0,
                target_sort: 1,
            },
            LayeredGeneratorSpec {
                source_sort: 1,
                target_sort: 0,
            },
        ],
    )
    .is_err());
}

#[test]
fn minimizes_and_certifies_a_typed_chain() {
    let presentation = FinitePresentation::new(
        [3, 2],
        vec![0, 0, 0, 0, 1],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 1,
            transitions: vec![3, 4, 3].into_boxed_slice(),
        }],
    )
    .unwrap();
    let compiled = compile_observational(&presentation).unwrap();
    assert_eq!(compiled.metrics().classes, 4);
    assert_eq!(compiled.metrics().refinement_rounds, 1);
    assert_eq!(compiled.state_classes()[0], compiled.state_classes()[2]);
    assert_ne!(compiled.state_classes()[0], compiled.state_classes()[1]);
    verify_compilation(&presentation, &compiled).unwrap();
}

#[test]
fn quotient_only_matches_exhaustive_without_pair_evidence() {
    let presentation = FinitePresentation::new(
        [3, 2],
        vec![0, 0, 0, 0, 1],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 1,
            transitions: vec![3, 4, 3].into_boxed_slice(),
        }],
    )
    .unwrap();
    let exhaustive = compile_observational(&presentation).unwrap();
    let quotient_only =
        compile_observational_with_policy(&presentation, CertificatePolicy::QuotientOnly).unwrap();
    let split =
        compile_observational_with_policy(&presentation, CertificatePolicy::SplitTranscript)
            .unwrap();

    assert_eq!(
        quotient_only.certificate_policy(),
        CertificatePolicy::QuotientOnly
    );
    assert_eq!(quotient_only.state_classes(), exhaustive.state_classes());
    assert_eq!(quotient_only.class_ranges(), exhaustive.class_ranges());
    assert_eq!(quotient_only.class_outputs(), exhaustive.class_outputs());
    assert_eq!(quotient_only.storage().certificate_bytes, 0);
    assert_eq!(quotient_only.metrics().separators, 0);
    let (reference_classes, reference_ranges, reference_rounds) =
        minimize_partition(&presentation).unwrap();
    assert_eq!(quotient_only.state_classes(), &reference_classes[..]);
    assert_eq!(quotient_only.class_ranges(), &reference_ranges[..]);
    assert_eq!(reference_rounds, 1);
    verify_compilation(&presentation, &quotient_only).unwrap();
    assert_eq!(split.state_classes(), exhaustive.state_classes());
    assert_eq!(split.split_records().len(), 1);
    assert_eq!(split.storage().certificate_bytes, 16);
    verify_compilation(&presentation, &split).unwrap();

    let mut corrupt_split = split.clone();
    corrupt_split.split_records[0].new_block += 1;
    assert!(matches!(
        verify_compilation(&presentation, &corrupt_split),
        Err(ObservationalError::CompiledShape)
    ));
    let mut missing_split = split.clone();
    missing_split.split_records = Box::default();
    assert!(matches!(
        verify_compilation(&presentation, &missing_split),
        Err(ObservationalError::Partition)
    ));
    let mut unknown_generator = split.clone();
    unknown_generator.split_records[0].generator = u32::MAX;
    assert!(matches!(
        verify_compilation(&presentation, &unknown_generator),
        Err(ObservationalError::CompiledShape)
    ));

    let mut stream = Vec::new();
    let (streamed_compiled, streamed) =
        compile_observational_to_separator_stream(&presentation, &mut stream).unwrap();
    assert_eq!(
        streamed_compiled.state_classes(),
        exhaustive.state_classes()
    );
    assert_eq!(streamed_compiled.storage().certificate_bytes, 0);
    assert_eq!(streamed.separators, exhaustive.metrics().separators);
    assert_eq!(
        streamed.separator_steps,
        exhaustive.metrics().separator_steps
    );
    assert!(stream.starts_with(SEPARATOR_STREAM_MAGIC));
    let mut footer = vec![0];
    footer.extend_from_slice(&(streamed.separators as u64).to_le_bytes());
    footer.extend_from_slice(&(streamed.separator_steps as u64).to_le_bytes());
    assert!(stream.ends_with(&footer));
    assert_eq!(
        verify_exhaustive_separator_stream(
            &presentation,
            &streamed_compiled,
            &mut stream.as_slice(),
        )
        .unwrap(),
        streamed
    );
    let last = stream.len() - 1;
    stream[last] ^= 1;
    assert!(matches!(
        verify_exhaustive_separator_stream(
            &presentation,
            &streamed_compiled,
            &mut stream.as_slice(),
        ),
        Err(SeparatorFileError::Format)
    ));
    assert!(matches!(
        write_exhaustive_separator_stream(&presentation, &exhaustive, &mut Vec::new()),
        Err(SeparatorFileError::Policy)
    ));
}

#[test]
fn separator_arena_reconstructs_multistep_paths_in_forward_order() {
    let presentation = FinitePresentation::new(
        [8],
        [0, 0, 0, 0, 0, 0, 0, 1],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: [1, 2, 3, 3, 5, 6, 7, 7].into(),
        }],
    )
    .unwrap();
    let mut search = SeparatorSearch::with_capacity(8);
    let (path, left_output, right_output) =
        distinguishing_path(&presentation, 0, 4, &mut search).unwrap();
    assert_eq!(path, &[0, 0, 0]);
    assert_eq!((left_output, right_output), (0, 1));
}

#[test]
fn quotient_only_uses_the_small_half_kernel_on_a_long_chain() {
    const STATES: u32 = 16_384;
    let mut observations = vec![0_u32; STATES as usize];
    observations[STATES as usize - 1] = 1;
    let presentation = FinitePresentation::new(
        [STATES],
        observations,
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: (0..STATES)
                .map(|state| (state + 1).min(STATES - 1))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        }],
    )
    .unwrap();
    let compiled =
        compile_observational_with_policy(&presentation, CertificatePolicy::QuotientOnly).unwrap();
    assert_eq!(compiled.class_outputs().len(), STATES as usize);
    assert!(compiled.split_records().is_empty());
    verify_compilation(&presentation, &compiled).unwrap();
}

#[test]
fn verifier_rejects_classes_shared_across_sorts() {
    let presentation = FinitePresentation::new([1, 1], vec![0, 0], []).unwrap();
    let mut compiled =
        compile_observational_with_policy(&presentation, CertificatePolicy::QuotientOnly).unwrap();
    compiled.class_ranges = vec![
        SortRange { start: 0, len: 1 },
        SortRange { start: 0, len: 1 },
    ]
    .into_boxed_slice();
    compiled.state_classes = vec![0, 0].into_boxed_slice();
    compiled.class_outputs = vec![0].into_boxed_slice();
    compiled.class_representatives = vec![0].into_boxed_slice();

    assert_eq!(
        verify_compilation(&presentation, &compiled),
        Err(ObservationalError::CompiledShape)
    );
}

#[test]
fn split_transcript_handles_cycles_and_empty_sorts() {
    let cycle = FinitePresentation::new(
        [3],
        vec![1, 0, 0],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: vec![1, 2, 0].into_boxed_slice(),
        }],
    )
    .unwrap();
    let compiled =
        compile_observational_with_policy(&cycle, CertificatePolicy::SplitTranscript).unwrap();
    assert_eq!(compiled.metrics().classes, 3);
    assert_eq!(compiled.split_records().len(), 1);
    verify_compilation(&cycle, &compiled).unwrap();

    let empty_sort = FinitePresentation::new([0, 2], vec![0, 1], []).unwrap();
    let compiled =
        compile_observational_with_policy(&empty_sort, CertificatePolicy::SplitTranscript).unwrap();
    assert_eq!(compiled.metrics().classes, 2);
    assert!(compiled.split_records().is_empty());
    verify_compilation(&empty_sort, &compiled).unwrap();
}

#[test]
fn multiway_transcript_replays_and_rejects_corruption() {
    let presentation = FinitePresentation::new(
        [6],
        vec![0, 0, 0, 0, 0, 1],
        [
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: vec![1, 2, 3, 4, 5, 5].into_boxed_slice(),
            },
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: vec![2, 3, 4, 5, 5, 5].into_boxed_slice(),
            },
        ],
    )
    .unwrap();
    let mut compiled =
        compile_observational_with_policy(&presentation, CertificatePolicy::MultiwayTranscript)
            .unwrap();
    assert_eq!(compiled.class_outputs().len(), 6);
    assert!(!compiled.multiway_records().is_empty());
    verify_compilation(&presentation, &compiled).unwrap();
    compiled.multiway_records[0].new_block_count += 1;
    assert_eq!(
        verify_compilation(&presentation, &compiled),
        Err(ObservationalError::Partition)
    );
}

const ALL_CERTIFICATE_POLICIES: [CertificatePolicy; 5] = [
    CertificatePolicy::QuotientOnly,
    CertificatePolicy::SplitTranscript,
    CertificatePolicy::MultiwayTranscript,
    CertificatePolicy::AdaptiveTranscript,
    CertificatePolicy::ExhaustivePairAudit,
];

/// Compile under every policy and require the identical quotient: same
/// canonical class ids, ranges, outputs, and class transitions.
fn assert_every_policy_agrees(presentation: &FinitePresentation, label: &str) {
    let reference =
        compile_observational_with_policy(presentation, CertificatePolicy::ExhaustivePairAudit)
            .unwrap_or_else(|error| panic!("{label}: audit failed: {error:?}"));
    for policy in ALL_CERTIFICATE_POLICIES {
        let compiled = compile_observational_with_policy(presentation, policy)
            .unwrap_or_else(|error| panic!("{label}: {policy:?} failed: {error:?}"));
        assert_eq!(
            compiled.state_classes, reference.state_classes,
            "{label}: {policy:?} partition differs from the audited quotient"
        );
        assert_eq!(
            compiled.class_ranges, reference.class_ranges,
            "{label}: {policy:?}"
        );
        assert_eq!(
            compiled.class_outputs, reference.class_outputs,
            "{label}: {policy:?}"
        );
        assert_eq!(
            compiled.generator_transitions, reference.generator_transitions,
            "{label}: {policy:?} class transitions differ"
        );
        // The deferred path must produce the same partition too; it only
        // moves the verification, never the refinement.
        let deferred = compile_observational_with_deferred_verification(presentation, policy)
            .unwrap_or_else(|error| panic!("{label}: deferred {policy:?} failed: {error:?}"));
        assert_eq!(
            deferred.state_classes, reference.state_classes,
            "{label}: {policy:?}"
        );
        verify_compilation(presentation, &deferred)
            .unwrap_or_else(|error| panic!("{label}: deferred {policy:?} verify: {error:?}"));
    }
}

/// Deterministic multi-sort presentation with self-referencing and
/// cross-sort generators, driven by an xorshift stream.
fn pseudo_random_presentation(
    seed: u64,
    sizes: &[u32],
    generator_count: usize,
    observation_values: u32,
) -> FinitePresentation {
    let mut state = seed | 1;
    let mut next = move |bound: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % bound) as u32
    };
    let starts = sizes
        .iter()
        .scan(0_u32, |acc, &len| {
            let start = *acc;
            *acc += len;
            Some(start)
        })
        .collect::<Vec<_>>();
    let total = sizes.iter().sum::<u32>();
    let observations = (0..total)
        .map(|_| next(u64::from(observation_values)))
        .collect::<Vec<_>>();
    let generators = (0..generator_count)
        .map(|_| {
            let source = next(sizes.len() as u64) as usize;
            let target = next(sizes.len() as u64) as usize;
            GeneratorSpec {
                source_sort: source as u32,
                target_sort: target as u32,
                transitions: (0..sizes[source])
                    .map(|_| starts[target] + next(u64::from(sizes[target])))
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            }
        })
        .collect::<Vec<_>>();
    FinitePresentation::new(sizes.iter().copied(), observations, generators).unwrap()
}

/// Bit vectors of `width` bits with at most one pinned coordinate. Sort 0
/// holds the unpinned vectors; sort `1 + i` holds `(vector, bit)` pairs
/// with coordinate `i` overridden by `bit`. Generators pin a coordinate
/// from sort 0 and re-pin the same coordinate inside its own sort, so a
/// refined block routinely contains its own predecessors. The observation
/// is a threshold on the effective population count.
fn pinned_coordinate_presentation(width: u32, threshold: u32) -> FinitePresentation {
    let vectors = 1_u32 << width;
    let mut sizes = vec![vectors];
    sizes.extend(std::iter::repeat_n(vectors * 2, width as usize));
    let sort_start = |sort: u32| -> u32 {
        if sort == 0 {
            0
        } else {
            vectors + (sort - 1) * vectors * 2
        }
    };
    let effective = |vector: u32, coordinate: u32, bit: u32| -> u32 {
        (vector & !(1 << coordinate)) | (bit << coordinate)
    };
    let mut observations = Vec::with_capacity(sizes.iter().sum::<u32>() as usize);
    observations.extend((0..vectors).map(|vector| u32::from(vector.count_ones() >= threshold)));
    for coordinate in 0..width {
        for vector in 0..vectors {
            for bit in 0..2 {
                observations.push(u32::from(
                    effective(vector, coordinate, bit).count_ones() >= threshold,
                ));
            }
        }
    }
    let mut generators = Vec::new();
    for coordinate in 0..width {
        let target_sort = 1 + coordinate;
        for bit in 0..2 {
            generators.push(GeneratorSpec {
                source_sort: 0,
                target_sort,
                transitions: (0..vectors)
                    .map(|vector| sort_start(target_sort) + vector * 2 + bit)
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            });
            generators.push(GeneratorSpec {
                source_sort: target_sort,
                target_sort,
                transitions: (0..vectors * 2)
                    .map(|local| sort_start(target_sort) + (local / 2) * 2 + bit)
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            });
        }
    }
    FinitePresentation::new(sizes, observations, generators).unwrap()
}

#[test]
fn multiway_refiner_requeues_predecessors_of_self_referencing_new_blocks() {
    // One sort, one generator: the block {0, 1, 2, 5} splits into {0, 1}
    // and a new block {2, 5} whose members are their own predecessors.
    // Marking them dirty reorders the new block while it is enumerated,
    // so state 5's predecessor 3 must still be marked and {3, 4} split.
    let presentation = FinitePresentation::new(
        [6],
        vec![1, 1, 1, 0, 0, 1],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: vec![4, 3, 2, 5, 0, 2].into_boxed_slice(),
        }],
    )
    .unwrap();
    let compiled =
        compile_observational_with_policy(&presentation, CertificatePolicy::MultiwayTranscript)
            .unwrap();
    assert_eq!(compiled.state_classes.as_ref(), &[0, 1, 2, 3, 4, 2]);
    assert_eq!(compiled.multiway_records.len(), 3);
    assert_every_policy_agrees(&presentation, "six-state self loop");

    let second = FinitePresentation::new(
        [6],
        vec![1, 1, 0, 0, 1, 1],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: vec![2, 1, 5, 4, 2, 5].into_boxed_slice(),
        }],
    )
    .unwrap();
    assert_every_policy_agrees(&second, "second six-state self loop");
}

#[test]
fn every_certificate_policy_computes_the_same_quotient() {
    // Below the multiway admission gate the quotient-only and adaptive
    // policies route to the split transcript; the explicit multiway
    // policy is exercised directly.
    for seed in 1..=40_u64 {
        let sizes: &[u32] = match seed % 4 {
            0 => &[6],
            1 => &[5, 7],
            2 => &[9, 3, 6],
            _ => &[12, 12, 4, 8],
        };
        let generator_count = 1 + (seed % 9) as usize;
        let observation_values = 2 + (seed % 2) as u32;
        let presentation =
            pseudo_random_presentation(seed, sizes, generator_count, observation_values);
        assert_every_policy_agrees(&presentation, &format!("pseudo-random seed {seed}"));
    }
    // Wide alphabets engage the refinement-generator directory.
    for seed in 41..=48_u64 {
        let presentation = pseudo_random_presentation(seed, &[40, 24, 16], 14, 2);
        assert_every_policy_agrees(&presentation, &format!("wide alphabet seed {seed}"));
    }
    // At and above the admission gate the quotient-only and adaptive
    // policies select the multiway refiner, so all three multiway routes
    // must agree with the split transcript and the pair audit.
    let pinned = pinned_coordinate_presentation(8, 4);
    assert!(pinned.state_count() >= 4_096);
    assert!(multiway_is_admitted(&pinned));
    assert_every_policy_agrees(&pinned, "pinned coordinate, width 8");
    // A large pseudo-random shape above the gate; whether admission
    // selects multiway here depends on the drawn alphabet, so only
    // agreement is asserted.
    let large_random = pseudo_random_presentation(97, &[2_600, 1_500, 100], 6, 2);
    assert_every_policy_agrees(&large_random, "large pseudo-random");
}

#[test]
fn pair_audit_verifier_accepts_permuted_records_and_rejects_gaps() {
    // The canonical-order fast path and the set-based path must accept
    // the same certificates: a permuted record order still verifies, a
    // dropped record fails with the missing pair, a duplicate fails.
    let presentation = pinned_coordinate_presentation(3, 2);
    let mut compiled =
        compile_observational_with_policy(&presentation, CertificatePolicy::ExhaustivePairAudit)
            .unwrap();
    assert!(separators_are_canonical(&presentation, &compiled));
    assert!(compiled.separators.len() > 2);
    compiled.separators.swap(0, 1);
    assert!(!separators_are_canonical(&presentation, &compiled));
    verify_compilation(&presentation, &compiled).unwrap();
    let dropped = compiled.separators[0];
    let mut missing = compiled.clone();
    missing.separators = compiled.separators[1..].to_vec().into_boxed_slice();
    assert_eq!(
        verify_compilation(&presentation, &missing),
        Err(ObservationalError::MissingSeparator {
            left: dropped.left_state,
            right: dropped.right_state,
        })
    );
    let mut duplicated = compiled.clone();
    let mut records = compiled.separators.to_vec();
    records.push(records[0]);
    duplicated.separators = records.into_boxed_slice();
    assert!(matches!(
        verify_compilation(&presentation, &duplicated),
        Err(ObservationalError::Separator { .. })
    ));
}

#[test]
fn adaptive_transcript_dispatch_is_conservative() {
    const STATES: u32 = 4_096;
    let observations = (0..STATES)
        .map(|state| u32::from(state == STATES - 1))
        .collect::<Vec<_>>();
    let four_generators = (0..4)
        .map(|shift| GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: (0..STATES)
                .map(|state| (state + shift + 1) % STATES)
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        })
        .collect::<Vec<_>>();
    let random_shape =
        FinitePresentation::new([STATES], observations.clone(), four_generators).unwrap();
    assert!(multiway_is_admitted(&random_shape));
    let adaptive =
        compile_observational_with_policy(&random_shape, CertificatePolicy::AdaptiveTranscript)
            .unwrap();
    assert_eq!(
        adaptive.certificate_policy(),
        CertificatePolicy::MultiwayTranscript
    );

    let chain = FinitePresentation::new(
        [STATES],
        observations,
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: (0..STATES)
                .map(|state| (state + 1).min(STATES - 1))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        }],
    )
    .unwrap();
    assert!(!multiway_is_admitted(&chain));
    let adaptive =
        compile_observational_with_policy(&chain, CertificatePolicy::AdaptiveTranscript).unwrap();
    assert_eq!(
        adaptive.certificate_policy(),
        CertificatePolicy::SplitTranscript
    );
}

#[test]
fn theorem_reduction_removes_refinement_neutral_generators() {
    const STATES: u32 = 4_096;
    let shift = |amount| GeneratorSpec {
        source_sort: 0,
        target_sort: 0,
        transitions: (0..STATES)
            .map(|state| (state + amount) % STATES)
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    };
    let mut observations = vec![0_u32; STATES as usize + 2];
    observations[STATES as usize - 1] = 1;
    let presentation = FinitePresentation::new(
        [STATES, 2],
        observations,
        [
            shift(1),
            shift(2),
            shift(1),
            shift(3),
            shift(0),
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: vec![0; STATES as usize].into_boxed_slice(),
            },
            GeneratorSpec {
                source_sort: 0,
                target_sort: 1,
                transitions: (0..STATES)
                    .map(|state| STATES + state % 2)
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            },
            GeneratorSpec {
                source_sort: 1,
                target_sort: 1,
                transitions: vec![STATES + 1, STATES].into_boxed_slice(),
            },
        ],
    )
    .unwrap();

    let refinement = RefinementGenerators::new(&presentation).unwrap();
    assert_eq!(refinement.ids_from(0), &[0]);
    assert!(refinement.ids_from(1).is_empty());
    assert!(multiway_is_admitted(&presentation));

    let (multiway_classes, multiway_ranges, _, _) =
        minimize_partition_multiway(&presentation).unwrap();
    let (worklist_classes, worklist_ranges, _, _) =
        minimize_partition_worklist(&presentation).unwrap();
    assert_eq!(multiway_classes, worklist_classes);
    assert_eq!(multiway_ranges, worklist_ranges);
    let compiled =
        compile_observational_with_policy(&presentation, CertificatePolicy::AdaptiveTranscript)
            .unwrap();
    assert_eq!(
        compiled.certificate_policy(),
        CertificatePolicy::MultiwayTranscript
    );
    verify_compilation(&presentation, &compiled).unwrap();
}

#[test]
fn binary_backend_indexes_only_the_exact_generator_basis() {
    const STATES: u32 = 4_096;
    let affine = |multiplier: u32, offset: u32| GeneratorSpec {
        source_sort: 0,
        target_sort: 0,
        transitions: (0..STATES)
            .map(|state| (state.wrapping_mul(multiplier) + offset) & (STATES - 1))
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    };
    let bases = [(3, 1), (5, 7), (9, 11), (13, 17), (17, 19)];
    let generators = bases
        .into_iter()
        .cycle()
        .take(20)
        .map(|(multiplier, offset)| affine(multiplier, offset))
        .collect::<Vec<_>>();
    let observations = (0..STATES)
        .map(|state| u32::from(state == STATES - 1))
        .collect::<Vec<_>>();
    let presentation = FinitePresentation::new([STATES], observations, generators).unwrap();
    let refinement = RefinementGenerators::new(&presentation).unwrap();
    assert_eq!(refinement.ids.len(), bases.len());
    assert!(multiway_is_admitted(&presentation));

    let full_inverse = InverseIndex::new(&presentation).unwrap();
    let basis_inverse = InverseIndex::new_prepared(&presentation, Some(&refinement)).unwrap();
    assert_eq!(full_inverse.sources.len(), 20 * STATES as usize);
    assert_eq!(basis_inverse.sources.len(), bases.len() * STATES as usize);

    let compiled =
        compile_observational_with_policy(&presentation, CertificatePolicy::SplitTranscript)
            .unwrap();
    assert_eq!(
        compiled.certificate_policy(),
        CertificatePolicy::SplitTranscript
    );
    assert_eq!(
        compiled.generator_transitions.len(),
        bases.len() * STATES as usize
    );
    verify_compilation(&presentation, &compiled).unwrap();
}

#[test]
fn deferred_verification_retains_replayable_adaptive_evidence() {
    let presentation = FinitePresentation::new(
        [8],
        vec![0, 0, 0, 0, 0, 0, 0, 1],
        [
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: vec![1, 2, 3, 4, 5, 6, 7, 7].into_boxed_slice(),
            },
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: vec![2, 3, 4, 5, 6, 7, 7, 7].into_boxed_slice(),
            },
        ],
    )
    .unwrap();
    let immediate =
        compile_observational_with_policy(&presentation, CertificatePolicy::MultiwayTranscript)
            .unwrap();
    let deferred = compile_observational_with_deferred_verification(
        &presentation,
        CertificatePolicy::MultiwayTranscript,
    )
    .unwrap();
    assert_eq!(deferred.state_classes(), immediate.state_classes());
    assert_eq!(deferred.multiway_records(), immediate.multiway_records());
    verify_compilation(&presentation, &deferred).unwrap();
}

#[test]
fn compiled_quotient_synthesizes_a_shortest_typed_generator_word() {
    let presentation = FinitePresentation::new(
        [5, 1],
        vec![0, 1, 2, 3, 4, 9],
        [
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: vec![1, 2, 3, 4, 4].into_boxed_slice(),
            },
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: vec![2, 3, 4, 4, 4].into_boxed_slice(),
            },
        ],
    )
    .unwrap();
    let compiled =
        compile_observational_with_policy(&presentation, CertificatePolicy::SplitTranscript)
            .unwrap();
    let start = compiled.state_classes()[0];
    let target = compiled.state_classes()[4];
    let word = compiled
        .shortest_generator_word(start, target)
        .unwrap()
        .unwrap();
    assert_eq!(&*word, &[1, 1]);
    let reached = word
        .iter()
        .try_fold(start, |class, &generator| {
            compiled.transition(generator, class)
        })
        .unwrap();
    assert_eq!(reached, target);
    let weighted = compiled
        .shortest_weighted_generator_word(start, target, &[1, 3])
        .unwrap()
        .unwrap();
    assert_eq!(weighted.cost, 4);
    assert_eq!(&*weighted.generators, &[0, 0, 0, 0]);
    assert_eq!(
        compiled
            .shortest_generator_word(start, compiled.state_classes()[5])
            .unwrap(),
        None
    );
}

fn maximum_cost_quotient() -> CompiledObservation {
    let presentation = FinitePresentation::new(
        [2],
        vec![0, 1],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: vec![1, 1].into_boxed_slice(),
        }],
    )
    .unwrap();
    compile_observational(&presentation).unwrap()
}

#[test]
fn class_query_retains_a_finite_maximum_cost() {
    let compiled = maximum_cost_quotient();
    let classes = compiled.state_classes();
    for cost in [0, 7, u64::MAX] {
        let word = compiled
            .shortest_weighted_generator_word(classes[0], classes[1], &[cost])
            .unwrap()
            .expect("the target class is reachable");
        assert_eq!(word.cost, cost);
        assert_eq!(&*word.generators, &[0]);
        assert_eq!(
            compiled.transition(word.generators[0], classes[0]),
            Some(classes[1])
        );
    }
}

#[test]
fn prepared_output_query_retains_a_finite_maximum_cost() {
    let compiled = maximum_cost_quotient();
    let start = compiled.state_classes()[0];
    let plan = compiled
        .compile_weighted_generator_plan(&[u64::MAX])
        .unwrap();
    let word = plan.shortest_word_to_output(start, 1).unwrap().unwrap();
    assert_eq!(word.cost, u64::MAX);
    assert_eq!(&*word.generators, &[0]);
    let mut workspace = plan.workspace().unwrap();
    let (_, allocations) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..3 {
            let word = plan
                .shortest_word_to_output_in(start, 1, &mut workspace)
                .unwrap()
                .unwrap();
            assert_eq!(word.cost, u64::MAX);
            assert_eq!(word.generators, &[0]);
            assert!(plan
                .shortest_word_to_output_in(start, 2, &mut workspace)
                .unwrap()
                .is_none());
            let word = plan
                .shortest_word_to_output_in(start, 0, &mut workspace)
                .unwrap()
                .unwrap();
            assert_eq!(word.cost, 0);
            assert!(word.generators.is_empty());
        }
    });
    assert_eq!(allocations, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn maximum_cost_paths_keep_zero_edges_and_checked_sums() {
    let presentation = FinitePresentation::new(
        [4],
        vec![0, 1, 2, 3],
        [
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: vec![1, 1, 2, 3].into_boxed_slice(),
            },
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: vec![0, 2, 2, 3].into_boxed_slice(),
            },
        ],
    )
    .unwrap();
    let compiled = compile_observational(&presentation).unwrap();
    let classes = compiled.state_classes();
    for costs in [[u64::MAX - 1, 1], [u64::MAX, 0]] {
        let direct = compiled
            .shortest_weighted_generator_word(classes[0], classes[2], &costs)
            .unwrap()
            .unwrap();
        assert_eq!(direct.cost, u64::MAX);
        assert_eq!(&*direct.generators, &[0, 1]);
        let plan = compiled.compile_weighted_generator_plan(&costs).unwrap();
        assert_eq!(
            plan.shortest_word_to_output(classes[0], 2).unwrap(),
            Some(direct)
        );
        assert!(compiled
            .shortest_weighted_generator_word(classes[0], classes[3], &costs)
            .unwrap()
            .is_none());
        assert!(plan
            .shortest_word_to_output(classes[0], 3)
            .unwrap()
            .is_none());
    }
    let costs = [u64::MAX, 1];
    assert!(matches!(
        compiled.shortest_weighted_generator_word(classes[0], classes[2], &costs),
        Err(ObservationalError::Overflow)
    ));
    let plan = compiled.compile_weighted_generator_plan(&costs).unwrap();
    assert!(plan
        .shortest_word_to_output(classes[0], 2)
        .unwrap()
        .is_none());
}

#[test]
fn weighted_plan_collapses_parallel_contexts_and_targets_an_output() {
    let presentation = FinitePresentation::new(
        [4],
        vec![0, 0, 0, 1],
        [
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: vec![1, 2, 3, 3].into_boxed_slice(),
            },
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: vec![1, 2, 3, 3].into_boxed_slice(),
            },
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: vec![2, 3, 3, 3].into_boxed_slice(),
            },
        ],
    )
    .unwrap();
    let compiled =
        compile_observational_with_policy(&presentation, CertificatePolicy::SplitTranscript)
            .unwrap();
    let plan = compiled
        .compile_weighted_generator_plan(&[9, 2, 5])
        .unwrap();
    assert_eq!(plan.uncollapsed_edge_count(), 12);
    assert!(plan.edge_count() < plan.uncollapsed_edge_count());

    let start = compiled.state_classes()[0];
    let word = plan.shortest_word_to_output(start, 1).unwrap().unwrap();
    assert_eq!(word.cost, 6);
    assert_eq!(&*word.generators, &[1, 1, 1]);
    let final_state = word
        .generators
        .iter()
        .try_fold(0_u32, |state, &generator| {
            presentation.transition(generator, state)
        })
        .unwrap();
    assert_eq!(presentation.observations()[final_state as usize], 1);
}

#[test]
fn split_transcript_matches_bounded_cyclic_corpus() {
    for seed in 0_u64..128 {
        let mut state = seed + 1;
        let states = 1 + (next_fixture_word(&mut state) % 8);
        let generator_count = 1 + (next_fixture_word(&mut state) % 3);
        let observations = (0..states)
            .map(|_| next_fixture_word(&mut state) % 3)
            .collect::<Vec<_>>();
        let generators = (0..generator_count)
            .map(|_| GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions: (0..states)
                    .map(|_| next_fixture_word(&mut state) % states)
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            })
            .collect::<Vec<_>>();
        let presentation = FinitePresentation::new([states], observations, generators).unwrap();
        let exhaustive = compile_observational(&presentation).unwrap();
        let split =
            compile_observational_with_policy(&presentation, CertificatePolicy::SplitTranscript)
                .unwrap();
        let quotient =
            compile_observational_with_policy(&presentation, CertificatePolicy::QuotientOnly)
                .unwrap();
        let (multiway_classes, multiway_ranges, _, _) =
            minimize_partition_multiway(&presentation).unwrap();
        assert_eq!(split.state_classes(), exhaustive.state_classes());
        assert_eq!(quotient.state_classes(), exhaustive.state_classes());
        assert_eq!(&*multiway_classes, exhaustive.state_classes());
        assert_eq!(&*multiway_ranges, exhaustive.class_ranges());
        assert!(split.split_records().len() <= split.metrics().classes);
        verify_compilation(&presentation, &split).unwrap();
    }
}

#[test]
fn split_transcript_matches_bounded_typed_corpus() {
    for seed in 128_u64..384 {
        let mut fixture = seed + 1;
        let sort_count = 1 + (next_fixture_word(&mut fixture) % 4);
        let sort_sizes = (0..sort_count)
            .map(|_| next_fixture_word(&mut fixture) % 5)
            .collect::<Vec<_>>();
        let state_count = sort_sizes.iter().sum::<u32>();
        let observations = (0..state_count)
            .map(|_| next_fixture_word(&mut fixture) % 4)
            .collect::<Vec<_>>();
        let starts = sort_sizes
            .iter()
            .scan(0_u32, |start, &len| {
                let current = *start;
                *start += len;
                Some(current)
            })
            .collect::<Vec<_>>();
        let mut generators = Vec::new();
        for _ in 0..1 + (next_fixture_word(&mut fixture) % 8) {
            let source_sort = next_fixture_word(&mut fixture) % sort_count;
            let target_sort = next_fixture_word(&mut fixture) % sort_count;
            let source_len = sort_sizes[source_sort as usize];
            let target_len = sort_sizes[target_sort as usize];
            if source_len != 0 && target_len == 0 {
                continue;
            }
            let target_start = starts[target_sort as usize];
            let transitions = (0..source_len)
                .map(|_| target_start + next_fixture_word(&mut fixture) % target_len.max(1))
                .collect::<Vec<_>>()
                .into_boxed_slice();
            generators.push(GeneratorSpec {
                source_sort,
                target_sort,
                transitions,
            });
        }
        let presentation = FinitePresentation::new(sort_sizes, observations, generators).unwrap();
        let reference =
            compile_observational_with_policy(&presentation, CertificatePolicy::QuotientOnly)
                .unwrap();
        let split =
            compile_observational_with_policy(&presentation, CertificatePolicy::SplitTranscript)
                .unwrap();
        let (multiway_classes, multiway_ranges, _, _) =
            minimize_partition_multiway(&presentation).unwrap();
        assert_eq!(split.state_classes(), reference.state_classes());
        assert_eq!(split.class_ranges(), reference.class_ranges());
        assert_eq!(&*multiway_classes, reference.state_classes());
        assert_eq!(&*multiway_ranges, reference.class_ranges());
        verify_compilation(&presentation, &split).unwrap();
    }
}

#[test]
fn sparse_scheduler_handles_target_domain_far_larger_than_edge_set() {
    const TARGET_STATES: u32 = 1 << 18;
    const GENERATORS: usize = 32;
    let mut observations = vec![0_u32; 2 + TARGET_STATES as usize];
    let last_observation = observations.len() - 1;
    observations[last_observation] = 1;
    let generators = (0..GENERATORS).map(|_| GeneratorSpec {
        source_sort: 0,
        target_sort: 1,
        transitions: vec![2, TARGET_STATES + 1].into_boxed_slice(),
    });
    let presentation =
        FinitePresentation::new([2, TARGET_STATES], observations, generators).unwrap();
    assert_eq!(
        pending_mode(&presentation, None).unwrap(),
        PendingMode::Sparse
    );
    let inverse = InverseIndex::new(&presentation).unwrap();
    inverse.verify(&presentation).unwrap();
    assert!(inverse.offsets.is_empty());
    assert_eq!(inverse.targets.len(), 2 * GENERATORS);
    assert_eq!(inverse.sources.len(), 2 * GENERATORS);

    let split =
        compile_observational_with_policy(&presentation, CertificatePolicy::SplitTranscript)
            .unwrap();
    assert_eq!(split.metrics().states, TARGET_STATES as usize + 2);
    assert_eq!(split.metrics().classes, 4);
    assert_eq!(split.split_records().len(), 1);
    verify_compilation(&presentation, &split).unwrap();
}

#[test]
fn dense_pending_directory_is_selected_for_classical_endomap() {
    const STATES: u32 = 64;
    let mut observations = vec![0_u32; STATES as usize];
    observations[0] = 1;
    let presentation = FinitePresentation::new(
        [STATES],
        observations,
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: (0..STATES)
                .map(|state| (state + 1) % STATES)
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        }],
    )
    .unwrap();
    assert_eq!(
        pending_mode(&presentation, None).unwrap(),
        PendingMode::Dense
    );

    let split =
        compile_observational_with_policy(&presentation, CertificatePolicy::SplitTranscript)
            .unwrap();
    assert_eq!(split.metrics().classes, STATES as usize);
    assert_eq!(split.split_records().len(), STATES as usize - 2);
    verify_compilation(&presentation, &split).unwrap();
}

#[test]
fn sparse_pending_work_never_grows_its_reserved_storage() {
    let mut queue = VecDeque::with_capacity(4);
    let mut pending = PatriciaPending::new(4).unwrap();
    let queue_capacity = queue.capacity();
    let pending_capacity = pending.capacity();
    for block in 0..4 {
        push_split_work(
            &mut queue,
            &mut pending,
            SplitWorkItem {
                block,
                generator: 0,
            },
        )
        .unwrap();
    }
    assert_eq!(queue.capacity(), queue_capacity);
    assert_eq!(pending.capacity(), pending_capacity);
    assert_eq!(queue.len(), 4);
    assert_eq!(pending.len, 4);
}

#[test]
fn patricia_pending_handles_the_fixed_hash_collision_family() {
    let generators = [
        92, 188, 250, 287, 342, 365, 426, 484, 505, 814, 836, 923, 967, 1_144, 1_172, 1_408, 1_429,
        1_710, 1_963, 1_993, 2_024, 2_283, 2_287, 2_633, 2_671, 2_676, 2_698, 2_959, 3_264, 3_290,
        3_406, 3_517, 3_619, 3_686, 3_887, 4_116, 4_146, 4_178, 4_320, 4_350, 4_405, 4_863, 4_864,
        4_879, 5_182, 5_185, 5_805, 6_043, 6_307, 6_340, 6_380, 6_444, 6_463, 6_885, 7_009, 7_128,
        7_200, 7_299, 7_494, 7_541, 7_565, 7_632, 7_768, 7_850,
    ];
    let mut pending = PatriciaPending::new(generators.len()).unwrap();
    for &generator in &generators {
        assert!(pending.insert(2, generator).unwrap());
    }
    assert_eq!(pending.len, generators.len());
    for &generator in &generators {
        assert!(pending.contains(2, generator));
        assert!(pending.remove(2, generator));
    }
    assert_eq!(pending.len, 0);
}

#[test]
fn patricia_pending_matches_btree_set_under_random_updates() {
    let mut pending = PatriciaPending::new(128).unwrap();
    let mut reference = std::collections::BTreeSet::new();
    let mut fixture = 0x5eed_1234_89ab_cdef_u64;
    for _ in 0..20_000 {
        fixture = fixture
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let block = (fixture >> 40) as u32 % 32;
        let generator = (fixture >> 8) as u32 % 64;
        let key = split_work_key(block, generator);
        match fixture & 3 {
            0 => {
                let expected = if reference.contains(&key) {
                    Ok(false)
                } else if reference.len() == 128 {
                    Err(ObservationalError::Overflow)
                } else {
                    reference.insert(key);
                    Ok(true)
                };
                assert_eq!(pending.insert(block, generator), expected);
            }
            1 => assert_eq!(pending.remove(block, generator), reference.remove(&key)),
            _ => assert_eq!(pending.contains(block, generator), reference.contains(&key)),
        }
        assert_eq!(pending.len, reference.len());
    }
}

#[test]
fn split_transcript_requeues_both_children_of_pending_splitter() {
    let observations = vec![2, 0, 2, 2, 1, 1, 1, 0, 2, 1];
    let transitions = [
        [3, 2, 5, 8, 5, 8, 7, 0, 1, 8],
        [1, 0, 3, 8, 3, 6, 3, 2, 1, 4],
        [5, 6, 1, 6, 3, 2, 5, 8, 3, 6],
        [5, 6, 7, 2, 7, 2, 5, 6, 5, 0],
    ];
    let generators = transitions.map(|states| GeneratorSpec {
        source_sort: 0,
        target_sort: 0,
        transitions: states.into(),
    });
    let presentation = FinitePresentation::new([10], observations, generators).unwrap();
    let reference =
        compile_observational_with_policy(&presentation, CertificatePolicy::QuotientOnly).unwrap();
    let split =
        compile_observational_with_policy(&presentation, CertificatePolicy::SplitTranscript)
            .unwrap();

    assert_eq!(split.state_classes(), reference.state_classes());
    assert_eq!(split.metrics().classes, 10);
    verify_compilation(&presentation, &split).unwrap();
}

#[test]
fn split_transcript_verifier_rejects_field_corruption_and_truncation() {
    let presentation = FinitePresentation::new(
        [3],
        vec![1, 0, 0],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: vec![1, 2, 0].into_boxed_slice(),
        }],
    )
    .unwrap();
    let compiled =
        compile_observational_with_policy(&presentation, CertificatePolicy::SplitTranscript)
            .unwrap();
    assert_eq!(compiled.split_records.len(), 1);

    for corrupt in [
        SplitRecord {
            source_block: u32::MAX,
            ..compiled.split_records[0]
        },
        SplitRecord {
            generator: u32::MAX,
            ..compiled.split_records[0]
        },
        SplitRecord {
            splitter_block: u32::MAX,
            ..compiled.split_records[0]
        },
        SplitRecord {
            new_block: u32::MAX,
            ..compiled.split_records[0]
        },
    ] {
        let mut malformed = compiled.clone();
        malformed.split_records = vec![corrupt].into_boxed_slice();
        assert!(verify_compilation(&presentation, &malformed).is_err());
    }

    let mut truncated = compiled;
    truncated.split_records = Box::default();
    assert_eq!(
        verify_compilation(&presentation, &truncated),
        Err(ObservationalError::Partition)
    );
}

#[test]
fn inverse_index_selects_compact_dense_and_sparse_directories() {
    let dense = FinitePresentation::new(
        [8],
        vec![0; 8],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: (0..8).collect::<Vec<_>>().into_boxed_slice(),
        }],
    )
    .unwrap();
    let dense_inverse = InverseIndex::new(&dense).unwrap();
    assert_eq!(dense_inverse.records[0].mode, InverseIndex::DENSE);
    assert_eq!(dense_inverse.offsets.len(), 9);
    assert!(dense_inverse.targets.is_empty());
    assert!(matches!(
        TargetGeneratorDirectory::new(&dense, &dense_inverse, None).unwrap(),
        TargetGeneratorDirectory::BySort { .. }
    ));
    dense_inverse.verify(&dense).unwrap();

    let high_fan_in = FinitePresentation::new(
        [8],
        vec![0; 8],
        (0..9).map(|_| GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: (0..8).collect::<Vec<_>>().into_boxed_slice(),
        }),
    )
    .unwrap();
    let high_fan_in_inverse = InverseIndex::new(&high_fan_in).unwrap();
    assert!(matches!(
        TargetGeneratorDirectory::new(&high_fan_in, &high_fan_in_inverse, None).unwrap(),
        TargetGeneratorDirectory::ByState { .. }
    ));

    let sparse = FinitePresentation::new(
        [2, 1_024],
        vec![0; 1_026],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 1,
            transitions: vec![2, 1_025].into_boxed_slice(),
        }],
    )
    .unwrap();
    let sparse_inverse = InverseIndex::new(&sparse).unwrap();
    assert_eq!(sparse_inverse.records[0].mode, InverseIndex::SPARSE);
    assert!(sparse_inverse.offsets.is_empty());
    assert_eq!(sparse_inverse.targets.len(), 2);
    sparse_inverse.verify(&sparse).unwrap();
}

#[test]
fn observation_radix_partition_matches_comparison_sort_at_every_byte_width() {
    let observations = vec![
        0xff00_0001,
        0,
        0x0001_0002,
        0x0000_0103,
        0xff00_0001,
        7,
        0x0001_0002,
        0x0000_0103,
    ];
    let mut states = (0..observations.len() as u32).rev().collect::<Vec<_>>();
    let mut expected = states.clone();
    expected.sort_unstable_by_key(|&state| observations[state as usize]);
    let mut scratch = vec![0_u32; states.len()];
    radix_sort_states_by_observation(
        &observations,
        &mut states,
        &mut scratch,
        observations
            .iter()
            .copied()
            .fold(0, |mask, value| mask | value),
    );
    assert_eq!(
        states
            .iter()
            .map(|&state| observations[state as usize])
            .collect::<Vec<_>>(),
        expected
            .iter()
            .map(|&state| observations[state as usize])
            .collect::<Vec<_>>()
    );
    states.sort_unstable();
    assert_eq!(states, (0..observations.len() as u32).collect::<Vec<_>>());
}

#[test]
fn stable_initial_observation_partition_skips_split_transcript() {
    let presentation = FinitePresentation::new(
        [16],
        (0..16).map(|state| state % 4).collect::<Vec<_>>(),
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: (0..16)
                .map(|state| (state + 1) % 16)
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        }],
    )
    .unwrap();
    let compiled =
        compile_observational_with_policy(&presentation, CertificatePolicy::SplitTranscript)
            .unwrap();
    assert_eq!(compiled.class_outputs.len(), 4);
    assert!(compiled.split_records.is_empty());
    verify_compilation(&presentation, &compiled).unwrap();
}

fn next_fixture_word(state: &mut u64) -> u32 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*state >> 32) as u32
}

#[test]
fn constructor_rejects_non_total_and_ill_typed_generators() {
    let short = FinitePresentation::new(
        [2, 1],
        vec![0, 0, 1],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 1,
            transitions: vec![2].into_boxed_slice(),
        }],
    );
    assert!(matches!(
        short,
        Err(ObservationalError::TransitionCount { .. })
    ));

    let escaped = FinitePresentation::new(
        [2, 1],
        vec![0, 0, 1],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 1,
            transitions: vec![2, 1].into_boxed_slice(),
        }],
    );
    assert!(matches!(
        escaped,
        Err(ObservationalError::TransitionTarget { .. })
    ));
}

#[test]
fn verifier_rejects_independent_artifact_corruption() {
    let presentation = FinitePresentation::new(
        [3, 2],
        vec![0, 0, 0, 0, 1],
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 1,
            transitions: vec![3, 4, 3].into_boxed_slice(),
        }],
    )
    .unwrap();
    let compiled = compile_observational(&presentation).unwrap();

    let mut bad_output = compiled.clone();
    bad_output.class_outputs[0] ^= 1;
    assert!(matches!(
        verify_compilation(&presentation, &bad_output),
        Err(ObservationalError::ObservationMismatch { .. })
    ));

    let mut bad_transition = compiled.clone();
    bad_transition.generator_transitions[0] ^= 1;
    assert!(matches!(
        verify_compilation(&presentation, &bad_transition),
        Err(ObservationalError::QuotientTransition { .. })
    ));

    let mut missing_separator = compiled.clone();
    missing_separator.separators = Vec::new().into_boxed_slice();
    missing_separator.separator_paths = Vec::new().into_boxed_slice();
    assert!(matches!(
        verify_compilation(&presentation, &missing_separator),
        Err(ObservationalError::MissingSeparator { .. })
    ));

    let mut false_separator = compiled;
    false_separator.separators[0].left_output = false_separator.separators[0].right_output;
    assert!(matches!(
        verify_compilation(&presentation, &false_separator),
        Err(ObservationalError::Separator { .. })
    ));

    let mut escaped_path = compile_observational(&presentation).unwrap();
    escaped_path.separators[0].path_start = u32::MAX;
    assert!(matches!(
        verify_compilation(&presentation, &escaped_path),
        Err(ObservationalError::Separator { .. })
    ));
}

#[test]
fn maximum_cost_target_survives_an_overflowing_detour() {
    let generators = (0..2)
        .flat_map(|source_sort| {
            (1..=2).map(move |target| GeneratorSpec {
                source_sort,
                target_sort: 1,
                transitions: vec![target; if source_sort == 0 { 1 } else { 2 }].into_boxed_slice(),
            })
        })
        .collect::<Vec<_>>();
    let presentation = FinitePresentation::new([1, 2], vec![0, 0, 1], generators).unwrap();
    let compiled = compile_observational(&presentation).unwrap();
    let plan = compiled
        .compile_weighted_generator_plan(&[u64::MAX; 4])
        .unwrap();
    let start = compiled.state_classes()[0];
    let mut workspace = plan.workspace().unwrap();
    let (_, allocations) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..3 {
            let answer = plan
                .shortest_word_to_output_in(start, 1, &mut workspace)
                .unwrap()
                .unwrap();
            assert_eq!(answer.cost, u64::MAX);
            assert_eq!(answer.generators, &[1]);
            assert!(plan
                .shortest_word_to_output_in(start, 2, &mut workspace)
                .unwrap()
                .is_none());
        }
    });
    assert_eq!(allocations, ergodis_test_alloc::AllocationEvents::default());
}
