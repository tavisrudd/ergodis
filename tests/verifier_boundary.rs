use ergodis::admission::{
    check_reduction, AdmissionOutcome, CheckBudget, CompositionProblem, CoordinateParameters,
    Origin, OriginKind, ReductionCandidate,
};
use ergodis::{CostTable, Matrix};
use ergodis_verify::binary_composition::{
    replay, verify, CoordinateRestriction, Label, Outcome, Problem, ProblemSpec,
    VerificationBudget, VerificationError, RULE_VERSION,
};

fn origin() -> Origin {
    Origin {
        kind: OriginKind::Human,
        parents: Vec::new(),
        generator: [7; 32],
        run: [9; 32],
    }
}

fn candidate(value: u8) -> ReductionCandidate {
    ReductionCandidate {
        parameters: CoordinateParameters {
            coordinate: 0,
            value,
        },
        theorem_origin: origin(),
        parameter_origin: origin(),
    }
}

fn verifier_problem(target: Vec<u8>) -> Problem {
    Problem::new(ProblemSpec {
        inner_rows: 1,
        inner_cols: 1,
        output_rows: 2,
        labels: vec![
            Label {
                values: vec![0],
                cost: 0,
            },
            Label {
                values: vec![1],
                cost: 1,
            },
        ],
        blocks: vec![vec![1, 0], vec![0, 1]],
        target,
    })
    .unwrap()
}

fn core_problem(target: Vec<u8>) -> CompositionProblem {
    let blocks = vec![
        Matrix::new::<2>(2, 1, vec![1, 0]).unwrap(),
        Matrix::new::<2>(2, 1, vec![0, 1]).unwrap(),
    ];
    let inner = CostTable::from_entries::<2>(
        1,
        1,
        [
            (Matrix::new::<2>(1, 1, vec![0]).unwrap(), 0),
            (Matrix::new::<2>(1, 1, vec![1]).unwrap(), 1),
        ],
    )
    .unwrap();
    CompositionProblem::new(blocks, &inner, Matrix::new::<2>(2, 1, target).unwrap()).unwrap()
}

fn budget() -> VerificationBudget {
    VerificationBudget {
        max_assignments: 4,
        max_cell_updates: 1_000,
    }
}

#[test]
fn leaf_and_core_adapter_agree_on_complete_checked_claim() {
    let leaf = verifier_problem(vec![0, 0]);
    let core = core_problem(vec![0, 0]);
    assert_eq!(leaf.identity(), core.identity());
    assert_eq!(leaf.assignments(), core.assignments());

    let Outcome::Verified(verified) = verify(
        &leaf,
        CoordinateRestriction {
            coordinate: 0,
            value: 0,
        },
        budget(),
    )
    .unwrap() else {
        panic!("sound restriction was refuted");
    };
    let AdmissionOutcome::Admitted(admission) = check_reduction(
        &core,
        &candidate(0),
        CheckBudget {
            max_assignments: 4,
            max_cell_updates: 1_000,
        },
    )
    .unwrap() else {
        panic!("core adapter refuted sound restriction");
    };
    let record = verified.record();
    let receipt = admission.receipt();
    assert_eq!(record.problem, receipt.problem);
    assert_eq!(record.checker, receipt.checker);
    assert_eq!(record.contract, receipt.contract);
    assert_eq!(record.examined_assignments, receipt.examined_assignments);
    assert_eq!(record.feasible_assignments, receipt.feasible_assignments);
    assert_eq!(record.retained_labels, receipt.retained_labels);
}

#[test]
fn canonical_duplicate_labels_minimize_cost_and_preserve_rectangular_identity() {
    let unordered = ProblemSpec {
        inner_rows: 1,
        inner_cols: 2,
        output_rows: 2,
        labels: vec![
            Label {
                values: vec![1, 0],
                cost: 7,
            },
            Label {
                values: vec![0, 1],
                cost: 3,
            },
            Label {
                values: vec![1, 0],
                cost: 2,
            },
        ],
        blocks: vec![vec![1, 0], vec![0, 1]],
        target: vec![0, 0, 0, 0],
    };
    let canonical = ProblemSpec {
        labels: vec![
            Label {
                values: vec![0, 1],
                cost: 3,
            },
            Label {
                values: vec![1, 0],
                cost: 2,
            },
        ],
        ..unordered.clone()
    };
    let unordered = Problem::new(unordered).unwrap();
    let canonical = Problem::new(canonical).unwrap();
    assert_eq!(unordered.identity(), canonical.identity());
    assert_eq!(unordered.assignments(), 4);
    assert_eq!(unordered.label_count(), 2);
    assert_eq!(
        unordered.labels(),
        &[
            Label {
                values: vec![0, 1],
                cost: 3
            },
            Label {
                values: vec![1, 0],
                cost: 2
            }
        ]
    );
}

