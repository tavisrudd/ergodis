use super::super::super::{SmtError, SmtOptions, SmtSession};
use super::super::tests::{alone, marked, refuse};
use super::*;
use crate::test_cnf::XorShift;
use ergodis_report::Place;
use std::collections::HashMap;

/// The message, label, and help or guess of a refusal; empty when absent.
pub(in super::super) fn said(error: &SmtError) -> [&str; 3] {
    let [diagnostic] = &error.report.diagnostics[..] else {
        panic!("{}", error.report);
    };
    let label = diagnostic.label.as_deref().unwrap_or_default();
    let help = diagnostic.help.as_ref().map(|help| &*help.text);
    [&diagnostic.message, label, help.unwrap_or_default()]
}

/// What the related place of a one-line script says, and the byte it starts at.
pub(in super::super) fn related<'a>(script: &str, error: &'a SmtError) -> Option<(usize, &'a str)> {
    let related = error.report.diagnostics[0].related.first()?;
    let Place::Span(span) = &related.place else {
        panic!("{script}: not a place in a script");
    };
    assert!(script.is_ascii() && (span.line, span.end_line) == (1, 1));
    Some((span.column - 1, &related.message))
}

#[test]
fn a_taken_name_marks_the_declaration_that_gives_it_its_meaning() {
    for (script, first) in [
        (
            "(declare-const |x| Int) (check-sat) (declare-fun x (Int) Int)",
            "|x|",
        ),
        // A type and a constant can share a name.
        (
            "(declare-const S Int) (declare-sort S 0) (push 1) (declare-sort |S| 0)",
            "S 0",
        ),
        (
            "(declare-sort S 0) (define-fun S () Int 1) (declare-const S Int)",
            "S ()",
        ),
        (
            "(push 1) (declare-sort S 0) (pop 1) (declare-sort S 0 ) (declare-sort S 0)",
            "S 0 )",
        ),
        // The name is used before the command that declares it again.
        (
            "(declare-const y Int) (assert (> y 1)) (set-info :y y) (declare-const y Int)",
            "y",
        ),
    ] {
        let error = refuse(script);
        assert_eq!(error.report.diagnostics[0].code, "name-taken", "{script}");
        let start = script.find(&format!(" {first}")).unwrap() + 1;
        assert_eq!(
            related(script, &error),
            Some((start, "declared here")),
            "{script}"
        );
    }
}

#[test]
fn a_name_from_an_earlier_script_has_no_second_place() {
    let mut session = SmtSession::default();
    let earlier = "(push 1) (declare-sort S 0) (declare-const x S)";
    session.run_script(earlier).unwrap();
    for script in ["(declare-sort S 0)", "(define-fun x () Int 1)"] {
        let error = session.run_script(script).unwrap_err();
        assert_eq!(error.report.diagnostics[0].code, "name-taken");
        assert_eq!(related(script, &error), None);
    }
    // A declaration of this script is marked, though an earlier one had another.
    for again in ["(declare-sort S 0)", "(declare-const x Int)"] {
        let script = format!("(pop 1) {again} {again} (push 1)");
        let mut session = SmtSession::default();
        session.run_script(earlier).unwrap();
        let error = session.run_script(&script).unwrap_err();
        let name = 8 + again.rfind(" 0").or(again.rfind(" Int")).unwrap() - 1;
        assert_eq!(related(&script, &error), Some((name, "declared here")));
    }
    let error = session.run_script("(declare-const y (S Int))").unwrap_err();
    assert_eq!(said(&error)[0], "the type `S` takes no parameters");
    let error = session.run_script("(pop 2)").unwrap_err();
    assert_eq!(said(&error)[1], "only 1 level is open");
}

