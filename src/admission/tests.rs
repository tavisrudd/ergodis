use super::*;
use ergodis_test_alloc::{measure_allocations, AllocationEvents};

mod fixtures;
use fixtures::{budget, candidate, fixture, origin};

#[test]
fn discovery_metadata_reuses_prepared_storage() {
    let (_, _, _, problem) = fixture(&[0, 0]);
    let mut theorem_origin = origin(OriginKind::Human, None);
    theorem_origin.parents = (0..16).map(|index| [index; 32]).collect();
    let origins = [theorem_origin.clone(), theorem_origin];
    let (runs, events) = measure_allocations(|| {
        origins.map(|theorem_origin| {
            discover_coordinate_reduction(
                &problem,
                theorem_origin,
                [11; 32],
                [13; 32],
                CheckBudget {
                    max_assignments: 8,
                    ..budget()
                },
            )
            .unwrap()
        })
    });
    for run in runs {
        assert_eq!(run.trials.len(), 2);
        assert!(run.trials[0].receipt.is_some());
        assert_eq!(
            run.trials[1].counterexample.as_ref().unwrap().choices,
            [0, 0]
        );
    }
    assert_eq!(events, AllocationEvents::default());
}

#[test]
fn direct_candidate_identity_still_checks_parameters() {
    assert!(matches!(
        candidate(0, 2).identity(),
        Err(AdmissionError::Parameter)
    ));
}

#[test]
fn prepared_identity_preserves_canonical_bytes_and_digest() {
    let origins = [
        (OriginKind::Human, 0),
        (OriginKind::Human, 16),
        (OriginKind::Imported, 0),
        (OriginKind::Generated, 16),
        (OriginKind::Evolved, 1),
        (OriginKind::Evolved, 16),
        (OriginKind::Composed, 2),
        (OriginKind::Composed, 16),
    ];
    for &(theorem_kind, theorem_parents) in &origins {
        for &(parameter_kind, parameter_parents) in &origins {
            let mut reduction = candidate(0, 0);
            reduction.theorem_origin.kind = theorem_kind;
            reduction.theorem_origin.parents = (0..theorem_parents).map(|i| [i; 32]).collect();
            reduction.parameter_origin.kind = parameter_kind;
            reduction.parameter_origin.parents =
                (0..parameter_parents).map(|i| [255 - i; 32]).collect();
            let mut prepared = PreparedCandidateIdentity::new(&reduction).unwrap();
            for coordinate in [0, 9, 10, 63, u32::MAX] {
                for value in 0..=1 {
                    reduction.parameters = CoordinateParameters { coordinate, value };
                    let canonical = prepared
                        .canonical_parts(reduction.parameters)
                        .unwrap()
                        .concat();
                    assert_eq!(canonical, serde_json::to_vec(&reduction).unwrap());
                    let (id, events) =
                        ergodis_test_alloc::measure_current_thread_allocations(|| {
                            prepared.identity(reduction.parameters).unwrap()
                        });
                    assert_eq!(id, reduction.identity().unwrap());
                    assert_eq!(events, AllocationEvents::default());
                }
            }
        }
    }
    let mut invalid = candidate(0, 0);
    invalid.theorem_origin.kind = OriginKind::Evolved;
    assert!(matches!(
        PreparedCandidateIdentity::new(&invalid),
        Err(AdmissionError::Origin)
    ));
    let mut prepared = PreparedCandidateIdentity::new(&candidate(0, 0)).unwrap();
    assert!(matches!(
        prepared.identity(CoordinateParameters {
            coordinate: 0,
            value: 2
        }),
        Err(AdmissionError::Parameter)
    ));
}

#[test]
fn discovery_matches_direct_checks_at_coordinate_and_block_limits() {
    for (coordinates, blocks) in [(1, 2), (10, 1), (64, 8)] {
        let inner = CostTable::from_entries::<2>(
            1,
            coordinates,
            [
                (
                    Matrix::new::<2>(1, coordinates, vec![0; coordinates]).unwrap(),
                    0,
                ),
                (
                    Matrix::new::<2>(1, coordinates, vec![1; coordinates]).unwrap(),
                    1,
                ),
            ],
        )
        .unwrap();
        let problem = CompositionProblem::new(
            vec![fixtures::bit(1); blocks],
            &inner,
            Matrix::new::<2>(1, coordinates, vec![0; coordinates]).unwrap(),
        )
        .unwrap();
        let theorem_origin = origin(OriginKind::Composed, Some([17; 32]));
        let theorem_origin = Origin {
            parents: vec![[17; 32]; 16],
            ..theorem_origin
        };
        let budget = CheckBudget {
            max_assignments: u64::MAX,
            max_cell_updates: u64::MAX,
        };
        let discovery = discover_coordinate_reduction(
            &problem,
            theorem_origin.clone(),
            [11; 32],
            [13; 32],
            budget,
        )
        .unwrap();
        assert_eq!(discovery.trials.len(), coordinates * 2);
        let mut best = None;
        for trial in &discovery.trials {
            let reduction = ReductionCandidate {
                parameters: trial.parameters,
                theorem_origin: theorem_origin.clone(),
                parameter_origin: Origin {
                    kind: OriginKind::Generated,
                    parents: Vec::new(),
                    generator: [11; 32],
                    run: [13; 32],
                },
            };
            match check_reduction(&problem, &reduction, budget).unwrap() {
                AdmissionOutcome::Admitted(admission) => {
                    assert_eq!(trial.receipt.as_ref(), Some(admission.receipt()));
                    assert!(trial.counterexample.is_none());
                    if best
                        .as_ref()
                        .is_none_or(|(_, retained)| admission.receipt.retained_labels < *retained)
                    {
                        best = Some((reduction, admission.receipt.retained_labels));
                    }
                }
                AdmissionOutcome::Refuted(counterexample) => {
                    assert_eq!(trial.counterexample.as_ref(), Some(&counterexample));
                    assert!(trial.receipt.is_none());
                }
            }
        }
        assert_eq!(
            discovery.best.map(|best| best.candidate),
            best.map(|(candidate, _)| candidate)
        );
    }
}
