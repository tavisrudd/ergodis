//! The slower reader of a rule document, which runs after a refusal, and the
//! mistakes between its rules and its facts.

use super::{explain, Row, MAX_COST};
use crate::document::mistakes::{counted, described, literal, Field, Item, Number, Reader};
use ergodis_contract::rule_contract::Rule;
use ergodis_report::{nearest, shorten, Diagnostic, Kind, Report, Span};
use serde_json::value::RawValue;
use std::cell::OnceCell;
use std::collections::BTreeSet;

const DOCUMENT: [Field; 2] = [("rules", "rules", true), ("facts", "facts", true)];
const ROW: [Field; 2] = [("tuple", "tuple", true), ("cost", "cost", true)];
const COST: Number = Number("cost", "costs", 0, MAX_COST as i128);

/// Every mistake in a document whose facts are lists of labels.
pub(super) fn tuples(reader: &mut Reader, root: &RawValue) {
    reader.nesting =
        "each relation has a list of tuples, such as {\"road\": [[\"home\", \"mall\"]]}";
    walk(reader, root, |reader, rows, labels| {
        // Costs are one mistake, however many rows have them.
        let costs = |row: &&RawValue| {
            let row =
                serde_json::from_str::<std::collections::HashMap<String, &RawValue>>(row.get());
            row.is_ok_and(|row| row.contains_key("cost"))
        };
        if rows.iter().any(costs) {
            let message = "{0} gives costs, but reachable takes tuples alone".to_owned();
            let mistake = reader.here(Kind::Type, "costs-form", message);
            return reader
                .push(mistake.expected("a list of labels for each tuple, such as [\"home\"]"));
        }
        for (index, row) in rows.iter().enumerate() {
            reader.inside(index, |reader| tuple(reader, row, labels));
        }
    });
}

/// Every mistake in a document whose facts have costs.
pub(super) fn costs(reader: &mut Reader, root: &RawValue) {
    reader.nesting = "each relation has a list of tuples with costs, such as \
        {\"road\": [{\"tuple\": [\"home\", \"mall\"], \"cost\": 4}]}";
    reader.item = Item("tuple", "tuples", "");
    walk(reader, root, |reader, rows, labels| {
        if rows.iter().any(|row| row.get().starts_with('[')) {
            let message = "{0} lists tuples without costs".to_owned();
            let mistake = reader.here(Kind::Type, "costs-form", message);
            let expected = "a cost for each tuple, such as {\"tuple\": [\"home\"], \"cost\": 0}";
            return reader.push(mistake.expected(expected));
        }
        for (index, row) in rows.iter().enumerate() {
            reader.inside(index, |reader| {
                let [given, cost] = reader.fields(row, &ROW);
                if let Some((name, raw)) = given {
                    reader.inside(&*name, |reader| tuple(reader, raw, labels));
                }
                if let Some((name, raw)) = cost {
                    reader.inside(&*name, |reader| reader.integer(raw, &COST, "an integer"));
                }
            });
        }
    });
}

/// The first text label and the first integer label of a document.
type Kinds<'a> = [Option<&'a RawValue>; 2];

fn walk<'a>(
    reader: &mut Reader,
    root: &'a RawValue,
    read: impl Fn(&mut Reader, &[&'a RawValue], &mut Kinds<'a>),
) {
    let [rules, facts] = reader.fields(root, &DOCUMENT);
    if let Some((name, raw)) = rules {
        reader.inside(&*name, |reader| {
            if !raw.get().starts_with('"') {
                let message = format!("{{0}} must be text, not {}", literal(&described(raw)));
                reader.push(reader.here(Kind::Type, "not-a-string", message));
            } else {
                whole_text(reader, raw);
            }
        });
    }
    let Some((name, raw)) = facts else { return };
    reader.inside(&*name, |reader| {
        let expected = "an object with a list of tuples for each relation";
        let entries = reader.entries(raw, "not-an-object", "an object", |m| m.expected(expected));
        let (mut seen, mut labels) = (BTreeSet::new(), [None; 2]);
        for (relation, raw) in entries.unwrap_or_default() {
            if !seen.insert(relation.clone()) {
                let shown = literal(&shorten(&relation));
                let message = format!("{{0}} has \"{shown}\" more than once");
                reader.push(reader.here(Kind::Input, "duplicate-field", message));
            }
            reader.inside(&*relation, |reader| {
                if let Some(rows) = reader.each(raw, "tuples", |_, _| {}) {
                    read(reader, &rows, &mut labels);
                }
            });
        }
        if let [Some(text), Some(integer)] = labels {
            let [text, integer] = [text, integer].map(|raw| literal(&shorten(raw.get())));
            let message = format!("{{0}} mixes text and integer labels: {text} and {integer}");
            let mistake = reader.here(Kind::Type, "mixed-labels", message);
            reader.push(mistake.expected("labels that are all text or all integers"));
        }
    });
}

fn whole_text(reader: &mut Reader, raw: &RawValue) {
    if serde_json::from_str::<String>(raw.get()).is_err() {
        let message = "{0} contains half of a surrogate pair".to_owned();
        reader.push(reader.here(Kind::Input, "not-text", message));
    }
}

