//! Complete sparse-scheduler result and dominance trace inspection.
use crate::dense_fields::*;
use crate::scheduler_dense::ordered_family_source_identity;
use crate::{
    scheduler::{WeightedParallelRepairResult, WeightedRepairChoice},
    scheduler_dominance::{DominanceCounters, DominanceLayout, DominanceMode, DominanceWitness},
};
use ergodis_certificate_codec::{
    DecodeLimits, DecoderRegistration, DensePayload, Error, Header, JsonWriter, PayloadReader,
    PayloadWriter, Result,
};
use sha2::{Digest, Sha256};
use std::{borrow::Cow, io::Write};
pub const FORMAT: &str = "scheduling-dominance.le.v1";
#[derive(Clone, Debug)]
pub struct DominanceSource {
    fleet: [u8; 32],
    capacities: Vec<u32>,
    jobs: u32,
    identity: [u8; 32],
}
fn identity(fleet: &[u8; 32], capacities: &[u32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"scheduling-dominance-source-v1");
    h.update(fleet);
    h.update((capacities.len() as u32).to_le_bytes());
    for v in capacities {
        h.update(v.to_le_bytes());
    }
    h.finalize().into()
}
impl DominanceSource {
    pub fn new(capacities: &[u32], families: &[Vec<Vec<u32>>]) -> Result<Self> {
        if capacities.is_empty()
            || capacities.len() > 64
            || families.len() > 4096
            || families.iter().any(|f| {
                u32::try_from(f.len()).is_err() || f.iter().any(|v| v.len() != capacities.len())
            })
        {
            return Err(Error::NonCanonical("dominance source shape"));
        }
        let fleet = ordered_family_source_identity(capacities.len(), families);
        Ok(Self {
            fleet,
            capacities: capacities.to_vec(),
            jobs: families.len() as u32,
            identity: identity(&fleet, capacities),
        })
    }
    pub fn source_identity(&self) -> &[u8; 32] {
        &self.identity
    }
}
fn mode_code(mode: DominanceMode) -> u32 {
    match mode {
        DominanceMode::Legacy => 0,
        DominanceMode::Exact => 1,
        DominanceMode::ClampedSuffix => 2,
    }
}
fn mode_parse(mode: u32) -> Result<DominanceMode> {
    match mode {
        0 => Ok(DominanceMode::Legacy),
        1 => Ok(DominanceMode::Exact),
        2 => Ok(DominanceMode::ClampedSuffix),
        _ => Err(Error::NonCanonical("dominance mode")),
    }
}
/// Complete result, borrowed by producers and owned after decoding.
/// Construction does not search, replay a source or grant admission.
pub struct DominancePayload<'a> {
    source: Cow<'a, DominanceSource>,
    result: Cow<'a, WeightedParallelRepairResult>,
    mode: DominanceMode,
}
impl<'a> DominancePayload<'a> {
    pub fn new(
        source: &'a DominanceSource,
        result: &'a WeightedParallelRepairResult,
        mode: DominanceMode,
    ) -> Result<Self> {
        let value = Self {
            source: Cow::Borrowed(source),
            result: Cow::Borrowed(result),
            mode,
        };
        value.check()?;
        Ok(value)
    }
    fn check(&self) -> Result<()> {
        check(&self.source, &self.result, self.mode)
    }
    /// Replay original-source assignment feasibility and every existing local
    /// dominance comparison. This does not establish global optimality or prove
    /// that each packed state was reachable from the original source.
    pub fn replay_original(&self, capacities: &[u32], families: &[Vec<Vec<u32>>]) -> Result<()> {
        self.check()?;
        let expected = DominanceSource::new(capacities, families)?;
        if expected.identity != self.source.identity {
            return Err(Error::SourceMismatch);
        }
        if expected.jobs != self.source.jobs {
            return Err(Error::NonCanonical("dominance source family count"));
        }
        for choice in &self.result.assignment {
            let family = families
                .get(choice.demand as usize)
                .ok_or(Error::NonCanonical("dominance original demand"))?;
            if !family.iter().any(|v| v.as_slice() == choice.loads.as_ref()) {
                return Err(Error::NonCanonical("dominance original option"));
            }
        }
        if self
            .result
            .total_loads
            .iter()
            .zip(capacities)
            .any(|(&v, &cap)| v > u64::from(cap))
        {
            return Err(Error::NonCanonical("dominance source capacity"));
        }
        let n = self
            .result
            .replay_dominance()
            .map_err(|_| Error::NonCanonical("dominance comparison"))?;
        if n != self.result.dominance.pruned_states {
            return Err(Error::NonCanonical("dominance missing witness"));
        }
        Ok(())
    }
}
fn check(
    source: &DominanceSource,
    value: &WeightedParallelRepairResult,
    mode: DominanceMode,
) -> Result<()> {
    count(value.assignment.len(), 4096)?;
    count(value.unmatched_demands.len(), 4096)?;
    count(value.dominance_witnesses.len(), 4_194_304)?;
    count(value.dominance_layer_starts.len(), 4096)?;
    if value.total_loads.len() != source.capacities.len()
        || value.assignment.len() + value.unmatched_demands.len() != source.jobs as usize
        || value.dominance.pruned_states != value.dominance_witnesses.len() as u64
    {
        return Err(Error::NonCanonical("dominance result counts"));
    }
    // The format records dominance deletions only.
    if !value.count_bound.witnesses.is_empty() {
        return Err(Error::Refused("dominance count-bound deletions"));
    }
    if value.count_bound.exhausted != 0 {
        return Err(Error::Refused("dominance depth-first answer"));
    }
    let mut seen = [false; 4096];
    for choice in &value.assignment {
        if choice.demand >= source.jobs
            || choice.loads.len() != source.capacities.len()
            || std::mem::replace(&mut seen[choice.demand as usize], true)
        {
            return Err(Error::NonCanonical("dominance assignment"));
        }
    }
    for &demand in &value.unmatched_demands {
        if demand >= source.jobs || std::mem::replace(&mut seen[demand as usize], true) {
            return Err(Error::NonCanonical("dominance unmatched"));
        }
    }
    for r in 0..source.capacities.len() {
        if value
            .assignment
            .iter()
            .map(|c| u64::from(c.loads[r]))
            .sum::<u64>()
            != value.total_loads[r]
        {
            return Err(Error::NonCanonical("dominance totals"));
        }
    }
    let mut previous = 0;
    for (i, &start) in value.dominance_layer_starts.iter().enumerate() {
        if (i == 0 && start != 0)
            || start < previous
            || start as usize > value.dominance_witnesses.len()
        {
            return Err(Error::NonCanonical("dominance layer bounds"));
        }
        previous = start;
    }
    match &value.dominance_layout {
        None => {
            if !value.dominance_witnesses.is_empty() || !value.dominance_layer_starts.is_empty() {
                return Err(Error::NonCanonical("dominance missing layout"));
            }
        }
        Some(layout) => {
            if source.capacities.iter().any(|&cap| cap > i32::MAX as u32)
                || matches!(mode, DominanceMode::Legacy)
                || layout.width() != source.capacities.len()
                || source
                    .capacities
                    .iter()
                    .enumerate()
                    .any(|(i, &v)| layout.capacity(i) != v)
            {
                return Err(Error::NonCanonical("dominance layout"));
            }
        }
    }
    Ok(())
}
impl DensePayload for DominancePayload<'_> {
    fn format_id(&self) -> &str {
        FORMAT
    }
    fn source_identity(&self) -> [u8; 32] {
        self.source.identity
    }
    fn encoded_len(&self) -> Result<u64> {
        self.check()?;
        let r = &self.result;
        let d = self.source.capacities.len() as u64;
        Ok(120
            + 4 * d
            + 8 * d
            + 4 * d * u64::from(r.dominance_layout.is_some())
            + r.assignment.len() as u64 * (4 + 4 * d)
            + 4 * r.unmatched_demands.len() as u64
            + 4 * r.dominance_layer_starts.len() as u64
            + 32 * r.dominance_witnesses.len() as u64)
    }
    fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> Result<()> {
        let r = &self.result;
        write32(
            w,
            &[
                1,
                mode_code(self.mode),
                self.source.jobs,
                self.source.capacities.len() as u32,
                r.assignment.len() as u32,
                r.unmatched_demands.len() as u32,
                r.dominance_witnesses.len() as u32,
                r.dominance_layer_starts.len() as u32,
                u32::from(r.dominance_layout.is_some()),
                0,
                r.peak_pareto_states,
                0,
            ],
        )?;
        w.bytes(&self.source.fleet)?;
        write64(
            w,
            &[
                r.transitions_examined,
                r.dominance.pruned_states,
                r.dominance.comparisons,
                r.dominance.budget_exhausted,
                r.dominance.witness_capacity_exhausted,
            ],
        )?;
        write32(w, &self.source.capacities)?;
        if let Some(layout) = &r.dominance_layout {
            for i in 0..layout.width() {
                w.u32(layout.capacity(i))?;
            }
        }
        write64(w, &r.total_loads)?;
        for c in &r.assignment {
            w.u32(c.demand)?;
            write32(w, &c.loads)?;
        }
        write32(w, &r.unmatched_demands)?;
        write32(w, &r.dominance_layer_starts)?;
        for v in &r.dominance_witnesses {
            w.u64(v.packed_dominator)?;
            w.u64(v.packed_pruned)?;
            write32(
                w,
                &[v.dominator, v.pruned, v.dominator_repairs, v.pruned_repairs],
            )?;
        }
        Ok(())
    }
}
pub const DECODERS: [DecoderRegistration<'static>; 1] = [DecoderRegistration {
    source_decoder: None,
    format_id: FORMAT,
    decode,
}];
fn parse(
    h: &Header,
    _: DecodeLimits,
    r: &mut PayloadReader<'_>,
) -> Result<DominancePayload<'static>> {
    let version = r.u32()?;
    if version != 1 {
        return Err(Error::Version(version));
    }
    let mode = mode_parse(r.u32()?)?;
    let jobs = r.u32()?;
    let d = r.u32()?;
    let a = r.u32()?;
    let u = r.u32()?;
    let n = r.u32()?;
    let layers = r.u32()?;
    let layout = r.u32()?;
    if jobs > 4096
        || !(1..=64).contains(&d)
        || a > jobs
        || u > jobs
        || n > 4_194_304
        || layers > 4096
        || layout > 1
    {
        return Err(Error::Limit("dominance shape"));
    }
    if r.u32()? != 0 {
        return Err(Error::Reserved);
    }
    let peak = r.u32()?;
    if r.u32()? != 0 {
        return Err(Error::Reserved);
    }
    let mut fleet = [0; 32];
    r.bytes(&mut fleet)?;
    let transitions = r.u64()?;
    let counters = DominanceCounters {
        pruned_states: r.u64()?,
        comparisons: r.u64()?,
        budget_exhausted: r.u64()?,
        witness_capacity_exhausted: r.u64()?,
    };
    let capacities = read32(r, d)?;
    let source = DominanceSource {
        fleet,
        identity: identity(&fleet, &capacities),
        capacities,
        jobs,
    };
    if source.source_identity() != h.source_identity() {
        return Err(Error::SourceMismatch);
    }
    let dominance_layout = if layout == 1 {
        let caps = read32(r, d)?;
        if caps.iter().any(|&cap| cap > i32::MAX as u32) {
            return Err(Error::Limit("dominance layout capacity"));
        }
        if caps != source.capacities {
            return Err(Error::NonCanonical("dominance layout capacities"));
        }
        Some(DominanceLayout::new(&caps).ok_or(Error::NonCanonical("dominance layout"))?)
    } else {
        None
    };
    let total_loads = read64(r, d)?.into_boxed_slice();
    r.claim_records(u64::from(a), 4 + 4 * u64::from(d))?;
    let mut assignment = Vec::with_capacity(a as usize);
    for _ in 0..a {
        assignment.push(WeightedRepairChoice {
            demand: r.u32()?,
            loads: read32(r, d)?.into(),
        });
    }
    let unmatched_demands = read32(r, u)?.into();
    let dominance_layer_starts = read32(r, layers)?.into();
    r.claim_records(u64::from(n), 32)?;
    let mut witnesses = Vec::with_capacity(n as usize);
    for _ in 0..n {
        witnesses.push(DominanceWitness {
            packed_dominator: r.u64()?,
            packed_pruned: r.u64()?,
            dominator: r.u32()?,
            pruned: r.u32()?,
            dominator_repairs: r.u32()?,
            pruned_repairs: r.u32()?,
        });
    }
    let result = WeightedParallelRepairResult {
        assignment: assignment.into(),
        unmatched_demands,
        total_loads,
        transitions_examined: transitions,
        pruning_work: 0,
        peak_pareto_states: peak,
        dominance: counters,
        dominance_layout,
        dominance_witnesses: witnesses.into(),
        dominance_layer_starts,
        count_bound: Default::default(),
    };
    check(&source, &result, mode)?;
    Ok(DominancePayload {
        source: Cow::Owned(source),
        result: Cow::Owned(result),
        mode,
    })
}
/// Decode a closed artifact to a structurally checked, owned payload.
pub fn decode_payload(bytes: &[u8], limits: DecodeLimits) -> Result<DominancePayload<'static>> {
    ergodis_certificate_codec::DenseReader::new(bytes).decode_payload(FORMAT, limits, None, parse)
}

