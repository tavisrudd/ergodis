//! The limits of the solver, stated with what the program needs. The bounds
//! are those of `unlisted::admit`, and every program within the smaller ones of
//! `rule_contract::ground` is within them.

use super::text::variables;
use super::{
    explain, limit, over, Diagnostic, Held, Label, Program, Relation, Report, Row, Rule, Term,
    MAX_COST,
};
use crate::document::mistakes::counted;
use ergodis_contract::rule_contract;
use ergodis_contract::unlisted::{self, MAX_DOMAIN, MAX_PRODUCTS, MAX_SCALARS};
use ergodis_report::{shorten, Span};
use std::collections::BTreeSet;
use std::ops::Range;

const MAX_LABELS: u64 = MAX_DOMAIN as u64;
const MAX_RELATIONS: u64 = rule_contract::MAX_RELATIONS as u64;
pub(super) const MAX_FACTS: u64 = unlisted::MAX_FACTS as u64;
const MAX_TUPLES: u64 = MAX_SCALARS as u64 - 1;
const MAX_CHOICES: u64 = MAX_PRODUCTS as u64;

/// The most bytes of the answer's facts and labels. The packages receive an
/// answer as one text, and the engine of Node and Chromium holds at most
/// 2^29 - 24 characters in one. The program and the certificate take less than
/// the other half of that.
const MAX_ANSWER: u64 = 1 << 28;

/// What the relations and rules of a program need with some number of labels.
struct Need {
    tuples: u64,
    /// The choices of labels for the variables of all rules.
    choices: u64,
}

impl Need {
    fn of(program: &Program, labels: u64) -> Self {
        let sizes = program.relations.iter().map(|relation| relation.arity);
        let tuples: u64 = sizes.map(|arity| labels.pow(arity.into())).sum();
        let choices = program.rules.iter().map(|rule| labels.pow(spread(rule)));
        Self {
            tuples,
            choices: choices.sum(),
        }
    }
    fn fits(&self) -> bool {
        self.tuples <= MAX_TUPLES && self.choices <= MAX_CHOICES
    }
}

/// The number of variables of a rule.
fn spread(rule: &Rule) -> u32 {
    let variables: BTreeSet<&str> = rule.body.iter().flat_map(variables).collect();
    variables.len() as u32
}

/// The most labels with which the same relations and rules fit, if they can
/// still name their integer labels.
fn fitting(program: &Program) -> Option<u64> {
    let atoms = |rule: &'_ Rule| [&rule.body[..], std::slice::from_ref(&rule.head)].concat();
    let terms = program.rules.iter().flat_map(atoms);
    let terms = terms.flat_map(|atom| atom.terms);
    let named: BTreeSet<u32> = terms
        .filter_map(|term| match term {
            Term::Constant(label) => Some(label),
            Term::Variable(_) => None,
        })
        .collect();
    let fewest = named.len().max(1) as u64;
    // No more than one label above the limit, where the products stay small.
    let above = u64::from(program.domain).min(MAX_LABELS + 1);
    let mut fewer = (fewest..above).rev();
    fewer.find(|&labels| Need::of(program, labels).fits())
}

/// The rule with the most variables, which cost the most.
fn widest(text: &str, program: &Program) -> String {
    let counts: Vec<u32> = program.rules.iter().map(spread).collect();
    let most = counts.iter().copied().max().unwrap_or_default();
    let first = counts.iter().position(|&count| count == most);
    let line = |rule: &Vec<Range<usize>>| Span::new("rules", text, rule[0].clone()).line;
    let lines: Vec<usize> = explain::relations(text).iter().map(line).collect();
    let line = lines[first.unwrap_or_default()];
    let article = match lines.iter().filter(|&&other| other == line).count() {
        1 => "the",
        _ => "a",
    };
    let (labels, variables) = (program.domain, counted(most as usize, "variable"));
    format!("{labels} labels, and {article} rule on line {line} has {variables}")
}

/// The refusal of a program above one of the limits on `code`.
fn too_many(code: &'static str, found: u64, most: u64) -> Diagnostic {
    let message = format!("there are {found} {code}, but a program can have at most {most}");
    over(code, message)
}

/// Refuse a document if its `count` facts are above the limit. `kept` has those
/// up to the limit, so nothing may be counted over it before this check.
/// The help is to leave out repeated facts, if there are any among those.
pub(super) fn facts(count: u64, kept: &[(String, Vec<Row>)]) -> Result<(), Report> {
    if count <= MAX_FACTS {
        return Ok(());
    }
    let mut refusal = too_many("facts", count, MAX_FACTS);
    let repeated = kept.iter().any(|(_, rows)| {
        let different: BTreeSet<_> = rows.iter().map(|row| &row.tuple).collect();
        different.len() < rows.len()
    });
    if repeated {
        refusal = refusal.help("give each fact once");
    }
    Err(limit(refusal, MAX_FACTS))
}

