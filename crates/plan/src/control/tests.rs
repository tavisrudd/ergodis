use super::*;
use crate::multiset::{MultisetBounds, MultisetStatistic};
use crate::scalar::evaluate_plan_cascaded;
use std::thread;
use std::time::Duration;

#[test]
fn request_integer_conversion_preserves_or_refuses_large_values() {
    for value in [0, 1, u64::from(u32::MAX)] {
        assert_eq!(request_usize(value, "row").unwrap() as u64, value);
    }
    for value in [4_294_967_296, 4_294_967_297, u64::MAX] {
        let converted = request_usize(value, "row");
        #[cfg(target_pointer_width = "32")]
        assert!(matches!(converted, Err(ControlError::Invalid(_))));
        #[cfg(target_pointer_width = "64")]
        assert_eq!(converted.unwrap() as u64, value);
    }
}

#[test]
fn refused_requests_leave_solver_scope_and_archive_unchanged() {
    let temporary = tempfile::Builder::new()
        .prefix("ctl-")
        .tempdir_in("/tmp")
        .unwrap();
    let directory = temporary.path();
    let data = directory.join("data.jsonl");
    fs::write(&data, concat!(
        "{\"schema\":\"ergodis-campaign-data-v0\",\"presentation\":\"tiny\",\"problem\":\"fixture\",\"fields\":[\"root_candidate\"],\"rows\":1}\n",
        "{\"id\":1,\"expected\":true,\"values\":[7]}\n"
    )).unwrap();
    let campaign = Campaign::create(
        &data,
        &directory.join("run"),
        Some(directory.join("control.sock")),
        65536,
        65536,
        65536,
    )
    .unwrap();
    let manifest = campaign.manifest().clone();
    let server = thread::spawn(move || campaign.serve().unwrap());
    for _ in 0..100 {
        if manifest.socket.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let refused_pulse = send_request(
        &manifest,
        "pulse",
        json!({"since_epoch":0,"solver":{"root_candidate":1}}),
        65536,
    )
    .unwrap();
    let refused_epoch = send_request(&manifest,"pulse",json!({"since_epoch":1,"solver":{
        "states":1,"duplicates":0,"infeasible":0,"depth":0,"selected_count":0,"unresolved_count":0
    }}),65536).unwrap();
    let solver = json!({
        "states": 1, "duplicates": 0, "infeasible": 0, "depth": 0,
        "selected_count": 0, "unresolved_count": 0, "root_candidate": 1
    });
    let mut invalid_solver = solver.clone();
    invalid_solver["root_sized"] = json!(0);
    let refused_optional = send_request(
        &manifest,
        "pulse",
        json!({"since_epoch": 0, "solver": invalid_solver}),
        65536,
    )
    .unwrap();
    let refused_missing_epoch =
        send_request(&manifest, "pulse", json!({"solver": solver}), 65536).unwrap();
    let plan = PlanSpec {
        schema: PLAN_SCHEMA.into(),
        name: "constant".into(),
        role: PlanRole::Diagnostic,
        output: PlanOutput::Predicate,
        scope: None,
        program: vec![PlanOp::Bool { value: true }],
    };
    let refused_apply =
        send_request(&manifest, "candidate-apply", json!({"plan":plan}), 65536).unwrap();
    let refused_stale_apply = send_request(
        &manifest,
        "candidate-apply",
        json!({"plan": plan, "expect_epoch": 1}),
        65536,
    )
    .unwrap();
    let profile = send_request(
        &manifest,
        "scope-profile",
        json!({"field":"root_candidate"}),
        65536,
    )
    .unwrap();
    let status = send_request(&manifest, "status", json!({}), 65536).unwrap();
    let accepted_pulse = send_request(
        &manifest,
        "pulse",
        json!({"since_epoch": 0, "solver": solver}),
        65536,
    )
    .unwrap();
    let accepted_apply = send_request(
        &manifest,
        "candidate-apply",
        json!({"plan": plan, "expect_epoch": 0}),
        65536,
    )
    .unwrap();
    let accepted_profile = send_request(
        &manifest,
        "scope-profile",
        json!({"field": "root_candidate"}),
        65536,
    )
    .unwrap();
    let accepted_status = send_request(&manifest, "status", json!({}), 65536).unwrap();
    send_request(&manifest, "shutdown", json!({}), 65536).unwrap();
    server.join().unwrap();
    assert!(
        !refused_pulse.ok
            && !refused_epoch.ok
            && !refused_optional.ok
            && !refused_missing_epoch.ok
            && !refused_apply.ok
            && !refused_stale_apply.ok
    );
    assert!(accepted_pulse.ok && accepted_apply.ok);
    assert_eq!(accepted_profile.result["live_observed_mask"], 2);
    assert_eq!(accepted_status.result["solver"]["states"], 1);
    assert_eq!(accepted_status.result["outcome_classes"], 1);
    assert_eq!(
        (
            profile.result["live_observed_mask"].clone(),
            status.result["solver"].clone(),
            status.result["outcome_classes"].clone()
        ),
        (json!(0), json!(null), json!(0)),
        "refused requests must leave live scope, solver status and archive unchanged"
    );
}

fn batch() -> FeatureBatch {
    FeatureBatch {
        presentation: "tiny".into(),
        problem: "fixture".into(),
        fields: vec!["surplus".into(), "drop".into()].into_boxed_slice(),
        generator: None,
        row_ids: vec![7, 8].into_boxed_slice(),
        weights: vec![2, 3].into_boxed_slice(),
        expected: vec![0b11].into_boxed_slice(),
        values: vec![0, 6, 18, 0].into_boxed_slice(),
    }
}

#[test]
fn postfix_plan_finds_no_obstruction_for_disjunctive_descent() {
    let spec = PlanSpec {
        schema: PLAN_SCHEMA.into(),
        name: "support-or-omega".into(),
        role: PlanRole::Diagnostic,
        output: PlanOutput::Predicate,
        scope: None,
        program: vec![
            PlanOp::Field {
                name: "surplus".into(),
            },
            PlanOp::Const { value: 0 },
            PlanOp::Gt,
            PlanOp::Field {
                name: "drop".into(),
            },
            PlanOp::Const { value: 0 },
            PlanOp::Gt,
            PlanOp::Or,
        ],
    };
    let batch = batch();
    let plan = CompiledPlan::compile(&spec, &batch.fields).unwrap();
    let result = evaluate_plan(&batch, &plan).unwrap();
    assert_eq!(result.weighted_correct, 5);
    assert_eq!(result.first_false, None);
}

#[test]
fn synthesized_boolean_tree_compiles_and_matches_training_rows() {
    let batch = FeatureBatch {
        presentation: "tree".into(),
        problem: "threshold".into(),
        fields: vec!["x".into()].into_boxed_slice(),
        generator: None,
        row_ids: vec![0, 1, 2, 3].into_boxed_slice(),
        weights: vec![1; 4].into_boxed_slice(),
        expected: vec![0b1100].into_boxed_slice(),
        values: vec![0, 1, 2, 3].into_boxed_slice(),
    };
    let synthesis = synthesize_decision_tree(&batch, 7, 3, None).unwrap();
    assert!(synthesis.nodes >= 3);
    assert_eq!(synthesis.plan.output, PlanOutput::Predicate);
    let plan = CompiledPlan::compile(&synthesis.plan, &batch.fields).unwrap();
    let result = evaluate_plan(&batch, &plan).unwrap();
    assert_eq!(result.weighted_correct, 4);
    assert_eq!(result.first_mismatch, None);
}

#[test]
fn synthesized_boolean_tree_compiles_over_multiword_truth_table() {
    const ROWS: usize = 4_096;
    let mut expected = vec![0_u64; ROWS.div_ceil(64)];
    let mut values = Vec::with_capacity(ROWS * 3);
    for row in 0..ROWS {
        let a = (row & 1) as i64;
        let b = ((row >> 1) & 1) as i64;
        let c = ((row >> 2) & 1) as i64;
        values.extend_from_slice(&[a, b, c]);
        if (a != 0 || b != 0) && c != 0 {
            expected[row / 64] |= 1_u64 << (row % 64);
        }
    }
    let batch = FeatureBatch {
        presentation: "truth-table".into(),
        problem: "nested-boolean".into(),
        fields: vec!["a".into(), "b".into(), "c".into()].into_boxed_slice(),
        generator: None,
        row_ids: (0..ROWS as u64).collect::<Vec<_>>().into_boxed_slice(),
        weights: vec![1; ROWS].into_boxed_slice(),
        expected: expected.into_boxed_slice(),
        values: values.into_boxed_slice(),
    };
    let synthesis = synthesize_decision_tree(&batch, 9, 3, None).unwrap();
    assert!(synthesis.nodes >= 5);
    assert!(synthesis.depth >= 2);
    assert_eq!(synthesis.plan.output, PlanOutput::Predicate);
    let plan = CompiledPlan::compile(&synthesis.plan, &batch.fields).unwrap();
    let result = evaluate_plan(&batch, &plan).unwrap();
    assert_eq!(result.weighted_correct, ROWS as u64);
    assert_eq!(result.first_mismatch, None);
}

#[test]
fn grouped_compilation_exposes_a_multiset_sum_without_key_leakage() {
    let mut values = Vec::new();
    let mut row_ids = Vec::new();
    let mut expected = 0_u64;
    for (group, contributions, label) in [
        (10_i64, [1_i64; 7], false),
        (20, [2; 7], true),
        (30, [1, 1, 2, 2, 2, 2, 2], true),
    ] {
        for contribution in contributions {
            let row = row_ids.len();
            row_ids.push(row as u64);
            values.extend_from_slice(&[group, contribution]);
            if label {
                expected |= 1_u64 << row;
            }
        }
    }
    let children = FeatureBatch {
        presentation: "residual-children".into(),
        problem: "group-relation".into(),
        fields: vec!["parent".into(), "degree".into()].into_boxed_slice(),
        generator: None,
        row_ids: row_ids.into_boxed_slice(),
        weights: vec![1; 21].into_boxed_slice(),
        expected: vec![expected].into_boxed_slice(),
        values: values.into_boxed_slice(),
    };
    let parents = children
        .aggregate_uniform_groups(
            0,
            &[
                MultisetStatistic::Count,
                MultisetStatistic::Sum { field: 1 },
                MultisetStatistic::Minimum { field: 1 },
            ],
            MultisetBounds {
                max_rows: 64,
                max_groups: 8,
                max_output_cells: 32,
            },
        )
        .unwrap();
    assert_eq!(
        &*parents.fields,
        &["group-count", "group-sum:degree", "group-min:degree"]
    );
    assert_eq!(parents.rows(), 3);
    assert_eq!(parents.row(0), &[7, 7, 1]);
    assert_eq!(parents.row(1), &[7, 14, 2]);
    assert_eq!(parents.row(2), &[7, 12, 1]);
    let (spec, _, _) = learn_decision_tree(&parents, 7, 3, None).unwrap();
    let plan = CompiledPlan::compile(&spec, &parents.fields).unwrap();
    let result = evaluate_plan(&parents, &plan).unwrap();
    assert_eq!(result.weighted_correct, 3);
    assert_eq!(result.first_mismatch, None);
}

#[test]
fn exact_cascade_stops_only_after_beam_entry_is_impossible() {
    let batch = FeatureBatch {
        presentation: "cascade".into(),
        problem: "all-positive".into(),
        fields: vec!["x".into()].into_boxed_slice(),
        generator: None,
        row_ids: (0..128).collect::<Vec<_>>().into_boxed_slice(),
        weights: vec![1; 128].into_boxed_slice(),
        expected: vec![u64::MAX; 2].into_boxed_slice(),
        values: vec![0; 128].into_boxed_slice(),
    };
    let spec = PlanSpec {
        schema: PLAN_SCHEMA.into(),
        name: "always-false".into(),
        role: PlanRole::Diagnostic,
        output: PlanOutput::Predicate,
        scope: None,
        program: vec![PlanOp::Bool { value: false }],
    };
    let plan = CompiledPlan::compile(&spec, &batch.fields).unwrap();
    let gate = |false_positive, maximum_correct| false_positive == 0 && maximum_correct >= 128;
    for _ in 0..10_000 {
        let (evaluation, rows) =
            evaluate_plan_cascaded(&batch.prepare_evaluation(), &plan, Some(&gate)).unwrap();
        assert!(evaluation.is_none());
        assert_eq!(rows, 64);
        let (evaluation, rows) =
            evaluate_plan_cascaded(&batch.prepare_evaluation(), &plan, None).unwrap();
        assert_eq!(rows, 128);
        assert_eq!(evaluation.unwrap().weighted_correct, 0);
    }
}

#[test]
fn language_neutral_binding_fixture_is_exact() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/control_protocol_v0.json"
    ))
    .unwrap();
    let request_json = fixture["request_json"].as_str().unwrap();
    let request: Request = serde_json::from_str(request_json).unwrap();
    assert_eq!(request.schema, SCHEMA);
    assert_eq!(request.request_id, 7);
    assert_eq!(serde_json::to_string(&request).unwrap(), request_json);

    let response_json = fixture["response_json"].as_str().unwrap();
    let response: Response = serde_json::from_str(response_json).unwrap();
    assert_eq!(response.schema, SCHEMA);
    assert_eq!(response.request_id, 7);
    assert_eq!(serde_json::to_string(&response).unwrap(), response_json);
}

