//! Exact liftability of a binary matrix from two transverse margins.
//!
//! Two integer vectors — a row-sum vector and a column-sum vector — are
//! *liftable* when some `{0,1}` matrix realises both of them simultaneously.
//! The Gale--Ryser criterion decides this exactly, and its constructive proof
//! yields one canonical realising matrix. The kernel is useful whenever two
//! exact quotient projections have to be recognised as the row and column
//! sums of a single incidence table.
//!
//! The dimensions are compile-time parameters, so every buffer is an inline
//! fixed array, the caller owns the workspace, and both entry points are
//! allocation-free. Degrees are recomputed from the supplied margins on every
//! call; a caller-supplied verdict has no authority here.
//!
//! Margins may also be presented in *centred* form, where a count `k` out of
//! `n` positions is transmitted as the signed value `2k - n`. Such a vector is
//! decoded, with its range and parity checked, by [`decode_centered_margins`].

use thiserror::Error;

/// Largest row or column count the kernel accepts.
///
/// Degrees and permutation indices are stored as `u8`, so a dimension must
/// stay representable in a byte.
pub const MAX_MARGIN_DIMENSION: usize = 255;

/// A pair of transverse margins for a `ROWS`-by-`COLUMNS` binary matrix.
///
/// `row_degrees[a]` is the required number of ones in row `a` and
/// `column_degrees[b]` the required number of ones in column `b`.
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarginPair<const ROWS: usize, const COLUMNS: usize> {
    row_degrees: [u8; ROWS],
    column_degrees: [u8; COLUMNS],
}

impl<const ROWS: usize, const COLUMNS: usize> MarginPair<ROWS, COLUMNS> {
    const LAYOUT: () = assert!(
        ROWS >= 1
            && COLUMNS >= 1
            && ROWS <= MAX_MARGIN_DIMENSION
            && COLUMNS <= MAX_MARGIN_DIMENSION
            && std::mem::align_of::<Self>() == 64
            && std::mem::size_of::<Self>() % 64 == 0
    );

    /// Build a margin pair from explicit degrees.
    #[must_use]
    pub const fn new(row_degrees: [u8; ROWS], column_degrees: [u8; COLUMNS]) -> Self {
        let () = Self::LAYOUT;
        Self {
            row_degrees,
            column_degrees,
        }
    }

    /// The required number of ones in each row.
    #[must_use]
    pub const fn row_degrees(&self) -> &[u8; ROWS] {
        &self.row_degrees
    }

    /// The required number of ones in each column.
    #[must_use]
    pub const fn column_degrees(&self) -> &[u8; COLUMNS] {
        &self.column_degrees
    }

    fn validate(&self) -> Result<(), BinaryMarginLiftError> {
        if self
            .row_degrees
            .iter()
            .any(|&degree| usize::from(degree) > COLUMNS)
        {
            return Err(BinaryMarginLiftError::RowDegreeOutOfRange);
        }
        if self
            .column_degrees
            .iter()
            .any(|&degree| usize::from(degree) > ROWS)
        {
            return Err(BinaryMarginLiftError::ColumnDegreeOutOfRange);
        }
        Ok(())
    }
}

/// Caller-owned scratch storage for the liftability decision and the
/// canonical construction.
///
/// One workspace serves both entry points and is reusable across calls; the
/// kernels overwrite every region they read.
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarginLiftWorkspace<const ROWS: usize, const COLUMNS: usize> {
    /// `column_capacity_counts[k]` counts the columns of degree at least `k`.
    column_capacity_counts: [u32; MAX_MARGIN_DIMENSION + 1],
    remaining_column_degrees: [u8; COLUMNS],
    column_order: [u8; COLUMNS],
    sorted_row_degrees: [u8; ROWS],
    processed_rows: [u8; ROWS],
}

impl<const ROWS: usize, const COLUMNS: usize> MarginLiftWorkspace<ROWS, COLUMNS> {
    const LAYOUT: () = assert!(
        ROWS >= 1
            && COLUMNS >= 1
            && ROWS <= MAX_MARGIN_DIMENSION
            && COLUMNS <= MAX_MARGIN_DIMENSION
            && std::mem::align_of::<Self>() == 64
            && std::mem::size_of::<Self>() % 64 == 0
    );

    /// A zeroed workspace, allocated by the caller before entering a loop.
    pub const ZERO: Self = Self {
        column_capacity_counts: [0; MAX_MARGIN_DIMENSION + 1],
        remaining_column_degrees: [0; COLUMNS],
        column_order: [0; COLUMNS],
        sorted_row_degrees: [0; ROWS],
        processed_rows: [0; ROWS],
    };

    /// A zeroed workspace, with the layout assertions forced.
    #[must_use]
    pub const fn new() -> Self {
        let () = Self::LAYOUT;
        Self::ZERO
    }
}

impl<const ROWS: usize, const COLUMNS: usize> Default for MarginLiftWorkspace<ROWS, COLUMNS> {
    fn default() -> Self {
        Self::new()
    }
}

