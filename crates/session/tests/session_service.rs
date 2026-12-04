use ergodis_session::campaign::{CampaignSpec, Command};
use ergodis_session::service::{
    ApplyRequest, CampaignId, CreateRequest, Envelope, ReadRequest, Response, RestoreRequest,
    ServiceError, ServiceLimits, SessionId, SessionService,
};
use serde_json::{json, Value};

fn envelope(id: u32) -> Envelope {
    Envelope {
        schema: 1,
        session_id: SessionId("generation-a".into()),
        request_id: id,
    }
}

fn spec() -> CampaignSpec {
    let corpus: Value =
        serde_json::from_str(include_str!("fixtures/campaign_semantics.json")).unwrap();
    let mut spec: CampaignSpec =
        serde_json::from_value(corpus["cases"][0]["spec"].clone()).unwrap();
    spec.limits.max_events = 128;
    spec
}

fn service(limits: ServiceLimits) -> SessionService {
    SessionService::new(SessionId("generation-a".into()), limits).unwrap()
}

fn create(id: u32, name: &str) -> CreateRequest {
    CreateRequest {
        envelope: envelope(id),
        campaign_id: CampaignId(name.into()),
        spec: spec(),
    }
}

fn read(id: u32, name: &str) -> ReadRequest {
    ReadRequest {
        envelope: envelope(id),
        campaign_id: CampaignId(name.into()),
    }
}

fn apply(id: u32, revision: u32, command: Command) -> ApplyRequest {
    ApplyRequest {
        envelope: envelope(id),
        campaign_id: CampaignId("c".into()),
        expected_revision: revision,
        command,
    }
}

#[test]
fn retries_preserve_original_responses_and_separate_operation_identity() {
    let mut s = service(ServiceLimits::default());
    let first = s.create(create(1, "c")).unwrap();
    let paused = s.apply(apply(2, 0, Command::Cancel)).unwrap();
    assert_eq!(s.create(create(1, "c")).unwrap(), first);
    assert_eq!(s.apply(apply(2, 0, Command::Cancel)).unwrap(), paused);
    assert!(matches!(
        s.apply(apply(2, 0, Command::Resume)),
        Err(ServiceError::RequestConflict)
    ));
    let snapshot = s.snapshot(read(3, "c")).unwrap();
    assert!(matches!(
        s.checkpoint(read(3, "c")),
        Err(ServiceError::RequestConflict)
    ));
    assert_eq!(s.snapshot(read(3, "c")).unwrap(), snapshot);
    let Response::Campaign(view) = snapshot else {
        panic!("snapshot response")
    };
    assert_eq!(view.revision, 1);
    assert_eq!(view.snapshot.candidate_revision, 0);
}

#[test]
fn stale_revisions_and_generations_do_not_mutate_campaigns() {
    let mut s = service(ServiceLimits::default());
    s.create(create(1, "c")).unwrap();
    let mut stale = apply(2, 0, Command::Cancel);
    stale.envelope.session_id = SessionId("previous-generation".into());
    assert!(matches!(s.apply(stale), Err(ServiceError::Session)));
    assert!(matches!(
        s.apply(apply(3, 1, Command::Cancel)),
        Err(ServiceError::Revision)
    ));
    let Response::Campaign(view) = s.snapshot(read(4, "c")).unwrap() else {
        panic!("snapshot response")
    };
    assert_eq!(view.revision, 0);
    assert_eq!(
        view.snapshot.phase,
        ergodis_session::campaign::Phase::Active
    );
}

#[test]
fn evicted_request_ids_never_reexecute_and_capacity_rejects_before_creation() {
    let mut s = service(ServiceLimits {
        max_cached_requests: 1,
        max_campaigns: 1,
        ..ServiceLimits::default()
    });
    s.create(create(1, "c")).unwrap();
    s.apply(apply(2, 0, Command::Cancel)).unwrap();
    assert!(matches!(
        s.create(create(1, "c")),
        Err(ServiceError::ResyncRequired)
    ));
    assert!(matches!(
        s.create(create(3, "another")),
        Err(ServiceError::Limits)
    ));
    assert!(matches!(
        s.snapshot(read(4, "another")),
        Err(ServiceError::Missing)
    ));
    let Response::Campaign(view) = s.snapshot(read(5, "c")).unwrap() else {
        panic!("snapshot response")
    };
    assert_eq!(view.revision, 1);
}

#[test]
fn rejected_command_preserves_the_retained_retry_window() {
    let mut s = service(ServiceLimits {
        max_cached_requests: 1,
        ..ServiceLimits::default()
    });
    let created = s.create(create(1, "c")).unwrap();
    let mut invalid = spec().initial_candidate;
    invalid.parameters.value = 2;
    assert!(matches!(
        s.apply(apply(2, 0, Command::Propose { candidate: invalid })),
        Err(ServiceError::Campaign(_))
    ));
    assert_eq!(s.create(create(1, "c")).unwrap(), created);
}

