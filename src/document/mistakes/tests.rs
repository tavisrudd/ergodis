//! Both readers must accept the same documents, or a refusal would have no
//! mistake to name.
use super::*;
use crate::allocation_io::{assign, select};
use crate::ScheduleLimits;

/// Deterministic choices below a bound.
struct Choices(u64);
impl Choices {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) as usize % bound
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

const ODD: [&str; 33] = [
    "0",
    "-0",
    "-1",
    "3.0",
    "-2.00",
    "0.0",
    "-0.0",
    "1e3",
    "1E0",
    "1.5",
    "4294967295",
    "4294967296",
    "9223372036854775807",
    "9223372036854775808",
    "-9223372036854775808",
    "-9223372036854775809",
    "18446744073709551616",
    "99999999999999999999999999999999999999999999999999999999999999999999999999",
    "1e999",
    "true",
    "false",
    "null",
    "\"5\"",
    "\"\\ud800\"",
    "\"{0}\"",
    "[]",
    "[3, 5]",
    "[[1]]",
    "{}",
    "{\"cost\": 1, \"value\": 2}",
    "{\"load\": 1, \"score\": [2]}",
    "{\"\\ud800\": 1}",
    "{\"cost\": 1, \"load\": 1, \"value\": 1}",
];

struct Writer {
    random: Choices,
    /// One value in this many is odd.
    rarity: usize,
}
impl Writer {
    fn value(&mut self, usual: impl FnOnce(&mut Self) -> String) -> String {
        if self.random.below(self.rarity) == 0 {
            return self.random.pick(&ODD).to_owned();
        }
        usual(self)
    }
    fn small(&mut self) -> String {
        self.value(|writer| writer.random.below(6).to_string())
    }
    fn list(&mut self, length: usize, mut item: impl FnMut(&mut Self) -> String) -> String {
        self.value(|writer| {
            let items: Vec<String> = (0..length).map(|_| item(writer)).collect();
            format!("[{}]", items.join(", "))
        })
    }
    /// An object, sometimes with a field missing, renamed or written twice.
    fn object(&mut self, fields: Vec<(&str, &str, String)>) -> String {
        self.value(|writer| {
            let mut parts = Vec::new();
            for (name, old, value) in fields {
                let odd = writer.random.below(writer.rarity * 2);
                let name = match writer.random.below(4) {
                    0 => old,
                    _ => name,
                };
                match odd {
                    0 => continue,
                    1 => parts.push(format!("\"{name}s\": {value}")),
                    2 => parts.push(format!("\"{old}\": {value}")),
                    _ => {}
                }
                parts.push(format!("\"{name}\": {value}"));
            }
            format!("{{{}}}", parts.join(", "))
        })
    }
    fn assignment(&mut self) -> String {
        let width = self.random.below(3);
        let capacities = self.list(width, Self::small);
        let jobs = self.random.below(4);
        let jobs = self.list(jobs, |writer| {
            let options = writer.random.below(3);
            writer.list(options, |writer| {
                let uneven = writer.random.below(writer.rarity) == 0;
                writer.list(width + usize::from(uneven), Self::small)
            })
        });
        let mut fields = vec![
            ("capacities", "capacities", capacities),
            ("jobs", "families", jobs),
        ];
        if self.random.below(6) == 0 {
            let weights = self.list(width, Self::small);
            fields.push(("positive_grading", "positive_grading", weights));
        }
        self.object(fields)
    }
    fn selection(&mut self) -> String {
        let budgets = self.random.below(4);
        let budget = match budgets {
            0 => self.small(),
            _ => self.list(budgets, Self::small),
        };
        let width = 1 + self.random.below(3);
        let groups = self.random.below(4);
        let groups = self.list(groups, |writer| {
            let options = writer.random.below(3);
            writer.list(options, |writer| {
                let cost = writer.small();
                let uneven = writer.random.below(writer.rarity) == 0;
                let value = match width + usize::from(uneven) {
                    1 => writer.small(),
                    width => writer.list(width, Self::small),
                };
                writer.object(vec![("cost", "load", cost), ("value", "score", value)])
            })
        });
        self.object(vec![
            ("budget", "budget", budget),
            ("groups", "families", groups),
        ])
    }
}

