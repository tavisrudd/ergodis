use super::super::super::{SmtError, SmtSession};
use super::super::commands::tests::{items, Item};
use super::super::tests::{marked, refuse, STEPS};
use super::FIRST_LINE;
use crate::test_cnf::XorShift;
use ergodis_report::Place;
use std::collections::HashMap;

const GLOBAL: &str = "(set-option :global-declarations true)";

/// The first line of a report, and each second place with what is said of it.
fn told<'a>(script: &'a str, error: &'a SmtError) -> (&'a str, Vec<(usize, &'a str, &'a str)>) {
    let diagnostic = &error.report.diagnostics[0];
    let second = diagnostic.related.iter().map(|related| {
        let Place::Span(span) = &related.place else {
            panic!("{script}: not a place in a script");
        };
        assert!(script.is_ascii() && (span.line, span.end_line) == (1, 1));
        let (start, end) = (span.column - 1, span.end_column - 1);
        (start, &script[start..end], &*related.message)
    });
    (&diagnostic.message, second.collect())
}

/// Each row: a script whose last command is refused, the marked part, the
/// first line, and the second place with the text before it. `~` starts it.
#[test]
fn a_value_of_the_wrong_type_is_named_with_what_fixed_the_type() {
    for (script, part, message, why) in [
        // Only a declaration that the name refers to is marked.
        (
            "(declare-const ~x Int) (assert (let ((y 1)) (and true x)))",
            "x",
            "`and` needs Bool, but `x` is Int",
            "declared here",
        ),
        (
            "(declare-const x Int) (define-fun h ((x Int)) Bool (not x))",
            "x",
            "`not` needs Bool, but `x` is Int",
            "",
        ),
        (
            "(declare-const x Int) (assert (or (let ((x 1)) x) true))",
            "(let ((x 1)) x)",
            "`or` needs Bool, but `(let ((x 1)) x)` is Int",
            "",
        ),
        // The name is hidden beside this part, and not in it.
        (
            "(declare-const ~x Int) (assert (or (let ((x true)) x) x))",
            "x",
            "`or` needs Bool, but `x` is Int",
            "declared here",
        ),
        (
            "(declare-fun ~|a b| () Bool) (assert (< 1 |a b|))",
            "|a b|",
            "`<` needs Int, but `|a b|` is Bool",
            "declared here",
        ),
        (
            "(assert (< 1 true))",
            "true",
            "`<` needs Int, but `true` is Bool",
            "",
        ),
        (
            "(assert (not 5))",
            "5",
            "`not` needs Bool, but `5` is Int",
            "",
        ),
        (
            "(push 1) (declare-const x Int) (pop 1) (declare-const ~x Bool) (assert (< x 1))",
            "x",
            "`<` needs Int, but `x` is Bool",
            "declared here",
        ),
        (
            "(declare-const x Int) (assert (=> true (! x :named n) true))",
            "(! x :named n)",
            "`=>` needs Bool, but `(! x :named n)` is Int",
            "",
        ),
        // The first argument, also when a later one is wrong.
        (
            "(declare-const x Int) (assert (distinct ~3 x 4 true))",
            "true",
            "`distinct` compares values of one type, but `3` is Int and `true` is Bool",
            "this is Int",
        ),
        (
            "(declare-const x Int) (assert (ite (! x :named n) true false))",
            "(! x :named n)",
            "the condition of `ite` must be Bool, but `(! x :named n)` is Int",
            "",
        ),
        (
            "(assert (ite true ~(= 1 2) (- 1)))",
            "(- 1)",
            "the two results of `ite` have different types: Bool and Int",
            "this is Bool",
        ),
        (
            "(declare-const x Int) (assert x)",
            "x",
            "`assert` needs a Bool, but this is Int",
            "",
        ),
        (
            "(define-fun |a b| () ~Int (< 1 2))",
            "(< 1 2)",
            "`|a b|` is declared to return Int, but its body is Bool",
            "declared here",
        ),
        (
            "(define-fun g ((Int Bool)) ~Int (! Int :named n))",
            "(! Int :named n)",
            "`g` is declared to return Int, but its body is Bool",
            "declared here",
        ),
        // Parameters: the one for this argument, after its name if it has one.
        (
            "(declare-fun f (~Int) Bool) (assert (f true))",
            "true",
            "`f` needs Int, but `true` is Bool",
            "declared here",
        ),
        (
            "(declare-fun f (Int Int ~Bool Int) Bool) (assert (f 1 2 3 4))",
            "3",
            "`f` needs Bool as argument 3, but `3` is Int",
            "declared here",
        ),
        (
            "(define-fun f ((Int Bool) (b ~Int)) Bool Int) (assert (f true true))",
            "true",
            "`f` needs Int as argument 2, but `true` is Bool",
            "declared here",
        ),
        (
            "(declare-const b Bool) (declare-fun f (~Int) Bool) (assert (f b))",
            "b",
            "`f` needs Int, but `b` is Bool",
            "declared here",
        ),
        (
            "(declare-fun || (~Int) Bool) (assert (|| true))",
            "true",
            "`||` needs Int, but `true` is Bool",
            "declared here",
        ),
        (
            "(push 1) (declare-fun f (Bool) Bool) (pop 1) (declare-fun f (~Int) Bool) (assert (f true))",
            "true",
            "`f` needs Int, but `true` is Bool",
            "declared here",
        ),
        (
            "(push 1) (set-option :global-declarations true) (declare-fun f (~Int) Bool) (pop 1) (assert (f true))",
            "true",
            "`f` needs Int, but `true` is Bool",
            "declared here",
        ),
        (
            "(declare-sort x 0) (declare-const ~x Int) (assert (not x))",
            "x",
            "`not` needs Bool, but `x` is Int",
            "declared here",
        ),
        // A function is written as it is where it is used.
        (
            "(define-fun |f| ((v ~Int)) Bool true) (assert (f true))",
            "true",
            "`f` needs Int, but `true` is Bool",
            "declared here",
        ),
        (
            "(declare-fun f (Int ~Int) Bool) (assert (|f| 1 true))",
            "true",
            "`|f|` needs Int as argument 2, but `true` is Bool",
            "declared here",
        ),
        (
            "(define-fun ~as ((v Int)) Int v) (assert (as 1 2))",
            "(as 1 2)",
            "`as` takes 1 argument, but 2 are given",
            "declared here",
        ),
        // The words of forms are only names in these places.
        (
            "(declare-const ~assert Int) (assert (and assert true))",
            "assert",
            "`and` needs Bool, but `assert` is Int",
            "declared here",
        ),
        (
            "(assert (let ((let 1)) (and let true)))",
            "let",
            "`and` needs Bool, but `let` is Int",
            "",
        ),
        (
            "(assert (let ((let (and 1 true))) true))",
            "1",
            "`and` needs Bool, but `1` is Int",
            "",
        ),
        (
            "(assert (let ((= (= ~1 true))) true))",
            "true",
            "`=` compares values of one type, but `1` is Int and `true` is Bool",
            "this is Int",
        ),
        (
            "(assert (let ((! (ite true ~1 false))) true))",
            "false",
            "the two results of `ite` have different types: Int and Bool",
            "this is Int",
        ),
        (
            "(assert (let ((ite 1)) (= ~true ite)))",
            "ite",
            "`=` compares values of one type, but `true` is Bool and `ite` is Int",
            "this is Bool",
        ),
        (
            "(declare-fun ~f (Int) Bool) (assert (f 1 2))",
            "(f 1 2)",
            "`f` takes 1 argument, but 2 are given",
            "declared here",
        ),
        (
            "(assert (=> true))",
            "(=> true)",
            "`=>` takes at least 2 arguments, but 1 is given",
            "",
        ),
        (
            "(assert (ite true false))",
            "(ite true false)",
            "`ite` takes 3 arguments, but 2 are given",
            "",
        ),
    ] {
        let at = script.find('~');
        let script = &script.replacen('~', "", 1);
        let error = refuse(script);
        let (said, second) = told(script, &error);
        assert_eq!((marked(script, &error), said), (part, message), "{script}");
        let second: Vec<_> = second.iter().map(|&(at, _, why)| (at, why)).collect();
        let expected: Vec<_> = at.map(|at| (at, why)).into_iter().collect();
        assert_eq!(second, expected, "{script}");
    }
}

