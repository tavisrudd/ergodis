use crate::field::{FieldError, FieldPresentation, FiniteField, Prime, SmallField};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MatrixError {
    #[error(transparent)]
    Field(#[from] FieldError),
    #[error("matrix dimensions exceed the u16 representation")]
    DimensionOverflow,
    #[error("matrix data length does not match rows times columns")]
    Shape,
    #[error("matrix entries must be reduced modulo the field order")]
    UnreducedEntry,
    #[error("matrix field presentation does not match the requested arithmetic")]
    FieldMismatch,
}

/// Cold owning matrix. Hot DP records use integer IDs into contiguous pools.
#[repr(C)]
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "SerializedMatrix")]
pub struct Matrix {
    data: Box<[u8]>,
    rows: u16,
    cols: u16,
    _pad: u32,
    field: FieldPresentation,
}

// Match the existing wire fields while admitting matrices through the checked constructor.
#[derive(Deserialize)]
#[serde(rename = "Matrix")]
struct SerializedMatrix {
    data: Box<[u8]>,
    rows: u16,
    cols: u16,
    _pad: u32,
    field: FieldPresentation,
}

impl TryFrom<SerializedMatrix> for Matrix {
    type Error = MatrixError;

    fn try_from(value: SerializedMatrix) -> Result<Self, Self::Error> {
        let field = value.field.to_small_field()?;
        Self::new_with_field(
            &field,
            usize::from(value.rows),
            usize::from(value.cols),
            value.data,
        )
    }
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<Matrix>() == 32);
#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::align_of::<Matrix>() == 8);
#[cfg(target_pointer_width = "32")]
const _: () = assert!(std::mem::size_of::<Matrix>() == 24);
#[cfg(target_pointer_width = "32")]
const _: () = assert!(std::mem::align_of::<Matrix>() == 8);

impl Matrix {
    pub fn new<const P: u8>(
        rows: usize,
        cols: usize,
        data: impl Into<Box<[u8]>>,
    ) -> Result<Self, MatrixError> {
        Self::new_field::<Prime<P>>(rows, cols, data)
    }

    pub fn new_field<F: FiniteField>(
        rows: usize,
        cols: usize,
        data: impl Into<Box<[u8]>>,
    ) -> Result<Self, MatrixError> {
        F::validate()?;
        let rows = u16::try_from(rows).map_err(|_| MatrixError::DimensionOverflow)?;
        let cols = u16::try_from(cols).map_err(|_| MatrixError::DimensionOverflow)?;
        let data = data.into();
        if data.len() != rows as usize * cols as usize {
            return Err(MatrixError::Shape);
        }
        if data.iter().any(|&entry| entry >= F::ORDER) {
            return Err(MatrixError::UnreducedEntry);
        }
        Ok(Self {
            data,
            rows,
            cols,
            _pad: 0,
            field: F::PRESENTATION,
        })
    }

    /// Construct a matrix over a runtime-selected small field.
    pub fn new_with_field(
        field: &SmallField,
        rows: usize,
        cols: usize,
        data: impl Into<Box<[u8]>>,
    ) -> Result<Self, MatrixError> {
        let rows = u16::try_from(rows).map_err(|_| MatrixError::DimensionOverflow)?;
        let cols = u16::try_from(cols).map_err(|_| MatrixError::DimensionOverflow)?;
        let data = data.into();
        if data.len() != rows as usize * cols as usize {
            return Err(MatrixError::Shape);
        }
        if data.iter().any(|&entry| u16::from(entry) >= field.order()) {
            return Err(MatrixError::UnreducedEntry);
        }
        Ok(Self {
            data,
            rows,
            cols,
            _pad: 0,
            field: field.presentation(),
        })
    }

    pub fn zeros<const P: u8>(rows: usize, cols: usize) -> Result<Self, MatrixError> {
        Self::zeros_field::<Prime<P>>(rows, cols)
    }

