use super::super::lower::Carry;
use super::super::symbols::Templates;
use super::super::{Refusal, SmtError, SmtOptions, SmtSession};
use super::*;
use crate::contract::{Atom, Formula, RefinementVc, TermDef, UfidlError};
use ergodis_report::Place;

mod bodies;

/// How the label of an application starts whose function is the cause.
const IN_A_BODY: &str = "in the body of `";

thread_local! {
    /// The tokens quoted and the names walked over to quote them.
    pub(super) static STEPS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

pub(super) fn step(count: u32) {
    STEPS.set(STEPS.get() + count);
}

pub(super) fn refuse(script: &str) -> SmtError {
    SmtSession::default().run_script(script).expect_err(script)
}

/// The text a report marks in a script of one line.
pub(super) fn marked<'a>(script: &'a str, error: &SmtError) -> &'a str {
    let Some(Place::Span(span)) = &error.report.diagnostics[0].place else {
        panic!("{script}: no place in {error}");
    };
    assert_eq!((span.line, span.end_line), (1, 1), "{script}");
    let byte = |column: usize| {
        let mut starts = script.char_indices().map(|(at, _)| at);
        starts.nth(column - 1).unwrap_or(script.len())
    };
    &script[byte(span.column)..byte(span.end_column)]
}

/// `error` with only its mistake `index`, as when a one-line script has no
/// other.
pub(super) fn alone(error: &SmtError, index: usize) -> SmtError {
    let mut alone = error.clone();
    alone.report.diagnostics = vec![error.report.diagnostics[index].clone()];
    alone.report.omitted = 0;
    if index > 0 {
        let Some(Place::Span(span)) = &alone.report.diagnostics[0].place else {
            panic!("no place in {error}");
        };
        alone.offset = Some(span.column as u32 - 1);
    }
    alone
}

/// Compare what the report of a one-line script says with the script itself.
/// Its words must stand between spaces.
fn what_it_says_is_so(script: &str, error: &SmtError) {
    let report = &error.report;
    let [diagnostic] = &report.diagnostics[..] else {
        panic!("{script}: {report}");
    };
    let message = &diagnostic.message;
    assert_ne!(diagnostic.kind, Kind::Fault, "{script}: {report}");
    assert!(message.chars().count() < 100, "{message}");
    for internal in ["@k", "@w", "@b", "Refusal", "sort "] {
        assert!(!message.contains(internal), "{script}: {message}");
    }
    let text = report.text(Some(script), false);
    assert!(text.starts_with(&format!("error[{}]: {message}", diagnostic.code)));
    let part = marked(script, error);
    let label = diagnostic.label.as_deref().unwrap_or_default();
    if label.starts_with(IN_A_BODY) {
        // Only `m` has parameters, and it uses no defined function.
        assert_eq!(label, "in the body of `m`, which this uses", "{script}");
        assert!(part.starts_with("( m "), "{script}: {text}");
        return;
    }
    let bare = |name: &str| name.replace('|', "");
    let named = || {
        let quoted = message.split('`').nth(1).unwrap();
        assert_eq!(bare(quoted), bare(part), "{script}: {text}");
    };
    match diagnostic.code {
        "extra-bracket" => assert_eq!(part, ")"),
        "unclosed-bracket" => assert_eq!(part, "("),
        "unknown-symbol" => {
            named();
            let before = script[..error.offset.unwrap() as usize].trim_end_matches(['|', ' ']);
            let first = before.ends_with('(');
            let role = message.contains("is not the name of a");
            assert!(!role || message.contains("function or operator") == first);
            let help = diagnostic.help.as_ref().map_or("", |help| &help.text);
            assert!(first || !help.contains("(declare-fun "), "{script}: {text}");
        }
        "negative-number" => named(),
        "operator-order" | "not-a-function" | "missing-arguments" => {
            if !message.starts_with("an expression") {
                named();
            }
            let before = &script[..error.offset.unwrap() as usize];
            let before = before.trim_end_matches(['|', '"', ' ']);
            let first = diagnostic.code != "missing-arguments";
            assert_eq!(before.ends_with('('), first, "{script}: {text}");
        }
        "unsupported-literal" | "unsupported-operator" | "name-taken" | "reserved-name" => named(),
        "argument-count" => {
            let (mut depth, mut items) = (0, 0);
            for token in part.replace("|p q|", "p").split_whitespace() {
                items += usize::from(depth == 1 && token != ")");
                depth += i32::from(token == "(") - i32::from(token == ")");
            }
            let given = diagnostic.label.as_deref().unwrap();
            assert_eq!(given, arguments(items - 1), "{script}: {text}");
        }
        "nothing-to-pop" => assert!(part.starts_with("( pop"), "{text}"),
        "no-model" | "stale-model" => assert!(part.starts_with("( get-model"), "{text}"),
        "command-shape" | "term-shape" => {
            let formula = ["assert", "define-fun"].iter().any(|command| {
                let start =
                    script[..error.offset.unwrap() as usize].rfind(&format!("( {command} "));
                start.is_some()
            });
            assert!(formula || diagnostic.code == "command-shape", "{text}");
        }
        _ => {}
    }
}

