//! Shared cold JSON documents of the rule solver: rule text with facts by
//! relation in, and the facts that follow, with a checked certificate, out.
//! Serialization stays outside the solver.

mod explain;
mod given;
mod limits;
mod mistakes;
mod text;

use crate::document::mistakes::{find, Reader};
use crate::document::{limit, over, read, timed_out, Object, UNTIL_FOUND};
use ergodis_contract::rule_contract::{
    Carrier, Error, Fact, Program, Relation, Rule, Term, SCHEMA,
};
use ergodis_report::{Diagnostic, Kind, LimitValue, Report};
use ergodis_rules::certify::{certify, Certified, CertifyError};
use given::Given;
use serde::de::DeserializeOwned;
use serde::ser::{Error as _, SerializeMap, Serializer};
use serde::{Deserialize, Serialize};
use serde_json::{value::RawValue, Value};
use std::collections::BTreeSet;
use std::time::Duration;

/// The largest cost of a fact; the solver reads the next number as "none".
const MAX_COST: u32 = u32::MAX - 1;

/// A name for a thing that facts speak of. One document has labels of one kind.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Label {
    Integer(i64),
    Text(String),
}

/// A fact as it enters and leaves: its labels, and its cost from `least_costs`.
#[derive(Debug, PartialEq, Eq)]
pub struct Row {
    pub tuple: Vec<Label>,
    pub cost: Option<u32>,
}

impl Serialize for Row {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Some(cost) = self.cost else {
            return self.tuple.serialize(serializer);
        };
        let mut row = serializer.serialize_map(Some(2))?;
        row.serialize_entry("tuple", &self.tuple)?;
        row.serialize_entry("cost", &cost)?;
        row.end()
    }
}

/// Every fact that follows from the rules.
#[derive(Debug, Serialize)]
pub struct RuleAnswer {
    /// The facts of each relation, given ones included, ordered by label. The
    /// relations have the order in which the rules first name them.
    #[serde(serialize_with = "as_object")]
    pub relations: Vec<(String, Vec<Row>)>,
    /// What each number in `program` stands for, counted from 0.
    pub labels: Vec<Label>,
    /// The document the solver answered, with numbers for labels. It is
    /// written without spaces, which count towards the size that
    /// `ergodis rules-cert` reads.
    #[serde(serialize_with = "without_spaces")]
    pub program: Program,
    /// The certificate of `program`, which the checker accepted.
    pub certificate: Value,
}

fn as_object<S: Serializer>(
    relations: &[(String, Vec<Row>)],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_map(relations.iter().map(|(name, rows)| (name, rows)))
}

fn without_spaces<S: Serializer>(program: &Program, serializer: S) -> Result<S::Ok, S::Error> {
    let text = serde_json::value::to_raw_value(program).map_err(S::Error::custom)?;
    text.serialize(serializer)
}

impl RuleAnswer {
    /// Write integer labels as decimal text, for a reader that rounds large
    /// numbers, and return whether the labels are integers.
    pub fn decimal_labels(&mut self) -> bool {
        let integers = matches!(self.labels.first(), Some(Label::Integer(_)));
        let rows = self.relations.iter_mut().flat_map(|(_, rows)| rows);
        let labels = rows.flat_map(|row| &mut row.tuple).chain(&mut self.labels);
        for label in labels {
            if let Label::Integer(integer) = label {
                *label = Label::Text(integer.to_string());
            }
        }
        integers
    }
}