/// The report of a refused document, after checking that the second reader
/// agrees with the answer or refusal and that nothing internal is shown.
fn agree(
    document: &str,
    result: Result<(), Report>,
    walk: fn(&mut Reader, &RawValue),
) -> Option<Report> {
    let root = serde_json::from_str::<&RawValue>(document);
    let found = root.as_ref().ok().and_then(|root| walked(root, walk));
    let report = result.err();
    // Limits and the grading check come after both readers accept.
    let refusal = report.filter(|report| {
        let code = report.diagnostics[0].code;
        assert_ne!(report.kind(), Kind::Fault, "{document}\n{report}");
        report.kind() != Kind::Limit && code != "grading"
    });
    match (&root, &refusal) {
        (Ok(_), refusal) => assert_eq!(&found, refusal, "{document}"),
        (Err(_), Some(report)) => {
            assert_eq!(report.diagnostics[0].code, "not-json");
            let vague = report.diagnostics[0].headline() == "the input is not JSON";
            assert!(!vague, "{document}");
        }
        (Err(_), None) => panic!("accepted text that is not JSON: {document}"),
    }
    for diagnostic in refusal.iter().flat_map(|report| &report.diagnostics) {
        let help = diagnostic.help.as_ref().map(|help| &help.text);
        let notes = [&diagnostic.found, &diagnostic.expected];
        let notes = notes.into_iter().flatten().chain(help);
        for shown in notes.chain([&diagnostic.headline()]) {
            for internal in [
                "u32",
                "i64",
                "u64",
                "f64",
                "serde",
                "untagged",
                "variant",
                "struct",
                "ident",
                "invalid type",
                "invalid value",
                "cannot be read",
                "EOF",
                "RawValue",
            ] {
                assert!(!shown.contains(internal), "{document}\n{shown}");
            }
        }
    }
    refusal
}

#[test]
fn both_readers_accept_the_same_documents() {
    let (mut accepted, mut refused) = ([0, 0], std::collections::BTreeMap::new());
    for seed in 0..60_000u64 {
        let mut writer = Writer {
            random: Choices(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)),
            rarity: 8 + 40 * (seed as usize % 2),
        };
        let selection = seed % 4 < 2;
        let mut document = match selection {
            true => writer.selection(),
            false => writer.assignment(),
        };
        if seed % 5 == 0 {
            // Damage the text itself.
            let at = writer.random.below(document.len());
            let end = at + writer.random.below(3).min(document.len() - at);
            let text = writer
                .random
                .pick(&["", "", "x", "\"", "]", "{", ",", "-", "\\", "\n", "t"]);
            document.replace_range(at..end, text);
            document.truncate(document.len() - writer.random.below(2).min(document.len()));
        }
        let bytes = document.as_bytes();
        let refusal = if selection {
            let check = seed % 3 == 0;
            agree(&document, select(bytes, check).map(drop), Reader::select)
        } else {
            let limits = ScheduleLimits::UNLIMITED;
            agree(
                &document,
                assign(bytes, false, limits).map(drop),
                Reader::assign,
            )
        };
        match refusal {
            None => accepted[usize::from(selection)] += 1,
            Some(report) => {
                for diagnostic in report.diagnostics {
                    *refused.entry(diagnostic.code).or_insert(0) += 1;
                }
            }
        }
    }
    assert!(accepted.iter().all(|&count| count > 5_000), "{accepted:?}");
    let codes: Vec<&str> = refused.keys().copied().collect();
    assert_eq!(
        codes,
        [
            "duplicate-field",
            "load-count",
            "missing-field",
            "no-budget",
            "no-values",
            "not-a-list",
            "not-an-integer",
            "not-an-object",
            "not-json",
            "not-text",
            "number-range",
            "pair-shape",
            "unknown-field",
            "value-count",
            "weight-count",
        ]
    );
}

