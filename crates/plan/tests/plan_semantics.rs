use ergodis_plan::scalar::{
    format_plan_expression, parse_plan_expression, CompiledPlan, ExpressionPlanSpec, PlanOp,
    PlanOutput, PlanRole, PlanSpec, MAX_PLAN_OPS, MAX_PLAN_STACK, PLAN_SCHEMA,
};
use serde_json::Value;
use std::collections::BTreeSet;

fn plan(program: Vec<PlanOp>, output: PlanOutput) -> PlanSpec {
    PlanSpec {
        schema: PLAN_SCHEMA.into(),
        name: "semantics".into(),
        role: PlanRole::Diagnostic,
        output,
        scope: None,
        program,
    }
}

// An added operation must also be reviewed here and represented in the oracle
// corpus; the exhaustive match makes silent language growth a compile failure.
fn operation_name(op: &PlanOp) -> &'static str {
    match op {
        PlanOp::Field { .. } => "field",
        PlanOp::Const { .. } => "const",
        PlanOp::Bool { .. } => "bool",
        PlanOp::Add => "add",
        PlanOp::Sub => "sub",
        PlanOp::Mul => "mul",
        PlanOp::Mod => "mod",
        PlanOp::Div => "div",
        PlanOp::Gcd => "gcd",
        PlanOp::GaussianNorm => "gaussian-norm",
        PlanOp::EisensteinNorm => "eisenstein-norm",
        PlanOp::Min => "min",
        PlanOp::Max => "max",
        PlanOp::Eq => "eq",
        PlanOp::Ne => "ne",
        PlanOp::Lt => "lt",
        PlanOp::Le => "le",
        PlanOp::Gt => "gt",
        PlanOp::Ge => "ge",
        PlanOp::And => "and",
        PlanOp::Or => "or",
        PlanOp::Not => "not",
        PlanOp::Abs => "abs",
        PlanOp::PopCount => "pop-count",
        PlanOp::Parity => "parity",
        PlanOp::Legendre { .. } => "legendre",
        PlanOp::Select => "select",
    }
}

#[test]
fn scalar_vm_matches_independent_checked_integer_semantics() {
    let corpus: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/plan_semantics.json")).unwrap();
    let mut covered = BTreeSet::new();
    for case in corpus["cases"].as_array().unwrap() {
        let spec: PlanSpec = serde_json::from_value(case["plan"].clone()).unwrap();
        let fields: Vec<String> = serde_json::from_value(case["fields"].clone()).unwrap();
        let compiled = CompiledPlan::compile(&spec, &fields);
        if !case["compile_admitted"].as_bool().unwrap() {
            assert!(compiled.is_err(), "{}", case["name"]);
            continue;
        }
        let compiled = compiled.unwrap_or_else(|error| panic!("{}: {error}", case["name"]));
        for op in &spec.program {
            covered.insert(operation_name(op));
        }
        for row in case["rows"].as_array().unwrap() {
            let values: Vec<i64> = serde_json::from_value(row["values"].clone()).unwrap();
            let actual = compiled.evaluate_row(&values);
            if let Some(expected) = row["expected"]["value"].as_i64() {
                assert_eq!(actual.unwrap(), expected, "{}", case["name"]);
            } else {
                assert_eq!(row["expected"]["error"], "evaluation");
                assert!(actual.is_err(), "{}", case["name"]);
            }
        }
    }
    assert_eq!(
        covered.len(),
        27,
        "all current PlanOp variants need admitted corpus coverage: {covered:?}"
    );
}