#[test]
fn a_declaration_in_an_earlier_script_is_not_marked() {
    let declare =
        "(declare-const x Int) (declare-fun f (Int Int) Bool) (define-fun g ((v Int)) Bool true)";
    for (term, message) in [
        ("(not x)", "`not` needs Bool, but `x` is Int"),
        (
            "(f 1 true)",
            "`f` needs Int as argument 2, but `true` is Bool",
        ),
        ("(g true)", "`g` needs Int, but `true` is Bool"),
        ("(f 1)", "`f` takes 2 arguments, but 1 is given"),
        ("(|f| 1)", "`|f|` takes 2 arguments, but 1 is given"),
        ("(|g| true)", "`|g|` needs Int, but `true` is Bool"),
    ] {
        let mut session = SmtSession::default();
        session.run_script(declare).unwrap();
        // Long enough to reach the place of the declaration.
        let script = format!("(set-info :a ({})) (assert {term})", "a ".repeat(60));
        let error = session.run_script(&script).unwrap_err();
        assert_eq!(told(&script, &error), (message, vec![]), "{script}");
    }
}

/// A name in the body of a function can change its type or its number of
/// arguments after the definition. The part of the body and the new
/// declaration are marked, unless another script holds the body.
#[test]
fn a_mistake_inside_the_body_of_a_function_marks_the_part_and_the_declaration() {
    for (before, after, message, earlier, part, why, declared) in [
        (
            "(declare-fun c (Int) Int)",
            "(declare-fun c (Int Int) Int)",
            "`c` takes 2 arguments, but 1 is given",
            "`c` takes 2 arguments, but 1 is given",
            "(c v)",
            "1 argument",
            "c",
        ),
        (
            "(declare-fun c (Int) Int)",
            "(declare-fun c (Bool) Int)",
            "`c` needs Bool, but `v` is Int",
            "`c` needs Bool, but one argument is Int",
            "v",
            "this is Int",
            "Bool",
        ),
        // Without a place for the name, it is written as a symbol.
        (
            "(declare-fun as (Int) Int)",
            "(declare-fun as (Int Int) Int)",
            "`as` takes 2 arguments, but 1 is given",
            "`|as|` takes 2 arguments, but 1 is given",
            "(as v)",
            "1 argument",
            "as",
        ),
        (
            "(declare-fun as (Int) Int)",
            "(declare-fun as (Bool) Int)",
            "`as` needs Bool, but `v` is Int",
            "`|as|` needs Bool, but one argument is Int",
            "v",
            "this is Int",
            "Bool",
        ),
    ] {
        let name = if before.contains(" as ") { "as" } else { "c" };
        let define =
            format!("(push 1) {before} {GLOBAL} (define-fun g ((v Int)) Int ({name} v)) (pop 1)");
        let script = format!("{define} {after} (assert (= (g 1) 1))");
        let error = refuse(&script);
        let (said, second) = told(&script, &error);
        assert_eq!(said, message, "{script}");
        let second: Vec<_> = second.iter().map(|&(_, text, why)| (text, why)).collect();
        assert_eq!(
            second,
            [(part, why), (declared, "declared here")],
            "{script}"
        );
        let mut session = SmtSession::default();
        session.run_script(&define).unwrap();
        let script = format!("{after} (assert (= (g 1) 1))");
        let error = session.run_script(&script).unwrap_err();
        assert_eq!(told(&script, &error), (earlier, vec![]), "{script}");
    }
}

