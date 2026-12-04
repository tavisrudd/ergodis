use super::*;

#[test]
fn evolves_to_the_broadest_sound_threshold() {
    let examples = [(0_u8, false), (1, false), (2, true), (3, true)];
    let result = evolve_implications(
        [0_u8],
        &examples,
        EvolutionConfig {
            generations: 4,
            beam_width: 2,
            max_candidates: 8,
        },
        |threshold, output| output.push(threshold + 1),
        |threshold, example| example.0 >= *threshold,
        |example| example.1,
        |threshold| *threshold as u32,
    )
    .unwrap();
    assert_eq!(result.best_sound.unwrap().candidate, 2);
}

#[test]
fn streams_trials_without_retaining_the_audit() {
    let examples = [(0_u8, false), (1, false), (2, true), (3, true)];
    let mut streamed = Vec::new();
    let summary = evolve_implications_streaming(
        [0_u8],
        &examples,
        EvolutionConfig {
            generations: 4,
            beam_width: 2,
            max_candidates: 8,
        },
        |threshold, output| output.push(threshold + 1),
        |threshold, example| example.0 >= *threshold,
        |example| example.1,
        |threshold| *threshold as u32,
        |trial| {
            streamed.push((trial.generation, trial.candidate));
            Ok::<_, std::convert::Infallible>(())
        },
    )
    .unwrap();
    assert_eq!(summary.trials, streamed.len());
    assert_eq!(summary.best_sound.unwrap().candidate, 2);
}

#[test]
fn generic_engine_separates_ranking_from_admission() {
    let mut streamed = Vec::new();
    let summary = evolve_ranked_streaming(
        [0_u8],
        EvolutionConfig {
            generations: 4,
            beam_width: 1,
            max_candidates: 4,
        },
        |candidate, output| output.push(candidate + 1),
        |candidate| (u8::MAX - candidate, *candidate >= 2),
        |left, right| left.0.cmp(&right.0),
        |score| score.1,
        |trial| {
            streamed.push(trial.candidate);
            Ok::<_, std::convert::Infallible>(())
        },
    )
    .unwrap();
    assert_eq!(streamed, [0, 1, 2, 3]);
    assert_eq!(summary.best_admitted.unwrap().candidate, 3);
}

#[test]
fn generic_driver_can_select_multiple_semantic_niches() {
    struct ParityNiches;

    impl RankedEvolutionDriver<u8, u8> for ParityNiches {
        type Error = std::convert::Infallible;

        fn evaluate(&mut self, _generation: u32, candidate: &u8) -> Result<u8, Self::Error> {
            Ok(*candidate)
        }

        fn compare_scores(&self, left: &u8, right: &u8) -> std::cmp::Ordering {
            left.cmp(right)
        }

        fn admitted(&self, _score: &u8) -> bool {
            true
        }

        fn select_parents(
            &mut self,
            _generation: u32,
            trials: &mut [RankedCandidateTrial<u8, u8>],
            _beam_width: usize,
            output: &mut Vec<u8>,
        ) -> Result<(), Self::Error> {
            output.push(
                trials
                    .iter()
                    .filter(|trial| trial.candidate % 2 == 0)
                    .map(|trial| trial.candidate)
                    .min()
                    .unwrap(),
            );
            output.push(
                trials
                    .iter()
                    .filter(|trial| trial.candidate % 2 == 1)
                    .map(|trial| trial.candidate)
                    .max()
                    .unwrap(),
            );
            Ok(())
        }

        fn mutate(
            &mut self,
            _generation: u32,
            parent: &u8,
            output: &mut Vec<u8>,
        ) -> Result<(), Self::Error> {
            output.push(parent + 4);
            Ok(())
        }
    }

    let mut driver = ParityNiches;
    let mut streamed = Vec::new();
    let summary = drive_ranked_evolution_streaming(
        [0_u8, 1, 2, 3],
        EvolutionConfig {
            generations: 2,
            beam_width: 2,
            max_candidates: 8,
        },
        &mut driver,
        |trial| {
            streamed.push(trial.candidate);
            Ok::<_, std::convert::Infallible>(())
        },
    )
    .unwrap();
    assert_eq!(streamed, [0, 1, 2, 3, 4, 7]);
    assert_eq!(summary.best_admitted.unwrap().candidate, 0);
}

