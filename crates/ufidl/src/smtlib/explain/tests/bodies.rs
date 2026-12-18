//! Mistakes inside the bodies of defined functions: which use is marked, and
//! which part of which body.

use super::*;
use crate::test_cnf::XorShift;
use std::collections::HashMap;

/// A random expression, and where a script has it once it is written.
#[derive(Clone, Debug)]
struct Term {
    /// The whole text of a word, or nothing for a list.
    word: &'static str,
    items: Vec<Term>,
    range: Range<usize>,
}

impl Term {
    fn word(word: &'static str) -> Self {
        Self {
            word,
            items: Vec::new(),
            range: 0..0,
        }
    }

    fn list(items: Vec<Term>) -> Self {
        Self {
            items,
            ..Self::word("")
        }
    }

    /// The name, without the bars that can stand around it.
    fn name(&self) -> &'static str {
        self.word.trim_matches('|')
    }

    /// Append the text of this term to `script`, with gaps of every kind.
    fn write(&mut self, script: &mut String, rng: &mut XorShift) {
        let start = script.len();
        script.push_str(self.word);
        if self.word.is_empty() {
            script.push('(');
            for (i, item) in self.items.iter_mut().enumerate() {
                let gap = match rng.below(12) {
                    0 => " ; a (note | \"\n",
                    1 => "\n\t",
                    2 => "  ",
                    _ => " ",
                };
                // Names in bars and brackets need no space between them.
                let touching = script.ends_with([')', '|']) && rng.below(4) == 0;
                let touching = touching && item.word.is_empty();
                script.push_str(if i == 0 || touching { "" } else { gap });
                item.write(script, rng);
            }
            script.push_str(if rng.below(6) == 0 { " )" } else { ")" });
        }
        self.range = start..script.len();
    }

    /// This term and all in it, in the order of the text.
    fn all(&self) -> Vec<&Term> {
        let mut all = vec![self];
        for item in &self.items {
            all.extend(item.all());
        }
        all
    }
}

/// A defined function: its parameters, its body, and the script that has it.
#[derive(Clone)]
struct Defined {
    parameters: Vec<&'static str>,
    body: Term,
    script: usize,
    /// How many functions were defined before it.
    order: usize,
}

/// Where the first mistake of a formula is.
struct Found<'a> {
    part: &'a Term,
    /// The function whose body has it, and the use in the formula.
    inside: Option<(&'static str, Range<usize>)>,
}

/// The names that stand for a value that was removed, and for parameters and
/// `let` names that hide it.
const GONE: [&str; 2] = ["gone", "|gone|"];
const LOCALS: [&str; 8] = ["v", "w", "let", "!", "gone", "|gone|", "mod", "ite"];
const FUNCTIONS: [&str; 5] = ["f", "g", "|h|", "as", "|two words|"];

/// Find the first mistake as a person would who replaces each use by the body:
/// arguments come first, from the left, and then what they are given to.
fn first_mistake<'a>(
    term: &'a Term,
    locals: &[&str],
    functions: &'a HashMap<&str, Defined>,
    inside: Option<(&'static str, Range<usize>)>,
) -> Option<Found<'a>> {
    let found = |part| {
        Some(Found {
            part,
            inside: inside.clone(),
        })
    };
    let name = term.name();
    let Some((head, args)) = term.items.split_first() else {
        let gone = name == "gone" && !locals.contains(&"gone");
        return gone.then(|| found(term)).flatten();
    };
    let go = |term, locals: &[&str]| first_mistake(term, locals, functions, inside.clone());
    match head.name() {
        "let" => {
            let pairs = &args[0].items;
            let values = pairs.iter().find_map(|pair| go(&pair.items[1], locals));
            let bound: Vec<_> = pairs.iter().map(|pair| pair.items[0].name()).collect();
            values.or_else(|| go(&args[1], &[locals, &bound].concat()))
        }
        "!" => go(&args[0], locals),
        head_name => {
            if let Some(found) = args.iter().find_map(|arg| go(arg, locals)) {
                return Some(found);
            }
            if head_name == "mod" {
                return found(head);
            }
            let function = functions.get(head_name)?;
            // The use in the formula stays the one to mark.
            let used = inside.clone().map_or(term.range.clone(), |(_, used)| used);
            let inside = Some((head_name, used));
            first_mistake(&function.body, &function.parameters, functions, inside)
        }
    }
}

