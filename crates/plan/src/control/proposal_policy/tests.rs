use super::*;

#[test]
fn proposer_idempotency_keys_bind_the_full_logical_request() {
    let payload = *blake3::hash(b"canonical request").as_bytes();
    let key = ProposalIdempotencyKey::new("session-a", 7, payload).unwrap();
    assert_eq!(
        key,
        ProposalIdempotencyKey::new("session-a", 7, payload).unwrap()
    );
    assert_ne!(
        key,
        ProposalIdempotencyKey::new("session-b", 7, payload).unwrap()
    );
    assert_ne!(
        key,
        ProposalIdempotencyKey::new("session-a", 8, payload).unwrap()
    );
    assert_ne!(
        key,
        ProposalIdempotencyKey::new(
            "session-a",
            7,
            *blake3::hash(b"different request").as_bytes(),
        )
        .unwrap()
    );
    assert_eq!(key.to_hex().len(), 64);
    assert_eq!(key.as_bytes().len(), 32);
    assert!(ProposalIdempotencyKey::new("", 7, payload).is_err());
    assert!(ProposalIdempotencyKey::new("session-a", 0, payload).is_err());
    assert!(ProposalIdempotencyKey::new(&"s".repeat(257), 7, payload).is_err());
    let typed = ProposalIdempotencyKey::new_typed("session-a", 7, [1; 32], payload).unwrap();
    assert_eq!(
        typed,
        ProposalIdempotencyKey::new_typed("session-a", 7, [1; 32], payload).unwrap()
    );
    assert_ne!(
        typed,
        ProposalIdempotencyKey::new_typed("session-a", 7, [2; 32], payload).unwrap()
    );
}

#[test]
fn token_bucket_refills_persists_and_reports_retry() {
    let config = TokenBucketConfig {
        capacity: 10,
        refill_units: 2,
        refill_period_ms: 1_000,
    };
    let mut bucket = TokenBucket::full(config, 100).unwrap();
    bucket.try_take(100, 9).unwrap();
    assert_eq!(
        bucket.try_take(100, 2),
        Err(TokenBucketError::RateLimited(RateLimit {
            remaining: 1,
            retry_at_ms: 600,
        }))
    );
    assert_eq!(bucket.remaining(600).unwrap(), 2);
    let restored = TokenBucket::restore(config, bucket.snapshot(), 1_100).unwrap();
    assert_eq!(restored.state.tokens, 3);
    let before = bucket.snapshot();
    assert_eq!(
        bucket.try_take(599, 1),
        Err(TokenBucketError::ClockReversed)
    );
    assert_eq!(bucket.snapshot(), before);
}

#[test]
fn hierarchical_token_charges_are_all_or_none() {
    let config = TokenBucketConfig {
        capacity: 10,
        refill_units: 1,
        refill_period_ms: 1_000,
    };
    let mut buckets = [
        TokenBucket::full(config, 0).unwrap(),
        TokenBucket::full(config, 0).unwrap(),
    ];
    buckets[1].try_take(0, 9).unwrap();
    assert_eq!(
        charge_token_buckets(&mut buckets, &[4, 2], 0),
        Err(HierarchicalTokenBucketError::Bucket {
            bucket_index: 1,
            source: TokenBucketError::RateLimited(RateLimit {
                remaining: 1,
                retry_at_ms: 1_000,
            }),
        })
    );
    assert_eq!(buckets[0].snapshot().tokens, 10);
    assert_eq!(buckets[1].snapshot().tokens, 1);
    charge_token_buckets(&mut buckets, &[4, 1], 0).unwrap();
    assert_eq!(buckets[0].snapshot().tokens, 6);
    assert_eq!(buckets[1].snapshot().tokens, 0);
    assert_eq!(
        charge_token_buckets(&mut buckets, &[1], 0),
        Err(HierarchicalTokenBucketError::ShapeMismatch)
    );
}

#[test]
fn retry_policy_is_typed_bounded_and_deadline_aware() {
    let policy = RetryPolicy {
        maximum_retries: 4,
        base_delay_ms: 250,
        maximum_delay_ms: 30_000,
    };
    assert_eq!(
        policy.decide(
            ProposalFailureClass::SemanticRejection,
            0,
            1_000,
            10_000,
            None,
            7,
        ),
        RetryAction::DoNotRetry
    );
    assert_eq!(
        policy.decide(
            ProposalFailureClass::ProviderRateLimit,
            1,
            1_000,
            10_000,
            Some(4_000),
            3,
        ),
        RetryAction::RetryAt {
            not_before_ms: 4_000
        }
    );
    assert_eq!(
        policy.decide(
            ProposalFailureClass::TransientTransport,
            1,
            9_900,
            10_000,
            Some(10_100),
            3,
        ),
        RetryAction::DoNotRetry
    );
}

#[test]
fn absolute_deadlines_distinguish_operation_stages() {
    let deadlines = ProposalDeadlines::new(100, 200, 400, 300).unwrap();
    assert_eq!(deadlines.check(DeadlineStage::Queue, 100), Ok(()));
    assert_eq!(
        deadlines.check(DeadlineStage::Queue, 101),
        Err(DeadlineExceeded {
            stage: DeadlineStage::Queue,
            deadline_ms: 100,
        })
    );
    assert_eq!(deadlines.check(DeadlineStage::Execution, 150), Ok(()));
    assert!(ProposalDeadlines::new(200, 100, 400, 300).is_err());
    assert!(ProposalDeadlines::new(100, 300, 400, 200).is_err());
}

