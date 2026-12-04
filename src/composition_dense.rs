//! Request-bound composition results, matrix witnesses and work counts.
//! Framing grants inspection authority only; feasible replay is separate.
use crate::composition::{add_into, multiply_into};
use crate::composition_io::{
    check_bounded, compose, parse_bounded, ComposeInput, ComposeOutput, FieldSelection, MatrixSpec,
    MAX_BLOCKS, MAX_MATRIX_ENTRIES,
};
use crate::{dense_fields::count, CompositionTable, FiniteField, Gf4};
use ergodis_certificate_codec::{
    write_dense, DecodeLimits, DecoderRegistration, DensePayload, DenseReader, Error, Header,
    JsonWriter, PayloadReader, PayloadWriter, Result,
};
use sha2::{Digest, Sha256};
use std::io::Write;

pub const FORMAT: &str = "composition-result.le.v1";
pub const BROWSER_LIMITS: DecodeLimits = DecodeLimits {
    input_bytes: 2 << 20,
    records: 2 << 20,
    nesting: 16,
    json_bytes: 16 << 20,
};
fn bad() -> Error {
    Error::NonCanonical("composition result")
}
fn identity(document: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"composition-result-source-v1");
    hash.update((document.len() as u32).to_le_bytes());
    hash.update(document.as_bytes());
    hash.finalize().into()
}

/// One bounded document and its exact-byte binding, prepared before a clock.
/// Execution consumes the input once; inspection retains the binding.
pub struct PreparedComposition {
    input: Option<ComposeInput>,
    identity: [u8; 32],
}
impl PreparedComposition {
    pub fn new(document: &str) -> std::result::Result<Self, String> {
        let input = parse_bounded(document)?;
        check_bounded(&input)?;
        Ok(Self {
            input: Some(input),
            identity: identity(document),
        })
    }
    pub fn source_identity(&self) -> &[u8; 32] {
        &self.identity
    }
    /// Execute the unchanged serial solver and finish common-codec output.
    /// No JSON conversion, hashing or independent replay occurs here.
    pub fn solve_dense(&mut self) -> std::result::Result<Vec<u8>, String> {
        let input = self
            .input
            .take()
            .ok_or_else(|| "composition request already consumed".to_string())?;
        let output = compose(input, false).map_err(|error| format!("{error:#}"))?;
        let mut bytes = Vec::new();
        write_dense(
            &mut bytes,
            &ResultPayload {
                identity: self.identity,
                output: &output,
            },
        )
        .map_err(|error| error.to_string())?;
        Ok(bytes)
    }
    /// Legacy-compatible result JSON, read from bytes after clock stop.
    pub fn result_json(&self, bytes: &[u8]) -> Result<String> {
        let output = decode_result(bytes, BROWSER_LIMITS, Some(&self.identity))?;
        Ok(serde_json::to_string(&output)?)
    }
}

fn cells(matrix: &MatrixSpec) -> Result<u32> {
    let Some(cells) = matrix.rows.checked_mul(matrix.cols) else {
        return Err(Error::Overflow);
    };
    if cells == 0 || matrix.data.len() != cells {
        return Err(bad());
    }
    count(cells, MAX_MATRIX_ENTRIES)
}
fn shape(output: &ComposeOutput) -> Result<()> {
    count(output.local_labels.len(), MAX_BLOCKS)?;
    if output.feasible != output.cost.is_some()
        || output.feasible == output.local_labels.is_empty()
        || output.compiled_labels == 0
        || output.compiled_labels > u32::MAX as usize
        || output.transitions_examined == 0
    {
        return Err(bad());
    }
    for matrix in &output.local_labels {
        cells(matrix)?;
    }
    Ok(())
}
struct ResultPayload<'a> {
    identity: [u8; 32],
    output: &'a ComposeOutput,
}
impl DensePayload for ResultPayload<'_> {
    fn format_id(&self) -> &str {
        FORMAT
    }
    fn source_identity(&self) -> [u8; 32] {
        self.identity
    }
    fn encoded_len(&self) -> Result<u64> {
        shape(self.output)?;
        let mut size = 32u64;
        for matrix in &self.output.local_labels {
            let Some(next) = size.checked_add(12 + matrix.data.len() as u64) else {
                return Err(Error::Overflow);
            };
            size = next;
        }
        Ok(size)
    }
    fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> Result<()> {
        let o = self.output;
        w.u32(1)?;
        w.u32(u32::from(o.feasible))?;
        w.u32(o.cost.unwrap_or(0))?;
        w.u32(o.local_labels.len() as u32)?;
        w.u64(o.compiled_labels as u64)?;
        w.u64(o.transitions_examined)?;
        for matrix in &o.local_labels {
            w.u32(matrix.rows as u32)?;
            w.u32(matrix.cols as u32)?;
            w.u32(matrix.data.len() as u32)?;
            w.bytes(&matrix.data)?;
        }
        Ok(())
    }
}
fn parse(_: &Header, _: DecodeLimits, r: &mut PayloadReader<'_>) -> Result<ComposeOutput> {
    if r.u32()? != 1 {
        return Err(bad());
    }
    let feasible = r.u32()?;
    let cost = r.u32()?;
    let labels = r.u32()?;
    let compiled = r.u64()?;
    let transitions_examined = r.u64()?;
    if feasible > 1
        || (feasible == 0 && cost != 0)
        || labels > MAX_BLOCKS as u32
        || compiled > u32::MAX as u64
    {
        return Err(bad());
    }
    r.claim_records(u64::from(labels), 12)?;
    let mut local_labels = Vec::with_capacity(labels as usize);
    for _ in 0..labels {
        let rows = r.u32()? as usize;
        let cols = r.u32()? as usize;
        let bytes = r.u32()?;
        if bytes == 0
            || bytes > MAX_MATRIX_ENTRIES as u32
            || rows.checked_mul(cols) != Some(bytes as usize)
        {
            return Err(bad());
        }
        r.claim_records(u64::from(bytes), 1)?;
        let mut data = vec![0; bytes as usize];
        r.bytes(&mut data)?;
        local_labels.push(MatrixSpec { rows, cols, data });
    }
    let o = ComposeOutput {
        feasible: feasible == 1,
        cost: (feasible == 1).then_some(cost),
        local_labels,
        compiled_labels: compiled as usize,
        transitions_examined,
    };
    shape(&o)?;
    Ok(o)
}
pub fn decode_result(
    bytes: &[u8],
    limits: DecodeLimits,
    expected: Option<&[u8; 32]>,
) -> Result<ComposeOutput> {
    DenseReader::new(bytes).decode_payload(FORMAT, limits, expected, parse)
}

