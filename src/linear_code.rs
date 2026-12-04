//! Exact minimum nonzero weight for small-rank binary linear codes.
//!
//! The compiler canonicalizes a generator matrix over GF(2). Search walks the
//! nonzero row span in reflected Gray-code order: each candidate differs by one
//! basis row, so the hot loop is one packed XOR pass plus POPCNT. Caller-owned
//! workspace keeps the loop allocation-free.

use crate::{Matrix, MatrixError};
use serde::Serialize;
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum BinaryLinearCodeError {
    #[error(transparent)]
    Matrix(#[from] MatrixError),
    #[error("binary linear-code enumeration supports rank at most 63")]
    RankTooLarge,
    #[error("binary linear-code coordinates must fit in a 16-bit support index")]
    CoordinateCountTooLarge,
    #[error("preparation requires at most 63 rows and 1 through 65535 coordinates")]
    InvalidPreparationShape,
    #[error("generator is outside the preparation's row or coordinate range")]
    OutsidePreparationShape,
    #[error("invalid affine offset, information set or covering bound")]
    InvalidAffinePreparation,
    #[error("affine enumeration exceeds its admitted work")]
    WorkBound,
    #[error("no admitted systematic information sets were found")]
    InformationSetsUnavailable,
}

/// Optional work requested before binary linear-code enumeration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryLinearPreparation {
    /// Build systematic information sets when eligible for automatic selection.
    Automatic,
    /// Prepare only packed canonical rows for exact Gray enumeration.
    GrayOnly,
}

/// Reusable preparation contract for binary inputs within a type-level range.
///
/// Construction checks the metaparameters without inspecting any dataset.
/// [`Self::admit`] checks and canonicalizes each new input; [`Self::compile`]
/// performs the requested optional preparation without repeating admission.
/// The plan contains no source matrix, information sets or content assumptions.
///
/// ```
/// use ergodis::{BinaryLinearCodePreparation, BinaryLinearPreparation, Matrix};
/// let plan = BinaryLinearCodePreparation::<24, 128>::new(BinaryLinearPreparation::GrayOnly)?;
/// for entries in [vec![1, 1, 0, 0], vec![0, 0, 1, 1]] {
///     let matrix = Matrix::new::<2>(1, 4, entries)?;
///     let input = plan.admit(&matrix)?;
///     let compiled = plan.compile(&input)?;
///     assert_eq!(compiled.minimum_nonzero_weight().weight, Some(2));
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// Inputs from a different range cannot be passed to the compiler:
///
/// ```compile_fail
/// use ergodis::{BinaryLinearCodePreparation, BinaryLinearGenerator};
/// fn incompatible(plan: &BinaryLinearCodePreparation<24, 128>,
///                 input: &BinaryLinearGenerator<25, 128>) {
///     let _ = plan.compile(input);
/// }
/// ```
#[derive(Clone, Copy, Debug)]
pub struct BinaryLinearCodePreparation<const MAX_ROWS: usize, const MAX_COORDINATES: usize> {
    preparation: BinaryLinearPreparation,
}

/// Immutable binary generator admitted within the declared shape range.
///
/// Private storage and construction prevent bypassing field, shape and entry
/// checks. The canonical rows belong to this input; reusable plans own no data.
#[derive(Clone, Debug)]
pub struct BinaryLinearGenerator<const MAX_ROWS: usize, const MAX_COORDINATES: usize> {
    basis: Matrix,
}

