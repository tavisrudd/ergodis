//! Source-bound dense subset results. Decoding grants no checking authority.
//! Exact counting and feasibility remain distinct requests and readouts.

use crate::bounded_subset_sum::{BoundedSubsetSumCertificate, BoundedSubsetSumError};
use ergodis_certificate_codec::{
    DecodeLimits, DecoderRegistration, DensePayload, Error, Header, JsonWriter, PayloadReader,
    PayloadWriter, Result,
};
use std::io::Write;

pub const FORMAT: &str = "subset-witness.le.v1";
const MAX_ITEMS: u32 = 4096;

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubsetQuery {
    Count = 0,
    Feasibility = 1,
}

/// Ordered original weights, target and requested mathematical readout.
/// Identity preparation admits no solver or certificate and allows refused
/// inputs, including empty or unsorted weights, to retain their exact binding.
pub struct SubsetSource {
    identity: [u8; 32],
    items: u32,
    target: i64,
    query: SubsetQuery,
}
impl SubsetSource {
    pub fn new(weights: &[i64], target: i64, query: SubsetQuery) -> Result<Self> {
        let items = u32::try_from(weights.len()).map_err(|_| Error::Overflow)?;
        let mut hash = blake3::Hasher::new();
        hash.update(b"subset-witness-source-v1");
        hash.update(&(query as u32).to_le_bytes());
        hash.update(&items.to_le_bytes());
        hash.update(&target.to_le_bytes());
        for weight in weights {
            hash.update(&weight.to_le_bytes());
        }
        Ok(Self {
            identity: *hash.finalize().as_bytes(),
            items,
            target,
            query,
        })
    }
    pub fn identity(&self) -> &[u8; 32] {
        &self.identity
    }
}

enum Readout<'a> {
    Count(&'a BoundedSubsetSumCertificate),
    Feasibility { feasible: bool, witness: &'a [u64] },
    Refused(BoundedSubsetSumError),
}

/// Borrow a completed result, or preserve an existing typed refusal.
/// Structural checks precede header output; discard sink bytes on I/O error.
/// No solving, source replay, count verification or JSON occurs while writing.
pub struct SubsetPayload<'a> {
    source: &'a SubsetSource,
    readout: Readout<'a>,
}
impl<'a> SubsetPayload<'a> {
    pub fn count(source: &'a SubsetSource, result: &'a BoundedSubsetSumCertificate) -> Self {
        Self {
            source,
            readout: Readout::Count(result),
        }
    }
    pub fn feasibility(source: &'a SubsetSource, feasible: bool, witness: &'a [u64]) -> Self {
        Self {
            source,
            readout: Readout::Feasibility { feasible, witness },
        }
    }
    pub fn refused(source: &'a SubsetSource, error: BoundedSubsetSumError) -> Self {
        Self {
            source,
            readout: Readout::Refused(error),
        }
    }
    fn fields(&self) -> (u32, u64, u32, &[u64]) {
        match &self.readout {
            Readout::Count(c) => (
                u32::from(c.subset_count != 0),
                c.subset_count,
                0,
                &c.witness_words,
            ),
            Readout::Feasibility { feasible, witness } => (u32::from(*feasible), 0, 0, witness),
            Readout::Refused(error) => (2, 0, refusal_code(*error), &[]),
        }
    }
}

