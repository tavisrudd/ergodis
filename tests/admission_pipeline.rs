use ergodis::admission::{
    check_reduction, discover_coordinate_reduction, replay_admission, solve_reduction,
    AdmissionError, AdmissionOutcome, CheckBudget, CompositionProblem, CoordinateParameters,
    Coverage, Origin, OriginKind, ReductionCandidate, SearchMode,
};
use ergodis::{CompositionTable, CostTable, Matrix};

#[path = "../src/admission/tests/fixtures.rs"]
mod fixtures;
use fixtures::{bit, budget, candidate, fixture, origin};

const PRE_EXTRACTION_PROBLEM_ID: [u8; 32] = [
    0x89, 0x99, 0x84, 0x62, 0x86, 0xcd, 0x4a, 0xa5, 0x11, 0x85, 0xa1, 0x19, 0x35, 0xc3, 0xd8, 0x97,
    0x95, 0xcd, 0xe4, 0x73, 0xbb, 0x77, 0x04, 0xf8, 0x1e, 0x97, 0x03, 0x9e, 0xc5, 0xdd, 0x17, 0x9c,
];
const PRE_EXTRACTION_CANDIDATE_ID: [u8; 32] = [
    0x5f, 0x3d, 0xeb, 0xb0, 0xd1, 0xc6, 0x3e, 0xe6, 0x04, 0x1d, 0x35, 0xc8, 0x8a, 0xee, 0x94, 0x31,
    0x58, 0xff, 0x1d, 0x85, 0xbd, 0x22, 0x6c, 0x17, 0xfa, 0x8b, 0xa6, 0x33, 0x3a, 0x39, 0x81, 0x30,
];
const PRE_EXTRACTION_CHECKER_ID: [u8; 32] = [
    0x0e, 0x3a, 0xfc, 0x66, 0x77, 0x62, 0x30, 0x1b, 0xcb, 0xe3, 0x95, 0x77, 0xfd, 0x25, 0xd1, 0x0d,
    0xe2, 0x32, 0x7c, 0xaa, 0xc8, 0xf7, 0x2f, 0x86, 0x38, 0x55, 0x2b, 0xac, 0xf0, 0x95, 0x7c, 0xb0,
];

#[test]
fn pre_extraction_problem_and_candidate_ids_stay_stable_but_checker_refreshes() {
    let (_, _, _, problem) = fixture(&[0, 0]);
    let reduction = candidate(0, 0);
    assert_eq!(problem.identity(), PRE_EXTRACTION_PROBLEM_ID);
    assert_eq!(reduction.identity().unwrap(), PRE_EXTRACTION_CANDIDATE_ID);
    assert_ne!(
        ergodis::admission::checker_identity(),
        PRE_EXTRACTION_CHECKER_ID
    );

    let admission = match check_reduction(&problem, &reduction, budget()).unwrap() {
        AdmissionOutcome::Admitted(admission) => admission,
        AdmissionOutcome::Refuted(_) => panic!("sound candidate was refuted"),
    };
    let mut legacy = admission.receipt().clone();
    legacy.checker = PRE_EXTRACTION_CHECKER_ID;
    assert!(matches!(
        replay_admission(&problem, &reduction, &legacy, budget()),
        Err(AdmissionError::Receipt)
    ));
}

#[test]
fn core_rejects_bad_shapes_before_bridge_copy_and_budgets_before_candidate_validation() {
    let (_, inner, target, _) = fixture(&[0, 0]);
    let same_flat_bytes_wrong_shape = Matrix::new::<2>(1, 2, vec![1, 0]).unwrap();
    let valid_block = Matrix::new::<2>(2, 1, vec![0, 1]).unwrap();
    assert!(matches!(
        CompositionProblem::new(
            vec![same_flat_bytes_wrong_shape, valid_block],
            &inner,
            target
        ),
        Err(AdmissionError::ShapeOrLimit)
    ));

    let (_, _, _, problem) = fixture(&[0, 0]);
    assert!(matches!(
        check_reduction(
            &problem,
            &candidate(0, 2),
            CheckBudget {
                max_assignments: 1,
                max_cell_updates: 1,
            },
        ),
        Err(AdmissionError::Budget)
    ));
}