#[test]
fn each_refusal_marks_its_part_and_quotes_names_as_the_script_does() {
    let same_type = "(declare-const a Int) (assert (= a true))";
    for (script, code, part, message) in [
        (
            "(assert |a b|)",
            "unknown-symbol",
            "|a b|",
            "`|a b|` is not declared",
        ),
        (
            "(assert (|a b| 1))",
            "unknown-symbol",
            "|a b|",
            "`|a b|` is not declared",
        ),
        (
            "(assert -5)",
            "negative-number",
            "-5",
            "`-5` is read as a name, not a number",
        ),
        (
            "(assert (|| 1))",
            "unknown-symbol",
            "||",
            "`||` is not an operator",
        ),
        (
            "(declare-const |a b| Int) (declare-const |a b| Int)",
            "name-taken",
            "|a b|",
            "`|a b|` is already declared",
        ),
        (
            "(declare-const let Int)",
            "reserved-name",
            "let",
            "`let` is built in and cannot be declared",
        ),
        (
            "(declare-const x |my sort|)",
            "unknown-type",
            "|my sort|",
            "`|my sort|` is not a declared type",
        ),
        (
            "(declare-sort S 1)",
            "unsupported-type",
            "1",
            "the type `S` is declared with parameters, which are not supported",
        ),
        (
            "(declare-fun |a b| (Int) Bool) (assert (|a b|))",
            "argument-count",
            "(|a b|)",
            "`|a b|` takes 1 argument, but 0 are given",
        ),
        (
            "(declare-fun f (Int Int) Bool) (assert (f 1))",
            "argument-count",
            "(f 1)",
            "`f` takes 2 arguments, but 1 is given",
        ),
        (
            "(assert (distinct 1))",
            "argument-count",
            "(distinct 1)",
            "`distinct` takes at least 2 arguments, but 1 is given",
        ),
        (
            "(declare-const x Int) (assert (and true x))",
            "type-mismatch",
            "x",
            "`and` needs Bool, but `x` is Int",
        ),
        (
            "(assert (ite 1 true true))",
            "type-mismatch",
            "1",
            "the condition of `ite` must be Bool, but `1` is Int",
        ),
        (
            "(assert (ite true true 1))",
            "type-mismatch",
            "1",
            "the two results of `ite` have different types: Bool and Int",
        ),
        (
            same_type,
            "type-mismatch",
            "true",
            "`=` compares values of one type, but `a` is Int and `true` is Bool",
        ),
        (
            "(assert (+ 1 2))",
            "type-mismatch",
            "(+ 1 2)",
            "`assert` needs a Bool, but this is Int",
        ),
        (
            "(define-fun g ((z Int)) Bool (+ z 1))",
            "type-mismatch",
            "(+ z 1)",
            "`g` is declared to return Bool, but its body is Int",
        ),
        (
            "(declare-fun push (Int) Bool) (assert (push true))",
            "argument-type",
            "true",
            "`push` needs Int, but `true` is Bool",
        ),
        (
            "(define-fun |a b| ((v Int)) Int (|a b| v))",
            "recursive-definition",
            "|a b|",
            "`|a b|` is defined in terms of itself",
        ),
        (
            "(reset)",
            "unsupported-command",
            "reset",
            "`reset` is not supported",
        ),
        (
            "(assert \"a\"\"b\")",
            "unsupported-literal",
            "\"a\"\"b\"",
            "`\"a\"\"b\"` is not supported as a value",
        ),
        (
            "foo",
            "command-shape",
            "foo",
            "a command must be in brackets",
        ),
        (
            "((a) b)",
            "command-shape",
            "(a)",
            "a command must start with its name",
        ),
        (
            "(assert)",
            "command-shape",
            "(assert)",
            "`assert` needs a formula",
        ),
        (
            "(define-fun g ((z)) Int 1)",
            "command-shape",
            "(z)",
            "parameter `z` has no type",
        ),
        (
            "(push a)",
            "command-shape",
            "a",
            "`push` takes a number of levels, not `a`",
        ),
        (
            "(define-fun g () Bool ())",
            "term-shape",
            "()",
            "an expression cannot be empty",
        ),
        (
            "(assert ((f) 1))",
            "term-shape",
            "(f)",
            "an expression in brackets must start with an operator or a function",
        ),
        (
            "(assert (let x true))",
            "term-shape",
            "x",
            "the bindings of `let` must be in brackets",
        ),
        (
            "(assert (let ((|a b| true)) (! |a b| :named n)))",
            "label-scope",
            "|a b|",
            "a `:named` expression cannot use `|a b|`, which a `let` around it binds",
        ),
        (
            "(define-fun g ((v Int)) Bool (let ((w 1)) (! (> v w) :named n)))",
            "label-scope",
            "v",
            "a `:named` expression cannot use `v`, a parameter of the function",
        ),
        (
            "(define-fun g ((v Int)) Bool (let ((v 1)) (! (> v 0) :named n)))",
            "label-scope",
            "v",
            "a `:named` expression cannot use `v`, which a `let` around it binds",
        ),
        (
            "(push 1048577)",
            "push-levels",
            "1048577",
            "`push` would open more than 1048576 levels",
        ),
    ] {
        let error = refuse(script);
        let diagnostic = &error.report.diagnostics[0];
        assert_eq!(
            (diagnostic.code, marked(script, &error)),
            (code, part),
            "{script}"
        );
        assert_eq!(diagnostic.message, message, "{script}");
    }
}