/// The same or the same shown part of a name never stands for two types
/// without a word that tells them apart.
#[test]
fn two_types_of_one_name_are_told_apart() {
    let again = |name: &str, use_it: &str| {
        format!(
            "(push 1) (declare-sort {name} 0) {GLOBAL} (declare-const a {name}) \
             (declare-fun f ({name}) Bool) (pop 1) (declare-sort {name} 0) (declare-const b {name}) {use_it}"
        )
    };
    let long = "N".repeat(70);
    let [c, d] = ["c", "d"].map(|end| format!("{long}{end}"));
    let cut = format!("{}...", "N".repeat(60));
    for (script, message, label) in [
        (
            again("S", "(assert (= a b))"),
            "`=` compares values of one type, but `a` is S and `b` is another type named S".to_owned(),
            "another type named S",
        ),
        (
            again("|S T|", "(assert (f b))"),
            "`f` needs |S T|, but `b` is another type named |S T|".into(),
            "another type named |S T|",
        ),
        (
            again("S", "(assert (= a (ite true a b)))"),
            "the two results of `ite` have different types: S and another type named S".into(),
            "another type named S",
        ),
        (
            again("S", "(define-fun g () S a)"),
            "`g` is declared to return S, but its body is another type named S".into(),
            "another type named S",
        ),
        (
            format!("(declare-sort {c} 0) (declare-sort {d} 0) (declare-const a {c}) (declare-const b {d}) (assert (= a b))"),
            format!("`=` compares values of one type, but is given {cut} and another type named {cut}"),
            "another type named NNN",
        ),
    ] {
        let error = refuse(&script);
        assert_eq!(told(&script, &error).0, message, "{script}");
        let told = error.report.diagnostics[0].label.clone().unwrap();
        assert!(told.starts_with(&format!("this is {label}")), "{script}");
    }
}

/// A first line is one line, whatever the script has in the part.
#[test]
fn a_quoted_part_loses_its_line_breaks() {
    for (script, message) in [
        (
            "(assert (not (+ 1\n 2)))",
            "`not` needs Bool, but `(+ 1  2)` is Int",
        ),
        (
            "(assert (= (+ 1\n2) true))",
            "`=` compares values of one type, but `(+ 1 2)` is Int and `true` is Bool",
        ),
    ] {
        assert_eq!(refuse(script).report.diagnostics[0].message, message);
    }
}

