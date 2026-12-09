//! Fully reduced binary equations with optional source-row sums.
use super::*;

mod packed;
pub use packed::{reduce_affine_rows, AffineReduction, AffineReductionMode};

/// Deterministic algebra work, excluding preparation and output conversion.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ReductionWork {
    pub scan_words: u64,
    pub row_additions: u64,
    pub coefficient_word_updates: u64,
    pub provenance_word_updates: u64,
    pub backsub_scans: u64,
    pub backsub_words: u64,
}

enum Basis {
    Decision(PackedBinaryReducer<0, false>),
    Labelled(PackedBinaryReducer<0, true>),
}

/// Read-only reduced form. Column indices are zero based in `columns()` order;
/// the augmented right-hand-side bit is at `columns().len()`.
pub struct ParityReduction {
    columns: Box<[u32]>,
    basis: Basis,
    work: ReductionWork,
}

impl ParityReduction {
    /// Original variable IDs in packed column order.
    pub fn columns(&self) -> &[u32] {
        &self.columns
    }
    /// Deterministic work accumulated during insertion and full reduction.
    pub fn work(&self) -> ReductionWork {
        self.work
    }
    /// Packed coefficients for a zero-based pivot column, or no pivot row.
    pub fn row(&self, pivot: usize) -> Option<&[u64]> {
        if pivot > self.columns.len() {
            return None;
        }
        match &self.basis {
            Basis::Decision(basis) => basis.coefficients(pivot),
            Basis::Labelled(basis) => basis.coefficients(pivot),
        }
    }
    /// Packed original-row indices for a pivot when labels were requested.
    pub fn source_rows(&self, pivot: usize) -> Option<&[u64]> {
        if pivot > self.columns.len() {
            return None;
        }
        match &self.basis {
            Basis::Decision(_) => None,
            Basis::Labelled(basis) => basis.labels(pivot),
        }
    }
    /// Whether the augmented column is a pivot, proving inconsistency.
    pub fn contradiction(&self) -> bool {
        self.row(self.columns.len()).is_some()
    }
    /// Complete preset free variables in packed column order. Pivot values
    /// are overwritten. An inconsistent system has no completion.
    pub fn complete_assignment(&self, assignment: &mut [u64]) -> Result<(), StructuredSatError> {
        let n = self.columns.len();
        if self.contradiction()
            || assignment.len() != n.div_ceil(64)
            || (!n.is_multiple_of(64) && assignment.last().is_some_and(|v| v >> (n % 64) != 0))
        {
            return Err(StructuredSatError::Certificate);
        }
        match &self.basis {
            Basis::Decision(basis) => basis.complete_assignment(n, assignment),
            Basis::Labelled(basis) => basis.complete_assignment(n, assignment),
        }
        Ok(())
    }
}

/// Insert rows in reverse order and fully reduce them in the supplied column
/// permutation. Labels, when requested, cite indices of the original rows.
/// Workspace capacity is checked before constructing the packed basis.
pub fn reduce_parity_rows(
    rows: &[ParityRow],
    columns: &[u32],
    labels: bool,
    limits: ParityLimits,
) -> Result<ParityReduction, StructuredSatError> {
    let n = columns.len();
    if n >= usize::from(u16::MAX) || rows.len() > usize::from(u16::MAX) {
        return Err(StructuredSatError::Capacity);
    }
    check_elimination_workspace(
        n,
        rows.len(),
        if labels { rows.len().div_ceil(64) } else { 0 },
        std::mem::size_of_val(rows) + (n + 1) * 4,
        limits.workspace_bytes,
        false,
    )?;
    let mut mapping = vec![0; n + 1];
    for (column, &variable) in columns.iter().enumerate() {
        if variable == 0 || variable as usize > n || mapping[variable as usize] != 0 {
            return Err(StructuredSatError::Certificate);
        }
        mapping[variable as usize] = column as u32 + 1;
    }
    let mut mapped = rows.to_vec();
    for row in &mut mapped {
        let width = usize::from(row.width);
        if width > 8
            || row.rhs > 1
            || row.support[width..].iter().any(|&v| v != 0)
            || row.support[..width]
                .iter()
                .any(|&v| v == 0 || v as usize > n)
            || row.support[..width].windows(2).any(|p| p[0] >= p[1])
        {
            return Err(StructuredSatError::Certificate);
        }
        for variable in &mut row.support[..width] {
            *variable = mapping[*variable as usize];
        }
        row.support[..width].sort_unstable();
    }
    let (basis, work) = if labels {
        let (basis, work) = factor::<true>(&mapped, n)?;
        (Basis::Labelled(basis), work)
    } else {
        let (basis, work) = factor::<false>(&mapped, n)?;
        (Basis::Decision(basis), work)
    };
    Ok(ParityReduction {
        columns: columns.into(),
        basis,
        work,
    })
}

