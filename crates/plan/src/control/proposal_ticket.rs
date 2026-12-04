//! Restart-validatable asynchronous ticket state for external proposers.
//!
//! This is controller-owned cold state. It has no dependency on solve workers,
//! sockets, provider SDKs, or admission authority.

use super::{
    DeadlineExceeded, DeadlineStage, ProposalDeadlines, ProposalFailureClass,
    ProposalIdempotencyKey, ProposalRole, RetryAction, RetryPolicy,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PROPOSAL_TICKET_LEDGER_SCHEMA: &str = "ergodis-proposal-ticket-ledger-v3";
pub const MAX_PROPOSAL_TICKETS: usize = 65_536;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalTicketSpec {
    pub key: ProposalIdempotencyKey,
    pub request_schema: [u8; 32],
    pub request_blake3: [u8; 32],
    pub request_bytes: u64,
    pub proposer_id: u16,
    pub role: ProposalRole,
    pub deadlines: ProposalDeadlines,
    pub cost_units: u64,
    pub max_return_bytes: u64,
}

impl ProposalTicketSpec {
    pub fn validate(self) -> Result<(), ProposalTicketError> {
        validate_ticket_spec(self)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ProposalTicketStatus {
    Queued,
    Running {
        attempt: u8,
        started_ms: u64,
    },
    RetryWait {
        failed_attempt: u8,
        next_attempt: u8,
        not_before_ms: u64,
        failure: ProposalFailureClass,
        retry_action: RetryAction,
    },
    Ready {
        attempt: u8,
        completed_ms: u64,
        result_blake3: [u8; 32],
        result_bytes: u64,
    },
    TerminalFailure {
        attempt: u8,
        failed_ms: u64,
        failure: ProposalFailureClass,
        action: RetryAction,
    },
    Cancelled {
        cancelled_ms: u64,
    },
    Expired {
        stage: DeadlineStage,
        expired_ms: u64,
    },
}

impl ProposalTicketStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Ready { .. }
                | Self::TerminalFailure { .. }
                | Self::Cancelled { .. }
                | Self::Expired { .. }
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalTicketSnapshot {
    pub spec: ProposalTicketSpec,
    pub status: ProposalTicketStatus,
    pub created_ms: u64,
    pub updated_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProposalTicketLedgerSnapshot {
    pub schema: String,
    pub max_tickets: u32,
    pub tickets: Vec<ProposalTicketSnapshot>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProposalTicketSubmission {
    Created,
    Existing,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ProposalTicketClaim {
    Started { attempt: u8 },
    Deferred { not_before_ms: u64 },
    ProviderDeferred { retry_at_ms: u64 },
    ProviderBusy,
    Busy { attempt: u8 },
    Terminal { status: ProposalTicketStatus },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProposalReadyResult {
    pub result_blake3: [u8; 32],
    pub result_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProposalFailureReport {
    pub attempt: u8,
    pub failure: ProposalFailureClass,
    pub retry_policy: RetryPolicy,
    pub observed_ms: u64,
    pub provider_retry_after_ms: Option<u64>,
    pub jitter_word: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ProposalTicketError {
    #[error("proposal ticket ledger capacity is invalid or exhausted")]
    Capacity,
    #[error("proposal ticket specification is invalid")]
    InvalidSpec,
    #[error("proposal ticket snapshot is invalid")]
    InvalidSnapshot,
    #[error("proposal idempotency key already names a different request")]
    IdentityConflict,
    #[error("proposal ticket is unknown")]
    Unknown,
    #[error("proposal ticket transition is invalid")]
    InvalidTransition,
    #[error("proposal ticket controller time moved backwards")]
    ClockReversed,
    #[error("proposal result exceeds its declared byte limit")]
    ResultTooLarge,
    #[error(transparent)]
    Deadline(#[from] DeadlineExceeded),
}

#[derive(Clone, Debug)]
pub struct ProposalTicketLedger {
    max_tickets: usize,
    tickets: BTreeMap<ProposalIdempotencyKey, ProposalTicketSnapshot>,
}

impl ProposalTicketLedger {
    pub fn new(max_tickets: usize) -> Result<Self, ProposalTicketError> {
        validate_capacity(max_tickets)?;
        Ok(Self {
            max_tickets,
            tickets: BTreeMap::new(),
        })
    }

    pub fn restore(
        snapshot: ProposalTicketLedgerSnapshot,
        configured_max_tickets: usize,
        now_ms: u64,
    ) -> Result<Self, ProposalTicketError> {
        if snapshot.schema != PROPOSAL_TICKET_LEDGER_SCHEMA {
            return Err(ProposalTicketError::InvalidSnapshot);
        }
        validate_capacity(configured_max_tickets)?;
        if snapshot.max_tickets as usize != configured_max_tickets {
            return Err(ProposalTicketError::InvalidSnapshot);
        }
        if snapshot.tickets.len() > snapshot.max_tickets as usize {
            return Err(ProposalTicketError::InvalidSnapshot);
        }
        let mut tickets = BTreeMap::new();
        for ticket in snapshot.tickets {
            validate_ticket_snapshot(ticket, now_ms)?;
            if tickets.insert(ticket.spec.key, ticket).is_some() {
                return Err(ProposalTicketError::InvalidSnapshot);
            }
        }
        let mut ledger = Self {
            max_tickets: snapshot.max_tickets as usize,
            tickets,
        };
        ledger.expire_due(now_ms)?;
        Ok(ledger)
    }

    pub fn snapshot(&self) -> ProposalTicketLedgerSnapshot {
        ProposalTicketLedgerSnapshot {
            schema: PROPOSAL_TICKET_LEDGER_SCHEMA.into(),
            max_tickets: self.max_tickets as u32,
            tickets: self.tickets.values().copied().collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.tickets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tickets.is_empty()
    }

    pub fn get(&self, key: ProposalIdempotencyKey) -> Option<ProposalTicketSnapshot> {
        self.tickets.get(&key).copied()
    }

    pub fn submit(
        &mut self,
        spec: ProposalTicketSpec,
        now_ms: u64,
    ) -> Result<ProposalTicketSubmission, ProposalTicketError> {
        validate_ticket_spec(spec)?;
        if let Some(existing) = self.tickets.get(&spec.key) {
            return if existing.spec == spec {
                Ok(ProposalTicketSubmission::Existing)
            } else {
                Err(ProposalTicketError::IdentityConflict)
            };
        }
        if self.tickets.len() == self.max_tickets {
            return Err(ProposalTicketError::Capacity);
        }
        spec.deadlines.check(DeadlineStage::Queue, now_ms)?;
        self.tickets.insert(
            spec.key,
            ProposalTicketSnapshot {
                spec,
                status: ProposalTicketStatus::Queued,
                created_ms: now_ms,
                updated_ms: now_ms,
            },
        );
        Ok(ProposalTicketSubmission::Created)
    }

    pub fn claim(
        &mut self,
        key: ProposalIdempotencyKey,
        now_ms: u64,
    ) -> Result<ProposalTicketClaim, ProposalTicketError> {
        let ticket = self
            .tickets
            .get_mut(&key)
            .ok_or(ProposalTicketError::Unknown)?;
        check_clock(ticket.updated_ms, now_ms)?;
        let attempt = match ticket.status {
            ProposalTicketStatus::Queued => {
                if let Err(expired) = ticket.spec.deadlines.check(DeadlineStage::Queue, now_ms) {
                    expire(ticket, expired.stage, now_ms);
                    return Ok(ProposalTicketClaim::Terminal {
                        status: ticket.status,
                    });
                }
                0
            }
            ProposalTicketStatus::RetryWait {
                next_attempt,
                not_before_ms,
                ..
            } => {
                if now_ms < not_before_ms {
                    return Ok(ProposalTicketClaim::Deferred { not_before_ms });
                }
                if let Err(expired) = ticket
                    .spec
                    .deadlines
                    .check(DeadlineStage::Execution, now_ms)
                {
                    expire(ticket, expired.stage, now_ms);
                    return Ok(ProposalTicketClaim::Terminal {
                        status: ticket.status,
                    });
                }
                next_attempt
            }
            ProposalTicketStatus::Running { attempt, .. } => {
                return Ok(ProposalTicketClaim::Busy { attempt });
            }
            status => return Ok(ProposalTicketClaim::Terminal { status }),
        };
        ticket.status = ProposalTicketStatus::Running {
            attempt,
            started_ms: now_ms,
        };
        ticket.updated_ms = now_ms;
        Ok(ProposalTicketClaim::Started { attempt })
    }

    pub fn record_failure(
        &mut self,
        key: ProposalIdempotencyKey,
        report: ProposalFailureReport,
    ) -> Result<RetryAction, ProposalTicketError> {
        let ticket = self
            .tickets
            .get_mut(&key)
            .ok_or(ProposalTicketError::Unknown)?;
        check_clock(ticket.updated_ms, report.observed_ms)?;
        let attempt = match ticket.status {
            ProposalTicketStatus::Running { attempt, .. } if attempt == report.attempt => attempt,
            ProposalTicketStatus::RetryWait {
                failed_attempt: recorded_attempt,
                failure: recorded_failure,
                retry_action,
                ..
            } if recorded_attempt == report.attempt && recorded_failure == report.failure => {
                return Ok(retry_action);
            }
            ProposalTicketStatus::TerminalFailure {
                attempt: recorded_attempt,
                failure: recorded_failure,
                action,
                ..
            } if recorded_attempt == report.attempt && recorded_failure == report.failure => {
                return Ok(action);
            }
            _ => return Err(ProposalTicketError::InvalidTransition),
        };
        if let Err(expired) = ticket
            .spec
            .deadlines
            .check(DeadlineStage::Execution, report.observed_ms)
        {
            expire(ticket, expired.stage, report.observed_ms);
            return Ok(RetryAction::DoNotRetry);
        }
        let proposed = report.retry_policy.decide(
            report.failure,
            attempt,
            report.observed_ms,
            ticket.spec.deadlines.execute_by_ms,
            report.provider_retry_after_ms,
            report.jitter_word,
        );
        let wait_until = match proposed {
            RetryAction::RetryAt { not_before_ms } => Some(not_before_ms),
            RetryAction::CircuitOpen { until_ms } => Some(until_ms),
            RetryAction::DoNotRetry | RetryAction::RebaseRequired | RetryAction::ReduceScope => {
                None
            }
        };
        let applied = if let (Some(not_before_ms), Some(next_attempt)) =
            (wait_until, attempt.checked_add(1))
        {
            if not_before_ms <= ticket.spec.deadlines.execute_by_ms {
                ticket.status = ProposalTicketStatus::RetryWait {
                    failed_attempt: attempt,
                    next_attempt,
                    not_before_ms,
                    failure: report.failure,
                    retry_action: proposed,
                };
                proposed
            } else {
                terminal_failure(
                    ticket,
                    attempt,
                    report.failure,
                    RetryAction::DoNotRetry,
                    report.observed_ms,
                );
                RetryAction::DoNotRetry
            }
        } else {
            let action = if wait_until.is_some() {
                RetryAction::DoNotRetry
            } else {
                proposed
            };
            terminal_failure(ticket, attempt, report.failure, action, report.observed_ms);
            action
        };
        ticket.updated_ms = report.observed_ms;
        Ok(applied)
    }

    pub fn complete(
        &mut self,
        key: ProposalIdempotencyKey,
        completed_attempt: u8,
        result_blake3: [u8; 32],
        result_bytes: u64,
        now_ms: u64,
    ) -> Result<(), ProposalTicketError> {
        let ticket = self
            .tickets
            .get_mut(&key)
            .ok_or(ProposalTicketError::Unknown)?;
        check_clock(ticket.updated_ms, now_ms)?;
        let attempt = match ticket.status {
            ProposalTicketStatus::Running { attempt, .. } if attempt == completed_attempt => {
                attempt
            }
            ProposalTicketStatus::Ready {
                attempt,
                result_blake3: recorded_blake3,
                result_bytes: recorded_bytes,
                ..
            } if attempt == completed_attempt
                && recorded_blake3 == result_blake3
                && recorded_bytes == result_bytes =>
            {
                return Ok(());
            }
            ProposalTicketStatus::Ready { .. } => {
                return Err(ProposalTicketError::IdentityConflict);
            }
            _ => return Err(ProposalTicketError::InvalidTransition),
        };
        if result_bytes > ticket.spec.max_return_bytes {
            return Err(ProposalTicketError::ResultTooLarge);
        }
        if let Err(expired) = ticket
            .spec
            .deadlines
            .check(DeadlineStage::Execution, now_ms)
        {
            expire(ticket, expired.stage, now_ms);
            return Err(ProposalTicketError::Deadline(expired));
        }
        ticket.status = ProposalTicketStatus::Ready {
            attempt,
            completed_ms: now_ms,
            result_blake3,
            result_bytes,
        };
        ticket.updated_ms = now_ms;
        Ok(())
    }

    pub fn result(
        &mut self,
        key: ProposalIdempotencyKey,
        now_ms: u64,
    ) -> Result<ProposalReadyResult, ProposalTicketError> {
        let ticket = self
            .tickets
            .get_mut(&key)
            .ok_or(ProposalTicketError::Unknown)?;
        check_clock(ticket.updated_ms, now_ms)?;
        let ready = ready_result(ticket.status)?;
        if let Err(expired) = ticket
            .spec
            .deadlines
            .check(DeadlineStage::ResultRetention, now_ms)
        {
            if matches!(ticket.status, ProposalTicketStatus::Ready { .. }) {
                expire(ticket, expired.stage, now_ms);
            }
            return Err(ProposalTicketError::Deadline(expired));
        }
        Ok(ready)
    }

    pub fn admission_result(
        &self,
        key: ProposalIdempotencyKey,
        now_ms: u64,
    ) -> Result<ProposalReadyResult, ProposalTicketError> {
        let ticket = self.tickets.get(&key).ok_or(ProposalTicketError::Unknown)?;
        check_clock(ticket.updated_ms, now_ms)?;
        let ready = ready_result(ticket.status)?;
        ticket
            .spec
            .deadlines
            .check(DeadlineStage::Admission, now_ms)?;
        Ok(ready)
    }

    pub fn cancel(
        &mut self,
        key: ProposalIdempotencyKey,
        now_ms: u64,
    ) -> Result<bool, ProposalTicketError> {
        let ticket = self
            .tickets
            .get_mut(&key)
            .ok_or(ProposalTicketError::Unknown)?;
        check_clock(ticket.updated_ms, now_ms)?;
        if ticket.status.is_terminal() {
            return Ok(false);
        }
        let deadline_stage = match ticket.status {
            ProposalTicketStatus::Queued => Some(DeadlineStage::Queue),
            ProposalTicketStatus::Running { .. } | ProposalTicketStatus::RetryWait { .. } => {
                Some(DeadlineStage::Execution)
            }
            _ => None,
        };
        if let Some(stage) = deadline_stage {
            if ticket.spec.deadlines.check(stage, now_ms).is_err() {
                expire(ticket, stage, now_ms);
                return Ok(false);
            }
        }
        ticket.status = ProposalTicketStatus::Cancelled {
            cancelled_ms: now_ms,
        };
        ticket.updated_ms = now_ms;
        Ok(true)
    }

    pub fn expire_due(&mut self, now_ms: u64) -> Result<usize, ProposalTicketError> {
        if self
            .tickets
            .values()
            .any(|ticket| ticket.updated_ms > now_ms)
        {
            return Err(ProposalTicketError::ClockReversed);
        }
        let mut expired = 0;
        for ticket in self.tickets.values_mut() {
            let stage = match ticket.status {
                ProposalTicketStatus::Queued if now_ms > ticket.spec.deadlines.queue_by_ms => {
                    Some(DeadlineStage::Queue)
                }
                ProposalTicketStatus::Running { .. } | ProposalTicketStatus::RetryWait { .. }
                    if now_ms > ticket.spec.deadlines.execute_by_ms =>
                {
                    Some(DeadlineStage::Execution)
                }
                ProposalTicketStatus::Ready { .. }
                    if now_ms > ticket.spec.deadlines.retain_until_ms =>
                {
                    Some(DeadlineStage::ResultRetention)
                }
                _ => None,
            };
            if let Some(stage) = stage {
                expire(ticket, stage, now_ms);
                expired += 1;
            }
        }
        Ok(expired)
    }
}

fn validate_capacity(max_tickets: usize) -> Result<(), ProposalTicketError> {
    if max_tickets == 0 || max_tickets > MAX_PROPOSAL_TICKETS {
        Err(ProposalTicketError::Capacity)
    } else {
        Ok(())
    }
}

fn validate_ticket_spec(spec: ProposalTicketSpec) -> Result<(), ProposalTicketError> {
    if spec.request_bytes == 0
        || spec.cost_units == 0
        || spec.max_return_bytes == 0
        || ProposalDeadlines::new(
            spec.deadlines.queue_by_ms,
            spec.deadlines.execute_by_ms,
            spec.deadlines.retain_until_ms,
            spec.deadlines.admit_by_ms,
        )
        .is_err()
    {
        return Err(ProposalTicketError::InvalidSpec);
    }
    Ok(())
}

fn validate_ticket_snapshot(
    ticket: ProposalTicketSnapshot,
    now_ms: u64,
) -> Result<(), ProposalTicketError> {
    validate_ticket_spec(ticket.spec).map_err(|_| ProposalTicketError::InvalidSnapshot)?;
    if ticket.created_ms > ticket.updated_ms || ticket.updated_ms > now_ms {
        return Err(ProposalTicketError::InvalidSnapshot);
    }
    let valid = match ticket.status {
        ProposalTicketStatus::Queued => true,
        ProposalTicketStatus::Running { started_ms, .. } => {
            started_ms >= ticket.created_ms
                && started_ms <= ticket.updated_ms
                && started_ms <= ticket.spec.deadlines.execute_by_ms
        }
        ProposalTicketStatus::RetryWait {
            failed_attempt,
            next_attempt,
            not_before_ms,
            retry_action,
            ..
        } => {
            failed_attempt.checked_add(1) == Some(next_attempt)
                && retry_action_time(retry_action) == Some(not_before_ms)
                && not_before_ms >= ticket.updated_ms
                && not_before_ms <= ticket.spec.deadlines.execute_by_ms
        }
        ProposalTicketStatus::Ready {
            completed_ms,
            result_bytes,
            ..
        } => {
            completed_ms >= ticket.created_ms
                && completed_ms <= ticket.updated_ms
                && completed_ms <= ticket.spec.deadlines.execute_by_ms
                && result_bytes <= ticket.spec.max_return_bytes
        }
        ProposalTicketStatus::TerminalFailure {
            failed_ms, action, ..
        } => {
            failed_ms >= ticket.created_ms
                && failed_ms <= ticket.updated_ms
                && failed_ms <= ticket.spec.deadlines.execute_by_ms
                && retry_action_time(action).is_none()
        }
        ProposalTicketStatus::Cancelled { cancelled_ms } => {
            cancelled_ms >= ticket.created_ms && cancelled_ms <= ticket.updated_ms
        }
        ProposalTicketStatus::Expired { stage, expired_ms } => {
            expired_ms >= ticket.created_ms
                && expired_ms <= ticket.updated_ms
                && expired_ms > ticket.spec.deadlines.deadline(stage)
        }
    };
    if valid {
        Ok(())
    } else {
        Err(ProposalTicketError::InvalidSnapshot)
    }
}

fn check_clock(updated_ms: u64, now_ms: u64) -> Result<(), ProposalTicketError> {
    if now_ms < updated_ms {
        Err(ProposalTicketError::ClockReversed)
    } else {
        Ok(())
    }
}

fn ready_result(status: ProposalTicketStatus) -> Result<ProposalReadyResult, ProposalTicketError> {
    if let ProposalTicketStatus::Ready {
        result_blake3,
        result_bytes,
        ..
    } = status
    {
        Ok(ProposalReadyResult {
            result_blake3,
            result_bytes,
        })
    } else {
        Err(ProposalTicketError::InvalidTransition)
    }
}

fn retry_action_time(action: RetryAction) -> Option<u64> {
    match action {
        RetryAction::RetryAt { not_before_ms } => Some(not_before_ms),
        RetryAction::CircuitOpen { until_ms } => Some(until_ms),
        RetryAction::DoNotRetry | RetryAction::RebaseRequired | RetryAction::ReduceScope => None,
    }
}

fn terminal_failure(
    ticket: &mut ProposalTicketSnapshot,
    attempt: u8,
    failure: ProposalFailureClass,
    action: RetryAction,
    now_ms: u64,
) {
    ticket.status = ProposalTicketStatus::TerminalFailure {
        attempt,
        failed_ms: now_ms,
        failure,
        action,
    };
}

fn expire(ticket: &mut ProposalTicketSnapshot, stage: DeadlineStage, now_ms: u64) {
    ticket.status = ProposalTicketStatus::Expired {
        stage,
        expired_ms: now_ms,
    };
    ticket.updated_ms = now_ms;
}

#[cfg(test)]
mod tests;
