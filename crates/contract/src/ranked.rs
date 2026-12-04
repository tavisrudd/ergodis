//! Ranked-relation certificates for positive Boolean Datalog: the derived
//! tuples with a rank each, and nothing else.
//!
//! The derivation certificate (`derivation.rs`) names each derived tuple's
//! rule and premises, so its checker searches nothing but carries a trace
//! larger than the relation it certifies. Here the producer states only a
//! rank per derived tuple (facts have rank zero) and the checker finds the
//! justification itself, so the certificate is the output relation plus one
//! integer per derived tuple. The check is `ergodis_verify::ranked`.

use crate::rule_contract::Error;
use crate::{datalog, datalog::Admitted};
use serde::{Deserialize, Serialize};

pub const RANKED_SCHEMA: &str = "finite-boolean-ranked-certificate.v1";
pub const RANKED_RUNS_SCHEMA: &str = "finite-boolean-ranked-runs-certificate.v1";
pub const RANKED_ROUND_BLOCKS_SCHEMA: &str = "finite-boolean-ranked-round-blocks.v1";

const ROUND_BLOCKS_HEADER_SEPARATOR: u8 = 0;
const ROUND_BLOCKS_GAPS: u8 = 0;
const ROUND_BLOCKS_BITMAP: u8 = 1;
const ROUND_BLOCKS_SOURCE_ID_BYTES: usize = 32;
const MAX_ARITY: usize = datalog::MAX_ARITY;

/// One entry per declared relation, in declaration order. Input relations
/// and relations no rule derives carry empty lists.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RankedRelation {
    /// Derived tuples concatenated, stride the relation's arity; tuples that
    /// are also facts are not listed.
    pub tuples: Vec<u32>,
    /// A rank of at least one per listed tuple.
    pub ranks: Vec<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RankedCertificate {
    pub schema: String,
    pub source_id: [u8; 32],
    pub relations: Vec<RankedRelation>,
}

/// A positive, contiguous interval in the rank ordering of one relation.
/// `count` is a tuple count, not a count of scalar values in the flat tuple
/// buffer.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RankRun {
    pub rank: u32,
    pub count: u32,
}

/// One declared relation in a ranked-runs certificate. The tuples are grouped
/// by `runs` in order and retain producer row order within a rank run. The
/// binary encoder sorts packed keys within each run for its canonical form.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RankedRunsRelation {
    pub tuples: Vec<u32>,
    pub runs: Vec<RankRun>,
}

/// An opt-in ranked certificate whose tuple ranks are represented as runs.
/// This is a separate wire schema from [`RankedCertificate`].
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RankedRunsCertificate {
    pub schema: String,
    pub source_id: [u8; 32],
    pub relations: Vec<RankedRunsRelation>,
}

/// Named structural errors from validating or decoding a ranked round-block
/// certificate. The variants carry no allocated diagnostic data so a checker
/// can retain them in a bounded refusal record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RankedCompactError {
    Schema,
    Binding,
    RelationCount,
    RelationOrder,
    InvalidDomain,
    InvalidArity,
    InputRelation,
    ZeroRank,
    RankOrder,
    ZeroCount,
    TupleCoverage,
    NonMonotone,
    DuplicateKey,
    OutOfUniverse,
    InvalidTag,
    NonCanonicalVarint,
    BitmapPadding,
    Truncated,
    TrailingBytes,
    NonCanonical,
    LengthOverflow,
    InputLimit,
}

/// Separates malformed round-block input from a refusal returned by a caller's
/// tuple visitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VisitError<E> {
    Codec(RankedCompactError),
    Visitor(E),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// The checker's own admission of the source failed.
    Admission(datalog::AdmissionRefusal),
    /// The schema or identity does not bind the source, or the relation
    /// count differs.
    Binding,
    /// A relation's list lengths disagree with its arity, or a value is
    /// outside the domain, or a rank is zero.
    Coverage(u32),
    /// A tuple is listed for an input relation, twice, or is a fact.
    Duplicate(u32, u32),
    /// No rule body matches the tuple with premises of lower rank.
    Unjustified(u32, u32),
    /// The listed relations are not closed under the rule.
    Incomplete(u32),
    /// A compact ranked certificate is malformed or noncanonical.
    Codec(RankedCompactError),
}

impl From<Rejection> for Error {
    fn from(rejection: Rejection) -> Self {
        Error::Ranked(rejection)
    }
}

impl From<datalog::AdmissionRefusal> for Rejection {
    fn from(refusal: datalog::AdmissionRefusal) -> Self {
        Self::Admission(refusal)
    }
}

impl From<RankedCompactError> for Error {
    fn from(error: RankedCompactError) -> Self {
        Error::Ranked(Rejection::Codec(error))
    }
}

/// Decode a ranked certificate; input above
/// `derivation::MAX_CERTIFICATE_BYTES` is `Error::Budget`.
pub fn decode_ranked_certificate(bytes: &[u8]) -> Result<RankedCertificate, Error> {
    if bytes.len() > crate::derivation::MAX_CERTIFICATE_BYTES {
        return Err(Error::Budget);
    }
    serde_json::from_slice(bytes).map_err(|_| Error::Source)
}

/// Decode the opt-in ranked-runs JSON schema. Source binding and run structure
/// are checked separately by [`validate_ranked_runs_certificate`].
pub fn decode_ranked_runs_certificate(bytes: &[u8]) -> Result<RankedRunsCertificate, Error> {
    if bytes.len() > crate::derivation::MAX_CERTIFICATE_BYTES {
        return Err(Error::Budget);
    }
    let certificate: RankedRunsCertificate =
        serde_json::from_slice(bytes).map_err(|_| Error::Source)?;
    if certificate.schema != RANKED_RUNS_SCHEMA {
        return Err(Error::Schema);
    }
    Ok(certificate)
}