#[test]
fn get_model_says_what_the_last_check_answered() {
    let label = |error: SmtError| {
        assert_eq!(error.reason, Refusal::NoModel);
        said(&error)[1].to_owned()
    };
    let mut session = SmtSession::default();
    let refused = session.run_script("(get-model)").unwrap_err();
    assert_eq!(label(refused), "no `check-sat` has run yet");
    let unsat = session.run_script("(push 1) (assert false) (check-sat)");
    assert_eq!(unsat.unwrap(), ["unsat"]);
    let refused = session.run_script("(get-model)").unwrap_err();
    assert_eq!(label(refused), "the last answer was `unsat`");

    // A check that is refused gives no answer.
    let mut racing = SmtSession::new(SmtOptions {
        race: true,
        ..SmtOptions::default()
    });
    let wide = "(declare-const x Int) (assert (> x 99999999999999999999)) (check-sat)";
    let refused = racing.run_script(wide).unwrap_err();
    assert_eq!(refused.reason, Refusal::WideThreads);
    let refused = racing.run_script("(get-model)").unwrap_err();
    assert_eq!(label(refused), "the last `check-sat` gave no answer");

    let mut options = SmtOptions::default();
    options.limits.max_branches = 0;
    let script = "(declare-const a Bool) (declare-const b Bool) (assert (or a b)) \
                  (assert (or (not a) (not b))) (check-sat) (get-model)";
    let refused = SmtSession::new(options).run_script(script).unwrap_err();
    assert_eq!(refused.report.output, "unknown\n");
    assert_eq!(label(refused), "the last answer was `unknown`");
}

#[test]
fn a_near_name_is_asked_about_only_when_one_is_nearest() {
    for (script, part, guess) in [
        ("(get-modle)", "get-modle", "get-model"),
        ("(Assert true)", "Assert", "assert"),
        ("(|chek-sat|)", "|chek-sat|", "check-sat"),
        ("(reset-assertion)", "reset-assertion", "reset-assertions"),
        ("(minimize x)", "minimize", ""),
        ("(and true)", "and", ""),
        ("(||)", "||", ""),
        ("(declare-const x int)", "int", "Int"),
        ("(declare-const x integer)", "integer", "Int"),
        ("(declare-const x Boolean)", "Boolean", "Bool"),
        ("(declare-const x (Aray Int Int))", "Aray", "Array"),
        ("(declare-const x (_ BitVce 8))", "BitVce", "BitVec"),
        ("(declare-const x (Seq Int))", "Seq", ""),
        ("(declare-const x (Pair |a b| Int))", "Pair", ""),
        (
            "(declare-sort |my sort| 0) (declare-const x |my srot|)",
            "|my srot|",
            "|my sort|",
        ),
        // Two types are equally near.
        (
            "(declare-sort Cat 0) (declare-sort Car 0) (declare-const x (Cax Int))",
            "Cax",
            "",
        ),
        // `pop` removed the only near type.
        (
            "(push 1) (declare-sort Color 0) (pop 1) (declare-const x (Colour Int))",
            "Colour",
            "",
        ),
    ] {
        let error = refuse(script);
        let diagnostic = &error.report.diagnostics[0];
        let is_type = script.contains("declare-const");
        let code = if is_type {
            "unknown-type"
        } else {
            "unknown-command"
        };
        assert_eq!(diagnostic.code, code, "{script}");
        assert_eq!(error.report.kind(), Kind::Input);
        assert_eq!(marked(script, &error), part, "{script}");
        let help = diagnostic.help.as_ref();
        assert_eq!(
            help.and_then(|help| help.replacement.as_deref())
                .unwrap_or_default(),
            guess,
            "{script}"
        );
        assert!(help.is_none_or(|help| !help.certain), "{script}");
        if !guess.is_empty() {
            assert_eq!(said(&error)[2], format!("did you mean `{guess}`?"));
        }
    }
}

/// Where the help says to declare a type, doing so works.
#[test]
fn an_unknown_type_can_be_declared_as_the_help_says() {
    for name in ["Foo", "|my type|", "|par|", "_", "||", "and", "true", "let"] {
        let used = format!("(declare-const a {name})");
        let error = refuse(&used);
        assert_eq!(error.report.diagnostics[0].code, "unknown-type");
        let help = said(&error)[2];
        let reserved = BUILT_IN.contains(&name);
        assert_eq!(help.is_empty(), reserved, "{name}: {help}");
        if !reserved {
            let declare = help.split('`').nth(1).unwrap();
            let script = format!("{declare} {used}");
            SmtSession::default().run_script(&script).expect(&script);
        }
    }
}

