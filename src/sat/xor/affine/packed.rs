//! Arbitrary-width affine input for the existing packed binary reducer.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AffineReductionMode {
    Echelon,
    Full,
}

/// Read-only equations and pivot columns in original insertion order.
pub struct AffineReduction {
    pub system: ParityReduction,
    pub pivots: Box<[u32]>,
}

/// Reduce flat packed rows in input order. Each row contains n coefficient
/// bits in `columns` order followed by its right-hand side; padding is zero.
/// Source labels refer to input row indices. Full reduction clears higher
/// coefficient pivots, preserving the affine contradiction convention.
pub fn reduce_affine_rows(
    rows: &[u64],
    columns: &[u32],
    labels: bool,
    mode: AffineReductionMode,
    limits: ParityLimits,
) -> Result<AffineReduction, StructuredSatError> {
    // Columns and rows are numbered in u32, with u32::MAX reserved.
    const MAX: u64 = u32::MAX as u64 - 1;
    let n = columns.len();
    within(Resource::Variables, n as u128, MAX)?;
    let stride = (n + 1).div_ceil(64);
    if !rows.len().is_multiple_of(stride) {
        return Err(StructuredSatError::Certificate);
    }
    let count = rows.len() / stride;
    within(Resource::References, count as u128, MAX)?;
    // A sum past usize exceeds any workspace budget.
    let extra = (n + 1)
        .checked_mul(32)
        .and_then(|bytes| bytes.checked_add(std::mem::size_of_val(rows)))
        .ok_or(Refusal::capacity(
            Resource::WorkspaceBytes,
            limits.workspace_bytes as u64,
        ))?;
    check_elimination_workspace(
        n,
        count,
        if labels { count.div_ceil(64) } else { 0 },
        extra,
        limits.workspace_bytes,
        false,
    )?;
    let mut seen = vec![false; n + 1];
    for &variable in columns {
        if variable == 0 || variable as usize > n || seen[variable as usize] {
            return Err(StructuredSatError::Certificate);
        }
        seen[variable as usize] = true;
    }
    let padding = (n + 1) % 64;
    if padding != 0
        && rows
            .chunks_exact(stride)
            .any(|r| r[stride - 1] >> padding != 0)
    {
        return Err(StructuredSatError::Certificate);
    }
    let (basis, work, pivots) = if labels {
        let (basis, work, pivots) = match mode {
            AffineReductionMode::Echelon => prepare::<true, false>(rows, columns)?,
            AffineReductionMode::Full => prepare::<true, true>(rows, columns)?,
        };
        (Basis::Labelled(basis), work, pivots)
    } else {
        let (basis, work, pivots) = match mode {
            AffineReductionMode::Echelon => prepare::<false, false>(rows, columns)?,
            AffineReductionMode::Full => prepare::<false, true>(rows, columns)?,
        };
        (Basis::Decision(basis), work, pivots)
    };
    Ok(AffineReduction {
        system: ParityReduction {
            columns: columns.into(),
            basis,
            work,
        },
        pivots,
    })
}

fn prepare<const LABELS: bool, const FULL: bool>(
    rows: &[u64],
    columns: &[u32],
) -> Result<(PackedBinaryReducer<0, LABELS>, ReductionWork, Box<[u32]>), StructuredSatError> {
    let n = columns.len();
    let count = rows.len() / (n + 1).div_ceil(64);
    let mut basis = PackedBinaryReducer::<0, LABELS>::new(
        n + 1,
        count.min(n + 1),
        if LABELS { count.div_ceil(64) } else { 0 },
    )
    .map_err(|_| PRESIZED)?;
    let mut label = vec![0; if LABELS { count.div_ceil(64) } else { 0 }];
    insert::<LABELS>(rows, n, &mut basis, &mut label).map_err(|_| PRESIZED)?;
    let mut order: Vec<_> = (0..=n)
        .filter_map(|pivot| {
            basis
                .pivot_to_row_for_column(pivot)
                .map(|index| (index, pivot as u32))
        })
        .collect();
    order.sort_unstable();
    let scan_words = basis.row_additions
        + ((count - order.len()) * (n + 1).div_ceil(64)) as u64
        + order
            .iter()
            .map(|&(_, pivot)| u64::from(pivot / 64 + 1))
            .sum::<u64>();
    let [scans, words, provenance] = if FULL { basis.fully_reduce(n) } else { [0; 3] };
    let work = ReductionWork {
        scan_words,
        row_additions: basis.row_additions,
        coefficient_word_updates: basis.coefficient_word_updates,
        provenance_word_updates: basis.provenance_word_updates + provenance,
        backsub_scans: scans,
        backsub_words: words,
    };
    Ok((
        basis,
        work,
        order.into_iter().map(|(_, pivot)| pivot).collect(),
    ))
}

fn insert<const LABELS: bool>(
    rows: &[u64],
    n: usize,
    basis: &mut PackedBinaryReducer<0, LABELS>,
    label: &mut [u64],
) -> Result<(), MatrixError> {
    let stride = (n + 1).div_ceil(64);
    for (i, row) in rows.chunks_exact(stride).enumerate() {
        for (out, &value) in basis.insertion_row().iter_mut().zip(row) {
            *out = std::hint::black_box(value);
        }
        if LABELS {
            for word in label.iter_mut() {
                *word = std::hint::black_box(0);
            }
            label[i / 64] = 1 << (i % 64);
        }
        basis.insert_prepared::<true, false>(label, 0, 0)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