/// Mistakes that show only where a defined function is used: the use is marked
/// first, and the part of the body beside it when the script holds it.
#[test]
fn a_mistake_inside_a_defined_function_marks_the_use_and_the_part() {
    let mul = "(declare-const x Int) (define-fun g ((v Int)) Int (* v v))";
    let half = "(declare-const x Int) (define-fun g ((v Int)) Int (div v 2))";
    for (start, code, message, body) in [
        (mul, "nonlinear", "`*` multiplies two unknowns", "(* v v)"),
        (
            half,
            "unsupported-operator",
            "`div` is not supported",
            "div",
        ),
    ] {
        let script = format!("{start} (assert (= (g x) 1))");
        let error = refuse(&script);
        let diagnostic = &error.report.diagnostics[0];
        assert_eq!((diagnostic.code, &*diagnostic.message), (code, message));
        let label = "in the body of `g`, which this uses";
        assert_eq!(diagnostic.label.as_deref(), Some(label));
        assert_eq!(marked(&script, &error), "(g x)");
        let [part, ..] = &diagnostic.related[..] else {
            panic!("{script}: no place in the body");
        };
        let define = script.find("(define-fun g").unwrap();
        let at = define + script[define..].find(body).unwrap();
        let span = place(&script, at..at + body.len());
        assert_eq!(part.place, Place::from(span), "{script}");
        // The same holds when an earlier script defined the function.
        let mut session = SmtSession::default();
        session.run_script(start).unwrap();
        let use_it = "(assert (= (g x) 1))";
        let error = session.run_script(use_it).unwrap_err();
        let later = &error.report.diagnostics[0];
        assert_eq!((later.code, &later.message), (code, &message.to_owned()));
        assert_eq!(later.label.as_deref(), Some(label));
        assert_eq!(marked(use_it, &error), "(g x)");
        assert_eq!(error.offset, Some(11));
        assert!(later.related.is_empty(), "{use_it}");
    }
}

#[test]
fn bars_around_a_plain_name_do_not_make_it_quoted() {
    for (script, parts) in [
        ("|a|b|c|", &["|a|", "b", "|c|"][..]),
        ("|a||b|c|d|e", &["|a|", "|b|", "c", "|d|", "e"]),
        ("(|a|)|b|", &["(|a|)", "|a|", "|b|"]),
        ("5|a|6", &["5", "|a|", "6"]),
        (
            "\"x|\"|a|;|\nb|| \"\"",
            &["\"x|\"", "|a|", "b", "||", "\"\""],
        ),
    ] {
        let mut rd = Reader::with_capacity(script.len());
        rd.read(script.as_bytes()).unwrap();
        let found: Vec<_> = (0..rd.node_count() as u32)
            .map(|id| {
                assert_eq!(rd.starting_at(rd.node(id).start), id);
                &script[range(&rd, script, id)]
            })
            .collect();
        assert_eq!(found, parts, "{script}");
    }
}

#[test]
fn the_end_of_an_unclosed_bracket_is_guessed_only_from_a_later_command() {
    for (script, line) in [
        ("(assert (> x 1)\n; a comment\n\n(check-sat)", Some(1)),
        ("(assert\n (and true\n(push 1)", Some(2)),
        // The missing bracket can belong on more than one line.
        ("(assert (> x 1\n  )\n(check-sat)\n(exit)", None),
        ("(assert (= x |a\nb|)\n(check-sat)", None),
        (
            "(define-fun f\n((a Int))\nInt\n(+ a 1)\n(assert (= (f 1) 2))",
            None,
        ),
        // Only a command is certain to be outside every expression.
        ("(assert (and true\n(f x))", None),
        ("(assert (> x 1)", None),
        ("(assert\n  (> x 1)", None),
        ("(assert\n(> x 1))\n(check-sat", None),
        ("(assert (> x 1)\n |(| \"\n(\"", None),
    ] {
        for end in ["\n", "\r\n", "\r"] {
            let script = script.replace('\n', end);
            let error = refuse(&script);
            let diagnostic = &error.report.diagnostics[0];
            assert_eq!(diagnostic.code, "unclosed-bracket", "{script:?}");
            let guess = line.map(|line| format!("is a `)` missing at the end of line {line}?"));
            let help = diagnostic.help.as_ref();
            assert!(help.is_none_or(|help| !help.certain));
            assert_eq!(help.map(|help| help.text.clone()), guess, "{script:?}");
        }
    }
}