/// Rejections raised at the input boundary.
///
/// An unliftable but well-formed margin pair is *not* an error; it is
/// reported as `Ok(false)`.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum BinaryMarginLiftError {
    /// A row degree exceeds the column count.
    #[error("row degree exceeds the column count")]
    RowDegreeOutOfRange,
    /// A column degree exceeds the row count.
    #[error("column degree exceeds the row count")]
    ColumnDegreeOutOfRange,
    /// A centred row coefficient is outside `[-COLUMNS, COLUMNS]` or has the
    /// wrong parity.
    #[error("centred row coefficient is out of range or has the wrong parity")]
    CenteredRowCoefficient,
    /// A centred column coefficient is outside `[-ROWS, ROWS]` or has the
    /// wrong parity.
    #[error("centred column coefficient is out of range or has the wrong parity")]
    CenteredColumnCoefficient,
    /// The supplied matrix buffer does not have the required word length.
    #[error("matrix buffer length does not match the required word count")]
    MatrixBufferLength,
}

/// Decode centred margins into ordinary degrees.
///
/// A row count `k` out of `COLUMNS` positions is transmitted as `2k -
/// COLUMNS`, and a column count `k` out of `ROWS` positions as `2k - ROWS`.
/// Both range and parity are checked, so a corrupted coefficient fails closed
/// instead of aliasing onto a valid degree.
///
/// # Errors
///
/// Returns [`BinaryMarginLiftError::CenteredRowCoefficient`] or
/// [`BinaryMarginLiftError::CenteredColumnCoefficient`] when a coefficient is
/// out of range or has the wrong parity.
pub fn decode_centered_margins<const ROWS: usize, const COLUMNS: usize>(
    centered_rows: &[i16; ROWS],
    centered_columns: &[i16; COLUMNS],
) -> Result<MarginPair<ROWS, COLUMNS>, BinaryMarginLiftError> {
    let mut row_degrees = [0_u8; ROWS];
    let columns = COLUMNS as i16;
    for (degree, &centered) in row_degrees.iter_mut().zip(centered_rows.iter()) {
        if centered < -columns || centered > columns || (centered + columns) % 2 != 0 {
            return Err(BinaryMarginLiftError::CenteredRowCoefficient);
        }
        *degree = ((centered + columns) / 2) as u8;
    }

    let mut column_degrees = [0_u8; COLUMNS];
    let rows = ROWS as i16;
    for (degree, &centered) in column_degrees.iter_mut().zip(centered_columns.iter()) {
        if centered < -rows || centered > rows || (centered + rows) % 2 != 0 {
            return Err(BinaryMarginLiftError::CenteredColumnCoefficient);
        }
        *degree = ((centered + rows) / 2) as u8;
    }

    Ok(MarginPair::new(row_degrees, column_degrees))
}

/// Number of `u64` words a canonical lift of these dimensions occupies.
///
/// The matrix is stored row-major, one bit per cell, with each row starting on
/// a fresh word boundary.
#[must_use]
pub const fn margin_lift_matrix_words(rows: usize, columns: usize) -> usize {
    rows * columns.div_ceil(64)
}

