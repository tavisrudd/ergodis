use super::*;

#[test]
fn scope_query_refuses_rows_with_an_incompatible_width() {
    let plan = CompiledPlan::compile(
        &PlanSpec {
            schema: PLAN_SCHEMA.into(),
            name: "scoped".into(),
            role: PlanRole::Diagnostic,
            output: PlanOutput::Predicate,
            scope: Some(PlanScope {
                field: "x".into(),
                mask: 1,
            }),
            program: vec![PlanOp::Bool { value: true }],
        },
        &["x".into()],
    )
    .unwrap();
    assert!(plan.evaluate_row(&[]).is_err());
    let result = std::panic::catch_unwind(|| plan.applies(&[]));
    assert!(result.is_ok(), "an incompatible row must not panic");
    assert!(!result.unwrap());
    assert!(!plan.applies(&[0, 0]));
    assert!(plan.applies(&[0]));
    assert!(!plan.applies(&[1]));
    assert!(!plan.applies(&[64]));

    let unscoped = compile_test_plan(vec![PlanOp::Bool { value: true }], PlanOutput::Predicate);
    assert!(!unscoped.applies(&[]));
    assert!(unscoped.applies(&[0]));
}

fn compile_test_plan(program: Vec<PlanOp>, output: PlanOutput) -> CompiledPlan {
    CompiledPlan::compile(
        &PlanSpec {
            schema: PLAN_SCHEMA.to_owned(),
            name: "stack-safety-test".to_owned(),
            role: PlanRole::Diagnostic,
            output,
            scope: None,
            program,
        },
        &["x".to_owned()],
    )
    .unwrap()
}

fn schema_test_batch(fields: &[&str], values: &[i64]) -> FeatureBatch {
    FeatureBatch {
        presentation: "schema-test".into(),
        problem: "scalar".into(),
        fields: fields.iter().map(|name| (*name).into()).collect(),
        generator: None,
        row_ids: vec![0].into(),
        weights: vec![3].into(),
        expected: vec![1].into(),
        values: values.into(),
    }
}

#[test]
fn field_schema_digest_binds_order_and_name_boundaries() {
    let digest = |names: &[&str]| {
        field_schema_digest(
            &names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>(),
        )
    };
    assert_ne!(digest(&["ab", "c"]), digest(&["a", "bc"]));
    assert_ne!(digest(&["ab", "c"]), digest(&["c", "ab"]));
    assert_eq!(digest(&["ab", "c"]), digest(&["ab", "c"]));
}

#[test]
fn evaluation_refuses_empty_batches_before_extrema() {
    let plan = compile_test_plan(vec![PlanOp::Const { value: 17 }], PlanOutput::Score);
    let mut batch = schema_test_batch(&["x"], &[]);
    batch.row_ids = Box::new([]);
    batch.weights = Box::new([]);
    batch.expected = Box::new([]);
    assert!(matches!(
        evaluate_plan(&batch, &plan),
        Err(ScalarError::EmptyBatch)
    ));
    assert!(matches!(
        evaluate_plan_cascaded(&batch.prepare_evaluation(), &plan, Some(&|_, _| true)),
        Err(ScalarError::EmptyBatch)
    ));
}

#[test]
fn evaluation_refuses_changed_field_schema_before_rows() {
    let plan = CompiledPlan::compile(
        &PlanSpec {
            schema: PLAN_SCHEMA.into(),
            name: "schema-test".into(),
            role: PlanRole::Diagnostic,
            output: PlanOutput::Score,
            scope: None,
            program: vec![PlanOp::Field { name: "y".into() }],
        },
        &["x".into(), "y".into()],
    )
    .unwrap();
    for fields in [vec!["y", "x"], vec!["x"], vec!["x", "y", "z"]] {
        let batch = schema_test_batch(&fields, &vec![7; fields.len()]);
        assert!(matches!(
            evaluate_plan(&batch, &plan),
            Err(ScalarError::FieldSchemaMismatch)
        ));
    }
    let mut relabelled = schema_test_batch(&["x"], &[7]);
    relabelled.fields = vec!["x".into(), "y".into()].into();
    assert!(matches!(
        evaluate_plan(&relabelled, &plan),
        Err(ScalarError::FieldSchemaMismatch)
    ));
    let batch = schema_test_batch(&["x", "y"], &[7, 17]);
    let result = evaluate_plan(&batch, &plan).unwrap();
    assert_eq!(
        (result.rows, result.weighted_rows, result.weighted_correct),
        (1, 3, 3)
    );
    assert_eq!((result.minimum_score, result.maximum_score), (17, 17));
    assert_eq!(
        result.outcome_hash,
        blake3::hash(&17_i64.to_le_bytes()).to_hex().to_string()
    );
}