/// Quoting the parts must not make the first line too long.
#[test]
fn a_first_line_quotes_its_parts_only_while_it_is_short() {
    let name = |length: usize| "n".repeat(length);
    // The sentence has 50 characters besides the name.
    for (length, quoted) in [(49, true), (50, false)] {
        let script = format!(
            "(declare-const {0} Int) (assert (ite {0} true true))",
            name(length)
        );
        let error = refuse(&script);
        let message = told(&script, &error).0;
        let part = match quoted {
            true => format!("`{}`", name(length)),
            false => "this one".to_owned(),
        };
        let expected = format!("the condition of `ite` must be Bool, but {part} is Int");
        assert_eq!(message, expected);
        assert!(message.len() < FIRST_LINE);
        // One character more would make it as long as the limit.
        assert!(!quoted || message.len() + 1 == FIRST_LINE, "{message}");
    }
    let long = format!("(+ 1 {})", "2 ".repeat(40));
    for (script, message) in [
        (
            format!(
                "(declare-fun {0} (Int Bool) Bool) (assert ({0} 1 {long}))",
                name(40)
            ),
            format!(
                "`{}` needs Bool as argument 2, but this one is Int",
                name(40)
            ),
        ),
        (
            format!(
                "(declare-fun {0} (Bool) Bool) (assert ({0} {long}))",
                name(40)
            ),
            format!("`{}` needs Bool, but one argument is Int", name(40)),
        ),
        (
            format!("(define-fun {} () Bool 1)", name(70)),
            "a function is declared to return Bool, but its body is Int".to_owned(),
        ),
    ] {
        assert_eq!(told(&script, &refuse(&script)).0, message, "{script}");
    }
    // Characters count, not bytes.
    let name = "\u{e9}".repeat(30);
    let error = refuse(&format!(
        "(declare-const |{name}| Int) (assert (ite |{name}| true true))"
    ));
    let message = &error.report.diagnostics[0].message;
    assert!(
        message.contains(&format!("but `|{name}|` is Int")),
        "{message}"
    );
}

/// The report walks the command a fixed number of times, whatever its form.
#[test]
fn the_work_of_explaining_a_type_grows_only_with_its_command() {
    let steps = |script: &str| {
        STEPS.set(0);
        refuse(script);
        STEPS.get()
    };
    for (start, repeated, middle, end) in [
        ("(assert (and ", "true ", "1", ")"),
        ("(assert (= ", "1 ", "true", ")"),
        ("(assert ", "(not ", "1", ""),
        ("(assert ", "(! ", "(= 1 true)", ""),
    ] {
        let script = |count: usize| {
            let close = match repeated {
                "(not " => ")",
                "(! " => " :a)",
                _ => "",
            };
            let (open, close) = (repeated.repeat(count), close.repeat(count));
            format!("{start}{open}{middle}{close}{end})")
        };
        let (small, large) = (steps(&script(1_000)), steps(&script(8_000)));
        let length = script(8_000).len() as u32;
        assert!(
            large < 9 * small && large < 2 * length,
            "{repeated}: {small} {large}"
        );
    }
}

/// A type by its name and its place among all that were declared.
type Type = (String, usize);

/// What a name of the script means, read by this test alone.
#[derive(Clone)]
struct Meaning {
    /// The types of its arguments, and where this script writes each.
    parameters: Vec<(Type, usize, String)>,
    result: Type,
    /// The script that declares it, and where.
    declared: (usize, usize),
}

/// The names of a session, from the rules of SMT-LIB 2.7 for declarations.
#[derive(Clone, Default)]
struct World {
    types: HashMap<String, Type>,
    names: HashMap<String, Meaning>,
    /// What each open level takes back: whether it is a type, and its name.
    levels: Vec<Vec<(bool, String)>>,
    global: bool,
    count: usize,
    script: usize,
}

fn int() -> Type {
    ("Int".into(), 0)
}

fn bool() -> Type {
    ("Bool".into(), 0)
}

impl World {
    fn sort(&self, name: &str) -> Type {
        match name {
            "Int" => int(),
            "Bool" => bool(),
            name => self.types[name].clone(),
        }
    }

    /// Read a command that was accepted.
    fn run(&mut self, command: &Item) {
        let args = &command.items[1..];
        let name = args.first().and_then(|name| name.name());
        let name = name.unwrap_or_default().to_owned();
        let parameters: Vec<_> = match command.items[0].text {
            "push" => return self.levels.push(Vec::new()),
            "pop" => {
                for (is_type, name) in self.levels.pop().unwrap() {
                    match is_type {
                        true => drop(self.types.remove(&name)),
                        false => drop(self.names.remove(&name)),
                    }
                }
                return;
            }
            "set-option" => {
                self.global = args[1].text == "true";
                return;
            }
            "declare-sort" => {
                self.count += 1;
                self.types.insert(name.clone(), (name.clone(), self.count));
                return self.note(true, name);
            }
            "declare-const" => Vec::new(),
            "declare-fun" => args[1].items.iter().collect(),
            "define-fun" => args[1].items.iter().map(|pair| &pair.items[1]).collect(),
            _ => return,
        };
        let typed = |sort: &&Item| (self.sort(sort.text), sort.start, sort.text.to_owned());
        let meaning = Meaning {
            parameters: parameters.iter().map(typed).collect(),
            result: self.sort(args[if args.len() == 2 { 1 } else { 2 }].text),
            declared: (self.script, args[0].start),
        };
        self.names.insert(name.clone(), meaning);
        self.note(false, name);
    }

