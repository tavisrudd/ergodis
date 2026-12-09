//! Complete small parity encodings with source-clause certificates.
//!
//! Recognition is conservative: every original clause must belong to a
//! complete XOR group, be tautological, or contain a recognized member.
//! Admission and replay read the same `Cnf`, so they share its trusted base;
//! [`verify_parity`] names that code and why sharing it is acceptable.

use super::{bucket_by_key, StructuredSatError};
use crate::matrix::PackedBinaryReducer;
use ergodis_sat::cnf::Cnf;
use ergodis_sat::outcome::Dimensions;
use ergodis_sat::plan::{append_fixed, append_literals};
use serde::{Deserialize, Serialize};

#[macro_use]
mod clauses;
mod affine;
mod partial;
pub use affine::{
    reduce_affine_rows, reduce_parity_rows, AffineReduction, AffineReductionMode, ParityReduction,
    ReductionWork,
};
pub use partial::{recognize_parity_part, ParityPart};

/// Resource budgets apply before workspace construction, not during elimination.
#[derive(Clone, Copy, Debug)]
pub struct ParityLimits {
    pub input_bytes: usize,
    pub workspace_bytes: usize,
}

impl Default for ParityLimits {
    fn default() -> Self {
        Self {
            input_bytes: 64 << 20,
            workspace_bytes: 512 << 20,
        }
    }
}

impl ParityLimits {
    /// Preserve header admission precedence when the command's one parse fails.
    /// The dimensions come from that parse, never from another input scan.
    pub fn classify_parse_error(
        self,
        error: ergodis_sat::outcome::ParseError,
        source_bytes: usize,
    ) -> StructuredSatError {
        use ergodis_sat::outcome::{ParseError, Refusal, Resource};
        if let ParseError::Malformed {
            dimensions: Some(Dimensions { variables, clauses }),
        }
        | ParseError::Refused {
            refusal: _,
            dimensions: Some(Dimensions { variables, clauses }),
        } = &error
        {
            if *clauses as usize <= source_bytes
                && (*variables >= u32::from(u16::MAX)
                    || (*clauses as u128) * CLAUSE_WORKSPACE_BYTES as u128
                        > self.workspace_bytes as u128)
            {
                let (resource, limit) = if *variables >= u32::from(u16::MAX) {
                    (Resource::Variables, u64::from(u16::MAX) - 1)
                } else {
                    (Resource::WorkspaceBytes, self.workspace_bytes as u64)
                };
                return Refusal::Capacity { resource, limit }.into();
            }
        }
        error.into()
    }
}

/// Cold certificate descriptor; support IDs are one-based, ascending, and padded
/// with zero. Clause ordinals occupy the corresponding range in `clause_ids`.
#[repr(C)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParityRow {
    pub support: [u32; 8],
    pub clause_start: u32,
    pub width: u8,
    pub rhs: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParityWitness {
    Sat {
        assignment: Box<[u64]>,
    },
    Unsat {
        rows: Box<[ParityRow]>,
        clause_ids: Box<[u32]>,
    },
}

/// Complete answer in memory. Serialization and independent checking are cold
/// operations and are never part of certificate construction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParityCertificate {
    pub variables: u32,
    pub clauses: u32,
    pub witness: ParityWitness,
}

/// Whether an UNSAT result must include a replayable contradiction certificate.
#[derive(Clone, Copy, Debug, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ParityProofMode {
    #[default]
    Certified,
    ProofFree,
}

/// A checked assignment/certificate, or an explicitly uncertified UNSAT verdict.
/// Uncertified verdicts contain no refutation and cannot be passed to
/// [`verify_parity`]. A proof-free SAT result still contains a clause-checked
/// assignment in `Certified`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum ParityDecision {
    Certified(ParityCertificate),
    UncertifiedUnsat { variables: u32, clauses: u32 },
}

