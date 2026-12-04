//! Cold framing and projection of the existing Datalog binary encodings.
use ergodis_certificate_codec::{
    DecodeLimits, DecoderRegistration, DensePayload, DenseReader, Error, Header, JsonWriter,
    OriginalSource, PayloadReader, PayloadWriter, Result,
};
use ergodis_contract::{
    datalog::{self, Admitted},
    ranked, rule_contract,
};
use std::io::Write;

fn bad() -> Error {
    Error::NonCanonical("Datalog binary source or certificate")
}
fn source(s: OriginalSource<'_>) -> Result<Admitted> {
    match s.format_id {
        datalog::PREPARED_SCHEMA => datalog::decode_prepared(s.bytes).map_err(|_| bad()),
        datalog::DATALOG_SCHEMA => {
            datalog::admit(&rule_contract::decode_program(s.bytes).map_err(|_| bad())?)
                .map_err(|_| bad())
        }
        _ => Err(Error::NonCanonical(
            "unsupported Datalog original source encoding",
        )),
    }
}
fn body(r: &mut PayloadReader<'_>, l: DecodeLimits) -> Result<Vec<u8>> {
    if r.remaining() > l.input_bytes {
        return Err(Error::Limit("input bytes"));
    }
    let mut bytes = vec![0; usize::try_from(r.remaining()).map_err(|_| Error::Overflow)?];
    r.bytes(&mut bytes)?;
    Ok(bytes)
}
fn binding(h: &Header, a: &Admitted) -> Result<()> {
    if h.source_identity() != &a.source_id() {
        Err(Error::SourceMismatch)
    } else {
        Ok(())
    }
}
/// Borrow unchanged bytes after the owning parser has admitted their framing.
pub struct BinaryPayload<'a> {
    format: &'static str,
    identity: [u8; 32],
    bytes: &'a [u8],
}
impl<'a> BinaryPayload<'a> {
    pub fn prepared(bytes: &'a [u8]) -> Result<Self> {
        let a = datalog::decode_prepared(bytes).map_err(|_| bad())?;
        Ok(Self {
            format: datalog::PREPARED_SCHEMA,
            identity: a.source_id(),
            bytes,
        })
    }
    pub fn round_blocks(bytes: &'a [u8], original: OriginalSource<'_>) -> Result<Self> {
        let a = source(original)?;
        ranked::visit_ranked_round_blocks(bytes, &a, |_, _, _| Ok::<_, Error>(()))
            .map_err(|_| bad())?;
        Ok(Self {
            format: ranked::RANKED_ROUND_BLOCKS_SCHEMA,
            identity: a.source_id(),
            bytes,
        })
    }
}
impl DensePayload for BinaryPayload<'_> {
    fn format_id(&self) -> &str {
        self.format
    }
    fn source_identity(&self) -> [u8; 32] {
        self.identity
    }
    fn encoded_len(&self) -> Result<u64> {
        Ok(self.bytes.len() as u64)
    }
    fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> Result<()> {
        w.bytes(self.bytes)
    }
}
fn numbers(j: &mut JsonWriter<'_>, values: impl IntoIterator<Item = u32>) -> Result<()> {
    j.begin_array()?;
    for v in values {
        j.u32(v)?;
    }
    j.end_array()
}
fn atom(j: &mut JsonWriter<'_>, a: &datalog::AtomRef) -> Result<()> {
    j.begin_object()?;
    j.field("relation")?;
    j.u32(a.relation)?;
    j.field("slots")?;
    j.begin_array()?;
    for s in &a.slots {
        j.begin_object()?;
        match s {
            datalog::Slot::Constant(v) => {
                j.field("constant")?;
                j.u32(*v)?;
            }
            datalog::Slot::Variable(v) => {
                j.field("variable")?;
                j.u32(u32::from(*v))?;
            }
        }
        j.end_object()?;
    }
    j.end_array()?;
    j.end_object()
}
fn prepared(
    h: &Header,
    l: DecodeLimits,
    r: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    let bytes = body(r, l)?;
    let a = datalog::decode_prepared(&bytes).map_err(|_| bad())?;
    binding(h, &a)?;
    r.account_records((a.relations().len() + a.rules().len() + a.facts().len()) as u64)?;
    j.begin_object()?;
    j.field("schema")?;
    j.string(datalog::PREPARED_SCHEMA)?;
    j.field("domain")?;
    j.u32(a.domain())?;
    j.field("relations")?;
    j.begin_array()?;
    for x in a.relations() {
        j.begin_object()?;
        j.field("name")?;
        j.string(&x.name)?;
        j.field("arity")?;
        j.u32(u32::from(x.arity))?;
        j.field("input")?;
        j.bool(x.input)?;
        j.end_object()?;
    }
    j.end_array()?;
    j.field("rules")?;
    j.begin_array()?;
    for x in a.rules() {
        j.begin_object()?;
        j.field("variables")?;
        j.u32(u32::from(x.variables))?;
        j.field("head")?;
        atom(j, &x.head)?;
        j.field("body")?;
        j.begin_array()?;
        for x in &x.body {
            atom(j, x)?;
        }
        j.end_array()?;
        j.end_object()?;
    }
    j.end_array()?;
    j.field("facts")?;
    j.begin_array()?;
    for x in a.facts() {
        j.begin_object()?;
        j.field("relation")?;
        j.u32(x.relation)?;
        j.field("tuple")?;
        let arity = usize::from(a.relations()[x.relation as usize].arity);
        numbers(
            j,
            a.tuples()[x.offset as usize..x.offset as usize + arity]
                .iter()
                .copied(),
        )?;
        j.end_object()?;
    }
    j.end_array()?;
    j.end_object()
}
fn missing(
    h: &Header,
    _: DecodeLimits,
    _: &mut PayloadReader<'_>,
    _: &mut JsonWriter<'_>,
) -> Result<()> {
    Err(Error::OriginalSourceRequired(h.format_id().to_owned()))
}
fn blocks(
    h: &Header,
    l: DecodeLimits,
    s: OriginalSource<'_>,
    r: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    let a = source(s)?;
    binding(h, &a)?;
    let bytes = body(r, l)?;
    let mut rows: Vec<Vec<(u32, Vec<u32>)>> = vec![Vec::new(); a.relations().len()];
    ranked::visit_ranked_round_blocks(&bytes, &a, |relation, rank, tuple| {
        r.account_records(1)?;
        rows[relation as usize].push((rank, tuple.to_vec()));
        Ok::<_, Error>(())
    })
    .map_err(|e| match e {
        ranked::VisitError::Visitor(e) => e,
        _ => bad(),
    })?;
    j.begin_object()?;
    j.field("schema")?;
    j.string(ranked::RANKED_ROUND_BLOCKS_SCHEMA)?;
    j.field("source_id")?;
    numbers(j, a.source_id().into_iter().map(u32::from))?;
    j.field("relations")?;
    j.begin_array()?;
    for rows in rows {
        j.begin_object()?;
        j.field("tuples")?;
        numbers(j, rows.iter().flat_map(|(_, t)| t.iter().copied()))?;
        j.field("ranks")?;
        numbers(j, rows.iter().map(|(rank, _)| *rank))?;
        j.end_object()?;
    }
    j.end_array()?;
    j.end_object()
}
/// Replay the whole emitted certificate against an explicitly encoded source.
pub fn replay_round_blocks(
    bytes: &[u8],
    original: OriginalSource<'_>,
    limits: DecodeLimits,
) -> Result<()> {
    let a = source(original)?;
    DenseReader::new(bytes).decode_payload(
        ranked::RANKED_ROUND_BLOCKS_SCHEMA,
        limits,
        Some(&a.source_id()),
        |_, l, r| {
            let bytes = body(r, l)?;
            ranked::visit_ranked_round_blocks(&bytes, &a, |_, _, _| r.account_records(1))
                .map_err(|_| bad())?;
            ergodis_verify::ranked::check_round_blocks_admitted(&a, &bytes).map_err(|_| bad())?;
            Ok(())
        },
    )
}
pub const DECODERS: [DecoderRegistration<'static>; 2] = [
    DecoderRegistration {
        format_id: datalog::PREPARED_SCHEMA,
        decode: prepared,
        source_decoder: None,
    },
    DecoderRegistration {
        format_id: ranked::RANKED_ROUND_BLOCKS_SCHEMA,
        decode: missing,
        source_decoder: Some(blocks),
    },
];