    fn note(&mut self, is_type: bool, name: String) {
        if let Some(level) = self.levels.last_mut().filter(|_| !self.global) {
            level.push((is_type, name));
        }
    }

    /// The type of a well-typed term.
    fn type_of(&self, term: &Item, locals: &[(&str, Type)]) -> Option<Type> {
        if let Some(name) = term.name() {
            let local = locals.iter().rev().find(|(local, _)| *local == name);
            let global = self.names.get(name).filter(|m| m.parameters.is_empty());
            let built_in = matches!(name, "true" | "false").then(bool);
            let found = local.map(|(_, sort)| sort.clone());
            return found.or(global.map(|m| m.result.clone())).or(built_in);
        }
        if !term.is_list() {
            return Some(int());
        }
        let head = term.items.first()?.name()?;
        let given = &term.items[1..];
        match head {
            "let" => {
                let locals = self.inside(term, locals)?;
                return self.type_of(&given[1], &locals);
            }
            "!" => return self.type_of(&given[0], locals),
            _ => {}
        }
        let given: Option<Vec<_>> = given.iter().map(|arg| self.type_of(arg, locals)).collect();
        let (given, (least, most)) = (given?, self.counts(head));
        let fits = |(i, sort)| self.wants(head, i, &given) == Some(sort);
        let fit =
            (least..=most).contains(&given.len()) && given.iter().cloned().enumerate().all(fits);
        fit.then(|| match head {
            "+" | "-" | "*" => int(),
            "ite" => given[1].clone(),
            head => self.names.get(head).map_or(bool(), |m| m.result.clone()),
        })
    }

