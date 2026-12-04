use super::*;
use crate::control::{ProposalDeadlines, ProposalSessionLimits, ProposalSessionQueryStatus};

fn limits() -> ProposalSessionLimits {
    ProposalSessionLimits {
        allowed_roles: ProposalRole::Heuristic.mask(),
        expires_ms: 1_000,
        maximum_queries: 4,
        maximum_outstanding: 2,
        maximum_revisions: 2,
        maximum_work_units: 20,
        maximum_return_bytes: 200,
    }
}

fn key(request: u64) -> ProposalIdempotencyKey {
    ProposalIdempotencyKey::new("durable-session", request, [request as u8; 32]).unwrap()
}

fn spec(request: u64) -> ProposalTicketSpec {
    ProposalTicketSpec {
        key: key(request),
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
fn reservations_and_terminal_state_survive_restart() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("session");
    let session = ProposalSession::new([1; 32], [7; 32], limits(), 10).unwrap();
    {
        let mut store = ProposalSessionStore::create(&root, session).unwrap();
        assert_eq!(store.root(), root);
        assert_eq!(
            store.reserve(spec(1), 11).unwrap(),
            ProposalSessionReservation::Created
        );
        assert!(store.settle(key(1), 12).unwrap());
        store
            .reserve_revision([3; 32], ProposalRole::Heuristic, 13)
            .unwrap();
    }
    fs::write(
        root.join(format!(".tmp-{}-0000000000000064", std::process::id())),
        b"crash-leftover",
    )
    .unwrap();
    let mut store = ProposalSessionStore::open(&root, [1; 32], [7; 32], 20).unwrap();
    assert_eq!(
        store.session().unwrap().get(key(1)).unwrap().status,
        ProposalSessionQueryStatus::Settled
    );
    assert_eq!(
        store.reserve(spec(1), 20).unwrap(),
        ProposalSessionReservation::Existing {
            status: ProposalSessionQueryStatus::Settled
        }
    );
    assert_eq!(store.session().unwrap().usage().charged_work_units, 5);
}

#[test]
fn corrupt_snapshot_and_loose_permissions_fail_closed() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("session");
    let session = ProposalSession::new([1; 32], [7; 32], limits(), 10).unwrap();
    drop(ProposalSessionStore::create(&root, session).unwrap());
    fs::write(root.join(SNAPSHOT_FILE), b"not json").unwrap();
    assert!(ProposalSessionStore::open(&root, [1; 32], [7; 32], 20).is_err());
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        ProposalSessionStore::open(&root, [1; 32], [7; 32], 20),
        Err(ProposalSessionStoreError::InvalidStore)
    ));
}

#[test]
fn store_is_bound_to_session_and_source() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("session");
    let session = ProposalSession::new([1; 32], [7; 32], limits(), 10).unwrap();
    drop(ProposalSessionStore::create(&root, session).unwrap());
    assert!(matches!(
        ProposalSessionStore::open(&root, [2; 32], [7; 32], 20),
        Err(ProposalSessionStoreError::InvalidStore)
    ));
    assert!(matches!(
        ProposalSessionStore::open(&root, [1; 32], [8; 32], 20),
        Err(ProposalSessionStoreError::InvalidStore)
    ));
}

#[test]
fn persistence_failure_poisons_without_publishing_reservation() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("session");
    let session = ProposalSession::new([1; 32], [7; 32], limits(), 10).unwrap();
    let mut store = ProposalSessionStore::create(&root, session).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o500)).unwrap();
    assert!(matches!(
        store.reserve(spec(1), 11),
        Err(ProposalSessionStoreError::Io(_))
    ));
    assert!(matches!(
        store.reserve(spec(2), 12),
        Err(ProposalSessionStoreError::Poisoned)
    ));
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    drop(store);
    let restored = ProposalSessionStore::open(&root, [1; 32], [7; 32], 20).unwrap();
    assert!(restored.session().unwrap().get(key(1)).is_none());
}