    pub fn zeros_field<F: FiniteField>(rows: usize, cols: usize) -> Result<Self, MatrixError> {
        F::validate()?;
        u16::try_from(rows).map_err(|_| MatrixError::DimensionOverflow)?;
        u16::try_from(cols).map_err(|_| MatrixError::DimensionOverflow)?;
        let cells = rows
            .checked_mul(cols)
            .ok_or(MatrixError::DimensionOverflow)?;
        Self::new_field::<F>(rows, cols, vec![0; cells])
    }

    #[inline]
    pub fn rows(&self) -> usize {
        self.rows as usize
    }

    #[inline]
    pub fn cols(&self) -> usize {
        self.cols as usize
    }

    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }

    #[inline]
    pub const fn field_presentation(&self) -> FieldPresentation {
        self.field
    }

    #[inline]
    pub fn row(&self, row: usize) -> &[u8] {
        let start = row * self.cols();
        &self.data[start..start + self.cols()]
    }

    pub fn column(&self, column: usize) -> Box<[u8]> {
        (0..self.rows())
            .map(|row| self.data[row * self.cols() + column])
            .collect::<Vec<_>>()
            .into_boxed_slice()
    }

    pub fn transpose<const P: u8>(&self) -> Result<Self, MatrixError> {
        self.transpose_field::<Prime<P>>()
    }

    pub fn transpose_field<F: FiniteField>(&self) -> Result<Self, MatrixError> {
        self.ensure_field::<F>()?;
        let mut data = vec![0; self.data.len()];
        for row in 0..self.rows() {
            for col in 0..self.cols() {
                data[col * self.rows() + row] = self.data[row * self.cols() + col];
            }
        }
        Self::new_field::<F>(self.cols(), self.rows(), data)
    }

    pub fn canonical_row_basis<const P: u8>(&self) -> Result<Self, MatrixError> {
        self.canonical_row_basis_field::<Prime<P>>()
    }

    pub fn canonical_row_basis_field<F: FiniteField>(&self) -> Result<Self, MatrixError> {
        F::validate()?;
        self.ensure_field::<F>()?;
        if self.data.iter().any(|&entry| entry >= F::ORDER) {
            return Err(MatrixError::UnreducedEntry);
        }
        let rows = self.rows();
        let cols = self.cols();
        let mut data = self.data.to_vec();
        let pivot_row = canonicalize_rows_in_place_field::<F>(&mut data, rows, cols)?;
        data.truncate(pivot_row * cols);
        Self::new_field::<F>(pivot_row, cols, data)
    }

    pub fn canonical_row_basis_with(&self, field: &SmallField) -> Result<Self, MatrixError> {
        self.ensure_field_with(field)?;
        if self
            .data
            .iter()
            .any(|&entry| u16::from(entry) >= field.order())
        {
            return Err(MatrixError::UnreducedEntry);
        }
        let rows = self.rows();
        let cols = self.cols();
        let mut data = self.data.to_vec();
        let pivot_row = canonicalize_rows_in_place_with(field, &mut data, rows, cols)?;
        data.truncate(pivot_row * cols);
        Self::new_with_field(field, pivot_row, cols, data)
    }

    /// Return a canonical row basis for the right kernel of this matrix.
    pub fn null_space<const P: u8>(&self) -> Result<Self, MatrixError> {
        self.null_space_field::<Prime<P>>()
    }

    /// Return a canonical row basis for the right kernel over a static field.
    pub fn null_space_field<F: FiniteField>(&self) -> Result<Self, MatrixError> {
        let reduced = self.canonical_row_basis_field::<F>()?;
        let data = null_space_from_reduced(&reduced, F::sub);
        Self::new_field::<F>(self.cols() - reduced.rows(), self.cols(), data)
    }

    /// Return a canonical row basis for the right kernel over a runtime field.
    pub fn null_space_with(&self, field: &SmallField) -> Result<Self, MatrixError> {
        let reduced = self.canonical_row_basis_with(field)?;
        let data = null_space_from_reduced(&reduced, |left, right| field.sub(left, right));
        Self::new_with_field(field, self.cols() - reduced.rows(), self.cols(), data)
    }

    pub fn append_row<const P: u8>(&self, row: &[u8]) -> Result<Self, MatrixError> {
        self.append_row_field::<Prime<P>>(row)
    }

    pub fn append_row_field<F: FiniteField>(&self, row: &[u8]) -> Result<Self, MatrixError> {
        self.ensure_field::<F>()?;
        if row.len() != self.cols() {
            return Err(MatrixError::Shape);
        }
        let mut data = Vec::with_capacity(self.data.len() + row.len());
        data.extend_from_slice(&self.data);
        data.extend_from_slice(row);
        Self::new_field::<F>(self.rows() + 1, self.cols(), data)
    }

    pub fn row_space_contains<const P: u8>(&self, candidate: &Matrix) -> Result<bool, MatrixError> {
        self.row_space_contains_field::<Prime<P>>(candidate)
    }

    pub fn row_space_contains_field<F: FiniteField>(
        &self,
        candidate: &Matrix,
    ) -> Result<bool, MatrixError> {
        if self.cols() != candidate.cols() {
            return Err(MatrixError::Shape);
        }
        self.ensure_field::<F>()?;
        candidate.ensure_field::<F>()?;
        let mut joined = self.canonical_row_basis_field::<F>()?;
        let rank = joined.rows();
        for row in 0..candidate.rows() {
            joined = joined.append_row_field::<F>(candidate.row(row))?;
        }
        Ok(joined.canonical_row_basis_field::<F>()?.rows() == rank)
    }

    #[inline]
    pub(crate) fn ensure_field<F: FiniteField>(&self) -> Result<(), MatrixError> {
        if self.field != F::PRESENTATION {
            return Err(MatrixError::FieldMismatch);
        }
        Ok(())
    }

    #[inline]
    pub(crate) fn ensure_field_with(&self, field: &SmallField) -> Result<(), MatrixError> {
        if self.field != field.presentation() {
            return Err(MatrixError::FieldMismatch);
        }
        Ok(())
    }
}

