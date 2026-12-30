use super::*;

/// The span of the `nth` occurrence of `part` in `text`, counted from 0.
fn span(source: &'static str, text: &str, part: &str, nth: usize) -> Span {
    let start = text.match_indices(part).nth(nth).unwrap().0;
    Span::new(source, text, start..start + part.len())
}

fn path(keys: &[&str]) -> Vec<Key> {
    let key = |key: &&str| key.parse().map_or_else(|_| Key::from(*key), Key::Index);
    keys.iter().map(key).collect()
}

const MISSPELT: &str = "(declare-const count Int)\n(assert (> cuont 1))";

fn misspelt() -> Report {
    Diagnostic::new(Kind::Input, "unknown-symbol", "`cuont` is not declared")
        .at(span("script", MISSPELT, "cuont", 0))
        .label("no constant or function has this name")
        .found("cuont")
        .related(span("script", MISSPELT, "count", 0), "a similar name")
        .guess("did you mean `count`?")
        .replacement("count")
        .into()
}

#[test]
fn a_script_mistake_prints_both_places_and_the_guess() {
    let mut report = misspelt();
    report.diagnostics[0].found = None;
    assert_eq!(
        report.text(Some(MISSPELT), false),
        "\
error[unknown-symbol]: `cuont` is not declared
  --> script, line 2, column 12
  |
1 | (declare-const count Int)
  |                ----- a similar name
2 | (assert (> cuont 1))
  |            ^^^^^ no constant or function has this name
  = guess: did you mean `count`?"
    );
    assert_eq!(
        report.to_string(),
        "error[unknown-symbol]: `cuont` is not declared\n  \
         --> script, line 2, column 12\n  = guess: did you mean `count`?"
    );
}

#[test]
fn a_report_serializes_in_field_order() {
    let json = serde_json::to_string(&misspelt().document(None)).unwrap();
    assert_eq!(
        json,
        concat!(
            r#"{"kind":"input","diagnostics":[{"code":"unknown-symbol","#,
            r#""message":"`cuont` is not declared","#,
            r#""place":{"source":"script","line":2,"column":12,"end_line":2,"end_column":17},"#,
            r#""label":"no constant or function has this name","#,
            r#""found":"cuont","expected":null,"#,
            r#""related":[{"place":{"source":"script","line":1,"column":16,"end_line":1,"end_column":21},"#,
            r#""message":"a similar name"}],"#,
            r#""help":{"text":"did you mean `count`?","certain":false,"replacement":"count"}}],"#,
            r#""omitted":0,"value":null,"output":""}"#,
        )
    );
    let report = misspelt();
    let document = serde_json::to_value(report.document(Some(MISSPELT))).unwrap();
    let text = document["diagnostics"][0]["text"].as_str().unwrap();
    assert_eq!(text, report.text(Some(MISSPELT), false));
}

#[test]
fn skipped_lines_and_two_marks_on_one_line_print_as_specified() {
    let script = "(declare-const x Int)\n(declare-const b Bool)\n(assert (and x b))";
    let report = Report::from(
        Diagnostic::new(
            Kind::Input,
            "type-mismatch",
            "`and` needs Bool, but `x` is Int",
        )
        .at(span("script", script, "x", 1))
        .related(span("script", script, "x", 0), "declared here")
        .label("this is Int"),
    );
    assert_eq!(
        report.text(Some(script), false),
        "\
error[type-mismatch]: `and` needs Bool, but `x` is Int
  --> script, line 3, column 14
  |
1 | (declare-const x Int)
  |                - declared here
 ...
3 | (assert (and x b))
  |              ^ this is Int"
    );
    let script = format!("{}(assert (= x b))", "; comment\n".repeat(9));
    let report = Report::from(
        Diagnostic::new(Kind::Input, "type-mismatch", "different types")
            .at(span("script", &script, "b", 0))
            .related(span("script", &script, "x", 0), "this is Int")
            .help("compare values of one type"),
    );
    assert_eq!(
        report.text(Some(&script), false),
        "\
error[type-mismatch]: different types
   --> script, line 10, column 14
   |
10 | (assert (= x b))
   |            - this is Int
   |              ^
   = help: compare values of one type"
    );
}