/// Decide whether the two transverse margins have a common binary lift.
///
/// Writing `x[a,b]` in `{0,1}`, a lift satisfies `sum_b x[a,b] = r_a` and
/// `sum_a x[a,b] = c_b`. Gale--Ryser: such a matrix exists exactly when the
/// totals agree and, after sorting the row degrees decreasingly,
///
/// `sum_{i < k} r_i <= sum_b min(k, c_b)` for every `k = 1, ..., ROWS`.
///
/// The right-hand sums are obtained in one pass from the conjugate partition
/// of the column degrees rather than recomputed per prefix, so the decision
/// costs `O(ROWS^2 + COLUMNS)` with the row sort dominating.
///
/// The caller owns the workspace; this function allocates nothing.
///
/// # Errors
///
/// Returns a [`BinaryMarginLiftError`] when a degree exceeds the transverse
/// dimension. Well-formed margins with no lift return `Ok(false)`.
pub fn binary_margin_lift_exists<const ROWS: usize, const COLUMNS: usize>(
    margins: &MarginPair<ROWS, COLUMNS>,
    workspace: &mut MarginLiftWorkspace<ROWS, COLUMNS>,
) -> Result<bool, BinaryMarginLiftError> {
    margins.validate()?;

    let mut row_total = 0_u32;
    for (slot, &degree) in margins.row_degrees.iter().enumerate() {
        workspace.sorted_row_degrees[slot] = degree;
        row_total += u32::from(degree);
    }
    let mut column_total = 0_u32;
    for &degree in &margins.column_degrees {
        column_total += u32::from(degree);
    }
    if row_total != column_total {
        return Ok(false);
    }

    sort_descending(&mut workspace.sorted_row_degrees);

    // `column_capacity_counts[k]` is the number of columns of degree at least
    // `k`, so `sum_b min(k, c_b)` is its prefix sum over `1..=k`.
    workspace.column_capacity_counts[..=ROWS].fill(0);
    for &degree in &margins.column_degrees {
        let capped = usize::from(degree).min(ROWS);
        if capped != 0 {
            workspace.column_capacity_counts[capped] += 1;
        }
    }
    for level in (1..ROWS).rev() {
        workspace.column_capacity_counts[level] += workspace.column_capacity_counts[level + 1];
    }

    let mut left = 0_u32;
    let mut right = 0_u32;
    for prefix in 1..=ROWS {
        left += u32::from(workspace.sorted_row_degrees[prefix - 1]);
        right += workspace.column_capacity_counts[prefix];
        if left > right {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Construct one canonical binary matrix realising both margins.
///
/// The matrix is written into `matrix`, which must hold exactly
/// [`margin_lift_matrix_words`] words: row `a` occupies
/// `columns.div_ceil(64)` consecutive words, and cell `(a, b)` is bit
/// `b % 64` of word `b / 64` within that row. The buffer is cleared first.
///
/// The construction follows the Gale--Ryser proof: repeatedly take an
/// unprocessed row of maximum degree and spend its ones on the columns with
/// the largest remaining capacity. When the margins are liftable this always
/// succeeds; `Ok(false)` means they are not, and `matrix` is then zero.
///
/// The caller owns both the workspace and the buffer; this function allocates
/// nothing.
///
/// # Errors
///
/// Returns [`BinaryMarginLiftError::MatrixBufferLength`] when the buffer has
/// the wrong length, or a degree rejection from
/// [`binary_margin_lift_exists`].
pub fn construct_binary_margin_lift<const ROWS: usize, const COLUMNS: usize>(
    margins: &MarginPair<ROWS, COLUMNS>,
    workspace: &mut MarginLiftWorkspace<ROWS, COLUMNS>,
    matrix: &mut [u64],
) -> Result<bool, BinaryMarginLiftError> {
    let words_per_row = COLUMNS.div_ceil(64);
    if matrix.len() != margin_lift_matrix_words(ROWS, COLUMNS) {
        return Err(BinaryMarginLiftError::MatrixBufferLength);
    }
    matrix.fill(0);
    if !binary_margin_lift_exists(margins, workspace)? {
        return Ok(false);
    }

    workspace.processed_rows.fill(0);
    workspace
        .remaining_column_degrees
        .copy_from_slice(&margins.column_degrees);

    for _ in 0..ROWS {
        let mut selected_row = usize::MAX;
        for row in 0..ROWS {
            if workspace.processed_rows[row] == 0
                && (selected_row == usize::MAX
                    || margins.row_degrees[row] > margins.row_degrees[selected_row])
            {
                selected_row = row;
            }
        }
        workspace.processed_rows[selected_row] = 1;

        order_columns_by_remaining_degree::<ROWS>(
            &mut workspace.column_order,
            &workspace.remaining_column_degrees,
            &mut workspace.column_capacity_counts,
        );

        let degree = usize::from(margins.row_degrees[selected_row]);
        let row_base = selected_row * words_per_row;
        for &column in &workspace.column_order[..degree] {
            let column = usize::from(column);
            debug_assert!(workspace.remaining_column_degrees[column] != 0);
            workspace.remaining_column_degrees[column] -= 1;
            matrix[row_base + column / 64] |= 1_u64 << (column % 64);
        }
    }

    debug_assert!(workspace
        .remaining_column_degrees
        .iter()
        .all(|&degree| degree == 0));
    Ok(true)
}

/// Insertion sort into decreasing order.
///
/// The arrays are dimension-sized and already nearly sorted in the repeated
/// calls this kernel serves, so an iterative insertion sort beats a
/// comparison sort with setup cost and needs no scratch space.
#[inline]
fn sort_descending(values: &mut [u8]) {
    for index in 1..values.len() {
        let value = values[index];
        let mut cursor = index;
        while cursor != 0 && values[cursor - 1] < value {
            values[cursor] = values[cursor - 1];
            cursor -= 1;
        }
        values[cursor] = value;
    }
}

/// List the columns by decreasing remaining degree, ties broken by column
/// index, so the constructed matrix is canonical rather than dependent on the
/// order left behind by the previous row.
///
/// Remaining degrees never exceed `ROWS`, so a counting sort over the
/// `ROWS + 1` possible values costs `O(ROWS + COLUMNS)` instead of the
/// `O(COLUMNS^2)` a comparison sort of a restarted identity order would pay,
/// and it is stable in column index by construction. `buckets` is scratch that
/// the caller already owns; it is fully rewritten here.
#[inline]
fn order_columns_by_remaining_degree<const ROWS: usize>(
    order: &mut [u8],
    remaining: &[u8],
    buckets: &mut [u32; MAX_MARGIN_DIMENSION + 1],
) {
    buckets[..=ROWS].fill(0);
    for &degree in remaining.iter() {
        buckets[usize::from(degree)] += 1;
    }
    // Walk the degrees from high to low, turning counts into start offsets.
    let mut offset = 0_u32;
    for degree in (0..=ROWS).rev() {
        let count = buckets[degree];
        buckets[degree] = offset;
        offset += count;
    }
    for (column, &degree) in remaining.iter().enumerate() {
        let slot = &mut buckets[usize::from(degree)];
        order[*slot as usize] = column as u8;
        *slot += 1;
    }
}

#[cfg(test)]
mod tests;