#[test]
fn rust_client_request_ids_are_nonzero_and_monotone() {
    let first = next_client_request_id();
    let second = next_client_request_id();
    assert_ne!(first, 0);
    assert!(second > first);
}

#[test]
fn manifested_paths_are_absolute_without_requiring_the_target_to_exist() {
    let relative = Path::new("future-campaign.sock");
    assert_eq!(
        absolute_path(relative).unwrap(),
        std::env::current_dir().unwrap().join(relative)
    );
    let absolute = std::env::temp_dir().join("ergodis-absolute.sock");
    assert_eq!(absolute_path(&absolute).unwrap(), absolute);
}

#[test]
fn random_handshake_material_is_exact_lower_hex() {
    let encoded = random_hex(16).unwrap();
    assert_eq!(encoded.len(), 32);
    assert!(encoded
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
}

#[test]
fn rust_manifest_ingestion_is_bounded_before_json_parsing() {
    let temporary = tempfile::tempdir().unwrap();
    fs::write(
        temporary.path().join("manifest.json"),
        vec![b' '; MAX_FRAME_BYTES + 1],
    )
    .unwrap();
    assert!(matches!(
        read_manifest(temporary.path()),
        Err(ControlError::Invalid(message))
            if message == "manifest exceeds protocol frame bound"
    ));
    fs::write(
        temporary.path().join("manifest.json"),
        serde_json::to_vec(&Manifest {
            schema: "future".into(),
            run_id: "run".into(),
            nonce: "nonce".into(),
            socket: temporary.path().join("campaign.sock"),
            run_dir: temporary.path().to_path_buf(),
            pid: 1,
            code_commit: "test".into(),
            presentation_hash: "hash".into(),
            problem: "fixture".into(),
            feature_generator: None,
        })
        .unwrap(),
    )
    .unwrap();
    assert!(matches!(
        read_manifest(temporary.path()),
        Err(ControlError::Invalid(message)) if message == "unsupported manifest schema"
    ));
}

#[test]
fn evidence_hashing_streams_the_exact_compact_payload() {
    let value = json!({"rows": [1, 2, 3], "status": "finite-certified"});
    let expected = serde_json::to_vec(&value).unwrap();
    let (hash, bytes) = json_hash_and_len(&value).unwrap();
    assert_eq!(bytes, expected.len() as u64);
    assert_eq!(hash, blake3::hash(&expected));

    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("evidence.json");
    write_create_json_compact(&path, &value).unwrap();
    let mut expected_file = expected;
    expected_file.push(b'\n');
    assert_eq!(fs::read(path).unwrap(), expected_file);
}

#[test]
fn expression_plan_lowers_to_the_same_validated_program() {
    let document: PlanDocument = serde_json::from_value(json!({
        "schema": PLAN_SCHEMA,
        "name": "support-or-omega",
        "role": "diagnostic",
        "expr": {
            "op": "or",
            "left": {
                "op": "gt",
                "left": {"op": "field", "name": "surplus"},
                "right": {"op": "const", "value": 0}
            },
            "right": {
                "op": "gt",
                "left": {"op": "field", "name": "drop"},
                "right": {"op": "const", "value": 0}
            }
        }
    }))
    .unwrap();
    let lowered = document.lower().unwrap();
    let batch = batch();
    let plan = CompiledPlan::compile(&lowered, &batch.fields).unwrap();
    let result = evaluate_plan(&batch, &plan).unwrap();
    assert_eq!(result.weighted_correct, 5);
    assert_eq!(result.first_false, None);
    assert_eq!(lowered.program.len(), 7);

    let mut renamed = lowered;
    renamed.name = "same-executable-different-label".into();
    let renamed_plan = CompiledPlan::compile(&renamed, &batch.fields).unwrap();
    assert_eq!(plan.hash, renamed_plan.hash);
}

#[test]
fn malformed_postfix_program_fails_closed() {
    let mut spec = PlanSpec {
        schema: PLAN_SCHEMA.into(),
        name: "bad".into(),
        role: PlanRole::Diagnostic,
        output: PlanOutput::Predicate,
        scope: None,
        program: vec![PlanOp::And],
    };
    assert!(CompiledPlan::compile(&spec, &batch().fields).is_err());
    spec.program = vec![PlanOp::Const { value: 1 }, PlanOp::Const { value: 2 }];
    assert!(CompiledPlan::compile(&spec, &batch().fields).is_err());
    spec.program = vec![PlanOp::Const { value: 1 }, PlanOp::Not];
    assert!(CompiledPlan::compile(&spec, &batch().fields).is_err());
    spec.program = vec![PlanOp::Const { value: 1 }];
    assert!(CompiledPlan::compile(&spec, &batch().fields).is_err());
}

#[test]
fn compiled_scope_mask_skips_vm_outside_selected_contexts() {
    let fields = vec!["root_candidate".into(), "score".into()];
    let scoped = PlanSpec {
        schema: PLAN_SCHEMA.into(),
        name: "root-six".into(),
        role: PlanRole::Ordering,
        output: PlanOutput::Score,
        scope: Some(PlanScope {
            field: "root_candidate".into(),
            mask: 1 << 6,
        }),
        program: vec![PlanOp::Field {
            name: "score".into(),
        }],
    };
    let plan = CompiledPlan::compile(&scoped, &fields).unwrap();
    assert_eq!(plan.evaluate_row(&[6, 17]).unwrap(), 17);
    assert_eq!(plan.evaluate_row(&[5, 17]).unwrap(), 0);
    assert!(plan.applies(&[6, 17]));
    assert!(!plan.applies(&[5, 17]));

    let mut unscoped = scoped;
    unscoped.scope = None;
    let unscoped = CompiledPlan::compile(&unscoped, &fields).unwrap();
    assert_ne!(plan.hash, unscoped.hash);
}

#[test]
fn scope_profile_combines_frozen_and_live_strata() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("data.jsonl");
    fs::write(
        &data,
        concat!(
            "{\"schema\":\"ergodis-campaign-data-v0\",\"presentation\":\"roots\",\"problem\":\"fixture\",\"fields\":[\"root_orbit\"],\"rows\":2}\n",
            "{\"id\":1,\"expected\":true,\"values\":[0]}\n",
            "{\"id\":2,\"expected\":false,\"values\":[6]}\n"
        ),
    )
    .unwrap();
    let mut campaign = Campaign::create(
        &data,
        &temporary.path().join("run"),
        Some(temporary.path().join("control.sock")),
        4096,
        4096,
        4096,
    )
    .unwrap();
    let frozen = campaign
        .scope_profile(&json!({"field": "root_orbit"}))
        .unwrap();
    assert_eq!(frozen["observed_mask"], 65);
    assert_eq!(frozen["live_observed_mask"], 0);

    campaign
        .pulse(&json!({
            "since_epoch": 0,
            "solver": {
                "states": 10,
                "duplicates": 2,
                "infeasible": 3,
                "depth": 4,
                "selected_count": 5,
                "unresolved_count": 6,
                "root_candidate": 26,
                "root_orbit": 11
            }
        }))
        .unwrap();
    let combined = campaign
        .scope_profile(&json!({"field": "root_orbit"}))
        .unwrap();
    assert_eq!(combined["batch_observed_mask"], 65);
    assert_eq!(combined["live_observed_mask"], 1_u64 << 11);
    assert_eq!(combined["observed_mask"], 65 | (1_u64 << 11));
}