struct Writer {
    rng: XorShift,
    /// One place in this many has a mistake.
    mistakes: u64,
}

impl Writer {
    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.rng.below(of.len() as u64) as usize]
    }

    /// An expression of type Int that uses the given functions.
    fn term(
        &mut self,
        depth: u32,
        locals: &[&'static str],
        functions: &[(&'static str, usize)],
    ) -> Term {
        let wrong = self.rng.below(self.mistakes) == 0;
        if depth == 0 {
            return Term::word(match self.rng.below(3) {
                _ if wrong => self.one(&GONE),
                0 => self.one(&["0", "17", "x", "|x|"]),
                _ if locals.is_empty() => "x",
                _ => self.one(locals),
            });
        }
        let locals = |more: &[&'static str]| [locals, more].concat();
        let list = |words: &[&'static str], rest: Vec<Term>| {
            let words = words.iter().map(|word| Term::word(word));
            Term::list(words.chain(rest).collect())
        };
        let here = locals(&[]);
        let depth = depth - 1;
        if wrong {
            return list(
                &["mod"],
                vec![self.term(depth, &here, functions), Term::word("2")],
            );
        }
        match self.rng.below(9) {
            0 | 1 => {
                let first = self.one(&LOCALS);
                let mut names = vec![first];
                if self.rng.below(2) == 0 {
                    names.extend(["u"]);
                }
                let pairs = names.iter().map(|name| {
                    let value = self.term(depth, &here, functions);
                    list(&[*name], vec![value])
                });
                let pairs = Term::list(pairs.collect());
                let body = self.term(depth, &locals(&names), functions);
                list(&["let"], vec![pairs, body])
            }
            2 => {
                let mut items = vec![self.term(depth, &here, functions)];
                // Nothing reads these, so there is no mistake in them.
                match self.rng.below(4) {
                    0 => items.push(Term::word(":a")),
                    1 => items.extend([":a", "\"b) ; (\"", ":c", "1.5", ":d"].map(Term::word)),
                    2 => items.extend([":a", "#b01", ":b", "#xF"].map(Term::word)),
                    _ => {
                        items.extend([":named", "|a (note|", ":pattern"].map(Term::word));
                        items.push(list(&["mod", "gone"], vec![Term::list(Vec::new())]));
                    }
                }
                list(&["!"], items)
            }
            3 => {
                let [a, b, c, d] = [(); 4].map(|()| self.term(depth, &here, functions));
                list(&["ite"], vec![list(&["<"], vec![a, b]), c, d])
            }
            4..7 if !functions.is_empty() => {
                let (name, takes) = self.one(functions);
                let args = (0..takes).map(|_| self.term(depth, &here, functions));
                list(&[name], args.collect())
            }
            _ => {
                let args = (0..1 + self.rng.below(3)).map(|_| self.term(depth, &here, functions));
                list(&["+"], args.collect())
            }
        }
    }
}

/// Definitions over several scripts, some of them replaced after `pop`, and a
/// formula that uses them. `mistakes` is as in [`Writer`].
fn session(seed: u64, mistakes: u64) -> (Vec<String>, HashMap<&'static str, Defined>, Term) {
    let mut writer = Writer {
        rng: XorShift(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1),
        mistakes,
    };
    let mut scripts =
        vec!["(declare-const x Int) (push 1) (declare-const gone Int) (push 1)".to_owned()];
    let mut functions: HashMap<&'static str, Defined> = HashMap::new();
    // The first round is removed, and its names are defined again.
    for round in 0..2 {
        functions.clear();
        let mut known: Vec<(&'static str, usize)> = Vec::new();
        for (order, name) in FUNCTIONS.into_iter().enumerate() {
            if writer.rng.below(5) == 0 {
                continue;
            }
            if writer.rng.below(4) == 0 {
                scripts.push(String::new());
            }
            let count = 1 + writer.rng.below(2) as usize;
            let mut parameters = vec![writer.one(&LOCALS)];
            parameters.extend(["z"].into_iter().take(count - 1));
            let depth = writer.rng.below(4) as u32;
            let mut body = writer.term(depth, &parameters, &known);
            let script = scripts.len() - 1;
            let text = scripts.last_mut().unwrap();
            let pairs: String = parameters
                .iter()
                .map(|name| format!("({name} Int)"))
                .collect();
            text.push_str(&format!("\n(define-fun {name} ({pairs}) Int "));
            body.write(text, &mut writer.rng);
            text.push(')');
            known.push((name, count));
            let parameters = parameters
                .iter()
                .map(|name| name.trim_matches('|'))
                .collect();
            let defined = Defined {
                parameters,
                body,
                script,
                order,
            };
            functions.insert(name.trim_matches('|'), defined);
        }
        if round == 0 {
            let text = scripts.last_mut().unwrap();
            text.push_str(" (pop 1) (set-option :global-declarations true)");
        } else {
            scripts.last_mut().unwrap().push_str(" (pop 1)");
        }
    }
    let uses = functions.values();
    let mut uses: Vec<_> = uses
        .map(|f| (FUNCTIONS[f.order], f.parameters.len()))
        .collect();
    uses.sort_unstable();
    // Outside a body there is no mistake, so that a body is reached.
    writer.mistakes = u64::MAX;
    let depth = 1 + writer.rng.below(3) as u32;
    let mut formula = writer.term(depth, &[], &uses);
    let text = scripts.last_mut().unwrap();
    text.push_str("\n(assert (= 0 ");
    formula.write(text, &mut writer.rng);
    text.push_str("))");
    (scripts, functions, formula)
}

/// Each report marks the use and the part that replacing each use by its body
/// finds first.
#[test]
fn the_first_mistake_that_expanding_meets_is_marked_in_its_body() {
    let mut met: HashMap<&str, usize> = HashMap::new();
    for seed in 1..1_500 {
        let (scripts, functions, formula) = session(seed, 12);
        let (last, earlier) = scripts.split_last().unwrap();
        // A small script has the answer with and without remembered uses.
        let mut session = SmtSession::new(SmtOptions {
            simplify: seed % 2 == 0,
            ..SmtOptions::default()
        });
        for script in earlier {
            session.run_script(script).expect(script);
        }
        let result = session.run_script(last);
        let Some(found) = first_mistake(&formula, &[], &functions, None) else {
            result.expect(last);
            *met.entry("no mistake").or_default() += 1;
            continue;
        };
        let error = result.expect_err(last);
        let (function, used) = found.inside.expect("the formula itself has no mistake");
        let diagnostic = &error.report.diagnostics[0];
        let all = formula.all();
        let head = &all.iter().find(|term| term.range == used).unwrap().items[0];
        let direct = head.name() == function;
        // As the use has it, or as a symbol when the use is of another one.
        let name = match function {
            _ if direct => head.word,
            "as" => "|as|",
            "two words" => "|two words|",
            name => name,
        };
        let label = format!("in the body of `{name}`, which this uses");
        assert_eq!(diagnostic.label.as_deref(), Some(&*label), "{last}");
        assert_eq!(
            diagnostic.place,
            Some(place(last, used.clone()).into()),
            "{last}"
        );
        assert_eq!(error.offset, Some(used.start as u32), "{last}");
        let code = match found.part.name() {
            "gone" => "unknown-symbol",
            _ => "unsupported-operator",
        };
        assert_eq!(diagnostic.code, code, "{last}");
        let here = functions[function].script == scripts.len() - 1;
        let places: Vec<_> = diagnostic
            .related
            .iter()
            .map(|r| (&r.place, &*r.message))
            .collect();
        let part = Place::from(place(last, found.part.range.clone()));
        match here {
            true => assert_eq!(places, [(&part, "this part of the body")], "{last}"),
            false => assert_eq!(places, [], "{last}"),
        }
        assert!(diagnostic.help.is_none(), "{last}");
        // What was met: the place of the body, and how the use reaches it.
        *met.entry(if here { "here" } else { "earlier" })
            .or_default() += 1;
        *met.entry(if direct { "direct" } else { "through another" })
            .or_default() += 1;
        *met.entry(code).or_default() += 1;
    }
    assert!(met.len() == 7 && met.values().all(|&n| n > 25), "{met:?}");
}

/// The place in the script of each node of each body, and not only of those
/// that a mistake can stand at.
#[test]
fn each_node_of_a_body_is_found_where_the_script_has_it() {
    let mut nodes = 0;
    for seed in 1..3_000 {
        let (scripts, functions, _) = session(seed, u64::MAX);
        let (last, earlier) = scripts.split_last().unwrap();
        let mut session = SmtSession::default();
        for script in earlier {
            session.run_script(script).expect(script);
        }
        session.run_script(last).expect(last);
        let mut rd = Reader::with_capacity(last.len());
        rd.read(last.as_bytes()).unwrap();
        let (syms, macros) = (&session.syms, &session.templates.macros);
        for (name, function) in &functions {
            let sym = syms.find(name).unwrap();
            let found = defined_at(&rd, syms, sym);
            assert_eq!(
                found.is_some(),
                function.script == scripts.len() - 1,
                "{last}"
            );
            let Some((_, body)) = found else { continue };
            // The latest template of that name is the one in scope.
            let index = macros.iter().rposition(|t| t.name == sym).unwrap();
            let end = macros
                .get(index + 1)
                .map_or(session.templates.nodes.len() as u32 | POOL, |t| t.body);
            let items = function.body.all();
            assert_eq!((end - macros[index].body) as usize, items.len(), "{last}");
            for (before, item) in items.iter().enumerate() {
                let node = body + before as u32;
                assert_eq!(range(&rd, last, node), item.range, "{last}");
                let copied = macros[index].body + before as u32;
                assert_eq!(session.templates.kind(copied), rd.kind(node), "{last}");
                nodes += 1;
            }
        }
    }
    assert!(nodes > 30_000, "{nodes}");
}

/// Each row: definitions, a formula, the marked use, the first line, the
/// function that is named, and the part of its body.
#[test]
fn a_use_is_marked_for_the_mistake_that_it_reaches() {
    let start = "(push 1) (declare-const c Int) (declare-fun forall (Int Int) Int) \
                 (set-option :global-declarations true) (define-fun one ((v Int)) Int (+ v 1)) \
                 (define-fun get ((v Int)) Int c) (define-fun twice ((v Int)) Int (+ (get v) (one v))) \
                 (define-fun all ((v Int)) Int (forall v 7)) \
                 (define-fun mul ((v Int) (w Int)) Int (* v w)) \
                 (pop 1) (declare-const c Bool) (declare-const x Int)";
    for (formula, used, message, function, part) in [
        // The result of a body, also through another function.
        (
            "(= (one 1) (get 2))",
            "(get 2)",
            "`get` is declared to return Int, but its body is Bool",
            "get",
            "c",
        ),
        (
            "(= (one 1) (twice 2))",
            "(twice 2)",
            "`get` is declared to return Int, but its body is Bool",
            "get",
            "c",
        ),
        // A name that was a function is no quantifier.
        (
            "(= (all x) 1)",
            "(all x)",
            "`forall` no longer means what it did in a function's definition",
            "all",
            "forall",
        ),
        // The uses that are right come before or inside the one that is not.
        (
            "(= (mul 2 x) (mul 2 x) (mul x 3) (mul x x) (mul x x))",
            "(mul x x)",
            "`*` multiplies two unknowns",
            "mul",
            "(* v w)",
        ),
        (
            "(= (mul (mul 2 x) x) 1)",
            "(mul (mul 2 x) x)",
            "`*` multiplies two unknowns",
            "mul",
            "(* v w)",
        ),
        (
            "(= (mul 2 (one (mul x x))) 1)",
            "(mul x x)",
            "`*` multiplies two unknowns",
            "mul",
            "(* v w)",
        ),
        (
            "(let ((c (mul x x))) (= c 1))",
            "(mul x x)",
            "`*` multiplies two unknowns",
            "mul",
            "(* v w)",
        ),
    ] {
        for simplify in [true, false] {
            let options = SmtOptions {
                simplify,
                ..SmtOptions::default()
            };
            let script = format!("{start} (assert {formula})");
            let error = SmtSession::new(options)
                .run_script(&script)
                .expect_err(formula);
            let diagnostic = &error.report.diagnostics[0];
            assert_eq!(
                (&*diagnostic.message, marked(&script, &error)),
                (message, used)
            );
            let at = start.len() + " (assert ".len() + formula.find(used).unwrap();
            assert_eq!(error.offset, Some(at as u32), "{formula}");
            let label = format!("in the body of `{function}`, which this uses");
            assert_eq!(diagnostic.label.as_deref(), Some(&*label), "{formula}");
            let define = start.find(&format!("(define-fun {function} ")).unwrap();
            let body = define + start[define..].find(" Int ").unwrap();
            let at = body + start[body..].find(part).unwrap();
            let part = place(&script, at..at + part.len());
            assert_eq!(diagnostic.related[0].place, Place::from(part), "{formula}");
        }
    }
}

/// A limit on all the steps of a formula is no mistake of one use in it.
#[test]
fn the_limit_on_expansion_marks_the_whole_formula() {
    let mut script = String::from("(define-fun f0 ((v Int)) Int v)");
    for (i, step) in (1..40).map(|i: u32| (i, 3i64.pow(i))) {
        let last = format!("f{}", i - 1);
        let body = format!("(+ ({last} v) ({last} (+ v {step})))");
        script += &format!(" (define-fun f{i} ((v Int)) Int {body})");
    }
    let formula = "(= 0 (f39 1))";
    let script = format!("{script} (assert {formula})");
    let error = refuse(&script);
    assert_eq!(error.reason, Refusal::ExpansionCapacity);
    assert_eq!(marked(&script, &error), formula);
    assert_eq!(error.offset, script.rfind(formula).map(|at| at as u32));
    let diagnostic = &error.report.diagnostics[0];
    assert!(diagnostic.label.is_none() && diagnostic.related.is_empty());
}

/// The label writes the function as the marked use does, and as a symbol when
/// that is a use of another function. Where it is defined does not matter.
#[test]
fn the_label_of_a_use_names_the_function_as_the_use_does() {
    let define = "(declare-const x Int) (define-fun as ((v Int)) Int (* v v)) \
                  (define-fun |f| ((v Int)) Int (* v v)) \
                  (define-fun twice ((v Int)) Int (+ 1 (|as| v))) \
                  (define-fun |as it is| ((v Int)) Int (f v))";
    for (used, name) in [
        ("(as x)", "as"),
        ("(|as| x)", "|as|"),
        ("(f x)", "f"),
        ("(|f| x)", "|f|"),
        ("(twice x)", "|as|"),
        ("(|as it is| x)", "f"),
    ] {
        let label = format!("in the body of `{name}`, which this uses");
        let formula = format!("(assert (= {used} 1))");
        let whole = format!("{define} {formula}");
        let mut session = SmtSession::default();
        session.run_script(define).unwrap();
        let later = session.run_script(&formula).unwrap_err();
        for (script, error) in [(&whole, refuse(&whole)), (&formula, later)] {
            let diagnostic = &error.report.diagnostics[0];
            assert_eq!(diagnostic.label.as_deref(), Some(&*label), "{script}");
            assert_eq!(marked(script, &error), used);
        }
    }
}

/// A name that a body binds is not the constant of the same name outside it.
#[test]
fn a_local_name_of_a_body_marks_no_declaration() {
    for body in [
        "(let ((x (c v))) (and x true))",
        "(let ((v (c v))) (and v true))",
    ] {
        let script = format!(
            "(declare-const x Bool) (declare-const v Bool) (push 1) (declare-fun c (Int) Bool) \
             (set-option :global-declarations true) (define-fun g ((v Int)) Bool {body}) \
             (pop 1) (declare-fun c (Int) Int) (assert (g 1))"
        );
        let diagnostic = &refuse(&script).report.diagnostics[0];
        let name = &body[7..8];
        let message = format!("`and` needs Bool, but `{name}` is Int");
        assert_eq!(diagnostic.message, message);
        let at = script.find("(and ").unwrap() + "(and ".len();
        let places: Vec<_> = diagnostic.related.iter().map(|r| &r.place).collect();
        assert_eq!(
            places,
            [&Place::from(place(&script, at..at + 1))],
            "{script}"
        );
    }
}
