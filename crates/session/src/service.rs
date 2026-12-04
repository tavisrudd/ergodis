//! Bounded synchronous session facade over portable campaigns.
//!
//! This module has no transport, persistence, clock, filesystem, or async
//! ownership. A host supplies one session generation and serializes requests.

use crate::campaign::{
    Campaign, CampaignError, CampaignSpec, Command, Outcome, RunReport, Snapshot, Transition,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use thiserror::Error;

pub const SERVICE_SCHEMA: u32 = 1;
const MAX_CAMPAIGNS: usize = 128;
const MAX_ID_BYTES: usize = 128;
const MAX_REQUEST_BYTES: usize = (8 << 20) + 4_096;
const MAX_CACHE_BYTES: usize = 18 << 20;
const MAX_CACHED_REQUESTS: usize = 128;
// Campaign v1 bounds labels, blocks, cells, records, and error strings; this
// leaves generous framing headroom while making post-mutation response failure
// impossible under accepted service limits.
const MAX_WIRE_RESPONSE_BYTES: usize = (8 << 20) + 4_096;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CampaignId(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub schema: u32,
    pub session_id: SessionId,
    pub request_id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceLimits {
    pub max_campaigns: usize,
    pub max_request_bytes: usize,
    pub max_cache_bytes: usize,
    pub max_cached_requests: usize,
}

impl Default for ServiceLimits {
    fn default() -> Self {
        Self {
            max_campaigns: 16,
            max_request_bytes: MAX_REQUEST_BYTES,
            max_cache_bytes: MAX_CACHE_BYTES,
            max_cached_requests: MAX_CACHED_REQUESTS,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateRequest {
    pub envelope: Envelope,
    pub campaign_id: CampaignId,
    pub spec: CampaignSpec,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyRequest {
    pub envelope: Envelope,
    pub campaign_id: CampaignId,
    pub expected_revision: u32,
    pub command: Command,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadRequest {
    pub envelope: Envelope,
    pub campaign_id: CampaignId,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoreRequest {
    pub envelope: Envelope,
    pub campaign_id: CampaignId,
    pub checkpoint: String,
}

/// Closed protocol-1 request set.  Hosts frame these JSON values; the service
/// never interprets transport operations or untyped operation names.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "operation", deny_unknown_fields)]
pub enum Request {
    Capabilities {
        envelope: Envelope,
    },
    Create {
        envelope: Envelope,
        campaign_id: CampaignId,
        spec: CampaignSpec,
    },
    Apply {
        envelope: Envelope,
        campaign_id: CampaignId,
        expected_revision: u32,
        command: Command,
    },
    Snapshot {
        envelope: Envelope,
        campaign_id: CampaignId,
    },
    Checkpoint {
        envelope: Envelope,
        campaign_id: CampaignId,
    },
    Restore {
        envelope: Envelope,
        campaign_id: CampaignId,
        checkpoint: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireRunReport {
    pub candidate_revision: u32,
    pub coverage: crate::campaign::RunCoverage,
    pub cost: Option<u32>,
    pub local_labels: Vec<Vec<u8>>,
    pub retained_labels: u32,
    pub transitions: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireReceipt {
    pub schema: u32,
    pub problem: [u8; 32],
    pub candidate: [u8; 32],
    pub checker: [u8; 32],
    pub contract: [u8; 32],
    pub examined_assignments: String,
    pub feasible_assignments: String,
    pub retained_labels: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireSnapshot {
    pub candidate_revision: u32,
    pub candidate: [u8; 32],
    pub problem: [u8; 32],
    pub mode: ergodis::admission::SearchMode,
    pub phase: crate::campaign::Phase,
    pub evidence: crate::campaign::Evidence,
    pub receipt: Option<WireReceipt>,
    pub refutation: Option<crate::campaign::Refutation>,
    pub result: Option<WireRunReport>,
    pub spent_assignments: u32,
    pub spent_cell_updates: u32,
    pub executions: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireTransition {
    pub sequence: u32,
    pub outcome: Outcome,
    pub snapshot: WireSnapshot,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CampaignView {
    pub campaign_id: CampaignId,
    pub revision: u32,
    pub snapshot: WireSnapshot,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyResponse {
    pub campaign_id: CampaignId,
    pub revision: u32,
    pub transition: WireTransition,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckpointResponse {
    pub campaign_id: CampaignId,
    pub revision: u32,
    pub checkpoint: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub schema: u32,
    pub max_campaigns: u32,
    pub max_request_bytes: u32,
    pub max_response_bytes: u32,
    pub max_cache_bytes: u32,
    pub max_cached_requests: u32,
    pub campaign_schema: u32,
    pub supports_create: bool,
    pub supports_apply: bool,
    pub supports_snapshot: bool,
    pub supports_checkpoint: bool,
    pub supports_restore: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "response", deny_unknown_fields)]
pub enum Response {
    Campaign(CampaignView),
    Applied(ApplyResponse),
    Checkpoint(CheckpointResponse),
    Capabilities(Capabilities),
}

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error("invalid bounded service limits")]
    Limits,
    #[error("invalid service or campaign identifier")]
    Identifier,
    #[error("unsupported service schema or stale session generation")]
    Session,
    #[error("request exceeds the configured byte limit")]
    RequestLimit,
    #[error("response exceeds the service wire limit")]
    ResponseLimit,
    #[error("campaign already exists")]
    Exists,
    #[error("campaign does not exist")]
    Missing,
    #[error("campaign revision is stale; resynchronize first")]
    Revision,
    #[error("request id reused with different normalized payload")]
    RequestConflict,
    #[error("request response was evicted; resynchronize before retrying")]
    ResyncRequired,
    #[error("request response cache cannot reserve a retry record")]
    CacheCapacity,
    #[error(transparent)]
    Campaign(#[from] CampaignError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

struct Cached {
    id: u32,
    payload: Box<[u8]>,
    response: Response,
    bytes: usize,
}
struct Entry {
    campaign: Campaign,
    revision: u32,
}

pub struct SessionService {
    session_id: SessionId,
    limits: ServiceLimits,
    campaigns: BTreeMap<CampaignId, Entry>,
    high_water: Option<u32>,
    cache: VecDeque<Cached>,
    cache_bytes: usize,
}

impl SessionService {
    pub fn new(session_id: SessionId, limits: ServiceLimits) -> Result<Self, ServiceError> {
        valid_id(&session_id.0)?;
        if limits.max_campaigns == 0
            || limits.max_campaigns > MAX_CAMPAIGNS
            || limits.max_request_bytes == 0
            || limits.max_request_bytes > MAX_REQUEST_BYTES
            || limits.max_cache_bytes < MAX_WIRE_RESPONSE_BYTES
            || limits.max_cache_bytes > MAX_CACHE_BYTES
            || limits.max_cached_requests == 0
            || limits.max_cached_requests > MAX_CACHED_REQUESTS
        {
            return Err(ServiceError::Limits);
        }
        Ok(Self {
            session_id,
            limits,
            campaigns: BTreeMap::new(),
            high_water: None,
            cache: VecDeque::new(),
            cache_bytes: 0,
        })
    }
    pub fn capabilities(&mut self, envelope: Envelope) -> Result<Response, ServiceError> {
        let payload = serde_json::to_vec("capabilities")?;
        if let Some(response) = self.begin(&envelope, &payload)? {
            return Ok(response);
        }
        let response = Response::Capabilities(Capabilities {
            schema: SERVICE_SCHEMA,
            max_campaigns: self.limits.max_campaigns as u32,
            max_request_bytes: self.limits.max_request_bytes as u32,
            max_response_bytes: MAX_WIRE_RESPONSE_BYTES as u32,
            max_cache_bytes: self.limits.max_cache_bytes as u32,
            max_cached_requests: self.limits.max_cached_requests as u32,
            campaign_schema: 1,
            supports_create: true,
            supports_apply: true,
            supports_snapshot: true,
            supports_checkpoint: true,
            supports_restore: true,
        });
        self.commit(envelope.request_id, payload, response.clone())?;
        Ok(response)
    }
    pub fn dispatch(&mut self, request: Request) -> Result<Response, ServiceError> {
        match request {
            Request::Capabilities { envelope } => self.capabilities(envelope),
            Request::Create {
                envelope,
                campaign_id,
                spec,
            } => self.create(CreateRequest {
                envelope,
                campaign_id,
                spec,
            }),
            Request::Apply {
                envelope,
                campaign_id,
                expected_revision,
                command,
            } => self.apply(ApplyRequest {
                envelope,
                campaign_id,
                expected_revision,
                command,
            }),
            Request::Snapshot {
                envelope,
                campaign_id,
            } => self.snapshot(ReadRequest {
                envelope,
                campaign_id,
            }),
            Request::Checkpoint {
                envelope,
                campaign_id,
            } => self.checkpoint(ReadRequest {
                envelope,
                campaign_id,
            }),
            Request::Restore {
                envelope,
                campaign_id,
                checkpoint,
            } => self.restore(RestoreRequest {
                envelope,
                campaign_id,
                checkpoint,
            }),
        }
    }
    pub fn dispatch_json(&mut self, frame: &[u8]) -> Result<String, ServiceError> {
        if frame.len() > self.limits.max_request_bytes {
            return Err(ServiceError::RequestLimit);
        }
        let response = self.dispatch(serde_json::from_slice(frame)?)?;
        let encoded = serde_json::to_string(&response)?;
        if encoded.len() > MAX_WIRE_RESPONSE_BYTES {
            return Err(ServiceError::ResponseLimit);
        }
        Ok(encoded)
    }
    pub fn create(&mut self, request: CreateRequest) -> Result<Response, ServiceError> {
        valid_id(&request.campaign_id.0)?;
        let payload = serde_json::to_vec(&("create", &request.campaign_id, &request.spec))?;
        if let Some(response) = self.begin(&request.envelope, &payload)? {
            return Ok(response);
        }
        if self.campaigns.contains_key(&request.campaign_id) {
            return Err(ServiceError::Exists);
        }
        if self.campaigns.len() >= self.limits.max_campaigns {
            return Err(ServiceError::Limits);
        }
        let campaign = Campaign::new(request.spec)?;
        let response =
            Response::Campaign(view(request.campaign_id.clone(), 0, campaign.snapshot()));
        self.commit(request.envelope.request_id, payload, response.clone())?;
        self.campaigns.insert(
            request.campaign_id,
            Entry {
                campaign,
                revision: 0,
            },
        );
        Ok(response)
    }
    pub fn restore(&mut self, request: RestoreRequest) -> Result<Response, ServiceError> {
        valid_id(&request.campaign_id.0)?;
        let payload = serde_json::to_vec(&("restore", &request.campaign_id, &request.checkpoint))?;
        if let Some(response) = self.begin(&request.envelope, &payload)? {
            return Ok(response);
        }
        if self.campaigns.contains_key(&request.campaign_id) {
            return Err(ServiceError::Exists);
        }
        if self.campaigns.len() >= self.limits.max_campaigns {
            return Err(ServiceError::Limits);
        }
        let campaign = Campaign::restore_json(&request.checkpoint)?;
        let response =
            Response::Campaign(view(request.campaign_id.clone(), 0, campaign.snapshot()));
        self.commit(request.envelope.request_id, payload, response.clone())?;
        self.campaigns.insert(
            request.campaign_id,
            Entry {
                campaign,
                revision: 0,
            },
        );
        Ok(response)
    }
    pub fn apply(&mut self, request: ApplyRequest) -> Result<Response, ServiceError> {
        valid_id(&request.campaign_id.0)?;
        let payload = serde_json::to_vec(&(
            "apply",
            &request.campaign_id,
            request.expected_revision,
            &request.command,
        ))?;
        if let Some(response) = self.begin(&request.envelope, &payload)? {
            return Ok(response);
        }
        if self
            .campaigns
            .get(&request.campaign_id)
            .ok_or(ServiceError::Missing)?
            .revision
            != request.expected_revision
        {
            return Err(ServiceError::Revision);
        }
        let next_revision = request
            .expected_revision
            .checked_add(1)
            .ok_or(ServiceError::Limits)?;
        self.reserve(&payload)?;
        let entry = self
            .campaigns
            .get_mut(&request.campaign_id)
            .expect("checked campaign exists");
        let transition = entry.campaign.apply(request.command)?;
        entry.revision = next_revision;
        let response = Response::Applied(ApplyResponse {
            campaign_id: request.campaign_id,
            revision: entry.revision,
            transition: wire_transition(transition),
        });
        // Campaign v1 emits at most 8 labels of 64 bits, a fixed-size receipt,
        // eight counterexample indices and bounded built-in error text. Even
        // escaped IDs and framing keep this response below 64 KiB. Reservation
        // above covers the larger checkpoint bound. The infallible commit keeps
        // recoverable service errors entirely before campaign mutation.
        self.commit_reserved_apply(request.envelope.request_id, payload, response.clone());
        Ok(response)
    }
    pub fn snapshot(&mut self, request: ReadRequest) -> Result<Response, ServiceError> {
        valid_id(&request.campaign_id.0)?;
        let payload = serde_json::to_vec(&("snapshot", &request.campaign_id))?;
        if let Some(response) = self.begin(&request.envelope, &payload)? {
            return Ok(response);
        }
        let entry = self
            .campaigns
            .get(&request.campaign_id)
            .ok_or(ServiceError::Missing)?;
        let response = Response::Campaign(view(
            request.campaign_id,
            entry.revision,
            entry.campaign.snapshot(),
        ));
        self.commit(request.envelope.request_id, payload, response.clone())?;
        Ok(response)
    }
    pub fn checkpoint(&mut self, request: ReadRequest) -> Result<Response, ServiceError> {
        valid_id(&request.campaign_id.0)?;
        let payload = serde_json::to_vec(&("checkpoint", &request.campaign_id))?;
        if let Some(response) = self.begin(&request.envelope, &payload)? {
            return Ok(response);
        }
        let entry = self
            .campaigns
            .get(&request.campaign_id)
            .ok_or(ServiceError::Missing)?;
        let response = Response::Checkpoint(CheckpointResponse {
            campaign_id: request.campaign_id,
            revision: entry.revision,
            checkpoint: entry.campaign.checkpoint_json()?,
        });
        self.commit(request.envelope.request_id, payload, response.clone())?;
        Ok(response)
    }
    fn begin(&self, envelope: &Envelope, payload: &[u8]) -> Result<Option<Response>, ServiceError> {
        if envelope.schema != SERVICE_SCHEMA || envelope.session_id != self.session_id {
            return Err(ServiceError::Session);
        }
        if payload.len() > self.limits.max_request_bytes {
            return Err(ServiceError::RequestLimit);
        }
        if let Some(high) = self.high_water {
            if envelope.request_id <= high {
                if let Some(cached) = self
                    .cache
                    .iter()
                    .find(|cached| cached.id == envelope.request_id)
                {
                    return if cached.payload.as_ref() == payload {
                        Ok(Some(cached.response.clone()))
                    } else {
                        Err(ServiceError::RequestConflict)
                    };
                }
                return Err(ServiceError::ResyncRequired);
            }
        }
        Ok(None)
    }
    fn reserve(&self, payload: &[u8]) -> Result<(), ServiceError> {
        let needed = payload
            .len()
            .checked_add(MAX_WIRE_RESPONSE_BYTES)
            .ok_or(ServiceError::CacheCapacity)?;
        if needed > self.limits.max_cache_bytes {
            return Err(ServiceError::CacheCapacity);
        }
        Ok(())
    }
    fn commit_reserved_apply(&mut self, id: u32, payload: Vec<u8>, response: Response) {
        let encoded =
            serde_json::to_vec(&response).expect("fixed campaign response is serializable");
        assert!(encoded.len() <= 64 << 10, "campaign response bound drifted");
        self.cache_response(id, payload, response, encoded.len());
    }
    fn cache_response(
        &mut self,
        id: u32,
        payload: Vec<u8>,
        response: Response,
        response_bytes: usize,
    ) {
        let bytes = payload.len() + response_bytes;
        assert!(
            bytes <= self.limits.max_cache_bytes,
            "response exceeds reservation"
        );
        while self.cache.len() >= self.limits.max_cached_requests
            || self.cache_bytes + bytes > self.limits.max_cache_bytes
        {
            let old = self
                .cache
                .pop_front()
                .expect("reserved cache can admit response");
            self.cache_bytes -= old.bytes;
        }
        self.cache_bytes += bytes;
        self.cache.push_back(Cached {
            id,
            payload: payload.into_boxed_slice(),
            response,
            bytes,
        });
        self.high_water = Some(id);
    }
    fn commit(
        &mut self,
        id: u32,
        payload: Vec<u8>,
        response: Response,
    ) -> Result<(), ServiceError> {
        self.reserve(&payload)?;
        let encoded = serde_json::to_vec(&response)?;
        if encoded.len() > MAX_WIRE_RESPONSE_BYTES {
            return Err(ServiceError::ResponseLimit);
        }
        self.cache_response(id, payload, response, encoded.len());
        Ok(())
    }
}

fn valid_id(value: &str) -> Result<(), ServiceError> {
    if value.is_empty() || value.len() > MAX_ID_BYTES {
        Err(ServiceError::Identifier)
    } else {
        Ok(())
    }
}
fn wire_snapshot(snapshot: Snapshot) -> WireSnapshot {
    WireSnapshot {
        candidate_revision: snapshot.candidate_revision,
        candidate: snapshot.candidate,
        problem: snapshot.problem,
        mode: snapshot.mode,
        phase: snapshot.phase,
        evidence: snapshot.evidence,
        receipt: snapshot.receipt.map(|r| WireReceipt {
            schema: r.schema,
            problem: r.problem,
            candidate: r.candidate,
            checker: r.checker,
            contract: r.contract,
            examined_assignments: r.examined_assignments.to_string(),
            feasible_assignments: r.feasible_assignments.to_string(),
            retained_labels: r.retained_labels,
        }),
        refutation: snapshot.refutation,
        result: snapshot.result.map(|r: RunReport| WireRunReport {
            candidate_revision: r.candidate_revision,
            coverage: r.coverage,
            cost: r.cost,
            local_labels: r.local_labels,
            retained_labels: r.retained_labels,
            transitions: r.transitions.to_string(),
        }),
        spent_assignments: snapshot.spent_assignments,
        spent_cell_updates: snapshot.spent_cell_updates,
        executions: snapshot.executions,
    }
}
fn wire_transition(transition: Transition) -> WireTransition {
    WireTransition {
        sequence: transition.sequence,
        outcome: transition.outcome,
        snapshot: wire_snapshot(transition.snapshot),
    }
}
fn view(campaign_id: CampaignId, revision: u32, snapshot: Snapshot) -> CampaignView {
    CampaignView {
        campaign_id,
        revision,
        snapshot: wire_snapshot(snapshot),
    }
}