#[test]
fn group_compile_streams_a_reusable_parent_campaign() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("data.jsonl");
    let children = FeatureBatch {
        presentation: "children".into(),
        problem: "fixture".into(),
        fields: vec!["parent".into(), "value".into()].into_boxed_slice(),
        generator: None,
        row_ids: vec![0, 1, 2, 3].into_boxed_slice(),
        weights: vec![1; 4].into_boxed_slice(),
        expected: vec![0b1100].into_boxed_slice(),
        values: vec![4, 2, 4, 3, 9, 5, 9, 7].into_boxed_slice(),
    };
    children.write_jsonl(File::create(&data).unwrap()).unwrap();
    let run = temporary.path().join("run");
    let mut campaign = Campaign::create(
        &data,
        &run,
        Some(temporary.path().join("control.sock")),
        4096,
        4096,
        4096,
    )
    .unwrap();
    let result = campaign
        .group_compile(&json!({
            "group_by": "parent",
            "sum": ["value"],
            "minimum": ["value"],
            "evidence_name": "parents",
        }))
        .unwrap();
    assert_eq!(result["child_rows"], 4);
    assert_eq!(result["groups"], 2);
    let grouped =
        FeatureBatch::read_jsonl(&run.join(result["path"].as_str().unwrap()), 8, 32).unwrap();
    assert_eq!(
        &*grouped.fields,
        &["group-count", "group-sum:value", "group-min:value"]
    );
    assert_eq!(grouped.row(0), &[2, 5, 2]);
    assert_eq!(grouped.row(1), &[2, 12, 5]);
    assert!(!grouped.expected(0));
    assert!(grouped.expected(1));
}