/// A help is true wherever it is shown, so there is none where declaring the
/// type would not be enough, or the message cannot show the whole name.
#[test]
fn an_unknown_type_has_no_help_when_declaring_it_would_not_do() {
    let long = "a".repeat(61);
    let shown = "a".repeat(60);
    let used = |name: &str| format!("(declare-const x {name})");
    for (script, helped) in [
        (used(&long), false),
        (used(&shown), true),
        (used("|a\nb|"), false),
        (used("|a\u{a0}b|"), false),
        (used("|a\u{202e}b|"), false),
        (used("|a b|"), true),
        ("(declare-const Int x)".into(), false),
        ("(declare-const Array x)".into(), false),
        ("(declare-sort S 0) (declare-const S x)".into(), false),
        ("(declare-fun Int (x) Int)".into(), false),
        ("(define-fun f ((Int x)) Int x)".into(), false),
        ("(define-fun f ((y Int) (Int x)) Int x)".into(), false),
        ("(declare-fun f (x Int) Int)".into(), false),
        ("(declare-const x Int) (declare-const y x)".into(), false),
        ("(declare-const x Set)".into(), true),
        ("(declare-const x (Set))".into(), false),
        ("(declare-fun f (Foo) Int)".into(), false),
        ("(declare-fun f (Int Foo) Int)".into(), false),
        ("(declare-fun f (Int) Foo)".into(), true),
        ("(define-fun f ((v Foo)) Int 1)".into(), false),
        ("(define-fun f ((v Int)) Foo v)".into(), false),
        ("(define-fun f () Foo 1)".into(), false),
        ("(declare-fun f () Foo)".into(), true),
        ("(declare-fun Int () Foo)".into(), false),
        ("(declare-sort S 0) (declare-fun S (Int) Foo)".into(), false),
    ] {
        let error = refuse(&script);
        let diagnostic = &error.report.diagnostics[0];
        assert_eq!(diagnostic.code, "unknown-type", "{script}");
        assert_eq!(diagnostic.help.is_some(), helped, "{script}: {error}");
    }
}

#[test]
fn only_a_type_of_the_script_is_told_to_drop_its_brackets() {
    let start = "(declare-sort S 0) (declare-const x ";
    for (name, code, message) in [
        (
            "(Int)",
            "command-shape",
            "a type without parameters is written without brackets",
        ),
        (
            "(|S|)",
            "command-shape",
            "a type without parameters is written without brackets",
        ),
        (
            "(Array)",
            "unsupported-type",
            "the type `(Array)` is not supported",
        ),
        ("(Set)", "unknown-type", "`Set` is not a declared type"),
        ("(T)", "unknown-type", "`T` is not a declared type"),
        ("(_)", "command-shape", "a type is needed here, not `(_)`"),
        (
            "((Int))",
            "command-shape",
            "a type is needed here, not `((Int))`",
        ),
    ] {
        let error = refuse(&format!("{start}{name})"));
        let found = (error.report.diagnostics[0].code, said(&error)[0]);
        assert_eq!(found, (code, message), "{name}");
    }
}

#[test]
fn a_quoted_part_leaves_out_its_comments() {
    for (part, quoted) in [
        ("(Array ; c\n  Int Int)", "(Array   Int Int)"),
        ("(Array;c (\nInt ; d ; e\r\n Int);f", "(Array Int  Int)"),
        ("(Array |a;b| \";\" Int)", "(Array |a;b| \";\" Int)"),
        ("(Array Int ; last\n)", "(Array Int )"),
    ] {
        let error = refuse(&format!("(declare-const x {part}\n)"));
        let message = format!("the type `{quoted}` is not supported");
        assert_eq!(said(&error)[0], message);
    }
    let error = refuse("(assert (as x ; c\n Int))");
    assert_eq!(said(&error)[0], "`(as x  Int)` is not supported");
}

