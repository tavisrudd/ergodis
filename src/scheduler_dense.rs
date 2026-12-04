//! Dense output adapters for resource-choice scheduling, separate from search.
//! See `docs/scheduling-dense-certificates.md` for source binding and bytes.
//! Decoded fields are producer claims; the existing checkers establish validity.

use crate::scheduler_bound::{
    BoundChoice, BoundError, CertifiedSchedule, MAX_BOUND_DEMANDS, MAX_BOUND_RESOURCES,
    MAX_DUAL_MULTIPLIER_SUM,
};
use crate::scheduler_partition::{PartitionCertificate, PartitionNode, PartitionSource};
use ergodis_certificate_codec::{
    DecodeLimits, DecoderRegistration, DensePayload, Error, Header, JsonWriter, PayloadReader,
    PayloadWriter, Result,
};
use std::io::Write;

pub const ROOT_FORMAT: &str = "resource-choice-root.le.v1";
pub const PARTITION_FORMAT: &str = "resource-choice-partition.le.v1";
const PAYLOAD_VERSION: u32 = 1;

/// Bind the ordered original capacities, demands, options and loads once during
/// input preparation. This is independent of tuning, search and proof contents.
pub fn root_source_identity(
    capacities: &[u32],
    families: &[Vec<Vec<u32>>],
) -> std::result::Result<[u8; 32], BoundError> {
    if capacities.len() > MAX_BOUND_RESOURCES || families.len() > MAX_BOUND_DEMANDS {
        return Err(BoundError::TooLarge);
    }
    let mut hash = blake3::Hasher::new();
    hash.update(b"resource-choice-root-v1");
    hash.update(&(capacities.len() as u32).to_le_bytes());
    hash.update(&(families.len() as u32).to_le_bytes());
    for value in capacities {
        hash.update(&value.to_le_bytes());
    }
    for options in families {
        let count = u32::try_from(options.len()).map_err(|_| BoundError::TooLarge)?;
        if count == 0 {
            return Err(BoundError::Malformed);
        }
        hash.update(&count.to_le_bytes());
        for option in options {
            if option.len() != capacities.len() {
                return Err(BoundError::Malformed);
            }
            for value in option {
                hash.update(&value.to_le_bytes());
            }
        }
    }
    Ok(*hash.finalize().as_bytes())
}

/// Borrow a complete solve result and its retained original-source identity.
/// Constructing or encoding this view does not independently check the result.
/// Structural validation precedes the header. Discard sink bytes on any I/O error.
pub struct RootPayload<'a> {
    source: [u8; 32],
    result: &'a CertifiedSchedule,
}

impl<'a> RootPayload<'a> {
    pub fn new(source: [u8; 32], result: &'a CertifiedSchedule) -> Self {
        Self { source, result }
    }
}

fn count(length: usize, maximum: usize) -> Result<u32> {
    if length > maximum {
        return Err(Error::Limit("scheduling count"));
    }
    u32::try_from(length).map_err(|_| Error::Overflow)
}

fn size(prefix: u64, counts: &[(u32, u64)]) -> Result<u64> {
    counts.iter().try_fold(prefix, |total, &(n, width)| {
        total
            .checked_add(u64::from(n).checked_mul(width).ok_or(Error::Overflow)?)
            .ok_or(Error::Overflow)
    })
}

fn root_status(bound: u32, assignments: u32, certified: bool) -> Result<()> {
    if bound < assignments || certified != (bound == assignments) {
        return Err(Error::NonCanonical("root certification status"));
    }
    Ok(())
}

impl DensePayload for RootPayload<'_> {
    fn format_id(&self) -> &str {
        ROOT_FORMAT
    }
    fn source_identity(&self) -> [u8; 32] {
        self.source
    }
    fn encoded_len(&self) -> Result<u64> {
        let n = count(self.result.assignment.len(), MAX_BOUND_DEMANDS)?;
        let m = count(self.result.multipliers.len(), MAX_BOUND_RESOURCES)?;
        root_status(self.result.root_bound, n, self.result.certified)?;
        if self
            .result
            .assignment
            .windows(2)
            .any(|pair| pair[0].demand >= pair[1].demand)
        {
            return Err(Error::NonCanonical("assignment order"));
        }
        check_prices(&self.result.multipliers)?;
        size(32, &[(n, 8), (m, 8)])
    }
    fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> Result<()> {
        w.u32(PAYLOAD_VERSION)?;
        w.u32(self.result.assignment.len() as u32)?;
        w.u32(self.result.multipliers.len() as u32)?;
        w.u32(self.result.root_bound)?;
        w.u8(u8::from(self.result.certified))?;
        w.bytes(&[0; 7])?;
        w.u64(self.result.nodes)?;
        write_assignment(w, &self.result.assignment)?;
        for &price in &self.result.multipliers {
            w.i64(price)?;
        }
        Ok(())
    }
}

fn check_price(price: i64, remaining: &mut i64) -> Result<()> {
    if price < 0 || price > *remaining {
        return Err(Error::NonCanonical("scheduling price range"));
    }
    *remaining -= price;
    Ok(())
}