fn tuple<'a>(reader: &mut Reader, raw: &'a RawValue, labels: &mut Kinds<'a>) {
    let Ok(items) = serde_json::from_str::<Vec<&RawValue>>(raw.get()) else {
        let shown = literal(&described(raw));
        let message = format!("{{0}} must be a tuple of labels, not {shown}");
        let mistake = reader.here(Kind::Type, "not-a-tuple", message);
        return reader.push(
            match serde_json::from_str::<super::Label>(raw.get()) {
                Ok(_) if shorten(raw.get()) == raw.get() => {
                    mistake.help(format!("write [{}] for one label", raw.get()))
                }
                _ => mistake.expected("a list of labels, such as [\"home\", \"mall\"]"),
            }
            .unit("tuple", "tuples"),
        );
    };
    for (index, item) in items.into_iter().enumerate() {
        reader.inside(index, |reader| label(reader, item, labels));
    }
}

fn label<'a>(reader: &mut Reader, raw: &'a RawValue, labels: &mut Kinds<'a>) {
    let text = raw.get();
    let digits = text.strip_prefix('-').unwrap_or(text);
    if text.starts_with('"') {
        labels[0].get_or_insert(raw);
        whole_text(reader, raw);
    } else if text != "-0" && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        labels[1].get_or_insert(raw);
        if text.parse::<i64>().is_err() {
            let (shown, low, high) = (shorten(text), i64::MIN, i64::MAX);
            let message =
                format!("{{0}} is {shown}, but an integer label must be from {low} to {high}");
            let mistake = reader.here(Kind::Input, "number-range", message);
            reader.push(mistake.unit("label", "labels"));
        }
    } else {
        let shown = literal(&described(raw));
        let message = format!("{{0}} must be text or an integer, not {shown}");
        let mistake = reader.here(Kind::Type, "not-a-label", message);
        reader.push(mistake.unit("label", "labels"));
    }
}

/// The relations that only the rules or only the facts name, and the tuples
/// whose length is not the number of arguments in the rules.
pub(super) fn unmatched(
    source: &str,
    rules: &[Rule],
    arities: &[(String, u8)],
    facts: &[(String, Vec<Row>)],
) -> Result<(), Report> {
    let (mut report, places) = (Report::default(), OnceCell::new());
    let given: BTreeSet<&str> = facts.iter().map(|(name, _)| name.as_str()).collect();
    let derived: BTreeSet<&str> = rules.iter().map(|r| r.head.relation.as_str()).collect();
    let mut known: BTreeSet<&str> = given.union(&derived).copied().collect();
    for (index, rule) in rules.iter().enumerate() {
        for (condition, atom) in rule.body.iter().enumerate() {
            let name = atom.relation.as_str();
            // Each relation is reported once.
            if known.insert(name) {
                let message = format!("`{name}` has no facts and no rule derives it");
                let mistake = Diagnostic::new(Kind::Input, "unknown-relation", message);
                let places = places.get_or_init(|| explain::relations(source));
                let place = places[index][condition + 1].clone();
                let mistake = mistake.at(Span::new("rules", source, place));
                let mistake = mistake.label("always empty");
                let near = nearest(name, given.iter().chain(&derived).copied());
                report.push(match near {
                    Some(near) => mistake.guess(format!(
                        "did you mean `{near}`, which {}?",
                        match given.contains(near) {
                            true => "is in the facts",
                            false => "a rule derives",
                        }
                    )),
                    None => mistake,
                });
            }
        }
    }
    let misnamed = !report.is_empty();
    for (name, rows) in facts {
        let place = |row: Option<usize>| {
            let mut path = vec!["facts".into(), name.as_str().into()];
            path.extend(row.map(Into::into));
            path
        };
        let Some(&(_, arity)) = arities.iter().find(|(used, _)| used == name) else {
            // With a wrong name in a rule, these can be the facts it meant.
            if !misnamed {
                let message = "no rule uses {0}";
                let mistake = Diagnostic::new(Kind::Input, "unknown-relation", message);
                let mistake = mistake.at(place(None));
                // Only a relation without facts can be the one meant.
                let used = arities.iter().map(|(used, _)| used.as_str());
                let near = nearest(name, used.filter(|used| !given.contains(used)));
                report.push(match near {
                    Some(near) => mistake.did_you_mean(format_args!("\"{near}\"")),
                    None => mistake,
                });
            }
            continue;
        };
        for (index, row) in rows.iter().enumerate() {
            if row.tuple.len() != usize::from(arity) {
                let labels = counted(row.tuple.len(), "label");
                let message =
                    format!("{{0}} has {labels}, but the rules use `{name}` with {arity}");
                let found = serde_json::to_string(&row.tuple).unwrap_or_default();
                let mistake = Diagnostic::new(Kind::Input, "tuple-length", message);
                report.push(
                    mistake
                        .at(place(Some(index)))
                        .found(shorten(&found))
                        .unit("tuple", "tuples"),
                );
            }
        }
    }
    match report.is_empty() {
        true => Ok(()),
        false => Err(report),
    }
}