#[test]
fn a_command_names_what_it_lacks_only_when_the_rest_is_in_place() {
    for (script, label) in [
        (
            "(declare-fun)",
            "the name, the argument types and the result type are missing",
        ),
        (
            "(declare-fun f)",
            "the argument types and the result type are missing",
        ),
        ("(declare-fun f ())", "the result type is missing"),
        ("(declare-fun f (Array Int Int))", "only 2 parts are given"),
        ("(declare-fun f (_ BitVec 8))", "only 2 parts are given"),
        ("(declare-fun f Int)", "only 2 parts are given"),
        ("(declare-fun (Int) Int)", "only 2 parts are given"),
        ("(declare-const Real)", "only 1 part is given"),
        ("(declare-const 5)", "only 1 part is given"),
        ("(declare-sort 0)", "only 1 part is given"),
        ("(define-fun f ((v Int)) (+ v 1))", "only 3 parts are given"),
        ("(define-fun f (+ 1 2))", "only 2 parts are given"),
        ("(define-fun f Int 1)", "only 3 parts are given"),
        ("(define-fun f () (Array Int Int))", ""),
        (
            "(define-fun f (()) Int 1)",
            "the name and the type are missing",
        ),
        ("(define-fun f ((Int)) Int 1)", "only 1 part is given"),
    ] {
        let error = refuse(script);
        assert_eq!(error.report.diagnostics[0].code, "command-shape");
        assert_eq!(said(&error)[1], label, "{script}");
    }
}

/// An item of a script whose words stand between spaces: a word or a list.
#[derive(Debug)]
pub(in super::super) struct Item<'a> {
    pub(in super::super) start: usize,
    pub(in super::super) text: &'a str,
    pub(in super::super) items: Vec<Item<'a>>,
}

impl<'a> Item<'a> {
    pub(in super::super) fn is_list(&self) -> bool {
        self.text.starts_with('(')
    }
    /// The name without its bars, unless this is a list or another literal.
    pub(in super::super) fn name(&self) -> Option<&'a str> {
        let word = !self.text.starts_with(['(', ':', '"']);
        let name = word && !self.text.starts_with(|c: char| c.is_ascii_digit());
        name.then(|| self.text.trim_matches('|'))
    }
}

pub(in super::super) fn items<'a>(script: &'a str, at: &mut usize) -> Vec<Item<'a>> {
    let mut out = Vec::new();
    while let Some(word) = script[*at..].split(' ').next().filter(|word| *word != ")") {
        let start = *at;
        *at += word.len() + 1;
        let inner = match word {
            "(" => items(script, at),
            _ => Vec::new(),
        };
        out.push(Item {
            start,
            text: &script[start..*at - 1],
            items: inner,
        });
        if *at >= script.len() {
            return out;
        }
    }
    *at += 2;
    out
}

/// What the commands before a refused one left behind, read from the script.
#[derive(Default)]
struct World {
    /// The names declared in each open level, as a type or not, and where.
    levels: Vec<HashMap<(bool, String), usize>>,
    answered: bool,
}

impl World {
    fn after(commands: &[Item]) -> Self {
        let mut world = Self {
            levels: vec![HashMap::new()],
            ..Self::default()
        };
        for command in commands.iter().filter(|command| !command.items.is_empty()) {
            let args = &command.items[1..];
            let number = || args.first().map_or(1, |n| n.text.parse().unwrap());
            match command.items[0].name().unwrap() {
                "push" => {
                    let open = world.levels.len() + number();
                    world.levels.resize_with(open, HashMap::new);
                }
                "pop" => world.levels.truncate(world.levels.len() - number()),
                "check-sat" => world.answered = true,
                declare if declare.starts_with("de") => {
                    let name = args[0].name().unwrap().to_owned();
                    let key = (declare == "declare-sort", name);
                    world.levels.last_mut().unwrap().insert(key, args[0].start);
                }
                _ => {}
            }
        }
        world
    }
    fn find(&self, is_type: bool, name: &str) -> Option<usize> {
        let key = (is_type, name.to_owned());
        self.levels
            .iter()
            .find_map(|level| level.get(&key).copied())
    }
    fn is_type(&self, name: &str) -> bool {
        matches!(name, "Int" | "Bool") || self.find(true, name).is_some()
    }
}

