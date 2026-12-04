use ergodis_plan::feature_dag::{FeatureDag, FeatureId};
use ergodis_plan::scalar::{
    feature_term_program, CompiledPlan, PlanOutput, PlanRole, PlanSpec, PLAN_SCHEMA,
};

const FIELDS: [&str; 3] = ["x", "y", "z"];

fn fields() -> Vec<String> {
    FIELDS.into_iter().map(str::to_owned).collect()
}

fn corpus() -> Vec<[i64; 3]> {
    let boundary = [-129_i64, -17, -8, -7, -1, 0, 1, 6, 7, 8, 17, 129];
    let mut rows = Vec::with_capacity(boundary.len().pow(3) + 256);
    for &x in &boundary {
        for &y in &boundary {
            for &z in &boundary {
                rows.push([x, y, z]);
            }
        }
    }
    let mut state = 0x6a09_e667_f3bc_c909_u64;
    for _ in 0..256 {
        let mut row = [0_i64; 3];
        for value in &mut row {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            *value = ((state >> 16) % 8_193) as i64 - 4_096;
        }
        rows.push(row);
    }
    rows
}

fn lowered_plan(dag: &FeatureDag, root: FeatureId, name: &str) -> CompiledPlan {
    let fields = fields()[..dag.input_count()].to_vec();
    CompiledPlan::compile(
        &PlanSpec {
            schema: PLAN_SCHEMA.to_owned(),
            name: name.to_owned(),
            role: PlanRole::Diagnostic,
            output: PlanOutput::Score,
            scope: None,
            program: feature_term_program(dag, root, &fields).unwrap(),
        },
        &fields,
    )
    .unwrap()
}

#[test]
fn lowered_feature_terms_preserve_all_supported_feature_operations() {
    let mut dag = FeatureDag::new(3, 2, 64).unwrap();
    let x = dag.input(0).unwrap();
    let y = dag.input(1).unwrap();
    let z = dag.input(2).unwrap();
    let constant = dag.constant(-11).unwrap();
    let sum = dag.add(x, y).unwrap();
    let difference = dag.sub(x, y).unwrap();
    let product = dag.mul(x, y).unwrap();
    let residue = dag.modulo(difference, 7).unwrap();
    let magnitude = dag.abs(difference).unwrap();
    let gaussian = dag.gaussian_norm(x, y).unwrap();
    let eisenstein = dag.eisenstein_norm(x, y).unwrap();
    let shifted_eisenstein = dag.add(eisenstein, z).unwrap();
    let nested = dag.modulo(shifted_eisenstein, 11).unwrap();
    let roots = [
        ("input", x),
        ("constant", constant),
        ("add", sum),
        ("sub", difference),
        ("mul", product),
        ("mod", residue),
        ("abs", magnitude),
        ("gaussian-norm", gaussian),
        ("eisenstein-norm", eisenstein),
        ("nested", nested),
    ];
    let plans = roots
        .iter()
        .map(|&(name, root)| (root, lowered_plan(&dag, root, name)))
        .collect::<Vec<_>>();
    let mut workspace = dag.workspace();
    for row in corpus() {
        let values = dag.evaluate(&row, &mut workspace).unwrap();
        for &(root, ref plan) in &plans {
            assert_eq!(
                plan.evaluate_row(&row).unwrap(),
                values[root.index()],
                "lowered root {} diverged for row {row:?}",
                root.index(),
            );
        }
    }
}

#[test]
fn lowering_selected_root_does_not_evaluate_unrelated_dag_nodes() {
    let mut dag = FeatureDag::new(2, 1, 8).unwrap();
    let root = dag.input(0).unwrap();
    let maximum = dag.constant(i64::MAX).unwrap();
    let one = dag.input(1).unwrap();
    dag.add(maximum, one).unwrap();

    let plan = lowered_plan(&dag, root, "root-only");
    assert_eq!(plan.evaluate_row(&[-23, 1]).unwrap(), -23);

    let mut workspace = dag.workspace();
    assert!(dag.evaluate(&[-23, 1], &mut workspace).is_err());
}

#[test]
fn lowered_feature_term_preserves_reachable_overflow() {
    let mut dag = FeatureDag::new(1, 1, 8).unwrap();
    let maximum = dag.constant(i64::MAX).unwrap();
    let one = dag.input(0).unwrap();
    let root = dag.add(maximum, one).unwrap();
    let plan = lowered_plan(&dag, root, "reachable-overflow");

    let mut workspace = dag.workspace();
    assert!(dag.evaluate(&[1], &mut workspace).is_err());
    assert!(plan.evaluate_row(&[1]).is_err());
}

#[test]
fn lowering_rejects_shared_dag_expansions_over_the_plan_limit() {
    let mut dag = FeatureDag::new(1, 1, 16).unwrap();
    let mut root = dag.input(0).unwrap();
    for _ in 0..7 {
        root = dag.add(root, root).unwrap();
    }

    assert!(feature_term_program(&dag, root, &fields()[..1]).is_err());
}

#[cfg(feature = "native")]
#[test]
fn control_plane_retains_the_scalar_lowering_surface() {
    let mut dag = FeatureDag::new(1, 1, 4).unwrap();
    let root = dag.input(0).unwrap();
    let fields = fields()[..1].to_vec();
    let program = ergodis_plan::control::feature_term_program(&dag, root, &fields).unwrap();
    let plan = ergodis_plan::control::CompiledPlan::compile(
        &ergodis_plan::control::PlanSpec {
            schema: ergodis_plan::control::PLAN_SCHEMA.to_owned(),
            name: "legacy-reexport".to_owned(),
            role: ergodis_plan::control::PlanRole::Diagnostic,
            output: ergodis_plan::control::PlanOutput::Score,
            scope: None,
            program,
        },
        &fields,
    )
    .unwrap();
    assert_eq!(plan.evaluate_row(&[23]).unwrap(), 23);
}