fn assert_traced_untraced(program: Vec<PlanOp>, output: PlanOutput, row: &[i64], expected: i64) {
    let plan = compile_test_plan(program, output);
    let mut trace = Vec::with_capacity(plan.ops.len());
    assert_eq!(
        plan.evaluate_value(row, Some(&mut trace)).unwrap(),
        expected
    );
    assert_eq!(plan.evaluate_value_untraced(row).unwrap(), expected);
    assert_eq!(trace.len(), plan.ops.len());
}

#[test]
fn fixed_stack_covers_every_opcode_shape() {
    let integers = [
        (PlanOp::Add, 10),
        (PlanOp::Sub, 4),
        (PlanOp::Mul, 21),
        (PlanOp::Mod, 1),
        (PlanOp::Div, 2),
        (PlanOp::Gcd, 1),
        (PlanOp::GaussianNorm, 58),
        (PlanOp::EisensteinNorm, 37),
        (PlanOp::Min, 3),
        (PlanOp::Max, 7),
    ];
    for (op, expected) in integers {
        assert_traced_untraced(
            vec![PlanOp::Const { value: 7 }, PlanOp::Const { value: 3 }, op],
            PlanOutput::Score,
            &[11],
            expected,
        );
    }

    let comparisons = [
        (PlanOp::Eq, 0),
        (PlanOp::Ne, 1),
        (PlanOp::Lt, 0),
        (PlanOp::Le, 0),
        (PlanOp::Gt, 1),
        (PlanOp::Ge, 1),
    ];
    for (op, expected) in comparisons {
        assert_traced_untraced(
            vec![PlanOp::Const { value: 7 }, PlanOp::Const { value: 3 }, op],
            PlanOutput::Predicate,
            &[11],
            expected,
        );
    }

    for (op, expected) in [(PlanOp::And, 0), (PlanOp::Or, 1)] {
        assert_traced_untraced(
            vec![
                PlanOp::Bool { value: true },
                PlanOp::Bool { value: false },
                op,
            ],
            PlanOutput::Predicate,
            &[11],
            expected,
        );
    }
    assert_traced_untraced(
        vec![PlanOp::Bool { value: false }, PlanOp::Not],
        PlanOutput::Predicate,
        &[11],
        1,
    );
    assert_traced_untraced(
        vec![PlanOp::Const { value: -7 }, PlanOp::Abs],
        PlanOutput::Score,
        &[11],
        7,
    );
    assert_traced_untraced(
        vec![PlanOp::Const { value: -7 }, PlanOp::PopCount],
        PlanOutput::Score,
        &[11],
        3,
    );
    assert_traced_untraced(
        vec![PlanOp::Const { value: -7 }, PlanOp::Parity],
        PlanOutput::Score,
        &[11],
        1,
    );
    assert_traced_untraced(
        vec![PlanOp::Const { value: 3 }, PlanOp::Legendre { modulus: 7 }],
        PlanOutput::Score,
        &[11],
        -1,
    );
    assert_traced_untraced(
        vec![
            PlanOp::Bool { value: true },
            PlanOp::Field {
                name: "x".to_owned(),
            },
            PlanOp::Const { value: 3 },
            PlanOp::Select,
        ],
        PlanOutput::Score,
        &[11],
        11,
    );
}

#[test]
fn fixed_stack_reaches_the_validated_maximum_depth() {
    let mut program = Vec::with_capacity(2 * MAX_PLAN_STACK - 1);
    program.extend((0..MAX_PLAN_STACK).map(|_| PlanOp::Const { value: 1 }));
    program.extend((1..MAX_PLAN_STACK).map(|_| PlanOp::Add));
    let plan = compile_test_plan(program, PlanOutput::Score);
    assert_eq!(plan.stack_needed, MAX_PLAN_STACK);
    let mut trace = Vec::with_capacity(plan.ops.len());
    assert_eq!(
        plan.evaluate_value(&[0], Some(&mut trace)).unwrap(),
        MAX_PLAN_STACK as i64
    );
    assert_eq!(
        plan.evaluate_value_untraced(&[0]).unwrap(),
        MAX_PLAN_STACK as i64
    );
    assert_eq!(trace.len(), 2 * MAX_PLAN_STACK - 1);
}

