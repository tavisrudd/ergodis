//! Check source-built positive statements using admitted compact proofs.

use crate::{derivation::Relations, ranked};
use ergodis_contract::datalog::{
    self, AdmissionRefusal, BudgetBound, BudgetObject, BudgetRefusal, BudgetUnit,
};
use ergodis_contract::layered::{Statement, Witnesses};
use ergodis_contract::weighted::TypedValue;
use std::mem::size_of;

/// Limits on owned layered arrays and ranked store representation.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Ceiling on retained dictionary and returned relation capacities.
    /// Borrowed inputs, kernel scratch and transient allocator memory are
    /// excluded; this is not a bound on peak memory.
    pub bytes: usize,
    pub direct_limit: u64,
}

/// Failure at an indexed statement step, retaining the underlying refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayeredRejection {
    pub index: u32,
    pub cause: Cause,
}

/// Statement shape, underlying proof rejection or owned-array budget refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Ranked(ergodis_contract::ranked::Rejection),
    Shape,
    Budget(BudgetRefusal),
}

/// Checked rows in ranked result order and their typed dictionary epoch.
/// Dictionary payloads are caller statement data; only their count is bound
/// through the positive proof's domain.
///
/// ```compile_fail
/// use ergodis_verify::layered::CheckedChain;
/// fn alter(checked: &mut CheckedChain) { checked.relations().clear(); }
/// ```
///
/// ```compile_fail
/// use ergodis_verify::layered::CheckedChain;
/// fn forge() -> CheckedChain {
///     CheckedChain { relations: Vec::new(), values: Vec::new() }
/// }
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct CheckedChain {
    relations: Relations,
    values: Vec<TypedValue>,
}

impl CheckedChain {
    pub fn relations(&self) -> &Relations {
        &self.relations
    }

    pub fn values(&self) -> &[TypedValue] {
        &self.values
    }
}

struct Bytes {
    used: usize,
    limit: usize,
}

fn refusal(bound: BudgetBound, limit: Option<usize>, observed: usize) -> Cause {
    Cause::Budget(BudgetRefusal {
        bound,
        object: BudgetObject::Workspace,
        limit: limit.map(|value| value as u64),
        observed: observed as u64,
        unit: BudgetUnit::Bytes,
        round: None,
        knob: None,
    })
}

impl Bytes {
    fn projected(&self, bytes: usize) -> Result<usize, Cause> {
        self.used
            .checked_add(bytes)
            .filter(|&total| total <= self.limit)
            .ok_or_else(|| {
                refusal(
                    BudgetBound::WorkspaceBytes,
                    Some(self.limit),
                    self.used.saturating_add(bytes),
                )
            })
    }

    fn capacity_bytes<T>(&self, capacity: usize) -> Result<usize, Cause> {
        capacity
            .checked_mul(size_of::<T>())
            .ok_or_else(|| refusal(BudgetBound::WorkspaceBytes, Some(self.limit), usize::MAX))
    }

    fn retain<T>(&mut self, buffer: &Vec<T>) -> Result<(), Cause> {
        self.used = self.projected(self.capacity_bytes::<T>(buffer.capacity())?)?;
        Ok(())
    }

    fn reserve<T>(&mut self, count: usize) -> Result<Vec<T>, Cause> {
        let bytes = self.capacity_bytes::<T>(count)?;
        self.projected(bytes)?;
        let mut buffer = Vec::new();
        buffer
            .try_reserve_exact(count)
            .map_err(|_| refusal(BudgetBound::Reservation, Some(self.limit), bytes))?;
        self.retain(&buffer)?;
        Ok(buffer)
    }
}

/// Check exactly one positive layer and its compact witness.
///
/// The source is assembled and admitted once, then checked through the
/// admitted ranked entry. Kernel scratch is governed by its existing bounds;
/// returned capacities are charged before becoming retained layered output.
/// Source admission and proof refusals precede dictionary allocation/refusals.
pub fn check(
    statement: &Statement<'_>,
    witnesses: &Witnesses<'_>,
    limits: Limits,
) -> Result<CheckedChain, LayeredRejection> {
    let result = (|| {
        let ([layer], [proof]) = (statement.layers, witnesses.round_blocks) else {
            return Err(Cause::Shape);
        };
        let domain = u32::try_from(statement.values.len()).map_err(|_| Cause::Shape)?;
        let prepared = layer.prepare(domain);
        let admitted = datalog::admit_prepared(&prepared)
            .map_err(|error| Cause::Ranked(AdmissionRefusal::from(error).into()))?;
        let relations =
            ranked::check_round_blocks_admitted_bounded(&admitted, proof, limits.direct_limit)
                .map_err(Cause::Ranked)?;
        let mut bytes = Bytes {
            used: 0,
            limit: limits.bytes,
        };
        let mut values = bytes.reserve(statement.values.len())?;
        values.extend_from_slice(statement.values);
        bytes.retain(&relations)?;
        for relation in &relations {
            bytes.retain(relation)?;
        }
        Ok(CheckedChain { relations, values })
    })();
    result.map_err(|cause| LayeredRejection { index: 0, cause })
}

#[cfg(test)]
#[path = "../tests/unit/layered.rs"]
mod tests;
