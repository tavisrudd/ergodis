use super::*;

#[test]
fn cascade_gate_uses_the_reported_beam_order() {
    let mut survivors = vec![evolution_rank_key(90, 20, 4), evolution_rank_key(80, 0, 4)];
    survivors.sort_unstable();

    // More correct candidates beat a lower-false-positive survivor under
    // the published ordering, so a candidate with the better correct count
    // enters the beam even when its false-positive count is worse.
    assert!(can_enter_beam(&survivors, 2, 85, 10, 4));
    assert!(!can_enter_beam(&survivors, 2, 79, 0, 1));
    assert!(can_enter_beam(&survivors, 2, 80, 0, 3));
}

#[test]
fn counterexample_thresholds_satisfy_the_requested_label() {
    let comparisons = [
        PlanOp::Eq,
        PlanOp::Ne,
        PlanOp::Lt,
        PlanOp::Le,
        PlanOp::Gt,
        PlanOp::Ge,
    ];
    for comparison in &comparisons {
        for expected in [false, true] {
            for value in [i64::MIN, -1, 0, 1, i64::MAX] {
                for replacement in threshold_replacements(comparison, expected, value)
                    .into_iter()
                    .flatten()
                {
                    let observed = match comparison {
                        PlanOp::Eq => value == replacement,
                        PlanOp::Ne => value != replacement,
                        PlanOp::Lt => value < replacement,
                        PlanOp::Le => value <= replacement,
                        PlanOp::Gt => value > replacement,
                        PlanOp::Ge => value >= replacement,
                        _ => unreachable!(),
                    };
                    assert_eq!(observed, expected);
                }
            }
        }
    }
}

#[test]
fn fair_parent_shares_cover_the_budget_without_starvation() {
    for total in 1..100 {
        for count in 1..=total.min(16) {
            let shares = (0..count)
                .map(|index| fair_share(total, index, count))
                .collect::<Vec<_>>();
            assert_eq!(shares.iter().sum::<usize>(), total);
            assert!(shares.iter().all(|&share| share != 0));
            assert!(shares.iter().max().unwrap() - shares.iter().min().unwrap() <= 1);
        }
    }
}

#[test]
fn candidate_impact_uses_the_exact_beam_order() {
    let parent = CandidateScore {
        correct: 8,
        false_positive: 1,
        complexity: 2,
    };
    let higher_recall = candidate_impact(
        CandidateScore {
            correct: 9,
            false_positive: 3,
            complexity: 4,
        },
        parent,
    );
    assert!(higher_recall.improved);
    assert_eq!(higher_recall.correct_gain, 1);
    assert_eq!(higher_recall.false_positive_increase, 2);

    let simpler = candidate_impact(
        CandidateScore {
            correct: 8,
            false_positive: 1,
            complexity: 1,
        },
        parent,
    );
    assert!(simpler.improved);

    let worse = candidate_impact(
        CandidateScore {
            correct: 7,
            false_positive: 0,
            complexity: 1,
        },
        parent,
    );
    assert!(!worse.improved);
    assert_eq!(worse.correct_loss, 1);
    assert_eq!(worse.false_positive_reduction, 1);
}

fn selector_parent(hash: &str, operator: &'static str) -> ExpansionParent {
    ExpansionParent {
        hash: hash.into(),
        outcome_hash: format!("outcome-{hash}"),
        plan: PlanSpec {
            schema: String::new(),
            name: String::new(),
            role: super::super::PlanRole::Diagnostic,
            output: super::super::PlanOutput::Predicate,
            scope: None,
            program: Vec::new(),
        },
        first_mismatch: None,
        score: CandidateScore {
            correct: 10,
            false_positive: 0,
            complexity: 1,
        },
        operator,
        niche: SemanticNiche::new(operator, 0, 1, 8, None),
        mutation_cursor: 0,
    }
}

fn niche_candidate(
    name: &str,
    correct: u64,
    operator: &'static str,
    expected: Option<bool>,
    cost: u64,
) -> RankedCandidate {
    let parent = selector_parent(name, operator);
    let (false_positive, false_negative) = match expected {
        None => (0, 0),
        Some(false) => (1, 0),
        Some(true) => (0, 1),
    };
    RankedCandidate {
        score: CandidateScore {
            correct,
            false_positive: 0,
            complexity: 1,
        },
        outcome_hash: format!("outcome-{name}"),
        hash: parent.hash,
        plan: parent.plan,
        first_mismatch: parent.first_mismatch,
        operator,
        niche: SemanticNiche::new(operator, false_positive, false_negative, cost, None),
        mutation_cursor: 0,
        retained: false,
    }
}

#[test]
fn semantic_niches_preserve_diverse_elites_before_global_fill() {
    let current = vec![
        niche_candidate("best-a", 10, "constant-delta", Some(true), 8),
        niche_candidate("second-a", 9, "constant-delta", Some(true), 8),
        niche_candidate("best-b", 8, "scope", Some(false), 64),
    ];
    let selection = select_semantic_elites(current, &[], 2, 2);
    assert_eq!(selection.niche_slots, 2);
    assert_eq!(selection.global_slots, 0);
    assert_eq!(selection.parents[0].hash, "best-a");
    assert_eq!(selection.parents[1].hash, "best-b");

    let current = vec![
        niche_candidate("best-a", 10, "constant-delta", Some(true), 8),
        niche_candidate("second-a", 9, "constant-delta", Some(true), 8),
    ];
    let selection = select_semantic_elites(current, &[], 2, 2);
    assert_eq!(selection.niche_slots, 1);
    assert_eq!(selection.global_slots, 1);
    assert_eq!(selection.parents[0].hash, "best-a");
    assert_eq!(selection.parents[1].hash, "second-a");

    let mut target_zero = niche_candidate("target-zero", 10, "scope", Some(true), 8);
    target_zero.niche.target_class = Some(0);
    let mut target_one = niche_candidate("target-one", 100, "scope", Some(true), 8);
    target_one.niche.target_class = Some(1);
    let selection = select_semantic_elites(vec![target_zero, target_one], &[], 2, 2);
    assert_eq!(selection.niche_slots, 2);
    assert_eq!(selection.global_slots, 0);
    assert_eq!(selection.parents[0].hash, "target-one");
    assert_eq!(selection.parents[1].hash, "target-zero");

    let mut retained = selector_parent("retained-b", "scope");
    retained.score.correct = 8;
    retained.mutation_cursor = 7;
    let current = vec![
        niche_candidate("best-a", 10, "constant-delta", Some(true), 8),
        niche_candidate("second-a", 9, "constant-delta", Some(true), 8),
    ];
    let selection = select_semantic_elites(current, &[retained], 2, 2);
    assert_eq!(selection.retained_slots, 1);
    let retained = selection
        .parents
        .iter()
        .find(|parent| parent.hash == "retained-b")
        .unwrap();
    assert_eq!(retained.mutation_cursor, 7);

    let mut same_niche = selector_parent("retained-a", "constant-delta");
    same_niche.score.correct = 20;
    same_niche.mutation_cursor = 5;
    let current = vec![
        niche_candidate("best-a", 10, "constant-delta", Some(true), 8),
        niche_candidate("second-a", 9, "constant-delta", Some(true), 8),
    ];
    let selection = select_semantic_elites(current, &[same_niche], 2, 2);
    assert_eq!(selection.retained_slots, 0);
    assert_eq!(selection.parents[0].hash, "best-a");
    assert_eq!(selection.parents[1].hash, "second-a");
}

