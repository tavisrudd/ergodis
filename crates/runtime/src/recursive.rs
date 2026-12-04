//! Sequenced finite recursive queries with independently checked fact updates.
//!
//! Admission and serialization are cold. The rules crate owns the allocation-free
//! evaluator; the verifier independently checks each proposed transition before
//! source, workspace, sequence and certificate are committed together.

use ergodis_contract::composition_graph;
use ergodis_contract::rule_contract::{self, Carrier, Certificate, Program};
use ergodis_contract::weight::BoundedMinPlus;
use ergodis_rules::{Evaluation, WeightedRulePlan, Workspace};
use ergodis_verify::composition_graph::VerifiedGraph;
use ergodis_verify::grounded::{self, Verified};
use serde::{Deserialize, Serialize};
use thiserror::Error;

const MAX_UPDATES: u32 = 1_000_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FactReplacement {
    pub schema: u32,
    #[serde(with = "crate::repository_journal::decimal")]
    pub expected_sequence: u64,
    pub expected_source: [u8; 32],
    pub relation: String,
    pub tuple: Vec<u32>,
    pub expected_old: u32,
    pub value: u32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UpdateKind {
    Fresh,
    Improvement,
    Retraction,
    Unchanged,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Work {
    pub kind: UpdateKind,
    /// Sweeps of the producer for this operation, not a from-zero certificate bound.
    pub propagation_rounds: u32,
    pub product_checks: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub schema: u32,
    #[serde(with = "crate::repository_journal::decimal")]
    pub sequence: u64,
    pub remaining_updates: u32,
    pub certificate: Certificate,
    pub work: Work,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("recursive query limit or schema is invalid")]
    Limit,
    #[error("fact replacement is stale for the held source, sequence or input")]
    Stale,
    #[error(transparent)]
    Rule(#[from] rule_contract::Error),
    #[error(transparent)]
    Replay(#[from] composition_graph::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

pub struct RecursiveQuery {
    plan: WeightedRulePlan,
    workspace: Workspace,
    checked: VerifiedGraph<BoundedMinPlus>,
    certificate: Certificate,
    work: Work,
    max_updates: u32,
}

impl RecursiveQuery {
    pub fn new(source: Program, max_updates: u32) -> Result<Self, Error> {
        if max_updates == 0 || max_updates > MAX_UPDATES {
            return Err(Error::Limit);
        }
        let plan = WeightedRulePlan::new(source)?;
        if plan.carrier() != Carrier::BoundedMinPlus {
            return Err(rule_contract::Error::Schema.into());
        }
        let mut workspace = plan.workspace();
        let evaluation = plan.evaluate_into(&mut workspace)?;
        let mut certificate = plan.current_certificate(&workspace)?;
        // Keep the checker budget valid for later inputs whose convergence is
        // slower than the initial instance. `round_bound` = `min(N, M + 1)`
        // depends only on the grounded equations, which `with_fact` leaves
        // unchanged, so the retained `VerifiedGraph` limit stays a valid
        // from-zero bound for every later input vector of this grounding.
        certificate.rounds = plan.round_bound();
        let checked = match grounded::verify(plan.source(), &certificate)? {
            Verified::BoundedMinPlus(checked) => checked,
            Verified::Boolean(_) => return Err(rule_contract::Error::Schema.into()),
        };
        Ok(Self {
            plan,
            workspace,
            checked,
            certificate,
            work: work(UpdateKind::Fresh, evaluation),
            max_updates,
        })
    }

    pub fn from_json(source: &[u8], max_updates: u32) -> Result<Self, Error> {
        Self::new(rule_contract::decode_program(source)?, max_updates)
    }

    pub fn source(&self) -> &Program {
        self.plan.source()
    }

    pub fn sequence(&self) -> u64 {
        self.checked.sequence()
    }

    pub fn source_id(&self) -> [u8; 32] {
        self.plan.source_id()
    }

    pub fn input(&self, relation: &str, tuple: &[u32]) -> Result<u32, Error> {
        let slot = self.plan.fact_slot(relation, tuple)?;
        self.plan.input(slot).ok_or(Error::Limit)
    }

    pub fn values(&self) -> &[u32] {
        &self.certificate.values
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            schema: 1,
            sequence: self.sequence(),
            remaining_updates: self.max_updates - self.sequence() as u32,
            certificate: self.certificate.clone(),
            work: self.work.clone(),
        }
    }

    pub fn snapshot_json(&self) -> Result<String, Error> {
        Ok(serde_json::to_string(&self.snapshot())?)
    }

    /// Every recoverable failure leaves the held query unchanged. A successful
    /// replacement consumes exactly one revision, including a no-op replacement.
    pub fn replace(&mut self, request: &FactReplacement) -> Result<Snapshot, Error> {
        if request.schema != 1 || self.sequence() >= u64::from(self.max_updates) {
            return Err(Error::Limit);
        }
        if request.expected_sequence != self.sequence()
            || request.expected_source != self.plan.source_id()
        {
            return Err(Error::Stale);
        }
        let slot = self.plan.fact_slot(&request.relation, &request.tuple)?;
        if self.plan.input(slot) != Some(request.expected_old) {
            return Err(Error::Stale);
        }
        let updated = self
            .plan
            .with_fact(&request.relation, &request.tuple, request.value)?;
        let mut candidate = self.workspace.clone();
        let evaluation = self.plan.update_into(&updated, &mut candidate)?;
        let mut certificate = updated.current_certificate(&candidate)?;
        certificate.rounds = updated.round_bound();
        let claim: Vec<_> = certificate
            .values
            .iter()
            .copied()
            .map(BoundedMinPlus)
            .collect();
        let mut checked = self.checked.clone();
        checked.replace_input(
            self.sequence(),
            slot,
            BoundedMinPlus(request.expected_old),
            BoundedMinPlus(request.value),
            &claim,
        )?;
        let kind = match request.value.cmp(&request.expected_old) {
            std::cmp::Ordering::Less => UpdateKind::Improvement,
            std::cmp::Ordering::Greater => UpdateKind::Retraction,
            std::cmp::Ordering::Equal => UpdateKind::Unchanged,
        };
        self.plan = updated;
        self.workspace = candidate;
        self.checked = checked;
        self.certificate = certificate;
        self.work = work(kind, evaluation);
        Ok(self.snapshot())
    }

    pub fn replace_json(&mut self, request: &[u8]) -> Result<String, Error> {
        if request.len() > rule_contract::MAX_BYTES {
            return Err(Error::Limit);
        }
        let request: FactReplacement = serde_json::from_slice(request)?;
        Ok(serde_json::to_string(&self.replace(&request)?)?)
    }

    /// Mathematical replay of a certificate against this query's current source.
    /// Sequence and resource metadata are runtime observations, not proof authority.
    pub fn verify(&self, certificate: &Certificate) -> Result<(), Error> {
        self.plan.verify(certificate)?;
        Ok(())
    }
}

fn work(kind: UpdateKind, evaluation: Evaluation) -> Work {
    Work {
        kind,
        propagation_rounds: evaluation.rounds,
        product_checks: evaluation.product_checks,
    }
}
