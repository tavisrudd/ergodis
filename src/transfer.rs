//! Exact compilation of binary recovery data over characteristic-two fields.

use crate::composition::{CompositionError, CostTable};
use crate::field::{FiniteField, Prime};
use crate::matrix::{Matrix, MatrixError};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TransferError {
    #[error(transparent)]
    Matrix(#[from] MatrixError),
    #[error(transparent)]
    Composition(#[from] CompositionError),
    #[error("the represented encoder must have between 2 and 63 columns")]
    ColumnCount,
    #[error("binary encoder compilation requires a field of characteristic two")]
    BaseFieldMismatch,
    #[error("the target coordinate is outside the encoder")]
    TargetCoordinate,
    #[error("an encoder column lies outside the canonical field encoding")]
    UnreducedColumn,
    #[error("exact enumeration needs {required} candidates but the budget is {budget}")]
    CandidateBudget { required: u64, budget: u64 },
    #[error("the target coordinate has no normalized binary recovery equation")]
    UnrecoverableTarget,
    #[error("the compiled profile belongs to a different field encoding")]
    FieldMismatch,
    #[error("target coordinates must be distinct and lie inside the encoder")]
    TargetCoordinates,
    #[error("the target normalization matrix must have one row per target coordinate")]
    NormalizationShape,
    #[error("target normalization entries must be binary")]
    NonbinaryNormalization,
    #[error("target normalization columns must be linearly independent")]
    DependentNormalization,
    #[error("the coefficient search dimension exceeds the packed exact enumerator")]
    SearchDimension,
    #[error("the prepared transfer witness storage could not be reserved")]
    WitnessCapacity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoefficientWitness {
    pub cost: u32,
    pub coefficients: Box<[u8]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatrixCoefficientWitness {
    pub label: Matrix,
    pub cost: u32,
    pub coefficients: Matrix,
}

#[derive(Clone, Debug)]
pub struct BinaryTargetProfile {
    field_order: u8,
    demand_dimension: u16,
    ordinary: Box<[MatrixCoefficientWitness]>,
    target_normalized: Box<[MatrixCoefficientWitness]>,
    target_union_cost: u32,
    inner_dual: Option<CoefficientWitness>,
    ordinary_candidates_examined: u64,
    target_candidates_examined: u64,
}

impl BinaryTargetProfile {
    pub fn demand_dimension(&self) -> usize {
        self.demand_dimension as usize
    }

    pub fn ordinary(&self) -> &[MatrixCoefficientWitness] {
        &self.ordinary
    }

    pub fn target_normalized(&self) -> &[MatrixCoefficientWitness] {
        &self.target_normalized
    }

    pub fn target_union_cost(&self) -> u32 {
        self.target_union_cost
    }

    pub fn inner_dual(&self) -> Option<&CoefficientWitness> {
        self.inner_dual.as_ref()
    }

    pub fn ordinary_candidates_examined(&self) -> u64 {
        self.ordinary_candidates_examined
    }

    pub fn target_candidates_examined(&self) -> u64 {
        self.target_candidates_examined
    }

    pub fn cost_tables<F: FiniteField>(&self) -> Result<(CostTable, CostTable), TransferError> {
        if self.field_order != F::ORDER {
            return Err(TransferError::FieldMismatch);
        }
        let ordinary = self
            .ordinary
            .iter()
            .map(|entry| (entry.label.clone(), entry.cost));
        let target = self
            .target_normalized
            .iter()
            .map(|entry| (entry.label.clone(), entry.cost));
        Ok((
            CostTable::from_entries_field::<F>(1, self.demand_dimension(), ordinary)?,
            CostTable::from_entries_field::<F>(1, self.demand_dimension(), target)?,
        ))
    }
}

#[derive(Clone, Debug)]
pub struct BinaryRankOneProfile {
    field_order: u8,
    ordinary: Box<[Option<CoefficientWitness>]>,
    target_normalized: Box<[Option<CoefficientWitness>]>,
    inner_dual: Option<CoefficientWitness>,
    recovery_cost: u32,
    k_p: Matrix,
    d_p: Matrix,
    quotient_dimension: u16,
    candidates_examined: u64,
}

impl BinaryRankOneProfile {
    pub fn ordinary(&self) -> &[Option<CoefficientWitness>] {
        &self.ordinary
    }

    pub fn target_normalized(&self) -> &[Option<CoefficientWitness>] {
        &self.target_normalized
    }

    pub fn inner_dual(&self) -> Option<&CoefficientWitness> {
        self.inner_dual.as_ref()
    }

    pub fn recovery_cost(&self) -> u32 {
        self.recovery_cost
    }

    pub fn k_p(&self) -> &Matrix {
        &self.k_p
    }

    pub fn d_p(&self) -> &Matrix {
        &self.d_p
    }

    pub fn quotient_dimension(&self) -> usize {
        self.quotient_dimension as usize
    }

    pub fn candidates_examined(&self) -> u64 {
        self.candidates_examined
    }

    pub fn cost_tables<F: FiniteField>(&self) -> Result<(CostTable, CostTable), TransferError> {
        if self.field_order != F::ORDER {
            return Err(TransferError::FieldMismatch);
        }
        let ordinary = self
            .ordinary
            .iter()
            .enumerate()
            .filter_map(|(label, witness)| {
                witness.as_ref().map(|witness| (label as u8, witness.cost))
            })
            .map(|(label, cost)| Ok((Matrix::new_field::<F>(1, 1, vec![label])?, cost)))
            .collect::<Result<Vec<_>, MatrixError>>()?;
        let target = self
            .target_normalized
            .iter()
            .enumerate()
            .filter_map(|(label, witness)| {
                witness.as_ref().map(|witness| (label as u8, witness.cost))
            })
            .map(|(label, cost)| Ok((Matrix::new_field::<F>(1, 1, vec![label])?, cost)))
            .collect::<Result<Vec<_>, MatrixError>>()?;
        Ok((
            CostTable::from_entries_field::<F>(1, 1, ordinary)?,
            CostTable::from_entries_field::<F>(1, 1, target)?,
        ))
    }
}

/// Compiles matrix-valued prescribed-coset costs for a normalized target
/// subspace of a represented binary encoder.
///
/// `target_normalization` is a binary matrix with one row per target
/// coordinate. Its columns are the chosen normalized basis of the recovered
/// target subspace. Costs count the union of nonzero coefficient rows.
pub fn compile_binary_target_subspace<F: FiniteField>(
    columns: &[u8],
    target_coordinates: &[usize],
    target_normalization: &Matrix,
    ordinary_candidate_budget: u64,
    target_candidate_budget: u64,
) -> Result<BinaryTargetProfile, TransferError> {
    if F::CHARACTERISTIC != 2 {
        return Err(TransferError::BaseFieldMismatch);
    }
    if columns.len() < 2 || columns.len() >= u64::BITS as usize {
        return Err(TransferError::ColumnCount);
    }
    if columns.iter().any(|&column| column >= F::ORDER) {
        return Err(TransferError::UnreducedColumn);
    }
    if target_coordinates.is_empty()
        || target_coordinates
            .iter()
            .any(|&target| target >= columns.len())
    {
        return Err(TransferError::TargetCoordinates);
    }
    let mut target_flags = vec![false; columns.len()];
    for &target in target_coordinates {
        if std::mem::replace(&mut target_flags[target], true) {
            return Err(TransferError::TargetCoordinates);
        }
    }
    if target_normalization.rows() != target_coordinates.len() || target_normalization.cols() == 0 {
        return Err(TransferError::NormalizationShape);
    }
    target_normalization.ensure_field::<Prime<2>>()?;
    if target_normalization
        .as_slice()
        .iter()
        .any(|&entry| entry >= 2)
    {
        return Err(TransferError::NonbinaryNormalization);
    }
    let demand_dimension = target_normalization.cols();
    let helper_count = columns.len() - target_coordinates.len();
    let ordinary_bits = columns
        .len()
        .checked_mul(demand_dimension)
        .ok_or(TransferError::SearchDimension)?;
    let target_bits = helper_count
        .checked_mul(demand_dimension)
        .ok_or(TransferError::SearchDimension)?;
    let ordinary_candidates = packed_candidate_count(ordinary_bits)?;
    let target_candidates = packed_candidate_count(target_bits)?;
    if binary_matrix_rank(target_normalization) != demand_dimension {
        return Err(TransferError::DependentNormalization);
    }
    check_budget(ordinary_candidates, ordinary_candidate_budget)?;
    check_budget(target_candidates, target_candidate_budget)?;

    let mut ordinary =
        PreparedWitnessTable::new::<F>(columns.iter().copied(), vec![0; demand_dimension])?;
    let mut coefficients = vec![0u8; columns.len() * demand_dimension];
    let mut label = vec![0u8; demand_dimension];
    #[cfg(test)]
    let enumeration_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    for packed in 0..ordinary_candidates {
        fill_packed_coefficients(&mut coefficients, packed);
        evaluate_binary_coefficients::<F>(columns, demand_dimension, &coefficients, &mut label);
        let cost = coefficient_union_cost(&coefficients, demand_dimension);
        ordinary.retain::<F>(&label, cost, packed);
    }

    #[cfg(test)]
    drop(enumeration_guard);
    let helpers = target_flags
        .iter()
        .enumerate()
        .filter_map(|(coordinate, &is_target)| (!is_target).then_some(coordinate))
        .collect::<Vec<_>>();
    coefficients.fill(0);
    for (target_row, &coordinate) in target_coordinates.iter().enumerate() {
        coefficients[coordinate * demand_dimension..(coordinate + 1) * demand_dimension]
            .copy_from_slice(target_normalization.row(target_row));
    }
    evaluate_binary_coefficients::<F>(columns, demand_dimension, &coefficients, &mut label);
    let fixed_coefficients = coefficients
        .iter()
        .enumerate()
        .fold(0, |mask, (bit, &value)| mask | (u64::from(value) << bit));
    let mut target_normalized = PreparedWitnessTable::new::<F>(
        helpers.iter().map(|&coordinate| columns[coordinate]),
        label.clone(),
    )?;
    #[cfg(test)]
    let enumeration_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    for packed in 0..target_candidates {
        let mut full_packed = fixed_coefficients;
        for (helper_row, &coordinate) in helpers.iter().enumerate() {
            let start = coordinate * demand_dimension;
            for demand in 0..demand_dimension {
                coefficients[start + demand] =
                    ((packed >> (helper_row * demand_dimension + demand)) & 1) as u8;
                full_packed |= u64::from(coefficients[start + demand]) << (start + demand);
            }
        }
        evaluate_binary_coefficients::<F>(columns, demand_dimension, &coefficients, &mut label);
        let cost = helpers
            .iter()
            .filter(|&&coordinate| {
                coefficients[coordinate * demand_dimension..(coordinate + 1) * demand_dimension]
                    .iter()
                    .any(|&entry| entry != 0)
            })
            .count() as u32;
        target_normalized.retain::<F>(&label, cost, full_packed);
    }

    #[cfg(test)]
    drop(enumeration_guard);
    let target_normalized = target_normalized.into_matrix_witnesses::<F>(columns.len())?;
    let target_union_cost = target_normalized
        .iter()
        .find(|entry| entry.label.as_slice().iter().all(|&value| value == 0))
        .ok_or(TransferError::UnrecoverableTarget)?
        .cost;
    let inner_dual = compile_binary_inner_dual::<F>(columns, ordinary_candidate_budget)?;
    Ok(BinaryTargetProfile {
        field_order: F::ORDER,
        demand_dimension: u16::try_from(demand_dimension)
            .map_err(|_| TransferError::SearchDimension)?,
        ordinary: ordinary.into_matrix_witnesses::<F>(columns.len())?,
        target_normalized,
        target_union_cost,
        inner_dual,
        ordinary_candidates_examined: ordinary_candidates,
        target_candidates_examined: target_candidates,
    })
}

pub fn compile_binary_inner_dual<F: FiniteField>(
    columns: &[u8],
    candidate_budget: u64,
) -> Result<Option<CoefficientWitness>, TransferError> {
    if F::CHARACTERISTIC != 2 {
        return Err(TransferError::BaseFieldMismatch);
    }
    if columns.len() < 2 || columns.len() >= u64::BITS as usize {
        return Err(TransferError::ColumnCount);
    }
    if columns.iter().any(|&column| column >= F::ORDER) {
        return Err(TransferError::UnreducedColumn);
    }
    let candidate_count = packed_candidate_count(columns.len())?;
    check_budget(candidate_count, candidate_budget)?;
    let mut coefficients = vec![0u8; columns.len()];
    let mut best = PackedWitness::EMPTY;
    #[cfg(test)]
    let enumeration_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    for mask in 1..candidate_count {
        fill_packed_coefficients(&mut coefficients, mask);
        let label = columns
            .iter()
            .zip(&coefficients)
            .filter(|&(_, &coefficient)| coefficient != 0)
            .fold(0u8, |label, (&column, _)| F::add(label, column));
        if label == 0 {
            retain_better(
                &mut best,
                coefficients.iter().map(|&entry| u32::from(entry)).sum(),
                mask,
            );
        }
    }
    #[cfg(test)]
    drop(enumeration_guard);
    Ok(best.into_witness(columns.len()))
}

fn packed_candidate_count(bits: usize) -> Result<u64, TransferError> {
    if bits >= u64::BITS as usize {
        return Err(TransferError::SearchDimension);
    }
    Ok(1u64 << bits)
}

fn check_budget(required: u64, budget: u64) -> Result<(), TransferError> {
    if required > budget {
        return Err(TransferError::CandidateBudget { required, budget });
    }
    Ok(())
}

fn fill_packed_coefficients(coefficients: &mut [u8], packed: u64) {
    for (index, coefficient) in coefficients.iter_mut().enumerate() {
        *coefficient = ((packed >> index) & 1) as u8;
    }
}

fn evaluate_binary_coefficients<F: FiniteField>(
    columns: &[u8],
    demand_dimension: usize,
    coefficients: &[u8],
    label: &mut [u8],
) {
    label.fill(0);
    for (coordinate, &column) in columns.iter().enumerate() {
        for demand in 0..demand_dimension {
            if coefficients[coordinate * demand_dimension + demand] != 0 {
                label[demand] = F::add(label[demand], column);
            }
        }
    }
}

fn coefficient_union_cost(coefficients: &[u8], demand_dimension: usize) -> u32 {
    coefficients
        .chunks_exact(demand_dimension)
        .filter(|row| row.iter().any(|&entry| entry != 0))
        .count() as u32
}

fn binary_matrix_rank(matrix: &Matrix) -> usize {
    let mut rows = matrix
        .as_slice()
        .chunks_exact(matrix.cols())
        .map(|row| {
            row.iter()
                .enumerate()
                .fold(0u64, |packed, (column, &entry)| {
                    packed | (u64::from(entry) << column)
                })
        })
        .collect::<Vec<_>>();
    let mut rank = 0;
    for column in 0..matrix.cols() {
        let Some(pivot) = (rank..rows.len()).find(|&row| (rows[row] >> column) & 1 != 0) else {
            continue;
        };
        rows.swap(rank, pivot);
        for row in 0..rows.len() {
            if row != rank && (rows[row] >> column) & 1 != 0 {
                rows[row] ^= rows[rank];
            }
        }
        rank += 1;
    }
    rank
}

/// Coefficients use the enumerator's bit order; reverse bits compare them
/// lexicographically with coordinate zero first, without a byte comparison.
#[repr(C)]
#[derive(Clone, Copy)]
struct PackedWitness {
    coefficients: u64,
    cost: u32,
    _pad: u32,
}

const _: () = assert!(
    std::mem::size_of::<PackedWitness>() == 16 && std::mem::align_of::<PackedWitness>() == 8
);

impl PackedWitness {
    const EMPTY: Self = Self {
        coefficients: 0,
        cost: u32::MAX,
        _pad: 0,
    };

    fn into_witness(self, width: usize) -> Option<CoefficientWitness> {
        (self.cost != u32::MAX).then(|| {
            let mut coefficients = vec![0; width];
            fill_packed_coefficients(&mut coefficients, self.coefficients);
            CoefficientWitness {
                cost: self.cost,
                coefficients: coefficients.into_boxed_slice(),
            }
        })
    }
}

/// Cold workspace indexed by coordinates in the binary span of the columns.
/// Every tuple of span labels is reachable, so no candidate grows the table.
struct PreparedWitnessTable {
    slots: Vec<PackedWitness>,
    offset: Vec<u8>,
    labels: [u8; 256],
    coordinates: [u8; 256],
    label_bits: u32,
}

impl PreparedWitnessTable {
    fn new<F: FiniteField>(
        columns: impl Iterator<Item = u8>,
        offset: Vec<u8>,
    ) -> Result<Self, TransferError> {
        let mut basis = [0; 8];
        for column in columns {
            insert_binary_basis(&mut basis, u64::from(column));
        }
        let label_bits = basis.iter().filter(|&&row| row != 0).count() as u32;
        let count = 1usize
            .checked_shl(label_bits * offset.len() as u32)
            .ok_or(TransferError::WitnessCapacity)?;
        let mut slots = Vec::new();
        slots
            .try_reserve_exact(count)
            .map_err(|_| TransferError::WitnessCapacity)?;
        slots.resize(count, PackedWitness::EMPTY);
        let mut labels = [0; 256];
        let mut coordinates = [0; 256];
        for (index, label) in labels.iter_mut().enumerate().take(1 << label_bits) {
            for (bit, &row) in basis.iter().filter(|&&row| row != 0).enumerate() {
                if index & (1 << bit) != 0 {
                    *label = F::add(*label, row as u8);
                }
            }
            coordinates[*label as usize] = index as u8;
        }
        Ok(Self {
            slots,
            offset,
            labels,
            coordinates,
            label_bits,
        })
    }

    fn retain<F: FiniteField>(&mut self, label: &[u8], cost: u32, packed: u64) {
        let mut index = 0;
        for (demand, (&value, &offset)) in label.iter().zip(&self.offset).enumerate() {
            index |= usize::from(self.coordinates[F::add(value, offset) as usize])
                << (self.label_bits as usize * demand);
        }
        retain_better(&mut self.slots[index], cost, packed);
    }

    fn into_matrix_witnesses<F: FiniteField>(
        self,
        rows: usize,
    ) -> Result<Box<[MatrixCoefficientWitness]>, TransferError> {
        let dimension = self.offset.len();
        let mask = (1usize << self.label_bits) - 1;
        let mut entries = Vec::with_capacity(self.slots.len());
        for (index, slot) in self.slots.into_iter().enumerate() {
            let label = self
                .offset
                .iter()
                .enumerate()
                .map(|(demand, &offset)| {
                    F::add(
                        offset,
                        self.labels[(index >> (self.label_bits as usize * demand)) & mask],
                    )
                })
                .collect::<Vec<_>>();
            let witness = slot
                .into_witness(rows * dimension)
                .expect("every span label is reachable");
            entries.push(MatrixCoefficientWitness {
                label: Matrix::new_field::<F>(1, dimension, label)?,
                cost: witness.cost,
                coefficients: Matrix::new::<2>(rows, dimension, witness.coefficients)?,
            });
        }
        entries.sort_unstable_by(|left, right| left.label.as_slice().cmp(right.label.as_slice()));
        Ok(entries.into_boxed_slice())
    }
}

/// Compiles all ordinary and target-normalized scalar coset costs of a
/// represented binary encoder whose columns are elements of `F`.
///
/// A coefficient vector `y` has label `sum_i y_i columns_i`. Ordinary cost is
/// its Hamming weight. Target-normalized cost fixes the target coefficient to
/// one and counts only helper coordinates. Ties use lexicographically least
/// coefficient vectors.
pub fn compile_binary_rank_one<F: FiniteField>(
    columns: &[u8],
    target_coordinate: usize,
    candidate_budget: u64,
) -> Result<BinaryRankOneProfile, TransferError> {
    if F::CHARACTERISTIC != 2 {
        return Err(TransferError::BaseFieldMismatch);
    }
    if columns.len() < 2 || columns.len() >= u64::BITS as usize {
        return Err(TransferError::ColumnCount);
    }
    if target_coordinate >= columns.len() {
        return Err(TransferError::TargetCoordinate);
    }
    if columns.iter().any(|&column| column >= F::ORDER) {
        return Err(TransferError::UnreducedColumn);
    }
    let candidate_count = 1u64 << columns.len();
    if candidate_count > candidate_budget {
        return Err(TransferError::CandidateBudget {
            required: candidate_count,
            budget: candidate_budget,
        });
    }

    let mut ordinary = vec![PackedWitness::EMPTY; F::ORDER as usize];
    let mut target_normalized = vec![PackedWitness::EMPTY; F::ORDER as usize];
    let mut inner_dual = PackedWitness::EMPTY;
    let helper_count = columns.len() - 1;
    let mut d_basis = vec![0u64; helper_count];
    let mut k_basis = vec![0u64; helper_count];
    let mut coefficients = vec![0u8; columns.len()];
    #[cfg(test)]
    let enumeration_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    for mask in 0..candidate_count {
        let mut label = 0u8;
        let mut support = 0u32;
        for (coordinate, &column) in columns.iter().enumerate() {
            let coefficient = ((mask >> coordinate) & 1) as u8;
            coefficients[coordinate] = coefficient;
            if coefficient != 0 {
                support += 1;
                label = F::add(label, column);
            }
        }
        retain_better(&mut ordinary[label as usize], support, mask);
        if mask != 0 && label == 0 {
            let below_target = mask & ((1u64 << target_coordinate) - 1);
            let above_target = mask >> (target_coordinate + 1);
            let helper_row = below_target | (above_target << target_coordinate);
            insert_binary_basis(&mut d_basis, helper_row);
            if coefficients[target_coordinate] == 0 {
                insert_binary_basis(&mut k_basis, helper_row);
            }
            retain_better(&mut inner_dual, support, mask);
        }
        if coefficients[target_coordinate] != 0 {
            retain_better(&mut target_normalized[label as usize], support - 1, mask);
        }
    }
    #[cfg(test)]
    drop(enumeration_guard);
    if target_normalized[0].cost == u32::MAX {
        return Err(TransferError::UnrecoverableTarget);
    }
    let recovery_cost = target_normalized[0].cost;
    let d_p = binary_basis_matrix(&d_basis, helper_count)?;
    let k_p = binary_basis_matrix(&k_basis, helper_count)?;
    let quotient_dimension =
        u16::try_from(d_p.rows() - k_p.rows()).map_err(|_| TransferError::ColumnCount)?;
    Ok(BinaryRankOneProfile {
        field_order: F::ORDER,
        ordinary: ordinary
            .into_iter()
            .map(|slot| slot.into_witness(columns.len()))
            .collect(),
        target_normalized: target_normalized
            .into_iter()
            .map(|slot| slot.into_witness(columns.len()))
            .collect(),
        inner_dual: inner_dual.into_witness(columns.len()),
        recovery_cost,
        k_p,
        d_p,
        quotient_dimension,
        candidates_examined: candidate_count,
    })
}

fn retain_better(slot: &mut PackedWitness, cost: u32, coefficients: u64) {
    if (cost, coefficients.reverse_bits()) < (slot.cost, slot.coefficients.reverse_bits()) {
        slot.cost = cost;
        slot.coefficients = coefficients;
    }
}

fn insert_binary_basis(basis: &mut [u64], mut row: u64) {
    for pivot in 0..basis.len() {
        if row & (1u64 << pivot) == 0 {
            continue;
        }
        if basis[pivot] != 0 {
            row ^= basis[pivot];
            continue;
        }
        basis[pivot] = row;
        for (other, basis_row) in basis.iter_mut().enumerate() {
            if other != pivot && *basis_row & (1u64 << pivot) != 0 {
                *basis_row ^= row;
            }
        }
        return;
    }
}

fn binary_basis_matrix(basis: &[u64], width: usize) -> Result<Matrix, MatrixError> {
    let rows = basis.iter().filter(|&&row| row != 0).count();
    let mut data = Vec::with_capacity(rows * width);
    for &row in basis.iter().filter(|&&row| row != 0) {
        data.extend((0..width).map(|coordinate| ((row >> coordinate) & 1) as u8));
    }
    Matrix::new::<2>(rows, width, data)
}

#[cfg(test)]
mod tests;
