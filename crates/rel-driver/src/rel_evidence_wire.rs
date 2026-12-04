//! Bounded evidence envelope with unchanged metadata and raw proof payloads.
//!
//! This is a transfer layout, not a Rust memory image. Integers are little
//! endian; payloads need no alignment. Admission and proof checking remain
//! separate from decoding. The owned decoder copies payloads into the existing
//! artifact API; the envelope itself permits borrowed byte slices.

use crate::rel_stratified::EvidenceArtifact;

const MAGIC: &[u8; 8] = b"ERGEVD01";
const HEADER_BYTES: usize = 16;

#[derive(Debug, thiserror::Error)]
pub enum WireError {
    #[error("evidence envelope exceeds its byte limit")]
    Limit,
    #[error("evidence envelope has invalid structure or version")]
    Structure,
    #[error("evidence metadata: {0}")]
    Metadata(#[from] serde_json::Error),
}

fn reserve(bytes: &mut Vec<u8>, extra: usize, limit: usize) -> Result<(), WireError> {
    let length = bytes.len().checked_add(extra).ok_or(WireError::Limit)?;
    if length > limit {
        return Err(WireError::Limit);
    }
    bytes.try_reserve_exact(extra).map_err(|_| WireError::Limit)
}

/// Consume an artifact without cloning its source and certificate buffers.
/// The source-bound proof bytes and metadata retain their original meanings.
pub fn encode(mut artifact: EvidenceArtifact, limit: usize) -> Result<Vec<u8>, WireError> {
    let count = artifact
        .chain
        .layers
        .len()
        .checked_mul(3)
        .and_then(|n| n.checked_add(1))
        .ok_or(WireError::Limit)?;
    let mut payloads = Vec::new();
    payloads
        .try_reserve_exact(count)
        .map_err(|_| WireError::Limit)?;
    payloads.push(std::mem::take(&mut artifact.chain.source_bytes));
    for layer in &mut artifact.chain.layers {
        payloads.push(std::mem::take(&mut layer.prepared_source));
        payloads.push(std::mem::take(&mut layer.trace_certificate));
        payloads.push(std::mem::take(&mut layer.ranked_certificate));
    }
    let mut metadata = LimitedWriter {
        bytes: Vec::new(),
        limit,
    };
    serde_json::to_writer(&mut metadata, &artifact)?;
    let metadata = metadata.bytes;
    let table_bytes = count.checked_mul(8).ok_or(WireError::Limit)?;
    let mut total = HEADER_BYTES
        .checked_add(metadata.len())
        .and_then(|n| n.checked_add(table_bytes))
        .ok_or(WireError::Limit)?;
    for payload in &payloads {
        total = total.checked_add(payload.len()).ok_or(WireError::Limit)?;
    }
    let mut bytes = Vec::new();
    reserve(&mut bytes, total, limit)?;
    fill(&mut bytes, &metadata, &payloads, total);
    Ok(bytes)
}

fn fill(bytes: &mut Vec<u8>, metadata: &[u8], payloads: &[Vec<u8>], total: usize) {
    assert!(bytes.is_empty());
    assert!(bytes.capacity() >= total);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&(metadata.len() as u64).to_le_bytes());
    bytes.extend_from_slice(metadata);
    for payload in payloads {
        bytes.extend_from_slice(&(payload.len() as u64).to_le_bytes());
    }
    for payload in payloads {
        bytes.extend_from_slice(payload);
    }
    assert_eq!(bytes.len(), total);
}

struct LimitedWriter {
    bytes: Vec<u8>,
    limit: usize,
}

impl std::io::Write for LimitedWriter {
    fn write(&mut self, input: &[u8]) -> std::io::Result<usize> {
        let next = self
            .bytes
            .len()
            .checked_add(input.len())
            .filter(|length| *length <= self.limit)
            .ok_or_else(|| std::io::Error::other("evidence metadata exceeds byte limit"))?;
        self.bytes
            .try_reserve(input.len())
            .map_err(std::io::Error::other)?;
        self.bytes.extend_from_slice(input);
        assert_eq!(self.bytes.len(), next);
        Ok(input.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn length(bytes: &[u8], offset: usize) -> Result<usize, WireError> {
    let end = offset.checked_add(8).ok_or(WireError::Structure)?;
    let raw: [u8; 8] = bytes
        .get(offset..end)
        .ok_or(WireError::Structure)?
        .try_into()
        .map_err(|_| WireError::Structure)?;
    usize::try_from(u64::from_le_bytes(raw)).map_err(|_| WireError::Structure)
}

/// Decode either the legacy JSON artifact or the raw-payload envelope.
/// No decoded record gains authority until the independent verifier accepts it.
pub fn decode(bytes: &[u8], limit: usize) -> Result<EvidenceArtifact, WireError> {
    if bytes.len() > limit {
        return Err(WireError::Limit);
    }
    if !bytes.starts_with(MAGIC) {
        return Ok(serde_json::from_slice(bytes)?);
    }
    let metadata_end = HEADER_BYTES
        .checked_add(length(bytes, 8)?)
        .ok_or(WireError::Structure)?;
    let metadata = bytes
        .get(HEADER_BYTES..metadata_end)
        .ok_or(WireError::Structure)?;
    let mut artifact: EvidenceArtifact = serde_json::from_slice(metadata)?;
    if !artifact.chain.source_bytes.is_empty()
        || artifact.chain.layers.iter().any(|layer| {
            !layer.prepared_source.is_empty()
                || !layer.trace_certificate.is_empty()
                || !layer.ranked_certificate.is_empty()
        })
    {
        return Err(WireError::Structure);
    }
    let count = artifact
        .chain
        .layers
        .len()
        .checked_mul(3)
        .and_then(|n| n.checked_add(1))
        .ok_or(WireError::Structure)?;
    let payload_start = count
        .checked_mul(8)
        .and_then(|n| metadata_end.checked_add(n))
        .ok_or(WireError::Structure)?;
    let mut end = payload_start;
    for index in 0..count {
        end = end
            .checked_add(length(bytes, metadata_end + index * 8)?)
            .ok_or(WireError::Structure)?;
    }
    if end != bytes.len() {
        return Err(WireError::Structure);
    }
    let mut cursor = payload_start;
    let mut index = 0;
    let mut fill = |target: &mut Vec<u8>| -> Result<(), WireError> {
        let len = length(bytes, metadata_end + index * 8)?;
        let end = cursor.checked_add(len).ok_or(WireError::Structure)?;
        let payload = bytes.get(cursor..end).ok_or(WireError::Structure)?;
        target
            .try_reserve_exact(len)
            .map_err(|_| WireError::Limit)?;
        target.extend_from_slice(payload);
        cursor = end;
        index += 1;
        Ok(())
    };
    fill(&mut artifact.chain.source_bytes)?;
    for layer in &mut artifact.chain.layers {
        fill(&mut layer.prepared_source)?;
        fill(&mut layer.trace_certificate)?;
        fill(&mut layer.ranked_certificate)?;
    }
    assert_eq!(cursor, bytes.len());
    assert_eq!(index, count);
    Ok(artifact)
}

#[cfg(test)]
mod tests;