/// The lists below come from SMT-LIB 2.7 and the page of errors, not from the
/// code that this file tests.
const LEFT_OUT: [&str; 19] = [
    "check-sat-assuming",
    "declare-datatype",
    "declare-datatypes",
    "declare-sort-parameter",
    "define-const",
    "define-fun-rec",
    "define-funs-rec",
    "define-sort",
    "echo",
    "get-assertions",
    "get-assignment",
    "get-info",
    "get-option",
    "get-proof",
    "get-unsat-assumptions",
    "get-unsat-core",
    "get-value",
    "reset",
    "reset-assertions",
];
const THEORY_TYPES: [&str; 12] = [
    "Array",
    "BitVec",
    "FloatingPoint",
    "Float16",
    "Float32",
    "Float64",
    "Float128",
    "RoundingMode",
    "Real",
    "String",
    "RegLan",
    "->",
];
/// The operators of the Core, Ints and Reals theories, their types, and the
/// two words that head an expression.
const BUILT_IN: [&str; 28] = [
    "true", "false", "not", "=>", "and", "or", "xor", "=", "distinct", "ite", "Bool", "Int", "-",
    "+", "*", "div", "mod", "abs", "<=", "<", ">=", ">", "/", "to_real", "to_int", "is_int", "let",
    "!",
];
const RUN: [&str; 13] = [
    "assert",
    "check-sat",
    "declare-const",
    "declare-fun",
    "declare-sort",
    "define-fun",
    "exit",
    "get-model",
    "pop",
    "push",
    "set-info",
    "set-logic",
    "set-option",
];

/// The number that stands before `unit` in `text`.
fn number_before(text: &str, unit: &str) -> Option<usize> {
    let before = text
        .split(unit)
        .next()
        .filter(|before| before.len() < text.len())?;
    before.split(' ').next_back()?.parse().ok()
}