#[test]
fn sound_coordinate_candidate_reduces_labels_and_preserves_exact_answer() {
    let (blocks, inner, target, problem) = fixture(&[0, 0]);
    let baseline = CompositionTable::compose::<2>(&blocks, &inner)
        .unwrap()
        .answer::<2>(&target)
        .unwrap()
        .unwrap();
    let reduction = candidate(0, 0);
    let admission = match check_reduction(&problem, &reduction, budget()).unwrap() {
        AdmissionOutcome::Admitted(admission) => admission,
        AdmissionOutcome::Refuted(_) => panic!("sound candidate was refuted"),
    };
    assert_eq!(admission.receipt().retained_labels, 1);
    let run = solve_reduction(
        &problem,
        &reduction,
        SearchMode::ProofGenerating,
        Some(&admission),
    )
    .unwrap();
    assert_eq!(run.coverage, Coverage::CompleteFiniteProblem);
    let answer = run.answer.unwrap();
    assert_eq!(answer.cost, baseline.cost);
    assert_eq!(answer.local_labels.len(), 2);
    assert!(answer
        .local_labels
        .iter()
        .all(|label| label.as_slice() == [0]));
}

#[test]
fn training_fit_is_refuted_by_a_feasible_second_target() {
    let (_, inner, _, _) = fixture(&[0, 0]);
    let blocks = vec![
        Matrix::new::<2>(2, 1, vec![1, 0]).unwrap(),
        Matrix::new::<2>(2, 1, vec![0, 1]).unwrap(),
    ];
    let target = Matrix::new::<2>(2, 1, vec![1, 0]).unwrap();
    let problem = CompositionProblem::new(blocks, &inner, target).unwrap();
    let outcome = check_reduction(&problem, &candidate(0, 0), budget()).unwrap();
    let AdmissionOutcome::Refuted(counterexample) = outcome else {
        panic!("training-only candidate was admitted");
    };
    assert_eq!(counterexample.choices, vec![1, 0]);
    assert_eq!(counterexample.rejected_block, 0);
}

#[test]
fn receipt_and_problem_bindings_are_replayed() {
    let (blocks, inner, target, problem) = fixture(&[0, 0]);
    let candidate = candidate(0, 0);
    let admission = match check_reduction(&problem, &candidate, budget()).unwrap() {
        AdmissionOutcome::Admitted(admission) => admission,
        AdmissionOutcome::Refuted(_) => panic!("candidate was refuted"),
    };
    let mut forged = admission.receipt().clone();
    forged.checker[0] ^= 1;
    assert!(matches!(
        replay_admission(&problem, &candidate, &forged, budget()),
        Err(AdmissionError::Receipt)
    ));
    forged = admission.receipt().clone();
    forged.contract[0] ^= 1;
    assert!(matches!(
        replay_admission(&problem, &candidate, &forged, budget()),
        Err(AdmissionError::Receipt)
    ));
    forged = admission.receipt().clone();
    forged.examined_assignments += 1;
    assert!(matches!(
        replay_admission(&problem, &candidate, &forged, budget()),
        Err(AdmissionError::Receipt)
    ));

    let changed_target = Matrix::new::<2>(2, 1, vec![1, 0]).unwrap();
    let changed_problem = CompositionProblem::new(blocks.clone(), &inner, changed_target).unwrap();
    assert!(matches!(
        solve_reduction(
            &changed_problem,
            &candidate,
            SearchMode::Heuristic,
            Some(&admission)
        ),
        Err(AdmissionError::Binding)
    ));
    let changed_inner = CostTable::from_entries::<2>(1, 1, [(bit(0), 4), (bit(1), 1)]).unwrap();
    let changed_cost_problem =
        CompositionProblem::new(blocks.clone(), &changed_inner, target.clone()).unwrap();
    assert!(matches!(
        solve_reduction(
            &changed_cost_problem,
            &candidate,
            SearchMode::Heuristic,
            Some(&admission)
        ),
        Err(AdmissionError::Binding)
    ));
    let changed_blocks = vec![
        Matrix::new::<2>(2, 1, vec![1, 1]).unwrap(),
        Matrix::new::<2>(2, 1, vec![0, 1]).unwrap(),
    ];
    let changed_block_problem = CompositionProblem::new(changed_blocks, &inner, target).unwrap();
    assert!(matches!(
        solve_reduction(
            &changed_block_problem,
            &candidate,
            SearchMode::Heuristic,
            Some(&admission)
        ),
        Err(AdmissionError::Binding)
    ));
    let mut changed_candidate = candidate.clone();
    changed_candidate.parameters.value = 1;
    assert!(matches!(
        solve_reduction(
            &problem,
            &changed_candidate,
            SearchMode::Heuristic,
            Some(&admission)
        ),
        Err(AdmissionError::Binding)
    ));
    changed_candidate = candidate.clone();
    changed_candidate.theorem_origin.generator[0] ^= 1;
    assert!(matches!(
        solve_reduction(
            &problem,
            &changed_candidate,
            SearchMode::Heuristic,
            Some(&admission)
        ),
        Err(AdmissionError::Binding)
    ));
    changed_candidate = candidate.clone();
    changed_candidate.parameter_origin.generator[0] ^= 1;
    assert!(matches!(
        solve_reduction(
            &problem,
            &changed_candidate,
            SearchMode::Heuristic,
            Some(&admission)
        ),
        Err(AdmissionError::Binding)
    ));
}

