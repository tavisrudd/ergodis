use ergodis_plan::scalar::{CompiledPlan, PlanOp, PlanOutput, PlanRole, PlanSpec, PLAN_SCHEMA};
use ergodis_test_alloc as test_alloc;

#[test]
fn campaign_vm_evaluation_allocates_nothing() {
    let fields = vec!["surplus".to_owned(), "drop".to_owned()];
    let spec = PlanSpec {
        schema: PLAN_SCHEMA.to_owned(),
        name: "allocation-gate".to_owned(),
        role: PlanRole::Diagnostic,
        output: PlanOutput::Predicate,
        scope: None,
        program: vec![
            PlanOp::Field {
                name: "surplus".to_owned(),
            },
            PlanOp::Const { value: 0 },
            PlanOp::Gt,
            PlanOp::Field {
                name: "drop".to_owned(),
            },
            PlanOp::Const { value: 0 },
            PlanOp::Gt,
            PlanOp::Or,
        ],
    };
    let plan = CompiledPlan::compile(&spec, &fields).unwrap();
    let (answer, allocations) = test_alloc::measure_current_thread_allocations(|| {
        let mut answer = 0;
        for _ in 0..10_000 {
            answer += plan.evaluate_row(&[0, 6]).unwrap();
        }
        answer
    });
    assert_eq!(answer, 10_000);
    assert_eq!(allocations, test_alloc::AllocationEvents::default());
}