#[test]
fn generic_driver_fails_closed_on_parent_overflow() {
    struct TooManyParents;

    impl RankedEvolutionDriver<u8, ()> for TooManyParents {
        type Error = std::convert::Infallible;

        fn evaluate(&mut self, _generation: u32, _candidate: &u8) -> Result<(), Self::Error> {
            Ok(())
        }

        fn compare_scores(&self, _left: &(), _right: &()) -> std::cmp::Ordering {
            std::cmp::Ordering::Equal
        }

        fn admitted(&self, _score: &()) -> bool {
            true
        }

        fn select_parents(
            &mut self,
            _generation: u32,
            _trials: &mut [RankedCandidateTrial<u8, ()>],
            _beam_width: usize,
            output: &mut Vec<u8>,
        ) -> Result<(), Self::Error> {
            output.extend([0, 1]);
            Ok(())
        }

        fn mutate(
            &mut self,
            _generation: u32,
            _parent: &u8,
            _output: &mut Vec<u8>,
        ) -> Result<(), Self::Error> {
            Ok(())
        }
    }

    let mut driver = TooManyParents;
    assert!(matches!(
        drive_ranked_evolution_streaming(
            [0_u8],
            EvolutionConfig {
                generations: 2,
                beam_width: 1,
                max_candidates: 2,
            },
            &mut driver,
            |_| Ok::<_, std::convert::Infallible>(()),
        ),
        Err(RankedEvolutionRunError::Evolution(
            EvolutionError::ParentOverflow
        ))
    ));
}

#[test]
fn quality_diversity_alternates_global_exploit_and_niche_reseed() {
    let schedule = QualityDiversitySchedule::new(1, 1).unwrap();
    assert_eq!(schedule.phase(0), EvolutionSelectionPhase::Exploit);
    assert_eq!(schedule.phase(1), EvolutionSelectionPhase::Reseed);
    assert_eq!(schedule.exploit_generations(), 1);
    assert_eq!(schedule.reseed_generations(), 1);
    let original = [
        RankedCandidateTrial {
            generation: 0,
            candidate: 0_u8,
            score: 0_u8,
        },
        RankedCandidateTrial {
            generation: 0,
            candidate: 1,
            score: 10,
        },
        RankedCandidateTrial {
            generation: 0,
            candidate: 2,
            score: 1,
        },
        RankedCandidateTrial {
            generation: 0,
            candidate: 3,
            score: 11,
        },
    ];
    let mut output = Vec::new();
    let mut trials = original.clone();
    select_quality_diversity_parents(
        0,
        &mut trials,
        2,
        schedule,
        u8::cmp,
        |candidate, _| candidate % 2,
        &mut output,
    );
    assert_eq!(output, [0, 2]);

    trials = original;
    select_quality_diversity_parents(
        1,
        &mut trials,
        2,
        schedule,
        u8::cmp,
        |candidate, _| candidate % 2,
        &mut output,
    );
    assert_eq!(output, [0, 1]);
    assert_eq!(
        QualityDiversitySchedule::new(0, 1),
        Err(QualityDiversityError::EmptyPhase)
    );
}

#[test]
fn census_reduction_orders_exact_ratios_before_reporting_bits() {
    let half = CensusReduction::new(u64::MAX - 1, (u64::MAX - 1) / 2).unwrap();
    let quarter = CensusReduction::new(u64::MAX - 3, (u64::MAX - 3) / 4).unwrap();
    let empty = CensusReduction::new(17, 0).unwrap();
    assert!(quarter.preferred_cmp(half).is_lt());
    assert!(empty.preferred_cmp(quarter).is_lt());
    assert_eq!(CensusReduction::new(16, 8).unwrap().reduction_bits(), 1.0);
    assert!(empty.reduction_bits().is_infinite());
}

