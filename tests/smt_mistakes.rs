//! The mistakes that `ergodis smt` finds in one run, exactly as
//! `fixtures/smt_mistakes.txt` lists them. The fixture was written by hand from
//! the rules in `docs/smt.md`, and never from the command's output.
use crate::cli::run_with_input;
use std::process::{Command, Stdio};

/// The title, the script and the report of each entry.
fn entries() -> Vec<(&'static str, &'static str, &'static str)> {
    let fixture = include_str!("fixtures/smt_mistakes.txt");
    let entries = fixture.split("=== ").skip(1).map(|entry| {
        let (title, rest) = entry.split_once('\n').unwrap();
        let (script, report) = rest.split_once("--- report\n").unwrap();
        (title, script, report)
    });
    entries.collect()
}

#[test]
fn a_script_given_whole_reports_every_mistake_and_a_pipe_the_first() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("script.smt2");
    let entries = entries();
    assert_eq!(entries.len(), 27);
    for (title, script, report) in entries {
        std::fs::write(&path, script).unwrap();
        let answers = match title.contains("(standard output: sat)") {
            true => "sat\n",
            false => "",
        };
        let whole = (Some(1), answers.to_owned(), report.to_owned());
        let named = run_with_input(&["smt", path.to_str().unwrap()], "");
        assert_eq!(named, whole, "{title}");
        let redirected = Command::new(env!("CARGO_BIN_EXE_ergodis"))
            .arg("smt")
            .stdin(Stdio::from(std::fs::File::open(&path).unwrap()))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(redirected.stderr).unwrap(), report);
        // The text that `--dense-out` reads whole is not an answer in parts.
        let dense = ["smt", "--dense-out", directory.path().to_str().unwrap()];
        assert_eq!(run_with_input(&dense, script), whole, "{title}");
        let first = report.split("\n\n").next().unwrap().trim_end();
        let piped = (Some(1), answers.to_owned(), format!("{first}\n"));
        assert_eq!(run_with_input(&["smt"], script), piped, "{title}");

        let json = ["smt", "--format", "json", "--error-format", "json"];
        let (code, _, errors) = run_with_input(&json, script);
        assert_eq!(code, Some(1), "{title}");
        let errors: serde_json::Value = serde_json::from_str(&errors).unwrap();
        let shown = errors["diagnostics"].as_array().unwrap();
        if title.starts_with("3 ") {
            // The brackets of the whole script are read first.
            assert_eq!(shown.len(), 1);
            assert_eq!(shown[0]["code"], "unclosed-bracket");
            continue;
        }
        let mut texts: Vec<_> = shown.iter().map(|m| m["text"].as_str().unwrap()).collect();
        let more = match errors["omitted"].as_u64().unwrap() {
            0 => String::new(),
            count => format!("and {count} more mistakes"),
        };
        texts.extend((!more.is_empty()).then_some(&*more));
        assert_eq!(texts.join("\n\n"), report.trim_end(), "{title}");
    }
}
