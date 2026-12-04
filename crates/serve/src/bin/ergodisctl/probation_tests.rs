use super::*;
use std::io::Cursor;

#[test]
fn proposer_commands_are_typed_by_clap() {
    let cli = Cli::try_parse_from([
        "ergodisctl",
        "--run-dir",
        "/tmp/example",
        "proposal-session-open",
        "--role",
        "heuristic",
        "--role",
        "necessary-reduction",
    ])
    .unwrap();
    let Command::ProposalSessionOpen { role, .. } = cli.command else {
        panic!("wrong command");
    };
    assert_eq!(
        role.into_iter().fold(0_u8, |mask, role| mask | role.mask()),
        CliProposalRole::Heuristic.mask() | CliProposalRole::NecessaryReduction.mask()
    );
    assert!(Cli::try_parse_from([
        "ergodisctl",
        "--run-dir",
        "/tmp/example",
        "proposal-worker-failure",
        "--session",
        "s",
        "--ticket",
        "t",
        "--attempt",
        "0",
        "--failure",
        "not-a-failure",
    ])
    .is_err());
}

#[test]
fn evolution_counts_survive_completion_reaping() {
    let running = json!({"progress": {"tested": 7, "perfect": 1}});
    let complete = json!({"state": "complete", "summary": {"tested": 101, "perfect": 3}});
    assert_eq!(evolution_count(&running, "tested"), 7);
    assert_eq!(evolution_count(&running, "perfect"), 1);
    assert_eq!(evolution_count(&complete, "tested"), 101);
    assert_eq!(evolution_count(&complete, "perfect"), 3);
}

#[test]
fn single_plan_reader_accepts_text_and_json_with_identical_lowering() {
    let directory = tempfile::tempdir().unwrap();
    let text_path = directory.path().join("plan.ergo");
    let json_path = directory.path().join("plan.json");
    std::fs::write(
        &text_path,
        "plan parity { role diagnostic; output predicate; expr debt <= 3; }",
    )
    .unwrap();
    std::fs::write(
        &json_path,
        serde_json::to_vec(&serde_json::json!({
            "schema": ergodis_plan::control::PLAN_SCHEMA,
            "name": "parity",
            "role": "diagnostic",
            "output": "predicate",
            "expr": {
                "op": "le",
                "left": {"op": "field", "name": "debt"},
                "right": {"op": "const", "value": 3}
            }
        }))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(read_plan(&text_path).unwrap()).unwrap(),
        serde_json::to_value(read_plan(&json_path).unwrap()).unwrap()
    );
}

#[test]
fn population_reader_accepts_expression_and_bytecode_documents() {
    let expression = serde_json::json!({
        "schema": ergodis_plan::control::PLAN_SCHEMA,
        "name": "parity",
        "role": "diagnostic",
        "output": "predicate",
        "expr": {
            "op": "le",
            "left": {"op": "field", "name": "debt"},
            "right": {"op": "const", "value": 3}
        }
    });
    let lowered = PlanDocument::Expression(serde_json::from_value(expression.clone()).unwrap())
        .lower()
        .unwrap();
    let bytecode = serde_json::to_string(&lowered).unwrap();
    assert_eq!(
        serde_json::to_value(parse_plan_json_line(&expression.to_string(), 7).unwrap()).unwrap(),
        serde_json::to_value(parse_plan_json_line(&bytecode, 8).unwrap()).unwrap()
    );
}