/// Compare what a refusal of a command says with the script, as this test
/// reads it. Gives the code, or nothing for a mistake inside a formula.
fn what_it_says_is_so(script: &str, error: &SmtError) -> Option<&'static str> {
    let text = error.report.text(Some(script), false);
    let code = error.report.diagnostics[0].code;
    let at = error.offset.unwrap_or_else(|| panic!("{script}: {text}")) as usize;
    let commands = items(script, &mut 0);
    let index = commands
        .iter()
        .rposition(|command| command.start <= at)
        .unwrap();
    let command = &commands[index];
    let world = World::after(&commands[..index]);
    let part = marked(script, error);
    let bare = part.trim_matches('|');
    let [message, label, help] = said(error);
    let quoted: Vec<&str> = message.split('`').skip(1).step_by(2).collect();
    let args = command.items.get(1..).unwrap_or_default();
    let head = command
        .items
        .first()
        .and_then(Item::name)
        .unwrap_or_default();
    let open = world.levels.len() - 1;
    let guess = error.report.diagnostics[0].help.as_ref();
    if let Some(near) = guess.and_then(|guess| guess.replacement.as_deref()) {
        assert!(help.starts_with("did you mean `") && help.ends_with("`?"));
        let known = RUN.contains(&near) || LEFT_OUT.contains(&near);
        let a_type = world.is_type(near.trim_matches('|')) || THEORY_TYPES.contains(&near);
        assert!(
            if code == "unknown-command" {
                known
            } else {
                a_type
            },
            "{text}"
        );
    }
    match code {
        "unsupported-command" => {
            assert!(
                LEFT_OUT.contains(&bare) && part == command.items[0].text,
                "{text}"
            );
        }
        "unknown-command" => {
            assert!(!LEFT_OUT.contains(&bare) && !RUN.contains(&bare), "{text}");
            assert_eq!(part, command.items[0].text, "{text}");
        }
        "unknown-type" => {
            assert!(
                !world.is_type(bare) && !THEORY_TYPES.contains(&bare),
                "{text}"
            );
        }
        "unsupported-type" if head == "declare-sort" => {
            assert!(
                part == args[1].text && !part.trim_matches('0').is_empty(),
                "{text}"
            );
            assert_eq!(quoted, [args[0].text.trim_matches('|')], "{text}");
        }
        "unsupported-type" => {
            let words = part.split(' ').map(|word| word.trim_matches('|'));
            let first = words
                .clone()
                .find(|word| !matches!(*word, "(" | "_"))
                .unwrap();
            assert!(
                THEORY_TYPES.contains(&first) && !world.is_type(first),
                "{text}"
            );
        }
        "reserved-name" => assert!(BUILT_IN.contains(&bare) && part == args[0].text, "{text}"),
        "name-taken" if message.starts_with("two parameters") => {
            let mut names = args[1].items.iter().map(|pair| &pair.items[0]);
            let first = names.find(|name| name.text.trim_matches('|') == bare);
            let first = first.expect(&text).start;
            assert!(head == "define-fun" && first < at, "{text}");
            assert_eq!(related(script, error), Some((first, "named here first")));
        }
        "name-taken" => {
            let is_type = head == "declare-sort";
            let first = world.find(is_type, bare).expect(&text);
            assert_eq!(
                related(script, error),
                Some((first, "declared here")),
                "{text}"
            );
        }
        "nothing-to-pop" => {
            let asked = args
                .first()
                .map_or(1, |n| n.text.parse().unwrap_or(usize::MAX));
            assert!(asked > open && part == command.text, "{text}");
            let said = number_before(label, " level").unwrap_or(0);
            assert_eq!(
                (said, label.starts_with("no ")),
                (open, open == 0),
                "{text}"
            );
        }
        "push-levels" => {
            let asked: usize = args
                .first()
                .map_or(1, |n| n.text.parse().unwrap_or(1 << 40));
            assert!(open + asked > 1 << 20, "{text}");
            assert_eq!(part, args.first().unwrap_or(command).text, "{text}");
            assert_eq!(number_before(label, " level").unwrap_or(0), open, "{text}");
        }
        "no-model" => {
            let mut answers = error.report.output.lines();
            let last = answers.rfind(|line| matches!(*line, "sat" | "unsat" | "unknown"));
            assert_eq!(last.is_some(), world.answered, "{text}");
            let said = label.split('`').nth(1).unwrap();
            assert_eq!(said, last.unwrap_or("check-sat"), "{text}");
            assert_ne!(said, "sat", "{text}");
        }
        "command-shape" => {
            // The part is the command, one of its arguments, or a parameter.
            let parameter = args.get(1).and_then(|params| {
                let mut params = params.items.iter();
                params.find(|item| item.start == at && head == "define-fun")
            });
            let given = parameter.map_or(args, |parameter| &parameter.items);
            for unit in [
                " are given",
                " is given",
                " parts are given",
                " part is given",
            ] {
                if let Some(count) = number_before(message, unit).or(number_before(label, unit)) {
                    assert_eq!(count, given.len(), "{text}");
                }
            }
            if let Some(missing) = label.strip_suffix(" missing") {
                // All the parts the form names are given or said to be missing.
                let form = error.report.diagnostics[0].expected.as_deref().unwrap();
                let form = form
                    .replace('(', "( ")
                    .replace(')', " )")
                    .replace("...", "");
                let form = form.split_whitespace().collect::<Vec<_>>().join(" ");
                let parts = items(&form, &mut 0)[0].items.len();
                let parts = parts - usize::from(parameter.is_none());
                let missing = missing.matches("the ").count();
                assert_eq!(given.len() + missing, parts, "{text}");
            }
            if message.ends_with("must be in brackets") && !message.starts_with("a command") {
                assert!(part == args[1].text && !args[1].is_list(), "{text}");
                if quoted.len() == 1 {
                    assert_eq!(quoted[0], args[0].text, "{text}");
                }
            } else if let Some((_, not)) = message.split_once(", not `") {
                assert_eq!(not, format!("{part}`"), "{text}");
                let number = part.bytes().all(|b| b.is_ascii_digit());
                assert!(!number || !message.contains("a number of"), "{text}");
                let name = !part.starts_with(['(', ':', '"']) && !number;
                assert!(!name || message.contains("a number of"), "{text}");
            } else if message.ends_with("has no type") {
                assert_eq!(part, format!("( {} )", quoted[0]), "{text}");
            } else if message.ends_with("takes no parameters") {
                assert!(world.is_type(quoted[0].trim_matches('|')), "{text}");
                assert!(
                    part.starts_with("( ") && part.matches(' ').count() > 2,
                    "{text}"
                );
            } else if message.ends_with("without brackets") {
                assert!(
                    part.starts_with("( ") && part.matches(' ').count() == 2,
                    "{text}"
                );
            } else if message.ends_with("start with its name") {
                let first = command.items.first().unwrap_or(command);
                assert!(head.is_empty() && part == first.text, "{text}");
            } else if let Some(needs) = message.strip_suffix("needs a body") {
                assert_eq!((needs, given.len()), ("`define-fun` ", 3), "{text}");
            } else if message.contains(" takes ") || message.contains(" needs ") {
                let subject = if parameter.is_some() {
                    "a parameter "
                } else {
                    quoted[0]
                };
                assert!(message.starts_with(subject) || subject == head, "{text}");
            } else {
                let outside = message == "a command must be in brackets" && !command.is_list();
                assert!(outside || message.starts_with("each parameter"), "{text}");
            }
        }
        _ => return None,
    }
    Some(code)
}