#[test]
fn target_classes_intern_exact_multi_field_tuples() {
    let batch = FeatureBatch {
        presentation: "targets".into(),
        problem: "classes".into(),
        fields: vec!["root".into(), "debt".into()].into_boxed_slice(),
        generator: None,
        row_ids: vec![0, 1, 2].into_boxed_slice(),
        weights: vec![1, 1, 1].into_boxed_slice(),
        expected: vec![0].into_boxed_slice(),
        values: vec![1, 2, 1, 2, 1, 3].into_boxed_slice(),
    };
    let classes = TargetClasses::compile(&batch, &[0, 1]).unwrap();
    assert_eq!(classes.row_classes.as_ref(), &[0, 0, 1]);
    assert_eq!(classes.values(0), &[1, 2]);
    assert_eq!(classes.values(1), &[1, 3]);

    let disabled = TargetClasses::compile(&batch, &[]).unwrap();
    assert_eq!(disabled.class(0), None);
    assert!(disabled.keys.is_empty());
}

#[test]
fn target_profile_closure_guides_surplus_without_starvation() {
    let batch = FeatureBatch {
        presentation: "targets".into(),
        problem: "profile".into(),
        fields: vec!["root".into(), "debt".into()].into_boxed_slice(),
        generator: None,
        row_ids: vec![0, 1].into_boxed_slice(),
        weights: vec![1, 1].into_boxed_slice(),
        expected: vec![0].into_boxed_slice(),
        values: vec![1, 2, 1, 3].into_boxed_slice(),
    };
    let classes = TargetClasses::compile(&batch, &[0, 1]).unwrap();
    let profile = EvolutionTargetProfile {
        schema: EVOLUTION_TARGET_PROFILE_SCHEMA.into(),
        fields: vec!["root".into(), "debt".into()].into_boxed_slice(),
        nodes: vec![
            EvolutionTargetNode {
                values: vec![1, 2].into_boxed_slice(),
                mass: 2,
                unit_cost: 1,
                strategy: EvolutionTargetStrategy::Numeric,
            },
            EvolutionTargetNode {
                values: vec![1, 3].into_boxed_slice(),
                mass: 5,
                unit_cost: 2,
                strategy: EvolutionTargetStrategy::Structural,
            },
        ]
        .into_boxed_slice(),
        edges: vec![EvolutionTargetEdge {
            from: 0,
            to: 1,
            kind: EvolutionTargetEdgeKind::Continuation,
        }]
        .into_boxed_slice(),
    };
    let compiled = classes
        .compile_profile(&profile, &["root", "debt"])
        .unwrap();
    assert_eq!(compiled.class_priorities.as_ref(), &[12, 10]);
    assert_eq!(
        compiled.class_strategies.as_ref(),
        &[
            EvolutionTargetStrategy::Numeric,
            EvolutionTargetStrategy::Structural,
        ]
    );
    let mut duplicate_edge = profile.clone();
    duplicate_edge.edges = vec![profile.edges[0], profile.edges[0]].into_boxed_slice();
    assert!(classes
        .compile_profile(&duplicate_edge, &["root", "debt"])
        .is_err());
    let mut cycle = profile.clone();
    cycle.edges = vec![
        profile.edges[0],
        EvolutionTargetEdge {
            from: 1,
            to: 0,
            kind: EvolutionTargetEdgeKind::Dependency,
        },
    ]
    .into_boxed_slice();
    let cycle = classes.compile_profile(&cycle, &["root", "debt"]).unwrap();
    assert_eq!(cycle.class_priorities.as_ref(), &[12, 12]);

    let mut low = selector_parent("low", "scope");
    low.niche.target_class = Some(0);
    let mut high = selector_parent("high", "scope");
    high.niche.target_class = Some(1);
    let quotas = maximum_oriented_quotas(&[low, high], 10, &BTreeMap::new(), &[1, 100]);
    assert_eq!(quotas, [1, 9]);
}

#[test]
fn target_profile_rejects_absent_nodes_and_bad_edges() {
    let batch = FeatureBatch {
        presentation: "targets".into(),
        problem: "hostile-profile".into(),
        fields: vec!["root".into()].into_boxed_slice(),
        generator: None,
        row_ids: vec![0].into_boxed_slice(),
        weights: vec![1].into_boxed_slice(),
        expected: vec![0].into_boxed_slice(),
        values: vec![1].into_boxed_slice(),
    };
    let classes = TargetClasses::compile(&batch, &[0]).unwrap();
    let mut profile = EvolutionTargetProfile {
        schema: EVOLUTION_TARGET_PROFILE_SCHEMA.into(),
        fields: vec!["root".into()].into_boxed_slice(),
        nodes: vec![EvolutionTargetNode {
            values: vec![2].into_boxed_slice(),
            mass: 1,
            unit_cost: 1,
            strategy: EvolutionTargetStrategy::Balanced,
        }]
        .into_boxed_slice(),
        edges: Box::new([]),
    };
    assert!(!serde_json::to_string(&profile)
        .unwrap()
        .contains("strategy"));
    assert!(classes.compile_profile(&profile, &["root"]).is_err());

    profile.nodes[0].values[0] = 1;
    profile.edges = vec![EvolutionTargetEdge {
        from: 0,
        to: 0,
        kind: EvolutionTargetEdgeKind::Dependency,
    }]
    .into_boxed_slice();
    assert!(classes.compile_profile(&profile, &["root"]).is_err());

    profile.edges = Box::new([]);
    profile.nodes[0].mass = 0;
    assert!(classes.compile_profile(&profile, &["root"]).is_err());
    profile.nodes[0].mass = u64::MAX;
    profile.nodes[0].unit_cost = 2;
    assert!(classes.compile_profile(&profile, &["root"]).is_err());

    profile.nodes[0].mass = 1;
    profile.nodes[0].unit_cost = 1;
    profile.nodes = vec![profile.nodes[0].clone(), profile.nodes[0].clone()].into_boxed_slice();
    assert!(classes.compile_profile(&profile, &["root"]).is_err());

    profile.nodes = vec![profile.nodes[0].clone()].into_boxed_slice();
    profile.edges = vec![EvolutionTargetEdge {
        from: 0,
        to: 1,
        kind: EvolutionTargetEdgeKind::Continuation,
    }]
    .into_boxed_slice();
    assert!(classes.compile_profile(&profile, &["root"]).is_err());

    profile.edges = Box::new([]);
    profile.schema = "wrong-schema".into();
    assert!(classes.compile_profile(&profile, &["root"]).is_err());
}