/// Check schema, source binding, relation shape, positive increasing ranks,
/// tuple coverage and domain membership.
///
/// Tuple order within a rank run is preserved for the compact row-order JSON
/// form. The binary encoder sorts keys within each run; duplicate keys within
/// one run cannot be represented there, while duplicates across runs remain a
/// checker-level duplicate.
pub fn validate_ranked_runs_certificate(
    certificate: &RankedRunsCertificate,
    source: &Admitted,
) -> Result<(), RankedCompactError> {
    validate_source_shape(source)?;
    if certificate.schema != RANKED_RUNS_SCHEMA {
        return Err(RankedCompactError::Schema);
    }
    if certificate.source_id != source.source_id() {
        return Err(RankedCompactError::Binding);
    }
    if certificate.relations.len() != source.relations().len() {
        return Err(RankedCompactError::RelationCount);
    }

    for (listed, relation) in certificate.relations.iter().zip(source.relations()) {
        let arity = usize::from(relation.arity);
        let tuple_count = checked_tuple_count(listed, arity)?;
        if relation.input && !listed.runs.is_empty() {
            return Err(RankedCompactError::InputRelation);
        }

        let universe = checked_universe(source.domain(), relation.arity)?;
        let mut tuple_index = 0usize;
        let mut previous_rank = 0u32;
        for run in &listed.runs {
            if run.rank == 0 {
                return Err(RankedCompactError::ZeroRank);
            }
            if run.rank <= previous_rank {
                return Err(RankedCompactError::RankOrder);
            }
            if run.count == 0 {
                return Err(RankedCompactError::ZeroCount);
            }
            let count =
                usize::try_from(run.count).map_err(|_| RankedCompactError::LengthOverflow)?;
            for _ in 0..count {
                let _ = tuple_key_at(listed, tuple_index, arity, source.domain(), universe)?;
                tuple_index = tuple_index
                    .checked_add(1)
                    .ok_or(RankedCompactError::LengthOverflow)?;
            }
            previous_rank = run.rank;
        }
        if tuple_index != tuple_count {
            return Err(RankedCompactError::TupleCoverage);
        }
    }
    Ok(())
}

/// Encode a canonical binary round-block certificate.
///
/// The fixed header is the literal schema, a zero separator, and the bound
/// source identity. The payload carries the relation count and declaration
/// indices, then positive rank deltas. Each run uses either sorted
/// packed keys encoded as unsigned LEB128 gaps or a whole-universe bitmap. A
/// bitmap is selected only when its payload is strictly smaller; ties use
/// gaps. The complete input, including the header, is bounded by
/// [`crate::derivation::MAX_CERTIFICATE_BYTES`].
pub fn encode_ranked_round_blocks(
    certificate: &RankedRunsCertificate,
    source: &Admitted,
) -> Result<Vec<u8>, RankedCompactError> {
    match encode_ranked_round_blocks_limited(
        certificate,
        source,
        crate::derivation::MAX_CERTIFICATE_BYTES,
    )? {
        Some(bytes) => Ok(bytes),
        None => Err(RankedCompactError::InputLimit),
    }
}

