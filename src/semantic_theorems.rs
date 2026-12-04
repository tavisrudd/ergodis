//! Proof-safety contracts for composing discovered theorem fragments.
//!
//! This module holds the type-level boundary between *discovery* and *proof*.
//! A fragment discovered by search is a [`ClaimStatus::Candidate`]; exhaustive
//! evidence over a finite domain raises it to [`ClaimStatus::FiniteCertified`];
//! only an independent check that the caller performs outside this module can
//! raise it to [`ClaimStatus::Proved`].  Nothing here proves anything: the
//! module decides what a composition is *allowed* to claim given what its
//! premises already carry, and it records that decision in a replayable
//! [`crate::provenance`] sidecar so a third party can recheck the whole
//! derivation in one forward scan.
//!
//! The no-authority boundary is enforced in two directions.  Upward, a
//! composition can never exceed the weakest status among its premises, so no
//! amount of composing turns candidates into proofs.  Downward, [`ClaimLedger`]
//! refuses a gate whose declared premise status disagrees with the statuses it
//! actually recorded, and [`ClaimLedger::verify`] recomputes every status from
//! the arena payload alone, so a forged or mismatched sidecar fails closed
//! rather than silently conferring authority.
//!
//! In particular, ledger replay checks neither a symmetry action nor a
//! theorem preserving existence, an optimum or a count. Checker identifiers,
//! subject digests and compatibility declarations are supplied by the caller;
//! recording them does not execute or validate the external mathematical check.

use crate::provenance::{ProvenanceArena, ProvenanceError, ProvenanceId};
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;

static NEXT_LEDGER_ID: AtomicU64 = AtomicU64::new(0);

fn fresh_ledger_id() -> u64 {
    NEXT_LEDGER_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .expect("claim ledger identity space exhausted")
}

/// How much authority a claim carries.  The ordering is the promotion order:
/// composition results are clamped to the weakest premise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ClaimStatus {
    /// Discovered, unverified.  Search output starts here and stays here until
    /// something outside this module checks it.
    Candidate,
    /// Exhaustively checked over an explicitly bounded finite domain.
    FiniteCertified,
    /// Backed by an independent check that is not this module's own bookkeeping.
    Proved,
}

impl ClaimStatus {
    fn code(self) -> u32 {
        match self {
            ClaimStatus::Candidate => 0,
            ClaimStatus::FiniteCertified => 1,
            ClaimStatus::Proved => 2,
        }
    }

    fn from_code(code: u32) -> Option<Self> {
        match code {
            0 => Some(ClaimStatus::Candidate),
            1 => Some(ClaimStatus::FiniteCertified),
            2 => Some(ClaimStatus::Proved),
            _ => None,
        }
    }
}

/// The inference shape a composition uses.  It is recorded for replay; it does
/// not by itself license anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositionKind {
    DirectImplication,
    Specialization,
    Transport,
    CaseSplit,
    Induction,
    QuotientLift,
    BoundArithmetic,
}

impl CompositionKind {
    fn code(self) -> u32 {
        match self {
            CompositionKind::DirectImplication => 0,
            CompositionKind::Specialization => 1,
            CompositionKind::Transport => 2,
            CompositionKind::CaseSplit => 3,
            CompositionKind::Induction => 4,
            CompositionKind::QuotientLift => 5,
            CompositionKind::BoundArithmetic => 6,
        }
    }

    fn from_code(code: u32) -> Option<Self> {
        match code {
            0 => Some(CompositionKind::DirectImplication),
            1 => Some(CompositionKind::Specialization),
            2 => Some(CompositionKind::Transport),
            3 => Some(CompositionKind::CaseSplit),
            4 => Some(CompositionKind::Induction),
            5 => Some(CompositionKind::QuotientLift),
            6 => Some(CompositionKind::BoundArithmetic),
            _ => None,
        }
    }
}

/// The four conditions a composition must satisfy, plus the status its premises
/// carry.  [`CompositionGate::result_status`] is total and pure: it is the
/// single place where the promotion rule lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompositionGate {
    pub premises: ClaimStatus,
    pub domains_compatible: bool,
    pub quantifiers_compatible: bool,
    pub rule_verified: bool,
}