#[test]
fn candidate_batch_streams_exact_results_to_campaign_evidence() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("data.jsonl");
    fs::write(
        &data,
        concat!(
            "{\"schema\":\"ergodis-campaign-data-v0\",\"presentation\":\"batch\",\"problem\":\"fixture\",\"fields\":[\"x\"],\"rows\":2}\n",
            "{\"id\":1,\"expected\":false,\"values\":[0]}\n",
            "{\"id\":2,\"expected\":true,\"values\":[1]}\n"
        ),
    )
    .unwrap();
    let mut campaign = Campaign::create(
        &data,
        &temporary.path().join("run"),
        Some(temporary.path().join("control.sock")),
        4096,
        4096,
        4096,
    )
    .unwrap();
    let plans = [false, true]
        .into_iter()
        .enumerate()
        .map(|(index, value)| {
            json!({
                "schema": PLAN_SCHEMA,
                "name": format!("constant-{index}"),
                "role": "diagnostic",
                "output": "predicate",
                "program": [{"op": "bool", "value": value}],
            })
        })
        .collect::<Vec<_>>();
    let result = campaign
        .candidate_batch(&json!({
            "plans": plans,
            "evidence_name": "batch-control",
            "retain": 2,
        }))
        .unwrap();
    assert_eq!(result["tested"], 2);
    assert_eq!(result["truncated"], false);
    let evidence = fs::read_to_string(
        campaign
            .manifest
            .run_dir
            .join("evidence/batch-control.jsonl"),
    )
    .unwrap();
    assert_eq!(evidence.lines().count(), 2);
}