pub(crate) fn canonicalize_rows_in_place<const P: u8>(
    data: &mut [u8],
    rows: usize,
    cols: usize,
) -> Result<usize, MatrixError> {
    canonicalize_rows_in_place_field::<Prime<P>>(data, rows, cols)
}

pub(crate) fn canonicalize_rows_in_place_field<F: FiniteField>(
    data: &mut [u8],
    rows: usize,
    cols: usize,
) -> Result<usize, MatrixError> {
    // This is Gaussian elimination over a field.  The `FiniteField` bound is
    // semantically essential: pivot selection relies on every nonzero element
    // being invertible.  Chain-ring modules require Howell/Smith machinery,
    // not a different arithmetic implementation passed through this kernel.
    if data.len() != rows.saturating_mul(cols) {
        return Err(MatrixError::Shape);
    }
    let mut pivot_row = 0usize;
    for col in 0..cols {
        let Some(found) = (pivot_row..rows).find(|&row| data[row * cols + col] != 0) else {
            continue;
        };
        if found != pivot_row {
            for j in 0..cols {
                data.swap(found * cols + j, pivot_row * cols + j);
            }
        }
        let inverse = F::inverse(data[pivot_row * cols + col])?;
        for j in col..cols {
            data[pivot_row * cols + j] = F::mul(data[pivot_row * cols + j], inverse);
        }
        for row in 0..rows {
            if row == pivot_row {
                continue;
            }
            let factor = data[row * cols + col];
            if factor == 0 {
                continue;
            }
            for j in col..cols {
                let product = F::mul(factor, data[pivot_row * cols + j]);
                data[row * cols + j] = F::sub(data[row * cols + j], product);
            }
        }
        pivot_row += 1;
        if pivot_row == rows {
            break;
        }
    }
    Ok(pivot_row)
}