#[test]
fn restore_is_replay_with_a_fresh_service_revision_and_retry_identity() {
    let mut s = service(ServiceLimits::default());
    s.create(create(1, "c")).unwrap();
    s.apply(apply(2, 0, Command::Cancel)).unwrap();
    let Response::Checkpoint(checkpoint) = s.checkpoint(read(3, "c")).unwrap() else {
        panic!("checkpoint response")
    };
    let request = RestoreRequest {
        envelope: envelope(4),
        campaign_id: CampaignId("restored".into()),
        checkpoint: checkpoint.checkpoint,
    };
    let restored = s.restore(request.clone()).unwrap();
    assert_eq!(s.restore(request).unwrap(), restored);
    let Response::Campaign(view) = restored else {
        panic!("restored response")
    };
    assert_eq!(view.revision, 0);
    assert_eq!(
        view.snapshot.phase,
        ergodis_session::campaign::Phase::Cancelled
    );
}

#[test]
fn raw_json_preflight_and_schema_reject_untrusted_frames() {
    let mut s = service(ServiceLimits {
        max_request_bytes: 1024,
        ..ServiceLimits::default()
    });
    assert!(matches!(
        s.dispatch_json(&vec![b' '; 1025]),
        Err(ServiceError::RequestLimit)
    ));
    assert!(matches!(
        s.dispatch_json(br#"{"operation":"InstallAdmission"}"#),
        Err(ServiceError::Json(_))
    ));
    let unknown = json!({"operation":"Capabilities","envelope":envelope(1),"authority":true});
    assert!(matches!(
        s.dispatch_json(&serde_json::to_vec(&unknown).unwrap()),
        Err(ServiceError::Json(_))
    ));
    let mut wrong = envelope(2);
    wrong.schema = 2;
    let request = json!({"operation":"Capabilities","envelope":wrong});
    assert!(matches!(
        s.dispatch_json(&serde_json::to_vec(&request).unwrap()),
        Err(ServiceError::Session)
    ));
}

#[test]
fn serialized_service_runs_the_independent_campaign_corpus() {
    let corpus: Value =
        serde_json::from_str(include_str!("fixtures/campaign_semantics.json")).unwrap();
    for case in corpus["cases"].as_array().unwrap() {
        let mut s = service(ServiceLimits::default());
        let create = json!({"operation":"Create", "envelope":envelope(0), "campaign_id":"c", "spec":case["spec"]});
        s.dispatch_json(&serde_json::to_vec(&create).unwrap())
            .unwrap();
        for (index, (command, expected)) in case["commands"]
            .as_array()
            .unwrap()
            .iter()
            .zip(case["expected"].as_array().unwrap())
            .enumerate()
        {
            let request = json!({"operation":"Apply", "envelope":envelope(index as u32 + 1), "campaign_id":"c", "expected_revision":index as u32,"command":command});
            let bytes = serde_json::to_vec(&request).unwrap();
            let response = s.dispatch_json(&bytes).unwrap();
            assert_eq!(s.dispatch_json(&bytes).unwrap(), response);
            let parsed: Response = serde_json::from_str(&response).unwrap();
            let Response::Applied(applied) = parsed else {
                panic!("apply response")
            };
            assert_eq!(applied.revision, index as u32 + 1);
            let snapshot = applied.transition.snapshot;
            let projection = json!({
                "outcome":applied.transition.outcome, "candidate_revision":snapshot.candidate_revision,
                "phase":snapshot.phase, "evidence":snapshot.evidence, "admitted":snapshot.receipt.is_some(),
                "spent_assignments":snapshot.spent_assignments, "spent_cell_updates":snapshot.spent_cell_updates,
                "executions":snapshot.executions,
                "result":snapshot.result.as_ref().map(|r|json!({"candidate_revision":r.candidate_revision,"coverage":r.coverage,"cost":r.cost})),
                "cost":snapshot.result.as_ref().and_then(|r|r.cost), "coverage":snapshot.result.as_ref().map(|r|r.coverage)
            });
            for (key, expected) in expected.as_object().unwrap() {
                assert_eq!(
                    &projection[key], expected,
                    "{} step {index} field {key}",
                    case["name"]
                );
            }
            if let Some(run) = snapshot.result {
                assert_eq!(
                    run.transitions.parse::<u64>().unwrap().to_string(),
                    run.transitions
                );
            }
            if let Some(receipt) = snapshot.receipt {
                assert_eq!(
                    receipt
                        .examined_assignments
                        .parse::<u64>()
                        .unwrap()
                        .to_string(),
                    receipt.examined_assignments
                );
                assert_eq!(
                    receipt
                        .feasible_assignments
                        .parse::<u64>()
                        .unwrap()
                        .to_string(),
                    receipt.feasible_assignments
                );
            }
        }
    }
}