#[test]
fn target_profile_refresh_is_evidenced_before_generation_use() {
    let batch = FeatureBatch {
        presentation: "targets".into(),
        problem: "profile-refresh".into(),
        fields: vec!["root".into()].into_boxed_slice(),
        generator: None,
        row_ids: vec![0, 1].into_boxed_slice(),
        weights: vec![1, 1].into_boxed_slice(),
        expected: vec![1].into_boxed_slice(),
        values: vec![1, -1].into_boxed_slice(),
    };
    let profile = EvolutionTargetProfile {
        schema: EVOLUTION_TARGET_PROFILE_SCHEMA.into(),
        fields: vec!["root".into()].into_boxed_slice(),
        nodes: vec![EvolutionTargetNode {
            values: vec![1].into_boxed_slice(),
            mass: 7,
            unit_cost: 11,
            strategy: EvolutionTargetStrategy::Numeric,
        }]
        .into_boxed_slice(),
        edges: Box::new([]),
    };
    let expected_hash = target_profile_hash(&profile).unwrap();
    let mailbox = Arc::new(Mutex::new(Some(profile.clone())));
    let identity = EvolutionIdentity {
        code_commit: "profile-refresh-test".into(),
        presentation_hash: "2".repeat(64),
        presentation: batch.presentation.clone(),
        problem: batch.problem.clone(),
        fields: batch.fields.clone(),
        generator: None,
    };
    let seed = PlanSpec {
        schema: super::super::PLAN_SCHEMA.into(),
        name: "root-positive".into(),
        role: super::super::PlanRole::Diagnostic,
        output: super::super::PlanOutput::Predicate,
        scope: None,
        program: vec![
            PlanOp::Field {
                name: "root".into(),
            },
            PlanOp::Const { value: 2 },
            PlanOp::Gt,
        ],
    };
    let temporary = tempfile::tempdir().unwrap();
    let evidence_path = temporary.path().join("profile-refresh.jsonl");
    let summary = run_evolution(
        Arc::new(batch),
        identity,
        vec![EvolutionSeed {
            plan: seed,
            parent_hash: None,
            source_hash: None,
            source_evidence: None,
            operator: "seed",
        }],
        Vec::new(),
        File::create(&evidence_path).unwrap(),
        EvolutionBounds {
            generations: 2,
            beam: 1,
            max_candidates: 2,
            byte_limit: 64 * 1024,
            target_fields: vec![0].into_boxed_slice(),
            target_profile: None,
            target_profile_mailbox: mailbox,
        },
        Arc::new(EvolutionProgress::new()),
    )
    .unwrap();
    assert_eq!(summary["target_profile"]["refreshes"], 1);
    assert_eq!(summary["target_profile"]["hash"], expected_hash);
    assert_eq!(summary["target_profile"]["strategy_parents"]["numeric"], 1);
    let records = std::fs::read_to_string(evidence_path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    let refreshes = records
        .iter()
        .filter(|record| record["type"] == "target-profile-refresh")
        .collect::<Vec<_>>();
    assert_eq!(refreshes.len(), 1);
    assert_eq!(refreshes[0]["generation"], 0);
    assert_eq!(refreshes[0]["target_profile_hash"], expected_hash);
    assert_eq!(refreshes[0]["target_profile"], json!(profile));
    let repaired = records
        .iter()
        .find(|record| !record["parent_hash"].is_null())
        .unwrap();
    assert_eq!(repaired["source_target_values"], json!([1]));
    assert!(repaired["target_values"].is_null());
    assert_eq!(repaired["evaluation"]["weighted_correct"], 2);
}

#[test]
fn target_accumulator_is_idempotent_and_order_canonical() {
    let fields = vec!["root".into(), "debt".into()].into_boxed_slice();
    let mut left = EvolutionTargetAccumulator::new(fields.clone()).unwrap();
    assert!(left
        .observe(&[2, 3], 7, 11, EvolutionTargetStrategy::Balanced)
        .unwrap());
    assert!(!left
        .observe(&[2, 3], 7, 11, EvolutionTargetStrategy::Balanced)
        .unwrap());
    assert!(left
        .observe(&[1, 4], 5, 13, EvolutionTargetStrategy::Structural)
        .unwrap());
    assert!(left.connect(&[1, 4], &[2, 3], "dependency").unwrap());
    assert!(!left.connect(&[1, 4], &[2, 3], "dependency").unwrap());
    assert!(left.connect(&[1, 4], &[2, 3], "continuation").is_err());

    let mut right = EvolutionTargetAccumulator::new(fields).unwrap();
    right
        .observe(&[1, 4], 5, 13, EvolutionTargetStrategy::Structural)
        .unwrap();
    right
        .observe(&[2, 3], 7, 11, EvolutionTargetStrategy::Balanced)
        .unwrap();
    right.connect(&[1, 4], &[2, 3], "dependency").unwrap();
    let left = left.snapshot().unwrap();
    let right = right.snapshot().unwrap();
    assert_eq!(
        serde_json::to_vec(&left).unwrap(),
        serde_json::to_vec(&right).unwrap()
    );
    assert_eq!(
        target_profile_hash(&left).unwrap(),
        target_profile_hash(&right).unwrap()
    );

    let identity = EvolutionIdentity {
        code_commit: "profile-test".into(),
        presentation_hash: "1".repeat(64),
        presentation: "profile".into(),
        problem: "profile".into(),
        fields: vec!["root".into(), "debt".into()].into_boxed_slice(),
        generator: None,
    };
    let mut header = EvolutionEvidenceHeader::from(&identity);
    header.target_profile = Some(left);
    header.target_profile_hash = Some("0".repeat(64));
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("corrupt-profile.jsonl");
    std::fs::write(
        &path,
        format!("{}\n", serde_json::to_string(&header).unwrap()),
    )
    .unwrap();
    assert!(load_evolution_archive(&path, &identity, 1, 1).is_err());
}

#[test]
fn mutation_cursor_resumes_without_duplicate_offspring() {
    let parent = PlanSpec {
        schema: String::new(),
        name: "cursor-parent".into(),
        role: super::super::PlanRole::Diagnostic,
        output: super::super::PlanOutput::Predicate,
        scope: None,
        program: vec![PlanOp::Const { value: 0 }],
    };
    let fields = Vec::new();
    let scopes = Vec::new();
    let field_index = BTreeMap::new();
    let context = MutationContext {
        fields: &fields,
        scope_profiles: &scopes,
        clause_profiles: &[],
        clause_pair_profiles: &[],
        relational_profiles: &[],
        field_index: &field_index,
    };
    let failure = FailureShape {
        first_mismatch: None,
        expected: None,
        probes: [FailureProbe::default(); MAX_FAILURE_PROBES],
        probe_count: 0,
    };
    let mut cursor = 0;
    let mut resumed = Vec::new();
    let mut exhaustion = Vec::new();
    for _ in 0..3 {
        let mut batch_output = Vec::new();
        let batch = mutate_plan(
            &parent,
            "parent",
            &context,
            MutationRequest {
                failure_shape: &failure,
                strategy: EvolutionTargetStrategy::Balanced,
                source_target_class: None,
                cursor,
            },
            &mut batch_output,
            2,
        );
        cursor = batch.next_cursor;
        exhaustion.push(batch.exhausted);
        resumed.extend(
            batch_output
                .into_iter()
                .map(|candidate| candidate.plan.program),
        );
    }
    assert_eq!(exhaustion, [false, false, true]);
    let mut exhausted_output = Vec::new();
    let exhausted = mutate_plan(
        &parent,
        "parent",
        &context,
        MutationRequest {
            failure_shape: &failure,
            strategy: EvolutionTargetStrategy::Balanced,
            source_target_class: None,
            cursor,
        },
        &mut exhausted_output,
        2,
    );
    assert!(exhausted.exhausted);
    assert!(exhausted_output.is_empty());

    let mut complete = Vec::new();
    let complete_batch = mutate_plan(
        &parent,
        "parent",
        &context,
        MutationRequest {
            failure_shape: &failure,
            strategy: EvolutionTargetStrategy::Balanced,
            source_target_class: None,
            cursor: 0,
        },
        &mut complete,
        usize::MAX,
    );
    assert!(complete_batch.exhausted);
    assert_eq!(resumed.len(), 6);
    assert_eq!(
        serde_json::to_value(&resumed).unwrap(),
        serde_json::to_value(
            complete
                .into_iter()
                .map(|candidate| candidate.plan.program)
                .collect::<Vec<_>>()
        )
        .unwrap()
    );
}

#[test]
fn target_strategy_reorders_but_does_not_prune_mutation_families() {
    let parent = PlanSpec {
        schema: String::new(),
        name: "routed-parent".into(),
        role: super::super::PlanRole::Diagnostic,
        output: super::super::PlanOutput::Predicate,
        scope: None,
        program: vec![
            PlanOp::Field { name: "x".into() },
            PlanOp::Const { value: 0 },
            PlanOp::Gt,
        ],
    };
    let fields = vec!["x".into(), "y".into()];
    let scopes = Vec::new();
    let field_index = BTreeMap::new();
    let context = MutationContext {
        fields: &fields,
        scope_profiles: &scopes,
        clause_profiles: &[],
        clause_pair_profiles: &[],
        relational_profiles: &[],
        field_index: &field_index,
    };
    let failure = FailureShape {
        first_mismatch: None,
        expected: None,
        probes: [FailureProbe::default(); MAX_FAILURE_PROBES],
        probe_count: 0,
    };
    let mut numeric_first = Vec::new();
    mutate_plan(
        &parent,
        "parent",
        &context,
        MutationRequest {
            failure_shape: &failure,
            strategy: EvolutionTargetStrategy::Numeric,
            source_target_class: None,
            cursor: 0,
        },
        &mut numeric_first,
        1,
    );
    assert_eq!(numeric_first[0].operator, "constant-shift");
    let mut structural_first = Vec::new();
    mutate_plan(
        &parent,
        "parent",
        &context,
        MutationRequest {
            failure_shape: &failure,
            strategy: EvolutionTargetStrategy::Structural,
            source_target_class: None,
            cursor: 0,
        },
        &mut structural_first,
        1,
    );
    assert_eq!(structural_first[0].operator, "field-substitute");

    let mut numeric = Vec::new();
    let numeric_batch = mutate_plan(
        &parent,
        "parent",
        &context,
        MutationRequest {
            failure_shape: &failure,
            strategy: EvolutionTargetStrategy::Numeric,
            source_target_class: None,
            cursor: 0,
        },
        &mut numeric,
        usize::MAX,
    );
    let mut structural = Vec::new();
    let structural_batch = mutate_plan(
        &parent,
        "parent",
        &context,
        MutationRequest {
            failure_shape: &failure,
            strategy: EvolutionTargetStrategy::Structural,
            source_target_class: None,
            cursor: 0,
        },
        &mut structural,
        usize::MAX,
    );
    assert!(numeric_batch.exhausted && structural_batch.exhausted);
    let semantics = |candidates: Vec<PendingCandidate>| {
        candidates
            .into_iter()
            .map(|candidate| format!("{:?}", candidate.plan.program))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(semantics(numeric), semantics(structural));
}

#[test]
fn clause_profiles_are_bounded_and_grow_typed_predicates() {
    let batch = FeatureBatch {
        presentation: "clauses".into(),
        problem: "growth".into(),
        fields: vec!["root_orbit".into(), "branches".into()].into_boxed_slice(),
        generator: None,
        row_ids: (0..5).collect::<Vec<_>>().into_boxed_slice(),
        weights: vec![1; 5].into_boxed_slice(),
        expected: vec![0b1_0011].into_boxed_slice(),
        values: vec![0, 7, 0, 7, 0, 10, 1, 7, 2, 7].into_boxed_slice(),
    };
    let profiles = clause_profiles(&batch).unwrap();
    let pairs = clause_pair_profiles(&batch, &profiles).unwrap();
    assert!(profiles.len() <= MAX_CLAUSE_PROFILES);
    assert!(pairs.len() <= MAX_CLAUSE_PAIR_PROFILES);
    assert!(pairs
        .iter()
        .any(|pair| pair.weighted_correct == 5 && pair.weighted_false_positive == 0));
    assert!(profiles.iter().any(|profile| {
        profile.field == "branches"
            && profile.value == 7
            && matches!(profile.comparison, PlanOp::Eq)
    }));

    let parent = PlanSpec {
        schema: super::super::PLAN_SCHEMA.into(),
        name: "clause-parent".into(),
        role: super::super::PlanRole::Diagnostic,
        output: super::super::PlanOutput::Predicate,
        scope: None,
        program: vec![
            PlanOp::Field {
                name: "root_orbit".into(),
            },
            PlanOp::Const { value: 1 },
            PlanOp::Gt,
        ],
    };
    let fields = vec!["root_orbit".into(), "branches".into()];
    let scopes = Vec::new();
    let field_index = BTreeMap::new();
    let context = MutationContext {
        fields: &fields,
        scope_profiles: &scopes,
        clause_profiles: &profiles,
        clause_pair_profiles: &pairs,
        relational_profiles: &[],
        field_index: &field_index,
    };
    let failure = FailureShape {
        first_mismatch: None,
        expected: None,
        probes: [FailureProbe::default(); MAX_FAILURE_PROBES],
        probe_count: 0,
    };
    let mut output = Vec::new();
    mutate_plan(
        &parent,
        "parent",
        &context,
        MutationRequest {
            failure_shape: &failure,
            strategy: EvolutionTargetStrategy::Structural,
            source_target_class: None,
            cursor: 0,
        },
        &mut output,
        1,
    );
    assert_eq!(output.len(), 1);
    assert_eq!(output[0].operator, "clause-pair");
    assert_eq!(output[0].plan.program.len(), 7);
    CompiledPlan::compile(&output[0].plan, &fields).unwrap();

    let strategy_semantics = |strategy| {
        let mut candidates = Vec::new();
        let batch = mutate_plan(
            &parent,
            "parent",
            &context,
            MutationRequest {
                failure_shape: &failure,
                strategy,
                source_target_class: None,
                cursor: 0,
            },
            &mut candidates,
            usize::MAX,
        );
        assert!(batch.exhausted);
        candidates
            .into_iter()
            .map(|candidate| format!("{:?}", candidate.plan.program))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        strategy_semantics(EvolutionTargetStrategy::Balanced),
        strategy_semantics(EvolutionTargetStrategy::Numeric)
    );
    assert_eq!(
        strategy_semantics(EvolutionTargetStrategy::Balanced),
        strategy_semantics(EvolutionTargetStrategy::Structural)
    );

    let clause_only_context = MutationContext {
        clause_pair_profiles: &[],
        ..context
    };
    output.clear();
    mutate_plan(
        &parent,
        "parent",
        &clause_only_context,
        MutationRequest {
            failure_shape: &failure,
            strategy: EvolutionTargetStrategy::Structural,
            source_target_class: None,
            cursor: 0,
        },
        &mut output,
        2,
    );
    assert_eq!(output.len(), 2);
    assert_eq!(output[0].operator, "clause-and");
    assert_eq!(output[1].operator, "clause-or");
}

#[test]
fn relational_profiles_grow_exact_field_arithmetic() {
    let batch = FeatureBatch {
        presentation: "relations".into(),
        problem: "sum".into(),
        fields: vec!["left".into(), "right".into()].into_boxed_slice(),
        generator: None,
        row_ids: (0..6).collect::<Vec<_>>().into_boxed_slice(),
        weights: vec![1; 6].into_boxed_slice(),
        expected: vec![0b00_0111].into_boxed_slice(),
        values: vec![1, 9, 2, 8, 3, 7, 1, 8, 2, 9, 4, 7].into_boxed_slice(),
    };
    let profiles = relational_profiles(&batch).unwrap();
    assert!(profiles.len() <= MAX_RELATIONAL_PROFILES);
    let sum = profiles
        .iter()
        .find(|profile| {
            profile.left == "left"
                && profile.right == "right"
                && profile.transform == RelationalTransform::Add
                && profile.value == 10
                && matches!(profile.comparison, PlanOp::Eq)
        })
        .unwrap();
    assert_eq!(sum.weighted_correct, 6);
    assert_eq!(sum.weighted_false_positive, 0);

    let parent = PlanSpec {
        schema: super::super::PLAN_SCHEMA.into(),
        name: "relation-parent".into(),
        role: super::super::PlanRole::Diagnostic,
        output: super::super::PlanOutput::Predicate,
        scope: None,
        program: vec![PlanOp::Bool { value: true }],
    };
    let scopes = Vec::new();
    let clauses = Vec::new();
    let pairs = Vec::new();
    let field_index = BTreeMap::new();
    let context = MutationContext {
        fields: &batch.fields,
        scope_profiles: &scopes,
        clause_profiles: &clauses,
        clause_pair_profiles: &pairs,
        relational_profiles: &profiles,
        field_index: &field_index,
    };
    let failure = FailureShape {
        first_mismatch: None,
        expected: None,
        probes: [FailureProbe::default(); MAX_FAILURE_PROBES],
        probe_count: 0,
    };
    let mut output = Vec::new();
    mutate_plan(
        &parent,
        "parent",
        &context,
        MutationRequest {
            failure_shape: &failure,
            strategy: EvolutionTargetStrategy::Structural,
            source_target_class: None,
            cursor: 0,
        },
        &mut output,
        1,
    );
    assert_eq!(output[0].operator, "relation");
    let compiled = CompiledPlan::compile(&output[0].plan, &batch.fields).unwrap();
    for row in 0..batch.rows() {
        assert_eq!(
            compiled.evaluate_row(batch.row(row)).unwrap() != 0,
            batch.expected(row)
        );
    }
}

#[test]
fn relational_profiles_reach_late_campaign_fields() {
    let fields = (0..30)
        .map(|field| format!("field-{field:02}"))
        .collect::<Vec<_>>()
        .into_boxed_slice();
    let mut values = vec![0_i64; 8 * fields.len()];
    for row in 0..8 {
        values[row * fields.len() + 28] = row as i64;
        values[row * fields.len() + 29] = if row < 4 { row as i64 } else { row as i64 + 1 };
    }
    let batch = FeatureBatch {
        presentation: "late-relations".into(),
        problem: "field reach".into(),
        fields,
        generator: None,
        row_ids: (0..8).collect::<Vec<_>>().into_boxed_slice(),
        weights: vec![1; 8].into_boxed_slice(),
        expected: vec![0b1111_0000].into_boxed_slice(),
        values: values.into_boxed_slice(),
    };
    let profiles = relational_profiles(&batch).unwrap();
    assert!(profiles.iter().any(|profile| {
        profile.left == "field-28"
            && profile.right == "field-29"
            && profile.transform == RelationalTransform::Direct
            && matches!(profile.comparison, PlanOp::Ne)
            && profile.weighted_correct == 8
            && profile.weighted_false_positive == 0
    }));
}

#[test]
fn target_strategy_refresh_resets_only_changed_retained_cursors() {
    let previous = CompiledTargetProfile {
        hash: "previous".into(),
        class_priorities: vec![1, 1].into_boxed_slice(),
        class_strategies: vec![
            EvolutionTargetStrategy::Balanced,
            EvolutionTargetStrategy::Structural,
        ]
        .into_boxed_slice(),
        nodes: 2,
        edges: 0,
    };
    let refreshed = CompiledTargetProfile {
        hash: "refreshed".into(),
        class_priorities: vec![1, 1].into_boxed_slice(),
        class_strategies: vec![
            EvolutionTargetStrategy::Numeric,
            EvolutionTargetStrategy::Structural,
        ]
        .into_boxed_slice(),
        nodes: 2,
        edges: 0,
    };
    let mut changed = selector_parent("changed", "scope");
    changed.niche.target_class = Some(0);
    changed.mutation_cursor = 7;
    let mut unchanged = selector_parent("unchanged", "scope");
    unchanged.niche.target_class = Some(1);
    unchanged.mutation_cursor = 9;
    let mut unprofiled = selector_parent("unprofiled", "scope");
    unprofiled.mutation_cursor = 11;
    let mut parents = [changed, unchanged, unprofiled];
    assert_eq!(
        reset_changed_strategy_cursors(&mut parents, Some(&previous), &refreshed),
        1
    );
    assert_eq!(parents[0].mutation_cursor, 0);
    assert_eq!(parents[1].mutation_cursor, 9);
    assert_eq!(parents[2].mutation_cursor, 11);
}

#[test]
fn hindsight_extracts_and_streams_only_zero_false_positive_subexpressions() {
    let batch = FeatureBatch {
        presentation: "hindsight".into(),
        problem: "subexpression".into(),
        fields: vec!["x".into(), "y".into()].into_boxed_slice(),
        generator: None,
        row_ids: vec![0, 1, 2, 3].into_boxed_slice(),
        weights: vec![1, 1, 1, 1].into_boxed_slice(),
        expected: vec![0b0011].into_boxed_slice(),
        values: vec![1, 1, 2, -1, -1, 1, -1, -1].into_boxed_slice(),
    };
    let plan = PlanSpec {
        schema: super::super::PLAN_SCHEMA.into(),
        name: "hindsight-parent".into(),
        role: super::super::PlanRole::Diagnostic,
        output: super::super::PlanOutput::Predicate,
        scope: None,
        program: vec![
            PlanOp::Field { name: "x".into() },
            PlanOp::Const { value: 0 },
            PlanOp::Gt,
            PlanOp::Field { name: "y".into() },
            PlanOp::Const { value: 0 },
            PlanOp::Gt,
            PlanOp::And,
        ],
    };
    let parent = ExpansionParent {
        hash: "0123456789abcdef".into(),
        outcome_hash: "outcome".into(),
        plan,
        first_mismatch: Some(1),
        score: CandidateScore {
            correct: 3,
            false_positive: 0,
            complexity: 7,
        },
        operator: "seed",
        niche: SemanticNiche::new("seed", 0, 1, 28, None),
        mutation_cursor: 0,
    };
    let extraction = extract_hindsight_fragments(&parent, &batch, &mut BTreeSet::new()).unwrap();
    assert_eq!(extraction.probes, 2);
    assert_eq!(extraction.false_positive_rejections, 1);
    assert_eq!(extraction.fragments.len(), 1);
    assert_eq!(extraction.fragments[0].weighted_true_positive, 2);
    assert_eq!(
        serde_json::to_value(&extraction.fragments[0].plan.program).unwrap(),
        json!([
            {"op": "field", "name": "x"},
            {"op": "const", "value": 0},
            {"op": "gt"}
        ])
    );

    let temporary = tempfile::tempdir().unwrap();
    let evidence_path = temporary.path().join("hindsight.jsonl");
    let identity = EvolutionIdentity {
        code_commit: "test".into(),
        presentation_hash: "0".repeat(64),
        presentation: batch.presentation.clone(),
        problem: batch.problem.clone(),
        fields: batch.fields.clone(),
        generator: None,
    };
    let summary = run_evolution(
        Arc::new(batch),
        identity,
        vec![EvolutionSeed {
            plan: parent.plan,
            parent_hash: None,
            source_hash: None,
            source_evidence: None,
            operator: "seed",
        }],
        Vec::new(),
        File::create(&evidence_path).unwrap(),
        EvolutionBounds {
            generations: 2,
            beam: 1,
            max_candidates: 2,
            byte_limit: 64 * 1024,
            target_fields: Box::new([]),
            target_profile: None,
            target_profile_mailbox: Arc::new(Mutex::new(None)),
        },
        Arc::new(EvolutionProgress::new()),
    )
    .unwrap();
    assert_eq!(summary["hindsight_fragments"], 1);
    let records = std::fs::read_to_string(&evidence_path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    let fragment = records
        .iter()
        .find(|record| record["type"] == "hindsight-fragment")
        .unwrap();
    assert_eq!(fragment["trusted"], false);
    assert_eq!(fragment["replay_obligation"], "compatible-feature-batch");
    assert_eq!(fragment["weighted_true_positive"], 2);
    assert_eq!(fragment["source_hash"], records[1]["hash"]);
}

#[test]
fn hindsight_composes_disjoint_sound_fragments_with_exact_replay() {
    let batch = FeatureBatch {
        presentation: "composition".into(),
        problem: "sound-union".into(),
        fields: vec!["x".into(), "y".into()].into_boxed_slice(),
        generator: None,
        row_ids: vec![0, 1, 2].into_boxed_slice(),
        weights: vec![1, 1, 1].into_boxed_slice(),
        expected: vec![0b0011].into_boxed_slice(),
        values: vec![1, 0, 0, 1, -1, -1].into_boxed_slice(),
    };
    let plan = PlanSpec {
        schema: super::super::PLAN_SCHEMA.into(),
        name: "composition-parent".into(),
        role: super::super::PlanRole::Diagnostic,
        output: super::super::PlanOutput::Predicate,
        scope: None,
        program: vec![
            PlanOp::Field { name: "x".into() },
            PlanOp::Const { value: 0 },
            PlanOp::Gt,
            PlanOp::Field { name: "y".into() },
            PlanOp::Const { value: 0 },
            PlanOp::Gt,
            PlanOp::Or,
        ],
    };
    let parent = ExpansionParent {
        hash: "fedcba9876543210".into(),
        outcome_hash: "outcome".into(),
        plan,
        first_mismatch: None,
        score: CandidateScore {
            correct: 3,
            false_positive: 0,
            complexity: 7,
        },
        operator: "seed",
        niche: SemanticNiche::new("seed", 0, 0, 21, None),
        mutation_cursor: 0,
    };
    let mut seen = BTreeSet::new();
    let extracted = extract_hindsight_fragments(&parent, &batch, &mut seen).unwrap();
    assert_eq!(extracted.fragments.len(), 2);
    let composed = compose_hindsight_fragments(
        &extracted.fragments,
        &batch,
        &mut seen,
        MAX_HINDSIGHT_COMPOSITION_PROBES,
    )
    .unwrap();
    assert_eq!(composed.probes, 1);
    assert_eq!(composed.rows_evaluated, 3);
    assert_eq!(composed.compositions.len(), 1);
    assert_eq!(composed.compositions[0].fragment.weighted_true_positive, 2);
    assert_eq!(
        composed.compositions[0].left_semantic_hash,
        extracted.fragments[0].semantic_hash
    );
    assert_eq!(
        composed.compositions[0].right_semantic_hash,
        extracted.fragments[1].semantic_hash
    );
    assert_eq!(
        serde_json::to_value(
            composed.compositions[0]
                .fragment
                .plan
                .program
                .last()
                .unwrap()
        )
        .unwrap(),
        json!({"op": "or"})
    );

    let temporary = tempfile::tempdir().unwrap();
    let evidence_path = temporary.path().join("composition.jsonl");
    let identity = EvolutionIdentity {
        code_commit: "test".into(),
        presentation_hash: "1".repeat(64),
        presentation: batch.presentation.clone(),
        problem: batch.problem.clone(),
        fields: batch.fields.clone(),
        generator: None,
    };
    let summary = run_evolution(
        Arc::new(batch),
        identity,
        vec![EvolutionSeed {
            plan: parent.plan,
            parent_hash: None,
            source_hash: None,
            source_evidence: None,
            operator: "seed",
        }],
        Vec::new(),
        File::create(&evidence_path).unwrap(),
        EvolutionBounds {
            generations: 2,
            beam: 1,
            max_candidates: 2,
            byte_limit: 64 * 1024,
            target_fields: Box::new([]),
            target_profile: None,
            target_profile_mailbox: Arc::new(Mutex::new(None)),
        },
        Arc::new(EvolutionProgress::new()),
    )
    .unwrap();
    assert_eq!(summary["hindsight_compositions"], 1);
    let records = std::fs::read_to_string(&evidence_path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    let composition = records
        .iter()
        .find(|record| record["type"] == "hindsight-composition")
        .unwrap();
    assert_eq!(composition["trusted"], false);
    assert_eq!(composition["derivation"]["rule"], "or-zero-false-positive");
    assert_eq!(
        composition["derivation"]["parents"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let replay_batch = FeatureBatch {
        presentation: "composition".into(),
        problem: "sound-union".into(),
        fields: vec!["x".into(), "y".into()].into_boxed_slice(),
        generator: None,
        row_ids: vec![0, 1, 2].into_boxed_slice(),
        weights: vec![1, 1, 1].into_boxed_slice(),
        expected: vec![0b0011].into_boxed_slice(),
        values: vec![1, 0, 0, 1, -1, -1].into_boxed_slice(),
    };
    let replay_identity = EvolutionIdentity {
        code_commit: "replay-test".into(),
        presentation_hash: "1".repeat(64),
        presentation: replay_batch.presentation.clone(),
        problem: replay_batch.problem.clone(),
        fields: replay_batch.fields.clone(),
        generator: None,
    };
    let archive = load_evolution_archive(&evidence_path, &replay_identity, 4, 64).unwrap();
    assert_eq!(archive.fragments.len(), 3);
    let corrupt_path = temporary.path().join("corrupt-composition.jsonl");
    let mut corrupted = Vec::new();
    let mut changed = false;
    for line in std::fs::read_to_string(&evidence_path).unwrap().lines() {
        let mut record = serde_json::from_str::<Value>(line).unwrap();
        if !changed && record["type"] == "hindsight-fragment" {
            record["semantic_hash"] = Value::String("0".repeat(64));
            changed = true;
        }
        corrupted.push(serde_json::to_string(&record).unwrap());
    }
    std::fs::write(&corrupt_path, format!("{}\n", corrupted.join("\n"))).unwrap();
    let corruption = match load_evolution_archive(&corrupt_path, &replay_identity, 4, 64) {
        Ok(_) => panic!("corrupted hindsight archive was accepted"),
        Err(error) => error,
    };
    assert!(corruption
        .to_string()
        .contains("hindsight semantic hash does not match"));
    let rejection_batch = FeatureBatch {
        presentation: "changed".into(),
        problem: "sound-union".into(),
        fields: vec!["x".into(), "y".into()].into_boxed_slice(),
        generator: None,
        row_ids: vec![0].into_boxed_slice(),
        weights: vec![1].into_boxed_slice(),
        expected: vec![0].into_boxed_slice(),
        values: vec![1, 0].into_boxed_slice(),
    };
    let rejected = replay_hindsight_fragment(&archive.fragments[0], &rejection_batch).unwrap();
    assert!(rejected.fragment.is_none());
    assert_eq!(rejected.rows_evaluated, 1);
    let replay_path = temporary.path().join("replayed.jsonl");
    let replay_summary = run_evolution(
        Arc::new(replay_batch),
        replay_identity,
        archive.seeds,
        archive.fragments,
        File::create(&replay_path).unwrap(),
        EvolutionBounds {
            generations: 1,
            beam: 1,
            max_candidates: 1,
            byte_limit: 64 * 1024,
            target_fields: Box::new([]),
            target_profile: None,
            target_profile_mailbox: Arc::new(Mutex::new(None)),
        },
        Arc::new(EvolutionProgress::new()),
    )
    .unwrap();
    assert_eq!(replay_summary["hindsight_replayed"], 3);
    assert_eq!(replay_summary["hindsight_replay_rejections"], 0);
    assert_eq!(
        std::fs::read_to_string(replay_path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|record| record["type"] == "hindsight-replay")
            .count(),
        3
    );
}

#[test]
fn maximum_oriented_quotas_keep_exploration_and_price_cost() {
    assert_eq!(
        diminishing_ratio_cmp(u64::MAX, u64::MAX, 100_000, u64::MAX - 1, u64::MAX, 100_000,),
        std::cmp::Ordering::Greater
    );
    assert_eq!(
        diminishing_ratio_cmp(3, 2, 7, 9, 6, 7),
        std::cmp::Ordering::Equal
    );
    let parents = [selector_parent("a", "fast"), selector_parent("b", "slow")];
    let empty = BTreeMap::new();
    assert_eq!(maximum_oriented_quotas(&parents, 10, &empty, &[]), [5, 5]);

    let mut scorecards = BTreeMap::new();
    scorecards.insert(
        "fast",
        OperatorScorecard {
            improved: 1,
            compared_to_parent: 1,
            best_correct_gain: 8,
            best_correct_gain_per_cost_numerator: 8,
            best_correct_gain_per_cost_denominator: Some(8),
            minimum_improving_semantic_op_rows: Some(8),
            ..OperatorScorecard::default()
        },
    );
    scorecards.insert(
        "slow",
        OperatorScorecard {
            improved: 1,
            compared_to_parent: 1,
            best_correct_gain: 8,
            best_correct_gain_per_cost_numerator: 8,
            best_correct_gain_per_cost_denominator: Some(80),
            minimum_improving_semantic_op_rows: Some(80),
            ..OperatorScorecard::default()
        },
    );
    let quotas = maximum_oriented_quotas(&parents, 10, &scorecards, &[]);
    assert_eq!(quotas, [9, 1]);

    let many = (0..256)
        .map(|index| selector_parent(&format!("{index:064x}"), "fast"))
        .collect::<Vec<_>>();
    let quotas = maximum_oriented_quotas(&many, 100_000, &scorecards, &[]);
    assert_eq!(quotas.iter().sum::<usize>(), 100_000);
    assert!(quotas.iter().all(|&quota| quota != 0));
    assert!(quotas.iter().max().unwrap() - quotas.iter().min().unwrap() <= 1);
}

#[test]
fn premise_pairs_rank_marginal_coverage_per_semantic_cost() {
    let mut pairs = [
        PremisePair {
            left: 0,
            right: 1,
            weighted_union: 20,
            marginal_gain: 10,
            semantic_ops: 100,
        },
        PremisePair {
            left: 0,
            right: 2,
            weighted_union: 12,
            marginal_gain: 2,
            semantic_ops: 4,
        },
    ];
    pairs.sort_unstable_by(premise_pair_cmp);
    assert_eq!((pairs[0].left, pairs[0].right), (0, 2));
}

fn frozen_batch_inputs() -> (FeatureBatch, EvolutionIdentity, Vec<EvolutionSeed>) {
    let batch = FeatureBatch {
        presentation: "cascade".into(),
        problem: "all-positive".into(),
        fields: vec!["x".into()].into_boxed_slice(),
        generator: None,
        row_ids: (0..4096).collect::<Vec<_>>().into_boxed_slice(),
        weights: (0..4096)
            .map(|row| 1 + row % 7)
            .collect::<Vec<_>>()
            .into_boxed_slice(),
        expected: vec![u64::MAX; 64].into_boxed_slice(),
        values: vec![0; 4096].into_boxed_slice(),
    };
    let identity = EvolutionIdentity {
        code_commit: "test".into(),
        presentation_hash: "0".repeat(64),
        presentation: batch.presentation.clone(),
        problem: batch.problem.clone(),
        fields: batch.fields.clone(),
        generator: None,
    };
    let seeds = (0..256)
        .map(|value| EvolutionSeed {
            plan: PlanSpec {
                schema: super::super::PLAN_SCHEMA.into(),
                name: "threshold".into(),
                role: super::super::PlanRole::Diagnostic,
                output: super::super::PlanOutput::Predicate,
                scope: None,
                program: vec![
                    PlanOp::Field { name: "x".into() },
                    PlanOp::Const { value },
                    PlanOp::Ge,
                ],
            },
            parent_hash: None,
            source_hash: None,
            source_evidence: None,
            operator: "seed",
        })
        .collect();
    (batch, identity, seeds)
}

fn frozen_batch_evolution(
    byte_limit: u64,
    generations: usize,
    max_candidates: usize,
    track_allocations: bool,
    beam: usize,
) -> (Value, Vec<u8>, ergodis_test_alloc::AllocationEvents) {
    let (batch, identity, seeds) = frozen_batch_inputs();
    let temporary = tempfile::tempdir().unwrap();
    let run = || {
        run_evolution(
            Arc::new(batch),
            identity,
            seeds,
            Vec::new(),
            File::create(temporary.path().join("evidence.jsonl")).unwrap(),
            frozen_evolution_bounds(byte_limit, generations, max_candidates, beam),
            Arc::new(EvolutionProgress::new()),
        )
        .unwrap()
    };
    let (summary, allocations) = if track_allocations {
        ergodis_test_alloc::measure_allocations(run)
    } else {
        (run(), ergodis_test_alloc::AllocationEvents::default())
    };
    let evidence = std::fs::read(temporary.path().join("evidence.jsonl")).unwrap();
    (summary, evidence, allocations)
}

#[test]
fn generation_reuses_frozen_batch_for_many_candidates() {
    let (summary, evidence, _) = frozen_batch_evolution(4 * 1024 * 1024, 1, 256, false, 1);
    assert_eq!(
        blake3::hash(&evidence).to_hex().as_str(),
        "77ac2b2064ede08e7ba0183b59f36a187e5241f22acce73c33bcc8b20fc5ee68"
    );
    assert_eq!(summary["tested"], 256);
    assert_eq!(summary["cascade_rejections"], 255);
    assert_eq!(summary["rows_evaluated"], 4096 + 255 * 64);
}

#[test]
fn evidence_limits_preserve_candidate_order_and_work() {
    for (byte_limit, generations, max_candidates, hash, tested, rows, duplicates) in [
        (
            9000,
            1,
            256,
            "c104b9d154a5245a9552b9d443a5b5b74bea96792e3aeb9d968eb29a69b540bf",
            0,
            4096,
            0,
        ),
        (
            12000,
            1,
            256,
            "e0c0f9b30d32baafccda7545225c883688e14091a502da41457776299e1a784b",
            5,
            4416,
            0,
        ),
        (
            50000,
            1,
            256,
            "2761382511bf3fdf2101af83861d25a2d6a9899c0c0add505e6a1d96184672c0",
            77,
            9024,
            0,
        ),
        (
            4 * 1024 * 1024,
            3,
            512,
            "b8b8a5a19e9a4ae708dfe4da5d1471a10077b472bcc1185a40f4b43c4c71d253",
            274,
            69952,
            6,
        ),
    ] {
        let (summary, evidence, allocations) =
            frozen_batch_evolution(byte_limit, generations, max_candidates, true, 1);
        assert!(evidence.len() as u64 <= byte_limit);
        assert_eq!(blake3::hash(&evidence).to_hex().as_str(), hash);
        assert_eq!(summary["tested"], tested);
        assert_eq!(summary["rows_evaluated"], rows);
        assert_eq!(summary["structural_rejections"], duplicates);
        assert_eq!(allocations, ergodis_test_alloc::AllocationEvents::default());
    }
}

#[test]
fn candidate_batches_refuse_exhausted_storage_before_evaluation() {
    let input = include_bytes!("../../../../../tests/fixtures/control_campaign_tiny.jsonl");
    let batch = FeatureBatch::read_jsonl_from(
        &input[..],
        crate::scalar::FeatureBatchReadLimits {
            max_rows: 8,
            max_cells: 32,
            max_bytes: 4096,
            max_line_bytes: 2048,
        },
    )
    .unwrap();
    let mut plan = selector_parent("candidate", "seed").plan;
    plan.schema = super::super::PLAN_SCHEMA.into();
    plan.name = "constant".into();
    plan.program.push(PlanOp::Bool { value: true });
    let pending = vec![PendingCandidate {
        plan,
        parent_hash: None,
        source_hash: None,
        source_evidence: Some("\"\\\n".repeat(10000)),
        source_target_class: None,
        operator: "seed",
    }];
    let mut pending = pending.into_iter();
    let (candidates, duplicates, error) = prepare_candidates(
        &mut pending,
        &mut BTreeSet::new(),
        &batch.fields,
        0,
        0..1,
        u64::MAX,
        || false,
    );
    assert_eq!(duplicates, 0);
    assert!(error.is_none());
    let plan_record = serde_json::to_value(&candidates[0].pending.plan).unwrap();
    let record = candidates[0].record(0, 2, 2, None, &plan_record);
    assert!(serde_json::to_vec(&record).unwrap().len() as u64 <= candidates[0].record_bound);
    let prepared = batch.prepare_evaluation().with_binary_outcomes();
    let mut keys = Vec::with_capacity(2);
    let mut events = Vec::new();
    let cancelled = AtomicBool::new(false);
    assert!(evaluate_candidate_batch(
        &prepared,
        &candidates,
        &mut keys,
        1,
        &mut events,
        &cancelled
    )
    .is_err());
    assert!(keys.is_empty() && events.is_empty());
    let mut events = Vec::with_capacity(1);
    let (_, allocations) = ergodis_test_alloc::measure_allocations(|| {
        for _ in 0..256 {
            keys.clear();
            events.clear();
            evaluate_candidate_batch(
                &prepared,
                &candidates,
                &mut keys,
                1,
                &mut events,
                &cancelled,
            )
            .unwrap();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].examined, batch.rows());
        }
    });
    assert_eq!(allocations, ergodis_test_alloc::AllocationEvents::default());
    assert!(evaluate_candidate_batch(
        &prepared,
        &candidates,
        &mut keys,
        1,
        &mut events,
        &cancelled
    )
    .is_err());
    assert_eq!(events.len(), 1);
}

#[test]
fn prepared_generation_allocates_nothing_during_candidate_evaluation() {
    let (_, _, allocations) = frozen_batch_evolution(4 * 1024 * 1024, 1, 256, true, 1);
    assert_eq!(allocations, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn preparation_respects_tight_evidence_budget() {
    let (batch, _, seeds) = frozen_batch_inputs();
    let mut pending = seeds
        .into_iter()
        .map(PendingCandidate::from)
        .collect::<Vec<_>>()
        .into_iter();
    let mut structural = BTreeSet::new();
    let (prepared, duplicates, error) = prepare_candidates(
        &mut pending,
        &mut structural,
        &batch.fields,
        0,
        0..256,
        9000,
        || false,
    );
    assert!(error.is_none());
    assert_eq!(duplicates, 0);
    assert_eq!(prepared.len(), 1);
    assert_eq!(pending.len(), 255);
    assert_eq!(structural.len(), 1);
}

#[test]
fn preparation_stops_when_cancelled() {
    let (batch, _, seeds) = frozen_batch_inputs();
    let mut pending = seeds
        .into_iter()
        .map(PendingCandidate::from)
        .collect::<Vec<_>>()
        .into_iter();
    let mut structural = BTreeSet::new();
    let mut checks = 0;
    let (prepared, duplicates, error) = prepare_candidates(
        &mut pending,
        &mut structural,
        &batch.fields,
        0,
        0..256,
        u64::MAX,
        || {
            checks += 1;
            checks == 4
        },
    );
    assert!(error.is_none());
    assert_eq!(duplicates, 0);
    assert_eq!(checks, 4);
    assert_eq!(prepared.len(), 1);
    assert_eq!(prepared[0].pending.plan.name, "evolve-g0-c0");
    assert_eq!(pending.len(), 255);
    assert_eq!(structural.len(), 1);
}

#[test]
fn semantic_projection_preserves_canonical_identity() {
    let (_, _, seeds) = frozen_batch_inputs();
    let plan = &seeds[0].plan;
    let mut bytes = Vec::new();
    semantic_plan_bytes(plan, &mut bytes).unwrap();
    assert_eq!(bytes, br#"{"output":"predicate","program":[{"name":"x","op":"field"},{"op":"const","value":0},{"op":"ge"}],"role":"diagnostic","scope":null}"#);
    let mut renamed = plan.clone();
    renamed.name = "another name".into();
    let mut projected = vec![0; 8192];
    semantic_plan_bytes(&renamed, &mut projected).unwrap();
    assert_eq!(projected, bytes);
    assert_eq!(
        semantic_plan_hash(&renamed).unwrap(),
        semantic_plan_hash(plan).unwrap()
    );
    let mut variants = vec![plan.clone(); 4];
    variants[0].role = super::super::PlanRole::Ordering;
    variants[1].output = super::super::PlanOutput::Score;
    variants[2].scope = Some(PlanScope {
        field: "x".into(),
        mask: 1,
    });
    variants[3].program[1] = PlanOp::Const { value: 1 };
    for variant in &variants {
        semantic_plan_bytes(variant, &mut projected).unwrap();
        assert_ne!(projected, bytes);
    }
    let mut escaped = plan.clone();
    escaped.program[0] = PlanOp::Field {
        name: "\0\"\\\nλ".into(),
    };
    escaped.scope = Some(PlanScope {
        field: "\"\\\nλ".into(),
        mask: u64::MAX,
    });
    variants.push(escaped);
    variants.push(renamed);
    variants.extend(seeds.into_iter().map(|seed| seed.plan));
    let corpus: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/plan_semantics.json"
    ))
    .unwrap();
    for case in corpus["cases"].as_array().unwrap() {
        variants.push(serde_json::from_value(case["plan"].clone()).unwrap());
    }
    for variant in variants {
        // The independent oracle retains the previous Value-based encoding.
        let expected = serde_json::to_vec(&json!({
            "role": variant.role,
            "output": variant.output,
            "scope": &variant.scope,
            "program": &variant.program,
        }))
        .unwrap();
        semantic_plan_bytes(&variant, &mut projected).unwrap();
        assert_eq!(projected, expected, "{}", variant.name);
        assert_eq!(
            semantic_plan_hash(&variant).unwrap(),
            blake3::hash(&expected).to_hex().as_str(),
            "{}",
            variant.name
        );
    }
}

#[test]
fn wide_candidate_beam_preserves_ties() {
    let (summary, _, _) = frozen_batch_evolution(4 * 1024 * 1024, 1, 256, false, 64);
    assert_eq!(summary["tested"], 256);
    assert_eq!(summary["rows_evaluated"], 4096 * 256);
}

fn frozen_evolution_bounds(
    byte_limit: u64,
    generations: usize,
    max_candidates: usize,
    beam: usize,
) -> EvolutionBounds {
    EvolutionBounds {
        generations,
        beam,
        max_candidates,
        byte_limit,
        target_fields: Box::new([]),
        target_profile: None,
        target_profile_mailbox: Arc::new(Mutex::new(None)),
    }
}

#[test]
fn cancellation_does_not_publish_a_buffered_generation() {
    struct CancelOnWrite {
        bytes: Vec<u8>,
        progress: Arc<EvolutionProgress>,
        cancellation_offset: Option<usize>,
    }
    impl Write for CancelOnWrite {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.bytes.extend_from_slice(bytes);
            if self.cancellation_offset.is_none() {
                self.cancellation_offset = Some(self.bytes.len());
                self.progress.cancel();
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let (batch, identity, seeds) = frozen_batch_inputs();
    let progress = Arc::new(EvolutionProgress::new());
    let mut writer = CancelOnWrite {
        bytes: Vec::new(),
        progress: progress.clone(),
        cancellation_offset: None,
    };
    let summary = run_evolution(
        Arc::new(batch),
        identity,
        seeds,
        Vec::new(),
        &mut writer,
        frozen_evolution_bounds(4 * 1024 * 1024, 1, 256, 1),
        progress,
    )
    .unwrap();
    let offset = writer.cancellation_offset.unwrap();
    let records_after_cancellation = writer.bytes[offset..]
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice::<Value>(line).unwrap())
        .filter(|record| record.get("generation").is_some())
        .count();
    assert!(
        records_after_cancellation <= 1,
        "{records_after_cancellation} records published after cancellation"
    );
    assert!(summary["tested"].as_u64().unwrap() < 256);
}
