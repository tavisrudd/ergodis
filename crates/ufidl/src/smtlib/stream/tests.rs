use super::*;
use crate::smtlib::SmtOptions;

/// The responses and the error of `script` given to a stream in parts of
/// `size` bytes, or whole as a file is when `size` is 0, with the text the
/// stream held at the error.
fn streamed(script: &[u8], size: usize) -> (Vec<String>, Option<(SmtError, Vec<u8>)>) {
    let mut session = SmtSession::new(SmtOptions::default());
    let mut stream = session.stream();
    let mut lines = Vec::new();
    let mut print = |line: &str| {
        lines.push(line.to_owned());
        true
    };
    let (parts, last) = match size {
        0 => (&[][..], script.to_vec()),
        _ => (script, Vec::new()),
    };
    for part in parts.chunks(size.max(1)) {
        match stream.give(part, &mut print, &mut |_| {}) {
            Ok(SmtFlow::More) => {}
            Ok(SmtFlow::Exited | SmtFlow::Stopped) => return (lines, None),
            Err(e) => return (lines, Some((e, stream.text().to_vec()))),
        }
    }
    match stream.end(last, &mut print, &mut |_| {}) {
        Ok(_) => (lines, None),
        Err(e) => (lines, Some((e, stream.text().to_vec()))),
    }
}

/// The error report as the command prints it, with marked places, from
/// `text` up to the error's excerpt end.
fn shown(error: &SmtError, text: &[u8]) -> String {
    let text = String::from_utf8_lossy(error.excerpt(text));
    error.report.text(Some(&text), false)
}

const SCRIPTS: &[&str] = &[
    "(declare-const x Int)\n(assert (> x 3))\n(check-sat)\n(get-model)\n(push 1)\n\
     (assert (< x 2))\n(check-sat)\n(pop 1)\n",
    "; a comment with ( and |\n(declare-fun |f g| (Int) Int)\n\
     (assert (= (|f g| 1) 2)) (check-sat) (assert (= (|f g| 1) 3)) (check-sat)",
    "(set-info :source \"a \"\"quoted\"\" ( string\")\n(declare-const p Bool)\n\
     (assert p)(check-sat)(assert (not p))(check-sat)",
    "(declare-const x Int)\n(check-sat)\n(declare-const x Int)\n",
    "(declare-const a Int)\n(define-fun f ((v Int)) Int (+ v a))\n(check-sat)\n\
     (assert (= (f true) 1))\n",
    "(declare-const x Int)\n(check-sat)\n(assert (> x 1)\n",
    "(declare-const x Int)\n(check-sat)\n(assert (> x #z1))\n(check-sat)\n",
    "(check-sat)\n)\n(check-sat)\n",
    "(check-sat)\n(exit)\n(check-sat) ) (",
    "(check-sat) stray (check-sat)",
    "(declare-fun x () Int)(check-sat)(get-value (y))(check-sat)",
    "(check-sat)|q|(check-sat)",
    "(check-sat)\"str\"(check-sat)",
    "(check-sat)#x1f(check-sat)",
    "(check-sat)(assert (> 1 #z))(check-sat)",
    "(check-sat) ) (check-sat)",
    "(declare-const x Int) (assert (= (mod x 2) 1)) (declare-const r Int)",
];

#[test]
fn every_split_of_a_script_gives_its_answers_and_errors() {
    for script in SCRIPTS {
        let whole = streamed(script.as_bytes(), 0);
        for size in [1, 2, 3, 7, 16, script.len()] {
            let parts = streamed(script.as_bytes(), size);
            assert_eq!(parts.0, whole.0, "{script:?} in parts of {size}");
            // The places count from the start of the text, and the excerpt
            // ends with the command that stopped, so each run shows its
            // error from the text it held.
            let error = |run: &(Vec<String>, Option<(SmtError, Vec<u8>)>)| {
                run.1.as_ref().map(|(e, text)| {
                    let shown = shown(e, text);
                    (e.reason.clone(), e.offset, shown, e.report.output.clone())
                })
            };
            assert_eq!(
                error(&parts),
                error(&whole),
                "{script:?} in parts of {size}"
            );
        }
    }
}