/// The report of a `check-sat` refused for `reason`.
fn report(reason: Refusal) -> Report {
    let script = "(check-sat)";
    let mut rd = Reader::with_capacity(script.len());
    rd.read(script.as_bytes()).unwrap();
    refused(
        &rd,
        script,
        &SmtSession::default(),
        &Lowering::new(
            &rd,
            script.as_bytes(),
            Carry::new(Templates::default()),
            None,
            true,
        ),
        0,
        &Refused { reason, node: 0 },
    )
}

#[test]
fn a_failure_of_the_solver_is_a_fault_and_not_a_limit() {
    let error = |text: &str| UfidlError(text.into());
    for (reason, code) in [
        (Refusal::Internal(error("a lost result")), "internal"),
        (
            Refusal::Internal(error(&format!("{NO_THREAD}: no memory"))),
            "threads-unavailable",
        ),
        (
            Refusal::CertificateRejected(error("a wrong step")),
            "answer-rejected",
        ),
    ] {
        let report = report(reason);
        assert_eq!(
            (report.kind(), report.diagnostics[0].code),
            (Kind::Fault, code)
        );
    }
}

#[test]
fn each_cause_of_an_invalid_check_has_its_own_message() {
    for (max_terms, max_nodes, message) in [
        (1, 9, "this needs more than 16777216 terms"),
        (
            9,
            1,
            "the formulas of this check have more than 16777216 parts",
        ),
        (9, 9, "the solver failed, so no answer is given"),
    ] {
        let vc = RefinementVc {
            terms: vec![TermDef::Zero, TermDef::Var { name: "x".into() }],
            assumptions: vec![Formula::True],
            // There is no term 5.
            goal: Formula::Atom {
                atom: Atom::Eq { lhs: 0, rhs: 5 },
            },
        };
        let invalid = vc.validated_within(max_terms, max_nodes).unwrap_err();
        assert_eq!(report(invalid.into()).diagnostics[0].message, message);
    }
}

/// Limits that only a large script reaches, from their causes alone.
#[test]
fn a_limit_on_size_gives_its_number() {
    let memory = |needed, budget, race| {
        Refusal::Memory(Box::new(MemoryNeed {
            needed,
            budget,
            race,
        }))
    };
    let gib = 1u64 << 30;
    let terms = "each constant and each different use of a function is a term, also after `pop`";
    let race = "two searches race, each with its own copy";
    for (reason, code, message, [label, help], value) in [
        (
            Refusal::TermCapacity,
            "formula-size",
            "this needs more than 16777216 terms",
            ["", terms],
            16_777_216,
        ),
        (
            Refusal::FormulaCapacity,
            "formula-size",
            "the formulas of this check have more than 16777216 parts",
            ["", ""],
            16_777_216,
        ),
        (
            Refusal::DistinctCapacity(65_537),
            "formula-size",
            "`distinct` with 65537 arguments compares 2147516416 pairs, above the limit of 16777216",
            ["", ""],
            16_777_216,
        ),
        (
            memory(6 * gib, 9 * gib / 2, false),
            "memory",
            "the formulas of this check need about 6.0 GiB, but the limit is 4.5 GiB",
            ["", ""],
            4_831_838_208,
        ),
        // One byte more than the limit still shows as more.
        (
            memory(gib + 1, gib, true),
            "memory",
            "the formulas of this check need about 1.1 GiB, but the limit is 1.0 GiB",
            [race, ""],
            1_073_741_824,
        ),
        (
            memory(6 * gib, gib - 1, false),
            "memory",
            "the formulas of this check need about 6442450944 bytes, but the limit is 1073741823 bytes",
            ["", ""],
            1_073_741_823,
        ),
        (
            memory(u64::MAX, u64::MAX - 1, false),
            "memory",
            "the formulas of this check need about 17179869184.0 GiB, \
             but the limit is 17179869183.9 GiB",
            ["", ""],
            u64::MAX - 1,
        ),
    ] {
        let report = report(reason);
        let diagnostic = &report.diagnostics[0];
        assert_eq!((report.kind(), diagnostic.code), (Kind::Limit, code));
        assert_eq!(diagnostic.message, message);
        assert_eq!(diagnostic.label.as_deref().unwrap_or_default(), label);
        let text = diagnostic.help.as_ref().map_or("", |help| &help.text);
        assert_eq!(text, help);
        assert_eq!(report.value, Some(LimitValue::Count(value)));
    }
}