fn check_prices(prices: &[i64]) -> Result<()> {
    let mut mass = MAX_DUAL_MULTIPLIER_SUM;
    for &price in prices {
        check_price(price, &mut mass)?;
    }
    Ok(())
}

fn write_assignment<W: Write + ?Sized>(
    w: &mut PayloadWriter<'_, W>,
    assignment: &[BoundChoice],
) -> Result<()> {
    for choice in assignment {
        w.u32(choice.demand)?;
        w.u32(choice.option)?;
    }
    Ok(())
}

fn version(r: &mut PayloadReader<'_>) -> Result<()> {
    if r.u32()? != PAYLOAD_VERSION {
        return Err(Error::NonCanonical("scheduling payload version"));
    }
    Ok(())
}

fn zero(r: &mut PayloadReader<'_>, bytes: &mut [u8]) -> Result<()> {
    r.bytes(bytes)?;
    if bytes.iter().any(|&b| b != 0) {
        return Err(Error::Reserved);
    }
    Ok(())
}

fn read_assignment(
    r: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
    n: u32,
    ordered: bool,
) -> Result<()> {
    j.field("assignment")?;
    j.begin_array()?;
    let mut previous = None;
    for _ in 0..n {
        let demand = r.u32()?;
        let option = r.u32()?;
        if ordered && previous.is_some_and(|d| d >= demand) {
            return Err(Error::NonCanonical("assignment order"));
        }
        previous = Some(demand);
        j.begin_object()?;
        j.field("demand")?;
        j.u32(demand)?;
        j.field("option")?;
        j.u32(option)?;
        j.end_object()?;
    }
    j.end_array()
}

fn decode_root(
    _: &Header,
    _: DecodeLimits,
    r: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    version(r)?;
    let n = r.u32()?;
    let m = r.u32()?;
    count(n as usize, MAX_BOUND_DEMANDS)?;
    count(m as usize, MAX_BOUND_RESOURCES)?;
    let bound = r.u32()?;
    let certified = match r.u8()? {
        0 => false,
        1 => true,
        _ => return Err(Error::NonCanonical("root flag")),
    };
    zero(r, &mut [0; 7])?;
    let nodes = r.u64()?;
    root_status(bound, n, certified)?;
    r.claim_records(u64::from(n) + u64::from(m), 8)?;
    j.begin_object()?;
    j.field("answer")?;
    j.u32(n)?;
    j.field("root_bound")?;
    j.u32(bound)?;
    j.field("certified")?;
    j.bool(certified)?;
    j.field("work")?;
    j.u64(nodes)?;
    read_assignment(r, j, n, true)?;
    j.field("multipliers")?;
    j.begin_array()?;
    let mut mass = MAX_DUAL_MULTIPLIER_SUM;
    for _ in 0..m {
        let price = r.i64()?;
        check_price(price, &mut mass)?;
        j.i64(price)?;
    }
    j.end_array()?;
    j.end_object()
}

/// Registrations are composed explicitly by the consuming application.
pub const DECODERS: &[DecoderRegistration<'static>] = &[
    DecoderRegistration {
        source_decoder: None,
        format_id: PARTITION_FORMAT,
        decode: decode_partition,
    },
    DecoderRegistration {
        source_decoder: None,
        format_id: ROOT_FORMAT,
        decode: decode_root,
    },
];

/// Complete partition proof or explicit bounded exhaustion without a proof.
/// No partial tree is exposed as an optimality certificate. Structural validation
/// precedes the header. Discard sink bytes on any I/O error.
pub struct PartitionPayload<'a> {
    source: [u8; 32],
    assignment: &'a [BoundChoice],
    nodes: &'a [PartitionNode],
    prices: &'a [[i64; 8]],
    emitted: usize,
    complete: bool,
}

impl<'a> PartitionPayload<'a> {
    pub fn complete(proof: &PartitionCertificate<'a>) -> Self {
        Self {
            source: proof.source,
            assignment: proof.assignment,
            nodes: proof.nodes,
            prices: proof.prices,
            emitted: proof.nodes.len(),
            complete: true,
        }
    }

    /// Call only after an Exhausted outcome. The emitted count is diagnostic;
    /// it includes pending records and carries no optimality authority.
    pub fn exhausted(
        source: &PartitionSource,
        assignment: &'a [BoundChoice],
        emitted: u32,
    ) -> Self {
        Self {
            source: source.fingerprint(),
            assignment,
            nodes: &[],
            prices: &[],
            emitted: emitted as usize,
            complete: false,
        }
    }
}

fn partition_counts(complete: bool, emitted: u32, records: u32) -> Result<()> {
    if emitted == 0
        || emitted > 65_535
        || records > 65_535
        || (complete && records != emitted)
        || (!complete && records != 0)
    {
        return Err(Error::NonCanonical("partition completion counts"));
    }
    Ok(())
}

