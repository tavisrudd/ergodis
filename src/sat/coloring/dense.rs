//! Source-bound signed-coloring maps in the common dense envelope.
use super::*;
use ergodis_certificate_codec::{
    self as codec, fields, DecodeLimits, DensePayload, DenseReader, PayloadReader, PayloadWriter,
};
use ergodis_sat::cnf::{Cnf, Source};
use std::io::Write;

pub struct Payload<'a> {
    pub source: [u8; 32],
    pub certificate: &'a Certificate,
}
impl DensePayload for Payload<'_> {
    fn format_id(&self) -> &str {
        FORMAT
    }
    fn source_identity(&self) -> [u8; 32] {
        self.source
    }
    fn encoded_len(&self) -> codec::Result<u64> {
        let c = self.certificate;
        let bytes = 24u64
            + 4 * c.domains.len() as u64
            + 12 * c.atoms.len() as u64
            + 4 * c.clique.len() as u64;
        if bytes > MAX_BYTES as u64 {
            return Err(codec::Error::Limit("coloring map bytes"));
        }
        Ok(bytes)
    }
    fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> codec::Result<()> {
        let c = self.certificate;
        for v in [
            c.variables,
            c.clauses,
            c.domains.len() as u32,
            c.colors,
            c.atoms.len() as u32,
            c.clique.len() as u32,
        ] {
            w.u32(v)?;
        }
        fields::write32(w, &c.domains)?;
        for a in &c.atoms {
            w.u32(a.selected_literal as u32)?;
            w.u32(a.vertex)?;
            w.u32(a.color)?;
        }
        fields::write32(w, &c.clique)
    }
}
pub fn write<W: Write + ?Sized>(
    input: &Source<'_>,
    c: &Certificate,
    output: &mut W,
) -> codec::Result<()> {
    codec::write_dense(
        output,
        &Payload {
            source: *input.identity(),
            certificate: c,
        },
    )?;
    Ok(())
}
fn body(r: &mut PayloadReader<'_>) -> codec::Result<Certificate> {
    let variables = r.u32()?;
    let clauses = r.u32()?;
    let vertices = r.u32()?;
    let colors = r.u32()?;
    let atoms = r.u32()?;
    let clique = r.u32()?;
    if variables > i32::MAX as u32
        || vertices > variables
        || vertices > clauses
        || atoms > variables
        || clique > vertices
        || colors > 1024
    {
        return Err(codec::Error::NonCanonical("coloring dimensions"));
    }
    let domains = fields::read32(r, vertices)?;
    let n = r.claim_records(atoms as u64, 12)?;
    let mut map = Vec::with_capacity(n);
    for _ in 0..n {
        map.push(Atom {
            selected_literal: r.u32()? as i32,
            vertex: r.u32()?,
            color: r.u32()?,
        });
    }
    let clique = fields::read32(r, clique)?;
    Ok(Certificate {
        variables,
        clauses,
        colors,
        domains,
        atoms: map,
        clique,
    })
}
pub fn decode(input: &Source<'_>, artifact: &[u8]) -> codec::Result<Certificate> {
    if input.bytes().len() > MAX_BYTES || artifact.len() > MAX_BYTES {
        return Err(codec::Error::Limit("coloring bytes"));
    }
    DenseReader::new(artifact).decode_payload(
        FORMAT,
        decode_limits(),
        Some(input.identity()),
        |_, _, r| body(r),
    )
}
pub fn check(input: &Cnf<'_>, artifact: &[u8], limits: Limits) -> Result<(), StructuredSatError> {
    let certificate =
        decode(input.source(), artifact).map_err(|_| StructuredSatError::Certificate)?;
    verify(input, &certificate, limits)
}
pub fn decode_limits() -> DecodeLimits {
    DecodeLimits {
        input_bytes: MAX_BYTES as u64,
        records: 1 << 24,
        nesting: 8,
        json_bytes: MAX_BYTES as u64,
    }
}
fn json(
    _: &codec::Header,
    _: DecodeLimits,
    r: &mut PayloadReader<'_>,
    j: &mut codec::JsonWriter<'_>,
) -> codec::Result<()> {
    let c = body(r)?;
    j.begin_object()?;
    for (name, value) in [
        ("variables", c.variables),
        ("clauses", c.clauses),
        ("vertices", c.domains.len() as u32),
        ("colors", c.colors),
    ] {
        j.field(name)?;
        j.u32(value)?;
    }
    j.field("domains")?;
    fields::json32(j, &c.domains)?;
    j.field("atoms")?;
    j.begin_array()?;
    for a in &c.atoms {
        j.begin_array()?;
        j.i32(a.selected_literal)?;
        j.u32(a.vertex)?;
        j.u32(a.color)?;
        j.end_array()?;
    }
    j.end_array()?;
    j.field("clique_vertices")?;
    fields::json32(j, &c.clique)?;
    j.end_object()
}
pub const REGISTRATION: codec::DecoderRegistration<'static> = codec::DecoderRegistration {
    format_id: FORMAT,
    decode: json,
    source_decoder: None,
};