fn canonicalize_rows_in_place_with(
    field: &SmallField,
    data: &mut [u8],
    rows: usize,
    cols: usize,
) -> Result<usize, MatrixError> {
    if data.len() != rows.saturating_mul(cols) {
        return Err(MatrixError::Shape);
    }
    let mut pivot_row = 0usize;
    for col in 0..cols {
        let Some(found) = (pivot_row..rows).find(|&row| data[row * cols + col] != 0) else {
            continue;
        };
        if found != pivot_row {
            for j in 0..cols {
                data.swap(found * cols + j, pivot_row * cols + j);
            }
        }
        let inverse = field.inverse(data[pivot_row * cols + col])?;
        for j in col..cols {
            data[pivot_row * cols + j] = field.mul(data[pivot_row * cols + j], inverse);
        }
        for row in 0..rows {
            if row == pivot_row {
                continue;
            }
            let factor = data[row * cols + col];
            if factor == 0 {
                continue;
            }
            for j in col..cols {
                let product = field.mul(factor, data[pivot_row * cols + j]);
                data[row * cols + j] = field.sub(data[row * cols + j], product);
            }
        }
        pivot_row += 1;
        if pivot_row == rows {
            break;
        }
    }
    Ok(pivot_row)
}

fn null_space_from_reduced(reduced: &Matrix, subtract: impl Fn(u8, u8) -> u8) -> Box<[u8]> {
    let cols = reduced.cols();
    let rank = reduced.rows();
    let mut pivot_columns = Vec::with_capacity(rank);
    let mut is_pivot = vec![false; cols];
    for row in 0..rank {
        let pivot = reduced
            .row(row)
            .iter()
            .position(|&entry| entry != 0)
            .expect("canonical basis rows are nonzero");
        pivot_columns.push(pivot);
        is_pivot[pivot] = true;
    }
    let nullity = cols - rank;
    let mut basis = vec![0; nullity.saturating_mul(cols)];
    let mut basis_row = 0usize;
    for free in 0..cols {
        if is_pivot[free] {
            continue;
        }
        let output = &mut basis[basis_row * cols..(basis_row + 1) * cols];
        output[free] = 1;
        for (row, &pivot) in pivot_columns.iter().enumerate() {
            output[pivot] = subtract(0, reduced.row(row)[free]);
        }
        basis_row += 1;
    }
    basis.into_boxed_slice()
}

/// Presized incremental binary echelon basis with source-row provenance.
/// A nonzero const label stride specializes small fixed labels; zero selects
/// the runtime stride. Both use the same reduction loop and pivot schedule.
/// One-word labels restart scans and row XORs at word zero; runtime labels
/// skip words preceding the pivot. Disabling label tracking specializes the
/// same loop without provenance storage or label operations.
///
/// A spanned reducer also records, for each stored row, an exclusive bound on
/// its nonzero words other than the final word. Spanned insertion scans and
/// XORs only the words below that bound plus the final word, which holds an
/// augmented right-hand side. A reducer built with [`Self::new`] has no bounds
/// and uses full insertion only.
pub(crate) struct PackedBinaryReducer<const LABEL_WORDS: usize = 0, const TRACK_LABELS: bool = true>
{
    word_count: usize,
    label_words: usize,
    pivot_to_row: Vec<u32>,
    pivot_rows: Vec<u64>,
    row_pivots: Vec<u32>,
    row_labels: Vec<u64>,
    row_ends: Vec<u32>,
    scratch: Vec<u64>,
    row_count: usize,
    pub(crate) row_additions: u64,
    pub(crate) coefficient_word_updates: u64,
    pub(crate) provenance_word_updates: u64,
}