impl CompositionGate {
    /// The strongest status this composition may claim.
    ///
    /// Every condition must hold, and the result is clamped to the premise
    /// status: finite evidence composes to finite evidence, never to a proof.
    #[must_use]
    pub fn result_status(self) -> ClaimStatus {
        if !(self.domains_compatible && self.quantifiers_compatible && self.rule_verified) {
            return ClaimStatus::Candidate;
        }
        match self.premises {
            ClaimStatus::Proved => ClaimStatus::Proved,
            ClaimStatus::FiniteCertified => ClaimStatus::FiniteCertified,
            ClaimStatus::Candidate => ClaimStatus::Candidate,
        }
    }
}

/// Evidence that something outside this module checked an inference step.
///
/// The type is deliberately unforgeable-by-default: it has no public fields and
/// no `Default`, so a caller cannot conjure one while wiring up a discovery
/// pipeline.  `checker_id` names the checker and must be non-zero; `digest`
/// binds the check to its subject so a witness cannot be replayed against a
/// different claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndependentCheck {
    checker_id: u32,
    digest: u32,
}

impl IndependentCheck {
    /// Build a witness.  Returns `None` for the reserved zero checker, which
    /// marks "no independent check" in the provenance payload.
    #[must_use]
    pub fn new(checker_id: u32, digest: u32) -> Option<Self> {
        (checker_id != 0).then_some(Self { checker_id, digest })
    }

    #[must_use]
    pub fn checker_id(self) -> u32 {
        self.checker_id
    }

    #[must_use]
    pub fn digest(self) -> u32 {
        self.digest
    }
}

/// A handle bound to the ledger that issued it. Cloning a [`ClaimLedger`] does
/// not transfer its handles to the clone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClaimHandle(ProvenanceId, u64);

impl ClaimHandle {
    #[must_use]
    pub fn provenance(self) -> ProvenanceId {
        self.0
    }
}

/// Provenance node kind for a leaf claim.
pub const CLAIM_KIND_LEAF: u32 = 0x0C1A_0001;
/// Provenance node kind for a composed claim.
pub const CLAIM_KIND_COMPOSITION: u32 = 0x0C1A_0002;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ClaimError {
    #[error(transparent)]
    Provenance(#[from] ProvenanceError),
    #[error("a composition needs at least one premise")]
    NoPremises,
    #[error("claim handle {claim} does not belong to this ledger")]
    ForeignClaim { claim: u32 },
    #[error("the declared premise status disagrees with the recorded premises")]
    PremiseMismatch,
    #[error("provenance node {node} has an unexpected kind or payload shape")]
    MalformedNode { node: u32 },
    #[error("provenance node {node} records a status its own payload does not justify")]
    StatusMismatch { node: u32 },
}

/// A claim with its recorded status and its provenance node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimRecord {
    pub status: ClaimStatus,
    pub subject: u32,
    pub node: ProvenanceId,
}

/// An append-only ledger binding every emitted claim to a [`ClaimStatus`] and a
/// core provenance sidecar node.
///
/// Claim `i` is provenance node `i`, so the arena's own "children precede their
/// parent" invariant is exactly the ledger's acyclicity invariant, and
/// [`ClaimLedger::verify`] can recheck the whole derivation in one forward scan
/// without trusting the in-memory `ClaimRecord` statuses.
#[derive(Debug)]
pub struct ClaimLedger {
    identity: u64,
    arena: ProvenanceArena,
    claims: Vec<ClaimRecord>,
}

impl Default for ClaimLedger {
    fn default() -> Self {
        Self {
            identity: fresh_ledger_id(),
            arena: ProvenanceArena::default(),
            claims: Vec::new(),
        }
    }
}

/// Clones copy records and provenance but receive a fresh identity. Handles
/// issued by either copy are foreign to the other, even for copied records.
impl Clone for ClaimLedger {
    fn clone(&self) -> Self {
        Self {
            identity: fresh_ledger_id(),
            arena: self.arena.clone(),
            claims: self.claims.clone(),
        }
    }
}

impl ClaimLedger {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a claim that has no premises inside this ledger.
    ///
    /// `status` is the caller's declaration about evidence that lives outside
    /// the ledger.  A discovery pipeline must pass [`ClaimStatus::Candidate`];
    /// [`ClaimStatus::Proved`] requires an [`IndependentCheck`], which is why
    /// there is no way to record a proved leaf without producing one.
    pub fn record_candidate(&mut self, subject: u32) -> Result<ClaimHandle, ClaimError> {
        self.push_leaf(ClaimStatus::Candidate, subject, None)
    }