#[test]
fn fixed_stack_preserves_arithmetic_errors() {
    for program in [
        vec![
            PlanOp::Const { value: i64::MAX },
            PlanOp::Const { value: 1 },
            PlanOp::Add,
        ],
        vec![PlanOp::Const { value: i64::MIN }, PlanOp::Abs],
        vec![
            PlanOp::Const { value: 1 },
            PlanOp::Const { value: 0 },
            PlanOp::Div,
        ],
        vec![
            PlanOp::Const { value: 1 },
            PlanOp::Const { value: 0 },
            PlanOp::Mod,
        ],
        vec![
            PlanOp::Const { value: i64::MIN },
            PlanOp::Const { value: 0 },
            PlanOp::Gcd,
        ],
    ] {
        let plan = compile_test_plan(program, PlanOutput::Score);
        let mut trace = Vec::new();
        assert!(plan.evaluate_value(&[0], Some(&mut trace)).is_err());
        assert!(plan.evaluate_value_untraced(&[0]).is_err());
    }
}

#[test]
fn legendre_modulus_is_compile_time_validated() {
    for modulus in [0, 1, 2, 9, 15] {
        let result = CompiledPlan::compile(
            &PlanSpec {
                schema: PLAN_SCHEMA.to_owned(),
                name: "invalid-legendre".to_owned(),
                role: PlanRole::Diagnostic,
                output: PlanOutput::Score,
                scope: None,
                program: vec![PlanOp::Const { value: 1 }, PlanOp::Legendre { modulus }],
            },
            &["x".to_owned()],
        );
        assert!(result.is_err());
    }
}

#[test]
fn expression_language_lowers_number_theoretic_terms() {
    let spec = ExpressionPlanSpec {
        schema: PLAN_SCHEMA.to_owned(),
        name: "quadratic-character-expression".to_owned(),
        role: PlanRole::Diagnostic,
        output: PlanOutput::Predicate,
        scope: None,
        expr: PlanExpr::Eq {
            left: Box::new(PlanExpr::Legendre {
                arg: Box::new(PlanExpr::Field {
                    name: "x".to_owned(),
                }),
                modulus: 7,
            }),
            right: Box::new(PlanExpr::Const { value: 1 }),
        },
    };
    let plan = CompiledPlan::compile(&spec.lower().unwrap(), &["x".to_owned()]).unwrap();
    assert_eq!(plan.evaluate_value_untraced(&[2]).unwrap(), 1);
    assert_eq!(plan.evaluate_value_untraced(&[3]).unwrap(), 0);
}

#[test]
fn feature_dag_term_lowers_to_equivalent_plan_iteratively() {
    let mut dag = FeatureDag::new(2, 2, 32).unwrap();
    let left = dag.input(0).unwrap();
    let right = dag.input(1).unwrap();
    let norm = dag.eisenstein_norm(left, right).unwrap();
    let root = dag.modulo(norm, 7).unwrap();
    let fields = ["x".to_owned(), "y".to_owned()];
    let program = feature_term_program(&dag, root, &fields).unwrap();
    let plan = CompiledPlan::compile(
        &PlanSpec {
            schema: PLAN_SCHEMA.to_owned(),
            name: "lowered-feature".to_owned(),
            role: PlanRole::Diagnostic,
            output: PlanOutput::Score,
            scope: None,
            program,
        },
        &fields,
    )
    .unwrap();
    let mut workspace = dag.workspace();
    for left in -8_i64..=8 {
        for right in -8_i64..=8 {
            let row = [left, right];
            let expected = dag.evaluate(&row, &mut workspace).unwrap()[root.index()];
            assert_eq!(plan.evaluate_value_untraced(&row).unwrap(), expected);
        }
    }
}

#[test]
fn truth_table_predicate_matches_source_trace_exhaustively() {
    let program = vec![
        PlanOp::Field {
            name: "x".to_owned(),
        },
        PlanOp::Const { value: 0 },
        PlanOp::Gt,
        PlanOp::Field {
            name: "y".to_owned(),
        },
        PlanOp::Const { value: 0 },
        PlanOp::Gt,
        PlanOp::And,
        PlanOp::Field {
            name: "z".to_owned(),
        },
        PlanOp::Const { value: 0 },
        PlanOp::Lt,
        PlanOp::Or,
    ];
    let plan = CompiledPlan::compile(
        &PlanSpec {
            schema: PLAN_SCHEMA.to_owned(),
            name: "truth-table-test".to_owned(),
            role: PlanRole::Diagnostic,
            output: PlanOutput::Predicate,
            scope: None,
            program,
        },
        &["x".to_owned(), "y".to_owned(), "z".to_owned()],
    )
    .unwrap();
    let predicate = plan.fast_predicate.as_ref().unwrap();
    assert_eq!(predicate.leaves.len(), 3);
    assert_eq!(plan.fast_ops.len(), 5);
    for x in -1..=1 {
        for y in -1..=1 {
            for z in -1..=1 {
                let row = [x, y, z];
                let expected = i64::from(((x > 0) & (y > 0)) | (z < 0));
                let mut trace = Vec::new();
                assert_eq!(
                    plan.evaluate_value(&row, Some(&mut trace)).unwrap(),
                    expected
                );
                assert_eq!(plan.evaluate_value_untraced(&row).unwrap(), expected);
                assert_eq!(trace.len(), plan.ops.len());
            }
        }
    }
}