/// Replay a feasible witness against the original exact document. Cost,
/// target feasibility and compiled-label count are checked. The count uses
/// the existing table compiler; optimality and transition work are not proved.
/// A negative result has no standalone impossibility witness and refuses.
pub fn replay_bytes(bytes: &[u8], document: &str, limits: DecodeLimits) -> Result<()> {
    let input = parse_bounded(document).map_err(|_| bad())?;
    check_bounded(&input).map_err(|_| bad())?;
    let o = decode_result(bytes, limits, Some(&identity(document)))?;
    if !o.feasible {
        return Err(Error::Refused(
            "negative composition result has no standalone witness",
        ));
    }
    match input.field_selection().map_err(|_| bad())? {
        FieldSelection::Prime(order) => {
            crate::with_prime_field!(order, |F| replay::<F>(input, o), else Err(bad()))
        }
        FieldSelection::Gf4 => replay::<Gf4>(input, o),
    }
}
fn replay<F: FiniteField>(input: ComposeInput, output: ComposeOutput) -> Result<()> {
    let rows = input.inner.rows;
    let cols = input.inner.cols;
    let inner = input.inner.into_table_field::<F>().map_err(|_| bad())?;
    let target_inner = match (input.target_inner, input.target_block) {
        (None, None) => None,
        (Some(table), Some(index)) if index < input.outer_blocks.len() => {
            Some((table.into_table_field::<F>().map_err(|_| bad())?, index))
        }
        _ => return Err(bad()),
    };
    let blocks = input
        .outer_blocks
        .into_iter()
        .map(MatrixSpec::into_matrix_field::<F>)
        .collect::<anyhow::Result<Vec<_>>>()
        .map_err(|_| bad())?;
    let target = input.target.into_matrix_field::<F>().map_err(|_| bad())?;
    let labels = output
        .local_labels
        .into_iter()
        .map(MatrixSpec::into_matrix_field::<F>)
        .collect::<anyhow::Result<Vec<_>>>()
        .map_err(|_| bad())?;
    if labels.len() != blocks.len() || labels.iter().any(|m| m.rows() != rows || m.cols() != cols) {
        return Err(bad());
    }
    let compiled = match &target_inner {
        Some((table, index)) => {
            CompositionTable::compose_with_target_field::<F>(&blocks, &inner, table, *index)
        }
        None => CompositionTable::compose_field::<F>(&blocks, &inner),
    }
    .map_err(|_| bad())?;
    if output.compiled_labels != compiled.len() {
        return Err(bad());
    }
    drop(compiled);
    let mut sum = vec![0u8; target.as_slice().len()];
    let mut product = vec![0u8; sum.len()];
    let mut next = vec![0u8; sum.len()];
    let mut tables = vec![&inner; blocks.len()];
    if let Some((table, index)) = &target_inner {
        tables[*index] = table;
    }
    let mut cost = 0u32;
    #[cfg(test)]
    let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    for ((block, label), table) in blocks.iter().zip(&labels).zip(&tables) {
        let Some(local) = table.cost(label) else {
            return Err(bad());
        };
        let Some(total) = cost.checked_add(local) else {
            return Err(Error::Overflow);
        };
        cost = total;
        multiply_into::<F>(block, label.as_slice(), cols, &mut product);
        add_into::<F>(&sum, &product, &mut next);
        std::mem::swap(&mut sum, &mut next);
    }
    if Some(cost) != output.cost || sum != target.as_slice() {
        return Err(bad());
    }
    Ok(())
}
fn decode(
    h: &Header,
    l: DecodeLimits,
    r: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    let output = parse(h, l, r)?;
    j.begin_object()?;
    j.field("feasible")?;
    j.bool(output.feasible)?;
    j.field("cost")?;
    if let Some(cost) = output.cost {
        j.u32(cost)?;
    } else {
        j.null()?;
    }
    j.field("local_labels")?;
    j.begin_array()?;
    for matrix in &output.local_labels {
        j.begin_object()?;
        j.field("rows")?;
        j.u32(matrix.rows as u32)?;
        j.field("cols")?;
        j.u32(matrix.cols as u32)?;
        j.field("data")?;
        j.begin_array()?;
        for &v in &matrix.data {
            j.u32(u32::from(v))?;
        }
        j.end_array()?;
        j.end_object()?;
    }
    j.end_array()?;
    j.field("compiled_labels")?;
    j.u64(output.compiled_labels as u64)?;
    j.field("transitions_examined")?;
    j.u64(output.transitions_examined)?;
    j.end_object()
}
pub const DECODERS: [DecoderRegistration<'static>; 1] = [DecoderRegistration {
    format_id: FORMAT,
    decode,
    source_decoder: None,
}];

#[cfg(test)]
mod tests;