#[test]
fn a_position_prints_without_its_line() {
    let text = "((((";
    let report = Report::from(
        Diagnostic::new(Kind::Limit, "nesting", "brackets are nested too deep").at(Span::new(
            "script",
            text,
            3..3,
        )),
    );
    assert_eq!(
        report.text(Some(text), false),
        "error[nesting]: brackets are nested too deep\n  --> script, line 1, column 4"
    );
}

#[test]
fn a_path_fills_its_markers_and_the_message_stays_a_template() {
    let diagnostic = Diagnostic::new(
        Kind::Input,
        "value-count",
        "{0} has 2 values, but {1} has 1 {{not {0}}}",
    )
    .at(path(&["groups", "1", "0"]))
    .related(path(&["groups", "a \"b\"", "0"]), "the first option");
    assert_eq!(
        diagnostic.headline(),
        "groups[1][0] has 2 values, but groups[\"a \\\"b\\\"\"][0] has 1 {not groups[1][0]}"
    );
    let json = serde_json::to_value(&diagnostic).unwrap();
    assert_eq!(json["place"], serde_json::json!({"path": ["groups", 1, 0]}));
    let plain = Diagnostic::new(Kind::Fault, "x", "a {0} and }} brace");
    assert_eq!(plain.headline(), "a {0} and }} brace");
}

#[test]
fn repeats_merge_and_further_mistakes_are_counted() {
    let mistake = |code, option: usize| {
        Diagnostic::new(Kind::Input, code, "{0} has 1 load")
            .at(vec![Key::from("jobs"), option.into()])
            .unit("option", "options")
    };
    let mut report = Report::default();
    assert_eq!((report.is_empty(), report.kind()), (true, Kind::Fault));
    report.push(mistake("a", 3));
    report.push(mistake("a", 4));
    assert_eq!(
        report.to_string(),
        "error[a]: jobs[3] has 1 load\n  and 1 more option has the same mistake"
    );
    for option in 0..40 {
        report.push(mistake("a", option));
    }
    for code in ["b", "c", "d", "e", "f"] {
        report.push(mistake(code, 0));
    }
    let text = report.to_string();
    assert!(text.contains("\n  and 41 more options have the same mistake\n\nerror[b]"));
    assert!(text.ends_with("error[e]: jobs[0] has 1 load\n\nand 1 more mistake"));
    report.push(mistake("g", 0));
    assert!(report.to_string().ends_with("\n\nand 2 more mistakes"));
    let json = serde_json::to_value(report.document(None)).unwrap();
    let repeats = serde_json::json!({"count": 41, "unit": "option", "units": "options"});
    assert_eq!(json["diagnostics"][0]["repeats"], repeats);
    assert_eq!(json["omitted"], 2);
}

#[test]
fn only_the_same_mistake_in_the_same_kind_of_place_repeats() {
    let mistake = |index: usize| {
        Diagnostic::new(
            Kind::Type,
            "not-an-integer",
            "{0} must be an integer, not 1.5",
        )
        .at(vec![Key::from("x"), index.into()])
    };
    let mut report = Report::default();
    report.push(mistake(0).unit("capacity", "capacities"));
    report.push(mistake(1).unit("load", "loads"));
    report.push(mistake(2).unit("capacity", "capacities").help("write 1"));
    report.push(mistake(3).unit("capacity", "capacities"));
    report.push(mistake(4).unit("capacity", "capacities"));
    assert_eq!(report.diagnostics.len(), 3);
    assert!(report
        .to_string()
        .contains("\n  and 2 more capacities have the same mistake\n"));
}

#[test]
fn hidden_characters_are_escaped_by_category() {
    // Controls, soft hyphen, Arabic letter mark, Mongolian vowel separator,
    // direction marks, line separator, byte order mark, musical and tag marks.
    let hidden =
        "\u{7f}\u{9b}\u{ad}\u{600}\u{61c}\u{6dd}\u{180e}\u{200e}\u{202e}\u{2028}\u{a0}\u{3000}\
                  \u{2066}\u{206f}\u{feff}\u{fff9}\u{110bd}\u{1d173}\u{e0001}\u{e007f}";
    let visible = " ~é\u{301}日本😀\u{900}";
    let json = serde_json::to_string(&format!("{hidden}{visible}\\\"")).unwrap();
    let line = escaped(&json);
    assert!(hidden.chars().all(|c| !line.contains(c)), "{line}");
    assert!(line.contains(visible) && line.contains("\\u061c") && line.contains("\\udb40\\udc01"));
    let back: String = serde_json::from_str(&line).unwrap();
    assert_eq!(back, format!("{hidden}{visible}\\\""));
    let shown = Diagnostic::new(Kind::Input, "x", hidden).headline();
    assert!(
        shown.starts_with("U+007FU+009BU+00ADU+0600U+061C"),
        "{shown}"
    );
    assert!(hidden.chars().all(|c| !shown.contains(c)));
}

