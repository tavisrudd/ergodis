//! Exhaustive checking of a supplied finite lowering square G(F(x,e))=H(G(x),e).
//!
//! Tables are cold admission data. This checker establishes the square only for
//! the complete finite model supplied by the caller; source-language semantics
//! and the completeness of a family adapter are separate obligations.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

const MAX_CELLS: usize = 1_048_576;

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("invalid or excessive finite lowering model")]
    Model,
    #[error("finite lowering certificate is not bound to this model")]
    Binding,
    #[error("invalid finite summary transition table")]
    Candidate,
    #[error("lowering square fails at source {0:?}")]
    Mismatch(Counterexample),
    #[error("claimed incompatible lowering fiber is not an obstruction")]
    Obstruction,
}

/// Total finite source transitions and a surjective lowering into summary IDs.
#[derive(Clone, Debug)]
pub struct Model {
    events: u32,
    summaries: u32,
    lowering: Box<[u32]>,
    source_steps: Box<[u32]>,
    id: [u8; 32],
}

impl Model {
    pub fn new(
        events: u32,
        summaries: u32,
        lowering: Vec<u32>,
        source_steps: Vec<u32>,
    ) -> Result<Self, Error> {
        if events == 0
            || events > 256
            || summaries == 0
            || summaries > 65_536
            || lowering.is_empty()
            || lowering.len() > 65_536
            || lowering.len().checked_mul(events as usize) != Some(source_steps.len())
            || source_steps.len() > MAX_CELLS
            || (summaries as usize) * (events as usize) > MAX_CELLS
            || lowering.iter().any(|&s| s >= summaries)
            || source_steps.iter().any(|&s| s as usize >= lowering.len())
        {
            return Err(Error::Model);
        }
        let mut seen = vec![false; summaries as usize];
        for &summary in &lowering {
            seen[summary as usize] = true;
        }
        if seen.contains(&false) {
            return Err(Error::Model);
        }
        let mut hash = Sha256::new();
        hash.update(b"finite-lowering-model.v1");
        hash.update(events.to_le_bytes());
        hash.update(summaries.to_le_bytes());
        hash.update((lowering.len() as u32).to_le_bytes());
        for value in lowering.iter().chain(&source_steps) {
            hash.update(value.to_le_bytes());
        }
        Ok(Self {
            events,
            summaries,
            lowering: lowering.into_boxed_slice(),
            source_steps: source_steps.into_boxed_slice(),
            id: hash.finalize().into(),
        })
    }

    pub fn id(&self) -> [u8; 32] {
        self.id
    }
    pub fn source_count(&self) -> u32 {
        self.lowering.len() as u32
    }
    pub fn event_count(&self) -> u32 {
        self.events
    }
    pub fn summary_count(&self) -> u32 {
        self.summaries
    }
    pub fn lower(&self, source: u32) -> Option<u32> {
        self.lowering.get(source as usize).copied()
    }
    pub fn step(&self, source: u32, event: u32) -> Option<u32> {
        if source >= self.source_count() || event >= self.events {
            return None;
        }
        Some(self.source_steps[(source * self.events + event) as usize])
    }

    /// Return the first failed square, or certify that every source/event cell agrees.
    pub fn counterexample(&self, summary_steps: &[u32]) -> Result<Option<Counterexample>, Error> {
        if summary_steps.len() != (self.summaries * self.events) as usize
            || summary_steps.iter().any(|&s| s >= self.summaries)
        {
            return Err(Error::Candidate);
        }
        for source in 0..self.source_count() {
            for event in 0..self.events {
                let summary = self.lowering[source as usize];
                let after = self.source_steps[(source * self.events + event) as usize];
                let expected = self.lowering[after as usize];
                let claimed = summary_steps[(summary * self.events + event) as usize];
                if expected != claimed {
                    return Ok(Some(Counterexample {
                        source,
                        event,
                        summary,
                        expected,
                        claimed,
                    }));
                }
            }
        }
        Ok(None)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Counterexample {
    pub source: u32,
    pub event: u32,
    pub summary: u32,
    pub expected: u32,
    pub claimed: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Certificate {
    pub schema: u32,
    pub model_id: [u8; 32],
    pub summary_steps: Vec<u32>,
}

/// Checked incompatibility: equal summaries before one event, unequal after it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Obstruction {
    pub schema: u32,
    pub model_id: [u8; 32],
    pub left: u32,
    pub right: u32,
    pub event: u32,
}

/// Opaque evidence of exhaustive checking of one model and candidate table.
#[derive(Clone, Debug)]
pub struct CheckedSquare {
    model_id: [u8; 32],
    certificate_id: [u8; 32],
    checked_cells: u32,
}

impl CheckedSquare {
    pub fn model_id(&self) -> [u8; 32] {
        self.model_id
    }
    pub fn certificate_id(&self) -> [u8; 32] {
        self.certificate_id
    }
    pub fn checked_cells(&self) -> u32 {
        self.checked_cells
    }
}

pub fn verify(model: &Model, certificate: &Certificate) -> Result<CheckedSquare, Error> {
    if certificate.schema != 1 || certificate.model_id != model.id {
        return Err(Error::Binding);
    }
    if let Some(counterexample) = model.counterexample(&certificate.summary_steps)? {
        return Err(Error::Mismatch(counterexample));
    }
    let mut hash = Sha256::new();
    hash.update(b"finite-lowering-certificate.v1");
    hash.update(model.id);
    for step in &certificate.summary_steps {
        hash.update(step.to_le_bytes());
    }
    Ok(CheckedSquare {
        model_id: model.id,
        certificate_id: hash.finalize().into(),
        checked_cells: model.source_count() * model.events,
    })
}

pub fn verify_obstruction(model: &Model, obstruction: &Obstruction) -> Result<(), Error> {
    if obstruction.schema != 1 || obstruction.model_id != model.id {
        return Err(Error::Binding);
    }
    let left = model
        .step(obstruction.left, obstruction.event)
        .ok_or(Error::Obstruction)?;
    let right = model
        .step(obstruction.right, obstruction.event)
        .ok_or(Error::Obstruction)?;
    if model.lower(obstruction.left) != model.lower(obstruction.right)
        || model.lower(left) == model.lower(right)
    {
        return Err(Error::Obstruction);
    }
    Ok(())
}