#[test]
fn forged_records_and_insufficient_budgets_never_mint_a_verified_capability() {
    let problem = verifier_problem(vec![0, 0]);
    let restriction = CoordinateRestriction {
        coordinate: 0,
        value: 0,
    };
    let Outcome::Verified(verified) = verify(&problem, restriction, budget()).unwrap() else {
        panic!("sound restriction was refuted");
    };
    let record = verified.record().clone();
    for forged in [
        {
            let mut record = record.clone();
            record.restriction.coordinate = 1;
            record
        },
        {
            let mut record = record.clone();
            record.examined_assignments += 1;
            record
        },
        {
            let mut record = record.clone();
            record.checker[0] ^= 1;
            record
        },
        {
            let mut record = record.clone();
            record.contract[0] ^= 1;
            record
        },
        {
            let mut record = record.clone();
            record.problem[0] ^= 1;
            record
        },
        {
            let mut record = record.clone();
            record.rule_version = RULE_VERSION + 1;
            record
        },
    ] {
        assert!(matches!(
            replay(&problem, restriction, &forged, budget()),
            Err(VerificationError::Record)
        ));
    }
    assert!(matches!(
        verify(
            &problem,
            restriction,
            VerificationBudget {
                max_assignments: 3,
                max_cell_updates: problem.required_cell_updates(),
            },
        ),
        Err(VerificationError::Budget)
    ));
    assert!(matches!(
        verify(
            &problem,
            restriction,
            VerificationBudget {
                max_assignments: problem.assignments(),
                max_cell_updates: problem.required_cell_updates() - 1,
            },
        ),
        Err(VerificationError::Budget)
    ));
}

#[test]
fn refutation_is_reproducible_in_canonical_choice_coordinates() {
    let problem = verifier_problem(vec![1, 0]);
    let restriction = CoordinateRestriction {
        coordinate: 0,
        value: 0,
    };
    for _ in 0..3 {
        let Outcome::Refuted(counterexample) = verify(&problem, restriction, budget()).unwrap()
        else {
            panic!("unsound restriction was verified");
        };
        assert_eq!(counterexample.choices, vec![1, 0]);
        assert_eq!(counterexample.rejected_block, 0);
    }
}

#[test]
fn rectangular_coordinate_corpus_matches_independent_expected_restrictions() {
    let problem = Problem::new(ProblemSpec {
        inner_rows: 1,
        inner_cols: 2,
        output_rows: 1,
        labels: vec![
            Label {
                values: vec![0, 0],
                cost: 0,
            },
            Label {
                values: vec![0, 1],
                cost: 1,
            },
            Label {
                values: vec![1, 0],
                cost: 2,
            },
            Label {
                values: vec![1, 1],
                cost: 3,
            },
        ],
        blocks: vec![vec![1]],
        target: vec![1, 0],
    })
    .unwrap();
    let budget = VerificationBudget {
        max_assignments: 4,
        max_cell_updates: problem.required_cell_updates(),
    };
    for (coordinate, value, expected_verified) in
        [(0, 0, false), (0, 1, true), (1, 0, true), (1, 1, false)]
    {
        let restriction = CoordinateRestriction { coordinate, value };
        match verify(&problem, restriction, budget).unwrap() {
            Outcome::Verified(verified) => {
                assert!(
                    expected_verified,
                    "unexpected verified restriction {restriction:?}"
                );
                assert_eq!(verified.record().restriction, restriction);
            }
            Outcome::Refuted(counterexample) => {
                assert!(!expected_verified, "unexpected refutation {restriction:?}");
                assert_eq!(counterexample.choices, vec![2]);
                assert_eq!(counterexample.rejected_block, 0);
            }
        }
    }
}

#[test]
fn leaf_rejects_wrong_shape_binary_values_and_oversized_json_before_verification() {
    let mut wrong_shape = ProblemSpec {
        inner_rows: 1,
        inner_cols: 1,
        output_rows: 2,
        labels: vec![Label {
            values: vec![0],
            cost: 0,
        }],
        blocks: vec![vec![1, 0]],
        target: vec![0, 0],
    };
    wrong_shape.blocks[0] = vec![1, 0, 0];
    assert!(matches!(
        Problem::new(wrong_shape),
        Err(VerificationError::ShapeOrLimit)
    ));

    let mut nonbinary = ProblemSpec {
        inner_rows: 1,
        inner_cols: 1,
        output_rows: 1,
        labels: vec![Label {
            values: vec![2],
            cost: 0,
        }],
        blocks: vec![vec![1]],
        target: vec![0],
    };
    assert!(matches!(
        Problem::new(nonbinary.clone()),
        Err(VerificationError::ShapeOrLimit)
    ));
    nonbinary.labels[0].values[0] = 0;
    nonbinary.target[0] = 2;
    assert!(matches!(
        Problem::new(nonbinary),
        Err(VerificationError::ShapeOrLimit)
    ));

    assert!(matches!(
        Problem::from_json(&vec![b' '; (1 << 20) + 1]),
        Err(VerificationError::InputLimit)
    ));
}