#[test]
fn daemon_evolution_runs_off_thread_and_streams_trials() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("data.jsonl");
    fs::write(
        &data,
        concat!(
            "{\"schema\":\"ergodis-campaign-data-v0\",\"presentation\":\"evolve\",\"problem\":\"threshold\",\"fields\":[\"x\",\"root\"],\"rows\":4}\n",
            "{\"id\":0,\"expected\":false,\"values\":[0,1]}\n",
            "{\"id\":1,\"expected\":false,\"values\":[99,1]}\n",
            "{\"id\":2,\"expected\":true,\"values\":[100,2]}\n",
            "{\"id\":3,\"expected\":true,\"values\":[101,2]}\n"
        ),
    )
    .unwrap();
    let mut campaign = Campaign::create(
        &data,
        &temporary.path().join("run"),
        Some(temporary.path().join("control.sock")),
        16_384,
        8_192,
        16_384,
    )
    .unwrap();
    assert!(campaign
        .evolution_start(&json!({"seeds": {}}))
        .unwrap_err()
        .to_string()
        .contains("seeds must be an array"));
    assert!(campaign
        .evolution_start(&json!({"resume_evidence": "archive.jsonl"}))
        .unwrap_err()
        .to_string()
        .contains("resume_evidence must be an array"));
    assert!(campaign
        .evolution_start(&json!({"seeds": [], "target_field": "missing"}))
        .unwrap_err()
        .to_string()
        .contains("target_field \"missing\" is unknown"));
    assert!(campaign
        .evolution_start(&json!({"seeds": [], "target_field": 0}))
        .unwrap_err()
        .to_string()
        .contains("target_field must be a string"));
    assert!(campaign
        .evolution_start(&json!({"seeds": [], "target_fields": "x"}))
        .unwrap_err()
        .to_string()
        .contains("target_fields must be an array"));
    assert!(campaign
        .evolution_start(&json!({"seeds": [], "target_fields": ["x", "x"]}))
        .unwrap_err()
        .to_string()
        .contains("target fields must be distinct"));
    assert!(campaign
        .evolution_start(&json!({"seeds": [], "target_fields": ["x", 1]}))
        .unwrap_err()
        .to_string()
        .contains("target_fields must contain strings"));
    assert!(campaign
        .evolution_start(&json!({
            "seeds": [],
            "target_fields": ["a", "b", "c", "d", "e"]
        }))
        .unwrap_err()
        .to_string()
        .contains("at most 4 target fields"));
    assert!(campaign
        .evolution_start(&json!({"seeds": [], "target_profile": {"unexpected": true}}))
        .unwrap_err()
        .to_string()
        .contains("target_profile is invalid"));
    let isolated = Campaign::create(
        &data,
        &temporary.path().join("isolated-run"),
        Some(temporary.path().join("isolated.sock")),
        16_384,
        8_192,
        16_384,
    )
    .unwrap();
    assert_eq!(
        isolated.target_profile_status().unwrap()["configured"],
        false
    );
    assert_eq!(
        campaign
            .target_profile_reset(&json!({"fields": ["x", "root"]}))
            .unwrap()["nodes"],
        0
    );
    assert!(campaign
        .target_profile_observe(&json!({
            "values": [99, 1], "mass": 1, "unit_cost": 4,
            "strategy": 1
        }))
        .unwrap_err()
        .to_string()
        .contains("strategy must be a string"));
    assert!(campaign
        .target_profile_observe(&json!({
            "values": [99, 1], "mass": 1, "unit_cost": 4,
            "strategy": "unknown"
        }))
        .unwrap_err()
        .to_string()
        .contains("balanced, numeric, or structural"));
    assert!(campaign
        .target_profile_observe(&json!({
            "values": [98, 1], "mass": 1, "unit_cost": 4
        }))
        .unwrap_err()
        .to_string()
        .contains("absent from the frozen batch"));
    assert!(campaign
        .target_profile_observe(&json!({
            "values": [99, 1], "mass": 1, "unit_cost": 4
        }))
        .unwrap()["changed"]
        .as_bool()
        .unwrap());
    assert!(!campaign
        .target_profile_observe(&json!({
            "values": [99, 1], "mass": 1, "unit_cost": 4
        }))
        .unwrap()["changed"]
        .as_bool()
        .unwrap());
    campaign
        .target_profile_observe(&json!({
            "values": [0, 1], "mass": 10, "unit_cost": 2
        }))
        .unwrap();
    campaign
        .target_profile_edge(&json!({
            "from": [99, 1], "to": [0, 1], "kind": "continuation"
        }))
        .unwrap();
    assert_eq!(campaign.target_profile_status().unwrap()["edges"], 1);
    let seed = json!({
        "schema": PLAN_SCHEMA,
        "name": "threshold",
        "role": "diagnostic",
        "output": "predicate",
        "program": [
            {"op": "field", "name": "x"},
            {"op": "const", "value": 0},
            {"op": "gt"}
        ],
    });
    let second_seed = json!({
        "schema": PLAN_SCHEMA,
        "name": "reverse-threshold",
        "role": "diagnostic",
        "output": "predicate",
        "program": [
            {"op": "field", "name": "x"},
            {"op": "const", "value": 101},
            {"op": "lt"}
        ],
    });
    let started = campaign
        .evolution_start(&json!({
            "seeds": [seed, second_seed],
            "evidence_name": "evolution-control",
            "generations": 4,
            "beam": 2,
            "max_candidates": 4,
            "target_fields": ["x", "root"],
            "target_profile": "current",
        }))
        .unwrap();
    assert_eq!(started["state"], "running");
    assert!(started["target_field"].is_null());
    assert_eq!(started["target_fields"], json!(["x", "root"]));
    let completed = loop {
        let status = campaign.evolution_status().unwrap();
        if status["state"] != "running" {
            break status;
        }
        thread::yield_now();
    };
    assert_eq!(completed["state"], "complete", "{completed}");
    assert!(completed["summary"]["tested"].as_u64().unwrap() >= 2);
    assert!(completed["summary"]["perfect"].as_u64().unwrap() >= 1);
    assert_eq!(
        completed["summary"]["operator_scorecards"]["counterexample-threshold"]["trials"],
        2
    );
    assert_eq!(
        completed["summary"]["operator_scorecards"]["counterexample-threshold"]["improved"],
        2
    );
    assert_eq!(
        completed["summary"]["operator_scorecards"]["counterexample-threshold"]
            ["compared_to_parent"],
        2
    );
    assert_eq!(
        completed["summary"]["operator_scorecards"]["counterexample-threshold"]["perfect"],
        1
    );
    assert_eq!(
        completed["summary"]["operator_scorecards"]["counterexample-threshold"]["semantic_op_rows"],
        24
    );
    assert_eq!(
        completed["summary"]["operator_scorecards"]["counterexample-threshold"]
            ["best_correct_gain"],
        1
    );
    assert_eq!(
        completed["summary"]["operator_scorecards"]["counterexample-threshold"]
            ["best_correct_gain_per_cost_numerator"],
        1
    );
    assert_eq!(
        completed["summary"]["operator_scorecards"]["counterexample-threshold"]
            ["best_correct_gain_per_cost_denominator"],
        12
    );
    assert_eq!(
        completed["summary"]["operator_scorecards"]["seed"]["compared_to_parent"],
        0
    );
    assert_eq!(completed["summary"]["selection_exploration_slots"], 2);
    assert_eq!(completed["summary"]["selection_guided_slots"], 0);
    assert_eq!(completed["summary"]["selection_balanced_slots"], 0);
    assert!(completed["summary"]["target_field"].is_null());
    assert_eq!(completed["summary"]["target_fields"], json!(["x", "root"]));
    assert_eq!(completed["summary"]["target_selection_overflow"], 0);
    assert_eq!(completed["summary"]["target_profile"]["nodes"], 2);
    assert_eq!(completed["summary"]["target_profile"]["edges"], 1);
    assert_eq!(
        completed["summary"]["target_profile"]["hash"]
            .as_str()
            .map(str::len),
        Some(64)
    );
    assert_eq!(completed["summary"]["target_selection_slots"], json!({}));
    assert!(completed["summary"]["target_selection_classes"]
        .as_array()
        .is_some_and(|classes| !classes.is_empty()));
    assert_eq!(
        completed["summary"]["semantic_niche_slots"]
            .as_u64()
            .unwrap()
            + completed["summary"]["global_elite_slots"].as_u64().unwrap(),
        2
    );
    assert_eq!(completed["summary"]["retained_elite_slots"], 0);
    let relative = completed["path"].as_str().unwrap();
    let evidence = fs::read_to_string(campaign.manifest.run_dir.join(relative)).unwrap();
    assert_eq!(evidence.lines().count(), 6);
    let records = evidence
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(records[0]["schema"], "ergodis-evolution-evidence-v0");
    assert_eq!(records[0]["problem"], "threshold");
    assert_eq!(records[1]["operator"], "seed");
    assert_eq!(records[1]["semantic_niche"]["operator"], "seed");
    assert_eq!(records[1]["semantic_niche"]["failure"], "false-positive");
    assert_eq!(records[0]["target_fields"], json!(["x", "root"]));
    assert_eq!(
        records[0]["target_profile_hash"],
        completed["summary"]["target_profile"]["hash"]
    );
    assert_eq!(
        records[0]["target_profile"]["nodes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(records[1]["target_values"], json!([99, 1]));
    assert!(records[1]["parent_hash"].is_null());
    assert_eq!(records[1]["failure_shape"]["kind"], "false-positive");
    assert_eq!(records[1]["failure_shape"]["first_mismatch_id"], 1);
    assert_eq!(records[1]["failure_shape"]["probes"][0]["field"], "x");
    assert_eq!(records[1]["failure_shape"]["probes"][0]["value"], 99);
    assert_eq!(records[2]["operator"], "seed");
    let seed_hashes = [&records[1]["hash"], &records[2]["hash"]]
        .into_iter()
        .map(|value| value.as_str().unwrap())
        .collect::<BTreeSet<_>>();
    let parent_hashes = records[3..5]
        .iter()
        .map(|record| record["parent_hash"].as_str().unwrap())
        .collect::<BTreeSet<_>>();
    assert_eq!(parent_hashes, seed_hashes);
    assert!(records[3..5]
        .iter()
        .all(|record| record["impact"]["improved"] == true));
    assert!(records[3..5]
        .iter()
        .all(|record| record["cost"]["semantic_op_rows"] == 12));
    assert!(records
        .iter()
        .skip(3)
        .any(|record| record["operator"] == "counterexample-threshold"));
    assert!(records
        .iter()
        .skip(3)
        .all(|record| record["operator"] != "seed"));
    assert_eq!(records[5]["type"], "summary");
    assert_eq!(records[5]["summary"]["target_fields"], json!(["x", "root"]));
    assert_eq!(records[5]["summary"]["bytes"], evidence.len() as u64);
    assert_eq!(
        records[5]["summary"]["bytes"],
        completed["summary"]["bytes"]
    );
    assert_eq!(
        records[5]["summary"]["operator_scorecards"],
        completed["summary"]["operator_scorecards"]
    );

    let rejected = campaign
        .evolution_start(&json!({
            "seeds": [records[1]["plan"].clone()],
            "evidence_name": "too-small",
            "generations": 1,
            "beam": 1,
            "max_candidates": 1,
            "max_evidence_bytes": 1024,
        }))
        .unwrap();
    let rejected_path = campaign
        .manifest
        .run_dir
        .join(rejected["path"].as_str().unwrap());
    let rejected = loop {
        let status = campaign.evolution_status().unwrap();
        if status["state"] != "running" {
            break status;
        }
        thread::yield_now();
    };
    assert_eq!(rejected["state"], "failed");
    assert!(rejected["error"]
        .as_str()
        .unwrap()
        .contains("summary reserve"));
    assert_eq!(fs::metadata(rejected_path).unwrap().len(), 0);
}

#[test]
fn daemon_evolution_replays_compatible_cross_campaign_seeds() {
    let temporary = tempfile::tempdir().unwrap();
    let digest = "0".repeat(64);
    let first_data = temporary.path().join("first.jsonl");
    let second_data = temporary.path().join("second.jsonl");
    fs::write(
        &first_data,
        format!(
            "{{\"schema\":\"ergodis-campaign-data-v0\",\"presentation\":\"train\",\"problem\":\"threshold\",\"fields\":[\"x\"],\"rows\":2,\"generator\":{{\"name\":\"fixture\",\"version\":\"1\",\"digest\":\"{digest}\"}}}}\n{{\"id\":0,\"expected\":false,\"values\":[0]}}\n{{\"id\":1,\"expected\":true,\"values\":[2]}}\n"
        ),
    )
    .unwrap();
    fs::write(
        &second_data,
        format!(
            "{{\"schema\":\"ergodis-campaign-data-v0\",\"presentation\":\"holdout\",\"problem\":\"threshold\",\"fields\":[\"x\"],\"rows\":2,\"generator\":{{\"name\":\"fixture\",\"version\":\"1\",\"digest\":\"{digest}\"}}}}\n{{\"id\":2,\"expected\":true,\"values\":[3]}}\n{{\"id\":3,\"expected\":false,\"values\":[1]}}\n"
        ),
    )
    .unwrap();

    let mut first = Campaign::create(
        &first_data,
        &temporary.path().join("first-run"),
        Some(temporary.path().join("first.sock")),
        16_384,
        8_192,
        16_384,
    )
    .unwrap();
    let seed = json!({
        "schema": PLAN_SCHEMA,
        "name": "threshold",
        "role": "diagnostic",
        "output": "predicate",
        "program": [
            {"op": "field", "name": "x"},
            {"op": "const", "value": 1},
            {"op": "gt"}
        ],
    });
    let started = first
        .evolution_start(&json!({
            "seeds": [seed],
            "evidence_name": "train",
            "generations": 1,
            "beam": 1,
            "max_candidates": 1,
        }))
        .unwrap();
    let first_evidence = first
        .manifest
        .run_dir
        .join(started["path"].as_str().unwrap());
    while first.evolution_status().unwrap()["state"] == "running" {
        thread::yield_now();
    }

    let mut second = Campaign::create(
        &second_data,
        &temporary.path().join("second-run"),
        Some(temporary.path().join("second.sock")),
        16_384,
        8_192,
        16_384,
    )
    .unwrap();
    let started = second
        .evolution_start(&json!({
            "resume_evidence": [first_evidence.clone(), first_evidence.clone()],
            "evidence_name": "holdout",
            "generations": 1,
            "beam": 1,
            "max_candidates": 1,
        }))
        .unwrap();
    assert_eq!(started["direct_seeds"], 0);
    assert_eq!(started["replayed_seeds"], 1);
    let completed = loop {
        let status = second.evolution_status().unwrap();
        if status["state"] != "running" {
            break status;
        }
        thread::yield_now();
    };
    assert_eq!(completed["state"], "complete");
    let evidence = fs::read_to_string(
        second
            .manifest
            .run_dir
            .join(completed["path"].as_str().unwrap()),
    )
    .unwrap();
    let records = evidence
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(records[0]["presentation"], "holdout");
    assert_eq!(records[0]["code_commit"], second.manifest.code_commit);
    assert_eq!(records[1]["operator"], "replay");
    assert!(records[1]["parent_hash"].is_null());
    let source = fs::read_to_string(&first_evidence).unwrap();
    let mut source_records = source
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(records[1]["source_hash"], source_records[1]["hash"]);
    assert_eq!(
        records[1]["source_evidence"].as_str(),
        first_evidence.to_str()
    );

    let tampered_evidence = temporary.path().join("tampered-evidence.jsonl");
    source_records[1]["hash"] = Value::String("f".repeat(64));
    let mut tampered = source_records
        .iter()
        .map(serde_json::to_string)
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
        .join("\n");
    tampered.push('\n');
    fs::write(&tampered_evidence, tampered).unwrap();
    let error = second
        .evolution_start(&json!({
            "resume_evidence": [tampered_evidence],
            "evidence_name": "tampered",
            "generations": 1,
            "beam": 1,
            "max_candidates": 1,
        }))
        .unwrap_err();
    assert!(error.to_string().contains("hash does not match"));

    let incompatible_data = temporary.path().join("incompatible.jsonl");
    fs::write(
        &incompatible_data,
        format!(
            "{{\"schema\":\"ergodis-campaign-data-v0\",\"presentation\":\"other\",\"problem\":\"threshold\",\"fields\":[\"x\"],\"rows\":1,\"generator\":{{\"name\":\"fixture\",\"version\":\"1\",\"digest\":\"{}\"}}}}\n{{\"id\":4,\"expected\":true,\"values\":[4]}}\n",
            "1".repeat(64)
        ),
    )
    .unwrap();
    let mut incompatible = Campaign::create(
        &incompatible_data,
        &temporary.path().join("incompatible-run"),
        Some(temporary.path().join("incompatible.sock")),
        16_384,
        8_192,
        16_384,
    )
    .unwrap();
    let error = incompatible
        .evolution_start(&json!({
            "resume_evidence": [first_evidence],
            "evidence_name": "incompatible",
            "generations": 1,
            "beam": 1,
            "max_candidates": 1,
        }))
        .unwrap_err();
    assert!(error.to_string().contains("incompatible"));
}

#[test]
fn daemon_evolution_cascade_avoids_full_rows_for_dominated_candidates() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("data.jsonl");
    let batch = FeatureBatch {
        presentation: "cascade".into(),
        problem: "all-positive".into(),
        fields: vec!["x".into()].into_boxed_slice(),
        generator: None,
        row_ids: (0..128).collect::<Vec<_>>().into_boxed_slice(),
        weights: vec![1; 128].into_boxed_slice(),
        expected: vec![u64::MAX; 2].into_boxed_slice(),
        values: vec![0; 128].into_boxed_slice(),
    };
    batch.write_jsonl(File::create(&data).unwrap()).unwrap();
    let mut campaign = Campaign::create(
        &data,
        &temporary.path().join("run"),
        Some(temporary.path().join("control.sock")),
        16_384,
        8_192,
        64 * 1024,
    )
    .unwrap();
    let seed = json!({
        "schema": PLAN_SCHEMA,
        "name": "threshold",
        "role": "diagnostic",
        "output": "predicate",
        "program": [
            {"op": "field", "name": "x"},
            {"op": "const", "value": 0},
            {"op": "gt"}
        ],
    });
    campaign
        .evolution_start(&json!({
            "seeds": [seed],
            "evidence_name": "cascade-control",
            "generations": 2,
            "beam": 1,
            "max_candidates": 16,
        }))
        .unwrap();
    let completed = loop {
        let status = campaign.evolution_status().unwrap();
        if status["state"] != "running" {
            break status;
        }
        thread::yield_now();
    };
    let summary = &completed["summary"];
    let tested = summary["tested"].as_u64().unwrap();
    let rows = summary["rows_evaluated"].as_u64().unwrap();
    assert!(summary["cascade_rejections"].as_u64().unwrap() > 0);
    assert!(rows < tested * 128);
    assert!(summary["perfect"].as_u64().unwrap() > 0);
}