/// Valid commands damaged word by word. Each script is answered or refused,
/// and every count, level, name and place a refusal states is so.
#[test]
fn what_is_said_about_a_damaged_command_is_so() {
    const COMMANDS: [&str; 19] = [
        "( declare-sort S 0 )",
        "( declare-sort |T| 0 )",
        "( declare-sort Color 0 )",
        "( declare-const x Int )",
        "( declare-const |y| Bool )",
        "( declare-const a S )",
        "( declare-fun f ( Int Bool ) Int )",
        "( declare-fun |g| ( ) Bool )",
        "( define-fun m ( ( v Int ) ( w Bool ) ) Int ( + v 1 ) )",
        "( define-fun d ( ) Bool true )",
        "( assert ( > 2 1 ) )",
        "( assert false )",
        "( push 1 )",
        "( push )",
        "( push 2 )",
        "( pop 1 )",
        "( check-sat )",
        "( get-model )",
        "( set-logic QF_UFLIA )",
    ];
    const WORDS: [&str; 34] = [
        "(",
        ")",
        "( )",
        "( x )",
        "( S Int )",
        "( Array Int Int )",
        "( _ BitVec 8 )",
        "( _ S 1 )",
        "( Pair Int )",
        "0",
        "1",
        "3",
        "1048576",
        "99999999999999999999",
        "Real",
        "Int",
        "Bool",
        "S",
        "|S|",
        "T",
        "Foo",
        "Colour",
        "x",
        "|x|",
        "y",
        "and",
        ":k",
        "\"s\"",
        "declare-fun",
        "push",
        "reset",
        "chekc-sat",
        "get-value",
        "minimize",
    ];
    let mut rng = XorShift(0x2545_f491_4f6c_dd1d);
    let mut codes: HashMap<&str, usize> = HashMap::new();
    for _ in 0..7_500 {
        let mut script: Vec<&str> = Vec::new();
        for _ in 0..2 + rng.below(7) {
            let mut command: Vec<&str> = COMMANDS[rng.below(19) as usize].split(' ').collect();
            if rng.below(2) == 0 {
                let i = rng.below(command.len() as u64) as usize;
                let j = rng.below(command.len() as u64) as usize;
                let word = WORDS[rng.below(34) as usize];
                match rng.below(5) {
                    0 => drop(command.remove(i)),
                    1 => command.insert(i, word),
                    2 => command[i] = word,
                    3 => command.swap(i, j),
                    _ => command.insert(i, command[j]),
                }
            }
            script.extend(command);
        }
        let script = script.join(" ");
        if let Err(error) = SmtSession::default().run_script(&script) {
            if matches!(error.reason, Refusal::Read(_)) {
                continue;
            }
            // The reader here follows a script up to its first mistake.
            if let Some(code) = what_it_says_is_so(&script, &alone(&error, 0)) {
                *codes.entry(code).or_default() += 1;
            }
        }
    }
    for code in [
        "command-shape",
        "unsupported-command",
        "unknown-command",
        "unsupported-type",
        "unknown-type",
        "name-taken",
        "reserved-name",
        "nothing-to-pop",
        "push-levels",
        "no-model",
    ] {
        assert!(
            codes.get(code).is_some_and(|&n| n >= 1),
            "{code}: {codes:?}"
        );
    }
}

