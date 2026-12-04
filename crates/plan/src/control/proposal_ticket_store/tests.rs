use super::*;
use crate::control::{
    DeadlineStage, ProposalDeadlines, ProposalFailureClass, ProposalRole, ProposalTicketStatus,
    RetryPolicy,
};

fn spec(session: &str, request: u64) -> ProposalTicketSpec {
    ProposalTicketSpec {
        key: ProposalIdempotencyKey::new(
            session,
            request,
            *blake3::hash(b"canonical payload").as_bytes(),
        )
        .unwrap(),
        request_schema: [5; 32],
        request_blake3: *blake3::hash(b"canonical payload").as_bytes(),
        request_bytes: 17,
        proposer_id: 3,
        role: ProposalRole::ExactTransport,
        deadlines: ProposalDeadlines::new(100, 500, 900, 700).unwrap(),
        cost_units: 10,
        max_return_bytes: 1_024,
    }
}

#[test]
fn transitions_survive_restart_and_duplicate_callbacks() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("tickets");
    let ticket = spec("session", 1);
    {
        let mut store = ProposalTicketStore::create(&root, 8).unwrap();
        assert_eq!(store.root(), root);
        assert_eq!(
            store.submit(ticket, 10).unwrap(),
            ProposalTicketSubmission::Created
        );
        assert_eq!(
            store.claim(ticket.key, 20).unwrap(),
            ProposalTicketClaim::Started { attempt: 0 }
        );
        let report = ProposalFailureReport {
            attempt: 0,
            failure: ProposalFailureClass::TransientTransport,
            retry_policy: RetryPolicy {
                maximum_retries: 2,
                base_delay_ms: 50,
                maximum_delay_ms: 100,
            },
            observed_ms: 30,
            provider_retry_after_ms: None,
            jitter_word: 50,
        };
        assert_eq!(
            store.record_failure(ticket.key, report).unwrap(),
            RetryAction::RetryAt { not_before_ms: 80 }
        );
        assert_eq!(
            store.record_failure(ticket.key, report).unwrap(),
            RetryAction::RetryAt { not_before_ms: 80 }
        );
    }
    fs::write(
        root.join(TICKETS_DIRECTORY)
            .join(format!(".tmp-{}-0000000000000064", std::process::id())),
        b"crash-leftover",
    )
    .unwrap();
    {
        let mut store = ProposalTicketStore::open(&root, 8, 40).unwrap();
        assert_eq!(
            store.claim(ticket.key, 79).unwrap(),
            ProposalTicketClaim::Deferred { not_before_ms: 80 }
        );
        assert_eq!(
            store.claim(ticket.key, 80).unwrap(),
            ProposalTicketClaim::Started { attempt: 1 }
        );
        let digest = *blake3::hash(b"result").as_bytes();
        store.complete(ticket.key, 1, digest, 12, 90).unwrap();
        store.complete(ticket.key, 1, digest, 12, 91).unwrap();
    }
    let mut restored = ProposalTicketStore::open(&root, 8, 100).unwrap();
    assert!(matches!(
        restored.ledger().get(ticket.key).unwrap().status,
        ProposalTicketStatus::Ready { attempt: 1, .. }
    ));
    assert_eq!(restored.result(ticket.key, 100).unwrap().result_bytes, 12);
}

#[test]
fn restore_pins_capacity_and_persists_deadline_expiry() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("tickets");
    let ticket = spec("session", 1);
    let mut store = ProposalTicketStore::create(&root, 8).unwrap();
    store.submit(ticket, 10).unwrap();
    drop(store);
    assert!(ProposalTicketStore::open(&root, 7, 20).is_err());
    let restored = ProposalTicketStore::open(&root, 8, 101).unwrap();
    assert!(matches!(
        restored.ledger().get(ticket.key).unwrap().status,
        ProposalTicketStatus::Expired {
            stage: DeadlineStage::Queue,
            ..
        }
    ));
    drop(restored);
    let restored_again = ProposalTicketStore::open(&root, 8, 102).unwrap();
    assert!(matches!(
        restored_again.ledger().get(ticket.key).unwrap().status,
        ProposalTicketStatus::Expired { .. }
    ));
}

#[test]
fn corrupt_or_misnamed_ticket_fails_closed() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("tickets");
    let ticket = spec("session", 1);
    let mut store = ProposalTicketStore::create(&root, 8).unwrap();
    store.submit(ticket, 10).unwrap();
    drop(store);
    let original = root
        .join(TICKETS_DIRECTORY)
        .join(ticket_filename(ticket.key));
    let misnamed = root
        .join(TICKETS_DIRECTORY)
        .join(format!("{}.json", "0".repeat(64)));
    fs::rename(original, misnamed).unwrap();
    assert!(ProposalTicketStore::open(&root, 8, 20).is_err());
}

#[test]
fn persistence_failure_prevents_dispatch_and_poisons_store() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("tickets");
    let ticket = spec("session", 1);
    let mut store = ProposalTicketStore::create(&root, 8).unwrap();
    store.submit(ticket, 10).unwrap();
    let tickets_dir = root.join(TICKETS_DIRECTORY);
    fs::set_permissions(&tickets_dir, fs::Permissions::from_mode(0o500)).unwrap();
    assert!(matches!(
        store.claim(ticket.key, 20),
        Err(ProposalTicketStoreError::Io(_))
    ));
    assert!(matches!(
        store.claim(ticket.key, 21),
        Err(ProposalTicketStoreError::Poisoned)
    ));
    fs::set_permissions(&tickets_dir, fs::Permissions::from_mode(0o700)).unwrap();
    drop(store);
    let restored = ProposalTicketStore::open(&root, 8, 30).unwrap();
    assert_eq!(
        restored.ledger().get(ticket.key).unwrap().status,
        ProposalTicketStatus::Queued
    );
}