impl<const LABEL_WORDS: usize, const TRACK_LABELS: bool>
    PackedBinaryReducer<LABEL_WORDS, TRACK_LABELS>
{
    pub(crate) fn new(
        variable_count: usize,
        maximum_rows: usize,
        label_words: usize,
    ) -> Result<Self, MatrixError> {
        Self::with_bounds(variable_count, maximum_rows, label_words, false)
    }

    /// A reducer that records row bounds for spanned insertion.
    pub(crate) fn new_spanned(
        variable_count: usize,
        maximum_rows: usize,
        label_words: usize,
    ) -> Result<Self, MatrixError> {
        Self::with_bounds(variable_count, maximum_rows, label_words, true)
    }

    fn with_bounds(
        variable_count: usize,
        maximum_rows: usize,
        label_words: usize,
        bounds: bool,
    ) -> Result<Self, MatrixError> {
        if variable_count > u32::MAX as usize || maximum_rows >= u32::MAX as usize {
            return Err(MatrixError::DimensionOverflow);
        }
        if (LABEL_WORDS != 0 && LABEL_WORDS != label_words) || (!TRACK_LABELS && label_words != 0) {
            return Err(MatrixError::Shape);
        }
        let word_count = variable_count.div_ceil(64);
        let coefficient_rows = maximum_rows
            .checked_add(usize::from(LABEL_WORDS != 1))
            .ok_or(MatrixError::DimensionOverflow)?;
        let stored_words = coefficient_rows
            .checked_mul(word_count)
            .ok_or(MatrixError::DimensionOverflow)?;
        let stored_labels = maximum_rows
            .checked_mul(label_words)
            .ok_or(MatrixError::DimensionOverflow)?;
        Ok(Self {
            word_count,
            label_words,
            pivot_to_row: vec![u32::MAX; variable_count],
            pivot_rows: vec![0; stored_words],
            row_pivots: vec![0; maximum_rows],
            row_labels: vec![0; stored_labels],
            row_ends: vec![0; if bounds { maximum_rows } else { 0 }],
            scratch: vec![0; word_count],
            row_count: 0,
            row_additions: 0,
            coefficient_word_updates: 0,
            provenance_word_updates: 0,
        })
    }

    #[inline]
    fn label_stride(&self) -> usize {
        if !TRACK_LABELS {
            0
        } else if LABEL_WORDS == 0 {
            self.label_words
        } else {
            LABEL_WORDS
        }
    }

    pub(crate) fn reset<const COUNT: bool>(&mut self) {
        for &pivot in &self.row_pivots[..self.row_count] {
            self.pivot_to_row[pivot as usize] = u32::MAX;
        }
        if LABEL_WORDS != 1 {
            let used_words = (self.row_count + 1) * self.word_count;
            self.pivot_rows[..used_words].fill(0);
        }
        self.row_count = 0;
        if COUNT {
            self.row_additions = 0;
            self.coefficient_word_updates = 0;
            self.provenance_word_updates = 0;
        }
    }

    /// Reduce a row and its label together; None means the row is dependent.
    /// Inputs have the prepared strides and zero coefficient padding.
    #[inline(always)]
    pub(crate) fn reduce<const COUNT: bool>(
        &mut self,
        source: &[u64],
        label: &mut [u64],
    ) -> Option<usize> {
        debug_assert_eq!(source.len(), self.word_count);
        debug_assert_eq!(label.len(), self.label_stride());
        self.scratch.copy_from_slice(source);
        let basis = Basis {
            pivot_to_row: &self.pivot_to_row,
            rows: &self.pivot_rows,
            labels: &self.row_labels,
            ends: &self.row_ends,
            word_count: self.word_count,
        };
        let (pivot, counts, _) = reduce_packed_row::<COUNT, LABEL_WORDS, 4, false, false>(
            &mut self.scratch,
            label,
            basis,
            0,
            0,
        );
        if COUNT {
            self.row_additions += counts[0];
            self.coefficient_word_updates += counts[1];
            self.provenance_word_updates += counts[2];
        }
        pivot
    }

    /// The spare coefficient slot starts at zero. A dependent insertion leaves
    /// it zero; an independent insertion advances to the next untouched slot.
    #[inline(always)]
    pub(crate) fn insertion_row(&mut self) -> &mut [u64] {
        debug_assert_ne!(LABEL_WORDS, 1);
        let start = self.row_count * self.word_count;
        &mut self.pivot_rows[start..start + self.word_count]
    }

    /// Reduce directly in the spare basis slot, avoiding source and pivot copies.
    /// A spanned insertion requires a reducer built with [`Self::new_spanned`]
    /// and a spare row whose nonzero words other than the final word lie in
    /// `begin..end`; it scans and XORs only within recorded row bounds. The
    /// full insertion ignores `begin` and `end`.
    #[inline(always)]
    pub(crate) fn insert_prepared<const COUNT: bool, const SPAN: bool>(
        &mut self,
        label: &mut [u64],
        begin: usize,
        end: usize,
    ) -> Result<bool, MatrixError> {
        self.insert_prepared_kernel::<COUNT, 4, false, SPAN>(label, begin, end)
    }

    /// Use explicit vector operations in a whole-kernel specialization.
    ///
    /// # Safety
    /// The caller must have detected AVX2 for four-word blocks or AVX-512F
    /// for eight-word blocks before entering this whole-kernel specialization.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    pub(crate) unsafe fn insert_prepared_simd<
        const COUNT: bool,
        const WORDS: usize,
        const SPAN: bool,
    >(
        &mut self,
        label: &mut [u64],
        begin: usize,
        end: usize,
    ) -> Result<bool, MatrixError> {
        const {
            assert!(WORDS == 4 || WORDS == 8);
        }
        self.insert_prepared_kernel::<COUNT, WORDS, true, SPAN>(label, begin, end)
    }

    /// The bound covering every word except the final one.
    #[inline(always)]
    fn full_end(&self) -> usize {
        self.word_count.saturating_sub(1)
    }

    #[inline(always)]
    fn insert_prepared_kernel<
        const COUNT: bool,
        const WORDS: usize,
        const SIMD: bool,
        const SPAN: bool,
    >(
        &mut self,
        label: &mut [u64],
        begin: usize,
        end: usize,
    ) -> Result<bool, MatrixError> {
        debug_assert_ne!(LABEL_WORDS, 1);
        debug_assert_eq!(label.len(), self.label_stride());
        debug_assert!(!SPAN || (!self.row_ends.is_empty() && end <= self.full_end()));
        let start = self.row_count * self.word_count;
        let (rows, spare) = self.pivot_rows.split_at_mut(start);
        let basis = Basis {
            pivot_to_row: &self.pivot_to_row,
            rows,
            labels: &self.row_labels,
            ends: &self.row_ends,
            word_count: self.word_count,
        };
        let (pivot, counts, end) = reduce_packed_row::<COUNT, LABEL_WORDS, WORDS, SIMD, SPAN>(
            &mut spare[..self.word_count],
            label,
            basis,
            begin,
            end,
        );
        if COUNT {
            self.row_additions += counts[0];
            self.coefficient_word_updates += counts[1];
            self.provenance_word_updates += counts[2];
        }
        let Some(pivot) = pivot else {
            return Ok(false);
        };
        self.commit_row::<SPAN>(pivot, label, end)
    }

    /// Insert the reduced row if independent, retaining its reduced label.
    #[inline(always)]
    pub(crate) fn insert<const COUNT: bool>(
        &mut self,
        source: &[u64],
        label: &mut [u64],
    ) -> Result<bool, MatrixError> {
        let Some(pivot) = self.reduce::<COUNT>(source, label) else {
            return Ok(false);
        };
        if self.row_count == self.row_pivots.len() {
            return Err(MatrixError::DimensionOverflow);
        }
        let row = self.row_count;
        let start = row * self.word_count;
        self.pivot_rows[start..start + self.word_count].copy_from_slice(&self.scratch);
        self.commit_row::<false>(pivot, label, 0)
    }

    #[inline(always)]
    fn commit_row<const SPAN: bool>(
        &mut self,
        pivot: usize,
        label: &[u64],
        end: usize,
    ) -> Result<bool, MatrixError> {
        let row = self.row_count;
        if row == self.row_pivots.len() {
            return Err(MatrixError::DimensionOverflow);
        }
        self.row_pivots[row] = pivot as u32;
        // A spanned reducer bounds every row; a full insertion bounds its row
        // by the whole width, so later spanned reductions still see all of it.
        let full_end = self.full_end();
        if let Some(bound) = self.row_ends.get_mut(row) {
            *bound = if SPAN { end } else { full_end } as u32;
        }
        let start = row * self.label_stride();
        let destination = &mut self.row_labels[start..start + label.len()];
        if LABEL_WORDS == 1 {
            destination.copy_from_slice(label);
        } else {
            // Keep each transfer bounded so LLVM cannot fold the block and
            // tail loops into a runtime-length memcpy call.
            let (blocks, tail) = destination.as_chunks_mut::<4>();
            let (source, end) = label.as_chunks::<4>();
            for (block, source) in blocks.iter_mut().zip(source) {
                *block = std::hint::black_box(*source);
            }
            for (word, &source) in tail.iter_mut().zip(end) {
                *word = std::hint::black_box(source);
            }
        }
        self.pivot_to_row[pivot] = row as u32;
        self.row_count += 1;
        Ok(true)
    }

    pub(crate) fn pivot_to_row_for_column(&self, column: usize) -> Option<usize> {
        let row = self.pivot_to_row[column];
        (row != u32::MAX).then_some(row as usize)
    }

    pub(crate) fn rank(&self) -> usize {
        self.row_count
    }

    /// Back substitute in column order with every free variable fixed to zero.
    /// The final augmented column is the right-hand side, not an unknown.
    /// Spanned rows are read from their pivot word to their recorded bound,
    /// then their final word.
    #[inline(always)]
    pub(crate) fn affine_assignment<const SPAN: bool>(
        &self,
        variables: usize,
        assignment: &mut [u64],
    ) {
        assignment.fill(0);
        let last = self.full_end();
        for pivot in (0..variables).rev() {
            let index = self.pivot_to_row[pivot];
            if index == u32::MAX {
                continue;
            }
            let start = index as usize * self.word_count;
            let row = &self.pivot_rows[start..start + self.word_count];
            let mut value = (row[variables / 64] >> (variables % 64)) & 1;
            if SPAN {
                let end = self.row_ends[index as usize] as usize;
                let first = pivot / 64;
                if first < end {
                    for (&coefficients, &values) in
                        row[first..end].iter().zip(&assignment[first..end])
                    {
                        value ^= u64::from((coefficients & values).count_ones() & 1);
                    }
                }
                if let Some(&values) = assignment.get(last) {
                    value ^= u64::from((row[last] & values).count_ones() & 1);
                }
            } else {
                for (&coefficients, &values) in row.iter().zip(assignment.iter()) {
                    value ^= u64::from((coefficients & values).count_ones() & 1);
                }
            }
            assignment[pivot / 64] |= value << (pivot % 64);
        }
    }
}

