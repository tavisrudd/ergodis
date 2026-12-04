//! Cold, portable repository transactions and bounded volatile reference model.
//! No operation executes work, verifies mathematics, or promises disk durability.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::run_bundle::{Bundle, BundleEntry, BundleLimits};
use crate::run_record::{ContentId, ContentRef, RecordPayload, RunId, RunRecord, RunSpec};

const MAX_TEXT: usize = 4096;
const MAX_AUTHOR: usize = 128;
const MAX_ITEMS: usize = 4096;
const MAX_BYTES: usize = 64 << 20;

/// Acknowledged retention, independent of mathematical authority. Persistent
/// adapters must also document power-loss, eviction and host failure limits.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Persistence {
    Volatile,
    RestartPersistent,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AttemptId(pub RunId);
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RequestId(pub RunId);

/// Repository-scoped fence, not an authentication credential or worker PID.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lease {
    repository: RunId,
    run: RunId,
    attempt: AttemptId,
    #[serde(with = "crate::repository_journal::decimal")]
    fence: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    #[serde(with = "crate::repository_journal::decimal")]
    pub logical: u64,
    #[serde(with = "crate::repository_journal::decimal")]
    pub physical: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RunView {
    pub run: RunId,
    pub head: ContentId,
    pub spec: ContentId,
    #[serde(with = "crate::repository_journal::decimal")]
    pub revision: u64,
    #[serde(with = "crate::repository_journal::decimal")]
    pub fence: u64,
    pub owner: Option<AttemptId>,
    pub limit: Budget,
    /// Full authorized reservations, including interrupted/ambiguous work.
    pub charged: Budget,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttemptState {
    Active,
    Interrupted,
    Finished,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AttemptView {
    pub id: AttemptId,
    pub state: AttemptState,
    pub reserved: Budget,
    /// Monotone observed physical work. Interrupted observations are lower bounds.
    #[serde(with = "crate::repository_journal::decimal")]
    pub physical_observed: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Sidecar {
    pub schema: u32,
    /// Opaque plain text: unknown schemas are preserved, never interpreted as policy.
    pub text: String,
    pub author: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SidecarVersion {
    #[serde(with = "crate::repository_journal::decimal")]
    pub revision: u64,
    pub value: Sidecar,
    /// System observations are attached to the producing attempt; notes are not.
    pub attempt: Option<AttemptId>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AttemptRow {
    pub run: RunId,
    pub attempt: AttemptView,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SidecarRow {
    pub target: ContentId,
    pub key: RunId,
    pub versions: Vec<SidecarVersion>,
}

/// Sidecar disclosure is explicit; neither category is exported by default.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default)]
pub struct ProjectionOptions {
    pub system_metadata: bool,
    pub annotations: bool,
}

/// One coherent committed-state read for catalogs, notebooks and other viewers.
/// This typed schema is not a storage format or a mathematical receipt.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RepositorySnapshot {
    pub schema: u32,
    pub repository: RunId,
    #[serde(with = "crate::repository_journal::decimal")]
    pub revision: u64,
    pub persistence: Persistence,
    pub runs: Vec<RunView>,
    pub attempts: Vec<AttemptRow>,
    pub system_metadata: Vec<SidecarRow>,
    pub annotations: Vec<SidecarRow>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum Command {
    Create {
        run: RunId,
        initial: ContentId,
        limit: Budget,
    },
    Acquire {
        run: RunId,
        #[serde(with = "crate::repository_journal::decimal")]
        expected_revision: u64,
        spec: ContentId,
        attempt: AttemptId,
        replace_owner: bool,
    },
    Reserve {
        lease: Lease,
        #[serde(with = "crate::repository_journal::decimal")]
        expected_revision: u64,
        work: Budget,
    },
    Commit {
        lease: Lease,
        #[serde(with = "crate::repository_journal::decimal")]
        expected_revision: u64,
        expected_head: ContentId,
        record: ContentId,
        #[serde(with = "crate::repository_journal::decimal")]
        physical_observed: u64,
        finish: bool,
    },
    SystemMetadata {
        lease: Lease,
        #[serde(with = "crate::repository_journal::decimal")]
        expected_revision: u64,
        target: ContentId,
        key: RunId,
        #[serde(with = "crate::repository_journal::optional_decimal")]
        expected_version: Option<u64>,
        value: Sidecar,
    },
    Annotate {
        run: RunId,
        target: ContentId,
        key: RunId,
        #[serde(with = "crate::repository_journal::optional_decimal")]
        expected_version: Option<u64>,
        value: Sidecar,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Run(RunView),
    Acquired {
        lease: Lease,
        run: RunView,
    },
    Sidecar {
        #[serde(with = "crate::repository_journal::decimal")]
        revision: u64,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub persistence: Persistence,
    /// A replay is the historical result, not a renewed lease or fresh head view.
    pub replayed: bool,
    pub reply: Reply,
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("repository resource bound exceeded")]
    Bounds,
    #[error("missing published record, specification, parent or content")]
    Missing,
    #[error("invalid immutable content or parent binding")]
    Content,
    #[error("run identity is already registered")]
    RunCollision,
    #[error("attempt identity has already been used")]
    AttemptCollision,
    #[error("expected revision/head does not match; reload the current view")]
    Conflict,
    #[error("another attempt owns this run; takeover must be explicit")]
    Owned,
    #[error("stale or foreign repository writer fence")]
    Fence,
    #[error("specification changed; fork or use an explicitly admitted migration")]
    Semantics,
    #[error("request identity was reused with different content")]
    RequestConflict,
    #[error("reservation exceeds the remaining logical or physical budget")]
    Budget,
    #[error("physical observation decreased or exceeds reserved work")]
    Observation,
}

/// Atomic semantic boundary for storage adapters. Successful immutable upload
/// does not select a head. `apply` must atomically retain its receipt and effects.
pub trait RunRepository {
    fn publish_bundle(&mut self, bytes: &[u8]) -> Result<Persistence, Error>;
    fn apply(&mut self, request: RequestId, command: Command) -> Result<Receipt, Error>;
    fn run(&self, run: RunId) -> Option<RunView>;
    fn attempt(&self, run: RunId, attempt: AttemptId) -> Option<AttemptView>;
    fn record(&self, id: ContentId) -> Option<RunRecord>;
    fn specification(&self, id: ContentId) -> Option<RunSpec>;
    fn content(&self, reference: &ContentRef) -> Option<Vec<u8>>;
    fn sidecars(&self, target: ContentId, key: RunId, system: bool) -> Vec<SidecarVersion>;
    /// Adapters must read all projected tables at the same commit boundary.
    fn snapshot(&self, options: ProjectionOptions) -> RepositorySnapshot;
}

/// Volatile sequential reference. An adapter supplies actual transaction and
/// durability mechanisms; this model certifies neither crash survival nor I/O.
pub struct MemoryRepository {
    id: RunId,
    revision: u64,
    specs: BTreeMap<ContentId, RunSpec>,
    records: BTreeMap<ContentId, RunRecord>,
    blobs: BTreeMap<ContentRef, Vec<u8>>,
    runs: BTreeMap<RunId, RunView>,
    attempts: BTreeMap<(RunId, AttemptId), AttemptView>,
    attempt_ids: BTreeSet<AttemptId>,
    receipts: BTreeMap<RequestId, (Command, Reply)>,
    sidecars: BTreeMap<(ContentId, RunId, bool), Vec<SidecarVersion>>,
    items: usize,
    bytes: usize,
}

impl MemoryRepository {
    pub fn new(repository_id: RunId) -> Self {
        Self {
            id: repository_id,
            revision: 0,
            specs: BTreeMap::new(),
            records: BTreeMap::new(),
            blobs: BTreeMap::new(),
            runs: BTreeMap::new(),
            attempts: BTreeMap::new(),
            attempt_ids: BTreeSet::new(),
            receipts: BTreeMap::new(),
            sidecars: BTreeMap::new(),
            items: 0,
            bytes: 0,
        }
    }

    /// Export immutable data for offline inspection, subject to bundle bounds.
    /// Repository leases, receipts and metadata are not exported as run evidence.
    pub fn export_bundle(&self) -> Result<Vec<u8>, Error> {
        let entries: Vec<_> = self
            .specs
            .values()
            .map(BundleEntry::Spec)
            .chain(self.records.values().map(BundleEntry::Record))
            .chain(
                self.blobs
                    .iter()
                    .map(|(r, bytes)| BundleEntry::Blob(r, bytes)),
            )
            .collect();
        Bundle::encode(&entries, BundleLimits::default()).map_err(|_| Error::Bounds)
    }

    /// Look up an exact historical request without renewing its writer lease.
    pub fn receipt(&self, request: RequestId, command: &Command) -> Result<Option<Receipt>, Error> {
        self.receipts
            .get(&request)
            .map(|(prior, reply)| {
                if prior != command {
                    return Err(Error::RequestConflict);
                }
                Ok(Receipt {
                    persistence: Persistence::Volatile,
                    replayed: true,
                    reply: reply.clone(),
                })
            })
            .transpose()
    }

    fn admit(&self, items: usize, bytes: usize) -> Result<(), Error> {
        if self.items.checked_add(items).is_none_or(|n| n > MAX_ITEMS)
            || self.bytes.checked_add(bytes).is_none_or(|n| n > MAX_BYTES)
        {
            Err(Error::Bounds)
        } else {
            Ok(())
        }
    }

    fn version(&self, run: RunId, expected: u64) -> Result<RunView, Error> {
        let value = self.runs.get(&run).ok_or(Error::Missing)?;
        if value.revision != expected {
            return Err(Error::Conflict);
        }
        if expected == u64::MAX {
            return Err(Error::Bounds);
        }
        Ok(value.clone())
    }

    fn owned(&self, lease: Lease, revision: u64) -> Result<RunView, Error> {
        let run = self.runs.get(&lease.run).ok_or(Error::Missing)?;
        if lease.repository != self.id
            || run.fence != lease.fence
            || run.owner != Some(lease.attempt)
        {
            return Err(Error::Fence);
        }
        self.version(lease.run, revision)
    }

    fn required(&self, reference: &ContentRef) -> Result<(), Error> {
        if self.blobs.contains_key(reference) {
            Ok(())
        } else {
            Err(Error::Missing)
        }
    }

    /// Iterative bounded closure check. Staging may be partial; publication may not.
    fn complete(&self, id: ContentId) -> Result<(), Error> {
        let mut next = Some(id);
        let mut seen = BTreeSet::new();
        while let Some(id) = next {
            if !seen.insert(id) || seen.len() > MAX_ITEMS {
                return Err(Error::Content);
            }
            let record = self.records.get(&id).ok_or(Error::Missing)?;
            let spec = self.specs.get(&record.spec()).ok_or(Error::Missing)?;
            for reference in [
                spec.model(),
                spec.query(),
                spec.representation(),
                spec.semantics(),
            ] {
                self.required(reference)?;
            }
            for reference in spec.packages() {
                self.required(reference)?;
            }
            let (source, snapshot, evidence, fork_parent) = match record.payload() {
                RecordPayload::Start {
                    source_state,
                    snapshot,
                    evidence,
                } => (source_state, snapshot, evidence, None),
                RecordPayload::Update {
                    source_state,
                    snapshot,
                    evidence,
                    event,
                } => {
                    self.required(event)?;
                    (source_state, snapshot, evidence, None)
                }
                RecordPayload::Fork {
                    source_state,
                    snapshot,
                    evidence,
                    parent_boundary,
                    ..
                } => (source_state, snapshot, evidence, Some(*parent_boundary)),
            };
            self.required(source)?;
            if let Some(reference) = snapshot {
                self.required(reference)?;
            }
            for reference in evidence {
                self.required(reference)?;
            }
            next = record.predecessor().or(fork_parent);
            if let Some(parent) = next {
                record
                    .check_parent(self.records.get(&parent).ok_or(Error::Missing)?)
                    .map_err(|_| Error::Content)?;
            }
        }
        Ok(())
    }

    fn sidecar(
        &mut self,
        target: ContentId,
        key: RunId,
        expected: Option<u64>,
        value: &Sidecar,
        attempt: Option<AttemptId>,
        run: RunId,
    ) -> Result<Reply, Error> {
        if value.schema == 0 || value.text.len() > MAX_TEXT || value.author.len() > MAX_AUTHOR {
            return Err(Error::Bounds);
        }
        if !self.runs.contains_key(&run)
            || self.records.get(&target).is_none_or(|r| r.run_id() != run)
        {
            return Err(Error::Missing);
        }
        let map_key = (target, key, attempt.is_some());
        let history = self.sidecars.get(&map_key);
        let current = history.and_then(|h| h.last()).map(|v| v.revision);
        if current != expected {
            return Err(Error::Conflict);
        }
        let revision = match current {
            Some(n) => n.checked_add(1).ok_or(Error::Bounds)?,
            None => 0,
        };
        self.sidecars
            .entry(map_key)
            .or_default()
            .push(SidecarVersion {
                revision,
                value: value.clone(),
                attempt,
            });
        Ok(Reply::Sidecar { revision })
    }

    fn transact(&mut self, command: &Command) -> Result<Reply, Error> {
        match command {
            Command::Create {
                run,
                initial,
                limit,
            } => {
                if self.runs.contains_key(run) {
                    return Err(Error::RunCollision);
                }
                let record = self.records.get(initial).ok_or(Error::Missing)?;
                if record.run_id() != *run || record.sequence() != 0 {
                    return Err(Error::Content);
                }
                self.complete(*initial)?;
                let view = RunView {
                    run: *run,
                    head: *initial,
                    spec: record.spec(),
                    revision: 0,
                    fence: 0,
                    owner: None,
                    limit: *limit,
                    charged: Budget {
                        logical: 0,
                        physical: 0,
                    },
                };
                self.runs.insert(*run, view.clone());
                Ok(Reply::Run(view))
            }
            Command::Acquire {
                run,
                expected_revision,
                spec,
                attempt,
                replace_owner,
            } => {
                let mut view = self.version(*run, *expected_revision)?;
                if view.spec != *spec {
                    return Err(Error::Semantics);
                }
                if self.attempt_ids.contains(attempt) {
                    return Err(Error::AttemptCollision);
                }
                if view.owner.is_some() && !replace_owner {
                    return Err(Error::Owned);
                }
                let fence = view.fence.checked_add(1).ok_or(Error::Bounds)?;
                if let Some(old) = view.owner {
                    self.attempts
                        .get_mut(&(*run, old))
                        .expect("owner has an attempt")
                        .state = AttemptState::Interrupted;
                }
                view.fence = fence;
                view.revision += 1;
                view.owner = Some(*attempt);
                self.attempt_ids.insert(*attempt);
                self.attempts.insert(
                    (*run, *attempt),
                    AttemptView {
                        id: *attempt,
                        state: AttemptState::Active,
                        reserved: Budget {
                            logical: 0,
                            physical: 0,
                        },
                        physical_observed: 0,
                    },
                );
                self.runs.insert(*run, view.clone());
                Ok(Reply::Acquired {
                    lease: Lease {
                        repository: self.id,
                        run: *run,
                        attempt: *attempt,
                        fence,
                    },
                    run: view,
                })
            }
            Command::Reserve {
                lease,
                expected_revision,
                work,
            } => {
                let mut view = self.owned(*lease, *expected_revision)?;
                let logical = view
                    .charged
                    .logical
                    .checked_add(work.logical)
                    .ok_or(Error::Budget)?;
                let physical = view
                    .charged
                    .physical
                    .checked_add(work.physical)
                    .ok_or(Error::Budget)?;
                if logical > view.limit.logical || physical > view.limit.physical {
                    return Err(Error::Budget);
                }
                let attempt = self
                    .attempts
                    .get_mut(&(lease.run, lease.attempt))
                    .expect("owner has an attempt");
                // Each attempt reservation is bounded by the checked run totals.
                attempt.reserved.logical += work.logical;
                attempt.reserved.physical += work.physical;
                view.charged = Budget { logical, physical };
                view.revision += 1;
                self.runs.insert(lease.run, view.clone());
                Ok(Reply::Run(view))
            }
            Command::Commit {
                lease,
                expected_revision,
                expected_head,
                record,
                physical_observed,
                finish,
            } => {
                let mut view = self.owned(*lease, *expected_revision)?;
                if view.head != *expected_head {
                    return Err(Error::Conflict);
                }
                let next = self.records.get(record).ok_or(Error::Missing)?;
                if next.spec() != view.spec {
                    return Err(Error::Semantics);
                }
                if *record != view.head {
                    next.check_parent(self.records.get(&view.head).expect("published head exists"))
                        .map_err(|_| Error::Content)?;
                    if next.run_id() != lease.run {
                        return Err(Error::Semantics);
                    }
                }
                self.complete(*record)?;
                let attempt = self
                    .attempts
                    .get_mut(&(lease.run, lease.attempt))
                    .expect("owner has an attempt");
                if *physical_observed < attempt.physical_observed
                    || *physical_observed > attempt.reserved.physical
                {
                    return Err(Error::Observation);
                }
                attempt.physical_observed = *physical_observed;
                if *finish {
                    attempt.state = AttemptState::Finished;
                    view.owner = None;
                }
                view.head = *record;
                view.revision += 1;
                self.runs.insert(lease.run, view.clone());
                Ok(Reply::Run(view))
            }
            Command::SystemMetadata {
                lease,
                expected_revision,
                target,
                key,
                expected_version,
                value,
            } => {
                let mut view = self.owned(*lease, *expected_revision)?;
                let reply = self.sidecar(
                    *target,
                    *key,
                    *expected_version,
                    value,
                    Some(lease.attempt),
                    lease.run,
                )?;
                view.revision += 1;
                self.runs.insert(lease.run, view);
                Ok(reply)
            }
            Command::Annotate {
                run,
                target,
                key,
                expected_version,
                value,
            } => self.sidecar(*target, *key, *expected_version, value, None, *run),
        }
    }
}

impl RunRepository for MemoryRepository {
    fn publish_bundle(&mut self, bytes: &[u8]) -> Result<Persistence, Error> {
        let bundle = Bundle::parse(bytes, BundleLimits::default()).map_err(|_| Error::Content)?;
        let mut items = 0;
        let mut size = 0;
        for entry in bundle.entries() {
            let new_size = match entry {
                BundleEntry::Spec(s) if !self.specs.contains_key(&s.id()) => Some(s.encode().len()),
                BundleEntry::Record(r) if !self.records.contains_key(&r.id()) => {
                    Some(r.encode().len())
                }
                BundleEntry::Blob(r, b) if !self.blobs.contains_key(r) => Some(b.len()),
                _ => None,
            };
            if let Some(n) = new_size {
                items += 1;
                size += n;
            }
        }
        self.admit(items, size)?;
        for entry in bundle.entries() {
            match entry {
                BundleEntry::Spec(s) => {
                    self.specs.entry(s.id()).or_insert_with(|| s.clone());
                }
                BundleEntry::Record(r) => {
                    self.records.entry(r.id()).or_insert_with(|| r.clone());
                }
                BundleEntry::Blob(r, b) => {
                    self.blobs.entry(r.clone()).or_insert_with(|| b.to_vec());
                }
            }
        }
        self.items += items;
        self.bytes += size;
        Ok(Persistence::Volatile)
    }

    fn apply(&mut self, request: RequestId, command: Command) -> Result<Receipt, Error> {
        if let Some((old, reply)) = self.receipts.get(&request) {
            if old != &command {
                return Err(Error::RequestConflict);
            }
            return Ok(Receipt {
                persistence: Persistence::Volatile,
                replayed: true,
                reply: reply.clone(),
            });
        }
        // Receipt and effect storage are admitted together. Metadata is retained
        // in both the request receipt and append-only sidecar history.
        let extra = match &command {
            Command::SystemMetadata { value, .. } | Command::Annotate { value, .. } => {
                if value.text.len() > MAX_TEXT || value.author.len() > MAX_AUTHOR {
                    return Err(Error::Bounds);
                }
                2 * (value.text.len() + value.author.len())
            }
            _ => 0,
        };
        self.admit(2, extra)?;
        let revision = self.revision.checked_add(1).ok_or(Error::Bounds)?;
        let reply = self.transact(&command)?;
        self.receipts.insert(request, (command, reply.clone()));
        self.items += 2;
        self.bytes += extra;
        self.revision = revision;
        Ok(Receipt {
            persistence: Persistence::Volatile,
            replayed: false,
            reply,
        })
    }

    fn run(&self, run: RunId) -> Option<RunView> {
        self.runs.get(&run).cloned()
    }
    fn attempt(&self, run: RunId, attempt: AttemptId) -> Option<AttemptView> {
        self.attempts.get(&(run, attempt)).cloned()
    }
    fn record(&self, id: ContentId) -> Option<RunRecord> {
        self.records.get(&id).cloned()
    }
    fn specification(&self, id: ContentId) -> Option<RunSpec> {
        self.specs.get(&id).cloned()
    }
    fn content(&self, reference: &ContentRef) -> Option<Vec<u8>> {
        self.blobs.get(reference).cloned()
    }
    fn sidecars(&self, target: ContentId, key: RunId, system: bool) -> Vec<SidecarVersion> {
        self.sidecars
            .get(&(target, key, system))
            .cloned()
            .unwrap_or_default()
    }

    fn snapshot(&self, options: ProjectionOptions) -> RepositorySnapshot {
        let rows = |system| {
            self.sidecars
                .iter()
                .filter(|((_, _, s), _)| *s == system)
                .map(|((target, key, _), versions)| SidecarRow {
                    target: *target,
                    key: *key,
                    versions: versions.clone(),
                })
                .collect()
        };
        RepositorySnapshot {
            schema: 1,
            persistence: Persistence::Volatile,
            repository: self.id,
            revision: self.revision,
            runs: self.runs.values().cloned().collect(),
            attempts: self
                .attempts
                .iter()
                .map(|((run, _), attempt)| AttemptRow {
                    run: *run,
                    attempt: attempt.clone(),
                })
                .collect(),
            system_metadata: if options.system_metadata {
                rows(true)
            } else {
                vec![]
            },
            annotations: if options.annotations {
                rows(false)
            } else {
                vec![]
            },
        }
    }
}