fn factor<const LABELS: bool>(
    rows: &[ParityRow],
    n: usize,
) -> Result<(PackedBinaryReducer<0, LABELS>, ReductionWork), StructuredSatError> {
    let label_words = if LABELS { rows.len().div_ceil(64) } else { 0 };
    let mut basis =
        PackedBinaryReducer::<0, LABELS>::new(n + 1, rows.len().min(n + 1), label_words)
            .map_err(|_| StructuredSatError::Capacity)?;
    let mut label = vec![0; label_words];
    insert_rows::<LABELS>(rows, n, &mut basis, &mut label)?;
    // Pivot-word advances telescope across a row's successive scans. A
    // dependent row scans the remaining stride once, without a final pivot.
    let scan_words = basis.row_additions
        + ((rows.len() - basis.rank()) * (n + 1).div_ceil(64)) as u64
        + (0..=n)
            .filter(|&pivot| basis.pivot_to_row_for_column(pivot).is_some())
            .map(|pivot| (pivot / 64 + 1) as u64)
            .sum::<u64>();
    let [scans, words, provenance] = basis.fully_reduce(n);
    let work = ReductionWork {
        scan_words,
        row_additions: basis.row_additions,
        coefficient_word_updates: basis.coefficient_word_updates,
        provenance_word_updates: basis.provenance_word_updates + provenance,
        backsub_scans: scans,
        backsub_words: words,
    };
    Ok((basis, work))
}

#[cfg(test)]
mod tests;

// One row-packing source for the reverse insertion schedule.
macro_rules! insert_rows {
    ($rows:expr, $n:expr, $basis:expr, $label:expr, $labels:expr) => {{
        // Keep short label resets as fixed-width stores instead of memset.
        let zero_block = std::hint::black_box([0_u64; 4]);
        for i in (0..$rows.len()).rev() {
            let row = &$rows[i];
            let source = $basis.insertion_row();
            if $labels {
                let (blocks, tail) = $label.as_chunks_mut::<4>();
                blocks.fill(zero_block);
                for (word, zero) in tail.iter_mut().zip(zero_block) {
                    *word = zero;
                }
                $label[i / 64] = 1 << (i % 64);
            }
            for &variable in &row.support[..usize::from(row.width)] {
                let bit = variable as usize - 1;
                source[bit / 64] |= 1 << (bit % 64);
            }
            source[$n / 64] |= u64::from(row.rhs) << ($n % 64);
            let inserted = multiversion::target::match_target! {
                "x86_64+avx512f" => {
                    // SAFETY: the dispatcher admits this clone only with AVX-512F.
                    unsafe { $basis.insert_prepared_simd::<true, 8, false>($label, 0, 0) }
                },
                "x86_64+avx2" => {
                    // SAFETY: the dispatcher admits this clone only with AVX2.
                    unsafe { $basis.insert_prepared_simd::<true, 4, false>($label, 0, 0) }
                },
                _ => $basis.insert_prepared::<true, false>($label, 0, 0),
            };
            inserted.map_err(|_| StructuredSatError::Capacity)?;
        }
    }};
}

#[multiversion::multiversion(
    targets(
        "x86_64+avx+avx2+avx512f+avx512bw+avx512vl+avx512vpopcntdq+bmi1+bmi2+lzcnt+popcnt",
        "x86_64+avx+avx2+bmi1+bmi2+lzcnt+popcnt"
    ),
    dispatcher = "direct"
)]
fn insert_rows<const LABELS: bool>(
    rows: &[ParityRow],
    n: usize,
    basis: &mut PackedBinaryReducer<0, LABELS>,
    label: &mut [u64],
) -> Result<(), StructuredSatError> {
    insert_rows!(rows, n, basis, label, LABELS);
    Ok(())
}
