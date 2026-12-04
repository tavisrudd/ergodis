use super::*;

fn spec(session: &str, request: u64, proposer_id: u16) -> ProposalTicketSpec {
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
        proposer_id,
        role: ProposalRole::ExactTransport,
        deadlines: ProposalDeadlines::new(100, 500, 900, 700).unwrap(),
        cost_units: 10,
        max_return_bytes: 1_024,
    }
}

#[test]
fn retry_attempt_exhaustion_keeps_snapshot_restorable() {
    let mut ticket = spec("session", 1, 1);
    ticket.deadlines = ProposalDeadlines::new(1000, 1000, 1000, 1000).unwrap();
    let key = ticket.key;
    let mut ledger = ProposalTicketLedger::new(1).unwrap();
    ledger.submit(ticket, 0).unwrap();
    let mut final_action = RetryAction::DoNotRetry;
    for attempt in 0..=u8::MAX {
        let now = u64::from(attempt) * 2;
        assert_eq!(
            ledger.claim(key, now).unwrap(),
            ProposalTicketClaim::Started { attempt }
        );
        final_action = ledger
            .record_failure(
                key,
                ProposalFailureReport {
                    attempt,
                    failure: ProposalFailureClass::BackendCrash,
                    retry_policy: RetryPolicy {
                        maximum_retries: 0,
                        base_delay_ms: 1,
                        maximum_delay_ms: 1,
                    },
                    observed_ms: now + 1,
                    provider_retry_after_ms: None,
                    jitter_word: 0,
                },
            )
            .unwrap();
    }
    let snapshot = ledger.snapshot();
    let restored = ProposalTicketLedger::restore(snapshot.clone(), 1, 511)
        .expect("a state produced through public transitions must survive restore");
    assert_eq!(restored.snapshot(), snapshot);
    for action in [
        RetryAction::CircuitOpen { until_ms: 512 },
        RetryAction::RetryAt { not_before_ms: 512 },
    ] {
        let mut invalid = snapshot.clone();
        invalid.tickets[0].status = ProposalTicketStatus::TerminalFailure {
            attempt: u8::MAX,
            failure: ProposalFailureClass::BackendCrash,
            action,
            failed_ms: 511,
        };
        assert!(matches!(
            ProposalTicketLedger::restore(invalid, 1, 511),
            Err(ProposalTicketError::InvalidSnapshot)
        ));
    }
    assert_eq!(final_action, RetryAction::DoNotRetry);
    assert!(matches!(
        ledger.get(key).unwrap().status,
        ProposalTicketStatus::TerminalFailure {
            attempt: u8::MAX,
            action: RetryAction::DoNotRetry,
            ..
        }
    ));
}

#[test]
fn submission_is_idempotent_and_rejects_identity_reuse() {
    let mut ledger = ProposalTicketLedger::new(1).unwrap();
    let first = spec("session", 1, 7);
    assert_eq!(
        ledger.submit(first, 10),
        Ok(ProposalTicketSubmission::Created)
    );
    assert_eq!(
        ledger.submit(first, 20),
        Ok(ProposalTicketSubmission::Existing)
    );
    assert_eq!(ledger.len(), 1);
    assert_eq!(
        ledger.submit(
            ProposalTicketSpec {
                proposer_id: 8,
                ..first
            },
            20
        ),
        Err(ProposalTicketError::IdentityConflict)
    );
    assert_eq!(
        ledger.submit(spec("session", 2, 7), 20),
        Err(ProposalTicketError::Capacity)
    );
}

#[test]
fn retry_wait_and_completion_follow_absolute_deadlines() {
    let mut ledger = ProposalTicketLedger::new(4).unwrap();
    let ticket = spec("session", 1, 7);
    ledger.submit(ticket, 10).unwrap();
    assert_eq!(
        ledger.claim(ticket.key, 20),
        Ok(ProposalTicketClaim::Started { attempt: 0 })
    );
    let policy = RetryPolicy {
        maximum_retries: 2,
        base_delay_ms: 50,
        maximum_delay_ms: 100,
    };
    assert_eq!(
        ledger.record_failure(
            ticket.key,
            ProposalFailureReport {
                attempt: 0,
                failure: ProposalFailureClass::ProviderRateLimit,
                retry_policy: policy,
                observed_ms: 30,
                provider_retry_after_ms: Some(100),
                jitter_word: 0,
            },
        ),
        Ok(RetryAction::RetryAt { not_before_ms: 100 })
    );
    assert_eq!(
        ledger.record_failure(
            ticket.key,
            ProposalFailureReport {
                attempt: 0,
                failure: ProposalFailureClass::ProviderRateLimit,
                retry_policy: policy,
                observed_ms: 31,
                provider_retry_after_ms: Some(400),
                jitter_word: u64::MAX,
            },
        ),
        Ok(RetryAction::RetryAt { not_before_ms: 100 })
    );
    assert_eq!(
        ledger.claim(ticket.key, 99),
        Ok(ProposalTicketClaim::Deferred { not_before_ms: 100 })
    );
    assert_eq!(
        ledger.claim(ticket.key, 100),
        Ok(ProposalTicketClaim::Started { attempt: 1 })
    );
    let digest = *blake3::hash(b"result").as_bytes();
    assert_eq!(
        ledger.complete(ticket.key, 0, digest, 100, 110),
        Err(ProposalTicketError::InvalidTransition)
    );
    ledger.complete(ticket.key, 1, digest, 100, 120).unwrap();
    ledger.complete(ticket.key, 1, digest, 100, 121).unwrap();
    assert_eq!(
        ledger.complete(ticket.key, 0, digest, 100, 121),
        Err(ProposalTicketError::IdentityConflict)
    );
    assert!(matches!(
        ledger.get(ticket.key).unwrap().status,
        ProposalTicketStatus::Ready {
            attempt: 1,
            result_blake3,
            ..
        } if result_blake3 == digest
    ));
    assert_eq!(
        ledger.admission_result(ticket.key, 700),
        Ok(ProposalReadyResult {
            result_blake3: digest,
            result_bytes: 100,
        })
    );
    assert!(matches!(
        ledger.admission_result(ticket.key, 701),
        Err(ProposalTicketError::Deadline(DeadlineExceeded {
            stage: DeadlineStage::Admission,
            ..
        }))
    ));
    assert!(ledger.result(ticket.key, 701).is_ok());
    assert!(matches!(
        ledger.result(ticket.key, 901),
        Err(ProposalTicketError::Deadline(DeadlineExceeded {
            stage: DeadlineStage::ResultRetention,
            ..
        }))
    ));
    assert!(matches!(
        ledger.get(ticket.key).unwrap().status,
        ProposalTicketStatus::Expired {
            stage: DeadlineStage::ResultRetention,
            ..
        }
    ));
}