/// Refuse the program of the rules `text` above a limit other than that on
/// facts. Its relations have at most 3 arguments and its rules at most 3
/// variables.
pub(super) fn admit(text: &str, program: &Program) -> Result<(), Report> {
    let (labels, relations) = (u64::from(program.domain), program.relations.len() as u64);
    let advised = |refusal: Diagnostic, fitting| match fitting {
        Some(1) => refusal.help("1 label fits these rules"),
        Some(fitting) => refusal.help(format!("{fitting} labels fit these rules")),
        None => refusal,
    };
    if relations > MAX_RELATIONS {
        let refusal = too_many("relations", relations, MAX_RELATIONS);
        return Err(limit(refusal, MAX_RELATIONS));
    }
    if labels > MAX_LABELS {
        let refusal = too_many("labels", labels, MAX_LABELS);
        // The message already gives the most labels of any program.
        let fewer = fitting(program).filter(|&labels| labels < MAX_LABELS);
        return Err(limit(advised(refusal, fewer), MAX_LABELS));
    }
    // Programs within these limits also have a document that the solver reads.
    let advised = |refusal| advised(refusal, fitting(program));
    let Need { tuples, choices } = Need::of(program, labels);
    if tuples > MAX_TUPLES {
        let message = format!(
            "these relations could hold {tuples} tuples, but the solver allows {MAX_TUPLES}"
        );
        let refusal = advised(over("fact-space", message));
        let wide = program.relations.iter().rev();
        let refusal = match wide.max_by_key(|relation| relation.arity) {
            Some(Relation { name, arity, .. }) if *arity > 1 => {
                let product = vec![labels.to_string(); usize::from(*arity)].join(" x ");
                let found = format!("{arity} arguments, and {labels} labels give {product} tuples");
                refusal.found(format!("\"{name}\" has {found}"))
            }
            _ => refusal,
        };
        return Err(limit(refusal, MAX_TUPLES));
    }
    if choices > MAX_CHOICES {
        let message = format!(
            "these rules apply to {choices} choices of labels, but the solver allows {MAX_CHOICES}"
        );
        let refusal = advised(over("rule-work", message)).found(widest(text, program));
        return Err(limit(refusal, MAX_CHOICES));
    }
    Ok(())
}

/// Refuse an answer that is too long to return, before it is built. Every fact
/// repeats the text of its labels.
pub(super) fn answer(held: &[Held], labels: &[Label]) -> Result<(), Report> {
    let sizes: Vec<u64> = labels
        .iter()
        .map(|label| serde_json::to_vec(label).map(|text| text.len() as u64))
        .collect::<Result<_, _>>()
        .map_err(Report::fault)?;
    let bytes: Vec<u64> = held.iter().map(|held| row_bytes(held, &sizes)).collect();
    let total = bytes.iter().chain(&sizes).sum::<u64>();
    if total <= MAX_ANSWER {
        return Ok(());
    }
    let message = format!(
        "the facts of the answer take {total} bytes with their labels, \
         but an answer can have at most {MAX_ANSWER}"
    );
    let help = "use short labels, such as integers, and look up the long texts afterwards";
    let refusal = over("answer-size", message).help(help);
    let largest = held.iter().zip(&bytes).max_by_key(|&(_, bytes)| bytes);
    let refusal = match largest {
        Some((held, _)) => {
            let facts = counted(held.facts().count(), "fact");
            refusal.found(format!("\"{}\" has {facts}", held.relation.name))
        }
        None => refusal,
    };
    Err(limit(refusal, MAX_ANSWER))
}

/// The bytes of a relation's facts as a JSON list without spaces.
fn row_bytes(held: &Held, labels: &[u64]) -> u64 {
    let commas = u64::from(held.relation.arity).saturating_sub(1);
    let rows = held.facts().map(|(position, cost)| {
        let tuple = held.tuple(position).map(|label| labels[label]);
        let priced = cost.map_or(0, |cost| {
            let digits = u64::from(cost.checked_ilog10().unwrap_or(0)) + 1;
            r#"{"tuple":,"cost":}"#.len() as u64 + digits
        });
        // The brackets of the tuple, and the comma or bracket after the row.
        tuple.sum::<u64>() + commas + 2 + priced + 1
    });
    1 + rows.sum::<u64>().max(1)
}

/// The refusal of a fact that follows, at a cost too large to give.
pub(super) fn cost<'a>(relation: &str, tuple: impl Iterator<Item = &'a Label>) -> Report {
    let labels: Vec<String> = tuple
        .map(|label| shorten(&serde_json::to_string(label).unwrap_or_default()))
        .collect();
    let fact = format!("{relation}({})", labels.join(", "));
    // The message names the limit itself, the number the report's value gives.
    let message = format!(
        "the least cost of {fact} is more than {MAX_COST}, the most the solver can represent"
    );
    let expected = format!("every least cost at most {MAX_COST}");
    limit(
        over("cost-total", message).expected(expected),
        MAX_COST.into(),
    )
}

#[cfg(test)]
mod tests;
