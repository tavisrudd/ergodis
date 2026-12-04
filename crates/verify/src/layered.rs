//! Check source-built positive statements using admitted compact proofs.

use crate::{derivation::Relations, ranked};
use ergodis_contract::datalog::{
    self, AdmissionRefusal, BudgetBound, BudgetObject, BudgetRefusal, BudgetUnit,
};
use ergodis_contract::layered::{Domain, Origin, Root, RowsRef, Statement, Witnesses};
use ergodis_contract::weighted::TypedValue;
use std::borrow::Cow;
use std::mem::size_of;

/// Limits on owned layered arrays and ranked store representation.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Ceiling on layered scratch, dictionary and retained relation capacities.
    /// Borrowed inputs, kernel scratch and transient allocator memory are
    /// excluded; this is not a bound on peak memory.
    pub bytes: usize,
    pub direct_limit: u64,
}

/// Failure retaining the underlying refusal and the layer being checked.
/// Statement-wide prechecks report index 0; the final dictionary reservation
/// reports the last layer's index. The index does not distinguish those steps
/// from checking the corresponding layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayeredRejection {
    pub index: u32,
    pub cause: Cause,
}

/// Proof rejection, input shape/value error or owned-array budget refusal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Ranked(ergodis_contract::ranked::Rejection),
    Shape,
    Rows,
    Value,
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

fn rows<'a>(
    reference: RowsRef,
    statement: &'a Statement<'_>,
    checked: &'a [Relations],
) -> Result<(u8, &'a [u32]), Cause> {
    match reference {
        RowsRef::Root(index) => statement
            .roots
            .get(index as usize)
            .map(|root| (root.arity, root.tuples))
            .ok_or(Cause::Shape),
        RowsRef::LayerClosure { layer, relation } => {
            let tuples = checked
                .get(layer as usize)
                .and_then(|rows| rows.get(relation as usize))
                .ok_or(Cause::Shape)?;
            let metadata = statement
                .layers
                .get(layer as usize)
                .and_then(|layer| layer.relations.get(relation as usize))
                .ok_or(Cause::Shape)?;
            Ok((metadata.arity, tuples))
        }
    }
}