/// A wrong number, and how a message continues after the place. The first
/// marker is the verb with the value, the second the kind of number.
const WRONG: [(&str, &str); 12] = [
    ("1.5", "must be an integer, not 1.5"),
    ("2.0", "must be an integer, not 2.0"),
    ("-3.0", "must be an integer, not -3.0"),
    ("1e2", "must be an integer without an exponent, not 1e2"),
    ("true", "must be an integer, not true"),
    ("null", "must be an integer, not null"),
    ("\"{0}\"", "must be an integer, not the text \"{0}\""),
    ("{}", "must be an integer, not an object"),
    ("[[1]]", "must be an integer, not a list"),
    ("-7", "OUT"),
    ("4294967296", "OUT"),
    ("-9223372036854775809", "OUT"),
];

/// Check that the report of `document` is one mistake with this headline.
fn exactly(selection: bool, document: &str, headline: &str) {
    let report = match selection {
        true => select(document.as_bytes(), true).map(drop),
        false => assign(document.as_bytes(), false, ScheduleLimits::UNLIMITED).map(drop),
    };
    let report = report.expect_err(document);
    let shown = report.to_string();
    assert_eq!(report.diagnostics.len(), 1, "{document}\n{shown}");
    let mistake = &report.diagnostics[0];
    assert_eq!(
        (report.omitted, mistake.repeats.count),
        (0, 0),
        "{document}\n{shown}"
    );
    assert_eq!(mistake.headline(), headline, "{document}");
    let help = mistake.help.as_ref().map_or("", |help| &help.text);
    if let Some(number) = help.strip_prefix("write ") {
        // The advice must itself be accepted in that place.
        let wrong = headline.rsplit("not ").next().unwrap();
        let repaired = document.replacen(wrong, number, 1);
        let repaired = repaired.as_bytes();
        let accepted = match selection {
            true => select(repaired, true).is_ok(),
            false => assign(repaired, false, ScheduleLimits::UNLIMITED).is_ok(),
        };
        assert!(accepted, "{document}\n{shown}");
    }
}

/// `document` as text, with the text `raw` where it holds `"@"`.
fn with_raw(document: &serde_json::Value, raw: &str) -> String {
    document.to_string().replacen("\"@\"", raw, 1)
}