#[test]
fn assembles_disjoint_effective_branches_from_sound_rules() {
    let examples = [(0_u8, false), (1, true), (2, true), (3, true), (4, false)];
    let rules = [(0_u8, 4_u8), (1, 2), (1, 3), (2, 4), (3, 4)];
    let list = assemble_sound_decision_list(
        rules,
        &examples,
        DecisionListConfig { maximum_rules: 3 },
        |&(start, end), &(value, _)| start <= value && value < end,
        |&(_, conclusion)| conclusion,
        |&(start, end)| u32::from(end - start),
    )
    .unwrap();
    assert!(list.complete());
    assert_eq!(list.conclusion_true, 3);
    assert_eq!(list.covered_true, 3);
    assert_eq!(list.rules.len(), 2);
    assert_eq!(list.rules[0].candidate, (1, 3));
    assert_eq!(list.rules[0].newly_covered, 2);
    assert_eq!(list.rules[1].newly_covered, 1);
    assert_eq!(
        list.rules
            .iter()
            .map(|rule| rule.newly_covered)
            .sum::<u32>(),
        3
    );
}

#[test]
fn decision_list_respects_rule_bound_and_rejects_unsound_coverage() {
    let examples = [(0_u8, false), (1, true), (2, true), (3, true)];
    let list = assemble_sound_decision_list(
        [(0_u8, 4_u8), (1, 2), (2, 3), (3, 4)],
        &examples,
        DecisionListConfig { maximum_rules: 2 },
        |&(start, end), &(value, _)| start <= value && value < end,
        |&(_, conclusion)| conclusion,
        |_| 1,
    )
    .unwrap();
    assert_eq!(list.rules.len(), 2);
    assert_eq!(list.covered_true, 2);
    assert!(!list.complete());
    assert!(list.rules.iter().all(|rule| rule.candidate.0 != 0));
    assert_eq!(
        assemble_sound_decision_list(
            [0_u8],
            &examples,
            DecisionListConfig { maximum_rules: 0 },
            |_, _| false,
            |&(_, conclusion)| conclusion,
            |_| 0,
        ),
        Err(DecisionListError::EmptyBound)
    );
}

#[test]
fn theorem_archive_combines_dalmatian_novelty_with_exact_dominance() {
    let mut archive = SoundTheoremArchive::new(5, &[0b0_0111], 3).unwrap();
    assert_eq!(
        archive.admit("first", &[0b0_0001], 3).unwrap(),
        TheoremArchiveAdmission::Inserted {
            removed: 0,
            novel_rows: 1,
        }
    );
    assert_eq!(
        archive.admit("second", &[0b0_0010], 2).unwrap(),
        TheoremArchiveAdmission::Inserted {
            removed: 0,
            novel_rows: 1,
        }
    );
    assert_eq!(
        archive.admit("unsound", &[0b1_0000], 1).unwrap(),
        TheoremArchiveAdmission::RejectedUnsound { false_positives: 1 }
    );
    assert_eq!(
        archive.admit("expensive-first", &[0b0_0001], 4).unwrap(),
        TheoremArchiveAdmission::RejectedDominated
    );
    assert_eq!(
        archive.admit("redundant-union", &[0b0_0011], 10).unwrap(),
        TheoremArchiveAdmission::RejectedNoNovelCoverage
    );
    assert_eq!(
        archive.admit("combined", &[0b0_0011], 1).unwrap(),
        TheoremArchiveAdmission::Inserted {
            removed: 2,
            novel_rows: 0,
        }
    );
    assert_eq!(
        archive.admit("third", &[0b0_0100], 5).unwrap(),
        TheoremArchiveAdmission::Inserted {
            removed: 0,
            novel_rows: 1,
        }
    );
    assert_eq!(archive.covered_union(), &[0b0_0111]);
    assert_eq!(archive.points().len(), 2);
    assert_eq!(archive.points()[0].candidate, "combined");
    assert_eq!(archive.points()[0].covered_true, 2);
}