    /// Record a leaf backed by exhaustive evidence over a bounded finite domain.
    pub fn record_finite_certified(
        &mut self,
        subject: u32,
        check: IndependentCheck,
    ) -> Result<ClaimHandle, ClaimError> {
        self.push_leaf(ClaimStatus::FiniteCertified, subject, Some(check))
    }

    /// Record a leaf backed by an independent check.
    pub fn record_proved(
        &mut self,
        subject: u32,
        check: IndependentCheck,
    ) -> Result<ClaimHandle, ClaimError> {
        self.push_leaf(ClaimStatus::Proved, subject, Some(check))
    }

    fn push_leaf(
        &mut self,
        status: ClaimStatus,
        subject: u32,
        check: Option<IndependentCheck>,
    ) -> Result<ClaimHandle, ClaimError> {
        let (checker_id, digest) = match check {
            Some(check) => (check.checker_id, check.digest),
            None => (0, 0),
        };
        let node = self.arena.push(
            CLAIM_KIND_LEAF,
            &[status.code(), subject, checker_id, digest],
            &[],
        )?;
        self.claims.push(ClaimRecord {
            status,
            subject,
            node,
        });
        Ok(ClaimHandle(node, self.identity))
    }

    /// Compose recorded claims.
    ///
    /// The premise status is *recomputed* as the weakest recorded premise; the
    /// caller cannot declare it.  `rule_verified` is true exactly when `check`
    /// is present, so an inference step that nobody checked independently
    /// cannot yield anything above [`ClaimStatus::Candidate`].
    pub fn compose(
        &mut self,
        kind: CompositionKind,
        premises: &[ClaimHandle],
        domains_compatible: bool,
        quantifiers_compatible: bool,
        check: Option<IndependentCheck>,
    ) -> Result<ClaimHandle, ClaimError> {
        if premises.is_empty() {
            return Err(ClaimError::NoPremises);
        }
        let mut weakest = ClaimStatus::Proved;
        for premise in premises {
            let index = premise.0.index() as usize;
            let record = self.record(*premise).ok_or(ClaimError::ForeignClaim {
                claim: index as u32,
            })?;
            weakest = weakest.min(record.status);
        }
        let gate = CompositionGate {
            premises: weakest,
            domains_compatible,
            quantifiers_compatible,
            rule_verified: check.is_some(),
        };
        let status = gate.result_status();
        let (checker_id, digest) = match check {
            Some(check) => (check.checker_id, check.digest),
            None => (0, 0),
        };
        let children: Vec<ProvenanceId> = premises.iter().map(|premise| premise.0).collect();
        let node = self.arena.push(
            CLAIM_KIND_COMPOSITION,
            &[
                status.code(),
                kind.code(),
                u32::from(domains_compatible),
                u32::from(quantifiers_compatible),
                checker_id,
                digest,
            ],
            &children,
        )?;
        self.claims.push(ClaimRecord {
            status,
            subject: kind.code(),
            node,
        });
        Ok(ClaimHandle(node, self.identity))
    }

    /// Compose against a gate the caller already built.
    ///
    /// The declared `gate.premises` must equal the weakest recorded premise and
    /// `gate.rule_verified` must equal `check.is_some()`; otherwise the call
    /// fails closed with [`ClaimError::PremiseMismatch`].  This is the entry
    /// point for callers that carry a [`CompositionGate`] around, and it is
    /// deliberately unable to smuggle a stronger premise status past the
    /// ledger.
    pub fn compose_with_gate(
        &mut self,
        kind: CompositionKind,
        premises: &[ClaimHandle],
        gate: CompositionGate,
        check: Option<IndependentCheck>,
    ) -> Result<ClaimHandle, ClaimError> {
        if premises.is_empty() {
            return Err(ClaimError::NoPremises);
        }
        if gate.rule_verified != check.is_some() {
            return Err(ClaimError::PremiseMismatch);
        }
        let mut weakest = ClaimStatus::Proved;
        for premise in premises {
            let index = premise.0.index() as usize;
            let record = self.record(*premise).ok_or(ClaimError::ForeignClaim {
                claim: index as u32,
            })?;
            weakest = weakest.min(record.status);
        }
        if gate.premises != weakest {
            return Err(ClaimError::PremiseMismatch);
        }
        self.compose(
            kind,
            premises,
            gate.domains_compatible,
            gate.quantifiers_compatible,
            check,
        )
    }

