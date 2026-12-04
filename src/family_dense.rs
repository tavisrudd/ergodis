//! Canonical bounded framing of complete Boolean support-family evidence.
use crate::dense_fields::{count, read32, write32};
use ergodis_certificate_codec::{
    DecodeLimits, DensePayload, Error, Header, PayloadReader, PayloadWriter, Result,
};
use ergodis_contract::family::{self, Certificate, Node};
use std::io::Write;
pub const FORMAT: &str = "boolean-support-families.le.v1";
pub const MAX_BYTES: u64 = 24 * 1024 * 1024;
const MEMBER: u32 = 1 << 31;

/// Cold adapter; framing and decoding never confer checking authority.
pub struct Payload<'a>(pub &'a Certificate);
impl DensePayload for Payload<'_> {
    fn format_id(&self) -> &str {
        FORMAT
    }
    fn source_identity(&self) -> [u8; 32] {
        self.0.source_id
    }
    fn encoded_len(&self) -> Result<u64> {
        count(self.0.nodes.len(), family::MAX_NODES)?;
        count(self.0.ids.len(), family::MAX_IDS)?;
        if self.0.schema != family::SCHEMA || self.0.members.len() > self.0.nodes.len() {
            return Err(Error::NonCanonical("support family schema"));
        }
        let bytes = 8 + self.0.nodes.len() as u64 * 32 + self.0.ids.len() as u64 * 4;
        if bytes > MAX_BYTES {
            return Err(Error::Limit("support family evidence"));
        }
        Ok(bytes)
    }
    fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> Result<()> {
        let mut membership = vec![false; self.0.nodes.len()];
        for &r in &self.0.members {
            let at = r
                .checked_sub(1)
                .ok_or(Error::NonCanonical("support member"))? as usize;
            let flag = membership
                .get_mut(at)
                .ok_or(Error::NonCanonical("support member"))?;
            if *flag {
                return Err(Error::NonCanonical("duplicate support member"));
            }
            *flag = true;
        }
        w.u32(self.0.nodes.len() as u32)?;
        w.u32(self.0.ids.len() as u32)?;
        // Eight columns: head, rule, four premises, start, length/member flag.
        for column in 0..8 {
            for (i, node) in self.0.nodes.iter().enumerate() {
                let value = match column {
                    0 => node.head,
                    1 => node.rule,
                    2..=5 => node.premises[column - 2],
                    6 => node.start,
                    _ => {
                        if node.length > 8 {
                            return Err(Error::NonCanonical("support width"));
                        }
                        node.length | if membership[i] { MEMBER } else { 0 }
                    }
                };
                w.u32(value)?;
            }
        }
        write32(w, &self.0.ids)
    }
}

pub fn decode(h: &Header, _limits: DecodeLimits, r: &mut PayloadReader<'_>) -> Result<Certificate> {
    if r.remaining() > MAX_BYTES {
        return Err(Error::Limit("support family evidence"));
    }
    let nodes = r.u32()?;
    let ids = r.u32()?;
    count(nodes as usize, family::MAX_NODES)?;
    count(ids as usize, family::MAX_IDS)?;
    r.claim_records(u64::from(nodes), 32)?;
    let mut certificate = Certificate {
        schema: family::SCHEMA.to_owned(),
        source_id: *h.source_identity(),
        nodes: vec![
            Node {
                head: 0,
                rule: 0,
                premises: [0; 4],
                start: 0,
                length: 0
            };
            nodes as usize
        ],
        ids: Vec::new(),
        members: Vec::with_capacity(nodes as usize),
    };
    for column in 0..8 {
        for (i, node) in certificate.nodes.iter_mut().enumerate() {
            let value = r.u32()?;
            match column {
                0 => node.head = value,
                1 => node.rule = value,
                2..=5 => node.premises[column - 2] = value,
                6 => node.start = value,
                _ => {
                    node.length = value & !MEMBER;
                    if node.length > 8 {
                        return Err(Error::NonCanonical("support width"));
                    }
                    if value & MEMBER != 0 {
                        certificate.members.push(i as u32 + 1);
                    }
                }
            }
        }
    }
    certificate.ids = read32(r, ids)?;
    for i in 0..nodes {
        certificate
            .support(i + 1)
            .map_err(|_| Error::NonCanonical("support range"))?;
    }
    let Certificate {
        nodes,
        ids,
        members,
        ..
    } = &mut certificate;
    members.sort_unstable_by(|&a, &b| {
        let a = &nodes[(a - 1) as usize];
        let b = &nodes[(b - 1) as usize];
        a.head.cmp(&b.head).then_with(|| {
            ids[a.start as usize..(a.start + a.length) as usize]
                .cmp(&ids[b.start as usize..(b.start + b.length) as usize])
        })
    });
    Ok(certificate)
}

/// Emit a single standard envelope. Text conversion stays outside this boundary.
pub fn to_bytes(certificate: &Certificate) -> Result<Vec<u8>> {
    let payload = Payload(certificate);
    let mut bytes = Vec::with_capacity(payload.encoded_len()? as usize + 128);
    ergodis_certificate_codec::write_dense(&mut bytes, &payload)?;
    Ok(bytes)
}
pub fn from_bytes(bytes: &[u8], expected: &[u8; 32]) -> Result<Certificate> {
    ergodis_certificate_codec::DenseReader::new(bytes).decode_payload(
        FORMAT,
        DecodeLimits {
            input_bytes: MAX_BYTES + 128,
            records: (family::MAX_NODES + family::MAX_IDS) as u64,
            nesting: 16,
            json_bytes: 64 * 1024 * 1024,
        },
        Some(expected),
        decode,
    )
}
