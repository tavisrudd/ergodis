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
    /// Refuse data of the wrong length, or a number that is not below `order`,
    /// the order of the field. `name` is the matrix's place in the document.
    pub fn check(&self, name: &str, order: u8) -> Result<()> {
        let Self { rows, cols, data } = self;
        let needed = *rows as u128 * *cols as u128;
        if data.len() as u128 != needed {
            let numbers = counted(needed, "number", "numbers");
            bail!(
                "{name} is {rows} by {cols}, so its data needs {numbers}, not {}",
                data.len()
            );
        }
        if let Some(at) = data.iter().position(|&number| number >= order) {
            bail!(
                "{name}.data[{at}] is {}, but a number of this field must be below {order}",
                data[at]
            );
        }
        Ok(())
    }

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

/// `count` and the word for it.
pub fn counted(count: u128, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

impl CostTableSpec {
    fn check(&self, name: &str, order: u8) -> Result<()> {
        if self.entries.is_empty() {
            bail!(
                "{name}.entries is an empty list, but a table needs the cost of at least one label"
            );
        }
        for (index, CostEntrySpec { label, .. }) in self.entries.iter().enumerate() {
            let place = format!("{name}.entries[{index}].label");
            if (label.rows, label.cols) != (self.rows, self.cols) {
                bail!(
                    "{place} is {} by {}, but {name} is {} by {}",
                    label.rows,
                    label.cols,
                    self.rows,
                    self.cols
                );
            }
            label.check(&place, order)?;
        }
        Ok(())
    }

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
    /// Refuse shapes that do not fit together. A block times a label adds up
    /// to the target, so a block has a column for each row of a label.
    fn check_shapes(&self) -> Result<()> {
        let inner = &self.inner;
        if let Some(table) = &self.target_inner {
            if (table.rows, table.cols) != (inner.rows, inner.cols) {
                bail!(
                    "target_inner is {} by {}, but inner is {} by {}",
                    table.rows,
                    table.cols,
                    inner.rows,
                    inner.cols
                );
            }
        }
        let Some(first) = self.outer_blocks.first() else {
            bail!("outer_blocks is an empty list, but at least one block is needed");
        };
        for (index, block) in self.outer_blocks.iter().enumerate() {
            if block.cols != inner.rows {
                bail!(
                    "outer_blocks[{index}] has {}, but inner has {}; a block needs one column for each row of a label",
                    counted(block.cols as u128, "column", "columns"),
                    counted(inner.rows as u128, "row", "rows")
                );
            }
            if block.rows != first.rows {
                bail!(
                    "outer_blocks[{index}] has {}, but outer_blocks[0] has {}",
                    counted(block.rows as u128, "row", "rows"),
                    first.rows
                );
            }
        }
        if let Some(block) = self
            .target_block
            .filter(|&block| block >= self.outer_blocks.len())
        {
            bail!(
                "target_block is {block}, but there {} {}, counted from 0",
                if self.outer_blocks.len() == 1 {
                    "is"
                } else {
                    "are"
                },
                counted(
                    self.outer_blocks.len() as u128,
                    "outer block",
                    "outer blocks"
                )
            );
        }
        if (self.target.rows, self.target.cols) != (first.rows, inner.cols) {
            bail!(
                "target is {} by {}, but it must be {} by {}: the rows of an outer block by the columns of inner",
                self.target.rows, self.target.cols, first.rows, inner.cols
            );
        }
        Ok(())
    }

    /// Refuse tables and matrices whose contents do not fit their shapes or
    /// the field of `order` elements.
    fn check_contents(&self, order: u8) -> Result<()> {
        self.inner.check("inner", order)?;
        if let Some(table) = &self.target_inner {
            table.check("target_inner", order)?;
        }
        for (index, block) in self.outer_blocks.iter().enumerate() {
            block.check(&format!("outer_blocks[{index}]"), order)?;
        }
        self.target.check("target", order)
    }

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
    request.check_shapes().map_err(|error| error.to_string())?;
    check_matrix_size(request.target.rows, request.target.cols)?;
    Ok(())
}

fn compose_for_field<F: FiniteField>(input: ComposeInput, parallel: bool) -> Result<ComposeOutput> {
    if input.target_inner.is_some() != input.target_block.is_some() {
        bail!("supply both target_inner and target_block, or neither");
    }
    input.check_shapes()?;
    input.check_contents(F::ORDER)?;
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
