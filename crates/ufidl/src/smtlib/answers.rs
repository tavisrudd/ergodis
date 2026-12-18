//! What a script printed and answered, as data to serialize.

use super::lower::Sort;
use super::symbols::Symbols;
use super::{SmtCheck, SmtError};
use crate::contract::{CheckResult, ModelCertificate, UnknownReason};
use num_bigint::BigInt;
use num_traits::Signed;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

/// What a script printed and the answer of each `check-sat`, in order. `I`
/// is the form of a model's integers: text where a reader of the document
/// would round them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SmtResult<I = i64> {
    /// The printed text, each response followed by a newline.
    pub output: String,
    pub checks: Vec<SmtOutcome<I>>,
}

impl<I> SmtResult<I> {
    /// The document of a script that ended in `result` and gave `checks`. After
    /// an error it holds what came before.
    pub fn new(result: &Result<Vec<String>, SmtError>, checks: Vec<SmtOutcome<I>>) -> Self {
        let output = match result {
            Ok(lines) => lines.iter().flat_map(|line| [line, "\n"]).collect(),
            Err(error) => error.report.output.clone(),
        };
        Self { output, checks }
    }
}

/// The answer of one `check-sat`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "answer", rename_all = "lowercase")]
#[non_exhaustive]
pub enum SmtOutcome<I = i64> {
    /// The assertions can all hold.
    Sat {
        /// The value of each constant in scope, by its name without bars.
        model: BTreeMap<String, ModelValue<I>>,
        /// Whether the model was checked; false only when
        /// [`SmtOptions::checking`](super::SmtOptions::checking) is off.
        certificate_checked: bool,
    },
    /// The assertions contradict each other.
    Unsat {
        /// Whether the proof was checked, as for `Sat`.
        certificate_checked: bool,
    },
    /// The solver stopped without deciding.
    Unknown { reason: UnknownReason },
}

/// A constant's value in a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum ModelValue<I = i64> {
    Boolean(bool),
    /// An integer, or the number of a declared type's value. Those are
    /// numbered across all types, so equal numbers mean equal values.
    Integer(I),
}

impl SmtCheck<'_> {
    /// The check's answer as data, its integers written by `integer`; `None`
    /// when the check was refused.
    pub fn outcome<I>(&self, integer: impl Fn(&BigInt) -> I) -> Option<SmtOutcome<I>> {
        let certificate_checked = self.checking;
        self.answer.ok()?;
        let result = self.result?;
        if let Some(reason) = self.unknown {
            return Some(SmtOutcome::Unknown { reason });
        }
        Some(match result {
            CheckResult::Valid { .. } => SmtOutcome::Unsat {
                certificate_checked,
            },
            CheckResult::Invalid { model, .. } => SmtOutcome::Sat {
                model: constants(self.symbols, model)
                    .into_iter()
                    .map(|(name, _, value)| {
                        let value = match value {
                            Constant::Boolean(value) => ModelValue::Boolean(value),
                            Constant::Integer(value) => {
                                ModelValue::Integer(integer(&BigInt::from(value)))
                            }
                            Constant::Wide(value) => ModelValue::Integer(integer(value)),
                            Constant::Element { overall, .. } => {
                                ModelValue::Integer(integer(&BigInt::from(overall)))
                            }
                        };
                        (name.to_owned(), value)
                    })
                    .collect(),
                certificate_checked,
            },
            CheckResult::BudgetExceeded { .. } => SmtOutcome::Unknown {
                reason: UnknownReason::NotRecorded,
            },
        })
    }
}

/// What a constant is in a model.
pub(super) enum Constant<'m> {
    Boolean(bool),
    Integer(i64),
    /// An integer that does not fit `i64`.
    Wide(&'m BigInt),
    /// A value of a declared type, by the order in which the values appear:
    /// among those of its type, and among those of every type.
    Element {
        within: usize,
        overall: usize,
    },
}

/// The declared constants in scope with their types and their values in
/// `model`, sorted by name.
pub(super) fn constants<'a, 'm>(
    symbols: &'a Symbols,
    model: &'m ModelCertificate,
) -> Vec<(&'a str, Sort, Constant<'m>)> {
    let mut elements: HashMap<(u32, Exact<'m>), (usize, usize)> = HashMap::new();
    let mut counts: HashMap<u32, usize> = HashMap::new();
    let mut constant = |sort, value| match (sort, value) {
        (Sort::Bool, Exact::Narrow(value)) => Constant::Boolean(value >= 1),
        (Sort::Bool, Exact::Wide(value)) => Constant::Boolean(value.is_positive()),
        (Sort::Int, Exact::Narrow(value)) => Constant::Integer(value),
        (Sort::Int, Exact::Wide(value)) => Constant::Wide(value),
        (Sort::Declared(sort), value) => {
            let seen = elements.len();
            let &mut (within, overall) = elements.entry((sort, value)).or_insert_with(|| {
                let count = counts.entry(sort).or_default();
                *count += 1;
                (*count - 1, seen)
            });
            Constant::Element { within, overall }
        }
    };
    symbols
        .constants()
        .into_iter()
        .map(|(name, term, sort)| (name, sort, constant(sort, exact(model, term))))
        .collect()
}

/// A model value, narrow or wide.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Exact<'m> {
    Narrow(i64),
    Wide(&'m BigInt),
}

/// The value of `term` in `model`.
fn exact(model: &ModelCertificate, term: u32) -> Exact<'_> {
    match model.wide.binary_search_by_key(&term, |(t, _)| *t) {
        Ok(i) => Exact::Wide(&model.wide[i].1),
        Err(_) => Exact::Narrow(model.values[term as usize]),
    }
}

#[cfg(test)]
mod tests;
