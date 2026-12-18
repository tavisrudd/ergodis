//! The slower reader of the solver documents. It runs only after a document has
//! been refused, walks the original text once and names every mistake by its
//! place and as the caller wrote it.

use super::syntax;
use ergodis_report::{nearest, shorten, Diagnostic, Key, Kind, Report};
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;
use std::collections::HashSet;
use std::hash::Hash;

/// What a number is, in the singular and the plural, with its range.
pub(crate) struct Number(pub &'static str, pub &'static str, pub i128, pub i128);
const CAPACITY: Number = Number("capacity", "capacities", 0, MAX);
const LOAD: Number = Number("load", "loads", 0, MAX);
/// The solver refuses a weight of zero when it checks the weights.
const WEIGHT: Number = Number("weight", "weights", 1, MAX);
const BUDGET: Number = Number("budget", "budgets", 0, MAX);
const COST: Number = Number("cost", "costs", 0, MAX);
const VALUE: Number = Number("value", "values", i64::MIN as i128, i64::MAX as i128);
const MAX: i128 = u32::MAX as i128;

/// A field's name, its older name, and whether it must be present.
pub(crate) type Field = (&'static str, &'static str, bool);
const ASSIGN: [Field; 3] = [
    ("capacities", "capacities", true),
    ("jobs", "families", true),
    ("positive_grading", "positive_grading", false),
];
const SELECT: [Field; 2] = [("budget", "budget", true), ("groups", "families", true)];
const OPTION: [Field; 2] = [("cost", "load", true), ("value", "score", true)];

/// Every mistake `walk` finds in `document`, wrong types before anything else.
/// `refusal` is what the typed reader said, for a mistake `walk` misses.
pub(crate) fn find(document: &[u8], walk: fn(&mut Reader, &RawValue), refusal: &str) -> Report {
    let text = match std::str::from_utf8(document) {
        Ok(text) => text,
        Err(error) => {
            let at = error.valid_up_to();
            return Diagnostic::not_utf8("not-json", "input", document, at).into();
        }
    };
    let Ok(root) = serde_json::from_str(text) else {
        let vague = || Diagnostic::new(Kind::Input, "not-json", "the input is not JSON");
        return syntax::mistake(text).unwrap_or_else(vague).into();
    };
    walked(root, walk).unwrap_or_else(|| {
        // Both readers accept the same documents, so this is not reached.
        Diagnostic::new(Kind::Fault, "not-json", "the document cannot be read")
            .found(refusal)
            .into()
    })
}

pub(crate) fn walked(root: &RawValue, walk: fn(&mut Reader, &RawValue)) -> Option<Report> {
    let mut reader = Reader::default();
    walk(&mut reader, root);
    [reader.types, reader.inputs]
        .into_iter()
        .find(|report| !report.is_empty())
}

/// The name the document uses for its `jobs` or `groups`, for a path into it.
pub(crate) fn list_key(document: &[u8], name: &str) -> Key {
    let entries = serde_json::from_slice::<Entries<&RawValue>>(document);
    let old = entries.is_ok_and(|entries| entries.0.iter().any(|(name, _)| name == "families"));
    Key::from(if old { "families" } else { name })
}

/// An object's fields in input order, repeated names included.
pub(crate) struct Entries<V>(pub Vec<(String, V)>);

impl<'de, V: Deserialize<'de>> Deserialize<'de> for Entries<V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct InOrder<V>(std::marker::PhantomData<V>);
        impl<'de, V: Deserialize<'de>> Visitor<'de> for InOrder<V> {
            type Value = Vec<(String, V)>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    entries.push(entry);
                }
                Ok(entries)
            }
        }
        let fields = InOrder(std::marker::PhantomData);
        deserializer.deserialize_map(fields).map(Entries)
    }
}

/// A value as a message names it.
pub(crate) fn described(raw: &RawValue) -> String {
    let text = raw.get();
    match text.as_bytes()[0] {
        b'[' => "a list".to_owned(),
        b'{' => "an object".to_owned(),
        b'"' => format!("the text {}", shorten(text)),
        _ => shorten(text),
    }
}