/// Borrowed basis rows for one reduction: pivot lookup, coefficients, labels,
/// recorded row bounds (empty without spans) and the coefficient stride.
struct Basis<'a> {
    pivot_to_row: &'a [u32],
    rows: &'a [u64],
    labels: &'a [u64],
    ends: &'a [u32],
    word_count: usize,
}

// Both copied and directly packed rows use the same pivot and XOR schedule.
// A spanned reduction starts its scan at `begin`, keeps `end`, an exclusive
// bound on the nonzero words of the reduced row other than its final word,
// and returns it for the new row.
// Pivot rows have zero words below their pivot word, so the bound only grows.
#[inline(always)]
fn reduce_packed_row<
    const COUNT: bool,
    const LABEL_WORDS: usize,
    const WORDS: usize,
    const SIMD: bool,
    const SPAN: bool,
>(
    coefficients: &mut [u64],
    label: &mut [u64],
    basis: Basis<'_>,
    begin: usize,
    mut end: usize,
) -> (Option<usize>, [u64; 3], usize) {
    let Basis {
        pivot_to_row,
        rows: pivot_rows,
        labels: row_labels,
        ends,
        word_count,
    } = basis;
    let label_stride = label.len();
    let mut counts = [0; 3];
    // Words below a spanned source's first nonzero word need no scan.
    let mut first_word = if SPAN { begin } else { 0 };
    let last = word_count.wrapping_sub(1);
    loop {
        let found = if SPAN {
            let low = first_word.min(end);
            first_set_bit(&coefficients[low..end])
                .map(|bit| bit + low * 64)
                .or_else(|| {
                    let word = coefficients[last];
                    (word != 0).then(|| last * 64 + word.trailing_zeros() as usize)
                })
        } else {
            first_set_bit(&coefficients[first_word..]).map(|bit| bit + first_word * 64)
        };
        let Some(pivot) = found else {
            return (None, counts, end);
        };
        let row = pivot_to_row[pivot];
        if row == u32::MAX {
            return (Some(pivot), counts, end);
        }
        let row = row as usize;
        first_word = if LABEL_WORDS == 1 { 0 } else { pivot / 64 };
        let start = row * word_count;
        let stop = if SPAN { ends[row] as usize } else { word_count };
        // A non-final pivot word lies inside its own row's bound.
        debug_assert!(!SPAN || first_word == last || first_word < stop);
        if !SPAN || first_word < stop {
            // Keep the next pivot scan independent of a wide vector store.
            let xor_start = if SIMD {
                coefficients[first_word] ^= pivot_rows[start + first_word];
                first_word + 1
            } else {
                first_word
            };
            let (blocks, tail) = coefficients[xor_start..stop].as_chunks_mut::<WORDS>();
            let (reducers, rest) = pivot_rows[start + xor_start..start + stop].as_chunks::<WORDS>();
            for (block, reducer) in blocks.iter_mut().zip(reducers) {
                #[cfg(target_arch = "x86_64")]
                if SIMD {
                    use std::arch::x86_64::*;
                    // SAFETY: SIMD instantiations originate only in the feature-
                    // checked whole-kernel entry; each fixed array contains the
                    // four or eight words read and written by its unaligned load.
                    unsafe {
                        if WORDS == 8 {
                            let a = _mm512_loadu_si512(block.as_ptr().cast());
                            let b = _mm512_loadu_si512(reducer.as_ptr().cast());
                            _mm512_storeu_si512(block.as_mut_ptr().cast(), _mm512_xor_si512(a, b));
                        } else {
                            let a = _mm256_loadu_si256(block.as_ptr().cast());
                            let b = _mm256_loadu_si256(reducer.as_ptr().cast());
                            _mm256_storeu_si256(block.as_mut_ptr().cast(), _mm256_xor_si256(a, b));
                        }
                    }
                    continue;
                }
                for index in 0..WORDS {
                    block[index] ^= reducer[index];
                }
            }
            for (entry, &reducer) in tail.iter_mut().zip(rest) {
                *entry ^= reducer;
            }
        }
        if SPAN {
            coefficients[last] ^= pivot_rows[start + last];
            end = end.max(stop);
        }
        let label_start = row * label_stride;
        for (entry, &reducer) in label
            .iter_mut()
            .zip(&row_labels[label_start..label_start + label_stride])
        {
            *entry ^= reducer;
        }
        if COUNT {
            counts[0] += 1;
            counts[1] += if SPAN {
                (stop.saturating_sub(first_word) + 1) as u64
            } else {
                (word_count - first_word) as u64
            };
            counts[2] += label_stride as u64;
        }
    }
}

pub(crate) fn first_set_bit(words: &[u64]) -> Option<usize> {
    words
        .iter()
        .enumerate()
        .find_map(|(index, &word)| (word != 0).then(|| 64 * index + word.trailing_zeros() as usize))
}

mod reduce;

#[cfg(test)]
mod tests;
