//! Shared cold JSON schema and execution boundary for labelled composition.
//! Serialization and field dispatch stay outside typed composition kernels.

use crate::{CompositionTable, CostTable, FiniteField, Gf4, Matrix};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

pub const MAX_MATRIX_ENTRIES: usize = 4_096;
pub const MAX_INNER_ENTRIES: usize = 4_096;
pub const MAX_BLOCKS: usize = 256;
pub const MAX_JSON_BYTES: usize = 1 << 20;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MatrixSpec {
    pub rows: usize,
    pub cols: usize,
    pub data: Vec<u8>,
}

impl MatrixSpec {
    pub fn into_matrix_field<F: FiniteField>(self) -> Result<Matrix> {
        Matrix::new_field::<F>(self.rows, self.cols, self.data)
            .context("invalid reduced matrix in input")
    }

    pub fn from_matrix(matrix: &Matrix) -> Self {
        Self {
            rows: matrix.rows(),
            cols: matrix.cols(),
            data: matrix.as_slice().to_vec(),
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CostEntrySpec {
    pub label: MatrixSpec,
    pub cost: u32,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CostTableSpec {
    pub rows: usize,
    pub cols: usize,
    pub entries: Vec<CostEntrySpec>,
}

impl CostTableSpec {
    pub fn into_table_field<F: FiniteField>(self) -> Result<CostTable> {
        let entries = self
            .entries
            .into_iter()
            .map(|entry| Ok((entry.label.into_matrix_field::<F>()?, entry.cost)))
            .collect::<Result<Vec<_>>>()?;
        CostTable::from_entries_field::<F>(self.rows, self.cols, entries)
            .context("failed to compile inner cost table")
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ComposeInput {
    #[serde(default)]
    pub prime: Option<u8>,
    #[serde(default)]
    pub field: Option<FieldSpec>,
    pub inner: CostTableSpec,
    pub target_inner: Option<CostTableSpec>,
    pub target_block: Option<usize>,
    pub outer_blocks: Vec<MatrixSpec>,
    pub target: MatrixSpec,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum FieldSpec {
    Prime { order: u8 },
    BinaryExtension { degree: u8, modulus: Vec<u8> },
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum FieldSelection {
    Prime(u8),
    Gf4,
}

impl ComposeInput {
    pub(crate) fn field_selection(&self) -> Result<FieldSelection> {
        match (&self.prime, &self.field) {
            (Some(_), Some(_)) => bail!("declare either 'prime' or 'field', not both"),
            (None, None) => bail!("missing field declaration: supply 'prime' or 'field'"),
            (Some(order), None) => Ok(FieldSelection::Prime(*order)),
            (None, Some(FieldSpec::Prime { order })) => Ok(FieldSelection::Prime(*order)),
            (
                None,
                Some(FieldSpec::BinaryExtension {
                    degree: 2,
                    modulus,
                }),
            ) if modulus.as_slice() == [1, 1, 1] => Ok(FieldSelection::Gf4),
            (None, Some(FieldSpec::BinaryExtension { degree, modulus })) => bail!(
                "unsupported binary extension GF(2^{degree}) with modulus {modulus:?}; supported extension is GF(4) with modulus [1, 1, 1]"
            ),
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ComposeOutput {
    pub feasible: bool,
    pub cost: Option<u32>,
    pub local_labels: Vec<MatrixSpec>,
    pub compiled_labels: usize,
    pub transitions_examined: u64,
}

/// Read the bounded browser document before mathematical execution.
pub fn parse_bounded(input: &str) -> std::result::Result<ComposeInput, String> {
    if input.len() > MAX_JSON_BYTES {
        return Err(format!("request exceeds {MAX_JSON_BYTES} bytes"));
    }
    serde_json::from_str(input).map_err(|error| error.to_string())
}

fn check_matrix_size(rows: usize, cols: usize) -> Result<(), String> {
    let count = rows.checked_mul(cols).ok_or("matrix dimensions overflow")?;
    if count == 0 || count > MAX_MATRIX_ENTRIES {
        return Err(format!(
            "matrix entry count must be between 1 and {MAX_MATRIX_ENTRIES}"
        ));
    }
    Ok(())
}

fn check_table(table: &CostTableSpec) -> Result<(), String> {
    check_matrix_size(table.rows, table.cols)?;
    if table.entries.is_empty() || table.entries.len() > MAX_INNER_ENTRIES {
        return Err(format!(
            "inner table must contain between 1 and {MAX_INNER_ENTRIES} entries"
        ));
    }
    for entry in &table.entries {
        check_matrix_size(entry.label.rows, entry.label.cols)?;
    }
    Ok(())
}

pub fn check_bounded(request: &ComposeInput) -> std::result::Result<(), String> {
    check_table(&request.inner)?;
    if let Some(table) = &request.target_inner {
        check_table(table)?;
    }
    if request.outer_blocks.is_empty() || request.outer_blocks.len() > MAX_BLOCKS {
        return Err(format!(
            "outer block count must be between 1 and {MAX_BLOCKS}"
        ));
    }
    for block in &request.outer_blocks {
        check_matrix_size(block.rows, block.cols)?;
    }
    let output_rows = request.outer_blocks[0].rows;
    check_matrix_size(output_rows, request.inner.cols)?;
    if request.target.rows != output_rows || request.target.cols != request.inner.cols {
        return Err("target shape does not match composition output".into());
    }
    if request
        .outer_blocks
        .iter()
        .any(|block| block.rows != output_rows || block.cols != request.inner.rows)
    {
        return Err("outer block shape does not match composition geometry".into());
    }
    check_matrix_size(request.target.rows, request.target.cols)?;
    Ok(())
}

fn compose_for_field<F: FiniteField>(input: ComposeInput, parallel: bool) -> Result<ComposeOutput> {
    if input.target_inner.is_some() != input.target_block.is_some() {
        bail!("supply both target_inner and target_block, or neither");
    }
    let inner = input.inner.into_table_field::<F>()?;
    let target_inner = input
        .target_inner
        .map(CostTableSpec::into_table_field::<F>)
        .transpose()?;
    let outer_blocks = input
        .outer_blocks
        .into_iter()
        .map(MatrixSpec::into_matrix_field::<F>)
        .collect::<Result<Vec<_>>>()?;
    let target = input.target.into_matrix_field::<F>()?;
    let compiled = if parallel {
        #[cfg(feature = "parallel")]
        {
            match (&target_inner, input.target_block) {
                (Some(table), Some(block)) => {
                    CompositionTable::compose_with_target_parallel_field::<F>(
                        &outer_blocks,
                        &inner,
                        table,
                        block,
                    )
                }
                _ => CompositionTable::compose_parallel_field::<F>(&outer_blocks, &inner),
            }
        }
        #[cfg(not(feature = "parallel"))]
        {
            bail!("parallel execution requires building ergodis with --features parallel")
        }
    } else {
        match (&target_inner, input.target_block) {
            (Some(table), Some(block)) => CompositionTable::compose_with_target_field::<F>(
                &outer_blocks,
                &inner,
                table,
                block,
            ),
            _ => CompositionTable::compose_field::<F>(&outer_blocks, &inner),
        }
    }
    .context("failed to compose recovery costs")?;
    let answer = compiled
        .answer_field::<F>(&target)
        .context("failed to reconstruct composition witness")?;
    let (feasible, cost, local_labels) = match answer {
        Some(answer) => (
            true,
            Some(answer.cost),
            answer
                .local_labels
                .iter()
                .map(MatrixSpec::from_matrix)
                .collect(),
        ),
        None => (false, None, Vec::new()),
    };
    Ok(ComposeOutput {
        feasible,
        cost,
        local_labels,
        compiled_labels: compiled.len(),
        transitions_examined: compiled.transitions(),
    })
}

pub fn compose(input: ComposeInput, parallel: bool) -> Result<ComposeOutput> {
    match input.field_selection()? {
        FieldSelection::Prime(order) => crate::with_prime_field!(order,
            |F| compose_for_field::<F>(input, parallel),
            else Err(anyhow::anyhow!("unsupported prime {order}; expected a prime from 2 through 251"))),
        FieldSelection::Gf4 => compose_for_field::<Gf4>(input, parallel),
    }
}