fn refusal_code(error: BoundedSubsetSumError) -> u32 {
    use BoundedSubsetSumError::*;
    match error {
        InvalidBounds => 1,
        InvalidWeights => 2,
        SumRange => 3,
        WorkLimit => 4,
        WorkspaceShape => 5,
        WitnessShape => 6,
        CountOverflow => 7,
        SnapshotVersion => 8,
        InvalidCertificate => 9,
        ItemLimit => 10,
        WidthLimit => 11,
        ReachabilityLimit => 12,
        TransitionLimit => 13,
        WindowLimit => 14,
        StorageLimit => 15,
    }
}
fn refusal(code: u32) -> Result<BoundedSubsetSumError> {
    use BoundedSubsetSumError::*;
    Ok(match code {
        1 => InvalidBounds,
        2 => InvalidWeights,
        3 => SumRange,
        4 => WorkLimit,
        5 => WorkspaceShape,
        6 => WitnessShape,
        7 => CountOverflow,
        8 => SnapshotVersion,
        9 => InvalidCertificate,
        10 => ItemLimit,
        11 => WidthLimit,
        12 => ReachabilityLimit,
        13 => TransitionLimit,
        14 => WindowLimit,
        15 => StorageLimit,
        _ => return Err(Error::NonCanonical("subset refusal code")),
    })
}
fn query(word: u32) -> Result<SubsetQuery> {
    match word {
        0 => Ok(SubsetQuery::Count),
        1 => Ok(SubsetQuery::Feasibility),
        _ => Err(Error::NonCanonical("subset query")),
    }
}
fn shape(
    query: SubsetQuery,
    status: u32,
    items: u32,
    count: u64,
    words: u32,
    code: u32,
) -> Result<()> {
    if status == 2 {
        refusal(code)?;
        if count != 0 || words != 0 {
            return Err(Error::NonCanonical("subset refusal result"));
        }
        return Ok(());
    }
    if status > 1
        || code != 0
        || items == 0
        || items > MAX_ITEMS
        || words != items.div_ceil(64)
        || (query == SubsetQuery::Feasibility && count != 0)
        || (query == SubsetQuery::Count && (count != 0) != (status == 1))
    {
        return Err(Error::NonCanonical("subset result shape"));
    }
    Ok(())
}
fn word_shape(items: u32, status: u32, index: u32, words: u32, word: u64) -> Result<()> {
    if (status == 0 && word != 0)
        || (index + 1 == words && !items.is_multiple_of(64) && word >> (items % 64) != 0)
    {
        return Err(Error::NonCanonical("subset witness mask"));
    }
    Ok(())
}
impl DensePayload for SubsetPayload<'_> {
    fn format_id(&self) -> &str {
        FORMAT
    }
    fn source_identity(&self) -> [u8; 32] {
        self.source.identity
    }
    fn encoded_len(&self) -> Result<u64> {
        match &self.readout {
            Readout::Count(c)
                if self.source.query != SubsetQuery::Count || self.source.target != c.target =>
            {
                return Err(Error::SourceMismatch)
            }
            Readout::Feasibility { .. } if self.source.query != SubsetQuery::Feasibility => {
                return Err(Error::SourceMismatch)
            }
            _ => {}
        }
        let (status, count, code, witness) = self.fields();
        let words = u32::try_from(witness.len()).map_err(|_| Error::Overflow)?;
        shape(
            self.source.query,
            status,
            self.source.items,
            count,
            words,
            code,
        )?;
        for (i, &word) in witness.iter().enumerate() {
            word_shape(self.source.items, status, i as u32, words, word)?;
        }
        Ok(40 + 8 * u64::from(words))
    }
    fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> Result<()> {
        let (status, count, code, witness) = self.fields();
        w.u32(1)?;
        w.u32(self.source.query as u32)?;
        w.u32(status)?;
        w.u32(self.source.items)?;
        w.i64(self.source.target)?;
        w.u64(count)?;
        w.u32(witness.len() as u32)?;
        w.u32(code)?;
        for &word in witness {
            w.u64(word)?;
        }
        Ok(())
    }
}
fn decode(
    _: &Header,
    _: DecodeLimits,
    r: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    if r.u32()? != 1 {
        return Err(Error::NonCanonical("subset payload version"));
    }
    let query = query(r.u32()?)?;
    let status = r.u32()?;
    let items = r.u32()?;
    let target = r.i64()?;
    let count = r.u64()?;
    let words = r.u32()?;
    let code = r.u32()?;
    shape(query, status, items, count, words, code)?;
    r.claim_records(u64::from(words), 8)?;
    j.begin_object()?;
    j.field("query")?;
    j.string(match query {
        SubsetQuery::Count => "count",
        SubsetQuery::Feasibility => "feasibility",
    })?;
    j.field("status")?;
    j.string(if status == 2 { "refused" } else { "complete" })?;
    j.field("item_count")?;
    j.u32(items)?;
    j.field("target")?;
    j.i64(target)?;
    j.field("feasible")?;
    if status == 2 {
        j.null()?;
    } else {
        j.bool(status == 1)?;
    }
    j.field("subset_count")?;
    if status != 2 && query == SubsetQuery::Count {
        j.u64(count)?;
    } else {
        j.null()?;
    }
    j.field("refusal")?;
    if status == 2 {
        j.string(&refusal(code)?.to_string())?;
    } else {
        j.null()?;
    }
    j.field("witness_words")?;
    j.begin_array()?;
    for i in 0..words {
        let word = r.u64()?;
        word_shape(items, status, i, words, word)?;
        j.u64(word)?;
    }
    j.end_array()?;
    j.end_object()
}
pub const DECODERS: &[DecoderRegistration<'static>] = &[DecoderRegistration {
    source_decoder: None,
    format_id: FORMAT,
    decode,
}];
