//! Dense suffix-bound certificates of weighted selection under one capacity,
//! format `capacity-selection.le.v1`; the byte layout is in
//! `docs/capacity-selection-certificates.md`. Framing and decoding confer no
//! authority: `ergodis_verify::capacity_selection::check` does.
use crate::allocation_surface::{ScoreSurface, SurfaceError};
use crate::dense_fields::{count, read32, write32};
use ergodis_certificate_codec::{
    DecodeLimits, DecoderRegistration, DensePayload, Error, Header, JsonWriter, PayloadReader,
    PayloadWriter, Result,
};
use ergodis_contract::capacity_selection::{
    Certificate, Instance, MAX_FAMILIES, MAX_PRIORITY, VERSION,
};
use std::io::Write;

pub const FORMAT: &str = "capacity-selection.le.v1";
/// Largest payload; the score surface refuses a table whose certificate
/// could exceed it, and the decoder refuses a longer payload before reading.
pub const MAX_BYTES: u64 = 256 << 20;

/// Payload bytes of a certificate with `priority` score components,
/// `families` families and `breakpoints` breakpoints over all layers.
pub(crate) fn payload_bytes(priority: u64, families: u64, breakpoints: u64) -> u64 {
    44 + 8 * priority + 8 * families + breakpoints * (12 + 8 * priority)
}

/// The certificate of one budget, borrowed from a built surface that retains
/// every layer. Emission writes the query's answer and each layer's
/// breakpoints up to the top capacity without allocating; the layer counts
/// live in the payload itself, about 16 KiB on the caller's stack.
pub struct Payload<'a> {
    surface: &'a ScoreSurface,
    source: [u8; 32],
    priority: usize,
    budget: u32,
    divisor: u32,
    top: u32,
    breakpoints: u32,
    layers: [u32; MAX_FAMILIES + 1],
}

impl<'a> Payload<'a> {
    /// The certificate of `budget` from `surface`, which must have been
    /// prepared from `instance`: only the instance's shape is checked, and a
    /// certificate emitted against another instance of that shape names that
    /// instance's identity and fails checking. Refuses as `ScoreSurface::query`
    /// does, and `Unsupported` for a surface prepared with witness retention,
    /// before any byte is written.
    pub fn new(
        surface: &'a ScoreSurface,
        instance: &Instance,
        budget: u32,
    ) -> std::result::Result<Self, SurfaceError> {
        let (divisor, top) = surface.certificate_top(instance, budget)?;
        let mut payload = Self {
            surface,
            source: instance.source_identity(budget),
            priority: instance.priority() as usize,
            budget,
            divisor,
            top,
            breakpoints: 0,
            layers: [0; MAX_FAMILIES + 1],
        };
        // Admission bounds the payload by `MAX_BYTES`, so the counts fit.
        for j in 0..=surface.jobs() {
            payload.layers[j] = payload.layer(j).count() as u32;
            payload.breakpoints += payload.layers[j];
        }
        Ok(payload)
    }
    /// Layer `j`'s breakpoints: each capacity whose bound differs from the
    /// one below it, with that bound.
    fn layer(&self, j: usize) -> impl Iterator<Item = (u32, &'a [i64])> {
        let cells = (self.top as usize + 1) * (self.priority + 1);
        let rows = self.surface.bounds(j)[..cells].chunks_exact(self.priority + 1);
        let previous = std::iter::once(None).chain(rows.clone().map(Some));
        rows.zip(previous)
            .enumerate()
            .filter(|(_, (row, before))| Some(*row) != *before)
            .map(|(t, (row, _))| (t as u32, row))
    }
}

impl Payload<'_> {
    /// The record `from_bytes` decodes from this payload's artifact, built
    /// without encoding one.
    pub fn certificate(&self) -> std::result::Result<Certificate, SurfaceError> {
        let (k, n) = (self.priority, self.surface.jobs());
        let (mut score, mut witness) = (vec![0; k], vec![0; n]);
        let load = self.surface.query(self.budget, &mut score, &mut witness)?;
        let points = self.breakpoints as usize;
        let mut times = Vec::with_capacity(points);
        let mut values = Vec::with_capacity(points * (k + 1));
        for (t, row) in (0..=n).flat_map(|j| self.layer(j)) {
            times.push(t);
            values.extend_from_slice(row);
        }
        Ok(Certificate {
            source_id: self.source,
            version: VERSION,
            priority: k as u32,
            families: n as u32,
            budget: self.budget,
            divisor: self.divisor,
            top: self.top,
            load: load.into(),
            breakpoints: self.breakpoints,
            reserved: 0,
            score,
            witness,
            layers: self.layers[..=n].to_vec(),
            times,
            values,
        })
    }
}

