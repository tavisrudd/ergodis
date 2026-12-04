//! Recursive minimum fork-depth readouts over a supplied campaign catalogue.
//!
//! Every non-start record must have its exact parent boundary in the catalogue.
//! Parent links are checked with the existing RunRecord contract. The query
//! counts fork edges between runs; same-run updates do not add depth. Root-set
//! changes are fact replacements in a retained finite min-plus query.

use crate::recursive::{FactReplacement, RecursiveQuery, Snapshot};
use crate::run_record::{RecordPayload, RunId, RunRecord};
use ergodis_contract::rule_contract::{parse_rules, Fact, Program, Relation, SCHEMA};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use thiserror::Error;

const MAX_RECORDS: usize = 4096;
const MAX_BYTES: usize = 4 << 20;

#[derive(Debug, Error)]
pub enum Error {
    #[error("lineage catalogue is incomplete, ambiguous or exceeds its limits")]
    Catalogue,
    #[error("lineage readout does not match this catalogue or checked query")]
    Claim,
    #[error(transparent)]
    Query(#[from] crate::recursive::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Depth {
    pub run: String,
    pub forks: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Readout {
    pub schema: u32,
    pub catalogue_id: [u8; 32],
    pub depths: Vec<Depth>,
    pub query: Snapshot,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    schema: u32,
    records: Vec<Vec<u8>>,
    origin: String,
    max_updates: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OriginReplacement {
    schema: u32,
    #[serde(with = "crate::repository_journal::decimal")]
    expected_sequence: u64,
    expected_catalogue: [u8; 32],
    run: String,
    enabled: bool,
}

pub struct LineageReadout {
    runs: Vec<RunId>,
    catalogue_id: [u8; 32],
    query: RecursiveQuery,
}

impl LineageReadout {
    pub fn new(records: &[RunRecord], origin: RunId, max_updates: u32) -> Result<Self, Error> {
        if records.is_empty() || records.len() > MAX_RECORDS {
            return Err(Error::Catalogue);
        }
        let mut boundaries = BTreeMap::new();
        let mut positions = BTreeSet::new();
        let mut runs = BTreeSet::new();
        for record in records {
            if boundaries.insert(record.id(), record).is_some()
                || !positions.insert((record.run_id(), record.sequence()))
            {
                return Err(Error::Catalogue);
            }
            runs.insert(record.run_id());
        }
        if runs.len() > 32 || !runs.contains(&origin) {
            return Err(Error::Catalogue);
        }
        let runs: Vec<_> = runs.into_iter().collect();
        let index: BTreeMap<_, _> = runs
            .iter()
            .enumerate()
            .map(|(i, run)| (*run, i as u32))
            .collect();
        let mut facts = vec![Fact {
            relation: "depth".into(),
            tuple: vec![index[&origin]],
            cost: 0,
        }];
        for record in records {
            let parent = match record.payload() {
                RecordPayload::Start { .. } => continue,
                RecordPayload::Update { .. } => record.predecessor().ok_or(Error::Catalogue)?,
                RecordPayload::Fork {
                    parent_boundary, ..
                } => *parent_boundary,
            };
            let parent = boundaries.get(&parent).ok_or(Error::Catalogue)?;
            record.check_parent(parent).map_err(|_| Error::Catalogue)?;
            if let RecordPayload::Fork { parent_run, .. } = record.payload() {
                facts.push(Fact {
                    relation: "fork".into(),
                    tuple: vec![index[parent_run], index[&record.run_id()]],
                    cost: 1,
                });
            }
        }
        facts.sort_by(|a, b| (&a.relation, &a.tuple).cmp(&(&b.relation, &b.tuple)));
        let program = Program {
            schema: SCHEMA.into(),
            semiring: "bounded-min-plus-u32".into(),
            stability: 0,
            domain: runs.len() as u32,
            relations: vec![
                Relation {
                    name: "fork".into(),
                    arity: 2,
                    input: true,
                },
                Relation {
                    name: "depth".into(),
                    arity: 1,
                    input: false,
                },
            ],
            facts,
            rules: parse_rules("depth(y) :- depth(x), fork(x,y).").map_err(|_| Error::Catalogue)?,
            symmetries: vec![],
        };
        let mut hash = Sha256::new();
        hash.update(b"campaign-fork-depth.v1");
        for id in boundaries.keys() {
            hash.update(id.as_bytes());
        }
        Ok(Self {
            runs,
            catalogue_id: hash.finalize().into(),
            query: RecursiveQuery::new(program, max_updates)?,
        })
    }

    pub fn from_json(input: &[u8]) -> Result<Self, Error> {
        if input.len() > MAX_BYTES {
            return Err(Error::Catalogue);
        }
        let input: Input = serde_json::from_slice(input)?;
        if input.schema != 1 || input.records.len() > MAX_RECORDS {
            return Err(Error::Catalogue);
        }
        let origin = RunId::from_str(&input.origin).map_err(|_| Error::Catalogue)?;
        let records = input
            .records
            .iter()
            .map(|bytes| RunRecord::decode(bytes).map_err(|_| Error::Catalogue))
            .collect::<Result<Vec<_>, _>>()?;
        Self::new(&records, origin, input.max_updates)
    }

    pub fn sequence(&self) -> u64 {
        self.query.sequence()
    }

    pub fn catalogue_id(&self) -> [u8; 32] {
        self.catalogue_id
    }

    pub fn source(&self) -> &Program {
        self.query.source()
    }

    pub fn readout(&self) -> Readout {
        let offset = self.runs.len() * self.runs.len();
        let depths = self
            .runs
            .iter()
            .enumerate()
            .map(|(i, run)| {
                let value = self.query.values()[offset + i];
                Depth {
                    run: run.to_string(),
                    forks: (value != u32::MAX).then_some(value),
                }
            })
            .collect();
        Readout {
            schema: 1,
            catalogue_id: self.catalogue_id,
            depths,
            query: self.query.snapshot(),
        }
    }

    pub fn readout_json(&self) -> Result<String, Error> {
        Ok(serde_json::to_string(&self.readout())?)
    }

    /// Add or remove one origin. Adding an origin propagates improvements;
    /// removing one restarts, so old origins cannot support retained depths.
    pub fn set_origin(
        &mut self,
        expected_sequence: u64,
        run: RunId,
        enabled: bool,
    ) -> Result<Readout, Error> {
        let position = self
            .runs
            .binary_search(&run)
            .map_err(|_| Error::Catalogue)? as u32;
        let request = FactReplacement {
            schema: 1,
            expected_sequence,
            expected_source: self.query.source_id(),
            relation: "depth".into(),
            tuple: vec![position],
            expected_old: self.query.input("depth", &[position])?,
            value: if enabled { 0 } else { u32::MAX },
        };
        self.query.replace(&request)?;
        Ok(self.readout())
    }

    pub fn set_origin_json(&mut self, input: &[u8]) -> Result<String, Error> {
        if input.len() > MAX_BYTES {
            return Err(Error::Catalogue);
        }
        let request: OriginReplacement = serde_json::from_slice(input)?;
        if request.schema != 1 || request.expected_catalogue != self.catalogue_id {
            return Err(Error::Catalogue);
        }
        let run = RunId::from_str(&request.run).map_err(|_| Error::Catalogue)?;
        Ok(serde_json::to_string(&self.set_origin(
            request.expected_sequence,
            run,
            request.enabled,
        )?)?)
    }

    /// Verify mathematical values and their mapping to this supplied catalogue.
    /// Runtime sequence/resource metadata must also equal the held observation.
    pub fn verify_readout(&self, readout: &Readout) -> Result<(), Error> {
        if readout != &self.readout() {
            return Err(Error::Claim);
        }
        self.query.verify(&readout.query.certificate)?;
        Ok(())
    }
}