#[test]
fn theorem_archive_preserves_complements_and_fails_closed_at_capacity() {
    let mut archive = SoundTheoremArchive::new(3, &[0b111], 1).unwrap();
    assert!(matches!(
        archive.admit(0_u8, &[0b001], 1).unwrap(),
        TheoremArchiveAdmission::Inserted { .. }
    ));
    assert_eq!(
        archive.admit(1_u8, &[0b010], 1).unwrap(),
        TheoremArchiveAdmission::RejectedCapacity
    );
    assert_eq!(archive.covered_union(), &[0b001]);
    assert_eq!(archive.points().len(), 1);
    assert_eq!(
        SoundTheoremArchive::<u8>::new(3, &[1_u64 << 63], 1)
            .err()
            .unwrap(),
        TheoremArchiveError::BitmapTail
    );
}

#[test]
fn theorem_archive_admits_a_condition_only_inside_its_sound_class() {
    let mut archive = SoundTheoremArchive::new(4, &[0b0011], 2).unwrap();
    assert_eq!(
        archive.admit("global", &[0b0101], 1).unwrap(),
        TheoremArchiveAdmission::RejectedUnsound { false_positives: 1 }
    );
    assert_eq!(
        archive
            .admit_restricted("class-a", &[0b0011], &[0b0101], 2)
            .unwrap(),
        TheoremArchiveAdmission::Inserted {
            removed: 0,
            novel_rows: 1,
        }
    );
    assert_eq!(archive.points()[0].coverage(), &[0b0001]);
}

#[test]
fn diagnostic_theorem_archive_round_trips_with_exact_bindings() {
    let binding = DiagnosticTheoremArchiveBinding {
        presentation_blake3: [1; 32],
        feature_dag_blake3: [2; 32],
        output_class_blake3: [3; 32],
    };
    let mut archive = SoundTheoremArchive::new(4, &[0b1111], 4).unwrap();
    archive.admit(1_u8, &[0b0011], 2).unwrap();
    archive.admit(2_u8, &[0b1100], 3).unwrap();
    let snapshot = archive.diagnostic_snapshot(binding).unwrap();
    assert!(!snapshot.proof_authority);
    let encoded = serde_json::to_vec(&snapshot).unwrap();
    let decoded: DiagnosticTheoremArchiveSnapshot<u8> = serde_json::from_slice(&encoded).unwrap();
    let restored = SoundTheoremArchive::restore_diagnostic(decoded, binding, 4).unwrap();
    assert_eq!(restored.covered_union(), &[0b1111]);
    assert_eq!(restored.points(), archive.points());

    let mut wrong_binding = snapshot.clone();
    wrong_binding.binding.presentation_blake3 = [9; 32];
    assert_eq!(
        SoundTheoremArchive::restore_diagnostic(wrong_binding, binding, 4)
            .err()
            .unwrap(),
        TheoremArchiveError::SnapshotBinding
    );
    let mut forged_authority = snapshot.clone();
    forged_authority.proof_authority = true;
    assert_eq!(
        SoundTheoremArchive::restore_diagnostic(forged_authority, binding, 4)
            .err()
            .unwrap(),
        TheoremArchiveError::InvalidProofAuthority
    );
}