#[test]
fn group_synthesize_composes_create_only_artifacts_end_to_end() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("data.jsonl");
    std::fs::write(
        &data,
        concat!(
            "{\"schema\":\"ergodis-campaign-data-v0\",\"presentation\":\"groups\",\"problem\":\"fixture\",\"fields\":[\"group\",\"value\"],\"rows\":4}\n",
            "{\"id\":0,\"expected\":false,\"values\":[0,0]}\n",
            "{\"id\":1,\"expected\":false,\"values\":[0,0]}\n",
            "{\"id\":2,\"expected\":true,\"values\":[1,1]}\n",
            "{\"id\":3,\"expected\":true,\"values\":[1,1]}\n"
        ),
    )
    .unwrap();
    let run_dir = temporary.path().join("run");
    let campaign = ergodis_plan::control::Campaign::create(
        &data,
        &run_dir,
        Some(temporary.path().join("control.sock")),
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

    let output = temporary.path().join("plan.json");
    run_group_synthesize(
        &manifest,
        "group",
        true,
        &["value".into()],
        &[],
        &[],
        "parents",
        &output,
        16,
        64,
        7,
        3,
        None,
        None,
        16 * 1024,
    )
    .unwrap();
    assert!(run_dir.join("evidence/parents.data.jsonl").is_file());
    let plan: PlanSpec = serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
    assert_eq!(plan.output, PlanOutput::Predicate);
    assert!(run_group_synthesize(
        &manifest,
        "group",
        true,
        &["value".into()],
        &[],
        &[],
        "must-not-exist",
        &output,
        16,
        64,
        7,
        3,
        None,
        None,
        16 * 1024,
    )
    .is_err());
    assert!(!run_dir.join("evidence/must-not-exist.data.jsonl").exists());

    send_request(&manifest, "shutdown", json!({}), 4096).unwrap();
    server.join().unwrap();
}

#[test]
fn windows_filter_epochs_and_measure_cumulative_rate() {
    let data = concat!(
        "{\"elapsed_ms\":1000,\"applied_epoch\":1,\"solver\":{\"states\":100,\"root_done\":0}}\n",
        "{\"elapsed_ms\":2000,\"applied_epoch\":1,\"solver\":{\"states\":300,\"root_done\":1}}\n",
        "{\"elapsed_ms\":3000,\"applied_epoch\":2,\"solver\":{\"states\":350,\"root_done\":1}}\n",
        "{\"elapsed_ms\":4000,\"applied_epoch\":2,\"solver\":{\"states\":750,\"root_done\":3}}\n",
    );
    let mut reader = Cursor::new(data.as_bytes());
    let mut fragment = String::new();
    let deadline = Instant::now() + Duration::from_secs(1);
    let active = collect_progress_window(&mut reader, &mut fragment, 1, 2, deadline).unwrap();
    let inactive = collect_progress_window(&mut reader, &mut fragment, 2, 2, deadline).unwrap();
    assert_eq!(
        progress_rate(&active, |sample| sample.solver.states).unwrap(),
        200.0
    );
    assert_eq!(
        progress_rate(&inactive, |sample| sample.solver.states).unwrap(),
        400.0
    );
    assert_eq!(
        progress_rate(&inactive, |sample| sample.solver.root_done).unwrap(),
        2.0
    );
    assert_eq!(progress_stratum(&active), progress_stratum(&inactive));
}

#[test]
fn stratum_rejects_windows_that_cross_roots() {
    let records = [
        ProgressRecord {
            elapsed_ms: 1_000,
            applied_epoch: 1,
            solver: ProgressSolver {
                states: 100,
                root_done: 0,
                root_candidate: 3,
                root_initial_unresolved: 7,
                root_initial_packing: 2,
                root_initial_branches: 4,
            },
        },
        ProgressRecord {
            elapsed_ms: 2_000,
            applied_epoch: 1,
            solver: ProgressSolver {
                states: 200,
                root_done: 1,
                root_candidate: 4,
                root_initial_unresolved: 7,
                root_initial_packing: 2,
                root_initial_branches: 4,
            },
        },
    ];
    assert_eq!(progress_stratum(&records), None);
}

#[test]
fn evolution_generates_singleton_and_label_aligned_scopes_first() {
    let parent = PlanSpec {
        schema: ergodis_plan::control::PLAN_SCHEMA.into(),
        name: "seed".into(),
        role: PlanRole::Diagnostic,
        output: PlanOutput::Predicate,
        scope: None,
        program: vec![PlanOp::Const { value: 1 }],
    };
    let profile = ScopeMutationProfile {
        field: "root_orbit".into(),
        observed_mask: 0b1011,
        positive_majority_mask: 0b1001,
    };
    let mut children = Vec::new();
    mutate_plan(&parent, &[], &[profile], &mut children, 8);
    let masks: Vec<u64> = children
        .iter()
        .filter_map(|child| child.scope.as_ref().map(|scope| scope.mask))
        .collect();
    assert_eq!(masks, vec![0b0001, 0b0010, 0b1000, 0b1001]);
}