/// Replay every retained witness against the externally supplied original source.
/// This retains the existing local-comparison scope, not state reachability.
pub fn replay_bytes(
    bytes: &[u8],
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
    limits: DecodeLimits,
) -> Result<()> {
    let source = DominanceSource::new(capacities, families)?;
    let value = ergodis_certificate_codec::DenseReader::new(bytes).decode_payload(
        FORMAT,
        limits,
        Some(source.source_identity()),
        parse,
    )?;
    value.replay_original(capacities, families)
}

fn decode(
    h: &Header,
    limits: DecodeLimits,
    r: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    let value = parse(h, limits, r)?;
    project(value.mode, &value.source, &value.result, j)
}

fn project(
    mode: DominanceMode,
    source: &DominanceSource,
    r: &WeightedParallelRepairResult,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    j.begin_object()?;
    j.field("mode")?;
    j.string(match mode {
        DominanceMode::Legacy => "legacy",
        DominanceMode::Exact => "exact",
        DominanceMode::ClampedSuffix => "clamped-suffix",
    })?;
    j.field("capacities")?;
    json32(j, &source.capacities)?;
    j.field("scheduled")?;
    j.u32(r.assignment.len() as u32)?;
    j.field("complete")?;
    j.bool(r.complete())?;
    j.field("assignment")?;
    j.begin_array()?;
    for c in &r.assignment {
        j.begin_object()?;
        j.field("demand")?;
        j.u32(c.demand)?;
        j.field("loads")?;
        json32(j, &c.loads)?;
        j.end_object()?;
    }
    j.end_array()?;
    j.field("unmatched_demands")?;
    json32(j, &r.unmatched_demands)?;
    j.field("total_loads")?;
    json64(j, &r.total_loads)?;
    j.field("transitions_examined")?;
    j.u64(r.transitions_examined)?;
    j.field("peak_states")?;
    j.u32(r.peak_pareto_states)?;
    j.field("layout")?;
    if let Some(layout) = &r.dominance_layout {
        j.begin_object()?;
        j.field("capacities")?;
        json32(
            j,
            &(0..layout.width())
                .map(|i| layout.capacity(i))
                .collect::<Vec<_>>(),
        )?;
        j.field("lane_limits")?;
        json32(
            j,
            &(0..layout.width())
                .map(|i| layout.lane_limit(i))
                .collect::<Vec<_>>(),
        )?;
        j.end_object()?;
    } else {
        j.null()?;
    }
    j.field("layer_starts")?;
    json32(j, &r.dominance_layer_starts)?;
    j.field("dominance")?;
    j.begin_object()?;
    for (name, value) in [
        ("pruned_states", r.dominance.pruned_states),
        ("comparisons", r.dominance.comparisons),
        ("budget_exhausted", r.dominance.budget_exhausted),
        (
            "witness_capacity_exhausted",
            r.dominance.witness_capacity_exhausted,
        ),
    ] {
        j.field(name)?;
        j.u64(value)?;
    }
    j.field("witnesses")?;
    j.begin_array()?;
    for v in &r.dominance_witnesses {
        j.begin_object()?;
        j.field("packed_dominator")?;
        j.u64(v.packed_dominator)?;
        j.field("packed_pruned")?;
        j.u64(v.packed_pruned)?;
        for (name, value) in [
            ("dominator", v.dominator),
            ("pruned", v.pruned),
            ("dominator_repairs", v.dominator_repairs),
            ("pruned_repairs", v.pruned_repairs),
        ] {
            j.field(name)?;
            j.u32(value)?;
        }
        j.end_object()?;
    }
    j.end_array()?;
    j.end_object()?;
    j.end_object()
}