#[test]
fn diagnostic_archive_rejects_ambiguous_or_dominated_state() {
    let binding = DiagnosticTheoremArchiveBinding {
        presentation_blake3: [1; 32],
        feature_dag_blake3: [2; 32],
        output_class_blake3: [3; 32],
    };
    let mut archive = SoundTheoremArchive::new(4, &[0b1111], 4).unwrap();
    assert!(matches!(
        archive.admit(1_u8, &[0b0011], 2).unwrap(),
        TheoremArchiveAdmission::Inserted { .. }
    ));
    assert_eq!(
        archive.admit(1_u8, &[0b0011], 2).unwrap(),
        TheoremArchiveAdmission::RejectedDominated
    );
    assert_eq!(
        archive.admit(1_u8, &[0b0100], 2).unwrap_err(),
        TheoremArchiveError::IdentityConflict
    );

    let mut snapshot = archive.diagnostic_snapshot(binding).unwrap();
    snapshot.points = vec![
        DiagnosticTheoremPointSnapshot {
            candidate: 1_u8,
            evaluation_cost: 1,
            coverage: vec![0b0011].into_boxed_slice(),
        },
        DiagnosticTheoremPointSnapshot {
            candidate: 2_u8,
            evaluation_cost: 2,
            coverage: vec![0b0001].into_boxed_slice(),
        },
    ]
    .into_boxed_slice();
    assert_eq!(
        SoundTheoremArchive::restore_diagnostic(snapshot, binding, 4)
            .err()
            .unwrap(),
        TheoremArchiveError::NonCanonicalSnapshot
    );
}

#[test]
fn failure_cores_contract_generalizations_and_specializations() {
    let mut bank = FailureCoreBank::new(4, &[0b0011], 4).unwrap();
    assert_eq!(
        bank.admit_failure("unsound", &[0b0111]).unwrap(),
        FailureCoreAdmission::Inserted {
            inserted: 1,
            removed: 0,
            false_positives: 1,
            false_negatives: 0,
        }
    );
    let blocker = bank.blocking_core(&[0b1111]).unwrap().unwrap();
    assert_eq!(blocker.key, "unsound");
    assert_eq!(blocker.kind, FailureCoreKind::Unsound);
    assert_eq!(
        bank.admit_failure("unsound-generalization", &[0b1111])
            .unwrap(),
        FailureCoreAdmission::RejectedRedundant {
            false_positives: 2,
            false_negatives: 0,
        }
    );

    assert_eq!(
        bank.admit_failure("incomplete", &[0b0001]).unwrap(),
        FailureCoreAdmission::Inserted {
            inserted: 1,
            removed: 0,
            false_positives: 0,
            false_negatives: 1,
        }
    );
    let blocker = bank.blocking_core(&[0]).unwrap().unwrap();
    assert_eq!(blocker.key, "incomplete");
    assert_eq!(blocker.kind, FailureCoreKind::Incomplete);
    assert_eq!(
        bank.admit_failure("complete", &[0b0011]).unwrap(),
        FailureCoreAdmission::RejectedNoFailure
    );
    assert_eq!(bank.cores().len(), 2);
}

#[test]
fn failure_core_antichain_replaces_weaker_failures_atomically() {
    let mut bank = FailureCoreBank::new(4, &[0b0011], 4).unwrap();
    bank.admit_failure("broad-unsound", &[0b1111]).unwrap();
    let admission = bank.admit_failure("narrow-unsound", &[0b0100]).unwrap();
    assert_eq!(
        admission,
        FailureCoreAdmission::Inserted {
            inserted: 2,
            removed: 1,
            false_positives: 1,
            false_negatives: 2,
        }
    );
    assert_eq!(bank.cores().len(), 2);

    let mut capacity = FailureCoreBank::new(4, &[0b0011], 1).unwrap();
    assert_eq!(
        capacity.admit_failure("two-failures", &[0b0100]).unwrap(),
        FailureCoreAdmission::RejectedCapacity
    );
    assert!(capacity.cores().is_empty());
}