#[test]
fn cancellation_and_terminal_failures_are_idempotent() {
    let mut ledger = ProposalTicketLedger::new(4).unwrap();
    let cancelled = spec("session", 1, 7);
    ledger.submit(cancelled, 10).unwrap();
    assert_eq!(ledger.cancel(cancelled.key, 20), Ok(true));
    assert_eq!(ledger.cancel(cancelled.key, 21), Ok(false));

    let failed = spec("session", 2, 7);
    ledger.submit(failed, 10).unwrap();
    ledger.claim(failed.key, 20).unwrap();
    let action = ledger
        .record_failure(
            failed.key,
            ProposalFailureReport {
                attempt: 0,
                failure: ProposalFailureClass::SemanticRejection,
                retry_policy: RetryPolicy {
                    maximum_retries: 2,
                    base_delay_ms: 50,
                    maximum_delay_ms: 100,
                },
                observed_ms: 30,
                provider_retry_after_ms: None,
                jitter_word: 0,
            },
        )
        .unwrap();
    assert_eq!(action, RetryAction::DoNotRetry);
    assert_eq!(
        ledger.record_failure(
            failed.key,
            ProposalFailureReport {
                attempt: 0,
                failure: ProposalFailureClass::SemanticRejection,
                retry_policy: RetryPolicy {
                    maximum_retries: 2,
                    base_delay_ms: 50,
                    maximum_delay_ms: 100,
                },
                observed_ms: 31,
                provider_retry_after_ms: None,
                jitter_word: 99,
            },
        ),
        Ok(RetryAction::DoNotRetry)
    );
    assert!(matches!(
        ledger.get(failed.key).unwrap().status,
        ProposalTicketStatus::TerminalFailure {
            failure: ProposalFailureClass::SemanticRejection,
            ..
        }
    ));
}

#[test]
fn restore_rejects_duplicate_and_impossible_state() {
    let mut ledger = ProposalTicketLedger::new(4).unwrap();
    let ticket = spec("session", 1, 7);
    ledger.submit(ticket, 10).unwrap();
    ledger.claim(ticket.key, 20).unwrap();
    let snapshot = ledger.snapshot();
    assert_eq!(
        ProposalTicketLedger::restore(snapshot.clone(), 4, 20)
            .unwrap()
            .get(ticket.key),
        ledger.get(ticket.key)
    );
    assert!(ProposalTicketLedger::restore(snapshot.clone(), 3, 20).is_err());

    let mut duplicate = snapshot.clone();
    duplicate.tickets.push(duplicate.tickets[0]);
    assert!(ProposalTicketLedger::restore(duplicate, 4, 20).is_err());

    let mut impossible = snapshot;
    impossible.tickets[0].status = ProposalTicketStatus::RetryWait {
        failed_attempt: 0,
        next_attempt: 1,
        not_before_ms: 501,
        failure: ProposalFailureClass::TransientTransport,
        retry_action: RetryAction::RetryAt { not_before_ms: 501 },
    };
    assert!(ProposalTicketLedger::restore(impossible, 4, 501).is_err());

    let mut queued = ProposalTicketLedger::new(4).unwrap();
    let queued_ticket = spec("queued", 1, 7);
    queued.submit(queued_ticket, 10).unwrap();
    let restored = ProposalTicketLedger::restore(queued.snapshot(), 4, 101).unwrap();
    assert!(matches!(
        restored.get(queued_ticket.key).unwrap().status,
        ProposalTicketStatus::Expired {
            stage: DeadlineStage::Queue,
            ..
        }
    ));
}

#[test]
fn deadline_and_clock_fail_closed() {
    let mut ledger = ProposalTicketLedger::new(4).unwrap();
    let ticket = spec("session", 1, 7);
    assert!(matches!(
        ledger.submit(ticket, 101),
        Err(ProposalTicketError::Deadline(_))
    ));
    ledger.submit(ticket, 10).unwrap();
    ledger.claim(ticket.key, 20).unwrap();
    assert_eq!(
        ledger.complete(ticket.key, 0, [0; 32], 2_048, 30),
        Err(ProposalTicketError::ResultTooLarge)
    );
    assert_eq!(
        ledger.cancel(ticket.key, 19),
        Err(ProposalTicketError::ClockReversed)
    );
}
