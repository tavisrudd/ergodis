use super::*;

fn matrix(rows: usize, cols: usize, data: &[u8]) -> MatrixSpec {
    MatrixSpec {
        rows,
        cols,
        data: data.to_vec(),
    }
}

#[test]
fn composition_returns_cost_and_local_witness() {
    let output = compose(
        ComposeInput {
            prime: Some(3),
            field: None,
            target_inner: None,
            target_block: None,
            inner: CostTableSpec {
                rows: 1,
                cols: 1,
                entries: vec![
                    CostEntrySpec {
                        label: matrix(1, 1, &[0]),
                        cost: 0,
                    },
                    CostEntrySpec {
                        label: matrix(1, 1, &[1]),
                        cost: 2,
                    },
                ],
            },
            outer_blocks: vec![matrix(1, 1, &[1])],
            target: matrix(1, 1, &[1]),
        },
        false,
    )
    .unwrap();
    assert!(output.feasible);
    assert_eq!(output.cost, Some(2));
    assert_eq!(output.local_labels.len(), 1);
    assert_eq!(output.local_labels[0].data, [1]);
}

#[test]
fn gf4_composition_dispatches_from_declared_polynomial_basis() {
    let output = compose(
        ComposeInput {
            prime: None,
            target_inner: None,
            target_block: None,
            field: Some(FieldSpec::BinaryExtension {
                degree: 2,
                modulus: vec![1, 1, 1],
            }),
            inner: CostTableSpec {
                rows: 1,
                cols: 1,
                entries: vec![
                    CostEntrySpec {
                        label: matrix(1, 1, &[0]),
                        cost: 0,
                    },
                    CostEntrySpec {
                        label: matrix(1, 1, &[1]),
                        cost: 1,
                    },
                    CostEntrySpec {
                        label: matrix(1, 1, &[2]),
                        cost: 2,
                    },
                    CostEntrySpec {
                        label: matrix(1, 1, &[3]),
                        cost: 3,
                    },
                ],
            },
            outer_blocks: vec![matrix(1, 1, &[2]), matrix(1, 1, &[1])],
            target: matrix(1, 1, &[3]),
        },
        false,
    )
    .unwrap();
    assert_eq!(output.cost, Some(2));
    assert_eq!(output.local_labels[0].data, [1]);
    assert_eq!(output.local_labels[1].data, [1]);
}

#[test]
fn gf4_example_schema_parses_and_replays() {
    let input: ComposeInput = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/data/compose-gf4.json"
    )))
    .unwrap();
    let output = compose(input, false).unwrap();
    assert_eq!(output.cost, Some(2));
    assert_eq!(output.compiled_labels, 4);
}

#[test]
fn scheduler_returns_complete_assignment_and_loads() {
    let output = schedule(
        ScheduleInput {
            capacities: vec![1, 1],
            families: vec![vec![vec![1, 0], vec![0, 1]], vec![vec![1, 0], vec![0, 1]]],
            positive_grading: Some(vec![1, 1]),
        },
        false,
        ScheduleLimits::UNLIMITED,
    )
    .unwrap()
    .unwrap();
    assert!(output.complete);
    assert_eq!(output.repaired_count, 2);
    assert_eq!(output.total_loads, [1, 1]);
}

fn schedule_fixture() -> ScheduleInput {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/data/schedule.json"
    )))
    .unwrap()
}

#[test]
fn scheduler_work_limit_reports_a_typed_refusal() {
    let limits = ScheduleLimits {
        max_transitions: 1,
        timeout: None,
    };
    let refusal = schedule(schedule_fixture(), false, limits)
        .unwrap()
        .unwrap_err();
    assert_eq!(
        serde_json::to_value(refusal).unwrap(),
        json!({"refused": "max-transitions", "limit": 1})
    );
}

#[test]
fn scheduler_timeout_beyond_the_clock_range_sets_no_deadline() {
    let limits = ScheduleLimits {
        max_transitions: u64::MAX,
        timeout: timeout_seconds(Some(1e19)).unwrap(),
    };
    assert!(schedule(schedule_fixture(), false, limits).unwrap().is_ok());
}

#[test]
fn scheduler_generous_limits_print_the_unlimited_answer() {
    let unlimited = schedule(schedule_fixture(), false, ScheduleLimits::UNLIMITED)
        .unwrap()
        .unwrap();
    let limits = ScheduleLimits {
        max_transitions: unlimited.transitions_examined,
        timeout: timeout_seconds(Some(3600.0)).unwrap(),
    };
    let limited = schedule(schedule_fixture(), false, limits)
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(limited).unwrap(),
        serde_json::to_value(unlimited).unwrap()
    );
}

#[test]
fn transfer_reproduces_the_paper_gf4_separation() {
    let output = transfer(TransferInput {
        field: FieldSpec::BinaryExtension {
            degree: 2,
            modulus: vec![1, 1, 1],
        },
        base_prime: 2,
        inner_encoders: vec![
            EncoderSpec {
                name: "I1".to_owned(),
                columns: vec![1, 1, 2],
                target_coordinate: 0,
            },
            EncoderSpec {
                name: "I2".to_owned(),
                columns: vec![1, 1, 3],
                target_coordinate: 0,
            },
        ],
        outer_functional_dual_basis: matrix(1, 2, &[1, 2]),
        target_block: 0,
        candidate_budget: 8,
        outer_functional_budget: 4,
    })
    .unwrap();
    assert_eq!(output.analyses.len(), 2);
    assert_eq!(output.analyses[0].scalar_escape_cost, 3);
    assert_eq!(output.analyses[1].scalar_escape_cost, 3);
    assert_eq!(output.analyses[0].nonzero_functional_cost, Some(1));
    assert_eq!(output.analyses[1].nonzero_functional_cost, Some(2));
    assert_eq!(output.analyses[0].gamma, 1);
    assert_eq!(output.analyses[1].gamma, 2);
    assert_eq!(output.analyses[0].block_labels, [1, 2]);
    assert_eq!(output.analyses[1].block_labels, [1, 2]);
    assert!(output.comparison.all_recovery_costs_equal);
    assert!(output.comparison.all_inner_dual_distances_equal);
    assert!(output.comparison.all_scalar_escape_costs_equal);
    assert!(output.comparison.gamma_values_differ);
}

#[test]
fn smt_race_is_a_flag_that_is_off_by_default() {
    let race_of = |args: &[&str]| match Cli::try_parse_from(args).expect("parses").command {
        Command::Smt { race, .. } => race,
        other => panic!("expected the smt command, got {other:?}"),
    };
    assert!(!race_of(&["ergodis", "smt"]));
    assert!(race_of(&["ergodis", "smt", "--race"]));
}