    /// The local names in the body of the `let` expression `term`.
    fn inside<'a>(
        &self,
        term: &Item<'a>,
        locals: &[(&'a str, Type)],
    ) -> Option<Vec<(&'a str, Type)>> {
        let value =
            |pair: &Item<'a>| Some((pair.items[0].name()?, self.type_of(&pair.items[1], locals)?));
        let bound: Option<Vec<_>> = term.items[1].items.iter().map(value).collect();
        Some([locals, &bound?].concat())
    }

    /// The fewest and the most arguments of `head`: the standard's, except
    /// that one argument is enough for `and`, `or`, `+` and `*`.
    fn counts(&self, head: &str) -> (usize, usize) {
        match head {
            "not" => (1, 1),
            "and" | "or" | "+" | "-" | "*" => (1, usize::MAX),
            "=>" | "=" | "distinct" | "<" | ">=" => (2, usize::MAX),
            "ite" => (3, 3),
            head => {
                let count = self.names[head].parameters.len();
                (count, count)
            }
        }
    }

    /// The type that argument `i` of `head` must have beside those `given`.
    fn wants(&self, head: &str, i: usize, given: &[Type]) -> Option<Type> {
        Some(match (head, i) {
            ("not" | "and" | "or" | "=>", _) | ("ite", 0) => bool(),
            ("+" | "-" | "*" | "<" | ">=", _) => int(),
            ("=" | "distinct", _) => given[0].clone(),
            ("ite", _) => given[1].clone(),
            (head, i) => self.names[head].parameters.get(i)?.0.clone(),
        })
    }

    /// What must be said of the refusal at byte `at` of `command`: the first
    /// line, the label, the marked part, and the second place.
    fn verdict<'a>(&self, command: &Item<'a>, at: usize) -> Verdict<'a> {
        let (mut list, mut index, mut locals) = (command, 1, Vec::new());
        if command.items[0].text == "define-fun" {
            let pairs = command.items[2].items.iter();
            let typed = |p: &Item<'a>| (p.items[0].name().unwrap(), self.sort(p.items[1].text));
            (index, locals) = (4, pairs.map(typed).collect());
        }
        let holds = |item: &Item| (item.start..item.start + item.text.len()).contains(&at);
        loop {
            let term = &list.items[index];
            if term.start == at || !term.is_list() {
                break; // The place of a name is after its bar.
            }
            let inner = term.items.iter().position(holds).unwrap();
            (list, index) = match (term.items[0].text, inner) {
                ("let", 1) => (
                    term.items[1].items.iter().find(|pair| holds(pair)).unwrap(),
                    1,
                ),
                ("let", _) => {
                    locals = self.inside(term, &locals).unwrap();
                    (term, inner)
                }
                _ => (term, inner),
            };
        }
        self.say(command, list, index, &locals)
    }

    fn say<'a>(
        &self,
        command: &Item<'a>,
        list: &Item<'a>,
        index: usize,
        locals: &[(&'a str, Type)],
    ) -> Verdict<'a> {
        let item = &list.items[index];
        let quote = |item: &Item| match item.text.len() {
            0..=60 => format!("`{}`", item.text),
            _ => format!("`{}...`", &item.text[..60]),
        };
        let verdict = |code, long: String, short: String, label, second| Verdict {
            code,
            message: if long.len() < 100 { long } else { short },
            label,
            part: item.text,
            second,
        };
        let Some(found) = self.type_of(item, locals) else {
            // The arguments are right, so their number is not.
            let head = item.items[0].name().unwrap();
            let given = item.items.len() - 1;
            let (least, most) = self.counts(head);
            assert!(!(least..=most).contains(&given), "{}", item.text);
            let plural = |n: usize| format!("{n} argument{}", if n == 1 { "" } else { "s" });
            let bound = if most == usize::MAX { "at least " } else { "" };
            let are = if given == 1 { "is" } else { "are" };
            let message = format!(
                "`{head}` takes {bound}{}, but {given} {are} given",
                plural(least)
            );
            let second = self.here(head).map(|at| (at, "declared here".to_owned()));
            return verdict(
                "argument-count",
                message.clone(),
                message,
                plural(given),
                second,
            );
        };
        let of = |wanted: &Type| match found.0 == wanted.0 && found != *wanted {
            true => format!("another type named {}", found.0),
            false => found.0.clone(),
        };
        if std::ptr::eq(list, command) {
            let (message, wanted, second) = match command.items[0].text {
                "assert" => (
                    "`assert` needs a Bool, but this is ".to_owned(),
                    bool(),
                    None,
                ),
                _ => {
                    let result = &command.items[3];
                    let wanted = self.sort(result.text);
                    let name = quote(&command.items[1]);
                    let message = format!(
                        "{name} is declared to return {}, but its body is ",
                        wanted.0
                    );
                    (
                        message,
                        wanted,
                        Some((result.start, "declared here".to_owned())),
                    )
                }
            };
            assert_ne!(found, wanted);
            let message = format!("{message}{}", of(&wanted));
            return verdict(
                "type-mismatch",
                message.clone(),
                message,
                format!("this is {}", of(&wanted)),
                second,
            );
        }
        let head = list.items[0].name().unwrap();
        let given: Vec<_> = list.items[1..]
            .iter()
            .map(|arg| self.type_of(arg, locals).unwrap())
            .collect();
        let wanted = self.wants(head, index - 1, &given).unwrap();
        assert_ne!(found, wanted, "{}", list.text);
        let (found, part) = (of(&wanted), quote(item));
        let first = |i: usize| Some((list.items[i].start, format!("this is {}", wanted.0)));
        let label = format!("this is {found}");
        let name = item
            .name()
            .filter(|name| !locals.iter().any(|(local, _)| local == name));
        let declared = name.and_then(|name| self.here(name));
        let declared = declared.map(|at| (at, "declared here".to_owned()));
        let (head_text, wanted_name) = (format!("`{head}`"), &wanted.0);
        match head {
            "ite" if index == 1 => {
                let text = "the condition of `ite` must be Bool, but";
                verdict(
                    "type-mismatch",
                    format!("{text} {part} is {found}"),
                    format!("{text} this one is {found}"),
                    label,
                    None,
                )
            }
            "ite" => {
                let text = format!(
                    "the two results of `ite` have different types: {wanted_name} and {found}"
                );
                verdict("type-mismatch", text.clone(), text, label, first(2))
            }
            "=" | "distinct" => {
                let text = format!("{head_text} compares values of one type, but");
                let long = format!(
                    "{text} {} is {wanted_name} and {part} is {found}",
                    quote(&list.items[1])
                );
                verdict(
                    "type-mismatch",
                    long,
                    format!("{text} is given {wanted_name} and {found}"),
                    label,
                    first(1),
                )
            }
            head if self.names.contains_key(head) => {
                let function = &self.names[head];
                let (ordinal, other) = match function.parameters.len() {
                    1 => (String::new(), "one argument"),
                    _ => (format!(" as argument {index}"), "this one"),
                };
                let text = format!("{head_text} needs {wanted_name}{ordinal}, but");
                let second = self.here(head).map(|_| {
                    let (_, at, text) = &function.parameters[index - 1];
                    assert_eq!(*text, wanted.0);
                    (*at, "declared here".to_owned())
                });
                verdict(
                    "argument-type",
                    format!("{text} {part} is {found}"),
                    format!("{text} {other} is {found}"),
                    label,
                    second,
                )
            }
            _ => {
                let text = format!("{head_text} needs {wanted_name}, but");
                verdict(
                    "type-mismatch",
                    format!("{text} {part} is {found}"),
                    format!("{text} one argument is {found}"),
                    label,
                    declared,
                )
            }
        }
    }

    /// Where this script declares the name in scope.
    fn here(&self, name: &str) -> Option<usize> {
        let (script, at) = self.names.get(name)?.declared;
        (script == self.script).then_some(at)
    }
}