#[test]
fn simultaneous_campaigns_reject_cross_run_control() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("data.jsonl");
    fs::write(
        &data,
        concat!(
            "{\"schema\":\"ergodis-campaign-data-v0\",\"presentation\":\"tiny\",\"problem\":\"fixture\",\"fields\":[\"x\"],\"rows\":1}\n",
            "{\"id\":1,\"expected\":true,\"values\":[1]}\n"
        ),
    )
    .unwrap();
    let campaign_a = Campaign::create(
        &data,
        &temporary.path().join("run-a"),
        Some(temporary.path().join("a.sock")),
        4096,
        4096,
        4096,
    )
    .unwrap();
    let campaign_b = Campaign::create(
        &data,
        &temporary.path().join("run-b"),
        Some(temporary.path().join("b.sock")),
        4096,
        4096,
        4096,
    )
    .unwrap();
    let manifest_a = campaign_a.manifest().clone();
    let manifest_b = campaign_b.manifest().clone();
    let thread_a = thread::spawn(move || campaign_a.serve().unwrap());
    let thread_b = thread::spawn(move || campaign_b.serve().unwrap());
    for _ in 0..100 {
        if manifest_a.socket.exists() && manifest_b.socket.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert!(manifest_a.socket.exists() && manifest_b.socket.exists());

    let mut crossed = manifest_a.clone();
    crossed.socket = manifest_b.socket.clone();
    assert!(send_request(&crossed, "status", json!({}), 4096).is_err());
    let status_b = send_request(&manifest_b, "status", json!({}), 4096).unwrap();
    assert!(status_b.ok);
    assert_eq!(status_b.epoch, 0);

    send_request(&manifest_a, "shutdown", json!({}), 4096).unwrap();
    send_request(&manifest_b, "shutdown", json!({}), 4096).unwrap();
    thread_a.join().unwrap();
    thread_b.join().unwrap();
}