#[test]
fn field_schema_is_validated_before_u16_lowering() {
    let spec = plan(
        vec![PlanOp::Field {
            name: "last".into(),
        }],
        PlanOutput::Score,
    );
    let too_wide: Vec<_> = (0..=u16::MAX).map(|index| format!("f{index}")).collect();
    assert!(CompiledPlan::compile(&spec, &too_wide).is_err());
    assert!(CompiledPlan::compile(&spec, &["last".into(), "last".into()]).is_err());
    assert!(CompiledPlan::compile(&spec, &["".into(), "last".into()]).is_err());
    let mut maximum: Vec<_> = (0..u16::MAX).map(|index| format!("f{index}")).collect();
    *maximum.last_mut().unwrap() = "last".into();
    let compiled = CompiledPlan::compile(&spec, &maximum).unwrap();
    let mut row = vec![0; maximum.len()];
    *row.last_mut().unwrap() = 42;
    assert_eq!(compiled.evaluate_row(&row).unwrap(), 42);
    assert!(compiled.evaluate_row(&row[..row.len() - 1]).is_err());
    let constant = plan(vec![PlanOp::Const { value: 7 }], PlanOutput::Score);
    assert_eq!(
        CompiledPlan::compile(&constant, &[])
            .unwrap()
            .evaluate_row(&[])
            .unwrap(),
        7
    );
}

#[test]
fn compile_rejects_invalid_sorts_scopes_and_resource_shapes() {
    let integer = PlanOp::Const { value: 1 };
    let boolean = PlanOp::Bool { value: true };
    for program in [
        vec![],
        vec![PlanOp::Add],
        vec![integer.clone(), integer.clone()],
        vec![boolean.clone(), integer.clone(), PlanOp::Add],
        vec![boolean.clone(), integer.clone(), PlanOp::Eq],
        vec![integer.clone(), PlanOp::Not],
        vec![
            boolean.clone(),
            integer.clone(),
            boolean.clone(),
            PlanOp::Select,
        ],
        vec![integer.clone(), PlanOp::Legendre { modulus: 2 }],
        vec![integer.clone(), PlanOp::Legendre { modulus: 9 }],
        vec![integer.clone(); MAX_PLAN_STACK + 1],
        vec![integer.clone(); MAX_PLAN_OPS + 1],
    ] {
        assert!(CompiledPlan::compile(&plan(program, PlanOutput::Score), &[]).is_err());
    }
    let mut spec = plan(vec![boolean], PlanOutput::Predicate);
    spec.scope = Some(ergodis_plan::scalar::PlanScope {
        field: "x".into(),
        mask: 0,
    });
    assert!(CompiledPlan::compile(&spec, &["x".into()]).is_err());
    spec.scope.as_mut().unwrap().mask = 1;
    assert!(CompiledPlan::compile(&spec, &[]).is_err());
    spec.scope = None;
    spec.schema = "unknown".into();
    assert!(CompiledPlan::compile(&spec, &[]).is_err());
}

#[test]
fn expression_text_and_json_lowering_preserve_checked_values() {
    let fields = vec!["x".into(), "y".into()];
    for (text, output, expected) in [
        ("mod(x, y) + div(x, y)", PlanOutput::Score, 4),
        ("x < y && !(x == 0)", PlanOutput::Predicate, 1),
        ("select(x < y, abs(x), abs(y))", PlanOutput::Score, 7),
        ("1 + 2 * 3 - 4", PlanOutput::Score, 3),
    ] {
        let expr = parse_plan_expression(text).unwrap();
        let formatted = format_plan_expression(&expr).unwrap();
        for expr in [expr, parse_plan_expression(&formatted).unwrap()] {
            let source = ExpressionPlanSpec {
                schema: PLAN_SCHEMA.into(),
                name: "text".into(),
                role: PlanRole::Diagnostic,
                output,
                scope: None,
                expr,
            };
            let encoded = serde_json::to_string(&source).unwrap();
            let restored: ExpressionPlanSpec = serde_json::from_str(&encoded).unwrap();
            let spec = restored.lower().unwrap();
            assert_eq!(
                CompiledPlan::compile(&spec, &fields)
                    .unwrap()
                    .evaluate_row(&[-7, -3])
                    .unwrap(),
                expected
            );
        }
    }
}