#[test]
fn truth_table_predicate_accepts_six_leaves_and_falls_back_above_it() {
    for leaf_count in [MAX_TRUTH_TABLE_LEAVES, MAX_TRUTH_TABLE_LEAVES + 1] {
        let mut program = Vec::new();
        for _ in 0..leaf_count {
            program.extend([
                PlanOp::Field {
                    name: "x".to_owned(),
                },
                PlanOp::Const { value: 0 },
                PlanOp::Gt,
            ]);
        }
        program.extend((1..leaf_count).map(|_| PlanOp::And));
        let plan = compile_test_plan(program, PlanOutput::Predicate);
        assert_eq!(
            plan.fast_predicate.is_some(),
            leaf_count == MAX_TRUTH_TABLE_LEAVES
        );
        for value in [-1, 1] {
            let mut trace = Vec::new();
            let traced = plan.evaluate_value(&[value], Some(&mut trace)).unwrap();
            assert_eq!(plan.evaluate_value_untraced(&[value]).unwrap(), traced);
        }
    }
}

#[test]
fn fused_field_constant_comparisons_match_traced_programs() {
    let fields = vec!["x".to_owned()];
    let comparisons = [
        PlanOp::Eq,
        PlanOp::Ne,
        PlanOp::Lt,
        PlanOp::Le,
        PlanOp::Gt,
        PlanOp::Ge,
    ];
    for reverse in [false, true] {
        for comparison in comparisons.clone() {
            let mut program = Vec::with_capacity(3);
            if reverse {
                program.push(PlanOp::Const { value: 1 });
                program.push(PlanOp::Field {
                    name: "x".to_owned(),
                });
            } else {
                program.push(PlanOp::Field {
                    name: "x".to_owned(),
                });
                program.push(PlanOp::Const { value: 1 });
            }
            program.push(comparison);
            let plan = CompiledPlan::compile(
                &PlanSpec {
                    schema: PLAN_SCHEMA.to_owned(),
                    name: "fusion-test".to_owned(),
                    role: PlanRole::Diagnostic,
                    output: PlanOutput::Predicate,
                    scope: None,
                    program,
                },
                &fields,
            )
            .unwrap();
            assert_eq!(plan.ops.len(), 3);
            assert_eq!(plan.fast_ops.len(), 1);
            for value in [-2, 0, 1, 2] {
                let mut trace = Vec::new();
                let traced = plan.evaluate_value(&[value], Some(&mut trace)).unwrap();
                assert_eq!(plan.evaluate_value_untraced(&[value]).unwrap(), traced);
                assert_eq!(trace.len(), 3);
            }
        }
    }
}

#[test]
fn prepared_batch_preserves_overflow_and_rebuilds_after_mutation() {
    let plans = [
        compile_test_plan(vec![PlanOp::Bool { value: false }], PlanOutput::Predicate),
        compile_test_plan(vec![PlanOp::Bool { value: true }], PlanOutput::Predicate),
        compile_test_plan(vec![PlanOp::Const { value: 4 }], PlanOutput::Score),
    ];
    let mut batch = schema_test_batch(&["x"], &[0, 0]);
    batch.row_ids = vec![0, 1].into();
    batch.weights = vec![u64::MAX, 1].into();
    let prepared = batch.prepare_evaluation();
    for plan in &plans {
        assert!(
            matches!(evaluate_plan_cascaded(&prepared, plan, Some(&|_, _| false)), Err(ScalarError::Invalid(message)) if message == "campaign weight overflow")
        );
    }
    batch.weights = vec![2, 1].into();
    let prepared = batch.prepare_evaluation();
    assert_eq!(
        evaluate_plan_cascaded(&prepared, &plans[1], None)
            .unwrap()
            .0
            .unwrap()
            .weighted_rows,
        3
    );
    batch.fields[0] = "changed".into();
    assert!(matches!(
        evaluate_plan_cascaded(&batch.prepare_evaluation(), &plans[1], None),
        Err(ScalarError::FieldSchemaMismatch)
    ));
}