#[test]
fn proposal_lifecycle_round_trips_over_the_campaign_socket() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("data.jsonl");
    fs::write(
        &data,
        concat!(
            "{\"schema\":\"ergodis-campaign-data-v0\",\"presentation\":\"tiny\",\"problem\":\"fixture\",\"fields\":[\"x\"],\"rows\":1}\n",
            "{\"id\":1,\"expected\":true,\"values\":[1]}\n"
        ),
    )
    .unwrap();
    let campaign = Campaign::create(
        &data,
        &temporary.path().join("run"),
        Some(temporary.path().join("campaign.sock")),
        4096,
        16 * 1024,
        4096,
    )
    .unwrap();
    let manifest = campaign.manifest().clone();
    let server = thread::spawn(move || campaign.serve().unwrap());
    for _ in 0..100 {
        if manifest.socket.exists() {
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert!(manifest.socket.exists());

    let opened = send_request(
        &manifest,
        "proposal-session-open",
        json!({
            "allowed_roles": ProposalRole::Heuristic.mask(),
            "ttl_ms": 60_000,
            "maximum_queries": 4,
            "maximum_outstanding": 2,
            "maximum_revisions": 2,
            "maximum_work_units": 40,
            "maximum_return_bytes": 400,
        }),
        16 * 1024,
    )
    .unwrap();
    assert!(opened.ok);
    let session_id = opened.result["session_id"].as_str().unwrap();
    let request_schema = opened.result["request_schemas"][0]["id"].as_str().unwrap();
    let request_upload = manifest
        .run_dir
        .join(opened.result["request_upload_directory"].as_str().unwrap())
        .join("0000000000000001.upload");
    let mut request_output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(request_upload)
        .unwrap();
    request_output.write_all(b"payload").unwrap();
    request_output.sync_all().unwrap();
    let submitted = send_request(
        &manifest,
        "proposal-submit",
        json!({
            "session_id": session_id,
            "request_id": 1,
            "canonical_payload_blake3": blake3::hash(b"payload").to_hex().to_string(),
            "request_bytes": 7,
            "request_schema": request_schema,
            "proposer_id": 3,
            "role": "heuristic",
            "cost_units": 5,
            "maximum_return_bytes": 50,
            "queue_timeout_ms": 1_000,
            "execution_timeout_ms": 2_000,
            "admission_timeout_ms": 3_000,
            "retention_timeout_ms": 4_000,
        }),
        16 * 1024,
    )
    .unwrap();
    assert!(submitted.ok);
    let ticket_key = submitted.result["ticket_key"].as_str().unwrap();
    let claimed = send_request(
        &manifest,
        "proposal-worker-claim",
        json!({"session_id": session_id, "ticket_key": ticket_key}),
        16 * 1024,
    )
    .unwrap();
    assert!(claimed.ok);
    assert_eq!(claimed.result["claim"]["kind"], "started");
    assert_eq!(claimed.result["request_artifact"]["bytes"], 7);
    assert_eq!(claimed.result["request_schema"]["id"], request_schema);
    let upload = manifest
        .run_dir
        .join(claimed.result["upload_relative_path"].as_str().unwrap());
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(upload)
        .unwrap();
    output.write_all(b"result").unwrap();
    output.sync_all().unwrap();
    let completed = send_request(
        &manifest,
        "proposal-worker-complete",
        json!({
            "session_id": session_id,
            "ticket_key": ticket_key,
            "attempt": 0,
        }),
        16 * 1024,
    )
    .unwrap();
    assert!(completed.ok);
    assert_eq!(completed.result["usage"]["outstanding"], 0);
    let fetched = send_request(
        &manifest,
        "proposal-result",
        json!({"session_id": session_id, "ticket_key": ticket_key}),
        16 * 1024,
    )
    .unwrap();
    assert!(fetched.ok);
    assert_eq!(fetched.result["ticket"]["status"]["state"], "ready");
    assert_eq!(fetched.result["artifact"]["bytes"], 6);

    send_request(&manifest, "shutdown", json!({}), 4096).unwrap();
    server.join().unwrap();
}

#[test]
fn safe_point_pulse_fetch_and_deactivate_are_epoch_consistent() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("data.jsonl");
    fs::write(
        &data,
        concat!(
            "{\"schema\":\"ergodis-campaign-data-v0\",\"presentation\":\"tiny\",\"problem\":\"fixture\",\"fields\":[\"x\"],\"rows\":1}\n",
            "{\"id\":1,\"expected\":true,\"values\":[1]}\n"
        ),
    )
    .unwrap();
    let mut campaign = Campaign::create(
        &data,
        &temporary.path().join("run"),
        Some(temporary.path().join("campaign.sock")),
        4096,
        4096,
        4096,
    )
    .unwrap();
    let request = |campaign: &Campaign, request_id, op: &str, args| Request {
        schema: SCHEMA.into(),
        request_id,
        run_id: campaign.manifest.run_id.clone(),
        nonce: campaign.manifest.nonce.clone(),
        max_bytes: 4096,
        op: op.into(),
        args,
    };

    let watcher_path = campaign.manifest.run_dir.join("watch-test.sock");
    let watcher = UnixDatagram::bind(&watcher_path).unwrap();
    watcher
        .set_read_timeout(Some(Duration::from_millis(20)))
        .unwrap();
    let (registered, _) = campaign.handle(request(
        &campaign,
        0,
        "watch-register",
        json!({"path": watcher_path}),
    ));
    assert!(registered.ok);
    assert_eq!(registered.result["epoch"], 0);

    let (pulse, _) = campaign.handle(request(&campaign, 1, "pulse", json!({"since_epoch": 0})));
    assert_eq!(pulse.result["changed"], false);

    let spec = PlanSpec {
        schema: PLAN_SCHEMA.into(),
        name: "positive".into(),
        role: PlanRole::Diagnostic,
        output: PlanOutput::Predicate,
        scope: None,
        program: vec![
            PlanOp::Field { name: "x".into() },
            PlanOp::Const { value: 0 },
            PlanOp::Gt,
        ],
    };
    let (applied, _) = campaign.handle(request(
        &campaign,
        2,
        "candidate-apply",
        json!({"plan": spec, "expect_epoch": 0}),
    ));
    assert!(applied.ok);
    assert_eq!(applied.epoch, 1);
    let mut notification = [0_u8; 8];
    assert_eq!(watcher.recv(&mut notification).unwrap(), 8);
    assert_eq!(u64::from_le_bytes(notification), 1);

    let (noop, _) = campaign.handle(request(&campaign, 20, "noop", json!({})));
    assert!(noop.ok);
    assert!(matches!(
        watcher.recv(&mut notification).unwrap_err().kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    ));

    let (capabilities, _) = campaign.handle(request(&campaign, 21, "capabilities", json!({})));
    assert!(capabilities.ok);
    assert_eq!(capabilities.result["schema"], SCHEMA);
    assert_eq!(capabilities.result["max_frame_bytes"], MAX_FRAME_BYTES);
    assert_eq!(
        capabilities.result["socket_io_timeout_ms"],
        SOCKET_IO_TIMEOUT.as_millis() as u64
    );
    assert_eq!(capabilities.result["proof_authority"], false);

    let (pulse, _) = campaign.handle(request(&campaign, 3, "pulse", json!({"since_epoch": 0})));
    assert_eq!(pulse.result["changed"], true);
    assert_eq!(pulse.result["plans"][0]["name"], "positive");

    let (fetched, _) = campaign.handle(request(
        &campaign,
        4,
        "plan-get",
        json!({"plan": "positive", "expect_epoch": 1}),
    ));
    assert!(fetched.ok);
    assert_eq!(
        fetched.result["plan"]["program"].as_array().unwrap().len(),
        3
    );

    let (removed, _) = campaign.handle(request(
        &campaign,
        5,
        "candidate-deactivate",
        json!({"plan": "positive", "expect_epoch": 1}),
    ));
    assert!(removed.ok);
    assert_eq!(removed.epoch, 2);
    assert_eq!(watcher.recv(&mut notification).unwrap(), 8);
    assert_eq!(u64::from_le_bytes(notification), 2);
    let (pulse, _) = campaign.handle(request(&campaign, 6, "pulse", json!({"since_epoch": 1})));
    assert_eq!(pulse.result["changed"], true);
    assert_eq!(pulse.result["plans"].as_array().unwrap().len(), 0);
    let (unregistered, _) = campaign.handle(request(
        &campaign,
        7,
        "watch-unregister",
        json!({"path": watcher_path}),
    ));
    assert_eq!(unregistered.result["removed"], true);
}
