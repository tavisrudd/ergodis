use super::*;
use ergodis_report::Report;

/// The message after its common start, the place, and any help or guess.
fn first(text: &str) -> (String, usize, usize, String) {
    let found = mistake(text).unwrap_or_else(|| panic!("no mistake in {text:?}"));
    let help = found.help.as_ref().map_or("", |help| &help.text).to_owned();
    let place = serde_json::to_value(&found).unwrap()["place"].clone();
    let at = |key: &str| place[key].as_u64().unwrap() as usize;
    let message = found.headline().replace("the input is not JSON: ", "");
    (message, at("line"), at("column"), help)
}

#[test]
fn each_syntax_mistake_has_its_own_sentence_and_place() {
    for (text, message, line, column, help) in [
        (
            "\u{feff}{}",
            "it starts with a byte order mark",
            1,
            1,
            "save the file as UTF-8 without a byte order mark",
        ),
        (
            "tru",
            "`tru` is not a JSON value",
            1,
            1,
            "did you mean `true`?",
        ),
        (
            "[True]",
            "`True` is not a JSON value",
            1,
            2,
            "JSON writes `true`",
        ),
        (
            "[None]",
            "`None` is not a JSON value",
            1,
            2,
            "JSON writes `null`",
        ),
        ("[NaN]", "`NaN` is not a JSON value", 1, 2, ""),
        ("[Infinity]", "`Infinity` is not a JSON value", 1, 2, ""),
        ("[-Infinity]", "`-Infinity` is not a JSON value", 1, 2, ""),
        ("[abc]", "`abc` is not a JSON value", 1, 2, ""),
        ("[01]", "`01` is not a JSON number", 1, 2, ""),
        ("[+1]", "`+1` is not a JSON number", 1, 2, ""),
        ("[.5]", "`.5` is not a JSON number", 1, 2, ""),
        ("[1.]", "`1.` is not a JSON number", 1, 2, ""),
        ("[1_000]", "`1_000` is not a JSON number", 1, 2, ""),
        ("[0x10]", "`0x10` is not a JSON number", 1, 2, ""),
        ("[1 2]", "expected `,` or `]`, found `2`", 1, 4, ""),
        ("[1,\n 2,\n]", "no value follows this comma", 2, 3, ""),
        ("[1,,2]", "no value follows this comma", 1, 3, ""),
        ("[,1]", "expected a value or `]`, found `,`", 1, 2, ""),
        ("{\"a\": 1,}", "no field follows this comma", 1, 8, ""),
        ("{\"a\":}", "no value follows this colon", 1, 5, ""),
        (
            "{\"a\" 1}",
            "expected `:` after the field name, found `1`",
            1,
            6,
            "",
        ),
        ("{a: 1}", "the field name `a` needs double quotes", 1, 2, ""),
        ("{1: 1}", "the field name `1` needs double quotes", 1, 2, ""),
        (
            "{'a': 1}",
            "text needs plain double quotes, not `'`",
            1,
            2,
            "",
        ),
        (
            "[\u{201c}a\u{201d}]",
            "text needs plain double quotes, not `\u{201c}`",
            1,
            2,
            "",
        ),
        ("{} // end", "a comment is not allowed", 1, 4, ""),
        ("{ /* x */ }", "a comment is not allowed", 1, 3, ""),
        ("# x\n{}", "a comment is not allowed", 1, 1, ""),
        ("[1]]", "`]` follows the end of the document", 1, 4, ""),
        ("{} {}", "`{` follows the end of the document", 1, 4, ""),
        ("]", "expected a value, found `]`", 1, 1, ""),
        ("[1}", "expected `,` or `]`, found `}`", 1, 3, ""),
        (
            "[\u{a0}1]",
            "expected a value or `]`, found `U+00A0`",
            1,
            2,
            "",
        ),
        (
            "[\u{1}]",
            "expected a value or `]`, found `U+0001`",
            1,
            2,
            "",
        ),
        ("[%]", "expected a value or `]`, found `%`", 1, 2, ""),
        (
            "{\"a\n\": 1}",
            "this text has no closing `\"` before its line ends",
            1,
            2,
            "",
        ),
        ("[\"a", "this text has no closing `\"`", 1, 2, ""),
        ("[\"a\\", "this text has no closing `\"`", 1, 2, ""),
        (
            "[\"a\tb\"]",
            "U+0009 inside text must be written `\\u0009`",
            1,
            4,
            "",
        ),
        ("[\"\\x\"]", "`\\x` is not a JSON escape", 1, 3, ""),
        (
            "[\"\\u12g4\"]",
            "`\\u` needs four hexadecimal digits",
            1,
            3,
            "",
        ),
        ("[[1], {\"a\": [2", "a `]` is missing", 1, 13, ""),
        ("{\"a\": [2]", "a `}` is missing", 1, 1, ""),
    ] {
        let expected = (message.to_owned(), line, column, help.to_owned());
        assert_eq!(first(text), expected, "{text:?}");
    }
    for (text, message, column) in [
        (
            "{\"a\": 5, 4], \"b\": []}",
            "expected a field name, found `4`",
            10,
        ),
        ("{5, 4}", "expected a field name or `}`, found `5`", 2),
        ("{\"a\": 1, ...}", "expected a field name, found `...`", 10),
        ("{true}", "expected a field name or `}`, found `true`", 2),
        ("{a\": 1}", "the field name `a` needs double quotes", 2),
        ("[...]", "`...` is not a JSON value", 2),
        ("[#5]", "expected a value or `]`, found `#`", 2),
        ("[1, #5]", "expected a value, found `#`", 5),
        ("[1 #5]", "expected `,` or `]`, found `#`", 4),
        ("[1 # five\n]", "a comment is not allowed", 4),
        ("[',5]", "expected a value or `]`, found `'`", 2),
    ] {
        let expected = (message.to_owned(), 1, column, String::new());
        assert_eq!(first(text), expected, "{text:?}");
    }
    let empty = mistake(" \n").unwrap();
    assert_eq!(empty.headline(), "the input is empty");
}

#[test]
fn a_mistake_is_found_exactly_where_the_json_reader_refuses() {
    let pieces = [
        "[", "]", "{", "}", ",", ":", "\"a\"", "\"", "1", "-1.5e3", "01", "true", "tru", " ", "\n",
        "'", "\\", "\\u00e9", "\\ud800", "/", "//", "#", "null", "é", "\t", "\u{feff}", "{\"a\":",
        "[1,", "},", "1e999", "-", ".",
    ];
    let mut state = 1u64;
    let mut random = |bound: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % bound
    };
    let (mut right, mut wrong) = (0, 0);
    for _ in 0..200_000 {
        let length = 1 + random(7);
        let text: String = (0..length).map(|_| pieces[random(pieces.len())]).collect();
        let read = serde_json::from_str::<&RawValue>(&text).is_ok();
        let found = mistake(&text);
        assert_eq!(found.is_none(), read, "{text:?} {found:?}");
        match found {
            None => right += 1,
            Some(found) => {
                wrong += 1;
                // Rendering any place must work.
                Report::from(found).text(Some(&text), false);
            }
        }
    }
    assert!(right > 1_000 && wrong > 1_000, "{right} {wrong}");
}