/// A script prints the same error whatever ends its lines, also when a pipe
/// delivers the two characters of one line end apart.
#[test]
fn every_kind_of_line_end_prints_the_same_error() {
    let shown = |(_, error): (_, Option<(SmtError, Vec<u8>)>)| {
        let (error, text) = error?;
        Some(shown(&error, &text))
    };
    let mut errors = 0;
    let guessed = "(check-sat)\n(assert (> x 1)\n(check-sat)";
    for script in SCRIPTS.iter().chain([&guessed]) {
        let expected = shown(streamed(script.as_bytes(), 0));
        errors += usize::from(expected.is_some());
        for end in ["\r\n", "\r"] {
            let script = script.replace('\n', end);
            for size in [0, 1, 2, 3] {
                let found = shown(streamed(script.as_bytes(), size));
                assert_eq!(found, expected, "{script:?} in parts of {size}");
            }
        }
    }
    assert!(errors > 10, "{errors}");
}

#[test]
fn a_whole_script_answers_as_run_script_does() {
    for script in SCRIPTS {
        let (lines, error) = streamed(script.as_bytes(), 0);
        let mut session = SmtSession::new(SmtOptions::default());
        match session.run_script(script) {
            Ok(out) => assert!(error.is_none() && lines == out, "{script:?}"),
            // A reading mistake stops `run_script` before any command runs.
            // `exit` ends a stream before the text after it is read.
            Err(_) if script.contains("(exit)") => assert!(error.is_none(), "{script:?}"),
            Err(e) if matches!(e.reason, Refusal::Read(_)) => {
                let (streamed, text) = error.expect("the stream stops too");
                assert_eq!(streamed.reason, e.reason, "{script:?}");
                assert_eq!(streamed.offset, e.offset, "{script:?}");
                assert_eq!(
                    streamed.report.diagnostics, e.report.diagnostics,
                    "{script:?}"
                );
                assert_eq!(shown(&streamed, &text), shown(&e, script.as_bytes()));
            }
            Err(e) => {
                let (streamed, text) = error.expect("the stream stops too");
                assert_eq!(
                    e.report.output,
                    lines.iter().map(|l| format!("{l}\n")).collect::<String>()
                );
                assert_eq!(streamed.offset, e.offset, "{script:?}");
                assert_eq!(
                    shown(&streamed, &text),
                    shown(&e, script.as_bytes()),
                    "{script:?}"
                );
            }
        }
    }
}

#[test]
fn a_command_answers_when_its_bracket_closes() {
    let mut session = SmtSession::new(SmtOptions::default());
    let mut stream = session.stream();
    let lines = std::cell::RefCell::new(Vec::new());
    let mut print = |line: &str| {
        lines.borrow_mut().push(line.to_owned());
        true
    };
    // Each part, and the answers printed once it has arrived.
    let parts: [(&[u8], &[&str]); 5] = [
        (b"(declare-const p Bool) (assert p) (check-sa", &[]),
        (b"t)", &["sat"]),
        (b" (assert (not p)) (check-sat", &["sat"]),
        (b")", &["sat", "unsat"]),
        (b" (check-sat) (get-model", &["sat", "unsat", "unsat"]),
    ];
    for (part, answers) in parts {
        let flow = stream.give(part, &mut print, &mut |_| {});
        assert_eq!(flow.ok(), Some(SmtFlow::More));
        assert_eq!(*lines.borrow(), answers);
    }
}

#[test]
fn exit_ends_the_script_before_the_rest_is_read() {
    let (lines, error) = streamed(b"(check-sat)(exit)) (#", 4);
    assert_eq!(lines, ["sat"]);
    assert!(error.is_none());
}

#[test]
fn text_that_is_not_utf8_stops_where_it_starts() {
    let script = b"(check-sat)\n(assert (= 1 \xff))\n(check-sat)\n";
    let at = script.iter().position(|&b| b == 0xff);
    for size in [1, 5, script.len()] {
        let (lines, error) = streamed(script, size);
        assert_eq!(lines, ["sat"], "parts of {size}");
        let (error, _) = error.expect("the byte stops the script");
        assert_eq!(error.reason, Refusal::NotUtf8);
        assert_eq!(error.offset, at.map(|at| at as u32));
        assert_eq!(error.report.output, "sat\n");
    }
}