/// Encode round blocks after an exact size preflight against `max_bytes`.
/// The output vector is never allocated when its measured encoding exceeds
/// this caller-supplied cap; `Ok(None)` means the bound was exceeded, without
/// reporting a fabricated exact size.
pub fn encode_ranked_round_blocks_limited(
    certificate: &RankedRunsCertificate,
    source: &Admitted,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, RankedCompactError> {
    validate_ranked_runs_certificate(certificate, source)?;
    let keys = collect_sorted_keys(certificate, source)?;
    let measured = measure_round_blocks(certificate, source, &keys)?;
    if measured > max_bytes {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(measured)
        .map_err(|_| RankedCompactError::InputLimit)?;
    bytes.extend_from_slice(RANKED_ROUND_BLOCKS_SCHEMA.as_bytes());
    bytes.push(ROUND_BLOCKS_HEADER_SEPARATOR);
    bytes.extend_from_slice(&source.source_id());
    let relation_count =
        u32::try_from(source.relations().len()).map_err(|_| RankedCompactError::LengthOverflow)?;
    write_varint(u64::from(relation_count), &mut bytes);

    let mut key_cursor = 0usize;
    for (relation_index, (listed, relation)) in certificate
        .relations
        .iter()
        .zip(source.relations())
        .enumerate()
    {
        let relation_index =
            u32::try_from(relation_index).map_err(|_| RankedCompactError::LengthOverflow)?;
        let universe = checked_universe(source.domain(), relation.arity)?;
        write_varint(u64::from(relation_index), &mut bytes);
        write_varint(
            u64::try_from(listed.runs.len()).map_err(|_| RankedCompactError::LengthOverflow)?,
            &mut bytes,
        );

        let mut previous_rank = 0u32;
        for run in &listed.runs {
            let run_key_count =
                usize::try_from(run.count).map_err(|_| RankedCompactError::LengthOverflow)?;
            let run_key_end = key_cursor
                .checked_add(run_key_count)
                .ok_or(RankedCompactError::LengthOverflow)?;
            let run_keys = keys
                .get(key_cursor..run_key_end)
                .ok_or(RankedCompactError::TupleCoverage)?;
            let gap_len = run_gap_len(run_keys)?;
            let bitmap_len = bitmap_byte_len(universe);
            let use_bitmap = bitmap_len.is_some_and(|bitmap_len| bitmap_len < gap_len);
            let rank_delta = run
                .rank
                .checked_sub(previous_rank)
                .ok_or(RankedCompactError::RankOrder)?;
            if rank_delta == 0 {
                return Err(RankedCompactError::RankOrder);
            }
            write_varint(u64::from(rank_delta), &mut bytes);
            write_varint(u64::from(run.count), &mut bytes);
            if use_bitmap {
                bytes.push(ROUND_BLOCKS_BITMAP);
                let bitmap_len = bitmap_len.ok_or(RankedCompactError::LengthOverflow)?;
                let bitmap_start = bytes.len();
                let bitmap_end = bitmap_start
                    .checked_add(bitmap_len)
                    .ok_or(RankedCompactError::LengthOverflow)?;
                if bitmap_end > measured {
                    return Err(RankedCompactError::LengthOverflow);
                }
                bytes.resize(bitmap_end, 0);
                for &key in run_keys {
                    let byte_index =
                        usize::try_from(key / 8).map_err(|_| RankedCompactError::LengthOverflow)?;
                    let bit = (key % 8) as u8;
                    let byte_at = bitmap_start
                        .checked_add(byte_index)
                        .ok_or(RankedCompactError::LengthOverflow)?;
                    let byte = bytes
                        .get_mut(byte_at)
                        .ok_or(RankedCompactError::LengthOverflow)?;
                    *byte |= 1 << bit;
                }
            } else {
                bytes.push(ROUND_BLOCKS_GAPS);
                let mut previous_key = None;
                for &key in run_keys {
                    let value = match previous_key {
                        Some(previous) => key
                            .checked_sub(previous)
                            .and_then(|gap| gap.checked_sub(1))
                            .ok_or(RankedCompactError::NonMonotone)?,
                        None => key,
                    };
                    write_varint(value, &mut bytes);
                    previous_key = Some(key);
                }
            }
            key_cursor = run_key_end;
            previous_rank = run.rank;
        }
    }
    if bytes.len() != measured || key_cursor != keys.len() {
        return Err(RankedCompactError::LengthOverflow);
    }
    Ok(Some(bytes))
}

/// Visit each decoded tuple without constructing a ranked JSON certificate.
/// The supplied source provides the domain, relation order, arities and input
/// flags to bind. The tuple slice is backed by a four-value stack buffer and is
/// valid only for the duration of the callback. Calling this function twice
/// performs two bounded passes over the same input bytes.
pub fn visit_ranked_round_blocks<E, F>(
    bytes: &[u8],
    source: &Admitted,
    mut visitor: F,
) -> Result<(), VisitError<E>>
where
    F: FnMut(u32, u32, &[u32]) -> Result<(), E>,
{
    let domain = source.domain();
    let relations = source.relations();
    let mut tuple = [0u32; MAX_ARITY];
    visit_ranked_round_blocks_keys(bytes, source, |relation, rank, key| {
        let arity = usize::from(relations[relation as usize].arity);
        unpack_key(key, domain, arity, &mut tuple)?;
        visitor(relation, rank, &tuple[..arity]).map_err(VisitError::Visitor)
    })
}

/// Stream every `(relation, rank, packed_key)` entry of a canonical ranked
/// round-blocks binary certificate without unpacking keys into tuple arrays.
pub fn visit_ranked_round_blocks_keys<E, F>(
    bytes: &[u8],
    source: &Admitted,
    mut visitor: F,
) -> Result<(), VisitError<E>>
where
    F: FnMut(u32, u32, u64) -> Result<(), VisitError<E>>,
{
    if bytes.len() > crate::derivation::MAX_CERTIFICATE_BYTES {
        return Err(RankedCompactError::InputLimit.into());
    }
    validate_source_shape(source)?;
    visit_round_blocks_inner(bytes, source, &mut visitor)
}

fn visit_round_blocks_inner<E, F>(
    bytes: &[u8],
    source: &Admitted,
    visitor: &mut F,
) -> Result<(), VisitError<E>>
where
    F: FnMut(u32, u32, u64) -> Result<(), VisitError<E>>,
{
    let mut reader = BinaryReader { bytes, at: 0 };
    let schema = reader.take(RANKED_ROUND_BLOCKS_SCHEMA.len())?;
    if schema != RANKED_ROUND_BLOCKS_SCHEMA.as_bytes() {
        return Err(RankedCompactError::Schema.into());
    }
    if reader.byte()? != ROUND_BLOCKS_HEADER_SEPARATOR {
        return Err(RankedCompactError::Schema.into());
    }
    let source_id = reader.take(ROUND_BLOCKS_SOURCE_ID_BYTES)?;
    if source_id != source.source_id() {
        return Err(RankedCompactError::Binding.into());
    }

    let relation_count = reader.varint_u32()?;
    if usize::try_from(relation_count).map_err(|_| RankedCompactError::LengthOverflow)?
        != source.relations().len()
    {
        return Err(RankedCompactError::RelationCount.into());
    }

    for (expected_relation, relation) in source.relations().iter().enumerate() {
        let relation_index = reader.varint_u32()?;
        if usize::try_from(relation_index).map_err(|_| RankedCompactError::LengthOverflow)?
            != expected_relation
        {
            return Err(RankedCompactError::RelationOrder.into());
        }
        let run_count = reader.varint_u32()?;
        let run_count_usize =
            usize::try_from(run_count).map_err(|_| RankedCompactError::LengthOverflow)?;
        if run_count_usize > reader.remaining() / 4 {
            return Err(RankedCompactError::Truncated.into());
        }
        if relation.input && run_count != 0 {
            return Err(RankedCompactError::InputRelation.into());
        }

        let universe = checked_universe(source.domain(), relation.arity)?;
        let bitmap_len = bitmap_byte_len(universe);
        let arity = usize::from(relation.arity);
        let mut previous_rank = 0u32;
        let mut tuple_total = 0u64;
        for _ in 0..run_count {
            let rank_delta = reader.varint_u32()?;
            if rank_delta == 0 {
                return Err(RankedCompactError::ZeroRank.into());
            }
            let rank = previous_rank
                .checked_add(rank_delta)
                .ok_or(RankedCompactError::LengthOverflow)?;
            let count = reader.varint_u32()?;
            if count == 0 {
                return Err(RankedCompactError::ZeroCount.into());
            }
            tuple_total = tuple_total
                .checked_add(u64::from(count))
                .ok_or(RankedCompactError::LengthOverflow)?;
            if tuple_total > u64::from(u32::MAX) {
                return Err(RankedCompactError::LengthOverflow.into());
            }
            tuple_total
                .checked_mul(u64::try_from(arity).map_err(|_| RankedCompactError::LengthOverflow)?)
                .ok_or(RankedCompactError::LengthOverflow)?;

            let run = DecodedRun {
                relation: relation_index,
                rank,
                count,
                universe,
                bitmap_len,
            };

            match reader.byte()? {
                ROUND_BLOCKS_GAPS => {
                    visit_gap_run(&mut reader, run, visitor)?;
                }
                ROUND_BLOCKS_BITMAP => {
                    if run.bitmap_len.is_none() {
                        return Err(RankedCompactError::NonCanonical.into());
                    }
                    visit_bitmap_run(&mut reader, run, visitor)?;
                }
                _ => return Err(RankedCompactError::InvalidTag.into()),
            }
            previous_rank = rank;
        }
    }
    if reader.remaining() != 0 {
        return Err(RankedCompactError::TrailingBytes.into());
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct DecodedRun {
    relation: u32,
    rank: u32,
    count: u32,
    universe: u128,
    bitmap_len: Option<usize>,
}

fn visit_gap_run<E, F>(
    reader: &mut BinaryReader<'_>,
    run: DecodedRun,
    visitor: &mut F,
) -> Result<(), VisitError<E>>
where
    F: FnMut(u32, u32, u64) -> Result<(), VisitError<E>>,
{
    let start = reader.at;
    let mut scan = *reader;
    let mut previous_key: Option<u64> = None;
    for _ in 0..run.count {
        let encoded = scan.varint()?;
        let key = match previous_key {
            None => encoded,
            Some(previous) => {
                let distance = encoded
                    .checked_add(1)
                    .ok_or(RankedCompactError::NonMonotone)?;
                previous
                    .checked_add(distance)
                    .ok_or(RankedCompactError::NonMonotone)?
            }
        };
        if previous_key.is_some_and(|previous| key <= previous) {
            return Err(RankedCompactError::NonMonotone.into());
        }
        if u128::from(key) >= run.universe {
            return Err(RankedCompactError::OutOfUniverse.into());
        }
        previous_key = Some(key);
    }
    let payload_end = scan.at;
    let payload_len = payload_end
        .checked_sub(start)
        .ok_or(RankedCompactError::LengthOverflow)?;
    if run
        .bitmap_len
        .is_some_and(|bitmap_len| bitmap_len < payload_len)
    {
        return Err(RankedCompactError::NonCanonical.into());
    }

    let mut payload = BinaryReader {
        bytes: &reader.bytes[start..payload_end],
        at: 0,
    };
    let mut previous_key: Option<u64> = None;
    for _ in 0..run.count {
        let encoded = payload.varint()?;
        let key = match previous_key {
            None => encoded,
            Some(previous) => previous
                .checked_add(encoded)
                .and_then(|value| value.checked_add(1))
                .ok_or(RankedCompactError::NonMonotone)?,
        };
        if previous_key.is_some_and(|previous| key <= previous) {
            return Err(RankedCompactError::NonMonotone.into());
        }
        visitor(run.relation, run.rank, key)?;
        previous_key = Some(key);
    }
    reader.at = payload_end;
    Ok(())
}

fn visit_bitmap_run<E, F>(
    reader: &mut BinaryReader<'_>,
    run: DecodedRun,
    visitor: &mut F,
) -> Result<(), VisitError<E>>
where
    F: FnMut(u32, u32, u64) -> Result<(), VisitError<E>>,
{
    let bitmap_len = run.bitmap_len.ok_or(RankedCompactError::NonCanonical)?;
    let bitmap = reader.take(bitmap_len)?;
    if universe_has_partial_byte(run.universe) {
        let valid_bits = (run.universe & 7) as u8;
        let valid_mask = (1u8 << valid_bits) - 1;
        if bitmap.last().is_some_and(|last| last & !valid_mask != 0) {
            return Err(RankedCompactError::BitmapPadding.into());
        }
    }

    let mut population = 0u64;
    let mut gap_bytes = 0usize;
    let mut previous_key = None;
    for (byte_index, &byte) in bitmap.iter().enumerate() {
        population = population
            .checked_add(u64::from(byte.count_ones()))
            .ok_or(RankedCompactError::LengthOverflow)?;
        let mut bits = byte;
        while bits != 0 {
            let bit = bits.trailing_zeros() as u8;
            let key = u64::try_from(byte_index)
                .ok()
                .and_then(|index| index.checked_mul(8))
                .and_then(|base| base.checked_add(u64::from(bit)))
                .ok_or(RankedCompactError::LengthOverflow)?;
            let encoded = match previous_key {
                None => key,
                Some(previous) => key
                    .checked_sub(previous)
                    .and_then(|gap| gap.checked_sub(1))
                    .ok_or(RankedCompactError::NonMonotone)?,
            };
            gap_bytes = gap_bytes
                .checked_add(varint_len(encoded))
                .ok_or(RankedCompactError::LengthOverflow)?;
            previous_key = Some(key);
            bits &= bits - 1;
        }
    }
    if population != u64::from(run.count) {
        return Err(RankedCompactError::TupleCoverage.into());
    }
    if bitmap_len >= gap_bytes {
        return Err(RankedCompactError::NonCanonical.into());
    }

    for (byte_index, &byte) in bitmap.iter().enumerate() {
        let mut bits = byte;
        while bits != 0 {
            let bit = bits.trailing_zeros() as u8;
            let key = u64::try_from(byte_index)
                .ok()
                .and_then(|index| index.checked_mul(8))
                .and_then(|base| base.checked_add(u64::from(bit)))
                .ok_or(RankedCompactError::LengthOverflow)?;
            if u128::from(key) >= run.universe {
                return Err(RankedCompactError::OutOfUniverse.into());
            }
            visitor(run.relation, run.rank, key)?;
            bits &= bits - 1;
        }
    }
    Ok(())
}

fn universe_has_partial_byte(universe: u128) -> bool {
    universe & 7 != 0
}

fn validate_source_shape(source: &Admitted) -> Result<(), RankedCompactError> {
    if source.relations().len() > datalog::MAX_RELATIONS
        || source.relations().len() > u32::MAX as usize
    {
        return Err(RankedCompactError::RelationCount);
    }
    for relation in source.relations() {
        checked_universe(source.domain(), relation.arity)?;
    }
    Ok(())
}

fn checked_universe(domain: u32, arity: u8) -> Result<u128, RankedCompactError> {
    let arity_usize = usize::from(arity);
    if arity_usize == 0 || arity_usize > MAX_ARITY {
        return Err(RankedCompactError::InvalidArity);
    }
    if domain == 0 || domain > datalog::max_domain_for_arity(arity_usize) {
        return Err(RankedCompactError::InvalidDomain);
    }
    let mut universe = 1u128;
    for _ in 0..arity_usize {
        universe = universe
            .checked_mul(u128::from(domain))
            .ok_or(RankedCompactError::InvalidDomain)?;
    }
    if universe > u128::from(u64::MAX) + 1 {
        return Err(RankedCompactError::InvalidDomain);
    }
    Ok(universe)
}

fn checked_tuple_count(
    relation: &RankedRunsRelation,
    arity: usize,
) -> Result<usize, RankedCompactError> {
    let mut tuple_count = 0u64;
    for run in &relation.runs {
        tuple_count = tuple_count
            .checked_add(u64::from(run.count))
            .ok_or(RankedCompactError::LengthOverflow)?;
        if tuple_count > u64::from(u32::MAX) {
            return Err(RankedCompactError::LengthOverflow);
        }
    }
    let scalar_count = tuple_count
        .checked_mul(u64::try_from(arity).map_err(|_| RankedCompactError::LengthOverflow)?)
        .ok_or(RankedCompactError::LengthOverflow)?;
    let scalar_count =
        usize::try_from(scalar_count).map_err(|_| RankedCompactError::LengthOverflow)?;
    if scalar_count != relation.tuples.len() {
        return Err(RankedCompactError::TupleCoverage);
    }
    usize::try_from(tuple_count).map_err(|_| RankedCompactError::LengthOverflow)
}

fn tuple_key_at(
    relation: &RankedRunsRelation,
    tuple_index: usize,
    arity: usize,
    domain: u32,
    universe: u128,
) -> Result<u64, RankedCompactError> {
    let start = tuple_index
        .checked_mul(arity)
        .ok_or(RankedCompactError::LengthOverflow)?;
    let end = start
        .checked_add(arity)
        .ok_or(RankedCompactError::LengthOverflow)?;
    let tuple = relation
        .tuples
        .get(start..end)
        .ok_or(RankedCompactError::TupleCoverage)?;
    pack_key(tuple, domain, universe)
}

fn pack_key(tuple: &[u32], domain: u32, universe: u128) -> Result<u64, RankedCompactError> {
    let mut key = 0u128;
    for &value in tuple {
        if value >= domain {
            return Err(RankedCompactError::OutOfUniverse);
        }
        key = key
            .checked_mul(u128::from(domain))
            .and_then(|prefix| prefix.checked_add(u128::from(value)))
            .ok_or(RankedCompactError::OutOfUniverse)?;
    }
    if key >= universe {
        return Err(RankedCompactError::OutOfUniverse);
    }
    u64::try_from(key).map_err(|_| RankedCompactError::OutOfUniverse)
}

fn unpack_key(
    mut key: u64,
    domain: u32,
    arity: usize,
    tuple: &mut [u32; MAX_ARITY],
) -> Result<(), RankedCompactError> {
    if domain.is_power_of_two() {
        let shift = domain.trailing_zeros();
        let mask = u64::from(domain - 1);
        for column in (0..arity).rev() {
            tuple[column] = (key & mask) as u32;
            key >>= shift;
        }
    } else {
        let radix = u64::from(domain);
        for column in (0..arity).rev() {
            let value = key % radix;
            tuple[column] = u32::try_from(value).map_err(|_| RankedCompactError::OutOfUniverse)?;
            key /= radix;
        }
    }
    if key != 0 {
        return Err(RankedCompactError::OutOfUniverse);
    }
    Ok(())
}

fn collect_sorted_keys(
    certificate: &RankedRunsCertificate,
    source: &Admitted,
) -> Result<Vec<u64>, RankedCompactError> {
    let mut total_count = 0u64;
    for relation in &certificate.relations {
        for run in &relation.runs {
            total_count = total_count
                .checked_add(u64::from(run.count))
                .ok_or(RankedCompactError::LengthOverflow)?;
        }
    }
    let total_count =
        usize::try_from(total_count).map_err(|_| RankedCompactError::LengthOverflow)?;
    let scratch_bytes = total_count
        .checked_mul(std::mem::size_of::<u64>())
        .ok_or(RankedCompactError::LengthOverflow)?;
    if scratch_bytes > crate::derivation::MAX_CERTIFICATE_BYTES {
        return Err(RankedCompactError::InputLimit);
    }
    let mut keys = Vec::new();
    keys.try_reserve_exact(total_count)
        .map_err(|_| RankedCompactError::InputLimit)?;
    for (listed, relation) in certificate.relations.iter().zip(source.relations()) {
        let arity = usize::from(relation.arity);
        let universe = checked_universe(source.domain(), relation.arity)?;
        let mut tuple_index = 0usize;
        for run in &listed.runs {
            let count =
                usize::try_from(run.count).map_err(|_| RankedCompactError::LengthOverflow)?;
            let key_start = keys.len();
            for offset in 0..count {
                let index = tuple_index
                    .checked_add(offset)
                    .ok_or(RankedCompactError::LengthOverflow)?;
                keys.push(tuple_key_at(
                    listed,
                    index,
                    arity,
                    source.domain(),
                    universe,
                )?);
            }
            let key_end = keys.len();
            keys[key_start..key_end].sort_unstable();
            if keys[key_start..key_end]
                .windows(2)
                .any(|pair| pair[0] == pair[1])
            {
                return Err(RankedCompactError::DuplicateKey);
            }
            tuple_index = tuple_index
                .checked_add(count)
                .ok_or(RankedCompactError::LengthOverflow)?;
        }
    }
    Ok(keys)
}

fn run_gap_len(keys: &[u64]) -> Result<usize, RankedCompactError> {
    let mut total = 0usize;
    let mut previous_key = None;
    for &key in keys {
        let encoded = match previous_key {
            Some(previous) => key
                .checked_sub(previous)
                .and_then(|gap| gap.checked_sub(1))
                .ok_or(RankedCompactError::NonMonotone)?,
            None => key,
        };
        total = total
            .checked_add(varint_len(encoded))
            .ok_or(RankedCompactError::LengthOverflow)?;
        previous_key = Some(key);
    }
    Ok(total)
}

fn bitmap_byte_len(universe: u128) -> Option<usize> {
    let rounded = universe.checked_add(7)?;
    let bytes = rounded / 8;
    if bytes > crate::derivation::MAX_CERTIFICATE_BYTES as u128 || bytes > usize::MAX as u128 {
        return None;
    }
    usize::try_from(bytes).ok()
}

fn measure_round_blocks(
    certificate: &RankedRunsCertificate,
    source: &Admitted,
    keys: &[u64],
) -> Result<usize, RankedCompactError> {
    let mut total = RANKED_ROUND_BLOCKS_SCHEMA
        .len()
        .checked_add(1 + ROUND_BLOCKS_SOURCE_ID_BYTES)
        .ok_or(RankedCompactError::LengthOverflow)?;
    total = checked_len_add(
        total,
        varint_len(
            u64::try_from(source.relations().len())
                .map_err(|_| RankedCompactError::LengthOverflow)?,
        ),
    )?;
    let mut key_cursor = 0usize;
    for (relation_index, (listed, relation)) in certificate
        .relations
        .iter()
        .zip(source.relations())
        .enumerate()
    {
        total = checked_len_add(
            total,
            varint_len(
                u64::try_from(relation_index).map_err(|_| RankedCompactError::LengthOverflow)?,
            ),
        )?;
        total = checked_len_add(
            total,
            varint_len(
                u64::try_from(listed.runs.len()).map_err(|_| RankedCompactError::LengthOverflow)?,
            ),
        )?;
        let universe = checked_universe(source.domain(), relation.arity)?;
        let mut previous_rank = 0u32;
        for run in &listed.runs {
            let run_key_count =
                usize::try_from(run.count).map_err(|_| RankedCompactError::LengthOverflow)?;
            let run_key_end = key_cursor
                .checked_add(run_key_count)
                .ok_or(RankedCompactError::LengthOverflow)?;
            let run_keys = keys
                .get(key_cursor..run_key_end)
                .ok_or(RankedCompactError::TupleCoverage)?;
            let gap_len = run_gap_len(run_keys)?;
            let payload_len = bitmap_byte_len(universe)
                .filter(|bitmap_len| *bitmap_len < gap_len)
                .unwrap_or(gap_len);
            let rank_delta = run
                .rank
                .checked_sub(previous_rank)
                .ok_or(RankedCompactError::RankOrder)?;
            if rank_delta == 0 {
                return Err(RankedCompactError::RankOrder);
            }
            total = checked_len_add(total, varint_len(u64::from(rank_delta)))?;
            total = checked_len_add(total, varint_len(u64::from(run.count)))?;
            total = checked_len_add(total, 1)?;
            total = checked_len_add(total, payload_len)?;
            key_cursor = run_key_end;
            previous_rank = run.rank;
        }
    }
    if key_cursor != keys.len() {
        return Err(RankedCompactError::TupleCoverage);
    }
    if total > crate::derivation::MAX_CERTIFICATE_BYTES {
        return Err(RankedCompactError::InputLimit);
    }
    Ok(total)
}

fn checked_len_add(left: usize, right: usize) -> Result<usize, RankedCompactError> {
    left.checked_add(right)
        .ok_or(RankedCompactError::LengthOverflow)
}

fn varint_len(value: u64) -> usize {
    if value == 0 {
        1
    } else {
        (64 - value.leading_zeros()).div_ceil(7) as usize
    }
}

fn write_varint(mut value: u64, bytes: &mut Vec<u8>) {
    while value >= 0x80 {
        bytes.push((value as u8) | 0x80);
        value >>= 7;
    }
    bytes.push(value as u8);
}

#[derive(Clone, Copy)]
struct BinaryReader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl BinaryReader<'_> {
    fn remaining(&self) -> usize {
        self.bytes.len() - self.at
    }

    fn take(&mut self, count: usize) -> Result<&[u8], RankedCompactError> {
        let end = self
            .at
            .checked_add(count)
            .ok_or(RankedCompactError::LengthOverflow)?;
        if end > self.bytes.len() {
            return Err(RankedCompactError::Truncated);
        }
        let taken = &self.bytes[self.at..end];
        self.at = end;
        Ok(taken)
    }

    fn byte(&mut self) -> Result<u8, RankedCompactError> {
        Ok(self.take(1)?[0])
    }

    fn varint(&mut self) -> Result<u64, RankedCompactError> {
        let start = self.at;
        let mut value = 0u64;
        for index in 0..10u32 {
            let byte = self.byte()?;
            let payload = u64::from(byte & 0x7f);
            if index == 9 && payload > 1 {
                return Err(RankedCompactError::LengthOverflow);
            }
            value |= payload << (index * 7);
            if byte & 0x80 == 0 {
                let used = self
                    .at
                    .checked_sub(start)
                    .ok_or(RankedCompactError::LengthOverflow)?;
                if used != varint_len(value) {
                    return Err(RankedCompactError::NonCanonicalVarint);
                }
                return Ok(value);
            }
        }
        Err(RankedCompactError::LengthOverflow)
    }

    fn varint_u32(&mut self) -> Result<u32, RankedCompactError> {
        u32::try_from(self.varint()?).map_err(|_| RankedCompactError::LengthOverflow)
    }
}

impl<E> From<RankedCompactError> for VisitError<E> {
    fn from(error: RankedCompactError) -> Self {
        Self::Codec(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(domain: u32, arity: u8, input: bool) -> Admitted {
        Admitted::from_parts_unchecked(datalog::AdmittedParts {
            domain,
            relations: vec![datalog::AdmittedRelation {
                name: "R".to_owned(),
                arity,
                input,
                universe: datalog::universe(domain, arity),
            }],
            rules: Vec::new(),
            facts: Vec::new(),
            tuples: Vec::new(),
            fact_count: 0,
            source_id: [0x5a; 32],
        })
    }

    fn certificate(
        source: &Admitted,
        tuples: Vec<u32>,
        runs: Vec<RankRun>,
    ) -> RankedRunsCertificate {
        RankedRunsCertificate {
            schema: RANKED_RUNS_SCHEMA.to_owned(),
            source_id: source.source_id(),
            relations: vec![RankedRunsRelation { tuples, runs }],
        }
    }

    fn codec_error<E>(result: Result<(), VisitError<E>>) -> RankedCompactError {
        match result {
            Err(VisitError::Codec(error)) => error,
            Err(VisitError::Visitor(_)) => panic!("unexpected visitor refusal"),
            Ok(()) => panic!("expected a codec refusal"),
        }
    }

    #[test]
    fn ranked_runs_json_and_round_blocks_visit_twice_with_per_run_order() {
        let source = source(16, 1, false);
        let certificate = certificate(
            &source,
            vec![9, 0, 5, 1, 2, 3, 4, 6, 7, 8, 12, 2],
            vec![
                RankRun { rank: 1, count: 10 },
                RankRun { rank: 2, count: 2 },
            ],
        );
        validate_ranked_runs_certificate(&certificate, &source).unwrap();

        let json = serde_json::to_vec(&certificate).unwrap();
        let decoded = decode_ranked_runs_certificate(&json).unwrap();
        assert_eq!(decoded, certificate);
        validate_ranked_runs_certificate(&decoded, &source).unwrap();
        let mut wrong_schema = certificate.clone();
        wrong_schema.schema = RANKED_SCHEMA.to_owned();
        assert_eq!(
            decode_ranked_runs_certificate(&serde_json::to_vec(&wrong_schema).unwrap()),
            Err(Error::Schema)
        );

        let bytes = encode_ranked_round_blocks(&certificate, &source).unwrap();
        assert!(bytes.len() < json.len());
        let header_len = RANKED_ROUND_BLOCKS_SCHEMA.len() + 1 + ROUND_BLOCKS_SOURCE_ID_BYTES;
        assert_eq!(bytes[header_len + 5], ROUND_BLOCKS_BITMAP);

        let mut first_pass = Vec::new();
        visit_ranked_round_blocks(&bytes, &source, |relation, rank, tuple| {
            first_pass.push((relation, rank, tuple.to_vec()));
            Ok::<(), ()>(())
        })
        .unwrap();
        let mut second_pass = Vec::new();
        visit_ranked_round_blocks(&bytes, &source, |relation, rank, tuple| {
            second_pass.push((relation, rank, tuple.to_vec()));
            Ok::<(), ()>(())
        })
        .unwrap();
        assert_eq!(first_pass, second_pass);
        assert_eq!(first_pass.len(), 12);
        assert_eq!(first_pass[0], (0, 1, vec![0]));
        assert_eq!(first_pass[9], (0, 1, vec![9]));
        assert_eq!(first_pass[10], (0, 2, vec![2]));
        assert_eq!(first_pass[11], (0, 2, vec![12]));
    }

    #[test]
    fn round_blocks_tie_uses_gaps_and_bitmap_tie_is_noncanonical() {
        let source = source(16, 1, false);
        let certificate = certificate(&source, vec![0, 2], vec![RankRun { rank: 1, count: 2 }]);
        let bytes = encode_ranked_round_blocks(&certificate, &source).unwrap();
        let header_len = RANKED_ROUND_BLOCKS_SCHEMA.len() + 1 + ROUND_BLOCKS_SOURCE_ID_BYTES;
        let tag_at = header_len + 5;
        assert_eq!(bytes[tag_at], ROUND_BLOCKS_GAPS);

        let mut noncanonical_bitmap = bytes[..tag_at].to_vec();
        noncanonical_bitmap.push(ROUND_BLOCKS_BITMAP);
        noncanonical_bitmap.extend_from_slice(&[0b0000_0101, 0]);
        assert_eq!(
            codec_error(visit_ranked_round_blocks(
                &noncanonical_bitmap,
                &source,
                |_, _, _| Ok::<(), ()>(())
            )),
            RankedCompactError::NonCanonical
        );
    }

    #[test]
    fn ranked_runs_preserve_row_order_and_encoder_sorts_each_binary_run() {
        let source = source(16, 1, false);
        let unsorted = certificate(&source, vec![2, 1], vec![RankRun { rank: 1, count: 2 }]);
        validate_ranked_runs_certificate(&unsorted, &source).unwrap();
        let bytes = encode_ranked_round_blocks(&unsorted, &source).unwrap();
        let mut order = Vec::new();
        visit_ranked_round_blocks(&bytes, &source, |_, _, tuple| {
            order.push(tuple[0]);
            Ok::<(), ()>(())
        })
        .unwrap();
        assert_eq!(order, vec![1, 2]);

        let duplicate = certificate(&source, vec![1, 1], vec![RankRun { rank: 1, count: 2 }]);
        assert_eq!(
            encode_ranked_round_blocks(&duplicate, &source),
            Err(RankedCompactError::DuplicateKey)
        );
        let outside = certificate(&source, vec![16], vec![RankRun { rank: 1, count: 1 }]);
        assert_eq!(
            validate_ranked_runs_certificate(&outside, &source),
            Err(RankedCompactError::OutOfUniverse)
        );
        let wrong_source = Admitted::from_parts_unchecked(datalog::AdmittedParts {
            source_id: [0x22; 32],
            ..source.clone().into_parts()
        });
        assert_eq!(
            validate_ranked_runs_certificate(
                &certificate(&source, vec![1], vec![RankRun { rank: 1, count: 1 }]),
                &wrong_source
            ),
            Err(RankedCompactError::Binding)
        );
    }

    #[test]
    fn ranked_runs_reject_zero_or_decreasing_rank_metadata() {
        let finite_source = source(8, 1, false);
        let zero_rank = certificate(&finite_source, vec![1], vec![RankRun { rank: 0, count: 1 }]);
        assert_eq!(
            validate_ranked_runs_certificate(&zero_rank, &finite_source),
            Err(RankedCompactError::ZeroRank)
        );
        let zero_count = certificate(
            &finite_source,
            Vec::new(),
            vec![RankRun { rank: 1, count: 0 }],
        );
        assert_eq!(
            validate_ranked_runs_certificate(&zero_count, &finite_source),
            Err(RankedCompactError::ZeroCount)
        );
        let decreasing = certificate(
            &finite_source,
            vec![1, 2],
            vec![RankRun { rank: 2, count: 1 }, RankRun { rank: 1, count: 1 }],
        );
        assert_eq!(
            validate_ranked_runs_certificate(&decreasing, &finite_source),
            Err(RankedCompactError::RankOrder)
        );
        let input = source(8, 1, true);
        let listed_input = certificate(&input, vec![1], vec![RankRun { rank: 1, count: 1 }]);
        assert_eq!(
            validate_ranked_runs_certificate(&listed_input, &input),
            Err(RankedCompactError::InputRelation)
        );
    }

    #[test]
    fn round_blocks_reject_truncation_varint_aliases_padding_and_trailing_bytes() {
        let source16 = source(16, 1, false);
        let certificate16 = certificate(&source16, vec![0], vec![RankRun { rank: 1, count: 1 }]);
        let bytes = encode_ranked_round_blocks(&certificate16, &source16).unwrap();

        let mut truncated = bytes.clone();
        truncated.pop();
        assert_eq!(
            codec_error(visit_ranked_round_blocks(
                &truncated,
                &source16,
                |_, _, _| Ok::<(), ()>(())
            )),
            RankedCompactError::Truncated
        );
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert_eq!(
            codec_error(visit_ranked_round_blocks(
                &trailing,
                &source16,
                |_, _, _| Ok::<(), ()>(())
            )),
            RankedCompactError::TrailingBytes
        );

        let header_len = RANKED_ROUND_BLOCKS_SCHEMA.len() + 1 + ROUND_BLOCKS_SOURCE_ID_BYTES;
        let rank_at = header_len + 3;
        let mut overlong_rank = bytes;
        overlong_rank.splice(rank_at..rank_at + 1, [0x81, 0x00]);
        assert_eq!(
            codec_error(visit_ranked_round_blocks(
                &overlong_rank,
                &source16,
                |_, _, _| Ok::<(), ()>(())
            )),
            RankedCompactError::NonCanonicalVarint
        );

        let mut wrong_source = encode_ranked_round_blocks(&certificate16, &source16).unwrap();
        wrong_source[RANKED_ROUND_BLOCKS_SCHEMA.len() + 1] ^= 1;
        assert_eq!(
            codec_error(visit_ranked_round_blocks(
                &wrong_source,
                &source16,
                |_, _, _| Ok::<(), ()>(())
            )),
            RankedCompactError::Binding
        );

        let mut wrong_schema = encode_ranked_round_blocks(&certificate16, &source16).unwrap();
        wrong_schema[0] ^= 1;
        assert_eq!(
            codec_error(visit_ranked_round_blocks(
                &wrong_schema,
                &source16,
                |_, _, _| Ok::<(), ()>(())
            )),
            RankedCompactError::Schema
        );

        let mut wrong_relation = encode_ranked_round_blocks(&certificate16, &source16).unwrap();
        wrong_relation[header_len + 1] = 1;
        assert_eq!(
            codec_error(visit_ranked_round_blocks(
                &wrong_relation,
                &source16,
                |_, _, _| Ok::<(), ()>(())
            )),
            RankedCompactError::RelationOrder
        );

        let bitmap_source = source(10, 1, false);
        let bitmap_certificate = certificate(
            &bitmap_source,
            (0..10).collect(),
            vec![RankRun { rank: 1, count: 10 }],
        );
        let mut padded = encode_ranked_round_blocks(&bitmap_certificate, &bitmap_source).unwrap();
        assert_eq!(padded[header_len + 5], ROUND_BLOCKS_BITMAP);
        let last_bitmap_byte = padded.len() - 1;
        padded[last_bitmap_byte] |= 0x80;
        assert_eq!(
            codec_error(visit_ranked_round_blocks(
                &padded,
                &bitmap_source,
                |_, _, _| Ok::<(), ()>(())
            )),
            RankedCompactError::BitmapPadding
        );
    }

    #[test]
    fn round_blocks_use_rank_deltas_and_refuse_rank_or_key_overflow() {
        let source = source(16, 1, false);
        let certificate = certificate(
            &source,
            vec![0, 2],
            vec![
                RankRun { rank: 1, count: 1 },
                RankRun {
                    rank: 300,
                    count: 1,
                },
            ],
        );
        let bytes = encode_ranked_round_blocks(&certificate, &source).unwrap();
        let mut ranks = Vec::new();
        visit_ranked_round_blocks(&bytes, &source, |_, rank, _| {
            ranks.push(rank);
            Ok::<(), ()>(())
        })
        .unwrap();
        assert_eq!(ranks, vec![1, 300]);

        let mut rank_overflow = Vec::new();
        rank_overflow.extend_from_slice(RANKED_ROUND_BLOCKS_SCHEMA.as_bytes());
        rank_overflow.push(ROUND_BLOCKS_HEADER_SEPARATOR);
        rank_overflow.extend_from_slice(&source.source_id());
        write_varint(1, &mut rank_overflow); // relation count
        write_varint(0, &mut rank_overflow); // relation index
        write_varint(2, &mut rank_overflow); // run count
        write_varint(u64::from(u32::MAX), &mut rank_overflow);
        write_varint(1, &mut rank_overflow);
        rank_overflow.push(ROUND_BLOCKS_GAPS);
        write_varint(0, &mut rank_overflow);
        write_varint(1, &mut rank_overflow); // cumulative rank overflows
        assert_eq!(
            codec_error(visit_ranked_round_blocks(
                &rank_overflow,
                &source,
                |_, _, _| Ok::<(), ()>(())
            )),
            RankedCompactError::LengthOverflow
        );

        let mut key_overflow = Vec::new();
        key_overflow.extend_from_slice(RANKED_ROUND_BLOCKS_SCHEMA.as_bytes());
        key_overflow.push(ROUND_BLOCKS_HEADER_SEPARATOR);
        key_overflow.extend_from_slice(&source.source_id());
        write_varint(1, &mut key_overflow);
        write_varint(0, &mut key_overflow);
        write_varint(1, &mut key_overflow);
        write_varint(1, &mut key_overflow);
        write_varint(2, &mut key_overflow);
        key_overflow.push(ROUND_BLOCKS_GAPS);
        write_varint(0, &mut key_overflow);
        write_varint(u64::MAX, &mut key_overflow);
        assert_eq!(
            codec_error(visit_ranked_round_blocks(
                &key_overflow,
                &source,
                |_, _, _| Ok::<(), ()>(())
            )),
            RankedCompactError::NonMonotone
        );
    }

    #[test]
    fn maximal_u64_key_is_valid_for_the_two_to_sixty_four_universe() {
        let source = source(65_536, 4, false);
        let certificate = certificate(
            &source,
            vec![65_535; 4],
            vec![RankRun { rank: 1, count: 1 }],
        );
        let bytes = encode_ranked_round_blocks(&certificate, &source).unwrap();
        let mut tuples = Vec::new();
        visit_ranked_round_blocks(&bytes, &source, |_, _, tuple| {
            tuples.push(tuple.to_vec());
            Ok::<(), ()>(())
        })
        .unwrap();
        assert_eq!(tuples, vec![vec![65_535; 4]]);
    }

    #[test]
    fn round_blocks_preserve_visitor_refusals() {
        let source = source(4, 1, false);
        let certificate = certificate(&source, vec![0], vec![RankRun { rank: 1, count: 1 }]);
        let bytes = encode_ranked_round_blocks(&certificate, &source).unwrap();
        assert_eq!(
            visit_ranked_round_blocks(&bytes, &source, |_, _, _| Err::<(), _>("duplicate")),
            Err(VisitError::Visitor("duplicate"))
        );
    }
}