impl DensePayload for PartitionPayload<'_> {
    fn format_id(&self) -> &str {
        PARTITION_FORMAT
    }
    fn source_identity(&self) -> [u8; 32] {
        self.source
    }
    fn encoded_len(&self) -> Result<u64> {
        let n = count(self.assignment.len(), 64)?;
        let records = count(self.nodes.len(), 65_535)?;
        let emitted = count(self.emitted, 65_535)?;
        partition_counts(self.complete, emitted, records)?;
        if self.nodes.len() != self.prices.len() {
            return Err(Error::LengthMismatch);
        }
        for (index, (node, prices)) in self.nodes.iter().zip(self.prices).enumerate() {
            node_shape(index, node.parent, node.kind, node.side)?;
            if node.reserved != [0; 22] {
                return Err(Error::Reserved);
            }
            check_prices(prices)?;
        }
        size(24, &[(n, 8), (records, 96)])
    }
    fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> Result<()> {
        w.u32(PAYLOAD_VERSION)?;
        w.u32(u32::from(self.complete))?;
        w.u32(self.assignment.len() as u32)?;
        w.u32(self.emitted as u32)?;
        w.u32(self.nodes.len() as u32)?;
        w.u32(0)?;
        write_assignment(w, self.assignment)?;
        for (node, prices) in self.nodes.iter().zip(self.prices) {
            w.u32(node.parent)?;
            w.u16(node.demand)?;
            w.u16(node.option)?;
            w.u8(node.kind)?;
            w.u8(node.side)?;
            w.bytes(&node.reserved)?;
            for &price in prices {
                w.i64(price)?;
            }
        }
        Ok(())
    }
}

fn node_shape(index: usize, parent: u32, kind: u8, side: u8) -> Result<()> {
    if !(1..=3).contains(&kind)
        || (index == 0 && (parent != u32::MAX || side != 0))
        || (index != 0 && (parent as usize >= index || !(1..=2).contains(&side)))
    {
        return Err(Error::NonCanonical("partition record"));
    }
    Ok(())
}

fn decode_partition(
    _: &Header,
    _: DecodeLimits,
    r: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    version(r)?;
    let complete = match r.u32()? {
        0 => false,
        1 => true,
        _ => return Err(Error::NonCanonical("partition flag")),
    };
    let n = r.u32()?;
    count(n as usize, 64)?;
    let emitted = r.u32()?;
    let records = r.u32()?;
    partition_counts(complete, emitted, records)?;
    zero(r, &mut [0; 4])?;
    let needed = size(0, &[(n, 8), (records, 96)])?;
    if needed > r.remaining() {
        return Err(Error::Truncated);
    }
    r.claim_records(u64::from(n), 8)?;
    let records = r.claim_records(u64::from(records), 96)?;
    // Cold structural inspection only. Byte and record limits are checked
    // before allocating these bounded parent-kind and child-coverage flags.
    let mut tree = Vec::<(u8, u8)>::with_capacity(records);
    j.begin_object()?;
    j.field("complete")?;
    j.bool(complete)?;
    j.field("outcome")?;
    j.string(if complete { "Complete" } else { "Exhausted" })?;
    j.field("nodes")?;
    j.u32(emitted)?;
    j.field("answer")?;
    j.u32(n)?;
    read_assignment(r, j, n, false)?;
    j.field("records")?;
    j.begin_array()?;
    for index in 0..records {
        let parent = r.u32()?;
        let demand = r.u16()?;
        let option = r.u16()?;
        let kind = r.u8()?;
        let side = r.u8()?;
        zero(r, &mut [0; 22])?;
        node_shape(index, parent, kind, side)?;
        if index != 0 {
            let (parent_kind, children) = &mut tree[parent as usize];
            if *parent_kind != 1 || *children & side != 0 {
                return Err(Error::NonCanonical("partition child coverage"));
            }
            *children |= side;
        }
        tree.push((kind, 0));
        j.begin_object()?;
        j.field("parent")?;
        j.u32(parent)?;
        j.field("demand")?;
        j.u32(u32::from(demand))?;
        j.field("option")?;
        j.u32(u32::from(option))?;
        j.field("kind")?;
        j.u32(u32::from(kind))?;
        j.field("side")?;
        j.u32(u32::from(side))?;
        j.field("prices")?;
        j.begin_array()?;
        let mut mass = MAX_DUAL_MULTIPLIER_SUM;
        for _ in 0..8 {
            let price = r.i64()?;
            check_price(price, &mut mass)?;
            j.i64(price)?;
        }
        j.end_array()?;
        j.end_object()?;
    }
    if tree
        .iter()
        .any(|&(kind, children)| (kind == 1 && children != 3) || (kind != 1 && children != 0))
    {
        return Err(Error::NonCanonical("partition child coverage"));
    }
    j.end_array()?;
    j.end_object()
}

/// Identity of ordered resource families, independent of query capacities.
/// Existing adapters retain this domain tag and byte layout unchanged.
pub fn ordered_family_source_identity(dims: usize, families: &[Vec<Vec<u32>>]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"fleet-capacity-source.v1");
    h.update((dims as u32).to_le_bytes());
    h.update((families.len() as u32).to_le_bytes());
    for family in families {
        h.update((family.len() as u32).to_le_bytes());
        for option in family {
            for value in option {
                h.update(value.to_le_bytes());
            }
        }
    }
    h.finalize().into()
}