/// A doubling chain of definitions whose expansion needs more frames than
/// the base allowance, used before a long tail of declarations.
fn doubling_chain(levels: usize, tail: usize) -> String {
    let mut script = String::from("(declare-fun y () Int) (define-fun f0 ((x Int)) Int (+ x 1))");
    for i in 1..=levels {
        let prev = i - 1;
        script += &format!(" (define-fun f{i} ((x Int)) Int (f{prev} (f{prev} x)))");
    }
    script += &format!(" (assert (> (f{levels} y) 0)) (check-sat)");
    for i in 0..tail {
        script += &format!("\n(declare-fun z{i} () Int)");
    }
    script
}

#[test]
fn a_whole_text_has_the_whole_scripts_expansion_allowance() {
    // The tail's nodes pay for the chain when the whole text is given at
    // once, as a file is; sent in parts, the chain has only the allowance of
    // the text before it.
    let script = doubling_chain(19, 30_000);
    let (lines, error) = streamed(script.as_bytes(), 0);
    assert!(error.is_none(), "{:?}", error.map(|e| e.0.report));
    assert_eq!(lines, ["sat"]);
    let mut session = SmtSession::new(SmtOptions::default());
    assert_eq!(session.run_script(&script).ok(), Some(lines));
    let (lines, error) = streamed(script.as_bytes(), 4096);
    assert!(lines.is_empty());
    let reason = error.map(|e| e.0.reason);
    assert_eq!(reason, Some(Refusal::ExpansionCapacity));
}

#[test]
fn a_timeout_while_waiting_keeps_the_answers() {
    let mut session = SmtSession::new(SmtOptions::default());
    let mut stream = session.stream();
    let flow = stream.give(b"(check-sat)", &mut |_| true, &mut |_| {});
    assert_eq!(flow.ok(), Some(SmtFlow::More));
    let error = stream.time_out();
    assert_eq!(error.reason, Refusal::Deadline);
    assert_eq!(error.report.output, "sat\n");
    assert_eq!(
        stream.give(b"(check-sat)", &mut |_| true, &mut |_| {}).ok(),
        Some(SmtFlow::Exited)
    );
}

#[test]
fn a_quoted_command_is_quoted_with_its_delimiters() {
    for (script, line) in [
        ("(check-sat)\n|q|(check-sat)", "2 | |q|\n  | ^^^"),
        ("(check-sat)\n\"str\"(check-sat)", "2 | \"str\"\n  | ^^^^^"),
    ] {
        for size in [0, 1] {
            let (_, error) = streamed(script.as_bytes(), size);
            let (error, text) = error.expect("the command is refused");
            assert!(shown(&error, &text).contains(line), "{script:?} {size}");
        }
    }
}

#[test]
fn print_stops_the_script_after_the_command_that_printed() {
    let mut session = SmtSession::new(SmtOptions::default());
    let mut stream = session.stream();
    let mut checks = 0;
    let script = b"(check-sat)(check-sat)(check-sat)".to_vec();
    let flow = stream.end(script, &mut |_| false, &mut |_| checks += 1);
    assert_eq!(flow.ok(), Some(SmtFlow::Stopped));
    assert_eq!(checks, 1);
    let more = stream.give(b"(check-sat)", &mut |_| true, &mut |_| {});
    assert_eq!(more.ok(), Some(SmtFlow::Exited));
}

#[test]
fn text_that_comes_past_the_deadline_gets_the_answer_unknown() {
    let mut session = SmtSession::new(SmtOptions::default());
    let mut stream = session.stream();
    let mut lines = Vec::new();
    let mut print = |line: &str| {
        lines.push(line.to_owned());
        true
    };
    let flow = stream.give(b"(check-sat)", &mut print, &mut |_| {});
    assert_eq!(flow.ok(), Some(SmtFlow::More));
    // The time ends between two parts.
    stream.session.options.limits.deadline = Some(std::time::Instant::now());
    for part in [
        "(get-model)",
        "(declare-const x Int)",
        "(assert (> x y))(check-sat)",
    ] {
        let flow = stream.give(part.as_bytes(), &mut print, &mut |_| {});
        assert_eq!(flow.ok(), Some(SmtFlow::More), "{part}");
    }
    assert_eq!(lines, ["sat", "(model\n\n)", "unknown"]);
}