#[test]
fn coverage_requires_admission_only_in_proof_mode() {
    let (_, _, _, problem) = fixture(&[0, 0]);
    let candidate = candidate(0, 0);
    let heuristic = solve_reduction(&problem, &candidate, SearchMode::Heuristic, None).unwrap();
    assert_eq!(heuristic.coverage, Coverage::RestrictedOnly);
    assert!(matches!(
        solve_reduction(&problem, &candidate, SearchMode::ProofGenerating, None),
        Err(AdmissionError::MissingAdmission)
    ));
    let admission = match check_reduction(&problem, &candidate, budget()).unwrap() {
        AdmissionOutcome::Admitted(admission) => admission,
        AdmissionOutcome::Refuted(_) => panic!("candidate was refuted"),
    };
    let checked_heuristic = solve_reduction(
        &problem,
        &candidate,
        SearchMode::Heuristic,
        Some(&admission),
    )
    .unwrap();
    assert_eq!(checked_heuristic.coverage, Coverage::CompleteFiniteProblem);
}

#[test]
fn vacuous_unsat_and_budget_or_shape_limits_are_explicit() {
    let blocks = vec![
        Matrix::new::<2>(2, 1, vec![1, 0]).unwrap(),
        Matrix::new::<2>(2, 1, vec![0, 1]).unwrap(),
    ];
    let inner = CostTable::from_entries::<2>(1, 1, [(bit(1), 1)]).unwrap();
    let target = Matrix::new::<2>(2, 1, vec![0, 0]).unwrap();
    let problem = CompositionProblem::new(blocks, &inner, target).unwrap();
    let reduction = candidate(0, 0);
    let admission = match check_reduction(&problem, &reduction, budget()).unwrap() {
        AdmissionOutcome::Admitted(admission) => admission,
        AdmissionOutcome::Refuted(_) => panic!("unsatisfiable problem has a feasible tuple"),
    };
    assert_eq!(admission.receipt().feasible_assignments, 0);
    let run = solve_reduction(
        &problem,
        &reduction,
        SearchMode::Heuristic,
        Some(&admission),
    )
    .unwrap();
    assert_eq!(run.retained_labels, 0);
    assert!(run.answer.is_none());

    let (_, _, _, bounded_problem) = fixture(&[0, 0]);
    assert!(matches!(
        check_reduction(
            &bounded_problem,
            &candidate(0, 0),
            CheckBudget {
                max_assignments: 1,
                max_cell_updates: 1_000
            }
        ),
        Err(AdmissionError::Budget)
    ));
    let bad_target = Matrix::new::<2>(1, 1, vec![0]).unwrap();
    assert!(matches!(
        CompositionProblem::new(vec![], &inner, bad_target),
        Err(AdmissionError::ShapeOrLimit)
    ));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Proposed(CoordinateParameters);

#[test]
fn proposer_selects_coordinate_parameters_then_consumes_checked_composition() {
    let proposals = [
        Proposed(CoordinateParameters {
            coordinate: 0,
            value: 0,
        }),
        Proposed(CoordinateParameters {
            coordinate: 1,
            value: 0,
        }),
    ];
    let summary = ergodis::evolve_ranked_streaming(
        proposals,
        ergodis::EvolutionConfig {
            generations: 1,
            beam_width: 1,
            max_candidates: 2,
        },
        |_candidate, _output| {},
        |proposal| {
            if proposal.0.coordinate == 0 {
                0_u32
            } else {
                1_u32
            }
        },
        |left, right| left.cmp(right),
        |score| *score == 0,
        |_trial| Ok::<_, std::convert::Infallible>(()),
    )
    .unwrap();
    assert_eq!(summary.best_admitted.unwrap().candidate.0.coordinate, 0);
}

#[test]
fn public_discovery_orchestrates_checked_trials_and_binds_the_consumer() {
    let (_, _, _, problem) = fixture(&[0, 0]);
    let run = discover_coordinate_reduction(
        &problem,
        origin(OriginKind::Human, None),
        [11; 32],
        [13; 32],
        CheckBudget {
            max_assignments: 8,
            max_cell_updates: u64::MAX,
        },
    )
    .unwrap();
    assert_eq!(run.trials.len(), 2);
    let best = run.best.unwrap();
    assert_eq!(best.candidate.parameters.coordinate, 0);
    assert_eq!(best.candidate.parameters.value, 0);
    assert_eq!(best.admission.receipt().retained_labels, 1);
    let solved = solve_reduction(
        &problem,
        &best.candidate,
        SearchMode::ProofGenerating,
        Some(&best.admission),
    )
    .unwrap();
    assert_eq!(solved.coverage, Coverage::CompleteFiniteProblem);
    assert_eq!(solved.answer.unwrap().cost, 0);
    assert!(matches!(
        discover_coordinate_reduction(
            &problem,
            origin(OriginKind::Human, None),
            [11; 32],
            [13; 32],
            CheckBudget {
                max_assignments: 7,
                max_cell_updates: u64::MAX,
            },
        ),
        Err(AdmissionError::Budget)
    ));
}

#[test]
fn exhaustive_two_bit_targets_match_an_independent_bruteforce() {
    let (blocks, inner, _, _) = fixture(&[0, 0]);
    for target_bits in [[0, 0], [0, 1], [1, 0], [1, 1]] {
        let target = Matrix::new::<2>(2, 1, target_bits.to_vec()).unwrap();
        let problem = CompositionProblem::new(blocks.clone(), &inner, target.clone()).unwrap();
        let mut optimum = None;
        for left in 0..=1_u8 {
            for right in 0..=1_u8 {
                let output = [left, right];
                if output == target_bits {
                    let cost = u32::from(left) + u32::from(right);
                    optimum = Some(optimum.map_or(cost, |best: u32| best.min(cost)));
                }
            }
        }
        let candidate = candidate(0, target_bits[0]);
        match check_reduction(&problem, &candidate, budget()).unwrap() {
            AdmissionOutcome::Admitted(admission) => {
                let run = solve_reduction(
                    &problem,
                    &candidate,
                    SearchMode::ProofGenerating,
                    Some(&admission),
                )
                .unwrap();
                let answer = run.answer.unwrap();
                assert_eq!(Some(answer.cost), optimum);
                assert_eq!(answer.local_labels.len(), 2);
                assert!(answer
                    .local_labels
                    .iter()
                    .all(|label| label.as_slice() == [target_bits[0]]));
            }
            AdmissionOutcome::Refuted(counterexample) => {
                assert!(optimum.is_some());
                assert_eq!(counterexample.choices.len(), 2);
            }
        }
    }
}

#[test]
fn equal_outer_blocks_expose_cancellation_counterexample() {
    let inner = CostTable::from_entries::<2>(1, 1, [(bit(0), 0), (bit(1), 1)]).unwrap();
    let blocks = vec![
        Matrix::new::<2>(2, 1, vec![1, 0]).unwrap(),
        Matrix::new::<2>(2, 1, vec![1, 0]).unwrap(),
    ];
    let target = Matrix::new::<2>(2, 1, vec![0, 0]).unwrap();
    let problem = CompositionProblem::new(blocks, &inner, target).unwrap();
    let AdmissionOutcome::Refuted(counterexample) =
        check_reduction(&problem, &candidate(0, 0), budget()).unwrap()
    else {
        panic!("cancellation tuple was not retained by the checker");
    };
    assert_eq!(counterexample.choices, vec![1, 1]);
    assert_eq!(counterexample.rejected_block, 0);
}

#[test]
fn checker_handles_two_row_two_column_local_labels() {
    let zero = Matrix::new::<2>(2, 2, vec![0, 0, 0, 0]).unwrap();
    let diagonal = Matrix::new::<2>(2, 2, vec![1, 0, 0, 1]).unwrap();
    let inner = CostTable::from_entries::<2>(2, 2, [(zero, 0), (diagonal, 1)]).unwrap();
    let blocks = vec![Matrix::new::<2>(2, 2, vec![1, 0, 0, 1]).unwrap()];
    let target = Matrix::new::<2>(2, 2, vec![0, 0, 0, 0]).unwrap();
    let problem = CompositionProblem::new(blocks, &inner, target).unwrap();
    let reduction = candidate(0, 0);
    let AdmissionOutcome::Admitted(admission) =
        check_reduction(&problem, &reduction, budget()).unwrap()
    else {
        panic!("zero local label should be admitted");
    };
    let run = solve_reduction(
        &problem,
        &reduction,
        SearchMode::ProofGenerating,
        Some(&admission),
    )
    .unwrap();
    let answer = run.answer.unwrap();
    assert_eq!(answer.cost, 0);
    assert_eq!(answer.local_labels[0].as_slice(), [0, 0, 0, 0]);
}

#[cfg(feature = "parallel")]
#[test]
fn parallel_consumer_matches_sequential_cost_witness_and_transitions() {
    let (_, _, _, problem) = fixture(&[1, 1]);
    let reduction = candidate(0, 1);
    let admission = match check_reduction(&problem, &reduction, budget()).unwrap() {
        AdmissionOutcome::Admitted(admission) => admission,
        AdmissionOutcome::Refuted(counterexample) => {
            panic!("unexpected counterexample: {counterexample:?}")
        }
    };
    let sequential = solve_reduction(
        &problem,
        &reduction,
        SearchMode::ProofGenerating,
        Some(&admission),
    )
    .unwrap();
    let parallel = ergodis::admission::solve_reduction_parallel(
        &problem,
        &reduction,
        SearchMode::ProofGenerating,
        Some(&admission),
    )
    .unwrap();
    let sequential_answer = sequential.answer.unwrap();
    let parallel_answer = parallel.answer.unwrap();
    assert_eq!(sequential_answer.cost, parallel_answer.cost);
    assert_eq!(sequential.transitions, parallel.transitions);
    assert_eq!(
        sequential_answer
            .local_labels
            .iter()
            .map(|label| label.as_slice().to_vec())
            .collect::<Vec<_>>(),
        parallel_answer
            .local_labels
            .iter()
            .map(|label| label.as_slice().to_vec())
            .collect::<Vec<_>>()
    );
}

/// Repeats complete discovery after fixture preparation, without operation clocks.
#[test]
#[ignore]
fn discovery_counter_workload() {
    let (_, _, _, problem) = fixture(&[0, 0]);
    let parents: usize = std::env::var("ADMISSION_DISCOVERY_PARENTS")
        .unwrap()
        .parse()
        .unwrap();
    let repetitions: usize = std::env::var("ADMISSION_DISCOVERY_REPEATS")
        .unwrap()
        .parse()
        .unwrap();
    assert!(parents <= 16 && repetitions != 0);
    let mut theorem_origin = origin(OriginKind::Human, None);
    theorem_origin.parents = (0..parents).map(|index| [index as u8; 32]).collect();
    let mut result = None;
    for _ in 0..repetitions {
        result = Some(std::hint::black_box(
            discover_coordinate_reduction(
                &problem,
                theorem_origin.clone(),
                [11; 32],
                [13; 32],
                CheckBudget {
                    max_assignments: 8,
                    max_cell_updates: u64::MAX,
                },
            )
            .unwrap(),
        ));
    }
    let result = result.unwrap();
    assert_eq!(result.trials.len(), 2);
    assert!(result.trials[0].receipt.is_some());
    assert!(result.trials[1].counterexample.is_some());
    println!("DISCOVERY_RESULT {result:?}");
}