#[derive(Debug, PartialEq)]
struct Verdict<'a> {
    code: &'static str,
    message: String,
    label: String,
    part: &'a str,
    second: Option<(usize, String)>,
}

/// Writes commands that are accepted, and formulas with a few mistakes of type
/// and number.
struct Writer {
    rng: XorShift,
    world: World,
}

impl Writer {
    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.rng.below(of.len() as u64) as usize]
    }

    fn sort(&mut self) -> String {
        let known = self.world.types.contains_key("S");
        let sorts = if known { 3 } else { 2 };
        ["Int", "Bool", "S"][self.rng.below(sorts) as usize].to_owned()
    }

    fn term(&mut self, want: &str, depth: u32, locals: &[(&'static str, String)]) -> String {
        let want = match self.rng.below(14) {
            0 => &self.sort(),
            _ => want,
        };
        let hidden = |name: &str| locals.iter().any(|(local, _)| *local == name);
        let fits = |(name, meaning): (&String, &Meaning), constant: bool| {
            let found = meaning.result.0 == want && meaning.parameters.is_empty() == constant;
            (found && !hidden(name)).then(|| name.clone())
        };
        let world = &self.world;
        let mut functions: Vec<_> = world.names.iter().filter_map(|n| fits(n, false)).collect();
        // The order of a map is not the same in every run.
        functions.sort();
        if depth == 0 {
            let mut names: Vec<_> = world.names.iter().filter_map(|n| fits(n, true)).collect();
            names.sort();
            names.extend(names.clone().iter().map(|name| format!("|{name}|")));
            let nearest = |name| locals.iter().rev().find(|(local, _)| *local == name);
            let here = locals
                .iter()
                .filter(|(name, sort)| sort == want && nearest(*name).unwrap().1 == want);
            names.extend(here.map(|(name, _)| name.to_string()));
            match want {
                "Int" => names.extend(["1", "7"].map(str::to_owned)),
                "Bool" => names.extend(["true", "false"].map(str::to_owned)),
                _ if names.is_empty() => names.push("3".into()),
                _ => {}
            }
            return names[self.rng.below(names.len() as u64) as usize].clone();
        }
        let depth = depth - 1;
        let (head, mut sorts): (String, Vec<String>) = match self.rng.below(8) {
            0 => {
                const LOCALS: [&str; 10] =
                    ["x", "f", "let", "!", "ite", "and", "=", "assert", "as", "v"];
                let (a, sort) = (self.one(&LOCALS), self.sort());
                let b = self.one(&LOCALS.map(|name| if name == a { "w" } else { name }));
                let (first, second) = (
                    self.term(&sort, depth, locals),
                    self.term("Int", depth, locals),
                );
                let inner = [locals, &[(a, sort), (b, "Int".into())]].concat();
                // A mistake may have given the names other types, so these
                // are only what the writer aims at.
                let body = self.term(want, depth, &inner);
                return format!("( let ( ( {a} {first} ) ( {b} {second} ) ) {body} )");
            }
            1 => return format!("( ! {} :named n )", self.term(want, depth, locals)),
            2 => ("ite".into(), vec!["Bool".into(), want.into(), want.into()]),
            3 | 4 if !functions.is_empty() => {
                let name = functions[self.rng.below(functions.len() as u64) as usize].clone();
                let parameters = &self.world.names[&name].parameters;
                let sorts = parameters.iter().map(|(sort, ..)| sort.0.clone()).collect();
                (name, sorts)
            }
            _ => match want {
                "Int" => (self.one(&["+", "-"]).into(), vec!["Int".into(); 2]),
                "Bool" => {
                    let head = self.one(&["not", "and", "or", "=>", "=", "distinct", "<", ">="]);
                    let sort = match head {
                        "<" | ">=" => "Int".into(),
                        "=" | "distinct" => self.sort(),
                        _ => "Bool".into(),
                    };
                    (head.into(), vec![sort; if head == "not" { 1 } else { 2 }])
                }
                _ => return self.term(want, 0, locals),
            },
        };
        match self.rng.below(20) {
            0 => drop(sorts.pop()),
            1 => sorts.extend(sorts.last().cloned()),
            _ => {}
        }
        let args: String = sorts
            .iter()
            .map(|sort| self.term(sort, depth, locals) + " ")
            .collect();
        format!("( {head} {args})")
    }

    fn command(&mut self) -> String {
        const NAMES: [&str; 8] = ["x", "y", "c", "assert", "as", "f", "g", "forall"];
        let name = self.one(&NAMES);
        let free = !self.world.names.contains_key(name);
        let (a, b, c) = (self.sort(), self.sort(), self.sort());
        let depth = 1 + self.rng.below(3) as u32;
        match self.rng.below(16) {
            0 => "( push 1 )".into(),
            1 if !self.world.levels.is_empty() => "( pop 1 )".into(),
            2 => format!(
                "( set-option :global-declarations {} )",
                self.one(&["true", "false"])
            ),
            3 | 4 if !self.world.types.contains_key("S") => "( declare-sort S 0 )".into(),
            5..8 if free => format!("( declare-const {name} {a} )"),
            8 | 9 if free => format!("( declare-fun {name} ( {a} {b} ) {c} )"),
            10 if free => format!("( declare-fun {name} ( {a} ) Bool )"),
            11 | 12 if free => {
                let parameter = self.one(&["v", "let", "=", "x", "assert", "!", "ite"]);
                let locals = [(parameter, a.clone()), ("w", b.clone())];
                let body = self.term(&c, depth, &locals);
                format!("( define-fun {name} ( ( {parameter} {a} ) ( w {b} ) ) {c} {body} )")
            }
            _ => format!("( assert {} )", self.term("Bool", depth, &[])),
        }
    }
}

const TWINS: [&str; 8] = [
    "( push 1 )",
    "( declare-sort S 0 )",
    "( set-option :global-declarations true )",
    "( declare-const x S )",
    "( declare-fun f ( S ) Bool )",
    "( pop 1 )",
    "( declare-sort S 0 )",
    "( declare-const y S )",
];

/// Sessions of several scripts in which names come, go and change their types.
/// Each report is compared with the whole verdict of the test's own reading.
#[test]
fn what_is_said_of_a_type_or_a_count_is_so() {
    let mut writer = Writer {
        rng: XorShift(0x3c6e_f372_fe94_f82b),
        world: World::default(),
    };
    let mut said: HashMap<String, usize> = HashMap::new();
    for round in 0..550 {
        let mut session = SmtSession::default();
        let mut world = World::default();
        for number in 0..3 {
            world.script = number;
            writer.world = world.clone();
            let mut commands = Vec::new();
            // Some sessions start with constants of two types named S.
            let twins = match (round % 4, number) {
                (0, 0) => &TWINS[..],
                _ => &[],
            };
            for i in 0..12 {
                let command = twins
                    .get(i)
                    .map_or_else(|| writer.command(), |c| c.to_string());
                writer.world.run(&items(&command, &mut 0)[0]);
                commands.push(command);
            }
            let script = commands.join(" ");
            let result = session.run_script(&script);
            let commands = items(&script, &mut 0);
            let error = match result {
                Ok(_) => {
                    commands.iter().for_each(|command| world.run(command));
                    continue;
                }
                Err(error) => error,
            };
            let label = error.report.diagnostics[0].label.clone();
            if label.is_some_and(|label| label.starts_with("in the body of `")) {
                break;
            }
            let at = error.offset.unwrap() as usize;
            let index = commands
                .iter()
                .rposition(|command| command.start <= at)
                .unwrap();
            commands[..index]
                .iter()
                .for_each(|command| world.run(command));
            let diagnostic = &error.report.diagnostics[0];
            if matches!(
                diagnostic.code,
                "not-a-function" | "missing-arguments" | "unknown-symbol"
            ) {
                continue;
            }
            let verdict = world.verdict(&commands[index], at);
            let (message, second) = told(&script, &error);
            let found = Verdict {
                code: diagnostic.code,
                message: message.to_owned(),
                label: diagnostic.label.clone().unwrap(),
                part: marked(&script, &error),
                second: second.first().map(|&(at, _, why)| (at, why.to_owned())),
            };
            assert_eq!(found, verdict, "{script}");
            assert!(second.len() < 2 && diagnostic.help.is_none(), "{script}");
            let place = if second.is_empty() {
                "alone"
            } else {
                "with a second place"
            };
            for kind in [
                format!("{} {place}", diagnostic.code),
                message.split(' ').take(2).collect(),
            ] {
                *said.entry(kind).or_default() += 1;
            }
            for word in [
                "as argument 2",
                "another type named",
                "is given",
                "this one is",
            ] {
                *said.entry(word.into()).or_default() += usize::from(message.contains(word));
            }
        }
    }
    for kind in [
        "type-mismatch alone",
        "type-mismatch with a second place",
        "argument-type alone",
        "argument-type with a second place",
        "argument-count alone",
        "argument-count with a second place",
        "`assert`needs",
        "thecondition",
        "thetwo",
        "as argument 2",
        "another type named",
        "is given",
        "this one is",
    ] {
        assert!(said.get(kind).is_some_and(|&n| n >= 1), "{kind}: {said:?}");
    }
}