#[test]
fn a_race_names_its_option_when_the_integers_are_too_large() {
    let script = "(declare-const x Int) (assert (= x 99999999999999999999)) (check-sat)";
    let options = SmtOptions {
        race: true,
        ..SmtOptions::default()
    };
    let error = SmtSession::new(options).run_script(script).unwrap_err();
    assert_eq!(error.reason, Refusal::WideThreads);
    assert_eq!(error.report.kind(), Kind::Unsupported);
    let text = error.report.spelled(|name| format!("--{name}")).to_string();
    let first =
        "error[race-unsupported]: --race does not support integers as large as this script's\n";
    assert!(text.starts_with(first), "{text}");
    assert!(text.ends_with("= help: leave out --race"), "{text}");
}

#[test]
fn a_label_a_file_name_and_a_byte_order_mark_are_named_as_the_cause() {
    let define = "repeat the expression, or define it first with";
    for (script, text) in [
        (
            "(declare-const x Int)\n(assert (! (> x 0) :named a))\n(assert (not a))",
            format!(
                "error[unsupported-expression]: `a` is a `:named` label, which is not supported in a formula
  --> script, line 3, column 14
  |
2 | (assert (! (> x 0) :named a))
  |                           - the label is given here
3 | (assert (not a))
  |              ^
  = help: {define} `(define-fun a () TYPE ...)`"
            ),
        ),
        (
            "(assert (! true :named |my a|))\n(assert |my a|)",
            format!(
                "error[unsupported-expression]: `|my a|` is a `:named` label, which is not supported in a formula
  --> script, line 2, column 9
  |
1 | (assert (! true :named |my a|))
  |                        ------ the label is given here
2 | (assert |my a|)
  |         ^^^^^^
  = help: {define} `(define-fun |my a| () TYPE ...)`"
            ),
        ),
        // A label takes no arguments in SMT-LIB either.
        (
            "(assert (! true :named a))\n(assert (a 1))",
            "error[unknown-symbol]: `a` is a `:named` label, not a function
  --> script, line 2, column 10
  |
1 | (assert (! true :named a))
  |                        - the label is given here
2 | (assert (a 1))
  |          ^"
                .to_owned(),
        ),
        (
            "problem.smt2\n",
            "error[command-shape]: the script is the name of a file, not its text
  --> script, line 1, column 1
  |
1 | problem.smt2
  | ^^^^^^^^^^^^
  = help: give the text in the file, or name the file as `ergodis smt FILE`"
                .to_owned(),
        ),
        (
            "\u{feff}(check-sat)",
            "error[unexpected-character]: the script starts with a byte order mark
  --> script, line 1, column 1
  |
1 | U+FEFF(check-sat)
  | ^^^^^^
  = help: save the file as UTF-8 without a byte order mark"
                .to_owned(),
        ),
    ] {
        let shown = refuse(script).report.text(Some(script), false);
        assert_eq!(shown.trim_end(), text, "{script}");
    }
    // The help works: a name defined for the expression can be used.
    let defined = "(declare-const x Int) (define-fun a () Bool (> x 0)) (assert a)
                   (assert (not a)) (check-sat)";
    let answers = SmtSession::default().run_script(defined);
    assert_eq!(answers.unwrap(), ["unsat"]);
    // A label given later explains nothing.
    for (script, message) in [
        (
            "(assert a) (assert (! true :named a))",
            "`a` is not declared",
        ),
        ("(check-sat) a.smt2", "a command must be in brackets"),
        ("(assert \u{feff})", "`U+FEFF` has no meaning in SMT-LIB"),
    ] {
        let error = refuse(script);
        assert!(error.report.to_string().contains(message), "{error}");
    }
}

#[test]
fn a_number_ends_at_a_space_or_bracket_and_a_character_is_whole() {
    for (script, code, part) in [
        ("(assert (= 1 #q1))", "malformed-number", "#q1"),
        ("(push 12abc)", "malformed-number", "12abc"),
        ("(push 1.)", "malformed-number", "1."),
        ("(push #é)", "malformed-number", "#é"),
        ("(push #", "malformed-number", "#"),
        ("(assert é)", "unexpected-character", "é"),
        ("(assert [)", "unexpected-character", "["),
    ] {
        let error = refuse(script);
        assert_eq!(error.report.diagnostics[0].code, code, "{script}");
        assert_eq!(marked(script, &error), part, "{script}");
    }
}

