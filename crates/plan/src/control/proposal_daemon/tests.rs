use super::*;
use crate::control::{ProposalRequestEncoding, ProposalRequestSchemaSpec};
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;

fn offer() -> ProposalSessionOpenRequest {
    ProposalSessionOpenRequest {
        allowed_roles: ProposalRole::Heuristic.mask(),
        ttl_ms: 60_000,
        maximum_queries: 4,
        maximum_outstanding: 2,
        maximum_revisions: 2,
        maximum_work_units: 40,
        maximum_return_bytes: 400,
    }
}

fn submit(session_id: &str) -> ProposalSubmitRequest {
    ProposalSubmitRequest {
        session_id: session_id.into(),
        request_id: 1,
        canonical_payload_blake3: blake3::hash(b"payload").to_hex().to_string(),
        request_bytes: 7,
        request_schema: ProposalRequestSchemaRegistry::standard().views()[0]
            .id
            .clone(),
        proposer_id: 3,
        role: ProposalRole::Heuristic,
        cost_units: 5,
        maximum_return_bytes: 50,
        queue_timeout_ms: 1_000,
        execution_timeout_ms: 2_000,
        admission_timeout_ms: 3_000,
        retention_timeout_ms: 4_000,
    }
}

fn stage_request(daemon: &ProposalDaemon, request: &ProposalSubmitRequest, payload: &[u8]) {
    assert_eq!(
        request.canonical_payload_blake3,
        blake3::hash(payload).to_hex().to_string()
    );
    assert_eq!(request.request_bytes, payload.len() as u64);
    let path = daemon.root.parent().unwrap().join(
        daemon
            .artifacts
            .request_upload_relative_path(&request.session_id, request.request_id)
            .unwrap(),
    );
    fs::write(&path, payload).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn typed_daemon_lifecycle_is_bounded_and_idempotent() {
    let temporary = tempfile::tempdir().unwrap();
    let mut daemon = ProposalDaemon::create(
        &temporary.path().join("proposals"),
        "run",
        "nonce",
        blake3::hash(b"source").to_hex().as_ref(),
    )
    .unwrap();
    let opened = daemon.open_session(offer()).unwrap();
    let request = submit(&opened.session_id);
    stage_request(&daemon, &request, b"payload");
    let submitted = daemon.submit(request).unwrap();
    assert_eq!(submitted.disposition, ProposalTicketSubmission::Created);
    assert_eq!(
        daemon
            .submit(submit(&opened.session_id))
            .unwrap()
            .disposition,
        ProposalTicketSubmission::Existing
    );
    let claim = daemon
        .claim(ProposalTicketRequest {
            session_id: opened.session_id.clone(),
            ticket_key: submitted.ticket_key.clone(),
        })
        .unwrap();
    assert!(matches!(
        claim.claim,
        ProposalTicketClaim::Started { attempt: 0 }
    ));
    assert_eq!(
        claim.request_schema,
        opened.request_schemas.first().cloned()
    );
    let upload = temporary
        .path()
        .join(claim.upload_relative_path.as_ref().unwrap());
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(upload)
        .unwrap();
    output.write_all(b"result").unwrap();
    output.sync_all().unwrap();
    let completed = daemon
        .complete(ProposalCompleteRequest {
            session_id: opened.session_id,
            ticket_key: submitted.ticket_key,
            attempt: 0,
        })
        .unwrap();
    assert_eq!(completed.usage.outstanding, 0);
    assert_eq!(completed.usage.charged_work_units, 5);
    assert_eq!(completed.artifact.unwrap().bytes, 6);
}

#[test]
fn schema_registry_gates_and_binds_streamed_requests() {
    let temporary = tempfile::tempdir().unwrap();
    let first = ProposalRequestSchemaSpec::new(
        "test.first",
        1,
        ProposalRequestEncoding::CanonicalCbor,
        7,
        ProposalRole::Heuristic.mask(),
        vec![3].into_boxed_slice(),
    )
    .unwrap();
    let second = ProposalRequestSchemaSpec::new(
        "test.second",
        1,
        ProposalRequestEncoding::TypedPlan,
        7,
        ProposalRole::Heuristic.mask(),
        vec![3].into_boxed_slice(),
    )
    .unwrap();
    let first_id = first.id().to_hex();
    let second_id = second.id().to_hex();
    let registry = ProposalRequestSchemaRegistry::new([first, second]).unwrap();
    let mut daemon = ProposalDaemon::create_with_request_schemas(
        &temporary.path().join("proposals"),
        "run",
        "nonce",
        blake3::hash(b"source").to_hex().as_ref(),
        registry,
    )
    .unwrap();
    let opened = daemon.open_session(offer()).unwrap();
    assert_eq!(opened.request_schemas.len(), 2);

    let mut rejected = submit(&opened.session_id);
    rejected.request_schema = "0".repeat(64);
    stage_request(&daemon, &rejected, b"payload");
    assert!(daemon.submit(rejected).is_err());
    assert_eq!(
        daemon
            .sessions
            .get(&opened.session_id)
            .unwrap()
            .store
            .session()
            .unwrap()
            .usage()
            .queries,
        0
    );

    let mut first_request = submit(&opened.session_id);
    first_request.request_schema = first_id;
    let first_submission = daemon.submit(first_request).unwrap();
    let mut second_request = submit(&opened.session_id);
    second_request.request_schema = second_id;
    stage_request(&daemon, &second_request, b"payload");
    let second_submission = daemon.submit(second_request).unwrap();
    assert_ne!(first_submission.ticket_key, second_submission.ticket_key);
    assert_ne!(
        first_submission.ticket.spec.request_schema,
        second_submission.ticket.spec.request_schema
    );
}

#[test]
fn oversized_offer_and_bad_timeout_order_fail_before_work() {
    let temporary = tempfile::tempdir().unwrap();
    let mut daemon = ProposalDaemon::create(
        &temporary.path().join("proposals"),
        "run",
        "nonce",
        blake3::hash(b"source").to_hex().as_ref(),
    )
    .unwrap();
    let mut too_large = offer();
    too_large.maximum_queries = MAX_EXTERNAL_SESSION_QUERIES + 1;
    assert!(daemon.open_session(too_large).is_err());
    let opened = daemon.open_session(offer()).unwrap();
    let mut invalid = submit(&opened.session_id);
    invalid.execution_timeout_ms = 500;
    assert!(daemon.submit(invalid).is_err());
    assert_eq!(
        daemon
            .sessions
            .get(&opened.session_id)
            .unwrap()
            .store
            .session()
            .unwrap()
            .usage()
            .queries,
        0
    );
}

#[test]
fn hierarchical_rate_charge_is_atomic_and_duplicates_are_free() {
    let temporary = tempfile::tempdir().unwrap();
    let mut daemon = ProposalDaemon::create(
        &temporary.path().join("proposals"),
        "run",
        "nonce",
        blake3::hash(b"source").to_hex().as_ref(),
    )
    .unwrap();
    let mut generous = offer();
    generous.maximum_queries = 20;
    generous.maximum_work_units = 200;
    generous.maximum_return_bytes = 2_000;
    let opened = daemon.open_session(generous).unwrap();
    let mut first = None;
    for request_id in 1..=16 {
        let mut request = submit(&opened.session_id);
        request.request_id = request_id;
        request.canonical_payload_blake3 =
            blake3::hash(&request_id.to_le_bytes()).to_hex().to_string();
        request.request_bytes = 8;
        stage_request(&daemon, &request, &request_id.to_le_bytes());
        let submitted = daemon.submit(request).unwrap();
        first.get_or_insert(submitted.clone());
        daemon
            .cancel(ProposalTicketRequest {
                session_id: opened.session_id.clone(),
                ticket_key: submitted.ticket_key,
            })
            .unwrap();
    }
    let mut limited = submit(&opened.session_id);
    limited.request_id = 17;
    limited.canonical_payload_blake3 = blake3::hash(b"seventeenth").to_hex().to_string();
    limited.request_bytes = 11;
    stage_request(&daemon, &limited, b"seventeenth");
    assert!(matches!(
        daemon.submit(limited),
        Err(ControlError::Invalid(message)) if message.contains("rate limited")
    ));

    let first = first.unwrap();
    let mut duplicate = submit(&opened.session_id);
    duplicate.canonical_payload_blake3 = blake3::hash(&1_u64.to_le_bytes()).to_hex().to_string();
    duplicate.request_bytes = 8;
    assert_eq!(
        daemon.submit(duplicate).unwrap().disposition,
        ProposalTicketSubmission::Existing
    );
    let mut changed = submit(&opened.session_id);
    changed.canonical_payload_blake3 = blake3::hash(&1_u64.to_le_bytes()).to_hex().to_string();
    changed.request_bytes = 8;
    changed.cost_units = 6;
    assert!(matches!(
        daemon.submit(changed),
        Err(ControlError::Invalid(message)) if message.contains("different resource envelope")
    ));
    assert_eq!(first.usage.charged_work_units, 5);
}

#[test]
fn repeated_backend_failures_open_provider_circuit_before_claim() {
    let temporary = tempfile::tempdir().unwrap();
    let mut daemon = ProposalDaemon::create(
        &temporary.path().join("proposals"),
        "run",
        "nonce",
        blake3::hash(b"source").to_hex().as_ref(),
    )
    .unwrap();
    let mut generous = offer();
    generous.maximum_queries = 8;
    generous.maximum_outstanding = 4;
    let opened = daemon.open_session(generous).unwrap();
    for request_id in 1..=3 {
        let mut request = submit(&opened.session_id);
        request.request_id = request_id;
        request.canonical_payload_blake3 =
            blake3::hash(&request_id.to_le_bytes()).to_hex().to_string();
        request.request_bytes = 8;
        stage_request(&daemon, &request, &request_id.to_le_bytes());
        let submitted = daemon.submit(request).unwrap();
        assert!(matches!(
            daemon
                .claim(ProposalTicketRequest {
                    session_id: opened.session_id.clone(),
                    ticket_key: submitted.ticket_key.clone(),
                })
                .unwrap()
                .claim,
            ProposalTicketClaim::Started { attempt: 0 }
        ));
        daemon
            .report_failure(ProposalFailureRequest {
                session_id: opened.session_id.clone(),
                ticket_key: submitted.ticket_key,
                attempt: 0,
                failure: ProposalFailureClass::BackendCrash,
                provider_retry_after_ms: None,
            })
            .unwrap();
    }
    let mut request = submit(&opened.session_id);
    request.request_id = 4;
    request.canonical_payload_blake3 = blake3::hash(b"fourth").to_hex().to_string();
    request.request_bytes = 6;
    stage_request(&daemon, &request, b"fourth");
    let submitted = daemon.submit(request).unwrap();
    assert!(matches!(
        daemon
            .claim(ProposalTicketRequest {
                session_id: opened.session_id,
                ticket_key: submitted.ticket_key,
            })
            .unwrap()
            .claim,
        ProposalTicketClaim::ProviderDeferred { .. }
    ));
}

#[test]
fn provider_retry_after_defers_sibling_ticket() {
    let temporary = tempfile::tempdir().unwrap();
    let mut daemon = ProposalDaemon::create(
        &temporary.path().join("proposals"),
        "run",
        "nonce",
        blake3::hash(b"source").to_hex().as_ref(),
    )
    .unwrap();
    let opened = daemon.open_session(offer()).unwrap();
    let first_request = submit(&opened.session_id);
    stage_request(&daemon, &first_request, b"payload");
    let first = daemon.submit(first_request).unwrap();
    assert!(matches!(
        daemon
            .claim(ProposalTicketRequest {
                session_id: opened.session_id.clone(),
                ticket_key: first.ticket_key.clone(),
            })
            .unwrap()
            .claim,
        ProposalTicketClaim::Started { attempt: 0 }
    ));
    let failure = daemon
        .report_failure(ProposalFailureRequest {
            session_id: opened.session_id.clone(),
            ticket_key: first.ticket_key,
            attempt: 0,
            failure: ProposalFailureClass::ProviderRateLimit,
            provider_retry_after_ms: Some(500),
        })
        .unwrap();
    let RetryAction::RetryAt { not_before_ms } = failure.action else {
        panic!("provider throttle should schedule a bounded retry");
    };

    let mut sibling_request = submit(&opened.session_id);
    sibling_request.request_id = 2;
    sibling_request.canonical_payload_blake3 = blake3::hash(b"sibling").to_hex().to_string();
    sibling_request.request_bytes = 7;
    stage_request(&daemon, &sibling_request, b"sibling");
    let sibling = daemon.submit(sibling_request).unwrap();
    assert_eq!(
        daemon
            .claim(ProposalTicketRequest {
                session_id: opened.session_id,
                ticket_key: sibling.ticket_key,
            })
            .unwrap()
            .claim,
        ProposalTicketClaim::ProviderDeferred {
            retry_at_ms: not_before_ms
        }
    );
}

#[test]
fn cancelling_half_open_probe_releases_exact_ticket_lease() {
    let temporary = tempfile::tempdir().unwrap();
    let mut daemon = ProposalDaemon::create(
        &temporary.path().join("proposals"),
        "run",
        "nonce",
        blake3::hash(b"source").to_hex().as_ref(),
    )
    .unwrap();
    let opened = daemon.open_session(offer()).unwrap();
    let request = submit(&opened.session_id);
    stage_request(&daemon, &request, b"payload");
    let first = daemon.submit(request).unwrap();
    let first_key = ProposalIdempotencyKey::from_hex(&first.ticket_key).unwrap();
    for _ in 0..3 {
        daemon
            .rate_store
            .record_provider_failure(3, first_key, ProposalFailureClass::BackendCrash, 0)
            .unwrap();
    }
    assert!(matches!(
        daemon
            .claim(ProposalTicketRequest {
                session_id: opened.session_id.clone(),
                ticket_key: first.ticket_key.clone(),
            })
            .unwrap()
            .claim,
        ProposalTicketClaim::Started { attempt: 0 }
    ));
    daemon
        .cancel(ProposalTicketRequest {
            session_id: opened.session_id.clone(),
            ticket_key: first.ticket_key,
        })
        .unwrap();

    let mut second_request = submit(&opened.session_id);
    second_request.request_id = 2;
    second_request.canonical_payload_blake3 = blake3::hash(b"second").to_hex().to_string();
    second_request.request_bytes = 6;
    stage_request(&daemon, &second_request, b"second");
    let second = daemon.submit(second_request).unwrap();
    assert!(matches!(
        daemon
            .claim(ProposalTicketRequest {
                session_id: opened.session_id,
                ticket_key: second.ticket_key,
            })
            .unwrap()
            .claim,
        ProposalTicketClaim::Started { attempt: 0 }
    ));
}