/// Text from the document inside a message, whose markers use braces.
pub(crate) fn literal(text: &str) -> String {
    text.replace('{', "{{").replace('}', "}}")
}

fn written(items: &[&RawValue]) -> String {
    let items: Vec<&str> = items.iter().map(|item| item.get()).collect();
    format!("[{}]", shorten(&items.join(", ")))
}

fn quoted(names: impl IntoIterator<Item = &'static str>, last: &str) -> String {
    let names: Vec<String> = names
        .into_iter()
        .map(|name| format!("\"{name}\""))
        .collect();
    match names.split_last() {
        Some((end, rest)) if !rest.is_empty() => format!("{} {last} {end}", rest.join(", ")),
        _ => names.concat(),
    }
}

pub(crate) fn counted(count: usize, unit: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{plural}")
}

/// The items in order, each once. The work grows with their number.
fn distinct<T: Clone + Eq + Hash>(mut items: Vec<T>) -> Vec<T> {
    let mut seen = HashSet::with_capacity(items.len());
    items.retain(|item| seen.insert(item.clone()));
    items
}

/// Whether a JSON number is whole, and its value unless it is huge.
fn whole(text: &str) -> Option<Option<i128>> {
    let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let (integer, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{integer}{fraction}");
    let kept = digits.trim_end_matches('0');
    if !kept.contains(|c: char| c.is_ascii_digit()) {
        // Only zeros. Other text without digits is no number.
        return digits.ends_with('0').then_some(Some(0));
    }
    let zeros = (digits.len() - kept.len()) as i64 - fraction.len() as i64;
    match exponent
        .parse::<i64>()
        .map(|exponent| exponent.saturating_add(zeros))
    {
        Ok(power) if power < 0 => None,
        Ok(power) => Some(
            u32::try_from(power)
                .ok()
                .and_then(|power| 10i128.checked_pow(power))
                .and_then(|scale| kept.parse::<i128>().ok()?.checked_mul(scale)),
        ),
        // The exponent itself is huge; its sign decides.
        Err(_) => (!exponent.starts_with('-')).then_some(None),
    }
}

/// What an object inside the document stands for, in the singular and the
/// plural, and help for a list in its place.
#[derive(Clone, Copy, Default)]
pub(crate) struct Item(pub &'static str, pub &'static str, pub &'static str);

#[derive(Default)]
pub(crate) struct Reader {
    types: Report,
    inputs: Report,
    path: Vec<Key>,
    /// How the document nests its lists, as help.
    pub(crate) nesting: &'static str,
    pub(crate) item: Item,
}

impl Reader {
    /// A mistake at the current place.
    pub(crate) fn here(&self, kind: Kind, code: &'static str, message: String) -> Diagnostic {
        Diagnostic::new(kind, code, message).at(self.path.clone())
    }
    pub(crate) fn push(&mut self, mistake: Diagnostic) {
        match mistake.kind {
            Kind::Type => self.types.push(mistake),
            _ => self.inputs.push(mistake),
        }
    }
    pub(crate) fn inside<T>(
        &mut self,
        key: impl Into<Key>,
        read: impl FnOnce(&mut Self) -> T,
    ) -> T {
        self.path.push(key.into());
        let result = read(self);
        self.path.pop();
        result
    }

    /// Read each item of a list of `what`, and return the items.
    pub(crate) fn each<'a>(
        &mut self,
        raw: &'a RawValue,
        what: &str,
        mut read: impl FnMut(&mut Self, &'a RawValue),
    ) -> Option<Vec<&'a RawValue>> {
        let Ok(items) = serde_json::from_str::<Vec<&RawValue>>(raw.get()) else {
            let message = format!(
                "{{0}} must be a list of {what}, not {}",
                literal(&described(raw))
            );
            let mut mistake = self.here(Kind::Type, "not-a-list", message);
            // Below the outer list, the nesting is the likely mistake.
            if self.path.len() > 1 {
                mistake = mistake.help(self.nesting);
            }
            self.push(mistake);
            return None;
        };
        for (index, item) in items.iter().enumerate() {
            self.inside(index, |reader| read(reader, item));
        }
        Some(items)
    }

    /// Read one integer; `form` is what the place accepts.
    pub(crate) fn integer(&mut self, raw: &RawValue, number: &Number, form: &str) {
        let &Number(unit, units, low, high) = number;
        let text = raw.get();
        let digits = text.strip_prefix('-').unwrap_or(text);
        if text != "-0" && digits.bytes().all(|byte| byte.is_ascii_digit()) {
            // A number too long to parse is out of every range.
            let value = text.parse::<i128>();
            if value.is_ok_and(|value| (low..=high).contains(&value)) {
                return;
            }
            // A cost or value is named by its option.
            let (verb, depth) = match unit {
                "cost" => ("costs", 3),
                "value" => ("has the value", 3),
                _ => ("is", self.path.len()),
            };
            let message = format!(
                "{{0}} {verb} {}, but a {unit} must be from {low} to {high}",
                shorten(text)
            );
            let mistake = Diagnostic::new(Kind::Input, "number-range", message);
            return self.push(mistake.at(self.path[..depth].to_vec()).unit(unit, units));
        }
        // The same number in another form, such as 3.0 or 1e3.
        let number = matches!(text.as_bytes()[0], b'-' | b'0'..=b'9');
        let whole = number.then(|| whole(text)).flatten();
        let without = match whole.is_some() && text.contains(['e', 'E']) {
            true => " without an exponent",
            false => "",
        };
        let shown = literal(&described(raw));
        let message = format!("{{0}} must be {form}{without}, not {shown}");
        let mut mistake = self.here(Kind::Type, "not-an-integer", message);
        if matches!(text, "true" | "false") {
            mistake = mistake.found("a Boolean");
        }
        if let Some(whole) = whole.flatten().filter(|n| (low..=high).contains(n)) {
            mistake = mistake.help(format!("write {whole}"));
        }
        self.push(mistake.unit(unit, units));
    }

    /// Read one integer or a list of them, and return a list's items.
    fn one_or_many<'a>(&mut self, raw: &'a RawValue, number: &Number) -> Option<Vec<&'a RawValue>> {
        let form = "an integer or a list of integers";
        match raw.get().as_bytes()[0] {
            b'[' => self.each(raw, "integers", |reader, item| {
                reader.integer(item, number, "an integer");
            }),
            b'"' | b'{' => {
                let message = format!("{{0}} must be {form}, not {}", literal(&described(raw)));
                self.push(self.here(Kind::Type, "not-a-list", message));
                None
            }
            _ => {
                self.integer(raw, number, form);
                Some(vec![raw])
            }
        }
    }

    /// The fields of an object in input order, or a mistake with `code` that
    /// says `what` was needed.
    pub(crate) fn entries<'a>(
        &mut self,
        raw: &'a RawValue,
        code: &'static str,
        what: &str,
        explain: impl FnOnce(Diagnostic) -> Diagnostic,
    ) -> Option<Vec<(String, &'a RawValue)>> {
        let object = serde_json::from_str(raw.get());
        self.push(match object {
            Ok(Entries(entries)) => return Some(entries),
            Err(_) if raw.get().starts_with('{') => {
                let message = "{0} has a field name with half of a surrogate pair".to_owned();
                self.here(Kind::Input, "not-text", message)
            }
            Err(_) => {
                let message = format!("{{0}} must be {what}, not {}", literal(&described(raw)));
                explain(self.here(Kind::Type, code, message))
            }
        });
        None
    }

    /// The `known` fields of an object, each with the name the document uses.
    pub(crate) fn fields<'a, const N: usize>(
        &mut self,
        raw: &'a RawValue,
        known: &[Field; N],
    ) -> [Option<(String, &'a RawValue)>; N] {
        let mut found = [const { None }; N];
        let item = (!self.path.is_empty()).then_some(self.item);
        let form = known.map(|field| field.0).join(", ");
        let names = || known.iter().map(|field| field.0);
        let required = || known.iter().filter(|field| field.2).map(|field| field.0);
        let entries = match item {
            Some(Item(_, _, help)) => {
                let list = raw.get().starts_with('[');
                let help = if list { help } else { self.nesting };
                let what = format!("a {{{{ {form} }}}} object");
                self.entries(raw, "pair-shape", &what, |mistake| mistake.help(help))
            }
            None => self.entries(raw, "not-an-object", "an object", |mistake| {
                mistake.expected(format!("an object with {}", quoted(required(), "and")))
            }),
        };
        let Some(entries) = entries else { return found };
        let slot = |name: &str| {
            known
                .iter()
                .position(|field| name == field.0 || name == field.1)
        };
        // A field with one name several times, or with both its names.
        let (mut repeated, mut unknown) = (Vec::new(), Vec::new());
        for (name, value) in entries {
            let Some(slot) = slot(&name) else {
                unknown.push(name);
                continue;
            };
            let message = match &found[slot] {
                None => {
                    found[slot] = Some((name, value));
                    continue;
                }
                Some((first, _)) if *first == name => {
                    format!("{{0}} has \"{name}\" more than once")
                }
                Some((first, _)) => {
                    format!("{{0}} has both \"{first}\" and \"{name}\", which mean the same")
                }
            };
            if !repeated.contains(&message) {
                repeated.push(message);
            }
        }
        for message in repeated {
            self.push(self.here(Kind::Input, "duplicate-field", message));
        }
        let absent = known.iter().zip(&found);
        let absent: Vec<&Field> = absent
            .filter(|(_, v)| v.is_none())
            .map(|(f, _)| f)
            .collect();
        let mut misspelt = Vec::new();
        for name in distinct(unknown) {
            let shown = literal(&shorten(&name));
            let message = format!("{{0}} has an unknown field \"{shown}\"");
            let mut mistake = self
                .here(Kind::Input, "unknown-field", message)
                .expected(quoted(names(), "or"));
            // Only a field that is not there yet can be the one meant.
            let candidates = absent.iter().flat_map(|field| [field.0, field.1]);
            if let Some(near) = nearest(&name, candidates) {
                mistake = mistake.did_you_mean(format_args!("\"{near}\""));
                misspelt.extend(slot(near));
            }
            self.push(mistake);
        }
        for field in absent {
            // A misspelt field is already reported.
            if !field.2 || slot(field.0).is_some_and(|slot| misspelt.contains(&slot)) {
                continue;
            }
            let message = format!("{{0}} has no \"{}\"", field.0);
            let mistake = self.here(Kind::Input, "missing-field", message);
            self.push(match item {
                Some(Item(unit, units, _)) => {
                    let expected = mistake.expected(format!("a {{ {form} }} object"));
                    expected.unit(unit, units)
                }
                None => mistake.expected(quoted(required(), "and")),
            });
        }
        found
    }

    pub(crate) fn assign(&mut self, root: &RawValue) {
        self.nesting =
            "a job is a list of options, and an option a list of loads, such as [[3, 0], [0, 2]]";
        let [capacities, jobs, grading] = self.fields(root, &ASSIGN);
        let integers = |reader: &mut Self, raw, what, number| {
            reader.each(raw, what, |reader, item| {
                reader.integer(item, number, "an integer")
            })
        };
        let width = capacities.and_then(|(name, raw)| {
            self.inside(&*name, |reader| {
                integers(reader, raw, "integers", &CAPACITY)
            })
        });
        let width = width.map(|items| items.len());
        if let Some((name, raw)) = jobs {
            self.inside(&*name, |reader| {
                reader.each(raw, "jobs", |reader, job| {
                    reader.each(job, "options", |reader, option| {
                        let loads = integers(reader, option, "loads", &LOAD);
                        let (Some(loads), Some(width)) = (loads, width) else {
                            return;
                        };
                        if loads.len() != width {
                            reader.push(reader.load_count(&loads, width));
                        }
                    });
                })
            });
        }
        if let Some((name, raw)) = grading.filter(|(_, raw)| raw.get() != "null") {
            self.inside(&*name, |reader| {
                let weights = integers(reader, raw, "integers", &WEIGHT);
                if let (Some(weights), Some(width)) = (weights, width) {
                    if weights.len() != width {
                        let mistake =
                            reader.count("weight-count", counted(weights.len(), "weight"), width);
                        reader.push(mistake.expected("one weight for each capacity"));
                    }
                }
            });
        }
    }

    fn load_count(&self, loads: &[&RawValue], width: usize) -> Diagnostic {
        self.count("load-count", counted(loads.len(), "load"), width)
            .found(written(loads))
            .expected("one load for each capacity")
            .unit("option", "options")
    }

    /// A list that is not as long as the capacities.
    fn count(&self, code: &'static str, has: String, width: usize) -> Diagnostic {
        let capacities = match width {
            1 => "is 1 capacity".to_owned(),
            _ => format!("are {width} capacities"),
        };
        let message = format!("{{0}} has {has}, but there {capacities}");
        self.here(Kind::Input, code, message)
    }

    pub(crate) fn select(&mut self, root: &RawValue) {
        self.nesting = "for items to take or leave, put each in a list of its own: \
            [[{\"cost\": 3, \"value\": 5}], [{\"cost\": 4, \"value\": 6}]]";
        self.item = Item(
            "option",
            "options",
            "an option names its numbers, such as {\"cost\": 3, \"value\": 5}",
        );
        let [budget, groups] = self.fields(root, &SELECT);
        if let Some((name, raw)) = budget {
            self.inside(&*name, |reader| {
                let budgets = reader.one_or_many(raw, &BUDGET);
                if budgets.is_some_and(|budgets| budgets.is_empty()) {
                    let message = "{0} is an empty list".to_owned();
                    let mistake = reader.here(Kind::Input, "no-budget", message);
                    reader.push(mistake.expected("one budget, or a list with at least one"));
                }
            });
        }
        // The first option with values sets how many every option needs.
        let mut first: Option<(Vec<Key>, usize)> = None;
        let Some((name, raw)) = groups else { return };
        self.inside(&*name, |reader| {
            reader.each(raw, "groups", |reader, group| {
                reader.each(group, "options", |reader, option| {
                    let [cost, value] = reader.fields(option, &OPTION);
                    if let Some((name, raw)) = cost {
                        reader.inside(&*name, |reader| reader.integer(raw, &COST, "an integer"));
                    }
                    let values = value.and_then(|(name, raw)| {
                        reader.inside(&*name, |reader| reader.one_or_many(raw, &VALUE))
                    });
                    let Some(values) = values else { return };
                    if values.is_empty() {
                        let message = "{0} has no value".to_owned();
                        let mistake = reader.here(Kind::Input, "no-values", message);
                        let expected = "a number, or 1 to 4 numbers with the most important first";
                        reader.push(mistake.expected(expected).unit("option", "options"));
                        return;
                    }
                    let (place, width) =
                        first.get_or_insert_with(|| (reader.path.clone(), values.len()));
                    if values.len() != *width {
                        let message = format!(
                            "{{0}} has {}, but {{1}} has {width}",
                            counted(values.len(), "value")
                        );
                        let mistake = reader.here(Kind::Input, "value-count", message);
                        reader.push(
                            mistake
                                .related(place.clone(), "the first option")
                                .found(written(&values))
                                .expected("the same number of values in every option")
                                .unit("option", "options"),
                        );
                    }
                });
            })
        });
    }
}

#[cfg(test)]
mod tests;