impl ParityDecision {
    fn into_certificate(self) -> Result<ParityCertificate, StructuredSatError> {
        match self {
            Self::Certified(certificate) => Ok(certificate),
            Self::UncertifiedUnsat { .. } => Err(StructuredSatError::Certificate),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct ParityWork {
    pub rows: u32,
    /// Rank of the rows the reverse decision inserted: all rows when the
    /// system is consistent, and on a contradiction only the rows from the
    /// contradicting one onward, excluding the contradiction itself.
    pub rank: u32,
    pub residual_clauses: u64,
    pub subsumption_comparisons: u64,
    pub(crate) row_additions: u64,
    pub(crate) coefficient_word_updates: u64,
    pub(crate) provenance_word_updates: u64,
}

impl ParityWork {
    fn add_elimination<const TRACK_LABELS: bool>(
        &mut self,
        reducer: &PackedBinaryReducer<0, TRACK_LABELS>,
    ) {
        self.row_additions += reducer.row_additions;
        self.coefficient_word_updates += reducer.coefficient_word_updates;
        self.provenance_word_updates += reducer.provenance_word_updates;
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ClauseRecord {
    support: [u16; 8],
    ordinal: u32,
    width: u8,
    mask: u8,
    _pad: [u8; 2],
}

const _: () = assert!(std::mem::size_of::<ClauseRecord>() == 24);
const _: () = assert!(std::mem::align_of::<ClauseRecord>() == 4);

impl ClauseRecord {
    #[inline(always)]
    fn literal(&self, index: usize) -> i32 {
        self.support[index] as i32 * if self.mask & (1 << index) == 0 { 1 } else { -1 }
    }
}

// Per declared clause: recognition records, original and selected certificate
// rows/ordinals, and the membership table. Dense matrices are budgeted separately.
// The fixed 32-byte allowance covers a 24-byte record and eight bytes of
// bucket scratch per clause, independently of storage padding.
const CLAUSE_WORKSPACE_BYTES: usize = 32
    + 2 * std::mem::size_of::<ParityRow>()
    + 2 * std::mem::size_of::<u32>()
    + std::mem::size_of::<bool>();

/// Decide an admitted affine CNF. A clean miss is not a SAT verdict. The input
/// slice must remain the authoritative original CNF for subsequent replay.
/// SAT assignments are clause-checked; UNSAT is returned without independent
/// replay. Use [`verify_parity`] to check a returned refutation.
///
/// Deferring provenance admits SAT inputs that the eager workspace rejected
/// for capacity. Certified UNSAT can complete decision elimination and then
/// return [`StructuredSatError::Capacity`] if its proof workspace exceeds the
/// budget.
pub fn certify_parity(
    input: &Cnf<'_>,
    limits: ParityLimits,
) -> Result<Option<ParityCertificate>, StructuredSatError> {
    certify_parity_impl::<false, true>(input, limits, &mut ignore_algebra_stage)
        .and_then(|(decision, _)| decision.map(ParityDecision::into_certificate).transpose())
}

/// The same packed solve, with admission, rank and word-update counters.
pub fn certify_parity_counted(
    input: &Cnf<'_>,
    limits: ParityLimits,
) -> Result<(Option<ParityCertificate>, ParityWork), StructuredSatError> {
    let (decision, work) =
        certify_parity_impl::<true, true>(input, limits, &mut ignore_algebra_stage)?;
    Ok((
        decision.map(ParityDecision::into_certificate).transpose()?,
        work,
    ))
}

/// Decide an admitted affine CNF with explicit proof policy. Certified mode
/// preserves [`certify_parity`] certificates. Proof-free UNSAT is uncertified;
/// SAT always returns an assignment checked against every original clause.
pub fn decide_parity(
    input: &Cnf<'_>,
    limits: ParityLimits,
    mode: ParityProofMode,
) -> Result<Option<ParityDecision>, StructuredSatError> {
    match mode {
        ParityProofMode::Certified => {
            certify_parity_impl::<false, true>(input, limits, &mut ignore_algebra_stage)
        }
        ParityProofMode::ProofFree => {
            certify_parity_impl::<false, false>(input, limits, &mut ignore_algebra_stage)
        }
    }
    .map(|(decision, _)| decision)
}

/// The same decision with counted coefficient and provenance word updates.
/// Certified UNSAT counts the reverse decision and labelled proof recovery.
pub fn decide_parity_counted(
    input: &Cnf<'_>,
    limits: ParityLimits,
    mode: ParityProofMode,
) -> Result<(Option<ParityDecision>, ParityWork), StructuredSatError> {
    match mode {
        ParityProofMode::Certified => {
            certify_parity_impl::<true, true>(input, limits, &mut ignore_algebra_stage)
        }
        ParityProofMode::ProofFree => {
            certify_parity_impl::<true, false>(input, limits, &mut ignore_algebra_stage)
        }
    }
}

/// Diagnostic entry point with an extra internal clock; use [`decide_parity`]
/// for ordinary production decisions.
///
/// The diagnostic covers matrix construction, elimination and back-substitution
/// or proof recovery, after recognition. SAT clause checks and certificate
/// assembly are excluded. The ordinary decision entry point has no clock calls.
pub fn decide_parity_profiled(
    input: &Cnf<'_>,
    limits: ParityLimits,
    mode: ParityProofMode,
) -> Result<(Option<ParityDecision>, Option<std::time::Duration>), StructuredSatError> {
    let mut start = None;
    let mut elapsed = None;
    let mut observe = |begin| {
        if begin {
            start = Some(std::time::Instant::now());
        } else if let Some(start) = start.take() {
            elapsed = Some(start.elapsed());
        }
    };
    let (decision, _) = match mode {
        ParityProofMode::Certified => {
            certify_parity_impl::<false, true>(input, limits, &mut observe)
        }
        ParityProofMode::ProofFree => {
            certify_parity_impl::<false, false>(input, limits, &mut observe)
        }
    }?;
    Ok((decision, elapsed))
}

fn ignore_algebra_stage(_: bool) {}

/// The widest system, in coefficient words, that keeps variable order and
/// full-width row operations without taking the occurrence census.
const VARIABLE_ORDER_MAXIMUM_WORDS: usize = 8;

// Call the spanned or full elimination directly, so each instantiation sees
// its constant arguments.
macro_rules! eliminate {
    ($spanned:expr, $count:ident, $labels:literal, $($argument:expr),+ $(,)?) => {
        if $spanned {
            eliminate_parity_rows::<$count, $labels, true>($($argument),+)
        } else {
            eliminate_parity_rows::<$count, $labels, false>($($argument),+)
        }
    };
}

// Expand the same implementation under distinct names so the checked entry's
// monomorphizations and symbol identities remain stable.
macro_rules! parity_implementation {
    ($name:ident, $check:literal) => {
        fn $name<const COUNT: bool, const CERTIFY: bool>(
            input: &Cnf<'_>,
            limits: ParityLimits,
            algebra: &mut impl FnMut(bool),
        ) -> Result<(Option<ParityDecision>, ParityWork), StructuredSatError> {
            if input.source().bytes().len() > limits.input_bytes {
                return Err(StructuredSatError::Capacity);
            }
            let Dimensions { variables, clauses } = input.dimensions();
            let n = variables as usize;
            if n >= usize::from(u16::MAX) {
                return if narrow_clauses_are_uncovered(input, limits)? {
                    Ok((None, ParityWork::default()))
                } else {
                    Err(StructuredSatError::Capacity)
                };
            }
            // Records, row descriptors, ordinal pools, and a clause membership bitmap.
            check_bytes(
                clauses as usize,
                CLAUSE_WORKSPACE_BYTES,
                limits.workspace_bytes,
            )?;
            let mut records = Vec::with_capacity(clauses as usize);
            {
                #[cfg(test)]
                let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
                for (ordinal, clause) in (0..).zip(input.view().clauses()) {
                    if let Some(literals) = clause {
                        if literals.len() <= 8 {
                            let record = clause_record!(literals, ordinal);
                            append_fixed(&mut records, &[record])
                                .map_err(StructuredSatError::from)?;
                        }
                    }
                }
            }
            let mut rows = Vec::with_capacity(records.len());
            let mut clause_ids = Vec::with_capacity(records.len());
            let mut covered = vec![false; clauses as usize];
            let mut scratch = vec![0_u32; records.len().min(usize::from(u16::MAX)) * 2];
            group_clauses(
                &mut records,
                &mut rows,
                &mut clause_ids,
                &mut covered,
                &mut scratch,
            );
            let mut work = ParityWork {
                rows: rows.len() as u32,
                ..Default::default()
            };
            records.retain(|record| covered[record.ordinal as usize]);
            // One retained record per original clause proves complete coverage already.
            if records.len() != clauses as usize
                && !check_coverage(input, &records, &covered, &mut work, |_| true)?
            {
                return Ok((None, work));
            }
            let m = rows.len();
            if m > usize::from(u16::MAX) {
                return Err(StructuredSatError::Capacity);
            }
            let maximum_rows = m.min(n + 1);
            let wide = (n + 1).div_ceil(64) > VARIABLE_ORDER_MAXIMUM_WORDS;
            let records_bytes = (clauses as usize)
                .checked_mul(CLAUSE_WORKSPACE_BYTES)
                .ok_or(StructuredSatError::Capacity)?;
            // The census counts into the grouping scratch, or into a table of
            // its own when the scratch is shorter than the variable range.
            let spare_count_bytes = if wide && scratch.len() <= n {
                (n + 1) * 4
            } else {
                0
            };
            algebra(true);
            check_elimination_workspace(
                n,
                m,
                0,
                records_bytes + spare_count_bytes,
                limits.workspace_bytes,
                false,
            )?;
            let mut spare_counts = Vec::new();
            let counts: &mut [u32] = if !wide {
                &mut []
            } else if scratch.len() > n {
                &mut scratch
            } else {
                spare_counts = vec![0; n + 1];
                &mut spare_counts
            };
            let reorder = wide && ColumnOrder::census(&rows, n, counts);
            // The reordered path is charged its tables and row bounds only
            // when it is taken.
            let records_bytes = if reorder {
                let bytes = records_bytes + ColumnOrder::workspace_bytes(n, m);
                check_elimination_workspace(n, m, 0, bytes, limits.workspace_bytes, true)?;
                bytes
            } else {
                records_bytes
            };
            let mut order = reorder.then(|| ColumnOrder::by_occurrence(&mut rows, n, counts));
            drop(spare_counts);
            drop(scratch);
            // The reordered and spanned path is chosen once, here.
            let spanned = order.is_some();
            let mut reducer = if spanned {
                PackedBinaryReducer::<0, false>::new_spanned(n + 1, maximum_rows, 0)
            } else {
                PackedBinaryReducer::<0, false>::new(n + 1, maximum_rows, 0)
            }
            .map_err(|_| StructuredSatError::Capacity)?;
            let mut assignment = vec![0_u64; n.div_ceil(64)];
            let contradiction = eliminate!(
                spanned,
                COUNT,
                false,
                &rows,
                n,
                &mut reducer,
                &mut [],
                &mut assignment,
            )?;
            work.rank = reducer.rank() as u32 - u32::from(contradiction.is_some());
            work.add_elimination(&reducer);
            let witness = if let Some(first) = contradiction {
                if !CERTIFY {
                    algebra(false);
                    return Ok((
                        Some(ParityDecision::UncertifiedUnsat { variables, clauses }),
                        work,
                    ));
                }
                drop(reducer);
                // The reverse decision stopped at its first contradiction, so
                // the rows it inserted refute together. Labels over just those
                // rows recover the refuting combination.
                let used = m - first;
                let label_words = used.div_ceil(64);
                check_elimination_workspace(
                    n,
                    used,
                    label_words,
                    records_bytes,
                    limits.workspace_bytes,
                    spanned,
                )?;
                let mut reducer = if spanned {
                    PackedBinaryReducer::<0>::new_spanned(n + 1, used.min(n + 1), label_words)
                } else {
                    PackedBinaryReducer::<0>::new(n + 1, used.min(n + 1), label_words)
                }
                .map_err(|_| StructuredSatError::Capacity)?;
                let mut selected = vec![0_u64; label_words];
                if eliminate!(
                    spanned,
                    COUNT,
                    true,
                    &rows[first..],
                    n,
                    &mut reducer,
                    &mut selected,
                    &mut [],
                )? != Some(0)
                {
                    return Err(StructuredSatError::Certificate);
                }
                work.add_elimination(&reducer);
                if let Some(order) = order.take() {
                    order.restore(&mut rows);
                }
                algebra(false);
                let mut selected_rows = Vec::with_capacity(used);
                let mut selected_clauses = Vec::with_capacity(clause_ids.len());
                select_rows(
                    &rows[first..],
                    &clause_ids,
                    &selected,
                    &mut selected_rows,
                    &mut selected_clauses,
                );
                ParityWitness::Unsat {
                    rows: selected_rows.into_boxed_slice(),
                    clause_ids: selected_clauses.into_boxed_slice(),
                }
            } else {
                if let Some(order) = order.take() {
                    order.scatter(&mut assignment);
                }
                algebra(false);
                if $check && records.len() == clauses as usize {
                    check_record_assignment(&records, &assignment)?;
                } else if $check {
                    check_assignment(input, &assignment)?;
                }
                ParityWitness::Sat {
                    assignment: assignment.into_boxed_slice(),
                }
            };
            Ok((
                Some(ParityDecision::Certified(ParityCertificate {
                    variables,
                    clauses,
                    witness,
                })),
                work,
            ))
        }
    };
}
parity_implementation!(certify_parity_impl, true);
parity_implementation!(candidate_parity_impl, false);

/// Return an unchecked, proof-free candidate. The caller must check SAT
/// assignments against the original CNF before reporting an answer. UNSAT is
/// uncertified and must be labelled accordingly.
pub fn parity_candidate(
    input: &Cnf<'_>,
    limits: ParityLimits,
) -> Result<super::candidate::Candidate, StructuredSatError> {
    use super::candidate::Candidate;
    let (decision, _) =
        candidate_parity_impl::<false, false>(input, limits, &mut ignore_algebra_stage)?;
    Ok(match decision {
        Some(ParityDecision::Certified(ParityCertificate {
            variables,
            witness: ParityWitness::Sat { assignment },
            ..
        })) => Candidate::Sat(
            (0..variables as usize)
                .map(|i| ((assignment[i / 64] >> (i % 64)) & 1) as u8)
                .collect(),
        ),
        Some(ParityDecision::UncertifiedUnsat { .. }) => Candidate::Unsat,
        None => Candidate::Miss,
        Some(ParityDecision::Certified(_)) => return Err(StructuredSatError::Certificate),
    })
}

// The first pass has no labels. A certified contradiction gets a separately
// prepared label pool over the rows the decision used, after releasing the
// first coefficient basis.
fn check_elimination_workspace(
    variables: usize,
    rows: usize,
    label_words: usize,
    records_bytes: usize,
    budget: usize,
    spanned: bool,
) -> Result<(), StructuredSatError> {
    let coefficient_words = (variables + 1).div_ceil(64);
    let maximum_rows = rows.min(variables + 1);
    let required = maximum_rows
        .checked_mul(coefficient_words + label_words)
        .and_then(|words| {
            words.checked_add(2 * coefficient_words + label_words + variables.div_ceil(64))
        })
        .and_then(|words| words.checked_mul(8))
        .and_then(|bytes| {
            let bounds = if spanned { maximum_rows } else { 0 };
            bytes.checked_add((variables + 1 + maximum_rows + bounds).checked_mul(4)?)
        })
        .and_then(|bytes| bytes.checked_add(records_bytes))
        .ok_or(StructuredSatError::Capacity)?;
    if required > budget {
        return Err(StructuredSatError::Capacity);
    }
    Ok(())
}

// Decision and proof recovery share row packing and reduction. Rows are
// inserted in reverse order. A pass stops at its first contradiction and
// returns that row's index; its reduced label is left in `label`. A consistent
// unlabelled pass writes the assignment.
// The wide clone also requires BW, VL and VPOPCNTDQ. AVX-512F alone does not
// select it; CPUs meeting the AVX2 target use that fallback instead.
#[multiversion::multiversion(
    targets(
        "x86_64+avx+avx2+avx512f+avx512bw+avx512vl+avx512vpopcntdq+bmi1+bmi2+lzcnt+popcnt",
        "x86_64+avx+avx2+bmi1+bmi2+lzcnt+popcnt"
    ),
    dispatcher = "direct"
)]
fn eliminate_parity_rows<const COUNT: bool, const TRACK_LABELS: bool, const SPAN: bool>(
    rows: &[ParityRow],
    variables: usize,
    reducer: &mut PackedBinaryReducer<0, TRACK_LABELS>,
    label: &mut [u64],
    assignment: &mut [u64],
) -> Result<Option<usize>, StructuredSatError> {
    #[cfg(test)]
    let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    // Materialize one zero block so short label resets remain fixed-width
    // vector stores rather than runtime-length library calls.
    let zero_block = if TRACK_LABELS {
        std::hint::black_box([0_u64; 4])
    } else {
        [0; 4]
    };
    for i in (0..rows.len()).rev() {
        let row = &rows[i];
        let source = reducer.insertion_row();
        if TRACK_LABELS {
            let (blocks, tail) = label.as_chunks_mut::<4>();
            blocks.fill(zero_block);
            for (word, zero) in tail.iter_mut().zip(zero_block) {
                *word = zero;
            }
            label[i / 64] = 1_u64 << (i % 64);
        }
        // The right-hand side shares the final word; `begin..end` covers the
        // others.
        let (mut begin, mut end) = (usize::MAX, 0);
        for &variable in &row.support[..usize::from(row.width)] {
            let bit = variable as usize - 1;
            source[bit / 64] |= 1_u64 << (bit % 64);
            if SPAN {
                begin = begin.min(bit / 64);
                end = end.max(bit / 64 + 1);
            }
        }
        source[variables / 64] |= u64::from(row.rhs) << (variables % 64);
        let end = end.min(variables / 64);
        let begin = begin.min(end);
        let inserted = multiversion::target::match_target! {
            "x86_64+avx512f" => {
                // SAFETY: this arm exists only in the AVX-512F specialization.
                unsafe { reducer.insert_prepared_simd::<COUNT, 8, SPAN>(label, begin, end) }
            },
            "x86_64+avx2" => {
                // SAFETY: this arm exists only in the AVX2 specialization.
                unsafe { reducer.insert_prepared_simd::<COUNT, 4, SPAN>(label, begin, end) }
            },
            _ => reducer.insert_prepared::<COUNT, SPAN>(label, begin, end),
        };
        if inserted.map_err(|_| StructuredSatError::Capacity)?
            && reducer.pivot_to_row_for_column(variables).is_some()
        {
            return Ok(Some(i));
        }
    }
    if !TRACK_LABELS {
        reducer.affine_assignment::<SPAN>(variables, assignment);
    }
    Ok(None)
}

/// Packed columns in ascending order of occurrence count, stable by variable.
/// Variables that occur in few rows, such as encoding auxiliaries, become early
/// pivots, which keeps reduced rows short on banded and circulant systems.
struct ColumnOrder {
    /// The one-based variable of each zero-based column.
    variable_of: Box<[u32]>,
}

impl ColumnOrder {
    /// Upper bound on the occurrence counts, inverse table, column starts and
    /// witness buffer bytes.
    fn workspace_bytes(variables: usize, rows: usize) -> usize {
        (2 * variables + rows + 3) * 4 + variables.div_ceil(64) * 8
    }

    /// Count occurrences into `counts`, indexed by variable, and report whether
    /// ascending occurrence order differs from variable order.
    fn census(rows: &[ParityRow], variables: usize, counts: &mut [u32]) -> bool {
        let counts = &mut counts[..=variables];
        counts.fill(0);
        for row in rows {
            for &variable in &row.support[..usize::from(row.width)] {
                counts[variable as usize] += 1;
            }
        }
        !counts[1..].is_sorted()
    }

    /// Rename row supports to one-based columns in ascending occurrence order,
    /// stable by variable, from the counts left by [`Self::census`].
    fn by_occurrence(rows: &mut [ParityRow], variables: usize, counts: &mut [u32]) -> Self {
        // The counts become each variable's one-based column.
        let column = &mut counts[..=variables];
        let maximum = column.iter().copied().max().unwrap_or(0) as usize;
        let mut starts = vec![0_u32; maximum + 1];
        for &count in &column[1..] {
            starts[count as usize] += 1;
        }
        let mut total = 0;
        for start in &mut starts {
            let count = *start;
            *start = total;
            total += count;
        }
        let mut variable_of = vec![0_u32; variables].into_boxed_slice();
        for variable in 1..=variables {
            let next = &mut starts[column[variable] as usize];
            variable_of[*next as usize] = variable as u32;
            column[variable] = *next + 1;
            *next += 1;
        }
        for row in rows.iter_mut() {
            for variable in &mut row.support[..usize::from(row.width)] {
                *variable = column[*variable as usize];
            }
        }
        Self { variable_of }
    }

    /// Return row supports to their variables, in their original order.
    fn restore(&self, rows: &mut [ParityRow]) {
        for row in rows {
            for column in &mut row.support[..usize::from(row.width)] {
                *column = self.variable_of[*column as usize - 1];
            }
        }
    }

    /// Move column-order values to their variables.
    fn scatter(&self, assignment: &mut [u64]) {
        let columns = assignment.to_vec();
        assignment.fill(0);
        for (column, &variable) in self.variable_of.iter().enumerate() {
            let value = (columns[column / 64] >> (column % 64)) & 1;
            let bit = variable as usize - 1;
            assignment[bit / 64] |= value << (bit % 64);
        }
    }
}

fn check_bytes(count: usize, stride: usize, budget: usize) -> Result<(), StructuredSatError> {
    if count.checked_mul(stride).is_none_or(|size| size > budget) {
        return Err(StructuredSatError::Capacity);
    }
    Ok(())
}

fn group_clauses(
    records: &mut [ClauseRecord],
    rows: &mut Vec<ParityRow>,
    clause_ids: &mut Vec<u32>,
    covered: &mut [bool],
    scratch: &mut [u32],
) {
    if records.is_empty() {
        return;
    }
    let (ends, cursors) = scratch.split_at_mut(scratch.len() / 2);
    // The first support entry is the leading lexicographic key, including
    // zero for empty clauses. Coarsen sparse universes so the two arrays
    // fit the fixed eight-byte allowance per clause.
    let maximum = records.iter().map(|r| r.support[0]).max().unwrap_or(0) as usize;
    let mut shift = 0;
    while (maximum >> shift) + 1 > ends.len() {
        shift += 1;
    }
    #[cfg(test)]
    let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    bucket_by_key(records, ends, cursors, |record| {
        usize::from(record.support[0]) >> shift
    });
    let mut start = 0;
    for &end in ends.iter() {
        let end = end as usize;
        records[start..end]
            .sort_unstable_by_key(|record| (record.support, record.mask, record.ordinal));
        start = end;
    }
    let mut start = 0;
    while start < records.len() {
        let mut end = start + 1;
        let mut previous = records[start].mask;
        let mut distinct = [0_u16; 2];
        distinct[(previous.count_ones() & 1) as usize] = 1;
        while end < records.len() && records[end].support == records[start].support {
            let mask = records[end].mask;
            if mask != previous {
                distinct[(mask.count_ones() & 1) as usize] += 1;
                previous = mask;
            }
            end += 1;
        }
        let width = records[start].width;
        // Order rows by support then RHS, independent of input order.
        for rhs in 0..=1 {
            let complete = if width == 0 {
                rhs == 1
            } else {
                // Sorted masks are distinct within each parity count; half of
                // the width's assignments have the forbidden parity.
                distinct[(rhs ^ 1) as usize] == 1_u16 << (width - 1)
            };
            if !complete {
                continue;
            }
            rows.push(ParityRow {
                support: records[start].support.map(u32::from),
                clause_start: clause_ids.len() as u32,
                width,
                rhs,
            });
            let mut previous_mask = None;
            for record in &records[start..end] {
                if width == 0 || (record.mask.count_ones() as u8 & 1) != rhs {
                    if previous_mask != Some(record.mask) {
                        clause_ids.push(record.ordinal);
                        previous_mask = Some(record.mask);
                    }
                    covered[record.ordinal as usize] = true;
                }
            }
        }
        start = end;
    }
}

/// Whether every ungrouped clause accepted by `admit` is implied by a record.
fn check_coverage(
    input: &Cnf<'_>,
    records: &[ClauseRecord],
    covered: &[bool],
    work: &mut ParityWork,
    admit: impl Fn(&[i32]) -> bool,
) -> Result<bool, StructuredSatError> {
    debug_assert_eq!(covered.len(), input.dimensions().clauses as usize);
    for (clause, &covered) in input.view().clauses().zip(covered) {
        let (false, Some(clause)) = (covered, clause) else {
            continue;
        };
        if !admit(clause) {
            continue;
        }
        work.residual_clauses += 1;
        if !records.iter().any(|record| {
            work.subsumption_comparisons += 1;
            record_implies!(record, clause)
        }) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Decide whether an input with too many variables for clause records is
/// certainly not affine, grouping only the clauses whose variables fit a record.
///
/// A complete group shares one support, so its clauses either all fit or all
/// fail to fit, and a clause can be implied only by a record whose support it
/// contains. Grouping the fitting clauses alone therefore yields exactly the
/// coverage the full recognizer would find for them: one uncovered fitting
/// clause means the input is not affine. When they are all covered, the other
/// clauses remain undecided and the caller refuses for capacity.
#[cold]
fn narrow_clauses_are_uncovered(
    input: &Cnf<'_>,
    limits: ParityLimits,
) -> Result<bool, StructuredSatError> {
    let clauses = input.dimensions().clauses as usize;
    check_bytes(clauses, CLAUSE_WORKSPACE_BYTES, limits.workspace_bytes)?;
    let narrow = |literals: &[i32]| {
        literals
            .iter()
            .all(|literal| literal.unsigned_abs() < u32::from(u16::MAX))
    };
    let mut records = Vec::with_capacity(clauses);
    for (ordinal, clause) in (0..).zip(input.view().clauses()) {
        if let Some(literals) = clause.filter(|literals| literals.len() <= 8 && narrow(literals)) {
            append_fixed(&mut records, &[clause_record!(literals, ordinal)])
                .map_err(StructuredSatError::from)?;
        }
    }
    let mut rows = Vec::with_capacity(records.len());
    let mut clause_ids = Vec::with_capacity(records.len());
    let mut covered = vec![false; clauses];
    let mut scratch = vec![0_u32; records.len().min(usize::from(u16::MAX)) * 2];
    group_clauses(
        &mut records,
        &mut rows,
        &mut clause_ids,
        &mut covered,
        &mut scratch,
    );
    records.retain(|record| covered[record.ordinal as usize]);
    let mut work = ParityWork::default();
    Ok(!check_coverage(
        input, &records, &covered, &mut work, narrow,
    )?)
}

fn check_record_assignment(
    records: &[ClauseRecord],
    assignment: &[u64],
) -> Result<(), StructuredSatError> {
    #[cfg(test)]
    let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    for record in records {
        if !(0..usize::from(record.width)).any(|j| {
            let variable = usize::from(record.support[j]) - 1;
            ((assignment[variable / 64] >> (variable % 64)) & 1 != 0)
                == (record.mask & (1 << j) == 0)
        }) {
            return Err(StructuredSatError::Certificate);
        }
    }
    Ok(())
}

fn check_assignment(input: &Cnf<'_>, assignment: &[u64]) -> Result<(), StructuredSatError> {
    for clause in input.view().clauses().flatten() {
        if !clause.iter().any(|&literal| {
            let variable = literal.unsigned_abs() as usize - 1;
            ((assignment[variable / 64] >> (variable % 64)) & 1 != 0) == (literal > 0)
        }) {
            return Err(StructuredSatError::Certificate);
        }
    }
    Ok(())
}

fn select_rows(
    rows: &[ParityRow],
    ids: &[u32],
    selected: &[u64],
    output: &mut Vec<ParityRow>,
    output_ids: &mut Vec<u32>,
) {
    for (i, row) in rows.iter().enumerate() {
        if selected[i / 64] & (1_u64 << (i % 64)) == 0 {
            continue;
        }
        let mut descriptor = row.clone();
        descriptor.clause_start = output_ids.len() as u32;
        for &id in
            &ids[row.clause_start as usize..row.clause_start as usize + row_clause_count(row)]
        {
            output_ids.push(id);
        }
        output.push(descriptor);
    }
}

fn row_clause_count(row: &ParityRow) -> usize {
    if row.width == 0 {
        1
    } else {
        1 << (row.width - 1)
    }
}

/// Replay the original clauses without grouping, coverage, or matrix algebra.
///
/// Replay trusts the code that builds the shared `Cnf`, which admission also
/// reads: the DIMACS scanner, the literal normalizer, the parser's
/// materializer (`consume` and `append_literals`) and the encoding of clause
/// ranges in `ends` and tautologies in `flags`. A defect there would reach
/// admission and replay alike, so it is not caught here. That is accepted
/// because the same code is checked from outside: answers on original,
/// renamed, shuffled and polarity-flipped copies of each published input must
/// agree exactly, and satisfying assignments are also checked against the
/// source by a separate parser.
pub fn verify_parity(
    input: &Cnf<'_>,
    certificate: &ParityCertificate,
    limits: ParityLimits,
) -> Result<(), StructuredSatError> {
    if input.source().bytes().len() > limits.input_bytes {
        return Err(StructuredSatError::Capacity);
    }
    let header = input.dimensions();
    if header.variables != certificate.variables || header.clauses != certificate.clauses {
        return Err(StructuredSatError::Certificate);
    }
    let n = header.variables as usize;
    match &certificate.witness {
        ParityWitness::Sat { assignment } => {
            if assignment.len() != n.div_ceil(64)
                || (!n.is_multiple_of(64)
                    && assignment.last().is_some_and(|word| word >> (n % 64) != 0))
            {
                return Err(StructuredSatError::Certificate);
            }
            check_assignment(input, assignment)
        }
        ParityWitness::Unsat { rows, clause_ids } => {
            check_bytes(clause_ids.len(), 16, limits.workspace_bytes)?;
            if (n as u64) + (clause_ids.len() as u64) * 16 > limits.workspace_bytes as u64 {
                return Err(StructuredSatError::Capacity);
            }
            let mut queries = Vec::with_capacity(clause_ids.len());
            let mut parity = vec![0_u8; n];
            #[cfg(test)]
            let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
            let mut rhs = 0;
            let mut offset = 0;
            let mut previous = None;
            for (i, row) in rows.iter().enumerate() {
                if row.width > 8
                    || row.rhs > 1
                    || row.clause_start as usize != offset
                    || row.support[usize::from(row.width)..]
                        .iter()
                        .any(|&id| id != 0)
                    || row.support[..usize::from(row.width)]
                        .iter()
                        .any(|&id| id == 0 || id > header.variables)
                    || row.support[..usize::from(row.width)]
                        .windows(2)
                        .any(|pair| pair[0] >= pair[1])
                    || previous.is_some_and(|key| key >= (row.support, row.rhs))
                {
                    return Err(StructuredSatError::Certificate);
                }
                previous = Some((row.support, row.rhs));
                let end = offset
                    .checked_add(row_clause_count(row))
                    .ok_or(StructuredSatError::Certificate)?;
                if end > clause_ids.len() || (row.width == 0 && row.rhs != 1) {
                    return Err(StructuredSatError::Certificate);
                }
                for (assignment, &id) in (0..1_usize << row.width)
                    .filter(|mask| row.width == 0 || (mask.count_ones() as u8 & 1) != row.rhs)
                    .zip(&clause_ids[offset..end])
                {
                    if id >= header.clauses {
                        return Err(StructuredSatError::Certificate);
                    }
                    queries.push((
                        id,
                        u32::try_from(i).map_err(|_| StructuredSatError::Capacity)?,
                        assignment as u8,
                    ));
                }
                for &id in &row.support[..usize::from(row.width)] {
                    parity[id as usize - 1] ^= 1;
                }
                rhs ^= row.rhs;
                offset = end;
            }
            if offset != clause_ids.len() || rhs != 1 || parity.iter().any(|&bit| bit != 0) {
                return Err(StructuredSatError::Certificate);
            }
            queries.sort_unstable();
            if queries.windows(2).any(|pair| pair[0].0 == pair[1].0) {
                return Err(StructuredSatError::Certificate);
            }
            let clauses = input.view();
            for &(ordinal, row_index, assignment) in &queries {
                let row = &rows[row_index as usize];
                let Some(clause) = clauses.normalized(ordinal as usize) else {
                    return Err(StructuredSatError::Certificate);
                };
                if clause.len() != usize::from(row.width)
                    || clause.iter().enumerate().any(|(j, &literal)| {
                        literal.unsigned_abs() != row.support[j]
                            || (literal < 0) != (assignment & (1 << j) != 0)
                    })
                {
                    return Err(StructuredSatError::Certificate);
                }
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests;