#[test]
fn prepared_cascade_rejection_allocates_nothing() {
    let mut batch = schema_test_batch(&["x"], &vec![0; 128]);
    batch.row_ids = (0..128).collect::<Vec<_>>().into();
    batch.weights = vec![1; 128].into();
    batch.expected = vec![u64::MAX; 2].into();
    let plan = compile_test_plan(vec![PlanOp::Bool { value: false }], PlanOutput::Predicate);
    let prepared = batch.prepare_evaluation();
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..256 {
            assert_eq!(
                evaluate_plan_cascaded(&prepared, &plan, Some(&|_, _| false))
                    .unwrap()
                    .1,
                64
            );
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn single_plan_full_batch_evaluation_is_stable() {
    let mut batch = schema_test_batch(&["x"], &vec![0; 128]);
    batch.row_ids = (0..128).collect::<Vec<_>>().into();
    batch.weights = vec![1; 128].into();
    batch.expected = vec![u64::MAX; 2].into();
    let plan = compile_test_plan(vec![PlanOp::Bool { value: true }], PlanOutput::Predicate);
    for _ in 0..10_000 {
        let result =
            evaluate_plan(std::hint::black_box(&batch), std::hint::black_box(&plan)).unwrap();
        assert_eq!(result.weighted_correct, 128);
    }
}

#[test]
fn binary_outcomes_preserve_scalar_fixture_results_and_hashes() {
    let input = include_bytes!("../../../../../tests/fixtures/control_campaign_tiny.jsonl");
    let batch = FeatureBatch::read_jsonl_from(
        &input[..],
        FeatureBatchReadLimits {
            max_rows: 8,
            max_cells: 32,
            max_bytes: 4096,
            max_line_bytes: 2048,
        },
    )
    .unwrap();
    let prepared = batch.prepare_evaluation();
    let bounded = prepared.with_binary_outcomes();
    let always_enter = |_, _| true;
    for output in [PlanOutput::Predicate, PlanOutput::Score] {
        for scope in [
            None,
            Some(PlanScope {
                field: "x".into(),
                mask: 1,
            }),
        ] {
            let programs = match output {
                PlanOutput::Predicate => [
                    vec![PlanOp::Bool { value: false }],
                    vec![PlanOp::Bool { value: true }],
                    vec![
                        PlanOp::Field { name: "x".into() },
                        PlanOp::Const { value: 0 },
                        PlanOp::Eq,
                    ],
                    vec![
                        PlanOp::Field { name: "y".into() },
                        PlanOp::Const { value: 2 },
                        PlanOp::Ge,
                    ],
                ],
                PlanOutput::Score => [
                    vec![PlanOp::Const { value: 0 }],
                    vec![PlanOp::Const { value: 1 }],
                    vec![PlanOp::Field { name: "x".into() }],
                    vec![
                        PlanOp::Field { name: "y".into() },
                        PlanOp::Const { value: 2 },
                        PlanOp::Add,
                    ],
                ],
            };
            for program in programs {
                let plan = CompiledPlan::compile(
                    &PlanSpec {
                        schema: PLAN_SCHEMA.into(),
                        name: "fixture-parity".into(),
                        role: PlanRole::Diagnostic,
                        output,
                        scope: scope.clone(),
                        program,
                    },
                    &batch.fields,
                )
                .unwrap();
                let expected = serde_json::to_value(evaluate_plan(&batch, &plan).unwrap()).unwrap();
                for gate in [None, Some(&always_enter as &dyn Fn(u64, u64) -> bool)] {
                    let (text, text_rows) = evaluate_plan_cascaded(&prepared, &plan, gate).unwrap();
                    let (binary, binary_rows) =
                        evaluate_plan_cascaded(&bounded, &plan, gate).unwrap();
                    assert_eq!(text_rows, binary_rows);
                    assert_eq!(binary_rows, batch.rows());
                    let binary = binary.unwrap().map_outcome_hash(|hash| {
                        blake3::Hash::from_bytes(hash).to_hex().to_string()
                    });
                    assert_eq!(serde_json::to_value(text.unwrap()).unwrap(), expected);
                    assert_eq!(serde_json::to_value(binary).unwrap(), expected);
                }
                let (_, allocations) =
                    ergodis_test_alloc::measure_current_thread_allocations(|| {
                        for _ in 0..256 {
                            std::hint::black_box(
                                evaluate_plan_cascaded(&bounded, &plan, None).unwrap(),
                            );
                        }
                    });
                assert_eq!(allocations, ergodis_test_alloc::AllocationEvents::default());
            }
        }
    }
}
