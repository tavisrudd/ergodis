//! Partial recognition with retained normalized residual clauses.
use super::*;

/// Recognized equations and uncovered clauses in original ordinal order.
/// All access is read-only; the input remains the source of truth for replay.
pub struct ParityPart {
    variables: u32,
    clauses: u32,
    rows: Box<[ParityRow]>,
    clause_ids: Box<[u32]>,
    residual: Box<[u32]>,
    literals: Box<[i32]>,
    ends: Box<[u32]>,
}

impl ParityPart {
    pub fn variables(&self) -> u32 {
        self.variables
    }
    pub fn clauses(&self) -> u32 {
        self.clauses
    }
    pub fn rows(&self) -> &[ParityRow] {
        &self.rows
    }
    pub fn clause_ids(&self) -> &[u32] {
        &self.clause_ids
    }
    pub fn residual_ordinals(&self) -> &[u32] {
        &self.residual
    }
    pub fn residual_clause(&self, index: usize) -> &[i32] {
        &self.literals[self.ends[index] as usize..self.ends[index + 1] as usize]
    }
}

// Cold owners of the admitted header and the narrow clause records.
type LoadedClauses = (u32, u32, Vec<ClauseRecord>);

// Keep one load boundary shared by recognition and load-only diagnostics.
// Wide clauses and tautologies stay in the Cnf; only narrow clauses get records.
#[inline(never)]
fn load_clauses(
    input: &Cnf<'_>,
    limits: ParityLimits,
) -> Result<LoadedClauses, StructuredSatError> {
    // Residual clause ends are u32 offsets into a pool bounded by the input.
    let input_bytes = limits.input_bytes.min(u32::MAX as usize);
    let source_bytes = input.source().bytes().len();
    within(
        Resource::InputBytes,
        source_bytes as u128,
        input_bytes as u64,
    )?;
    let Dimensions { variables, clauses } = input.dimensions();
    within(Resource::Variables, variables.into(), MAX_VARIABLES)?;
    let bytes = clauses as u128 * (CLAUSE_WORKSPACE_BYTES + 20) as u128
        + source_bytes as u128 * 8
        + variables as u128 * 16
        + 8;
    within(
        Resource::WorkspaceBytes,
        bytes,
        limits.workspace_bytes as u64,
    )?;
    let mut records = Vec::with_capacity(clauses as usize);
    {
        #[cfg(test)]
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        for (ordinal, clause) in (0..).zip(input.view().clauses()) {
            if let Some(clause) = clause.filter(|clause| clause.len() <= 8) {
                append_fixed(&mut records, &[clause_record!(clause, ordinal)])?;
            }
        }
    }
    Ok((variables, clauses, records))
}

/// Recognize every complete parity group while retaining uncovered clauses,
/// including clauses wider than the recognition width. Record pools use the
/// header bound; residual pools use the selected normalized clause lengths.
/// The admission bound conservatively overestimates residual storage using
/// input bytes to preserve the existing workspace refusal thresholds.
pub fn recognize_parity_part(
    input: &Cnf<'_>,
    limits: ParityLimits,
) -> Result<ParityPart, StructuredSatError> {
    let (variables, clauses, mut records) = load_clauses(input, limits)?;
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
    drop(scratch);
    drop(records);
    let index = SubsumptionIndex::new(&rows, variables as usize);
    let mut residual = Vec::with_capacity(clauses as usize);
    let mut residual_literal_count = 0;
    let view = input.view();
    {
        #[cfg(test)]
        let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        for (i, &covered) in (0..).zip(&covered) {
            if covered {
                continue;
            }
            // An uncovered ordinal without literals is a tautology, never a residual.
            let Some(clause) = view.normalized(i as usize) else {
                continue;
            };
            // An equal-width matching record would already mark this clause
            // covered, so an uncovered clause needs only shorter patterns.
            if index.implies(&rows, clause, clause.len().saturating_sub(1)) {
                continue;
            }
            append_fixed(&mut residual, &[i])?;
            residual_literal_count += clause.len();
        }
    }
    let mut residual_ends = vec![0_u32; residual.len() + 1];
    let mut residual_literals = Vec::with_capacity(residual_literal_count);
    {
        #[cfg(test)]
        let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        for (i, &ordinal) in residual.iter().enumerate() {
            append_literals(&mut residual_literals, view.clause(ordinal as usize))?;
            residual_ends[i + 1] = residual_literals.len() as u32;
        }
    }
    Ok(ParityPart {
        variables,
        clauses,
        rows: rows.into_boxed_slice(),
        clause_ids: clause_ids.into_boxed_slice(),
        residual: residual.into_boxed_slice(),
        literals: residual_literals.into_boxed_slice(),
        ends: residual_ends.into_boxed_slice(),
    })
}

// Each row is indexed under its rarest variable. Its support must occur
// in a subsumed clause, whose signs select one of the row's forbidden patterns.
struct SubsumptionIndex {
    starts: Vec<u32>,
    rows: Vec<u32>,
    empty: bool,
}

impl SubsumptionIndex {
    fn new(rows: &[ParityRow], variables: usize) -> Self {
        let mut counts = vec![0_u32; variables];
        let mut keys = Vec::with_capacity(rows.len());
        let mut empty = false;
        {
            #[cfg(test)]
            let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
            for row in rows {
                empty |= row.width == 0;
                for &variable in &row.support[..row.width as usize] {
                    counts[variable as usize - 1] += 1;
                }
            }
            for row in rows {
                let key = row.support[..row.width as usize]
                    .iter()
                    .map(|&variable| variable as usize - 1)
                    .min_by_key(|&key| counts[key]);
                keys.push(key.map_or(u32::MAX, |key| key as u32));
            }
        }
        counts.fill(0);
        for &key in &keys {
            if key != u32::MAX {
                counts[key as usize] += 1;
            }
        }
        let mut starts = Vec::with_capacity(counts.len() + 1);
        starts.push(0);
        let mut total = 0;
        for count in &mut counts {
            let next = total + *count;
            *count = total;
            total = next;
            starts.push(total);
        }
        let mut indexed = vec![0; total as usize];
        for (i, key) in keys.into_iter().enumerate() {
            if key != u32::MAX {
                let key = key as usize;
                indexed[counts[key] as usize] = i as u32;
                counts[key] += 1;
            }
        }
        Self {
            starts,
            rows: indexed,
            empty,
        }
    }

    fn implies(&self, rows: &[ParityRow], clause: &[i32], maximum_width: usize) -> bool {
        if self.empty {
            return true;
        }
        for &literal in clause {
            let key = literal.unsigned_abs() as usize - 1;
            for &i in &self.rows[self.starts[key] as usize..self.starts[key + 1] as usize] {
                let row = &rows[i as usize];
                if usize::from(row.width) > maximum_width {
                    continue;
                }
                let parity =
                    row.support[..row.width as usize]
                        .iter()
                        .try_fold(0_u8, |parity, &variable| {
                            clause
                                .binary_search_by_key(&variable, |literal| literal.unsigned_abs())
                                .map(|j| parity ^ u8::from(clause[j] < 0))
                        });
                if parity.is_ok_and(|parity| parity != row.rhs) {
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod load_tests;