/// Scripts damaged token by token, several to a session, so that commands
/// follow refused ones. Each is answered or refused; none panics, and
/// what a refusal says is so.
#[test]
fn damaged_scripts_are_refused_without_a_panic() {
    const SCRIPT: &str = "( declare-sort S 0 ) ( declare-const a S ) ( declare-const x Int ) \
        ( declare-const |p q| Bool ) ( declare-fun f ( Int S ) Int ) ( declare-fun g ( S ) Bool ) \
        ( define-fun m ( ( v Int ) ( w S ) ) Int ( ite ( g w ) ( + v x ) ( f v w ) ) ) \
        ( define-fun d ( ) Bool ( or |p q| ( < x 3 ) ) ) ( check-sat ) ( get-model ) ( push 1 ) \
        ( declare-const b S ) ( assert ( ! ( distinct a b ) :named n ) ) \
        ( assert ( let ( ( y ( m 1 a ) ) ( x d ) ) ( and x ( = y ( m 2 b ) ( - y ) ) ) ) ) \
        ( check-sat ) ( get-model ) ( push 2 ) \
        ( declare-const c Int ) ( assert ( => ( g a ) ( >= ( * 2 c ) ( f c b ) ) false ) ) \
        ( check-sat ) ( get-model ) ( pop 1 ) ( assert ( = c 4611686018427387904 ) ) \
        ( check-sat ) ( pop 2 ) ( get-model ) \
        ( assert ( = ( f 1 a ) ( m 1 a ) ) ) ( check-sat ) ( get-model )";
    const ODD: [&str; 14] = [
        "( )",
        "( get-model )",
        "( check-sat )",
        "( pop 1 )",
        "( push 1 )",
        "( assert false )",
        "0",
        "99999999999999999999999",
        "9223372036854775807",
        ":k",
        "\"s\"",
        "1.5",
        "||",
        "Int",
    ];
    let tokens: Vec<&str> = SCRIPT.split_whitespace().collect();
    let mut rng = crate::test_cnf::XorShift(0x9e37_79b9_7f4a_7c15);
    let mut refused = 0;
    for session_index in 0..400 {
        let mut session = SmtSession::new(SmtOptions {
            simplify: session_index % 2 == 0,
            ..SmtOptions::default()
        });
        for _ in 0..4 {
            let mut script = tokens.clone();
            if session_index % 4 < 2 {
                let option = "( set-option :global-declarations true )";
                script.splice(0..0, option.split(' '));
            }
            for _ in 0..1 + rng.below(3) {
                let i = rng.below(script.len() as u64) as usize;
                let j = rng.below(script.len() as u64) as usize;
                match rng.below(5) {
                    0 => drop(script.remove(i)),
                    1 => script.insert(i, ODD[j % ODD.len()]),
                    2 => script[i] = ODD[j % ODD.len()],
                    3 => script.swap(i, j),
                    _ => script[i] = script[j],
                }
            }
            let script = script.join(" ");
            if let Err(e) = session.run_script(&script) {
                refused += 1;
                for index in 0..e.report.diagnostics.len() {
                    what_it_says_is_so(&script, &alone(&e, index));
                }
            }
        }
    }
    assert!(refused > 100);
}

#[test]
fn every_function_name_a_script_can_write_is_answered() {
    for name in [
        "||", "| |", "|(|", "|a\nb|", "|;|", "|\"|", "@k1", "|@w2|", "|#1|", "é",
    ] {
        let name = name.replace("é", "|é|");
        // The other name is a different function, so only one of them is fixed.
        let script = format!(
            "(declare-fun {name} (Int) Int) (declare-fun |a| (Int) Int)
             (assert (= 0 ({name} 1))) (assert (= 1 (a 1))) (check-sat)
             (assert (= 1 ({name} 1))) (check-sat)"
        );
        let answers = SmtSession::default().run_script(&script).expect(&name);
        assert_eq!(answers, ["sat", "unsat"], "{name}");
    }
}

#[test]
fn a_check_that_breaks_what_lowering_keeps_is_a_fault() {
    let zero = || TermDef::Zero;
    let var = || TermDef::Var { name: "x".into() };
    let app = |func: &str, args: Vec<u32>| TermDef::App {
        name: "a".into(),
        func: func.into(),
        args,
    };
    let refusal = |terms, atom| {
        let vc = RefinementVc {
            terms,
            assumptions: vec![Formula::Atom { atom }],
            goal: Formula::False,
        };
        let size = vc.validated_within(MAX_TERMS, MAX_FORMULA_NODES);
        Refusal::from(size.unwrap_err())
    };
    let equal = |lhs, rhs| Atom::Eq { lhs, rhs };
    let less = |rhs, bound| Atom::DiffLe { lhs: 0, rhs, bound };
    let linear = |term, coeff| Atom::LinearLe {
        terms: vec![(term, coeff)],
        bound: 0,
    };
    for reason in [
        refusal(vec![var()], equal(0, 0)),
        refusal(vec![zero(), zero()], equal(0, 0)),
        refusal(vec![zero(), app("", vec![0])], equal(0, 0)),
        refusal(vec![zero(), app("f", vec![1])], equal(0, 0)),
        refusal(vec![zero()], equal(0, 1)),
        refusal(vec![zero()], less(1, 0)),
        refusal(vec![zero()], linear(1, 1)),
        refusal(vec![zero(), app("f", vec![0; 17])], equal(0, 0)),
        refusal(vec![zero()], less(0, i64::MAX)),
        refusal(vec![zero()], linear(0, i64::MAX)),
    ] {
        assert!(matches!(reason, Refusal::Internal(_)), "{reason:?}");
    }
}