#[test]
fn a_left_out_command_that_has_a_way_around_says_it() {
    let answers = "remove it; the solver prints only the answers of `check-sat` and `get-model`";
    let reset = "start a new script, or put the commands to undo between `(push 1)` and `(pop 1)`";
    let assertions = "put the assertions to undo between `(push 1)` and `(pop 1)`";
    for (command, help) in [
        ("(echo \"done\")", answers),
        ("(get-info :reason-unknown)", answers),
        ("(get-option :produce-models)", answers),
        ("(reset)", reset),
        ("(reset-assertions)", assertions),
    ] {
        let error = refuse(&format!("(check-sat) {command}"));
        assert_eq!(error.report.diagnostics[0].code, "unsupported-command");
        assert_eq!(said(&error)[2], help, "{command}");
    }
}

#[test]
fn a_command_with_parts_it_does_not_take_is_refused() {
    let assume = "assert the assumptions and run `check-sat` between `(push 1)` and `(pop 1)`";
    for (command, message, label, help) in [
        (
            "()",
            "a command must start with its name",
            "these brackets are empty",
            "",
        ),
        (
            "(check-sat p)",
            "`check-sat` takes no arguments, but 1 is given",
            "",
            assume,
        ),
        (
            "(check-sat (not p) 1)",
            "`check-sat` takes no arguments, but 2 are given",
            "",
            assume,
        ),
        (
            "(get-model p)",
            "`get-model` takes no arguments, but 1 is given",
            "",
            "",
        ),
        (
            "(exit 1 2)",
            "`exit` takes no arguments, but 2 are given",
            "",
            "",
        ),
        (
            "(set-logic)",
            "`set-logic` needs a logic",
            "the logic is missing",
            "",
        ),
        (
            "(set-logic QF_LIA QF_UF)",
            "`set-logic` takes 1 logic, but 2 are given",
            "",
            "",
        ),
        (
            "(set-info)",
            "`set-info` needs a keyword and a value",
            "the keyword and the value are missing",
            "",
        ),
        (
            "(set-info :status sat unsat)",
            "`set-info` takes a keyword and a value, but 3 parts are given",
            "",
            "",
        ),
        (
            "(set-option)",
            "`set-option` needs a keyword and a value",
            "the keyword and the value are missing",
            "",
        ),
        (
            "(set-option :global-declarations)",
            "`set-option` needs a keyword and a value",
            "the value is missing",
            "",
        ),
        (
            "(set-option :global-declarations true false)",
            "`set-option` takes a keyword and a value, but 3 parts are given",
            "",
            "",
        ),
        (
            "(push 1 1)",
            "`push` takes 1 number, but 2 are given",
            "",
            "",
        ),
        ("(pop 0 0)", "`pop` takes 1 number, but 2 are given", "", ""),
    ] {
        let script = format!("(declare-const p Bool) (assert (not p)) (check-sat) {command}");
        let error = refuse(&script);
        assert_eq!(
            error.report.diagnostics[0].code, "command-shape",
            "{command}"
        );
        assert_eq!(said(&error), [message, label, help], "{command}");
        assert_eq!(marked(&script, &error), command);
        assert_eq!(error.report.output, "sat\n", "{command}");
    }
    for (script, part) in [
        ("(set-info status sat)", "status"),
        ("(set-option 1 true)", "1"),
    ] {
        let error = refuse(script);
        let message = format!(
            "`{}` takes a keyword, not `{part}`",
            &script[1..script.find(' ').unwrap()]
        );
        assert_eq!(said(&error)[0], message);
        assert_eq!(marked(script, &error), part);
    }
}

#[test]
fn logics_notes_and_options_keep_any_value() {
    let script = "(set-logic ALL) (set-logic 7) (set-logic (a b)) (set-info :status) \
                  (set-info :source |any text|) (set-info :x (1 2 (\"three\"))) \
                  (set-option :produce-models) (set-option :random-seed 1.5) (check-sat) (exit)";
    let lines = SmtSession::default().run_script(script);
    assert_eq!(lines.unwrap(), ["sat"]);
}