fn validate_roots(roots: &[Root<'_>], count: usize) -> Result<(), Cause> {
    for root in roots {
        if root.arity == 0 || usize::from(root.arity) > datalog::MAX_ARITY {
            return Err(Cause::Shape);
        }
        if root.tuples.len() % usize::from(root.arity) != 0 {
            return Err(Cause::Rows);
        }
        // Check even unused roots so invalid IDs consistently report Value,
        // independently of which origins admission or column selection reads.
        if root.tuples.iter().any(|&value| value as usize >= count) {
            return Err(Cause::Value);
        }
    }
    Ok(())
}

fn mark_columns(
    columns: &[(RowsRef, u8)],
    statement: &Statement<'_>,
    checked: &[Relations],
    seen: &mut [bool],
) -> Result<(), Cause> {
    for &(reference, column) in columns {
        let (arity, tuples) = rows(reference, statement, checked)?;
        if column >= arity {
            return Err(Cause::Shape);
        }
        for tuple in tuples.chunks_exact(usize::from(arity)) {
            *seen
                .get_mut(tuple[usize::from(column)] as usize)
                .ok_or(Cause::Value)? = true;
        }
    }
    Ok(())
}

fn domain_rows(
    domain: Domain<'_>,
    statement: &Statement<'_>,
    checked: &[Relations],
    bytes: &mut Bytes,
) -> Result<Vec<u32>, Cause> {
    let count = statement.values.len();
    let capacity = if matches!(domain, Domain::Singleton(_)) {
        1
    } else {
        count
    };
    let mut out = bytes.reserve(capacity)?;
    match domain {
        Domain::Singleton(value) => {
            if value as usize >= count {
                return Err(Cause::Value);
            }
            out.push(value);
        }
        Domain::Dictionary => out.extend(0..count as u32),
        Domain::Columns(columns) => {
            let checkpoint = bytes.used;
            let mut seen = bytes.reserve(count)?;
            seen.resize(count, false);
            mark_columns(columns, statement, checked, &mut seen)?;
            out.extend(
                seen.iter()
                    .enumerate()
                    .filter_map(|(id, &present)| present.then_some(id as u32)),
            );
            drop(seen);
            bytes.used = checkpoint;
        }
    }
    Ok(out)
}

/// Check positive layers in order, returning the last layer and its dictionary.
/// Inputs are materialized within the byte ceiling before their proof check;
/// the returned dictionary is copied only after every proof succeeds.
pub fn check(
    statement: &Statement<'_>,
    witnesses: &Witnesses<'_>,
    limits: Limits,
) -> Result<CheckedChain, LayeredRejection> {
    let mut index = 0;
    let result = (|| {
        if statement.layers.is_empty() || statement.layers.len() != witnesses.round_blocks.len() {
            return Err(Cause::Shape);
        }
        let domain = u32::try_from(statement.values.len())
            .map_err(|_| Cause::Value)?
            .max(1);
        let mut bytes = Bytes {
            used: 0,
            limit: limits.bytes,
        };
        let mut integers = bytes.reserve(statement.values.len())?;
        for &value in statement.values {
            if let TypedValue::Integer(value) = value {
                integers.push(value);
            }
        }
        integers.sort_unstable();
        if integers.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(Cause::Value);
        }
        drop(integers);
        bytes.used = 0;
        validate_roots(statement.roots, statement.values.len())?;
        let mut checked = bytes.reserve(statement.layers.len())?;
        for (layer_index, (layer, proof)) in statement
            .layers
            .iter()
            .zip(witnesses.round_blocks)
            .enumerate()
        {
            index = u32::try_from(layer_index).map_err(|_| Cause::Shape)?;
            if layer.origins.len() != layer.relations.len() {
                return Err(Cause::Shape);
            }
            if statement.values.is_empty()
                && layer
                    .rules
                    .iter()
                    .flat_map(|rule| std::iter::once(&rule.head).chain(rule.body))
                    .flat_map(|atom| atom.slots)
                    .any(|slot| matches!(slot, datalog::Slot::Constant(_)))
            {
                return Err(Cause::Value);
            }
            let checkpoint = bytes.used;
            let relations = {
                let mut inputs = bytes.reserve(layer.origins.len())?;
                for (origin, target) in layer.origins.iter().zip(layer.relations) {
                    if !matches!(origin, Origin::Root(_)) && !target.input {
                        return Err(Cause::Shape);
                    }
                    let (arity, tuples) = match *origin {
                        Origin::Root(root) => {
                            let (arity, tuples) = rows(RowsRef::Root(root), statement, &checked)?;
                            (arity, Cow::Borrowed(tuples))
                        }
                        Origin::Copy(reference) => {
                            let (arity, tuples) = rows(reference, statement, &checked)?;
                            (arity, Cow::Borrowed(tuples))
                        }
                        Origin::Domain(domain) => (
                            1,
                            Cow::Owned(domain_rows(domain, statement, &checked, &mut bytes)?),
                        ),
                    };
                    if arity != target.arity {
                        return Err(Cause::Shape);
                    }
                    inputs.push(tuples);
                }
                let mut facts = bytes.reserve(inputs.len())?;
                facts.extend(inputs.iter().map(|rows| rows.as_ref()));
                let prepared = layer.prepare(domain, &facts);
                let admitted = datalog::admit_prepared(&prepared)
                    .map_err(|error| Cause::Ranked(AdmissionRefusal::from(error).into()))?;
                ranked::check_round_blocks_admitted_bounded(&admitted, proof, limits.direct_limit)
                    .map_err(Cause::Ranked)?
            };
            bytes.used = checkpoint;
            bytes.retain(&relations)?;
            for relation in &relations {
                bytes.retain(relation)?;
            }
            checked.push(relations);
        }
        let mut values = bytes.reserve(statement.values.len())?;
        values.extend_from_slice(statement.values);
        Ok(CheckedChain {
            relations: checked.pop().ok_or(Cause::Shape)?,
            values,
        })
    })();
    result.map_err(|cause| LayeredRejection { index, cause })
}

#[cfg(test)]
#[path = "../tests/unit/layered.rs"]
mod tests;