/// A number too large to read is refused like the least one that is too large.
#[test]
fn a_number_of_any_length_is_refused_for_what_it_asks() {
    let long = "9".repeat(40);
    for (command, least, code, message) in [
        (
            "push",
            "1048577",
            "push-levels",
            "`push` would open more than 1048576 levels",
        ),
        ("pop", "1", "nothing-to-pop", "`pop` has no matching `push`"),
        (
            "declare-sort S",
            "1",
            "unsupported-type",
            "the type `S` is declared with parameters, which are not supported",
        ),
    ] {
        for number in [least, "9223372036854775807", "9223372036854775808", &long] {
            let script = format!("({command} {number})");
            let error = refuse(&script);
            let diagnostic = &error.report.diagnostics[0];
            assert_eq!((diagnostic.code, &*diagnostic.message), (code, message));
            let part = if command == "pop" { &script } else { number };
            assert_eq!(marked(&script, &error), part);
        }
    }
}

#[test]
fn types_that_other_solvers_have_are_unsupported_wherever_a_type_stands() {
    for name in [
        "(_ BitVec 8)",
        "(Array Int Int)",
        "(Array Int (Array Int Bool))",
        "(-> Int Int)",
        "Real",
    ] {
        for command in [
            "(declare-const a T)",
            "(declare-fun a (Int T) Int)",
            "(declare-fun a (Int) T)",
            "(define-fun a ((v T)) Int 1)",
            "(define-fun a () T 1)",
        ] {
            let script = command.replace('T', name);
            let error = refuse(&script);
            let diagnostic = &error.report.diagnostics[0];
            assert_eq!(error.report.kind(), Kind::Unsupported, "{script}");
            assert_eq!(diagnostic.code, "unsupported-type", "{script}");
            assert_eq!(marked(&script, &error), name, "{script}");
            assert_eq!(
                diagnostic.message,
                format!("the type `{name}` is not supported")
            );
        }
    }
    for name in [
        "()",
        "(Int)",
        "(1 2)",
        "((a) b)",
        "5",
        "(Int Int)",
        "(Bool S)",
        "(S Int)",
        "(|S| 1)",
    ] {
        let script = format!("(declare-sort S 0) (declare-const a {name})");
        let error = refuse(&script);
        assert_eq!(
            error.report.diagnostics[0].code, "command-shape",
            "{script}"
        );
    }
}

#[test]
fn forms_that_other_solvers_have_are_unsupported_wherever_a_term_stands() {
    let whole = "unsupported-expression";
    for (form, code, part) in [
        ("(as x Int)", whole, "(as x Int)"),
        ("((as f Int) 1)", whole, "(as f Int)"),
        ("(_ bv1 8)", whole, "(_ bv1 8)"),
        ("((_ divisible 3) x)", whole, "(_ divisible 3)"),
        ("(match x ((y y)))", whole, "match"),
        ("(lambda ((y Int)) y)", whole, "lambda"),
        (
            "(forall ((y Int)) true)",
            "unsupported-quantifier",
            "forall",
        ),
        (
            "(exists ((y Int)) true)",
            "unsupported-quantifier",
            "exists",
        ),
    ] {
        for command in [
            "(assert T)",
            "(assert (= 1 T))",
            "(assert (let ((y T)) true))",
            "(assert (let ((y 1) (z 2)) T))",
            "(define-fun g () Int T)",
            "(define-fun g ((v Int)) Int T)",
        ] {
            let start = "(declare-const x Int) (declare-fun f (Int) Int) ";
            let script = format!("{start}{}", command.replace('T', form));
            let error = refuse(&script);
            let diagnostic = &error.report.diagnostics[0];
            assert_eq!(error.report.kind(), Kind::Unsupported, "{script}");
            assert_eq!(diagnostic.code, code, "{script}");
            assert_eq!(marked(&script, &error), part, "{script}");
            assert_eq!(diagnostic.message, format!("`{part}` is not supported"));
        }
    }
    // The same words where no expression can stand are mistakes.
    for script in [
        "((as f Int) 1)",
        "(declare-const (as x Int) Int)",
        "(define-fun g (((as x Int) Int)) Int 1)",
        "(assert (|forall| 1 2))",
        "(assert (forall))",
        "(assert (exists true))",
        "(assert (as))",
        "(assert (as f))",
        "(assert (_))",
        "(assert ((_ f) 1))",
        "(assert (match 1))",
        // A name that the script gives a meaning is like any other.
        "(declare-const lambda Int) (assert (lambda 1 2))",
        "(assert (let ((match 1)) (match 1 2)))",
        "(define-fun g ((as Int)) Int (as 1 2))",
    ] {
        assert_eq!(refuse(script).report.kind(), Kind::Input, "{script}");
    }
}