#[test]
fn separating_replay_core_keeps_hard_rows_and_rejects_early() {
    let mut core = SeparatingReplayCore::new(5, 2).unwrap();
    core.observe_failure(3).unwrap();
    core.observe_failure(1).unwrap();
    core.observe_failure(3).unwrap();
    core.observe_failure(4).unwrap();
    assert_eq!(core.rows(), &[3, 1]);
    assert_eq!(core.failure_count(3), Some(2));

    let examples = [false, false, true, true, false];
    let calls = std::cell::Cell::new(0_usize);
    let mismatch = core
        .first_mismatch(
            &(),
            &examples,
            |_, expected| {
                calls.set(calls.get() + 1);
                !expected
            },
            |expected| *expected,
        )
        .unwrap();
    assert_eq!(mismatch, Some(3));
    assert_eq!(calls.get(), 1);
}

#[test]
fn separating_replay_core_snapshot_is_sparse_and_canonical() {
    let mut core = SeparatingReplayCore::new(8, 2).unwrap();
    for row in [6_u32, 2, 6, 4, 2, 6] {
        core.observe_failure(row).unwrap();
    }
    let snapshot = core.snapshot();
    assert_eq!(
        snapshot.failure_counts.as_ref(),
        [
            ReplayRowCount {
                row: 2,
                failures: 2,
            },
            ReplayRowCount {
                row: 4,
                failures: 1,
            },
            ReplayRowCount {
                row: 6,
                failures: 3,
            },
        ]
    );
    let encoded = serde_json::to_vec(&snapshot).unwrap();
    let decoded: SeparatingReplayCoreSnapshot = serde_json::from_slice(&encoded).unwrap();
    let restored = SeparatingReplayCore::from_snapshot(&decoded).unwrap();
    assert_eq!(restored.rows(), &[6, 2]);
    assert_eq!(restored.failure_count(4), Some(1));

    let mut noncanonical = decoded;
    noncanonical.failure_counts.swap(0, 1);
    assert_eq!(
        SeparatingReplayCore::from_snapshot(&noncanonical)
            .err()
            .unwrap(),
        SeparatingReplayCoreError::NonCanonicalSnapshot
    );
}

#[test]
fn separability_probe_accepts_products_and_returns_xor_counterexample() {
    let rows = [0_i64, 0, 0, 1, 1, 0, 1, 1];
    let groups = [&[0_u16][..], &[1_u16][..]];
    let bounds = SeparabilityBounds {
        maximum_rows: 4,
        maximum_groups: 2,
        maximum_projection_values: 4,
    };
    let product =
        probe_structural_separability(2, &rows, &[false, false, false, true], &groups, bounds)
            .unwrap();
    assert!(product.separable());
    assert_eq!(product.positive_rows, 1);
    assert_eq!(product.projection_counts.as_ref(), [1, 1]);

    let xor = probe_structural_separability(2, &rows, &[false, true, true, false], &groups, bounds)
        .unwrap();
    assert!(!xor.separable());
    assert_eq!(xor.counterexample_row, Some(0));
    assert_eq!(xor.projection_counts.as_ref(), [2, 2]);
}

#[test]
fn separability_probe_rejects_overlapping_groups_and_storage_overflow() {
    let rows = [0_i64, 0, 1, 1];
    let bounds = SeparabilityBounds {
        maximum_rows: 2,
        maximum_groups: 2,
        maximum_projection_values: 2,
    };
    assert_eq!(
        probe_structural_separability(
            2,
            &rows,
            &[true, true],
            &[&[0_u16][..], &[0_u16, 1][..]],
            bounds,
        ),
        Err(SeparabilityError::InvalidGroups)
    );
    assert_eq!(
        probe_structural_separability(
            2,
            &rows,
            &[true, true],
            &[&[0_u16][..], &[1_u16][..]],
            SeparabilityBounds {
                maximum_projection_values: 1,
                ..bounds
            },
        ),
        Err(SeparabilityError::TooLarge)
    );
}