    #[must_use]
    pub fn status(&self, claim: ClaimHandle) -> Option<ClaimStatus> {
        self.record(claim).map(|record| record.status)
    }

    fn record(&self, claim: ClaimHandle) -> Option<&ClaimRecord> {
        if claim.1 != self.identity {
            return None;
        }
        self.claims.get(claim.0.index() as usize)
    }

    #[must_use]
    pub fn claims(&self) -> &[ClaimRecord] {
        &self.claims
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.claims.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.claims.is_empty()
    }

    #[must_use]
    pub fn arena(&self) -> &ProvenanceArena {
        &self.arena
    }

    /// Recheck the ledger against its own provenance sidecar.
    ///
    /// Every status is recomputed from the arena payload and the recomputed
    /// statuses of the children, so a tampered payload, a tampered
    /// `ClaimRecord`, a node of the wrong kind, a leaf that claims authority
    /// without naming a checker, and a composition whose recorded status
    /// exceeds what its own gate allows all fail here.  The scan is forward
    /// only, which the arena's child-precedes-parent invariant makes sound.
    pub fn verify(&self) -> Result<(), ClaimError> {
        self.arena.verify()?;
        if self.arena.len() != self.claims.len() {
            return Err(ClaimError::MalformedNode {
                node: self.claims.len() as u32,
            });
        }
        let mut recomputed: Vec<ClaimStatus> = Vec::with_capacity(self.claims.len());
        for (index, record) in self.claims.iter().enumerate() {
            let node = index as u32;
            if record.node.index() != node {
                return Err(ClaimError::MalformedNode { node });
            }
            let view = self.arena.get(record.node)?;
            let payload = view.payload();
            let status = match view.kind() {
                CLAIM_KIND_LEAF => {
                    if payload.len() != 4 || view.children().next().is_some() {
                        return Err(ClaimError::MalformedNode { node });
                    }
                    let status = ClaimStatus::from_code(payload[0])
                        .ok_or(ClaimError::MalformedNode { node })?;
                    if payload[1] != record.subject {
                        return Err(ClaimError::MalformedNode { node });
                    }
                    // A leaf above Candidate must name a non-zero checker.
                    if status > ClaimStatus::Candidate && payload[2] == 0 {
                        return Err(ClaimError::StatusMismatch { node });
                    }
                    if status == ClaimStatus::Candidate && (payload[2] != 0 || payload[3] != 0) {
                        return Err(ClaimError::StatusMismatch { node });
                    }
                    status
                }
                CLAIM_KIND_COMPOSITION => {
                    if payload.len() != 6 {
                        return Err(ClaimError::MalformedNode { node });
                    }
                    let status = ClaimStatus::from_code(payload[0])
                        .ok_or(ClaimError::MalformedNode { node })?;
                    let kind = CompositionKind::from_code(payload[1])
                        .ok_or(ClaimError::MalformedNode { node })?;
                    if kind.code() != record.subject
                        || payload[2] > 1
                        || payload[3] > 1
                        || (payload[4] == 0 && payload[5] != 0)
                    {
                        return Err(ClaimError::MalformedNode { node });
                    }
                    let mut children = view.children().peekable();
                    if children.peek().is_none() {
                        return Err(ClaimError::MalformedNode { node });
                    }
                    let mut weakest = ClaimStatus::Proved;
                    for child in children {
                        let child_index = child.index() as usize;
                        let child_status = recomputed
                            .get(child_index)
                            .ok_or(ClaimError::MalformedNode { node })?;
                        weakest = weakest.min(*child_status);
                    }
                    let gate = CompositionGate {
                        premises: weakest,
                        domains_compatible: payload[2] == 1,
                        quantifiers_compatible: payload[3] == 1,
                        rule_verified: payload[4] != 0,
                    };
                    if gate.result_status() != status {
                        return Err(ClaimError::StatusMismatch { node });
                    }
                    status
                }
                _ => return Err(ClaimError::MalformedNode { node }),
            };
            if status != record.status {
                return Err(ClaimError::StatusMismatch { node });
            }
            recomputed.push(status);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