/// Why there is no answer.
#[derive(Debug)]
pub struct RuleRefusal {
    pub report: Report,
    /// The text that the report's places point into: the rules, or the whole
    /// document when that is not JSON.
    pub source: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input<F> {
    rules: String,
    #[serde(bound = "F: DeserializeOwned")]
    facts: Given<F>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CostRow {
    tuple: Vec<Label>,
    cost: u32,
}

impl From<Vec<Label>> for Row {
    fn from(tuple: Vec<Label>) -> Self {
        Self { tuple, cost: None }
    }
}

impl From<Object<CostRow>> for Row {
    fn from(Object(CostRow { tuple, cost }): Object<CostRow>) -> Self {
        let cost = Some(cost);
        Self { tuple, cost }
    }
}

/// Every fact that follows from the rules and facts of the JSON `document`,
/// `{"rules": "p(y) :- p(x), e(x, y).", "facts": {"p": [["a"]], ...}}`. With
/// `support` the certificate names a rule for each derived fact.
pub fn reachable(document: &[u8], support: bool) -> Result<RuleAnswer, RuleRefusal> {
    solve::<Vec<Label>>(document, mistakes::tuples, Carrier::Boolean, support)
}

/// The least cost of every such fact, where a fact is
/// `{"tuple": ["a"], "cost": 2}` and a rule adds the costs of its conditions.
/// A fact given twice has the smaller cost.
pub fn least_costs(document: &[u8], support: bool) -> Result<RuleAnswer, RuleRefusal> {
    let carrier = Carrier::BoundedMinPlus;
    solve::<Object<CostRow>>(document, mistakes::costs, carrier, support)
}

/// The report of a caller that stopped waiting for either answer.
pub fn stopped_after(timeout: Duration) -> Report {
    timed_out(
        timeout,
        ", before the answer was found and checked",
        UNTIL_FOUND,
    )
}

type Facts = Vec<(String, Vec<Row>)>;

fn solve<F: DeserializeOwned + Into<Row>>(
    document: &[u8],
    walk: fn(&mut Reader, &RawValue),
    carrier: Carrier,
    support: bool,
) -> Result<RuleAnswer, RuleRefusal> {
    let unread = |report| RuleRefusal {
        report,
        source: String::from_utf8_lossy(document).into(),
    };
    let input: Input<F> = read(document, walk).map_err(unread)?;
    let rows = |(name, rows): (String, Vec<F>)| (name, rows.into_iter().map(F::into).collect());
    let count = input.facts.count;
    let facts: Facts = input.facts.relations.into_iter().map(rows).collect();
    let all = || facts.iter().flat_map(|(_, rows)| rows);
    let labels: BTreeSet<&Label> = all().flat_map(|row| &row.tuple).collect();
    let integers = !matches!(labels.last(), Some(Label::Text(_)));
    let mixed = !integers && matches!(labels.first(), Some(Label::Integer(_)));
    let names: BTreeSet<&str> = facts.iter().map(|(name, _)| name.as_str()).collect();
    // Each value here has the right type, so the reader of mistakes looks again.
    if mixed || names.len() < facts.len() || all().any(|row| row.cost > Some(MAX_COST)) {
        return Err(unread(find(document, walk, "a label, cost or name")));
    }
    let text = &input.rules;
    let given: Vec<&str> = names.into_iter().collect();
    let answer = text::rules(text, integers, &given).and_then(|(rules, arities)| {
        limits::facts(count, &facts)?;
        mistakes::unmatched(text, &rules, &arities, &facts)?;
        let (labels, program) = numbered(labels, rules, &arities, &facts, carrier);
        limits::admit(text, &program)?;
        answer(labels, program, carrier, support)
    });
    answer.map_err(|report| RuleRefusal {
        report,
        source: input.rules,
    })
}

/// The labels in order, with those that only the rules name, and the program
/// that has a label's position in place of each label.
fn numbered(
    labels: BTreeSet<&Label>,
    mut rules: Vec<Rule>,
    arities: &[(String, u8)],
    facts: &Facts,
    carrier: Carrier,
) -> (Vec<Label>, Program) {
    let mut constants = Vec::new();
    for rule in &mut rules {
        for atom in std::iter::once(&mut rule.head).chain(&mut rule.body) {
            constants.extend(atom.terms.iter_mut().filter_map(|term| match term {
                Term::Constant(constant) => Some(constant),
                Term::Variable(_) => None,
            }));
        }
    }
    let label = |constant: &u32| Label::Integer((*constant).into());
    let mut labels: BTreeSet<Label> = labels.into_iter().cloned().collect();
    labels.extend(constants.iter().map(|constant| label(constant)));
    let labels: Vec<Label> = labels.into_iter().collect();
    let number = |label: &Label| -> u32 {
        let found = labels.binary_search(label);
        found.expect("every label of the facts and rules is in the list") as u32
    };
    for constant in constants {
        *constant = number(&label(constant));
    }
    let derived: BTreeSet<&str> = rules.iter().map(|r| r.head.relation.as_str()).collect();
    let relations = arities.iter().map(|&(ref name, arity)| Relation {
        name: name.clone(),
        arity,
        input: !derived.contains(name.as_str()),
    });
    let relations = relations.collect();
    let facts = facts.iter().flat_map(|(name, rows)| {
        rows.iter().map(|row| Fact {
            relation: name.clone(),
            tuple: row.tuple.iter().map(number).collect(),
            cost: row.cost.unwrap_or(carrier.one()),
        })
    });
    let program = Program {
        schema: SCHEMA.to_owned(),
        semiring: carrier.declaration().to_owned(),
        stability: 0,
        // The solver needs one label, also when no fact or rule has any.
        domain: labels.len().max(1) as u32,
        relations,
        facts: facts.collect(),
        rules,
        symmetries: Vec::new(),
    };
    (labels, program)
}

fn answer(
    labels: Vec<Label>,
    program: Program,
    carrier: Carrier,
    support: bool,
) -> Result<RuleAnswer, Report> {
    let Certified {
        program,
        values,
        certificate,
    } = certify(program, support).map_err(|failure| unsolved(failure, &labels))?;
    Ok(RuleAnswer {
        relations: rows(&values, &labels, &program, carrier)?,
        labels,
        certificate,
        program,
    })
}

/// Why an accepted program has no answer.
fn unsolved(failure: CertifyError, labels: &[Label]) -> Report {
    match failure.error {
        error if failure.rejected => Report::rejected(error),
        Error::CostLimit { relation, tuple } => limits::cost(
            &relation,
            tuple.iter().map(|&label| &labels[label as usize]),
        ),
        error => Report::fault(error),
    }
}

/// The facts of each relation, from the value of every possible tuple.
fn rows(
    values: &[u32],
    labels: &[Label],
    program: &Program,
    carrier: Carrier,
) -> Result<Facts, Report> {
    let size = |relation: &Relation| program.domain.pow(relation.arity.into()) as usize;
    // One value more belongs to the empty condition.
    if values.len() != program.relations.iter().map(size).sum::<usize>() + 1 {
        return Err(Report::fault("a certificate with another number of values"));
    }
    let mut start = 0;
    let held: Vec<Held> = program
        .relations
        .iter()
        .map(|relation| {
            let first = start;
            start += size(relation);
            Held {
                relation,
                values: &values[first..start],
                domain: program.domain,
                carrier,
            }
        })
        .collect();
    limits::answer(&held, labels)?;
    let relations = held.iter().map(|held| {
        let rows = held.facts().map(|(position, cost)| Row {
            tuple: held
                .tuple(position)
                .map(|label| labels[label].clone())
                .collect(),
            cost,
        });
        (held.relation.name.clone(), rows.collect())
    });
    Ok(relations.collect())
}

/// The values of all tuples of one relation.
struct Held<'a> {
    relation: &'a Relation,
    values: &'a [u32],
    domain: u32,
    carrier: Carrier,
}

impl Held<'_> {
    /// The position of each fact that follows, with its cost if it has one.
    fn facts(&self) -> impl Iterator<Item = (usize, Option<u32>)> + '_ {
        let priced = self.carrier == Carrier::BoundedMinPlus;
        let values = self.values.iter().enumerate();
        let present = values.filter(|&(_, &value)| value != self.carrier.zero());
        present.map(move |(position, &value)| (position, priced.then_some(value)))
    }

    /// The label numbers of the tuple at a position.
    fn tuple(&self, position: usize) -> impl Iterator<Item = usize> {
        tuple_at(position, self.relation.arity, self.domain)
    }
}

/// The label numbers of the tuple at `position` in a relation, whose tuples
/// are ordered by their first label, then the next.
fn tuple_at(position: usize, arity: u8, domain: u32) -> impl Iterator<Item = usize> {
    let domain = domain as usize;
    (0..u32::from(arity))
        .rev()
        .map(move |later| position / domain.pow(later) % domain)
}

#[cfg(test)]
mod tests;
