//! The limits of the solver, stated with what the program needs. The bounds
//! are those of `rule_contract::ground`.

use super::text::variables;
use super::{
    explain, limit, over, Diagnostic, Label, Program, Relation, Report, Rule, Term, MAX_COST,
};
use crate::document::mistakes::counted;
use ergodis_contract::rule_contract::{
    encode_source, MAX_BYTES, MAX_PRODUCTS, MAX_SCALARS, MAX_WORK,
};
use ergodis_report::{shorten, Span};
use std::collections::BTreeSet;
use std::ops::Range;

const MAX_LABELS: u64 = 32;
const MAX_RELATIONS: u64 = 32;
const MAX_FACTS: u64 = MAX_PRODUCTS as u64;
const MAX_TUPLES: u64 = MAX_SCALARS as u64 - 1;
const MAX_CHOICES: u64 = MAX_PRODUCTS as u64;
const MAX_STEPS: u64 = MAX_WORK as u64;

/// What the relations and rules of a program need with some number of labels.
struct Need {
    tuples: u64,
    /// The choices of labels for the variables of all rules.
    choices: u64,
    steps: u64,
}

impl Need {
    fn of(program: &Program, labels: u64) -> Self {
        let sizes = program.relations.iter().map(|relation| relation.arity);
        let tuples: u64 = sizes.map(|arity| labels.pow(arity.into())).sum();
        let choices = program.rules.iter().map(|rule| labels.pow(spread(rule)));
        let choices: u64 = choices.sum();
        Self {
            tuples,
            choices,
            // One slot more holds the unit, and the last round finds no change.
            steps: choices * (tuples + 2),
        }
    }
    fn fits(&self) -> bool {
        self.tuples <= MAX_TUPLES && self.choices <= MAX_CHOICES && self.steps <= MAX_STEPS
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

/// `refusal`, with the help to leave out repeated facts if there are any.
fn without_repeats(refusal: Diagnostic, program: &Program) -> Diagnostic {
    let facts = program.facts.iter();
    let different: BTreeSet<_> = facts.map(|fact| (&fact.relation, &fact.tuple)).collect();
    if different.len() == program.facts.len() {
        return refusal;
    }
    let left = counted(different.len(), "fact");
    refusal.help(format!("give each fact once, which leaves {left}"))
}

/// Refuse the program of the rules `text` above a limit. Its relations have at
/// most 3 arguments and its rules at most 3 variables.
pub(super) fn admit(text: &str, program: &Program) -> Result<(), Report> {
    let (labels, relations) = (u64::from(program.domain), program.relations.len() as u64);
    let facts = program.facts.len() as u64;
    let advised = |refusal: Diagnostic, fitting| match fitting {
        Some(1) => refusal.help("1 label fits these rules"),
        Some(fitting) => refusal.help(format!("{fitting} labels fit these rules")),
        None => refusal,
    };
    for (code, found, most) in [
        ("relations", relations, MAX_RELATIONS),
        ("labels", labels, MAX_LABELS),
        ("facts", facts, MAX_FACTS),
    ] {
        if found > most {
            let message =
                format!("there are {found} {code}, but a program can have at most {most}");
            let refusal = match code {
                "facts" => without_repeats(over(code, message), program),
                // The message already gives the most labels of any program.
                "labels" => advised(
                    over(code, message),
                    fitting(program).filter(|&labels| labels < most),
                ),
                _ => over(code, message),
            };
            return Err(limit(refusal, most));
        }
    }
    let bytes = encode_source(program).map_err(Report::fault)?.len();
    let small = bytes <= MAX_BYTES;
    let advised = |refusal| advised(refusal, fitting(program).filter(|_| small));
    let Need {
        tuples,
        choices,
        steps,
    } = Need::of(program, labels);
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
    let work = |message, most| {
        let refusal = advised(over("rule-work", message)).found(widest(text, program));
        Err(limit(refusal, most))
    };
    if choices > MAX_CHOICES {
        let message = format!(
            "these rules apply to {choices} choices of labels, but the solver allows {MAX_CHOICES}"
        );
        return work(message, MAX_CHOICES);
    }
    if steps > MAX_STEPS {
        let message =
            format!("these rules need up to {steps} steps, but the solver allows {MAX_STEPS}");
        return work(message, MAX_STEPS);
    }
    if !small {
        let message = format!(
            "the program document has {bytes} bytes, but the solver reads at most {MAX_BYTES}"
        );
        // Different facts within the limits above cannot take this many bytes.
        let refusal = without_repeats(over("program-size", message), program);
        return Err(limit(refusal, MAX_BYTES as u64));
    }
    Ok(())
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
