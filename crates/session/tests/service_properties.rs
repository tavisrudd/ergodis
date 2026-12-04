use ergodis_session::campaign::{CampaignSpec, Command, Phase};
use ergodis_session::service::{
    ApplyRequest, CampaignId, CreateRequest, Envelope, ReadRequest, Response, ServiceError,
    ServiceLimits, SessionId, SessionService,
};
use proptest::prelude::*;
use serde_json::Value;

fn envelope(request_id: u32) -> Envelope {
    Envelope {
        schema: 1,
        session_id: SessionId("property-session".into()),
        request_id,
    }
}

proptest! {
    #[test]
    fn failed_retry_reservation_cannot_partially_apply(
        extra_bytes in prop_oneof![Just(0_usize), Just(4096), 0_usize..4096],
        name_length in 1_usize..=128,
    ) {
        let corpus: Value = serde_json::from_str(include_str!("fixtures/campaign_semantics.json")).unwrap();
        let spec: CampaignSpec = serde_json::from_value(corpus["cases"][0]["spec"].clone()).unwrap();
        // Use the advertised reservation bound, without predicting internal
        // encoding sizes or whether a particular valid budget admits a write.
        let mut probe = SessionService::new(SessionId("property-session".into()), ServiceLimits::default()).unwrap();
        let Response::Capabilities(capabilities) = probe.capabilities(envelope(0)).unwrap() else { panic!("capabilities") };
        let mut service = SessionService::new(SessionId("property-session".into()), ServiceLimits {
            max_cache_bytes: capabilities.max_response_bytes as usize + extra_bytes,
            ..ServiceLimits::default()
        }).unwrap();
        let campaign_id = CampaignId("c".repeat(name_length));
        let create = CreateRequest { envelope: envelope(0), campaign_id: campaign_id.clone(), spec };
        let original = match service.create(create.clone()) {
            Ok(response) => response,
            Err(ServiceError::CacheCapacity) => {
                prop_assert!(matches!(service.snapshot(ReadRequest {
                    envelope: envelope(1), campaign_id: campaign_id.clone(),
                }), Err(ServiceError::Missing)), "failed creation must leave no campaign");
                prop_assert!(matches!(service.create(create), Err(ServiceError::CacheCapacity)));
                return Ok(());
            }
            Err(error) => return Err(TestCaseError::fail(format!("unexpected creation error: {error:?}"))),
        };
        let Response::Campaign(before) = &original else { panic!("created campaign view") };
        prop_assert_eq!(before.revision, 0);
        prop_assert_eq!(before.snapshot.phase, Phase::Active);
        let apply = ApplyRequest { envelope: envelope(1), campaign_id: campaign_id.clone(), expected_revision: 0, command: Command::Cancel };
        let outcome = service.apply(apply.clone());
        let Response::Campaign(after) = service.snapshot(ReadRequest {
            envelope: envelope(2), campaign_id,
        }).unwrap() else { panic!("campaign snapshot") };
        match outcome {
            Ok(response) => {
                prop_assert_eq!(after.revision, 1);
                prop_assert_eq!(after.snapshot.phase, Phase::Cancelled);
                prop_assert_eq!(service.apply(apply).unwrap(), response);
            }
            Err(ServiceError::CacheCapacity) => {
                prop_assert_eq!(&after, before);
            }
            Err(error) => prop_assert!(false, "unexpected reservation error: {:?}", error),
        }
        prop_assert_eq!(service.create(create).unwrap(), original);
    }
}

proptest! {
    #[test]
    fn rejected_proposal_reservation_preserves_campaign(
        extra_bytes in 1000_usize..1500,
        parent_count in 12_usize..=16,
        parent_byte in 100_u8..=255,
    ) {
        let corpus: Value = serde_json::from_str(include_str!("fixtures/campaign_semantics.json")).unwrap();
        let spec: CampaignSpec = serde_json::from_value(corpus["cases"][0]["spec"].clone()).unwrap();
        let mut candidate = spec.initial_candidate.clone();
        candidate.parameter_origin.parents = vec![[parent_byte; 32]; parent_count];
        candidate.theorem_origin.parents = vec![[parent_byte; 32]; parent_count];
        candidate.identity().unwrap();
        let session = SessionId("property-session".into());
        let mut control = SessionService::new(session.clone(), ServiceLimits::default()).unwrap();
        let Response::Capabilities(capabilities) = control.capabilities(envelope(0)).unwrap() else { panic!("capabilities") };
        let mut service = SessionService::new(session, ServiceLimits {
            max_cache_bytes: capabilities.max_response_bytes as usize + extra_bytes,
            ..ServiceLimits::default()
        }).unwrap();
        let campaign_id = CampaignId("campaign".into());
        let create = CreateRequest { envelope: envelope(1), campaign_id: campaign_id.clone(), spec };
        let original = service.create(create.clone()).unwrap();
        control.create(create.clone()).unwrap();
        let apply = ApplyRequest { envelope: envelope(2), campaign_id: campaign_id.clone(), expected_revision: 0, command: Command::Propose { candidate } };
        // The proposal is valid and changes the unconstrained control. Only the
        // bounded service's retry reservation prevents its application.
        let Response::Applied(accepted) = control.apply(apply.clone()).unwrap() else { panic!("applied proposal") };
        prop_assert_eq!(accepted.revision, 1);
        prop_assert!(matches!(service.apply(apply.clone()), Err(ServiceError::CacheCapacity)));
        prop_assert!(matches!(service.apply(apply.clone()), Err(ServiceError::CacheCapacity)));
        prop_assert_eq!(service.snapshot(ReadRequest { envelope: envelope(3), campaign_id }).unwrap(), original.clone());
        prop_assert_eq!(service.create(create).unwrap(), original);
        prop_assert!(matches!(service.apply(apply), Err(ServiceError::ResyncRequired)));
    }
}