impl<const MAX_ROWS: usize, const MAX_COORDINATES: usize>
    BinaryLinearCodePreparation<MAX_ROWS, MAX_COORDINATES>
{
    pub fn new(preparation: BinaryLinearPreparation) -> Result<Self, BinaryLinearCodeError> {
        if MAX_ROWS > 63 || MAX_COORDINATES == 0 || MAX_COORDINATES > usize::from(u16::MAX) {
            return Err(BinaryLinearCodeError::InvalidPreparationShape);
        }
        Ok(Self { preparation })
    }

    pub fn admit(
        &self,
        generator: &Matrix,
    ) -> Result<BinaryLinearGenerator<MAX_ROWS, MAX_COORDINATES>, BinaryLinearCodeError> {
        if generator.rows() > MAX_ROWS
            || generator.cols() == 0
            || generator.cols() > MAX_COORDINATES
        {
            return Err(BinaryLinearCodeError::OutsidePreparationShape);
        }
        if generator.as_slice().len() != generator.rows() * generator.cols() {
            return Err(MatrixError::Shape.into());
        }
        Ok(BinaryLinearGenerator {
            basis: generator.canonical_row_basis::<2>()?,
        })
    }

    pub fn compile(
        &self,
        generator: &BinaryLinearGenerator<MAX_ROWS, MAX_COORDINATES>,
    ) -> Result<CompiledBinaryLinearCode, BinaryLinearCodeError> {
        match self.preparation {
            BinaryLinearPreparation::Automatic => {
                CompiledBinaryLinearCode::compile_basis::<true>(&generator.basis)
            }
            BinaryLinearPreparation::GrayOnly => {
                CompiledBinaryLinearCode::compile_basis::<false>(&generator.basis)
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct CompiledBinaryLinearCode {
    basis_words: Box<[u64]>,
    systematic_bases: Box<[u64]>,
    coordinate_count: u16,
    rank: u8,
    word_count: u16,
    information_set_count: u16,
    systematic_row_upper_bound: u16,
}

#[derive(Clone, Debug)]
pub struct BinaryLinearCodeWorkspace {
    current: Box<[u64]>,
    best: Box<[u64]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum BinaryLinearAlgorithm {
    Gray,
    BrouwerZimmermann,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BinaryLinearWeightResult {
    pub weight: Option<u16>,
    pub support: Box<[u16]>,
    pub candidates: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct BinaryLinearWeightSummary {
    pub weight: Option<u16>,
    pub candidates: u64,
}

impl CompiledBinaryLinearCode {
    pub fn compile(generator: &Matrix) -> Result<Self, BinaryLinearCodeError> {
        if generator.cols() == 0 {
            return Err(BinaryLinearCodeError::InvalidPreparationShape);
        }
        let basis = generator.canonical_row_basis::<2>()?;
        Self::compile_basis::<true>(&basis)
    }

    fn compile_basis<const SYSTEMATIC: bool>(
        basis: &Matrix,
    ) -> Result<Self, BinaryLinearCodeError> {
        if basis.rows() > 63 {
            return Err(BinaryLinearCodeError::RankTooLarge);
        }
        if basis.cols() > usize::from(u16::MAX) {
            return Err(BinaryLinearCodeError::CoordinateCountTooLarge);
        }
        let word_count = basis.cols().div_ceil(64);
        let mut basis_words = vec![0u64; basis.rows().saturating_mul(word_count)];
        for row in 0..basis.rows() {
            for (coordinate, &entry) in basis.row(row).iter().enumerate() {
                if entry != 0 {
                    basis_words[row * word_count + coordinate / 64] |= 1u64 << (coordinate % 64);
                }
            }
        }
        let systematic_bases = if SYSTEMATIC && basis.rows() >= 24 {
            compile_disjoint_systematic_bases(&basis_words, basis.rows(), word_count, basis.cols())
        } else {
            Vec::new()
        };
        let information_set_count = if basis.rows() == 0 {
            0
        } else {
            systematic_bases.len() / (basis.rows() * word_count)
        };
        let systematic_row_upper_bound = systematic_bases
            .chunks_exact(word_count)
            .map(packed_weight)
            .min()
            .unwrap_or(u16::MAX);
        Ok(Self {
            basis_words: basis_words.into_boxed_slice(),
            systematic_bases: systematic_bases.into_boxed_slice(),
            coordinate_count: basis.cols() as u16,
            rank: basis.rows() as u8,
            word_count: word_count as u16,
            information_set_count: information_set_count as u16,
            systematic_row_upper_bound,
        })
    }

    #[inline]
    pub const fn coordinate_count(&self) -> usize {
        self.coordinate_count as usize
    }

    #[inline]
    pub const fn rank(&self) -> usize {
        self.rank as usize
    }

    #[inline]
    pub const fn information_set_count(&self) -> usize {
        self.information_set_count as usize
    }

    pub fn workspace(&self) -> BinaryLinearCodeWorkspace {
        BinaryLinearCodeWorkspace {
            current: vec![0; self.word_count as usize].into_boxed_slice(),
            best: vec![0; self.word_count as usize].into_boxed_slice(),
        }
    }

    pub fn minimum_nonzero_weight(&self) -> BinaryLinearWeightResult {
        self.minimum_nonzero_weight_with(&mut self.workspace())
    }

    /// Enumerate the row span exactly with no allocation in the Gray-code loop.
    pub fn minimum_nonzero_weight_with(
        &self,
        workspace: &mut BinaryLinearCodeWorkspace,
    ) -> BinaryLinearWeightResult {
        let summary = self.minimum_nonzero_weight_auto_scan(workspace);
        let Some(best_weight) = summary.weight else {
            return BinaryLinearWeightResult {
                weight: None,
                support: Box::default(),
                candidates: summary.candidates,
            };
        };
        let mut support = Vec::with_capacity(best_weight as usize);
        for coordinate in 0..self.coordinate_count() {
            if workspace.best[coordinate / 64] & (1u64 << (coordinate % 64)) != 0 {
                support.push(coordinate as u16);
            }
        }
        BinaryLinearWeightResult {
            weight: Some(best_weight),
            support: support.into_boxed_slice(),
            candidates: summary.candidates,
        }
    }

    /// Run only the allocation-free Gray-code scan, retaining the best packed
    /// support in `workspace` for optional later materialization.
    pub fn minimum_nonzero_weight_gray_scan(
        &self,
        workspace: &mut BinaryLinearCodeWorkspace,
    ) -> BinaryLinearWeightSummary {
        self.minimum_nonzero_weight_scan(workspace)
    }

    /// Select between the Gray and Brouwer--Zimmermann scans once per solve.
    pub fn minimum_nonzero_weight_auto_scan(
        &self,
        workspace: &mut BinaryLinearCodeWorkspace,
    ) -> BinaryLinearWeightSummary {
        if self.recommended_algorithm() == BinaryLinearAlgorithm::BrouwerZimmermann {
            self.minimum_nonzero_weight_brouwer_zimmermann_scan(workspace)
        } else {
            self.minimum_nonzero_weight_scan(workspace)
        }
    }

    /// Exhaustively enumerate the row span in reflected Gray-code order.
    pub fn minimum_nonzero_weight_scan(
        &self,
        workspace: &mut BinaryLinearCodeWorkspace,
    ) -> BinaryLinearWeightSummary {
        gray_scan_kernel(self, workspace)
    }

    pub fn recommended_algorithm(&self) -> BinaryLinearAlgorithm {
        let gray_candidates = (1u64 << self.rank) - 1;
        let bz_candidates = estimated_bz_candidates(
            self.rank as usize,
            self.information_set_count as usize,
            self.systematic_row_upper_bound,
        );
        // Fixed-weight mask order can toggle more than one basis row per
        // candidate.  Require a conservative 8x candidate advantage before
        // selecting it over the one-toggle Gray walk.
        if self.rank >= 24
            && self.information_set_count >= 2
            && bz_candidates.saturating_mul(8) < gray_candidates
        {
            BinaryLinearAlgorithm::BrouwerZimmermann
        } else {
            BinaryLinearAlgorithm::Gray
        }
    }

    /// Brouwer--Zimmermann enumeration over disjoint systematic information
    /// sets.  Fixed-weight masks are advanced by integer arithmetic; only rows
    /// in the mask delta are XORed, and the solve loop allocates nothing.
    pub fn minimum_nonzero_weight_brouwer_zimmermann_scan(
        &self,
        workspace: &mut BinaryLinearCodeWorkspace,
    ) -> BinaryLinearWeightSummary {
        brouwer_zimmermann_scan_kernel(self, workspace)
    }
}

#[multiversion::multiversion(
    targets("x86_64+avx+avx2+bmi1+bmi2+lzcnt+popcnt"),
    dispatcher = "indirect"
)]
fn gray_scan_kernel(
    compiled: &CompiledBinaryLinearCode,
    workspace: &mut BinaryLinearCodeWorkspace,
) -> BinaryLinearWeightSummary {
    let word_count = compiled.word_count as usize;
    assert_eq!(workspace.current.len(), word_count);
    assert_eq!(workspace.best.len(), word_count);
    workspace.current.fill(0);
    workspace.best.fill(0);
    if compiled.rank == 0 {
        return BinaryLinearWeightSummary {
            weight: None,
            candidates: 0,
        };
    }
    // At maximum width the saturated sentinel is itself a candidate weight.
    // Seed a valid witness before scanning so a tie still has its support.
    if compiled.coordinate_count == u16::MAX {
        workspace
            .best
            .copy_from_slice(&compiled.basis_words[..word_count]);
    }
    let candidate_count = (1u64 << compiled.rank) - 1;
    let mut best_weight = compiled.coordinate_count.saturating_add(1);
    let mut candidates = 0u64;
    for step in 1..=candidate_count {
        let changed_row = step.trailing_zeros() as usize;
        let basis = &compiled.basis_words[changed_row * word_count..(changed_row + 1) * word_count];
        let mut weight = 0u16;
        for (word, &toggle) in workspace.current.iter_mut().zip(basis) {
            *word ^= toggle;
            weight += word.count_ones() as u16;
        }
        candidates += 1;
        if weight < best_weight {
            best_weight = weight;
            workspace.best.copy_from_slice(&workspace.current);
            if weight == 1 {
                break;
            }
        }
    }
    BinaryLinearWeightSummary {
        weight: Some(best_weight),
        candidates,
    }
}

#[multiversion::multiversion(
    targets("x86_64+avx+avx2+bmi1+bmi2+lzcnt+popcnt"),
    dispatcher = "indirect"
)]
fn brouwer_zimmermann_scan_kernel(
    compiled: &CompiledBinaryLinearCode,
    workspace: &mut BinaryLinearCodeWorkspace,
) -> BinaryLinearWeightSummary {
    let word_count = compiled.word_count as usize;
    let rank = compiled.rank as usize;
    let information_sets = compiled.information_set_count as usize;
    assert_eq!(workspace.current.len(), word_count);
    assert_eq!(workspace.best.len(), word_count);
    workspace.current.fill(0);
    workspace.best.fill(0);
    if rank == 0 {
        return BinaryLinearWeightSummary {
            weight: None,
            candidates: 0,
        };
    }
    if information_sets == 0 {
        return compiled.minimum_nonzero_weight_scan(workspace);
    }

    // Defensive guard: compiled systematic codes cannot reach this width, but
    // the first systematic row would be a valid witness for a maximum-weight tie.
    if compiled.coordinate_count == u16::MAX {
        workspace
            .best
            .copy_from_slice(&compiled.systematic_bases[..word_count]);
    }
    let words_per_basis = rank * word_count;
    let mut best_weight = compiled.coordinate_count.saturating_add(1);
    let mut candidates = 0u64;
    for information_set in 0..information_sets {
        let basis_start = information_set * words_per_basis;
        for row in 0..rank {
            let row_start = basis_start + row * word_count;
            let candidate = &compiled.systematic_bases[row_start..row_start + word_count];
            let weight = packed_weight(candidate);
            candidates += 1;
            if weight < best_weight {
                best_weight = weight;
                workspace.best.copy_from_slice(candidate);
            }
        }
    }
    if best_weight == 1 || (information_sets as u16).saturating_mul(2) >= best_weight {
        return BinaryLinearWeightSummary {
            weight: Some(best_weight),
            candidates,
        };
    }

    let limit = 1u64 << rank;
    for level in 2..=rank {
        for information_set in 0..information_sets {
            workspace.current.fill(0);
            let basis_start = information_set * words_per_basis;
            let basis = &compiled.systematic_bases[basis_start..basis_start + words_per_basis];
            let mut previous = 0u64;
            let mut combination = (1u64 << level) - 1;
            while combination < limit {
                toggle_combination(
                    &mut workspace.current,
                    basis,
                    word_count,
                    combination ^ previous,
                );
                let weight = packed_weight(&workspace.current);
                candidates += 1;
                if weight < best_weight {
                    best_weight = weight;
                    workspace.best.copy_from_slice(&workspace.current);
                }
                previous = combination;
                combination = next_same_weight(combination);
            }
        }
        let unseen_lower_bound =
            (information_sets as u16).saturating_mul((level as u16).saturating_add(1));
        if unseen_lower_bound >= best_weight {
            break;
        }
    }
    BinaryLinearWeightSummary {
        weight: Some(best_weight),
        candidates,
    }
}

#[inline(always)]
fn packed_weight(words: &[u64]) -> u16 {
    words.iter().map(|word| word.count_ones() as u16).sum()
}

#[inline(always)]
fn next_same_weight(value: u64) -> u64 {
    let lowest = value & value.wrapping_neg();
    let ripple = value.wrapping_add(lowest);
    (((ripple ^ value) >> 2) >> lowest.trailing_zeros()) | ripple
}

fn estimated_bz_candidates(rank: usize, information_sets: usize, upper_bound: u16) -> u64 {
    if rank == 0 || information_sets == 0 || upper_bound == u16::MAX {
        return u64::MAX;
    }
    let maximum_level = usize::from(upper_bound.saturating_sub(1))
        .checked_div(information_sets)
        .unwrap_or(0)
        .max(1)
        .min(rank);
    let mut combinations = 0u64;
    for level in 1..=maximum_level {
        combinations = combinations.saturating_add(binomial_saturating(rank, level));
    }
    combinations.saturating_mul(information_sets as u64)
}

fn binomial_saturating(n: usize, k: usize) -> u64 {
    let k = k.min(n - k);
    let mut value = 1u128;
    for index in 0..k {
        value = value * (n - index) as u128 / (index + 1) as u128;
    }
    value.min(u128::from(u64::MAX)) as u64
}

fn compile_disjoint_systematic_bases(
    canonical: &[u64],
    rank: usize,
    word_count: usize,
    coordinate_count: usize,
) -> Vec<u64> {
    const MAX_SYSTEMATIC_WORDS: usize = 1 << 20;

    let mut used = vec![false; coordinate_count];
    let mut compiled = Vec::new();
    loop {
        if compiled
            .len()
            .saturating_add(rank.saturating_mul(word_count))
            > MAX_SYSTEMATIC_WORDS
        {
            break;
        }
        let (basis, pivots) = systematic_basis(
            canonical,
            rank,
            word_count,
            (0..coordinate_count).filter(|&coordinate| !used[coordinate]),
        );
        if pivots.len() != rank {
            break;
        }
        for pivot in pivots {
            used[pivot] = true;
        }
        compiled.extend_from_slice(&basis);
    }
    compiled
}

fn systematic_basis(
    canonical: &[u64],
    rank: usize,
    word_count: usize,
    order: impl Clone + Iterator<Item = usize>,
) -> (Vec<u64>, Vec<usize>) {
    let mut basis = canonical.to_vec();
    let mut pivots = Vec::with_capacity(rank);
    for pivot_row in 0..rank {
        let found = order.clone().find_map(|coordinate| {
            (pivot_row..rank)
                .find(|&row| packed_bit(&basis, row, word_count, coordinate))
                .map(|row| (row, coordinate))
        });
        let Some((found_row, pivot_coordinate)) = found else {
            break;
        };
        systematic_pivot(
            &mut basis,
            rank,
            word_count,
            pivot_row,
            found_row,
            pivot_coordinate,
        );
        pivots.push(pivot_coordinate);
    }
    (basis, pivots)
}

#[inline(always)]
fn systematic_pivot(
    basis: &mut [u64],
    rank: usize,
    word_count: usize,
    pivot_row: usize,
    found_row: usize,
    pivot_coordinate: usize,
) {
    if found_row != pivot_row {
        for word in 0..word_count {
            basis.swap(found_row * word_count + word, pivot_row * word_count + word);
        }
    }
    for row in 0..rank {
        if row == pivot_row || !packed_bit(basis, row, word_count, pivot_coordinate) {
            continue;
        }
        for word in 0..word_count {
            let pivot = basis[pivot_row * word_count + word];
            basis[row * word_count + word] ^= pivot;
        }
    }
}

#[inline(always)]
fn toggle_combination(current: &mut [u64], basis: &[u64], word_count: usize, mut changed: u64) {
    while changed != 0 {
        let row = changed.trailing_zeros() as usize;
        changed &= changed - 1;
        let row_start = row * word_count;
        for (word, &toggle) in current
            .iter_mut()
            .zip(&basis[row_start..row_start + word_count])
        {
            *word ^= toggle;
        }
    }
}

#[inline(always)]
fn packed_bit(words: &[u64], row: usize, word_count: usize, coordinate: usize) -> bool {
    words[row * word_count + coordinate / 64] & (1u64 << (coordinate % 64)) != 0
}

/// Prepared weight-bounded enumeration of an affine binary coset.
///
/// The two systematic information sets may overlap. Each actual information
/// coordinate assignment within its cap is visited, including the zero mask.
/// Construction checks the covering inequality and the full traversal budget.
#[derive(Clone, Debug)]
pub struct BinaryAffineCode {
    bases: Box<[u64]>,
    centers: Box<[u64]>,
    information_sets: [Box<[u16]>; 2],
    rank: u8,
    words: u16,
    target: u16,
    caps: [u8; 2],
    candidates: u64,
    work_bound: u64,
}

/// Plain resumable position in the fixed-weight walk. Workers own their cursor.
#[repr(C)]
#[derive(Clone, Debug, Default)]
pub struct BinaryAffineCursor {
    mask: u64,
    previous: u64,
    candidates: u64,
    level: u8,
    set: u8,
    seen: bool,
    padding: [u8; 5],
}
const _: () =
    assert!(size_of::<BinaryAffineCursor>() == 32 && align_of::<BinaryAffineCursor>() == 8);

impl BinaryAffineCursor {
    pub fn candidates(&self) -> u64 {
        self.candidates
    }
    pub fn seen_bounded_vector(&self) -> bool {
        self.seen
    }
}

impl BinaryAffineCode {
    /// Find two systematic sets using at most 64 deterministic column orders.
    /// Failure is an admission refusal, not a statement about the code.
    pub fn compile(
        generator: &Matrix,
        offset: &[u64],
        target: u16,
        overlap: usize,
        work: u64,
    ) -> Result<Self, BinaryLinearCodeError> {
        use std::hash::{Hash, Hasher};
        let compiled =
            BinaryLinearCodePreparation::<63, 65535>::new(BinaryLinearPreparation::GrayOnly)?;
        let packed = compiled.compile(&compiled.admit(generator)?)?;
        let rank = packed.rank();
        for trial in 0..64u64 {
            let mut order: Vec<_> = (0..packed.coordinate_count()).collect();
            if trial != 0 {
                order.sort_by_cached_key(|&coordinate| {
                    let mut hash = std::collections::hash_map::DefaultHasher::new();
                    (trial, coordinate).hash(&mut hash);
                    hash.finish()
                });
            }
            let (first_basis, first) = systematic_basis(
                &packed.basis_words,
                rank,
                packed.word_count as usize,
                order.iter().copied(),
            );
            if first.len() != rank {
                continue;
            }
            order.sort_by_key(|c| first.contains(c));
            let (second_basis, second) = systematic_basis(
                &packed.basis_words,
                rank,
                packed.word_count as usize,
                order.iter().copied(),
            );
            if second.len() != rank || first.iter().filter(|c| second.contains(c)).count() > overlap
            {
                continue;
            }
            let sets = [
                first.iter().map(|&c| c as u16).collect::<Vec<_>>(),
                second.iter().map(|&c| c as u16).collect::<Vec<_>>(),
            ];
            let mut bases = first_basis;
            bases.extend(second_basis);
            return Self::finish(
                packed,
                offset,
                target,
                [
                    sets[0].clone().into_boxed_slice(),
                    sets[1].clone().into_boxed_slice(),
                ],
                bases,
                work,
            );
        }
        Err(BinaryLinearCodeError::InformationSetsUnavailable)
    }

    /// Check supplied pivot coordinates, derive both bases and center the coset.
    pub fn compile_with_information_sets(
        generator: &Matrix,
        offset: &[u64],
        target: u16,
        sets: [&[u16]; 2],
        work: u64,
    ) -> Result<Self, BinaryLinearCodeError> {
        let plan =
            BinaryLinearCodePreparation::<63, 65535>::new(BinaryLinearPreparation::GrayOnly)?;
        let packed = plan.compile(&plan.admit(generator)?)?;
        let rank = packed.rank();
        let coordinates = packed.coordinate_count();
        let words = packed.word_count as usize;
        let mut bases = Vec::with_capacity(2 * rank * words);
        for set in sets {
            if set.len() != rank
                || set
                    .iter()
                    .enumerate()
                    .any(|(j, &c)| c as usize >= coordinates || set[..j].contains(&c))
            {
                return Err(BinaryLinearCodeError::InvalidAffinePreparation);
            }
            let (basis, pivots) = systematic_basis(
                &packed.basis_words,
                rank,
                words,
                set.iter().map(|&c| c as usize),
            );
            if !pivots.iter().copied().eq(set.iter().map(|&c| c as usize)) {
                return Err(BinaryLinearCodeError::InvalidAffinePreparation);
            }
            bases.extend(basis);
        }
        Self::finish(
            packed,
            offset,
            target,
            [sets[0].into(), sets[1].into()],
            bases,
            work,
        )
    }

    fn finish(
        packed: CompiledBinaryLinearCode,
        offset: &[u64],
        target: u16,
        sets: [Box<[u16]>; 2],
        bases: Vec<u64>,
        work: u64,
    ) -> Result<Self, BinaryLinearCodeError> {
        let rank = packed.rank();
        let coordinates = packed.coordinate_count();
        let words = packed.word_count as usize;
        if offset.len() != words
            || (!coordinates.is_multiple_of(64) && offset[words - 1] >> (coordinates % 64) != 0)
            || target as usize > coordinates
        {
            return Err(BinaryLinearCodeError::InvalidAffinePreparation);
        }
        let mut centers = vec![0u64; 2 * words];
        for (index, set) in sets.iter().enumerate() {
            let center = &mut centers[index * words..(index + 1) * words];
            for (v, &o) in center.iter_mut().zip(offset) {
                *v = o;
            }
            for (j, &c) in set.iter().enumerate() {
                if offset[c as usize / 64] >> (c % 64) & 1 != 0 {
                    toggle_combination(
                        center,
                        &bases[index * rank * words..(index + 1) * rank * words],
                        words,
                        1u64 << j,
                    );
                }
            }
        }
        let overlap = sets[0].iter().filter(|c| sets[1].contains(c)).count();
        // If the target covers the whole information set, one exhaustive set
        // suffices; otherwise balance caps so an unseen vector exceeds target.
        let sum = target as usize + overlap;
        let caps = if rank == 0 {
            [0, 0]
        } else if target as usize >= rank {
            [rank as u8, 0]
        } else {
            [(sum / 2) as u8, (sum - sum / 2).saturating_sub(1) as u8]
        };
        if caps.iter().any(|&c| c as usize > rank)
            || (rank != 0
                && caps[0] as usize != rank
                && caps[0] as usize + caps[1] as usize + 2 <= target as usize + overlap)
        {
            return Err(BinaryLinearCodeError::InvalidAffinePreparation);
        }
        let candidates = caps
            .iter()
            .try_fold(0u64, |n, &cap| {
                (0..=cap as usize).try_fold(n, |n, l| n.checked_add(binomial_saturating(rank, l)))
            })
            .ok_or(BinaryLinearCodeError::WorkBound)?;
        let work_bound = candidates
            .checked_mul((2 * rank + 1) as u64)
            .and_then(|v| v.checked_mul(words as u64))
            .and_then(|v| v.checked_add((2 * (rank + 1) * words) as u64))
            .ok_or(BinaryLinearCodeError::WorkBound)?;
        if work_bound > work {
            return Err(BinaryLinearCodeError::WorkBound);
        }
        Ok(Self {
            bases: bases.into_boxed_slice(),
            centers: centers.into_boxed_slice(),
            information_sets: sets,
            rank: rank as u8,
            words: words as u16,
            target,
            caps,
            candidates,
            work_bound,
        })
    }
    pub fn information_sets(&self) -> [&[u16]; 2] {
        [&self.information_sets[0], &self.information_sets[1]]
    }
    pub fn caps(&self) -> [u8; 2] {
        self.caps
    }
    pub fn candidate_bound(&self) -> u64 {
        self.candidates
    }
    pub fn work_bound(&self) -> u64 {
        self.work_bound
    }
    pub fn workspace(&self) -> BinaryLinearCodeWorkspace {
        BinaryLinearCodeWorkspace {
            current: vec![0; self.words as usize].into_boxed_slice(),
            best: vec![0; self.words as usize].into_boxed_slice(),
        }
    }
    /// Continue after the last yielded vector without revisiting its mask.
    /// A failed caller-side lift can resume this same cursor. None means the
    /// admitted walk is exhausted; inspect `seen_bounded_vector` before proof.
    pub fn next(
        &self,
        cursor: &mut BinaryAffineCursor,
        workspace: &mut BinaryLinearCodeWorkspace,
    ) -> Option<u16> {
        let words = self.words as usize;
        assert_eq!(workspace.current.len(), words);
        while cursor.set < 2 {
            let set = cursor.set as usize;
            let rank = self.rank as usize;
            if cursor.level > self.caps[set] {
                cursor.set += 1;
                cursor.level = 0;
                cursor.mask = 0;
                cursor.previous = 0;
                continue;
            }
            if cursor.previous == 0 {
                for (v, &c) in workspace
                    .current
                    .iter_mut()
                    .zip(&self.centers[set * words..(set + 1) * words])
                {
                    *v = c;
                }
            }
            let mask = cursor.mask;
            toggle_combination(
                &mut workspace.current,
                &self.bases[set * rank * words..(set + 1) * rank * words],
                words,
                mask ^ cursor.previous,
            );
            cursor.candidates += 1;
            cursor.previous = mask;
            if cursor.level == 0 {
                cursor.level = 1;
                cursor.mask = 1;
                cursor.previous = 0;
            } else {
                cursor.mask = next_same_weight(mask);
                if cursor.mask >= 1u64 << rank {
                    cursor.level += 1;
                    cursor.mask = if cursor.level <= self.rank {
                        (1u64 << cursor.level) - 1
                    } else {
                        0
                    };
                    cursor.previous = 0;
                }
            }
            let weight = packed_weight(&workspace.current);
            if weight <= self.target {
                cursor.seen = true;
                return Some(weight);
            }
        }
        None
    }
}
impl BinaryLinearCodeWorkspace {
    /// Last yielded affine vector, valid until the next cursor operation.
    pub fn affine_candidate(&self) -> &[u64] {
        &self.current
    }
}

#[cfg(test)]
mod tests;