#[test]
fn only_a_use_of_the_function_itself_is_called_recursion() {
    for (script, code) in [
        ("(define-fun g ((z Int)) Int (g z))", "recursive-definition"),
        ("(define-fun g () Int (+ g 1))", "recursive-definition"),
        (
            "(push 1) (declare-const g Int) (pop 1) (define-fun g () Int (+ g 1))",
            "recursive-definition",
        ),
        (
            "(define-fun and () Bool (or and true))",
            "missing-arguments",
        ),
        (
            "(declare-const g Int) (define-fun g () Int (+ g 1))",
            "name-taken",
        ),
        (
            "(define-fun g ((z Int)) Int (+ g z))",
            "recursive-definition",
        ),
        ("(define-fun g ((g Int)) Int (g 1))", "not-a-function"),
        (
            "(define-fun g ((z Int)) Int (let ((g 1)) (g z)))",
            "not-a-function",
        ),
        (
            "(declare-fun g (Int) Int) (define-fun g ((z Int)) Int (+ g z))",
            "missing-arguments",
        ),
        (
            "(declare-const g Int) (define-fun g ((z Int)) Int (g z))",
            "not-a-function",
        ),
    ] {
        let error = refuse(script);
        assert_eq!(error.report.diagnostics[0].code, code, "{script}");
    }
}

#[test]
fn a_passed_timeout_is_not_blamed_on_anything() {
    let script = "(check-sat)";
    let mut options = SmtOptions::default();
    options.limits.deadline = Some(std::time::Instant::now());
    let before = SmtSession::new(options).run_script(script).unwrap_err();
    let mut rd = Reader::with_capacity(script.len());
    rd.read(script.as_bytes()).unwrap();
    let during = refused(
        &rd,
        script,
        &SmtSession::default(),
        &Lowering::new(
            &rd,
            script.as_bytes(),
            Carry::new(Templates::default()),
            None,
            true,
        ),
        0,
        &Refused {
            reason: Refusal::Deadline,
            node: 0,
        },
    );
    assert_eq!(before.report, during);
    let text = "error[timeout]: the timeout passed before the end of the script was reached";
    assert_eq!(during.to_string(), text);
}

/// A message quotes a part of any size by reading only what it shows, and
/// finds the bars of one name by one walk over the names that touch it.
#[test]
fn the_work_of_quoting_a_part_does_not_grow_with_the_part() {
    let steps = |script: &str| {
        STEPS.set(0);
        refuse(script);
        STEPS.get()
    };
    for (start, repeated, end) in [
        ("(declare-fun f (", "|a|b", "))"),
        ("(declare-const x (Array ", "|a|b", "))"),
        ("(declare-const x (Array ", "||", "))"),
        ("(declare-const x (Array ", "(", ""),
        ("(declare-const x (Array ", " ", "))"),
        ("(declare-const x (Array ", "Int ", "))"),
        ("(declare-const x (Array ", "\"s\"", "))"),
        ("(declare-const x ", "y", ")"),
        ("(push ", "|a|b", ")"),
        ("(define-fun f (", "(v Int) ", ") (Array Int) 1)"),
        ("(assert (as |a|b", "|a|b", " ))"),
    ] {
        let script = |count: usize| {
            let close = if repeated == "(" { count } else { 0 };
            let close = ")".repeat(close + usize::from(close > 0) * 2);
            format!("{start}{}{close}{end}", repeated.repeat(count))
        };
        let (small, large) = (steps(&script(1_000)), steps(&script(8_000)));
        assert_eq!(small, large, "{start}{repeated}...");
    }
    // Only a name in the middle of a row needs a walk, and it needs few.
    let row = |count: usize| format!("(declare-fun f ({}|c|) Int)", "|a|b".repeat(count));
    let declared = "(declare-sort a 0) (declare-sort b 0) ";
    let (small, large) = [1_000, 8_000]
        .map(|count| steps(&format!("{declared}{}", row(count))))
        .into();
    assert!(small > 1_000 && large < 9 * small, "{small} {large}");
}