#[test]
fn limits_carry_their_value() {
    let json = |value| {
        let diagnostic = Diagnostic::new(Kind::Limit, "timeout", "stopped");
        let report = Report::limit(diagnostic, value);
        serde_json::to_value(report.document(None)).unwrap()["value"].to_string()
    };
    assert_eq!(json(Some(LimitValue::Count(1 << 32))), "4294967296");
    assert_eq!(json(Some(LimitValue::seconds(0.5))), "0.5");
    assert_eq!(json(Some(LimitValue::seconds(2.0))), "2");
    assert_eq!(json(None), "null");
}

#[test]
fn an_option_prints_in_the_front_ends_own_spelling() {
    let report = Report::from(
        Diagnostic::new(Kind::Limit, "max-work", "stopped at {option}, 1")
            .help("raise {option}")
            .option("max_work"),
    );
    assert_eq!(
        report.to_string(),
        "error[max-work]: stopped at max_work, 1\n  = help: raise max_work"
    );
    let json = serde_json::to_value(report.document(None)).unwrap();
    assert_eq!(json["diagnostics"][0]["message"], "stopped at {option}, 1");
    assert_eq!(json["diagnostics"][0]["option"], "max_work");
    let spelled = report.spelled(|option| format!("--{}", option.replace('_', "-")));
    assert_eq!(
        spelled.to_string(),
        "error[max-work]: stopped at --max-work, 1\n  = help: raise --max-work"
    );
}

/// The rule for `text`, as every reader of the JSON form applies it.
fn spell(template: &str, option: &str) -> String {
    let (mut out, mut rest) = (String::new(), template);
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (marker, text) = [("{option}", option), ("{{", "{"), ("}}", "}")]
            .into_iter()
            .find(|(marker, _)| rest.starts_with(marker))
            .unwrap();
        out.push_str(text);
        rest = &rest[marker.len()..];
    }
    out + rest
}

#[test]
fn a_marker_in_the_source_is_never_taken_for_the_option() {
    for name in ["{option}", "{{option}}", "{", "}}{", "{{{option}", "a"] {
        let source = format!("{name} end");
        let diagnostic = Diagnostic::new(Kind::Limit, "a-limit", "{option} is too small")
            .at(Span::new("script", &source, 0..name.len()))
            .label(name)
            .found(name)
            .expected(name)
            .help("raise {option}")
            .option("most");
        let report = Report::from(diagnostic.clone());
        let document = serde_json::to_value(report.document(Some(&source))).unwrap();
        let text = document["diagnostics"][0]["text"].as_str().unwrap();
        let shown = report
            .clone()
            .spelled(|_| "--most".into())
            .text(Some(&source), false);
        assert_eq!(spell(text, "--most"), shown);
        assert!(shown.matches(name).count() >= 4, "{shown}");
        // Without an option there is no marker, and the text is final.
        let report = Report::from(Diagnostic {
            option: None,
            ..diagnostic
        });
        let document = serde_json::to_value(report.document(Some(&source))).unwrap();
        let text = document["diagnostics"][0]["text"].as_str().unwrap();
        assert_eq!(text, report.text(Some(&source), false));
    }
}

#[test]
fn long_lines_are_cut_around_the_marks() {
    let text = format!("{}bad{}", "a".repeat(200), "c".repeat(200));
    let report = Report::from(
        Diagnostic::new(Kind::Input, "x", "m")
            .at(span("script", &text, "bad", 0))
            .label("here"),
    );
    let shown = report.text(Some(&text), false);
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(lines[3].len(), "1 | ".len() + 100 + 6);
    assert!(lines[3].starts_with("1 | ...aaa") && lines[3].ends_with("ccc..."));
    let at = lines[4].find('^').unwrap();
    assert_eq!(&lines[3][at..at + 3], "bad");
    assert_eq!(&lines[4][at..], "^^^ here");
    // One mark longer than the window, and a second one outside it.
    let report = Report::from(
        Diagnostic::new(Kind::Input, "x", "m")
            .at(Span::new("script", &text, 203..403))
            .related(Span::new("script", &text, 0..1), "far away"),
    );
    let shown = report.text(Some(&text), false);
    assert!(shown.ends_with(&"^".repeat(100)), "{shown}");
    assert!(!shown.contains("far away"));
}