#[test]
fn circuit_breaker_ignores_semantic_rejection_and_allows_one_probe() {
    let mut breaker = CircuitBreaker::new(CircuitBreakerConfig {
        failure_threshold: 2,
        base_open_ms: 100,
        maximum_open_ms: 800,
    })
    .unwrap();
    breaker.record_failure(ProposalFailureClass::SemanticRejection, 10);
    breaker.record_failure(ProposalFailureClass::ProviderRateLimit, 10);
    breaker.record_failure(ProposalFailureClass::QueueTimeout, 10);
    assert_eq!(breaker.permit(10), CircuitPermit::Normal);
    breaker.record_failure(ProposalFailureClass::BackendCrash, 20);
    breaker.record_failure(ProposalFailureClass::BackendCrash, 30);
    assert_eq!(
        breaker.permit(40),
        CircuitPermit::Denied { retry_at_ms: 130 }
    );
    assert_eq!(breaker.permit(130), CircuitPermit::HalfOpenProbe);
    let snapshot = breaker.snapshot();
    let mut restored = CircuitBreaker::restore(breaker.config, snapshot, 130).unwrap();
    assert_eq!(
        restored.permit(130),
        CircuitPermit::Denied {
            retry_at_ms: u64::MAX
        }
    );
    restored.record_success();
    assert_eq!(restored.permit(131), CircuitPermit::Normal);
    assert!(CircuitBreaker::restore(
        breaker.config,
        CircuitBreakerSnapshot {
            consecutive_failures: 0,
            open_count: 0,
            open_until_ms: 0,
            half_open_claimed: true,
        },
        131,
    )
    .is_err());
    assert!(CircuitBreaker::restore(
        breaker.config,
        CircuitBreakerSnapshot {
            consecutive_failures: 0,
            open_count: 1,
            open_until_ms: 200,
            half_open_claimed: false,
        },
        131,
    )
    .is_err());
}

fn candidate(id: u16, cost: u64, gain: u64) -> ProposalCandidate {
    ProposalCandidate {
        id,
        required_context: 1,
        supported_roles: ProposalRole::ExactTransport.mask(),
        admission_probability_ppm: 500_000,
        operational_success_probability_ppm: 1_000_000,
        expected_exact_work_gain: gain,
        cross_instance_reuse_ppm: 1_000_000,
        estimated_cost_units: cost,
        estimated_return_bytes: 1_000,
        exploration_bonus: 0,
        available_tokens: 1_000,
        in_flight: 0,
        concurrency_limit: 1,
        retry_not_before_ms: 0,
        estimated_wall_ms: 10,
        circuit_open_until_ms: 0,
    }
}

#[test]
fn selector_prices_value_and_filters_ineligible_proposers() {
    let context = ProposalSelectionContext {
        available_context: 1,
        requested_role: ProposalRole::ExactTransport,
        remaining_cost_units: 1_000,
        remaining_return_bytes: 2_000,
        now_ms: 100,
        deadline_ms: 200,
    };
    let cheap = candidate(2, 10, 100);
    let expensive = candidate(1, 100, 500);
    assert_eq!(
        select_proposer(&[expensive, cheap], context)
            .unwrap()
            .unwrap()
            .id,
        2
    );

    let mut blocked = cheap;
    blocked.circuit_open_until_ms = 101;
    assert_eq!(select_proposer(&[blocked], context).unwrap(), None);

    let mut backed_off = cheap;
    backed_off.retry_not_before_ms = 101;
    assert_eq!(select_proposer(&[backed_off], context).unwrap(), None);

    let mut too_slow = cheap;
    too_slow.estimated_wall_ms = 101;
    assert_eq!(select_proposer(&[too_slow], context).unwrap(), None);

    let mut unreliable = cheap;
    unreliable.operational_success_probability_ppm = 10_000;
    assert_eq!(
        select_proposer(&[unreliable, expensive], context)
            .unwrap()
            .unwrap()
            .id,
        1
    );

    let mut exploratory = expensive;
    exploratory.exploration_bonus = 1_000;
    assert_eq!(
        select_proposer(&[cheap, exploratory], context)
            .unwrap()
            .unwrap()
            .id,
        1
    );

    assert!(select_proposer(&[cheap, cheap], context).is_err());
    let mut zero = cheap;
    zero.admission_probability_ppm = 0;
    zero.exploration_bonus = 0;
    assert_eq!(select_proposer(&[zero], context).unwrap(), None);

    let mut huge_left = candidate(3, u64::MAX, u64::MAX);
    let mut huge_right = candidate(4, u64::MAX - 1, u64::MAX);
    for candidate in [&mut huge_left, &mut huge_right] {
        candidate.available_tokens = u64::MAX;
        candidate.estimated_return_bytes = 0;
    }
    let huge_context = ProposalSelectionContext {
        remaining_cost_units: u64::MAX,
        remaining_return_bytes: u64::MAX,
        ..context
    };
    assert!(select_proposer(&[huge_left, huge_right], huge_context).is_err());
}