impl DensePayload for Payload<'_> {
    fn format_id(&self) -> &str {
        FORMAT
    }
    fn source_identity(&self) -> [u8; 32] {
        self.source
    }
    fn encoded_len(&self) -> Result<u64> {
        let (k, n) = (self.priority as u64, self.surface.jobs() as u64);
        Ok(payload_bytes(k, n, self.breakpoints.into()))
    }
    fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> Result<()> {
        let (k, n) = (self.priority, self.surface.jobs());
        let mut score = [0i64; MAX_PRIORITY as usize];
        let mut witness = [0u32; MAX_FAMILIES];
        let load = self
            .surface
            .query(self.budget, &mut score[..k], &mut witness[..n])
            .map_err(|_| Error::NonCanonical("selection query"))?;
        let (budget, divisor, top) = (self.budget, self.divisor, self.top);
        write32(w, &[VERSION, k as u32, n as u32, budget, divisor, top])?;
        w.u64(u64::from(load))?;
        write32(w, &[self.breakpoints, 0])?;
        score[..k].iter().try_for_each(|&s| w.i64(s))?;
        write32(w, &witness[..n])?;
        write32(w, &self.layers[..=n])?;
        for j in 0..=n {
            for (t, row) in self.layer(j) {
                w.u32(t)?;
                row.iter().try_for_each(|&v| w.i64(v))?;
            }
        }
        Ok(())
    }
}

/// Structural decoding only; `check` decides what the certificate proves.
pub fn decode(h: &Header, _limits: DecodeLimits, r: &mut PayloadReader<'_>) -> Result<Certificate> {
    if r.remaining() > MAX_BYTES {
        return Err(Error::Limit("capacity selection certificate"));
    }
    let version = r.u32()?;
    if version != VERSION {
        return Err(Error::Version(version));
    }
    let (priority, families) = (r.u32()?, r.u32()?);
    if !(1..=MAX_PRIORITY).contains(&priority) {
        return Err(Error::NonCanonical("selection priority"));
    }
    count(families as usize, MAX_FAMILIES)?;
    let (budget, divisor, top, load) = (r.u32()?, r.u32()?, r.u32()?, r.u64()?);
    let (breakpoints, reserved) = (r.u32()?, r.u32()?);
    if reserved != 0 {
        return Err(Error::NonCanonical("selection reserved word"));
    }
    r.claim_records(u64::from(priority), 8)?;
    let score = (0..priority).map(|_| r.i64()).collect::<Result<_>>()?;
    let witness = read32(r, families)?;
    let layers = read32(r, families + 1)?;
    if layers.iter().map(|&p| u64::from(p)).sum::<u64>() != u64::from(breakpoints) {
        return Err(Error::NonCanonical("selection layer counts"));
    }
    let points = r.claim_records(u64::from(breakpoints), 12 + 8 * u64::from(priority))?;
    let mut times = Vec::with_capacity(points);
    let mut values = Vec::with_capacity(points * (priority as usize + 1));
    for _ in 0..points {
        times.push(r.u32()?);
        for _ in 0..=priority {
            values.push(r.i64()?);
        }
    }
    Ok(Certificate {
        source_id: *h.source_identity(),
        version,
        priority,
        families,
        budget,
        divisor,
        top,
        load,
        breakpoints,
        reserved,
        score,
        witness,
        layers,
        times,
        values,
    })
}

fn inspect(
    h: &Header,
    limits: DecodeLimits,
    r: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    let c = decode(h, limits, r)?;
    j.begin_object()?;
    for (name, value) in [("budget", c.budget), ("divisor", c.divisor), ("top", c.top)] {
        j.field(name)?;
        j.u32(value)?;
    }
    j.field("load")?;
    j.u64(c.load)?;
    for (name, words) in [("score", &c.score), ("values", &c.values)] {
        j.field(name)?;
        j.begin_array()?;
        words.iter().try_for_each(|&v| j.i64(v))?;
        j.end_array()?;
    }
    for (name, words) in [
        ("witness", &c.witness),
        ("layers", &c.layers),
        ("times", &c.times),
    ] {
        j.field(name)?;
        crate::dense_fields::json32(j, words)?;
    }
    j.end_object()
}

pub const DECODERS: &[DecoderRegistration<'static>] = &[DecoderRegistration {
    format_id: FORMAT,
    decode: inspect,
    source_decoder: None,
}];

/// Decode one artifact whose source identity is `expected`.
pub fn from_bytes(bytes: &[u8], expected: &[u8; 32]) -> Result<Certificate> {
    ergodis_certificate_codec::DenseReader::new(bytes).decode_payload(
        FORMAT,
        DecodeLimits {
            input_bytes: MAX_BYTES + 128,
            records: MAX_BYTES / 4,
            nesting: 16,
            json_bytes: 64 * 1024 * 1024,
        },
        Some(expected),
        decode,
    )
}
