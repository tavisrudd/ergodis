use super::*;

const CONFIG: ProposalRateStoreConfig = ProposalRateStoreConfig {
    campaign: TokenBucketConfig {
        capacity: 4,
        refill_units: 4,
        refill_period_ms: 1_000,
    },
    provider: TokenBucketConfig {
        capacity: 2,
        refill_units: 2,
        refill_period_ms: 1_000,
    },
    session: TokenBucketConfig {
        capacity: 2,
        refill_units: 2,
        refill_period_ms: 1_000,
    },
    circuit: CircuitBreakerConfig {
        failure_threshold: 2,
        base_open_ms: 100,
        maximum_open_ms: 1_000,
    },
    maximum_providers: 2,
    maximum_sessions: 2,
};

#[test]
fn durable_charge_does_not_refill_on_reopen() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("rates");
    let session = "0123456789abcdef0123456789abcdef";
    let mut store = ProposalRateStore::create(&root, [7; 32], CONFIG, 10).unwrap();
    store.register_session(session, 10).unwrap();
    store.charge(session, 3, 10).unwrap();
    store.charge(session, 3, 10).unwrap();
    assert!(matches!(
        store.charge(session, 3, 10),
        Err(ProposalRateStoreError::Rate(message)) if message.contains("rate limited")
    ));
    drop(store);

    let mut reopened = ProposalRateStore::open(&root, [7; 32], CONFIG, 10).unwrap();
    assert!(matches!(
        reopened.charge(session, 3, 10),
        Err(ProposalRateStoreError::Rate(message)) if message.contains("rate limited")
    ));
    reopened.charge(session, 3, 510).unwrap();
}

#[test]
fn wrong_binding_and_duplicate_snapshot_entries_fail_closed() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("rates");
    let session = "0123456789abcdef0123456789abcdef";
    let mut store = ProposalRateStore::create(&root, [7; 32], CONFIG, 10).unwrap();
    store.register_session(session, 10).unwrap();
    drop(store);
    assert!(matches!(
        ProposalRateStore::open(&root, [8; 32], CONFIG, 10),
        Err(ProposalRateStoreError::InvalidStore)
    ));

    let path = root.join(SNAPSHOT_FILE);
    let mut snapshot: ProposalRateSnapshot = read_bounded_json(&path, MAX_SNAPSHOT_BYTES).unwrap();
    snapshot.sessions.push(snapshot.sessions[0].clone());
    fs::write(&path, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(
        ProposalRateStore::open(&root, [7; 32], CONFIG, 10),
        Err(ProposalRateStoreError::InvalidStore)
    ));
}

#[test]
fn provider_circuit_survives_reopen_and_persists_half_open_claim() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("rates");
    let session = "0123456789abcdef0123456789abcdef";
    let ticket = ProposalIdempotencyKey::new(session, 1, [3; 32]).unwrap();
    let mut store = ProposalRateStore::create(&root, [7; 32], CONFIG, 10).unwrap();
    store.register_session(session, 10).unwrap();
    store.charge(session, 3, 10).unwrap();
    store
        .record_provider_failure(3, ticket, ProposalFailureClass::BackendCrash, 10)
        .unwrap();
    assert_eq!(
        store.claim_provider_permit(3, ticket, 10).unwrap(),
        CircuitPermit::Normal
    );
    store
        .record_provider_failure(3, ticket, ProposalFailureClass::BackendCrash, 10)
        .unwrap();
    assert_eq!(
        store.claim_provider_permit(3, ticket, 10).unwrap(),
        CircuitPermit::Denied { retry_at_ms: 110 }
    );
    drop(store);

    let mut reopened = ProposalRateStore::open(&root, [7; 32], CONFIG, 110).unwrap();
    assert_eq!(
        reopened.claim_provider_permit(3, ticket, 110).unwrap(),
        CircuitPermit::HalfOpenProbe
    );
    drop(reopened);
    let mut reopened = ProposalRateStore::open(&root, [7; 32], CONFIG, 110).unwrap();
    assert_eq!(
        reopened.claim_provider_permit(3, ticket, 110).unwrap(),
        CircuitPermit::Denied {
            retry_at_ms: u64::MAX
        }
    );
    reopened.release_provider_ticket(3, ticket).unwrap();
    assert_eq!(
        reopened.claim_provider_permit(3, ticket, 110).unwrap(),
        CircuitPermit::HalfOpenProbe
    );
    reopened.record_provider_success(3, ticket).unwrap();
    assert_eq!(
        reopened.claim_provider_permit(3, ticket, 110).unwrap(),
        CircuitPermit::Normal
    );
}

#[test]
fn provider_rate_limit_defers_sibling_tickets_across_reopen() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("rates");
    let session = "0123456789abcdef0123456789abcdef";
    let first = ProposalIdempotencyKey::new(session, 1, [3; 32]).unwrap();
    let sibling = ProposalIdempotencyKey::new(session, 2, [4; 32]).unwrap();
    let mut store = ProposalRateStore::create(&root, [7; 32], CONFIG, 10).unwrap();
    store.register_session(session, 10).unwrap();
    store.charge(session, 3, 10).unwrap();
    store.defer_provider_until(3, 510, 10).unwrap();
    assert_eq!(
        store.preview_provider_permit(3, 509).unwrap(),
        CircuitPermit::Denied { retry_at_ms: 510 }
    );
    assert_eq!(
        store.claim_provider_permit(3, first, 509).unwrap(),
        CircuitPermit::Denied { retry_at_ms: 510 }
    );
    drop(store);

    let mut reopened = ProposalRateStore::open(&root, [7; 32], CONFIG, 509).unwrap();
    assert_eq!(
        reopened.claim_provider_permit(3, sibling, 509).unwrap(),
        CircuitPermit::Denied { retry_at_ms: 510 }
    );
    assert_eq!(
        reopened.claim_provider_permit(3, sibling, 510).unwrap(),
        CircuitPermit::Normal
    );
}
