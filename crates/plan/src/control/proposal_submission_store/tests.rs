use super::*;
use crate::control::{
    ProposalDeadlines, ProposalFailureClass, ProposalRole, ProposalSessionLimits,
    ProposalTicketSpec, RetryPolicy,
};

fn session() -> ProposalSession {
    ProposalSession::new(
        [1; 32],
        [2; 32],
        ProposalSessionLimits {
            allowed_roles: ProposalRole::Heuristic.mask(),
            expires_ms: 1_000,
            maximum_queries: 4,
            maximum_outstanding: 2,
            maximum_revisions: 2,
            maximum_work_units: 40,
            maximum_return_bytes: 400,
        },
        10,
    )
    .unwrap()
}

fn spec(request: u64) -> ProposalTicketSpec {
    ProposalTicketSpec {
        key: ProposalIdempotencyKey::new("submission", request, [request as u8; 32]).unwrap(),
        request_schema: [5; 32],
        request_blake3: [request as u8; 32],
        request_bytes: 17,
        proposer_id: 3,
        role: ProposalRole::Heuristic,
        deadlines: ProposalDeadlines::new(100, 500, 900, 700).unwrap(),
        cost_units: 5,
        max_return_bytes: 50,
    }
}

#[test]
fn complete_lifecycle_survives_restart() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("submissions");
    let ticket = spec(1);
    {
        let mut store = ProposalSubmissionStore::create(&root, session(), 4).unwrap();
        assert_eq!(
            store.submit(ticket, 11).unwrap(),
            ProposalTicketSubmission::Created
        );
        assert_eq!(
            store.claim(ticket.key, 12).unwrap(),
            ProposalTicketClaim::Started { attempt: 0 }
        );
        store.complete(ticket.key, 0, [9; 32], 12, 13).unwrap();
    }
    let mut restored = ProposalSubmissionStore::open(&root, [1; 32], [2; 32], 4, 20).unwrap();
    assert_eq!(
        restored.session().unwrap().get(ticket.key).unwrap().status,
        ProposalSessionQueryStatus::Settled
    );
    assert_eq!(restored.result(ticket.key, 20).unwrap().result_bytes, 12);
    assert_eq!(
        restored.submit(ticket, 21).unwrap(),
        ProposalTicketSubmission::Existing
    );
    assert_eq!(restored.session().unwrap().usage().charged_work_units, 5);
}

#[test]
fn reservation_without_ticket_is_reconciled_after_restart() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("submissions");
    let ticket = spec(1);
    let mut store = ProposalSubmissionStore::create(&root, session(), 4).unwrap();
    store.session.reserve(ticket, 11).unwrap();
    drop(store);
    let restored = ProposalSubmissionStore::open(&root, [1; 32], [2; 32], 4, 20).unwrap();
    assert_eq!(
        restored.tickets().get(ticket.key).unwrap().status,
        ProposalTicketStatus::Queued
    );
}

#[test]
fn ticket_without_reservation_is_rejected() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("submissions");
    let ticket = spec(1);
    let mut store = ProposalSubmissionStore::create(&root, session(), 4).unwrap();
    store.tickets.submit(ticket, 11).unwrap();
    drop(store);
    assert!(matches!(
        ProposalSubmissionStore::open(&root, [1; 32], [2; 32], 4, 20),
        Err(ProposalSubmissionStoreError::InvalidStore)
    ));
}

#[test]
fn terminal_ticket_without_session_settlement_is_reconciled() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("submissions");
    let ticket = spec(1);
    let mut store = ProposalSubmissionStore::create(&root, session(), 4).unwrap();
    store.submit(ticket, 11).unwrap();
    store.tickets.claim(ticket.key, 12).unwrap();
    store
        .tickets
        .complete(ticket.key, 0, [9; 32], 12, 13)
        .unwrap();
    drop(store);
    let restored = ProposalSubmissionStore::open(&root, [1; 32], [2; 32], 4, 20).unwrap();
    assert_eq!(
        restored.session().unwrap().get(ticket.key).unwrap().status,
        ProposalSessionQueryStatus::Settled
    );
}

#[test]
fn claim_expiry_and_terminal_failure_settle_session_quota() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("expiry");
    let expired = spec(1);
    let mut store = ProposalSubmissionStore::create(&root, session(), 4).unwrap();
    store.submit(expired, 11).unwrap();
    assert!(matches!(
        store.claim(expired.key, 101).unwrap(),
        ProposalTicketClaim::Terminal {
            status: ProposalTicketStatus::Expired { .. }
        }
    ));
    assert_eq!(
        store.session().unwrap().get(expired.key).unwrap().status,
        ProposalSessionQueryStatus::Settled
    );

    let failed = spec(2);
    store.submit(failed, 102).unwrap_err();
    let mut failed = failed;
    failed.deadlines = ProposalDeadlines::new(200, 500, 900, 700).unwrap();
    store.submit(failed, 102).unwrap();
    store.claim(failed.key, 103).unwrap();
    let report = ProposalFailureReport {
        attempt: 0,
        failure: ProposalFailureClass::Malformed,
        retry_policy: RetryPolicy {
            maximum_retries: 2,
            base_delay_ms: 10,
            maximum_delay_ms: 20,
        },
        observed_ms: 104,
        provider_retry_after_ms: None,
        jitter_word: 0,
    };
    assert_eq!(
        store.record_failure(failed.key, report, 105).unwrap(),
        RetryAction::DoNotRetry
    );
    assert_eq!(
        store.session().unwrap().get(failed.key).unwrap().status,
        ProposalSessionQueryStatus::Settled
    );
}