#[test]
fn one_known_mistake_in_a_good_assignment_is_the_only_one_named() {
    use serde_json::{json, Value};
    for seed in 0..6_000u64 {
        let mut random = Choices(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let width = 1 + random.below(3);
        let capacities: Vec<usize> = (0..width).map(|_| 1 + random.below(9)).collect();
        let jobs: Vec<Vec<Vec<usize>>> = (0..1 + random.below(3))
            .map(|_| {
                let mut option = || (0..width).map(|_| random.below(5)).collect();
                vec![option(), option()]
            })
            .collect();
        let mut document = json!({"capacities": capacities, "jobs": jobs});
        let name = if seed % 2 == 0 { "jobs" } else { "families" };
        if name == "families" {
            let jobs = document["jobs"].take();
            document = json!({"capacities": capacities, "families": jobs});
        }
        let (j, o) = (random.below(jobs.len()), random.below(2));
        let k = random.below(width);
        let (raw, wrong) = WRONG[random.below(WRONG.len())];
        let number = |place: String, unit: &str| match wrong {
            "OUT" => format!("{place} is {raw}, but a {unit} must be from 0 to 4294967295"),
            wrong => format!("{place} {wrong}"),
        };
        let plain = |count: usize, unit: &str| match count {
            1 => format!("1 {unit}"),
            _ => format!("{count} {unit}s"),
        };
        let there = match width {
            1 => "there is 1 capacity".to_owned(),
            _ => format!("there are {width} capacities"),
        };
        let place = format!("{name}[{j}][{o}]");
        let (text, headline) = match random.below(11) {
            0 => {
                document[name][j][o][k] = json!("@");
                (
                    with_raw(&document, raw),
                    number(format!("{place}[{k}]"), "load"),
                )
            }
            1 => {
                document["capacities"][k] = json!("@");
                (
                    with_raw(&document, raw),
                    number(format!("capacities[{k}]"), "capacity"),
                )
            }
            2 => {
                let loads = document[name][j][o].as_array_mut().unwrap();
                match random.below(2) {
                    0 => loads.push(json!(0)),
                    _ => drop(loads.pop()),
                }
                let has = plain(loads.len(), "load");
                (
                    document.to_string(),
                    format!("{place} has {has}, but {there}"),
                )
            }
            3 => {
                document[name][j][o] = json!(3);
                (
                    document.to_string(),
                    format!("{place} must be a list of loads, not 3"),
                )
            }
            4 => {
                document[name][j] = json!({"a": 1});
                let message = format!("{name}[{j}] must be a list of options, not an object");
                (document.to_string(), message)
            }
            5 => {
                document["limit"] = json!(1);
                (
                    document.to_string(),
                    "the document has an unknown field \"limit\"".into(),
                )
            }
            6 => {
                let text = document.to_string();
                let text = format!("{},\"{name}\":[]}}", &text[..text.len() - 1]);
                (text, format!("the document has \"{name}\" more than once"))
            }
            7 => {
                let removed = document.as_object_mut().unwrap().remove(name);
                assert!(removed.is_some());
                (document.to_string(), "the document has no \"jobs\"".into())
            }
            8 => {
                document["positive_grading"] = json!(vec![1; width + 1]);
                let has = plain(width + 1, "weight");
                (
                    document.to_string(),
                    format!("positive_grading has {has}, but {there}"),
                )
            }
            9 => {
                let mut weights = vec![1; width];
                weights[k] = 0;
                document["positive_grading"] = json!(weights);
                let range = "is 0, but a weight must be from 1 to 4294967295";
                (
                    document.to_string(),
                    format!("positive_grading[{k}] {range}"),
                )
            }
            _ => {
                document["positive_grading"] = json!(vec![1; width]);
                let empty = json!(vec![0; width]);
                document[name][0] = Value::Array(vec![empty.clone(), empty]);
                let message = format!(
                    "positive_grading needs a load on every option, but {name}[0][0] has none"
                );
                (document.to_string(), message)
            }
        };
        exactly(false, &text, &headline);
    }
}

#[test]
fn one_known_mistake_in_a_good_selection_is_the_only_one_named() {
    use serde_json::json;
    for seed in 0..6_000u64 {
        let mut random = Choices(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let width = 1 + random.below(4);
        let old = seed % 2 == 1;
        let (groups, cost, value) = match old {
            true => ("families", "load", "score"),
            false => ("groups", "cost", "value"),
        };
        let mut document = json!({"budget": [random.below(9), random.below(9)]});
        document[groups] = (0..2 + random.below(3))
            .map(|_| {
                let mut option = || {
                    let values: Vec<_> = (0..width).map(|_| random.below(9)).collect();
                    json!({(cost): random.below(9), (value): values})
                };
                json!([option(), option()])
            })
            .collect();
        let count = document[groups].as_array().unwrap().len();
        let (j, o) = (1 + random.below(count - 1), random.below(2));
        let k = random.below(width);
        let (raw, wrong) = WRONG[random.below(WRONG.len())];
        let place = format!("{groups}[{j}][{o}]");
        let top = "from 0 to 4294967295";
        let option = &mut document[groups][j][o];
        let (text, headline) = match random.below(9) {
            0 => {
                option[cost] = json!("@");
                let headline = match wrong {
                    "OUT" => format!("{place} costs {raw}, but a cost must be {top}"),
                    wrong => format!("{place}[\"{cost}\"] {wrong}"),
                };
                (with_raw(&document, raw), headline)
            }
            1 => {
                option[value][k] = json!("@");
                let (raw, headline) = match wrong {
                    "OUT" => (
                        "9223372036854775808",
                        format!("{place} has the value 9223372036854775808, but a value must be from -9223372036854775808 to 9223372036854775807"),
                    ),
                    wrong => (raw, format!("{place}[\"{value}\"][{k}] {wrong}")),
                };
                (with_raw(&document, raw), headline)
            }
            2 => {
                document["budget"] = json!("@");
                let either = "budget must be an integer or a list of integers";
                let headline = match (wrong, raw) {
                    ("OUT", _) => format!("budget is {raw}, but a budget must be {top}"),
                    (_, "[[1]]") => "budget[0] must be an integer, not a list".to_owned(),
                    (wrong, _) => wrong.replace("must be an integer", either),
                };
                (with_raw(&document, raw), headline)
            }
            3 => {
                option[value].as_array_mut().unwrap().push(json!(1));
                let first = match width {
                    1 => "1".to_owned(),
                    _ => width.to_string(),
                };
                let has = width + 1;
                let message = format!("{place} has {has} values, but {groups}[0][0] has {first}");
                (document.to_string(), message)
            }
            4 => {
                option[value] = json!([]);
                (document.to_string(), format!("{place} has no value"))
            }
            5 => {
                *option = json!([3, 5]);
                let message = format!("{place} must be a {{ cost, value }} object, not a list");
                (document.to_string(), message)
            }
            6 => {
                option["price"] = json!(1);
                (
                    document.to_string(),
                    format!("{place} has an unknown field \"price\""),
                )
            }
            7 => {
                option.as_object_mut().unwrap().remove(cost);
                (document.to_string(), format!("{place} has no \"cost\""))
            }
            _ => {
                document["budget"] = json!([]);
                (document.to_string(), "budget is an empty list".into())
            }
        };
        exactly(true, &text, &headline);
    }
}

#[test]
fn an_uneven_grading_names_two_options_with_their_totals() {
    let exactly = |text: &str, headline: &str| exactly(false, text, headline);
    // The lighter option of the second job hides the one that would be even.
    exactly(
        r#"{"capacities": [9, 9], "jobs": [[[2, 1]], [[3, 0], [1, 0]]], "positive_grading": [1, 1]}"#,
        "positive_grading gives jobs[0][0] the total 3, but jobs[1][1] 1",
    );
    for jobs in ["[]", "[[]]", "[[[9]]]"] {
        exactly(
            &format!(r#"{{"capacities": [5], "jobs": {jobs}, "positive_grading": [1]}}"#),
            "positive_grading needs at least one option that fits the capacities",
        );
    }
    let most = u32::MAX;
    exactly(
        &format!(
            r#"{{"capacities": [{most}, {most}], "jobs": [[[{most}, {most}]]], "positive_grading": [{most}, {most}]}}"#
        ),
        "positive_grading gives jobs[0][0] a total that passes the 64-bit range",
    );
}

#[test]
fn unknown_fields_are_compared_a_bounded_number_of_times() {
    use std::cell::Cell;
    use std::hash::Hasher;
    thread_local!(static COMPARED: Cell<usize> = const { Cell::new(0) });
    #[derive(Clone, Debug)]
    struct Counted(u32);
    impl PartialEq for Counted {
        fn eq(&self, other: &Self) -> bool {
            COMPARED.set(COMPARED.get() + 1);
            self.0 == other.0
        }
    }
    impl Eq for Counted {}
    impl Hash for Counted {
        fn hash<H: Hasher>(&self, state: &mut H) {
            self.0.hash(state);
        }
    }
    let items: Vec<Counted> = (0..100_000).map(|i| Counted(i % 60_000)).collect();
    let kept = distinct(items);
    let order: Vec<u32> = kept.iter().map(|item| item.0).collect();
    assert_eq!(order, (0..60_000).collect::<Vec<_>>());
    assert!(COMPARED.get() < 200_000, "{}", COMPARED.get());
    // A document full of them still names the first ones and counts the rest.
    let fields: Vec<String> = (0..20_000).map(|i| format!("\"f{i}\": 1")).collect();
    let report = select(format!("{{{}}}", fields.join(",")).as_bytes(), true).unwrap_err();
    assert_eq!((report.diagnostics.len(), report.omitted), (5, 19_997));
}

#[test]
fn whole_numbers_are_recognized_in_every_form() {
    for (text, expected) in [
        ("3.0", Some(Some(3))),
        ("-0", Some(Some(0))),
        ("0e999", Some(Some(0))),
        ("1e3", Some(Some(1000))),
        ("-1.50E+1", Some(Some(-15))),
        ("1200e-2", Some(Some(12))),
        ("1.5", None),
        ("125e-2", None),
        ("1e-99999999999999999999", None),
        ("1e999", Some(None)),
        ("1e99999999999999999999", Some(None)),
    ] {
        assert_eq!(whole(text), expected, "{text}");
    }
}

/// Whether `text` is JSON or the start of some JSON.
fn viable(text: &str) -> bool {
    serde_json::from_str::<&RawValue>(text).map_or_else(|error| error.is_eof(), |_| true)
}

/// Check the claim of a syntax mistake against the JSON reader alone.
fn check_syntax(text: &str, mistake: &Diagnostic) {
    let headline = mistake.headline();
    let Some(claim) = headline.strip_prefix("the input is not JSON: ") else {
        assert_eq!(headline, "the input is empty", "{text:?}");
        return assert!(text.trim().is_empty());
    };
    let Some(ergodis_report::Place::Span(span)) = &mistake.place else {
        panic!("{text:?}: no place for {claim}");
    };
    let line = text.split_inclusive('\n').take(span.line - 1);
    let line_start = line.map(str::len).sum::<usize>();
    let column = text[line_start..].char_indices().nth(span.column - 1);
    let at = line_start + column.map_or(text.len() - line_start, |(at, _)| at);
    let (before, rest) = text.split_at(at);
    let then = |more: &str| viable(&format!("{before}{more}"));
    let about = format!("{text:?}: {claim} at {at}");
    assert!(viable(before), "{about}");
    let after_mark = rest.get(1..).unwrap_or_default().trim_start();
    if let Some((expected, found)) = claim
        .strip_prefix("expected ")
        .and_then(|claim| claim.split_once(", found `"))
    {
        let found = found.strip_suffix('`').unwrap();
        let next = rest.chars().next().unwrap();
        match found.strip_prefix("U+") {
            Some(code) => assert_eq!(code, format!("{:04X}", next as u32), "{about}"),
            None => assert!(rest.starts_with(found), "{about}"),
        }
        assert!(!then(&next.to_string()) || found.len() > 1, "{about}");
        for one in expected.split(" or ") {
            let sample = match one {
                "a value" => "0",
                "a field name" => "\"a\"",
                "`:` after the field name" => ":",
                mark => mark.trim_matches('`'),
            };
            assert!(then(sample), "{about}: {one}");
        }
    } else if claim == "no value follows this comma" || claim == "no value follows this colon" {
        assert!(after_mark.starts_with([',', ']', '}', ':']), "{about}");
        assert!(then(&format!("{}0", &rest[..1])), "{about}");
    } else if claim == "no field follows this comma" {
        assert!(
            after_mark.starts_with(['[', '{', ',', ']', '}', ':']),
            "{about}"
        );
        assert!(then(",\"a\""), "{about}");
    } else if let Some(closer) = claim.strip_suffix("` is missing") {
        let closer = closer.strip_prefix("a `").unwrap();
        assert!(viable(text) && serde_json::from_str::<&RawValue>(text).is_err());
        let opener = if closer == "]" { "[" } else { "{" };
        assert!(rest.starts_with(opener), "{about}");
        let ends = ["", "0", "\"a\":0", ":0", "e", "ue", "rue", "l"];
        let closes = |end: &&str| viable(&format!("{text}{end}{closer}"));
        assert!(ends.iter().any(closes), "{about}");
    } else if claim.starts_with("this text has no closing `\"`") {
        let line = rest.split(['\n', '\r']).next().unwrap();
        assert!(rest.starts_with('"') && then(line), "{about}");
        assert!(
            then(&format!("{line}\"")) || line.ends_with('\\'),
            "{about}"
        );
        assert_eq!(
            claim.ends_with("line ends"),
            line.len() < rest.len(),
            "{about}"
        );
    } else if let Some((name, end)) = claim
        .strip_prefix("the field name `")
        .and_then(|claim| claim.split_once('`'))
    {
        assert_eq!(end, " needs double quotes");
        let after = rest.strip_prefix(name).expect(&about).trim_start();
        assert!(
            after.trim_start_matches('"').trim_start().starts_with(':'),
            "{about}"
        );
        assert!(then(&format!("\"{name}\":")), "{about}");
    } else if claim.ends_with("is not a JSON value") || claim.ends_with("is not a JSON number") {
        let word = claim.split('`').nth(1).unwrap();
        assert!(
            serde_json::from_str::<&RawValue>(word).is_err() && then("0"),
            "{about}"
        );
        let end = rest.strip_prefix(word).expect(&about).chars().next();
        assert!(
            !end.is_some_and(|c| c.is_alphanumeric() || "+-._".contains(c)),
            "{about}"
        );
        if let Some(help) = &mistake.help {
            assert!(then(help.text.split('`').nth(1).unwrap()), "{about}");
        }
    } else if claim == "a comment is not allowed" {
        let starts = ["//", "/*", "# ", "##", "#!"];
        assert!(
            starts.iter().any(|start| rest.starts_with(start)),
            "{about}"
        );
    } else if claim.ends_with("` follows the end of the document") {
        assert!(serde_json::from_str::<&RawValue>(before).is_ok(), "{about}");
    } else if claim.starts_with("text needs plain double quotes") {
        assert!(rest[1..].contains('\''), "{about}");
    } else if let Some(code) = claim.split_once(" inside text must be written `") {
        assert!(
            !then(&rest[..1]) && then(code.1.trim_end_matches('`')),
            "{about}"
        );
    } else if claim.ends_with("is not a JSON escape") {
        assert!(
            !then(&rest[..rest.char_indices().nth(2).unwrap().0]),
            "{about}"
        );
    } else {
        assert_eq!(claim, "`\\u` needs four hexadecimal digits", "{about}");
    }
}

fn run(selection: bool, document: &str) -> Option<Report> {
    match selection {
        true => select(document.as_bytes(), false).err(),
        false => assign(document.as_bytes(), false, ScheduleLimits::UNLIMITED).err(),
    }
}

/// Check the claim of a mistake in a document against its parsed value.
fn check_document(selection: bool, text: &str, mistake: &Diagnostic) {
    use ergodis_report::Place;
    let document: serde_json::Value = serde_json::from_str(text).unwrap();
    let path = |place: &Place| match place {
        Place::Path { path } => path.iter().fold(String::new(), |pointer, key| match key {
            Key::Name(name) => format!("{pointer}/{name}"),
            Key::Index(index) => format!("{pointer}/{index}"),
        }),
        Place::Span(_) => panic!("{text}"),
    };
    let pointer = path(mistake.place.as_ref().unwrap());
    let found = document.pointer(&pointer).unwrap();
    let length = |value: &serde_json::Value| value.as_array().map_or(1, Vec::len);
    let headline = mistake.headline();
    let about = format!("{text}\n{headline}");
    let numbers: Vec<i128> = headline
        .split(|c: char| !c.is_ascii_digit() && c != '-')
        .filter_map(|word| word.parse().ok())
        .collect();
    let says = |words: &str| assert!(headline.contains(words), "{about}");
    let values = |option: &serde_json::Value| {
        length(option.get("value").or_else(|| option.get("score")).unwrap())
    };
    let known = [
        "capacities",
        "jobs",
        "families",
        "positive_grading",
        "budget",
        "groups",
        "cost",
        "load",
        "value",
        "score",
    ];
    let help = mistake.help.as_ref().map_or("", |help| &help.text);
    let quoted = |text: &str| text.split('"').nth(1).unwrap_or_default().to_owned();
    match mistake.code {
        "not-an-integer" => {
            assert!(!found.is_i64() && !found.is_u64(), "{about}");
            if headline.contains("without an exponent") {
                assert_eq!(found.as_f64().unwrap().fract(), 0.0, "{about}");
            } else if found.as_f64().is_some_and(|number| number.fract() == 0.0) {
                assert!(!headline.contains(['e', 'E']) || !found.to_string().contains('e'));
            }
            if let Some(number) = help.strip_prefix("write ") {
                let number: i64 = number.parse().unwrap();
                assert_eq!(found.as_f64(), Some(number as f64), "{about}");
                let mut repaired = document.clone();
                *repaired.pointer_mut(&pointer).unwrap() = number.into();
                let again = run(selection, &repaired.to_string());
                let same = |other: &Diagnostic| other.place == mistake.place;
                assert!(
                    !again.is_some_and(|report| report.diagnostics.iter().any(same)),
                    "{about}"
                );
            }
        }
        "number-range" => {
            let [.., wrong, low, high] = numbers[..] else {
                panic!("{about}")
            };
            assert!(!(low..=high).contains(&wrong), "{about}");
            assert!(text.contains(&wrong.to_string()), "{about}");
        }
        "not-a-list" => assert!(!found.is_array(), "{about}"),
        "pair-shape" | "not-an-object" => assert!(!found.is_object(), "{about}"),
        "load-count" | "weight-count" => {
            let capacities = length(&document["capacities"]);
            assert_ne!(length(found), capacities, "{about}");
            says(&format!(" has {} ", length(found)));
            says(&format!(" {capacities} capacit"));
        }
        "no-values" => assert_eq!(values(found), 0, "{about}"),
        "no-budget" => assert_eq!(length(found), 0, "{about}"),
        "value-count" => {
            let first = document.pointer(&path(&mistake.related[0].place)).unwrap();
            assert_ne!(values(found), values(first), "{about}");
            says(&format!(" has {} values", values(found)).replace(" 1 values", " 1 value"));
            assert!(
                headline.ends_with(&format!(" has {}", values(first))),
                "{about}"
            );
        }
        "unknown-field" => {
            let message = mistake.message.replace("{{", "{").replace("}}", "}");
            let name = quoted(message.split("unknown field ").nth(1).unwrap());
            let fields = found.as_object().unwrap();
            assert!(
                fields
                    .keys()
                    .any(|key| key.starts_with(&name) || key.contains('\\')),
                "{about}"
            );
            if help.starts_with("did you mean") {
                let near = quoted(help);
                assert!(
                    known.contains(&&*near) && !fields.contains_key(&near),
                    "{about}"
                );
                let written = serde_json::to_string(&name).unwrap();
                let repaired = text.replacen(&written, &format!("\"{near}\""), 1);
                let again = run(selection, &repaired);
                let same = |other: &Diagnostic| {
                    other.place == mistake.place && other.message == mistake.message
                };
                assert!(
                    !again.is_some_and(|report| report.diagnostics.iter().any(same)),
                    "{about}"
                );
            }
        }
        "missing-field" => {
            assert!(
                found
                    .get(quoted(
                        headline
                            .replacen(&pointer, "", 1)
                            .split(" has no ")
                            .nth(1)
                            .unwrap()
                    ))
                    .is_none(),
                "{about}"
            );
        }
        "duplicate-field" => {
            let name = quoted(headline.split(" has ").nth(1).unwrap());
            assert!(text.contains(&format!("\"{name}\"")), "{about}");
        }
        code => assert!(matches!(code, "grading" | "not-text"), "{about}: {code}"),
    }
}

#[test]
fn what_is_said_about_a_damaged_document_is_so() {
    let pieces: Vec<char> = "[]{},:\"'#/\\0123456789-+.eEtrufalsn x\n\t\u{a0}é"
        .chars()
        .collect();
    let (mut syntax, mut meaning) = (0, 0);
    for seed in 0..60_000u64 {
        let mut writer = Writer {
            random: Choices(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)),
            rarity: 1 << 40,
        };
        let selection = seed % 2 == 0;
        let mut text = match selection {
            true => writer.selection(),
            false => writer.assignment(),
        };
        if seed % 3 == 0 {
            text = text.replace(", ", ",\n ");
        }
        // One edit: remove, insert, replace, repeat or swap.
        let mut letters: Vec<char> = text.chars().collect();
        let at = writer.random.below(letters.len() - 1);
        let piece = pieces[writer.random.below(pieces.len())];
        match writer.random.below(5) {
            0 => drop(letters.remove(at)),
            1 => letters.insert(at, piece),
            2 => letters[at] = piece,
            3 => letters.insert(at, letters[at]),
            _ => letters.swap(at, at + 1),
        }
        let text: String = letters.into_iter().collect();
        let Some(report) = run(selection, &text) else {
            continue;
        };
        for mistake in &report.diagnostics {
            if mistake.code == "not-json" {
                syntax += 1;
                check_syntax(&text, mistake);
            } else if mistake.kind != Kind::Limit {
                meaning += 1;
                check_document(selection, &text, mistake);
            }
        }
    }
    assert!(syntax > 20_000 && meaning > 3_000, "{syntax} {meaning}");
}