#[test]
fn control_characters_print_as_codes_and_tabs_as_spaces() {
    let text = "a\t\u{1b}[31mé\r\nnext";
    let report = Report::from(
        Diagnostic::new(Kind::Input, "x", "bad \u{1b}\n \u{202e}name")
            .at(span("script", text, "é", 0))
            .found("\u{7}"),
    );
    assert_eq!(
        report.text(Some(text), false),
        "\
error[x]: bad U+001BU+000A U+202Ename
  --> script, line 1, column 8
  |
1 | a U+001B[31mé
  |             ^
  = found: U+0007"
    );
    let colored = report.text(Some(text), true);
    assert!(colored.starts_with("\u{1b}[1;31merror[x]\u{1b}[0m\u{1b}[1m: bad"));
}

#[test]
fn marks_reach_the_end_of_text_and_of_a_many_line_span() {
    let text = "(assert\n  x)";
    let shown = |range: Range<usize>| {
        let diagnostic =
            Diagnostic::new(Kind::Input, "x", "m").at(Span::new("script", text, range));
        Report::from(diagnostic).text(Some(text), false)
    };
    assert!(shown(0..12).ends_with("1 | (assert\n  | ^^^^^^^"));
    assert!(shown(10..99).ends_with("2 |   x)\n  |   ^^"));
}

/// The report of a mistake at `x` in `text`.
fn at_x(source: &'static str, text: &str) -> Report {
    let place = span(source, text, "x", 0);
    Diagnostic::new(Kind::Input, "c", "m").at(place).into()
}

#[test]
fn a_line_of_a_script_ends_at_a_line_feed_a_carriage_return_or_both() {
    for end in ["\n", "\r\n", "\r"] {
        let text = "(a)\n\n(b\n  é x)\n(c)".replace('\n', end);
        let shown = at_x("script", &text).text(Some(&text), false);
        let expected = "error[c]: m\n  --> script, line 4, column 5\n  |\n4 |   é x)\n  |     ^";
        assert_eq!(shown, expected, "{text:?}");
    }
    // Each line of a text that mixes them.
    let text = "a\r\rb\r\n\rc\n\rd\n\r\ne\r";
    let line = |part| span("script", text, part, 0).line;
    assert_eq!(["a", "b", "c", "d", "e"].map(line), [1, 3, 5, 7, 9]);
    // A place between the two characters of one line end is on the line before.
    let span = Span::new("script", "a\r\nb", 2..4);
    assert_eq!((span.line, span.column), (1, 3));
    assert_eq!((span.end_line, span.end_column), (2, 2));
}

/// Only a line feed ends a line of a JSON document or of rules, as before.
#[test]
fn a_carriage_return_alone_ends_no_line_of_another_text() {
    for source in ["input", "rules"] {
        let text = "1,\r2,\r\n3,\r x";
        let report = at_x(source, text);
        let json = serde_json::to_string(&report.document(Some(text))).unwrap();
        let place = format!(
            r#""place":{{"source":"{source}","line":2,"column":5,"end_line":2,"end_column":6}}"#
        );
        assert!(json.contains(&place), "{json}");
        assert!(json.contains(r"2 | 3,U+000D x\n"), "{json}");
    }
}

#[test]
fn a_name_is_offered_only_when_clearly_nearest() {
    assert_eq!(nearest("cuont", ["count", "x"]), Some("count"));
    assert_eq!(nearest("gpuu", ["gpu", "cpu"]), Some("gpu"));
    assert_eq!(nearest("gpuu", ["gpus", "gpu"]), None);
    assert_eq!(nearest("gpuu", ["gpu", "gpu"]), Some("gpu"));
    assert_eq!(
        nearest("scheduel", ["select", "schedule"]),
        Some("schedule")
    );
    assert_eq!(nearest("y", ["x"]), None);
    assert_eq!(nearest("road", ["load", "roads", "road"]), Some("road"));
    assert_eq!(nearest(&"a".repeat(65), [&*"a".repeat(64)]), None);
    let many: Vec<String> = (0..1_000_000).map(|i| format!("{i:06}")).collect();
    let names = || many.iter().map(String::as_str);
    assert_eq!(nearest("cuont1", names()), None);
    assert_eq!(nearest("cuont", names().chain(["count"])), None);
    let long = many.iter().map(|_| "a name of another length");
    assert_eq!(nearest("cuont", long.chain(["count"])), Some("count"));
    assert_eq!(shorten("ééé"), "ééé");
    assert_eq!(shorten(&"é".repeat(61)), format!("{}...", "é".repeat(60)));
}

#[test]
fn marks_align_under_wide_and_combining_characters() {
    let text = "(= \"日本\" e\u{301}tat)\t(bad)";
    let report = Report::from(
        Diagnostic::new(Kind::Input, "x", "m")
            .at(span("script", text, "bad", 0))
            .related(span("script", text, "日本", 0), "wide"),
    );
    // Columns: four before 日, two for each of 日 and 本, none for the accent.
    let rows: Vec<String> = report
        .text(Some(text), false)
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(rows[3], "1 | (= \"日本\" e\u{301}tat) (bad)");
    assert_eq!(rows[4], format!("  | {}---- wide", " ".repeat(4)));
    assert_eq!(rows[5], format!("  | {}^^^", " ".repeat(17)));
}

#[test]
fn no_text_from_the_input_reaches_the_terminal_as_a_control_sequence() {
    let hostile = "\u{1b}]0;x\u{7}\u{9b}2J\r\u{85}\u{202e}\u{feff}";
    let text = format!("ok {hostile} end");
    let placed = |place: Place| {
        let diagnostic = Diagnostic::new(Kind::Input, "x", format!("{{0}} {hostile}"))
            .at(place)
            .label(hostile)
            .found(hostile)
            .expected(hostile)
            .related(Span::new("script", &text, 0..2), hostile)
            .guess(hostile);
        Report::from(diagnostic).text(Some(&text), false)
    };
    let keys = vec![Key::from("jobs"), Key::from(hostile)];
    for shown in [
        placed(Span::new("script", &text, 3..9).into()),
        placed(keys.into()),
    ] {
        assert!(shown.contains("U+001B]0;xU+0007U+009B2JU+000DU+0085U+202EU+FEFF"));
        let bad = |c: char| (c.is_control() && c != '\n') || matches!(c, '\u{202e}' | '\u{feff}');
        assert!(!shown.contains(bad), "{shown:?}");
    }
}

#[test]
fn invisible_characters_in_a_name_are_shown_as_codes() {
    let path = vec![
        Key::from("jobs"),
        Key::from("cost\t"),
        Key::from("a\u{a0}b"),
    ];
    let diagnostic = Diagnostic::new(Kind::Input, "x", "{0} has a field \"cost\t\"").at(path);
    assert_eq!(
        diagnostic.headline(),
        r#"jobs["costU+0009"]["aU+00A0b"] has a field "costU+0009""#
    );
}

#[test]
fn a_name_that_looks_like_a_marker_is_not_filled_again() {
    let diagnostic = Diagnostic::new(Kind::Input, "x", "{0} and {1}")
        .at(vec![Key::from("jobs"), Key::from("{1}")])
        .related(vec![Key::from("groups"), Key::from("{0.kind}")], "");
    assert_eq!(
        diagnostic.headline(),
        r#"jobs["{1}"] and groups["{0.kind}"]"#
    );
}

#[test]
fn a_huge_line_shows_only_its_window() {
    let text = format!(
        "{}bad{}",
        "(a) ".repeat(2_000_000),
        " (b)".repeat(1_000_000)
    );
    let report: Report = Diagnostic::new(Kind::Input, "x", "m")
        .at(span("script", &text, "bad", 0))
        .into();
    let shown = report.text(Some(&text), false);
    assert!(shown.len() < 400);
    let at = shown.lines().nth(3).unwrap().find("bad").unwrap();
    assert_eq!(shown.lines().nth(4).unwrap().find("^^^"), Some(at));
}
