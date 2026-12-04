use super::*;
use crate::control::ProposalDeadlines;

fn limits() -> ProposalSessionLimits {
    ProposalSessionLimits {
        allowed_roles: ProposalRole::Heuristic.mask() | ProposalRole::NecessaryReduction.mask(),
        expires_ms: 1_000,
        maximum_queries: 3,
        maximum_outstanding: 2,
        maximum_revisions: 2,
        maximum_work_units: 12,
        maximum_return_bytes: 120,
    }
}

fn key(request: u64) -> ProposalIdempotencyKey {
    ProposalIdempotencyKey::new("session", request, [request as u8; 32]).unwrap()
}

fn spec(
    request: u64,
    role: ProposalRole,
    cost_units: u64,
    max_return_bytes: u64,
) -> ProposalTicketSpec {
    ProposalTicketSpec {
        key: key(request),
        request_schema: [5; 32],
        request_blake3: [request as u8; 32],
        request_bytes: 17,
        proposer_id: 3,
        role,
        deadlines: ProposalDeadlines::new(100, 500, 900, 700).unwrap(),
        cost_units,
        max_return_bytes,
    }
}

#[test]
fn reservations_are_idempotent_bounded_and_not_refunded() {
    let mut session = ProposalSession::new([1; 32], [7; 32], limits(), 10).unwrap();
    assert_eq!(
        session.reserve(spec(1, ProposalRole::Heuristic, 5, 50), 11),
        Ok(ProposalSessionReservation::Created)
    );
    assert_eq!(
        session.reserve(spec(1, ProposalRole::Heuristic, 5, 50), 11),
        Ok(ProposalSessionReservation::Existing {
            status: ProposalSessionQueryStatus::Outstanding
        })
    );
    assert_eq!(
        session.reserve(spec(1, ProposalRole::Heuristic, 6, 50), 11),
        Err(ProposalSessionError::IdentityConflict)
    );
    assert_eq!(
        session.reserve(spec(2, ProposalRole::Ordering, 1, 1), 12),
        Err(ProposalSessionError::ForbiddenRole)
    );
    assert_eq!(
        session.reserve(spec(2, ProposalRole::NecessaryReduction, 6, 60), 12),
        Ok(ProposalSessionReservation::Created)
    );
    assert_eq!(
        session.reserve(spec(3, ProposalRole::Heuristic, 1, 1), 13),
        Err(ProposalSessionError::OutstandingCapacity)
    );
    assert_eq!(session.settle(key(1), 14), Ok(true));
    assert_eq!(session.settle(key(1), 14), Ok(false));
    assert_eq!(
        session.reserve(spec(3, ProposalRole::Heuristic, 2, 10), 15),
        Err(ProposalSessionError::WorkBudget)
    );
    assert_eq!(
        session.reserve(spec(3, ProposalRole::Heuristic, 1, 11), 15),
        Err(ProposalSessionError::ReturnByteBudget)
    );
    assert_eq!(
        session.reserve(spec(3, ProposalRole::Heuristic, 1, 10), 15),
        Ok(ProposalSessionReservation::Created)
    );
    assert_eq!(session.snapshot().charged_work_units, 12);
}

#[test]
fn restore_recomputes_every_redundant_counter() {
    let mut session = ProposalSession::new([1; 32], [9; 32], limits(), 10).unwrap();
    session
        .reserve(spec(1, ProposalRole::Heuristic, 5, 50), 11)
        .unwrap();
    session.settle(key(1), 12).unwrap();
    session
        .reserve(spec(2, ProposalRole::NecessaryReduction, 6, 60), 13)
        .unwrap();
    session
        .reserve_revision([3; 32], ProposalRole::NecessaryReduction, 13)
        .unwrap();
    let snapshot = session.snapshot();
    assert!(ProposalSession::restore(snapshot.clone(), 13).is_ok());

    let mut forged = snapshot.clone();
    forged.outstanding = 0;
    assert_eq!(
        ProposalSession::restore(forged, 13).unwrap_err(),
        ProposalSessionError::InvalidSnapshot
    );
    let mut duplicate = snapshot;
    duplicate.queries.push(duplicate.queries[0]);
    duplicate.charged_work_units += duplicate.queries[0].spec.cost_units;
    duplicate.charged_return_bytes += duplicate.queries[0].spec.max_return_bytes;
    assert_eq!(
        ProposalSession::restore(duplicate, 13).unwrap_err(),
        ProposalSessionError::InvalidSnapshot
    );
}

#[test]
fn expiry_and_clock_reversal_fail_closed() {
    assert_eq!(
        ProposalSession::new([1; 32], [0; 32], limits(), 1_001).unwrap_err(),
        ProposalSessionError::Expired
    );
    let mut session = ProposalSession::new([1; 32], [0; 32], limits(), 10).unwrap();
    assert_eq!(
        session.reserve(spec(1, ProposalRole::Heuristic, 1, 1), 9),
        Err(ProposalSessionError::ClockReversed)
    );
    assert_eq!(
        session.reserve(spec(1, ProposalRole::Heuristic, 1, 1), 1_001),
        Err(ProposalSessionError::Expired)
    );
}

#[test]
fn proposal_revisions_are_role_bound_and_idempotent() {
    let mut session = ProposalSession::new([1; 32], [0; 32], limits(), 10).unwrap();
    assert_eq!(
        session.reserve_revision([1; 32], ProposalRole::Heuristic, 11),
        Ok(ProposalRevisionReservation::Created)
    );
    assert_eq!(
        session.reserve_revision([1; 32], ProposalRole::Heuristic, 11),
        Ok(ProposalRevisionReservation::Existing)
    );
    assert_eq!(
        session.reserve_revision([1; 32], ProposalRole::NecessaryReduction, 11),
        Err(ProposalSessionError::IdentityConflict)
    );
    assert_eq!(
        session.reserve_revision([2; 32], ProposalRole::Ordering, 12),
        Err(ProposalSessionError::ForbiddenRole)
    );
    session
        .reserve_revision([2; 32], ProposalRole::NecessaryReduction, 12)
        .unwrap();
    assert_eq!(
        session.reserve_revision([3; 32], ProposalRole::Heuristic, 13),
        Err(ProposalSessionError::RevisionCapacity)
    );
}
