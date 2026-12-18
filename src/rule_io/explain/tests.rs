use super::super::{least_costs, reachable, text::rules};
use super::*;
use serde_json::{json, Value};
use std::cell::Cell;

thread_local! {
    pub(super) static STEPS: Cell<usize> = const { Cell::new(0) };
}

struct Choices(u64);

impl Choices {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) as usize % bound
    }
    fn pick_static(&mut self, items: &[&'static str]) -> &'static str {
        items[self.below(items.len())]
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

const PARTS: [&str; 44] = [
    "p(x)",
    "e(x, y)",
    "e(y, 7)",
    "f()",
    "p",
    "x",
    "not",
    "_",
    "3x",
    "é",
    "7",
    "007",
    "4294967296",
    "3.5",
    "(",
    ")",
    "(",
    ")",
    ",",
    ",",
    ".",
    ".",
    ":-",
    ":-",
    ":-",
    "\"a\"",
    "\"",
    "'b'",
    "'",
    "%",
    "#",
    "//",
    "/",
    "-",
    "<",
    "!=",
    "\\+",
    "!",
    "|",
    ";",
    " ",
    "\n",
    "[",
    "p(x) :- e(x).",
];

/// A refused text has a mistake, which is not a fault of this module, and an
/// accepted one has none.
fn agrees(text: &str) -> bool {
    let mut accepted = false;
    for integers in [false, true] {
        match rules(text, integers, &[]) {
            Ok(_) => {
                accepted = true;
                assert!(mistakes(text, integers, &[]).is_empty(), "{text}");
            }
            Err(report) => {
                assert!(!report.is_empty(), "{text}");
                assert_ne!(report.kind(), Kind::Fault, "{text}");
            }
        }
    }
    accepted
}

#[test]
fn a_mistake_is_found_exactly_where_the_parser_refuses() {
    let mut random = Choices(1);
    let (mut accepted, mut refused) = (0, 0);
    let mut count = |text: &str| match agrees(text) {
        true => accepted += 1,
        false => refused += 1,
    };
    let good =
        "path(x, y) :- edge(x, y).\npath(x, z) :- path(x, y), edge(y, z).\nf() :- path(x, 7).";
    for _ in 0..2500 {
        let length = random.below(12);
        count(&(0..length).map(|_| random.pick(&PARTS)).collect::<String>());
        // A good text with one or two small changes.
        let mut text = good.to_owned();
        for _ in 0..1 + random.below(2) {
            let at = text.floor_char_boundary(random.below(text.len()));
            let next = text[at..].chars().next().unwrap().len_utf8();
            let end = at + [0, next][random.below(2)];
            let part = ["", random.pick(&PARTS)][random.below(2)];
            text.replace_range(at..end, part);
        }
        count(&text);
    }
    assert!(accepted > 300 && refused > 3000, "{accepted} {refused}");
}

/// A rule with one mistake, the rule as it was meant, and the code.
const PLANTED: [(&str, &str, &str); 29] = [
    ("e(a, b).", "", "fact-in-rules"),
    ("e(\"a\", \"St. Ives\").", "", "fact-in-rules"),
    ("% a note. p(x)", "", "unexpected-character"),
    ("p(x) :- .", "p(x) :- g(x).", "rule-shape"),
    ("p(x) :- g(x),.", "p(x) :- g(x).", "rule-shape"),
    ("p(x) g(x).", "p(x) :- g(x).", "rule-shape"),
    (
        "p(x) :- g(x) and h(x).",
        "p(x) :- g(x), h(x).",
        "rule-shape",
    ),
    ("p(x) :- e(x y).", "p(x) :- e(x, y).", "rule-shape"),
    ("p(x) :- e(x,).", "p(x) :- e(x, y).", "rule-shape"),
    ("p(x) :- e(x, f(y)).", "p(x) :- e(x, y).", "rule-shape"),
    ("p(x) :- e(x, _).", "p(x) :- e(x, y).", "rule-shape"),
    ("p(x) :- g.", "p(x) :- g(x).", "rule-shape"),
    ("p(x) :- g(x) :- h(x).", "p(x) :- g(x), h(x).", "rule-shape"),
    (
        "p(x) :- e(x. y).",
        "p(x) :- e(x, y).",
        "unexpected-character",
    ),
    (
        "p(x) :- g(x), not h(x).",
        "p(x) :- g(x), h(x).",
        "unsupported-negation",
    ),
    (
        "p(x) :- g(x), !h(x).",
        "p(x) :- g(x), h(x).",
        "unsupported-negation",
    ),
    (
        "p(x) :- e(x, n), n > 3.5.",
        "p(x) :- e(x, n).",
        "unsupported-comparison",
    ),
    (
        "p(x) :- e(x, x+1).",
        "p(x) :- e(x, y).",
        "unsupported-expression",
    ),
    (
        "p(x) :- e(\"St. Ives\", x).",
        "p(x) :- e(y, x).",
        "unsupported-constant",
    ),
    (
        "p(x) :- e(x, 4294967296).",
        "p(x) :- e(x, 6).",
        "number-range",
    ),
    ("p(x) :- e(x, -1).", "p(x) :- e(x, 1).", "number-range"),
    ("p(z) :- g(x).", "p(x) :- g(x).", "unbound-variable"),
    ("p(x) :- g(x), g(x), g(x).", "p(x) :- g(x).", "rule-length"),
    ("p(x) :- j(x, x).", "p(x) :- j(x).", "argument-count"),
    ("p(x) :- k(x, x).", "p(x) :- k(x).", "argument-count"),
    ("p(x) :- e(x, y)", "p(x) :- e(x, y).", "missing-period"),
    (
        "p(x) :- e(x, -1.5).",
        "p(x) :- e(x, 1).",
        "unsupported-literal",
    ),
    (
        "p(x :- e(x, y)).",
        "p(x) :- e(x, y).",
        "unexpected-character",
    ),
    (", p(x) :- g(x).", "p(x) :- g(x).", "rule-shape"),
];
/// These use each relation with its right number of arguments.
const SOUND: &str = "p(x) :- g(x), h(x).\np(x) :- j(x), k(x).\np(x) :- e(x, y).\n";

#[test]
fn fixing_the_first_mistake_leaves_all_others() {
    let mut random = Choices(2);
    for _ in 0..300 {
        let mut planted: Vec<(&str, &str, &str)> = Vec::new();
        for _ in 0..1 + random.below(7) {
            let next = PLANTED[random.below(PLANTED.len())];
            // One report covers all comments, and all uses of one relation.
            let once = ["argument-count"].contains(&next.2) || next.0.starts_with('%');
            if !once || !planted.contains(&next) {
                planted.push(next);
            }
        }
        // A rule without its period is noticed when another rule follows.
        for fixed in 0..=planted.len() {
            let mut text = SOUND.to_owned();
            let mut expected = Vec::new();
            for (at, &(wrong, right, code)) in planted.iter().enumerate() {
                if at >= fixed {
                    expected.push((code, text.len()..text.len() + wrong.len()));
                }
                text += if at < fixed { right } else { wrong };
                text += "\np(x) :- g(x).\n";
            }
            let found = mistakes(&text, true, &[]);
            let codes: Vec<_> = found.iter().map(|found| found.diagnostic.code).collect();
            let wanted: Vec<_> = expected.iter().map(|(code, _)| *code).collect();
            assert_eq!(codes, wanted, "{text}");
            for (found, (_, rule)) in found.iter().zip(&expected) {
                let inside = rule.start <= found.range.start && found.range.end <= rule.end;
                assert!(inside, "{text}");
            }
            if fixed == planted.len() {
                rules(&text, true, &[]).unwrap();
                break;
            }
            let shown = report(&text, true, &[]);
            assert_eq!(shown.diagnostics.len(), expected.len().min(5));
            assert_eq!(shown.omitted as usize, expected.len().saturating_sub(5));
        }
    }
}

#[test]
fn reading_stops_at_a_bracket_or_quote_without_its_other_half() {
    for (wrong, code, marked) in [
        ("p(x) :- e(x.", "unclosed-bracket", 10),
        ("p(x :- e(x).", "unclosed-bracket", 2),
        ("p(x)) :- e(x).", "extra-bracket", 5),
        ("p(x) :- e(\"a, x).", "unclosed-string", 11),
    ] {
        let text = format!("p(z) :- g(x).\n{wrong}\nq(z) :- g(x).");
        let report = report(&text, true, &[]);
        let found = report.diagnostics.iter();
        let codes: Vec<_> = found.map(|diagnostic| diagnostic.code).collect();
        assert_eq!(codes, ["unbound-variable", code]);
        let place = report.diagnostics[1].place.clone().unwrap();
        let expected = Span::new("rules", &text, 13 + marked..14 + marked);
        assert_eq!(place, expected.into(), "{wrong}");
    }
}

#[test]
fn a_limit_is_reported_only_without_other_mistakes() {
    let long = "p(x) :- e(x, x, x, x).";
    let both = report(&format!("{long} p(z) :- g(x)."), true, &[]);
    assert_eq!(both.diagnostics.len(), 1);
    assert_eq!(both.diagnostics[0].code, "unbound-variable");
    let alone = report(&format!("{long} {long}"), true, &[]);
    assert_eq!(alone.diagnostics.len(), 1);
    assert_eq!(alone.diagnostics[0].code, "arguments");
    assert_eq!(alone.value, Some(LimitValue::Count(3)));
}

/// The rules between backquotes in the help of the only mistake.
fn advised(text: &str) -> Option<Vec<String>> {
    let found = mistakes(text, true, &[]);
    assert_eq!(found.len(), 1, "{text}");
    let help = found[0].diagnostic.help.as_ref()?;
    assert!(help.certain);
    let rules = help.text.split('`').skip(1).step_by(2);
    Some(
        rules
            .filter(|part| part.contains(":-"))
            .map(str::to_owned)
            .collect(),
    )
}

/// The relation `name` that both functions give for `rules`. Facts have the
/// costs given here, and `reachable` gets them without.
fn both(rules: &str, facts: &[(&str, Vec<(Value, u32)>)], name: &str) -> [Value; 2] {
    let with = |row: fn(&(Value, u32)) -> Value| {
        let facts = facts.iter().map(|(name, rows)| {
            let rows: Vec<Value> = rows.iter().map(row).collect();
            ((*name).to_owned(), Value::from(rows))
        });
        json!({"rules": rules, "facts": Value::Object(facts.collect())}).to_string()
    };
    let plain = reachable(with(|(tuple, _)| tuple.clone()).as_bytes(), false).unwrap();
    let priced = with(|(tuple, cost)| json!({"tuple": tuple, "cost": cost}));
    let priced = least_costs(priced.as_bytes(), false).unwrap();
    [plain, priced].map(|answer| {
        let answer = serde_json::to_value(answer).unwrap();
        answer["relations"][name].clone()
    })
}

/// A quoted label is compared with an integer one, which a rule can name.
#[test]
fn the_rule_advised_for_a_quoted_label_means_the_same() {
    let mut random = Choices(3);
    for rule in [
        "near(y) :- road(\"home\", y).",
        "near(y) :- road(y, \"home\").",
        "near(\"home\") :- road(x, y).",
        "near(y) :- link(\"home\", y, \"home\").",
        "near(\"home\") :- road(x, \"home\").",
    ] {
        let [advised] = &advised(rule).unwrap()[..] else {
            panic!("{rule}");
        };
        for _ in 0..8 {
            let mut label = || [7, 8, 9][random.below(3)];
            let road = (0..4).map(|cost| (json!([label(), label()]), cost + 2));
            let road: Vec<_> = road.collect();
            let link = (0..9).map(|cost| (json!([label(), label(), label()]), cost + 2));
            let link: Vec<_> = link.collect();
            let used = match rule.contains("link") {
                true => ("link", link),
                false => ("road", road),
            };
            let named = both(
                &rule.replace("\"home\"", "7"),
                std::slice::from_ref(&used),
                "near",
            );
            let start = ("start", vec![(json!([7]), 0)]);
            assert_eq!(both(advised, &[used, start], "near"), named, "{advised}");
        }
    }
    // A second condition leaves no room, and `start` could be the user's own.
    assert_eq!(advised("p(y) :- e(\"a\", y), f(\"a\")."), None);
    assert_eq!(advised("start(y) :- e(\"a\", y)."), None);
    assert_eq!(advised("p(y) :- e(\"a\", \"b\", y)."), None);
}

#[test]
fn the_two_rules_advised_for_three_conditions_mean_the_same() {
    // The sums over three conditions, worked out here by trying all labels.
    let mut random = Choices(4);
    for (rule, head, body) in [
        (
            "p(x, w) :- e(x, y), e(y, z), e(z, w).",
            [0, 3],
            [[0, 1], [1, 2], [2, 3]],
        ),
        (
            "p(x, y) :- e(x, y), e(y, x), e(x, x).",
            [0, 1],
            [[0, 1], [1, 0], [0, 0]],
        ),
        (
            "p(x, x) :- e(x, y), e(x, z), e(z, z).",
            [0, 0],
            [[0, 1], [0, 2], [2, 2]],
        ),
    ] {
        let advised = advised(rule).unwrap();
        assert_eq!(advised.len(), 2);
        for _ in 0..20 {
            let mut costs = [[None; 3]; 3];
            for _ in 0..6 {
                costs[random.below(3)][random.below(3)] = Some(random.below(9) as u32);
            }
            let mut least = [[None; 3]; 3];
            for choice in 0..81_usize {
                let label = [choice % 3, choice / 3 % 3, choice / 9 % 3, choice / 27];
                let costs = body.map(|[from, to]| costs[label[from]][label[to]]);
                if let [Some(a), Some(b), Some(c)] = costs {
                    let held: &mut Option<u32> = &mut least[label[head[0]]][label[head[1]]];
                    *held = Some(held.unwrap_or(u32::MAX).min(a + b + c));
                }
            }
            let rows = |table: [[Option<u32>; 3]; 3]| -> Vec<(Value, u32)> {
                let all =
                    (0..9).filter_map(|at| Some((json!([at / 3, at % 3]), table[at / 3][at % 3]?)));
                all.collect()
            };
            let plain: Vec<_> = rows(least).into_iter().map(|(tuple, _)| tuple).collect();
            let priced = rows(least).into_iter();
            let priced: Vec<_> = priced
                .map(|(tuple, cost)| json!({"tuple": tuple, "cost": cost}))
                .collect();
            let found = both(&advised.concat(), &[("e", rows(costs))], "p");
            assert_eq!(found, [json!(plain), json!(priced)], "{rule}");
        }
    }
}

#[test]
fn the_work_grows_with_the_length_of_the_text() {
    let long = 6_000;
    for text in [
        "p(z) :- e(\"a\", -1, x+1). % note\n".repeat(long),
        "p(x) :- e(x) ".repeat(long),
        "(".repeat(long),
        format!("p(x) :- e({}).", "x . ".repeat(long)),
        format!("p(x) :- e({}", "x . ".repeat(long)),
        format!("p(x) :- e({}).", "f(".repeat(long) + &")".repeat(long)),
        format!("p(x) :- {}.", "e(x), ".repeat(long)),
        format!("p({0}) :- e({1}).", "a, ".repeat(long), "b, ".repeat(long)),
        "\"a\" ".repeat(long),
        "p(x) :- n > 3, ".repeat(long),
    ] {
        STEPS.set(0);
        assert!(!report(&text, true, &[]).is_empty());
        let (steps, most) = (STEPS.get(), 3 * text.len());
        assert!(steps <= most, "{steps} steps for {}", &text[..20]);
    }
}

/// The places and codes of all mistakes.
fn found(text: &str) -> Vec<(&'static str, &str)> {
    let found = mistakes(text, true, &[]).into_iter();
    found
        .map(|mistake| (mistake.diagnostic.code, &text[mistake.range]))
        .collect()
}

#[test]
fn each_sign_of_a_comment_is_the_same_mistake() {
    let rule = "p(x) :- e(x).";
    for comment in ["% it's", "# it's", "// it's", "-- it's", "/* it's\n \" */"] {
        let code = "unexpected-character";
        assert_eq!(found(&format!("{comment}\n{rule}")), [(code, comment)]);
        assert_eq!(
            found(&format!("{rule} {comment}\n{rule}")),
            [(code, comment)]
        );
        // At the start of a line also inside brackets.
        let open = format!("p(x :- e(x).\n{comment}\n");
        let expected = [("unclosed-bracket", "("), (code, comment)];
        assert_eq!(found(&open), expected);
    }
    // After a value the sign could be meant as arithmetic.
    let text = "p(n) :- e(n), n % 2 = 0.";
    assert_eq!(found(text), [("unsupported-comparison", "n % 2 = 0")]);
}

#[test]
fn a_quote_ends_on_its_line() {
    let text = "p(x) :- e(\"a, x).\nq(x) :- e(\"b\", x).";
    assert_eq!(found(text), [("unclosed-string", "\"")]);
}

#[test]
fn no_variable_is_guessed_when_two_are_missing() {
    let guess = |text| mistakes(text, true, &[])[0].diagnostic.help.is_some();
    assert!(guess("p(z) :- e(x, x), g(y)."));
    assert!(!guess("p(z, w) :- e(x, x), g(y)."));
}

#[test]
fn advice_takes_no_name_in_use() {
    let long = "p(x, w) :- e(x, y), e(y, z), e(z, w).";
    let helps = |text: &str, given: &[&str]| -> Vec<Option<String>> {
        let found = mistakes(text, true, given).into_iter();
        found
            .map(|m| m.diagnostic.help.map(|help| help.text))
            .collect()
    };
    let starts = |help: &Option<String>, rule: &str| help.as_ref().unwrap().contains(rule);
    let used = helps(&format!("q(x) :- e(x, x). {long}"), &["e"]);
    assert!(starts(&used[0], "`r(x, z) :-"));
    assert!(starts(&helps(long, &["e", "q", "r"])[0], "`s(x, z) :-"));
    assert_eq!(helps(long, &["q", "r", "s", "t"]), [None]);
    let five = helps(&long.repeat(5), &["e"]);
    assert!(starts(&five[3], "`t(x, z) :-") && five[4].is_none());
    let quoted = "p(y) :- e(\"a\", y).";
    assert_eq!(helps(quoted, &["start"]), [None]);
    let two = helps(&format!("{quoted} p(y) :- e(\"b\", y)."), &["e"]);
    assert!(two[0].is_some() && two[1].is_none());
}

#[test]
fn a_label_that_cannot_be_shown_or_replaced_gets_no_rule() {
    let long = "a".repeat(80);
    for label in [
        "\"a  b\"",
        "\"a\tb\"",
        "\"a\u{a0}b\"",
        "\"a\"y",
        "y \"a\"",
        &format!("\"{long}\""),
    ] {
        let found = mistakes(&format!("p(x) :- e(x, {label})."), true, &[]);
        assert_eq!(found[0].diagnostic.help, None, "{label}");
    }
    assert!(advised("p(x) :- e(x, 'a b').").is_some());
}

type Costs = BTreeMap<Vec<String>, u32>;
/// A relation and its arguments: a variable, or a label in quotes.
type Written = (&'static str, Vec<&'static str>);

/// The least costs by trying every fact for every condition, with any number
/// of conditions and with quoted labels.
fn solved(rules: &[Vec<Written>], mut facts: BTreeMap<String, Costs>) -> BTreeMap<String, Costs> {
    loop {
        let before = facts.clone();
        for rule in rules {
            let mut partial = vec![(BTreeMap::<&str, String>::new(), 0)];
            for (name, arguments) in &rule[1..] {
                let mut longer = Vec::new();
                for ((known, cost), (tuple, more)) in partial
                    .iter()
                    .flat_map(|held| before[*name].iter().map(move |fact| (held, fact)))
                {
                    let mut known = known.clone();
                    let fits = arguments
                        .iter()
                        .zip(tuple)
                        .all(|(argument, label)| match argument.starts_with('"') {
                            true => argument.trim_matches('"') == label,
                            false => known.entry(argument).or_insert(label.clone()) == label,
                        });
                    if fits {
                        longer.push((known, cost + more));
                    }
                }
                partial = longer;
            }
            for (known, cost) in partial {
                let (name, arguments) = &rule[0];
                let label = |argument: &&str| match argument.strip_prefix('"') {
                    Some(label) => label.trim_end_matches('"').to_owned(),
                    None => known[argument].clone(),
                };
                let tuple = arguments.iter().map(label).collect();
                let held = facts.get_mut(*name).unwrap().entry(tuple);
                let held = held.or_insert(cost);
                *held = cost.min(*held);
            }
        }
        if facts == before {
            return facts;
        }
    }
}

#[test]
fn following_every_help_at_once_keeps_the_answers() {
    let mut random = Choices(5);
    let mut followed = 0;
    let labels = ["a", "b", "c"];
    for _ in 0..120 {
        let rules: Vec<Vec<Written>> = (0..1 + random.below(4))
            .map(|_| {
                let head = random.pick_static(&["p", "r", "q"]);
                let relation =
                    |random: &mut Choices| random.pick_static(&["e", "f", "p", "r", "q"]);
                match random.below(3) {
                    0 => vec![
                        (head, vec!["y", "y"]),
                        (
                            relation(&mut random),
                            vec![random.pick_static(&["\"a\"", "\"b\""]), "y"],
                        ),
                    ],
                    _ => vec![
                        (head, vec!["x", "w"]),
                        (relation(&mut random), vec!["x", "y"]),
                        (relation(&mut random), vec!["y", "z"]),
                        (relation(&mut random), vec!["z", "w"]),
                    ],
                }
            })
            .collect();
        let write = |rule: &Vec<Written>| {
            let atoms = rule
                .iter()
                .map(|(name, arguments)| format!("{name}({})", arguments.join(", ")));
            let atoms: Vec<String> = atoms.collect();
            format!("{} :- {}.", atoms[0], atoms[1..].join(", "))
        };
        // A last rule uses every relation's facts; it has nothing wrong.
        let uses = ["e", "f", "p", "r", "q"].map(|name| format!("all(x) :- {name}(x, x)."));
        let mut text: Vec<String> = rules.iter().map(write).collect();
        text.extend(uses);
        let found = mistakes(&text.join("\n"), true, &["e", "f", "p", "r", "q"]);
        assert_eq!(found.len(), rules.len());
        let mut facts = BTreeMap::<String, Costs>::new();
        for name in ["e", "f", "p", "r", "q"] {
            let mut rows = Costs::new();
            for _ in 0..random.below(4) {
                let tuple = [
                    random.pick(&labels).to_owned(),
                    random.pick(&labels).to_owned(),
                ];
                rows.insert(tuple.to_vec(), random.below(9) as u32);
            }
            facts.insert(name.to_owned(), rows);
        }
        // Rules without help are left out of both sides.
        let (mut kept, mut given) = (Vec::new(), facts.clone());
        for (at, mistake) in found.into_iter().enumerate() {
            text[at].clear();
            let Some(help) = mistake.diagnostic.help else {
                continue;
            };
            followed += 1;
            kept.push(rules[at].clone());
            let parts = help.text.split('`').skip(1).step_by(2);
            text[at] = parts.filter(|part| part.contains(":-")).collect();
            if let Some((label, _)) = help
                .text
                .strip_prefix("make \"")
                .and_then(|text| text.split_once('"'))
            {
                let only = Costs::from([(vec![label.to_owned()], 0)]);
                assert!(given.insert("start".to_owned(), only).is_none());
            }
        }
        let expected = solved(&kept, facts);
        for priced in [false, true] {
            let rows = |costs: &Costs| -> Vec<Value> {
                let row = |(tuple, cost): (&Vec<String>, &u32)| match priced {
                    true => json!({"tuple": tuple, "cost": cost}),
                    false => json!(tuple),
                };
                costs.iter().map(row).collect()
            };
            let facts = given
                .iter()
                .map(|(name, costs)| (name.clone(), rows(costs).into()));
            let facts = Value::Object(facts.collect());
            let document = json!({"rules": text.join("\n"), "facts": facts}).to_string();
            let solve = if priced { least_costs } else { reachable };
            let answer = serde_json::to_value(solve(document.as_bytes(), false).unwrap()).unwrap();
            for (name, costs) in &expected {
                assert_eq!(answer["relations"][name], json!(rows(costs)), "{document}");
            }
        }
    }
    assert!(followed > 150, "{followed}");
}
