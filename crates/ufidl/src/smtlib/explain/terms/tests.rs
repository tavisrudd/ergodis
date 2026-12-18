use super::super::super::{Refusal, SmtError, SmtSession};
use super::super::commands::tests::{items, related, said, Item};
use super::super::tests::{marked, refuse, STEPS};
use super::operands;
use crate::smtlib::symbols::Symbols;
use crate::test_cnf::XorShift;
use std::collections::{HashMap, HashSet};

fn code(error: &SmtError) -> &'static str {
    error.report.diagnostics[0].code
}

/// The refusal of the last of several scripts of one session.
fn refuse_last(scripts: &[&str]) -> SmtError {
    let mut session = SmtSession::default();
    let (last, earlier) = scripts.split_last().unwrap();
    for script in earlier {
        let _ = session.run_script(script);
    }
    session.run_script(last).expect_err(last)
}

const GLOBAL: &str = "(set-option :global-declarations true)";
const LOCAL: &str = "(set-option :global-declarations false)";

#[test]
fn a_name_is_called_what_it_is_where_it_stands() {
    let f = "(declare-fun f (Int Bool) Int)";
    let g = "(define-fun g ((v Int)) Int v)";
    for (script, name, found, message) in [
        (
            "(assert (let ((x 1)) (= (x 2) 1)))".to_owned(),
            "x",
            "not-a-function",
            "`x` is a value here, not a function",
        ),
        (
            "(define-fun h ((x Int)) Int (x 2))".into(),
            "x",
            "not-a-function",
            "`x` is a value here, not a function",
        ),
        // A local name hides a function and a constant.
        (
            format!("{f} (assert (let ((f 1)) (= (f 1 true) 1)))"),
            "f",
            "not-a-function",
            "`f` is a value here, not a function",
        ),
        (
            "(declare-const x Int) (define-fun h ((x Int)) Int (x 2))".into(),
            "x",
            "not-a-function",
            "`x` is a value here, not a function",
        ),
        // It does so only in its body.
        (
            "(declare-const x Int) (assert (and (let ((x 1)) true) (x 2)))".into(),
            "x",
            "not-a-function",
            "`x` is a constant, not a function",
        ),
        (
            "(declare-const x Int) (assert (let ((x 1) (y (x 2))) true))".into(),
            "x",
            "not-a-function",
            "`x` is a constant, not a function",
        ),
        (
            "(assert (true 1))".into(),
            "true",
            "not-a-function",
            "`true` is a value here, not a function",
        ),
        (
            format!("{f} (assert (= 1 f))"),
            "f",
            "missing-arguments",
            "`f` is a function and needs 2 arguments",
        ),
        (
            format!("{g} (assert (= 1 g))"),
            "g",
            "missing-arguments",
            "`g` is a function and needs 1 argument",
        ),
        (
            "(assert (= 1 xor))".into(),
            "xor",
            "missing-arguments",
            "`xor` is an operator and needs arguments",
        ),
        (
            "(assert (= 1 ite))".into(),
            "ite",
            "missing-arguments",
            "`ite` is an operator and needs arguments",
        ),
        // The type of that name is in scope, the constant is not.
        (
            "(push 1) (declare-const S Int) (pop 1) (declare-sort S 0) (assert S)".into(),
            "S",
            "unknown-symbol",
            "`S` is a type, not a constant or function",
        ),
        (
            "(assert (Int 1))".into(),
            "Int",
            "unknown-symbol",
            "`Int` is a type, not a constant or function",
        ),
        (
            "(assert (= 1 let))".into(),
            "let",
            "unknown-symbol",
            "`let` is not the name of a constant here",
        ),
        // The end of a `let` ends its names.
        (
            "(assert (and (let ((x 1)) true) (= x 2)))".into(),
            "x",
            "unknown-symbol",
            "`x` is not declared",
        ),
    ] {
        let error = refuse(&script);
        assert_eq!(code(&error), found, "{script}");
        assert_eq!(said(&error)[0], message, "{script}");
        let at = script
            .rfind(&format!("{name} "))
            .filter(|_| found == "not-a-function");
        let at = at.or(script.rfind(name)).unwrap();
        assert_eq!(error.offset, Some(at as u32), "{script}");
        assert_eq!(marked(&script, &error), name, "{script}");
        // Only a declaration that the name refers to is marked.
        let refers = matches!(name, "f" | "g") && found == "missing-arguments";
        let first = script.find(&format!(" {name} ")).map(|at| at + 1);
        let declared = first.filter(|_| refers || message.contains("a constant,"));
        assert_eq!(
            related(&script, &error).map(|(at, _)| at),
            declared,
            "{script}"
        );
    }
}

#[test]
fn a_declaration_in_an_earlier_script_has_no_second_place() {
    let earlier = "(declare-const x Int) (declare-const count Int) (declare-fun f (Int) Int)";
    for (script, message) in [
        ("(assert (= (x 1) 1))", "`x` is a constant, not a function"),
        ("(assert (= f 1))", "`f` is a function and needs 1 argument"),
        ("(assert (= cuont 1))", "`cuont` is not declared"),
    ] {
        let error = refuse_last(&[earlier, script]);
        assert_eq!(said(&error)[0], message);
        assert_eq!(related(script, &error), None);
    }
    assert_eq!(
        said(&refuse_last(&[earlier, "(assert (= cuont 1))"]))[2],
        "did you mean `count`?"
    );
}

/// Only `pop` takes a declaration away. A refused command made none, and a
/// global one stays.
#[test]
fn a_name_is_called_popped_only_when_pop_removed_it() {
    let gone = [
        "`x` is no longer declared",
        "`pop` removed its declaration",
        "",
    ];
    let never = "`x` is not declared";
    let declare = "(declare-const x Int)";
    let used = "(assert (> x 1))";
    for scripts in [
        vec!["(declare-const x Foo)".to_owned(), used.to_owned()],
        vec!["(declare-fun x (Foo) Int)".into(), used.into()],
        vec!["(declare-fun x (Int) Foo)".into(), used.into()],
        vec!["(define-fun x () Int true)".into(), used.into()],
        vec!["(define-fun x () Int (+ x 1))".into(), used.into()],
        vec!["(define-fun x ((v Int)) Int (x v))".into(), used.into()],
        vec!["(define-fun x ((v Int)) Int true)".into(), used.into()],
        vec![
            "(push 1) (declare-const x Foo)".into(),
            format!("(pop 1) {used}"),
        ],
        vec!["(declare-sort x 1)".into(), used.into()],
        vec![
            format!("(push 1) {GLOBAL} (declare-const x Foo)"),
            format!("(pop 1) {used}"),
        ],
        // A name that a formula uses is known, but not declared.
        vec![used.into(), used.into()],
    ] {
        let scripts: Vec<&str> = scripts.iter().map(String::as_str).collect();
        let error = refuse_last(&scripts);
        assert_eq!(said(&error)[0], never, "{scripts:?}");
        assert_eq!(related(scripts[1], &error), None);
    }
    for script in [
        format!("(push 1) {declare} (pop 1) {used}"),
        format!("(push 1) (define-fun x () Int 1) (pop 1) {used}"),
        // The option is read when the name is declared, not at `pop`.
        format!("(push 1) {declare} {GLOBAL} (pop 1) {used}"),
        format!("{GLOBAL} (push 1) {LOCAL} {declare} {GLOBAL} (pop 1) {used}"),
        format!("(push 1) {declare} (pop 1) (push 1) {declare} (pop 1) {used}"),
    ] {
        let error = refuse(&script);
        assert_eq!(said(&error), gone, "{script}");
        let last = script.rfind("x Int").or(script.rfind("x ()")).unwrap();
        assert_eq!(related(&script, &error), Some((last, "declared here")));
    }
    // Refused commands after `pop` change nothing.
    let error = refuse_last(&[
        &format!("(push 1) {declare}"),
        "(pop 1)",
        "(declare-const x Foo)",
        used,
    ]);
    assert_eq!(said(&error), gone);
    assert_eq!(related(used, &error), None);
    for script in [
        format!("(push 1) {GLOBAL} {declare} (pop 1) {used}"),
        format!("{GLOBAL} (push 1) {declare} {LOCAL} (pop 1) {used}"),
        format!("{declare} (push 1) (pop 1) {used}"),
        format!("(push 1) {declare} (pop 1) {declare} {used}"),
    ] {
        SmtSession::default().run_script(&script).expect(&script);
    }
}

#[test]
fn the_second_place_gives_the_type_of_the_constant() {
    let long = "T".repeat(80);
    for (start, shown) in [
        (
            "(declare-const c Bool)".to_owned(),
            "declared as a constant of type Bool".to_owned(),
        ),
        (
            "(declare-sort S 0) (declare-const c S)".into(),
            "declared as a constant of type S".into(),
        ),
        (
            "(define-fun c () Bool true)".into(),
            "defined as a constant of type Bool".into(),
        ),
        (
            format!("(declare-sort {long} 0) (declare-const c {long})"),
            format!("declared as a constant of type {}...", "T".repeat(29)),
        ),
    ] {
        let script = format!("{start} (assert (= (c 1) 2))");
        assert_eq!(related(&script, &refuse(&script)).unwrap().1, shown);
    }
}

/// The values of a `let` cannot use its names, so declaring one of them would
/// change what the script means.
#[test]
fn a_name_of_a_let_has_no_value_in_its_bindings() {
    let fact = "the names of a `let` can be used only in its body";
    let start = "(declare-const value Int) ";
    for term in [
        "(let ((a 1) (b (+ a 1))) true)",
        "(let ((b (+ a 1)) (a 1)) true)",
        "(let ((a (+ a 1))) true)",
        "(let ((|a| 1) (b a)) true)",
        "(let ((a 1) (b (a 2))) true)",
        "(let ((a 1) (b (a + 2))) true)",
        // However deep the name stands in the bindings.
        "(let ((a 1) (b (let ((c 1)) (+ a c)))) true)",
        "(let ((a 1) (b (let ((c a)) c))) true)",
        "(let ((c 1)) (let ((a 1) (b a)) true))",
        "(let ((c (let ((a 1) (b a)) b))) true)",
        "(let ((let (let ((a 1) (b a)) b))) true)",
    ] {
        let script = format!("{start}(assert {term})");
        let error = refuse(&script);
        assert_eq!(code(&error), "unknown-symbol", "{script}");
        assert_eq!(
            said(&error),
            ["`a` has no value here", fact, ""],
            "{script}"
        );
        assert_eq!(related(&script, &error), None);
    }
    // No guess either.
    let error = refuse(&format!("{start}(assert (let ((valu 1) (z valu)) true))"));
    assert_eq!(said(&error)[1..], [fact, ""]);
    // It is said first of a name that was popped, or that is a type.
    for before in [
        "(push 1) (declare-const a Int) (pop 1)",
        "(declare-sort a 0)",
    ] {
        let error = refuse(&format!("{before} (assert (let ((a 1) (b a)) true))"));
        assert_eq!(said(&error), ["`a` has no value here", fact, ""]);
    }
    for (term, message) in [
        // The body of a `let` that ended, and another name.
        ("(and (let ((a 1)) true) (= a 1))", "`a` is not declared"),
        (
            "(let ((b (let ((a 1)) a)) (c a)) true)",
            "`a` is not declared",
        ),
        ("(let ((a 1)) (= d a))", "`d` is not declared"),
        // A name that is only a value in the bindings is not bound by them.
        ("(let ((b (= a 1))) true)", "`a` is not declared"),
    ] {
        let error = refuse(&format!("{start}(assert {term})"));
        assert_eq!(said(&error)[0], message, "{term}");
        assert_ne!(said(&error)[1], fact, "{term}");
    }
    // Bound further out too, the name has that value.
    for script in [
        "(assert (let ((a 1)) (let ((a 2) (b (+ a 1))) (= b 2)))) (check-sat)",
        "(declare-const a Int) (assert (let ((a 2) (b a)) (= b a))) (check-sat)",
        "(define-fun f ((a Int)) Int (let ((a 2) (b a)) b)) (assert (= (f 7) 7)) (check-sat)",
    ] {
        let answers = SmtSession::default().run_script(script).expect(script);
        assert_eq!(answers, ["sat"], "{script}");
    }
}

/// The help for a division is followed here: its new constants are declared, its
/// assertions are made, and the division is replaced. The answers are those that
/// SMT-LIB's definition gives by hand: the remainder is never negative.
#[test]
fn the_help_for_a_division_gives_its_value() {
    let start = "(declare-const x Int) (declare-fun f (Int) Int) (assert (= (f 3) (- 11)))";
    for (divided, x, n, quotient, remainder) in [
        ("x", "7", "2", "3", "1"),
        ("x", "(- 7)", "2", "(- 4)", "1"),
        ("x", "(- 6)", "3", "(- 2)", "0"),
        ("x", "0", "5", "0", "0"),
        ("x", "(- 1)", "1000", "(- 1)", "999"),
        ("x", "4", "1", "4", "0"),
        ("(- x)", "5", "4", "(- 2)", "3"),
        ("(+ (* 3 x) 1)", "(- 3)", "5", "(- 2)", "2"),
        ("(f x)", "3", "4", "(- 3)", "1"),
        ("(ite (> x 0) x (- 9))", "(- 2)", "4", "(- 3)", "3"),
        ("(let ((a (+ x 1))) a)", "(- 9)", "3", "(- 3)", "1"),
        ("(- 7)", "0", "007", "(- 1)", "0"),
    ] {
        for (operator, expected, other) in
            [("div", quotient, remainder), ("mod", remainder, quotient)]
        {
            for (before, after) in [
                ("(assert (= ", "VALUE))"),
                ("(assert (not (distinct ", "VALUE)))"),
                ("(assert (let ((b VALUE)) (= ", "b)))"),
                ("(assert (! (= ", "VALUE) :named n))"),
            ] {
                let script = format!(
                    "{start} (assert (= x {x})) {before}({operator} {divided} {n}) {after} (check-sat)"
                );
                let error = refuse(&script.replace("VALUE", expected));
                assert_eq!(code(&error), "unsupported-operator", "{script}");
                let help = said(&error)[2];
                let parts: Vec<&str> = help.split('`').collect();
                let ["declare integers q and r, then assert ", a, ", ", b, " and ", c, used] =
                    parts[..]
                else {
                    panic!("{script}: {help}");
                };
                let result = used.strip_prefix(", and use ").unwrap();
                let solved = |value: &str| {
                    let followed = script
                        .replace(&format!("({operator} {divided} {n})"), result)
                        .replace("VALUE", value);
                    let given = format!(
                        "(declare-const q Int) (declare-const r Int) \
                         (assert {a}) (assert {b}) (assert {c})"
                    );
                    let followed = format!("{given} {followed}").replace(start, "");
                    SmtSession::default()
                        .run_script(&format!("{start} {followed}"))
                        .expect(&followed)
                };
                assert_eq!(solved(expected), ["sat"], "{script}");
                assert_eq!(solved(&format!("(+ 1 {expected})")), ["unsat"], "{script}");
                if other != expected {
                    assert_eq!(solved(other), ["unsat"], "{script}");
                }
            }
        }
    }
}

#[test]
fn a_division_gets_help_only_where_new_constants_can_stand_for_it() {
    let start = "(declare-const x Int)";
    let long = format!("(+ x {})", "1 ".repeat(40));
    for script in [
        // Not a positive number that the script writes.
        "(assert (= (mod x 0) 1))",
        "(assert (= (mod x 00) 1))",
        "(assert (= (mod x (- 2)) 1))",
        "(assert (= (mod x x) 1))",
        // The value of a local name is known only at its place.
        "(assert (let ((y x)) (= (mod y 2) 1)))",
        "(assert (let ((y x)) (= (mod (+ 1 (* 2 y)) 2) 1)))",
        "(assert (let ((x 1)) (= (mod x 2) 1)))",
        "(assert (let ((y (mod x 2))) (= y 1)))",
        "(assert (let ((y (let ((z 1)) (mod x 2)))) (= y 1)))",
        // A definition can outlive the assertions, and has parameters.
        "(define-fun g () Int (mod x 2))",
        "(define-fun g ((v Int)) Int (mod v 2)) (assert (= (g x) 1))",
        "(define-fun g ((v Int)) Int (mod x 2)) (assert (= (g x) 1))",
        // One of the names is used, also only later.
        "(declare-const q Int) (assert (= (mod x 2) 1))",
        "(declare-fun r (Int) Int) (assert (= (mod x 2) 1))",
        "(assert (= (mod x 2) q))",
        "(assert (let ((|r| 1)) (= (mod x 2) r)))",
        // Text that a message cannot hold.
        "(assert (= (mod (+ x\n1) 2) 1))",
        &format!("(assert (= (mod {long} 2) 1))"),
        &format!("(assert (= (mod x {}) 1))", "1".repeat(70)),
    ] {
        let script = format!("{start} {script}");
        let error = refuse(&script);
        assert_eq!(code(&error), "unsupported-operator", "{script}");
        assert_eq!(said(&error)[2], "", "{script}");
    }
    // A name that an earlier script of the session declares.
    let error = refuse_last(&[
        "(declare-const x Int) (declare-const q Int)",
        "(assert (= (mod x 2) 1))",
    ]);
    assert_eq!(said(&error)[2], "");
}

/// A name first written after the refused command does not take the help
/// away, so the help is the same whether that text had arrived or not.
#[test]
fn a_division_help_reads_no_text_after_its_command() {
    let script = "(declare-const x Int) (assert (= (mod x 2) 1)) (declare-const r Int)";
    let whole = refuse(script);
    assert_ne!(said(&whole)[2], "", "{script}");
    let mut session = SmtSession::default();
    let mut stream = session.stream();
    let mut refused = None;
    for part in script.as_bytes().chunks(1) {
        if let Err(error) = stream.give(part, &mut |_| true, &mut |_| {}) {
            refused = Some(error);
            break;
        }
    }
    let streamed = refused.expect("the division is refused when its command arrives");
    assert_eq!(said(&streamed), said(&whole));
}

/// The advice for a quantifier holds for the whole formula of an assertion.
#[test]
fn a_quantifier_gets_help_only_as_a_whole_formula() {
    let prove = "to prove a statement for every value, assert its opposite for new constants; \
                 `unsat` then means that it follows from the other assertions";
    let assumed = "the solver cannot assume a statement for every value; to prove one, assert its \
                   opposite for new constants; `unsat` then means that it follows from the other \
                   assertions";
    let find = "declare a new constant for each of its names, and assert its body for them";
    for (script, help) in [
        ("(assert (forall ((z Int)) (> z 0)))", assumed),
        ("(assert (not (forall ((z Int)) (> z 0))))", prove),
        ("(assert (exists ((z Int)) (> z 0)))", find),
        ("(assert (not (exists ((z Int)) (> z 0))))", ""),
        ("(assert (and true (exists ((z Int)) (> z 0))))", ""),
        ("(assert (and true (forall ((z Int)) (> z 0))))", ""),
        ("(assert (not (not (forall ((z Int)) (> z 0)))))", ""),
        ("(assert (let ((a 1)) (forall ((z Int)) (> z a))))", ""),
        ("(define-fun g () Bool (forall ((z Int)) (> z 0)))", ""),
        (
            "(define-fun g ((a Int)) Bool (exists ((z Int)) (> z a)))",
            "",
        ),
    ] {
        let error = refuse(script);
        assert_eq!(code(&error), "unsupported-quantifier", "{script}");
        assert_eq!(said(&error)[2], help, "{script}");
    }
}

#[test]
fn a_decimal_is_told_how_to_become_whole_only_where_that_works() {
    let start = "(declare-const x Int) (declare-const b Bool) (declare-fun f (Int) Int) ";
    let whole = "only whole numbers are supported";
    let both = "only whole numbers are supported; multiply both sides to remove the fraction";
    for (term, number, help) in [
        ("(> x 1.5)", "1.5", both),
        ("(= 1.5 (f x))", "1.5", both),
        ("(<= (+ x 1) 0.25)", "0.25", both),
        ("(let ((y x)) (< y 1.5))", "1.5", both),
        // Not one of two sides, or not next to an integer.
        ("(< 1 1.5 x)", "1.5", whole),
        ("(= (f 1.5) 1)", "1.5", whole),
        ("(> x (- 1.5))", "1.5", whole),
        ("(= (+ x 1.5) 2)", "1.5", whole),
        ("(distinct x 1.5)", "1.5", whole),
        ("(= b 1.5)", "1.5", whole),
        ("(= 1.5 2.5)", "1.5", whole),
        ("(= 1.5 y)", "1.5", whole),
        ("1.5", "1.5", whole),
        ("(let ((y 1.5)) true)", "1.5", whole),
    ] {
        let script = format!("{start}(assert {term})");
        let error = refuse(&script);
        assert_eq!(code(&error), "unsupported-literal", "{script}");
        assert_eq!(marked(&script, &error), number, "{script}");
        assert_eq!(said(&error)[0], format!("`{number}` is not an integer"));
        assert_eq!(said(&error)[2], help, "{script}");
    }
    // A number that a message cannot hold whole gets no advice to write it.
    let script = format!("{start}(assert (> x {}.0))", "1".repeat(70));
    let error = refuse(&script);
    let message = format!("`{}...` is not written as an integer", "1".repeat(60));
    assert_eq!(said(&error), [&*message, "", ""]);
    for (number, integer) in [("2.0", "2"), ("0.000", "0"), ("12.00", "12")] {
        for term in [format!("(> x {number})"), format!("(= (f {number}) 1)")] {
            let script = format!("{start}(assert {term})");
            let error = refuse(&script);
            assert_eq!(marked(&script, &error), number);
            let message = format!("`{number}` is not written as an integer");
            assert_eq!(said(&error)[0], message);
            assert_eq!(said(&error)[2], format!("write `{integer}`"));
            let help = error.report.diagnostics[0].help.as_ref().unwrap();
            assert_eq!(help.replacement.as_deref(), Some(integer));
            let script = script.replace(number, integer);
            SmtSession::default().run_script(&script).expect(&script);
        }
    }
}

/// Declaring an expression written without spaces would change what the
/// script means.
#[test]
fn an_expression_without_spaces_gets_no_help_to_declare_it() {
    let start = "(declare-const x Int) (declare-const b Bool) (declare-fun f (Int) Int) ";
    for (name, helped) in [
        ("x+1", false),
        ("+5", false),
        ("--5", false),
        ("!b", false),
        ("x>3", false),
        ("b&&b", false),
        ("-b", false),
        ("z*2.5", false),
        ("z+x", false),
        ("%", false),
        ("<>", false),
        ("x^2", false),
        ("z~", false),
        // The price of a simple rule.
        ("is-valid", false),
        ("a2", true),
        ("z.y", true),
        ("is_valid?", true),
        ("|x+1|", true),
        ("|%|", true),
        ("|5|", true),
    ] {
        for term in [format!("(= {name} {name})"), format!("(= ({name} 1) 1)")] {
            let script = format!("{start}(assert {term})");
            let error = refuse(&script);
            assert_eq!(code(&error), "unknown-symbol", "{script}");
            assert_eq!(said(&error)[1], "no constant or function has this name");
            assert_eq!(
                said(&error)[2].starts_with("declare it first"),
                helped,
                "{script}"
            );
        }
    }
    // Nothing is known of the parts, or one of them is a name of the same `let`.
    for script in [
        "(assert (> x+y 3))",
        "(assert (not !p))",
        "(assert (let ((a 1) (b -a)) (= b 5)))",
    ] {
        assert_eq!(said(&refuse(script))[2], "", "{script}");
    }
}

/// A word such as `let` is a form only where an expression in brackets starts,
/// and not as the name of a binding.
#[test]
fn a_binding_may_have_the_name_of_a_form() {
    let unknown = "no constant or function has this name";
    let start = "an expression in brackets must start with an operator or a function";
    for (term, part, message, label) in [
        (
            "(let ((let (+ a 1))) true)",
            "a",
            "`a` is not declared",
            unknown,
        ),
        (
            "(let ((let (=> (x true) (and x true)))) true)",
            "x",
            "`x` is not declared",
            unknown,
        ),
        (
            "(let ((let (+ (5 1)))) true)",
            "5",
            start,
            "this is not a name",
        ),
        ("(let ((let (5 1))) true)", "5", start, "this is not a name"),
        (
            "(let ((let ())) true)",
            "()",
            "an expression cannot be empty",
            "",
        ),
        (
            "(let ((! (! true))) true)",
            "(! true)",
            "`!` needs an expression, then attributes",
            "the attributes are missing",
        ),
        (
            "(let ((! (+ y 1))) true)",
            "y",
            "`y` is not declared",
            unknown,
        ),
        (
            "(let ((let 5) ((let 5) 1)) true)",
            "(let 5)",
            "a name is needed here, not `(let 5)`",
            "",
        ),
        (
            "(let ((let 1 2)) true)",
            "(let 1 2)",
            "a binding of `let` takes a name and a value, but 3 parts are given",
            "",
        ),
        (
            "(let ((let 1) let) true)",
            "let",
            "each binding of `let` must be in brackets with its value",
            "",
        ),
        // A form that is not supported is a mistake as the name of a binding.
        (
            "(let (((as x Int) 1)) true)",
            "(as x Int)",
            "a name is needed here, not `(as x Int)`",
            "",
        ),
        (
            "(let (((_ x 1) 1)) true)",
            "(_ x 1)",
            "a name is needed here, not `(_ x 1)`",
            "",
        ),
        (
            "(let ((lambda 1)) (lambda 1))",
            "lambda",
            "`lambda` is a value here, not a function",
            "applied to 1 argument here",
        ),
    ] {
        for command in [
            format!("(assert {term})"),
            format!("(define-fun h ((v Int)) Bool {term})"),
        ] {
            let script = format!("(check-sat) {command}");
            let error = refuse(&script);
            assert_eq!(said(&error)[..2], [message, label], "{script}");
            assert_eq!(marked(&script, &error), part, "{script}");
            assert_eq!(error.report.output, "sat\n");
        }
    }
    // The value of such a binding is in no operator's place.
    for name in ["ite", "and", "+", "assert", "not"] {
        let error = refuse(&format!("(assert (let (({name} y)) true))"));
        assert!(
            said(&error)[2].ends_with("`(declare-const y TYPE)`"),
            "{name}: {error}"
        );
    }
}

/// The names that a misspelling is compared with are operators that work.
#[test]
fn each_near_operator_is_supported() {
    for name in super::OPERATORS {
        let lowers = operands(&Symbols::new(), name).map(|takes| takes.supported);
        assert!(lowers.unwrap_or(name == "ite"), "{name}");
    }
}

#[test]
fn an_operator_in_the_middle_is_put_first_only_when_that_works() {
    let start = "(declare-const x Int) (declare-const b Bool) (declare-fun f (Int) Int) \
                 (define-fun g ((v Int)) Int (* v v)) (assert ";
    for (term, guess) in [
        ("(x > 3)", "(> x 3)"),
        ("(x  >\n3)", "(> x 3)"),
        ("(3 < x)", "(< 3 x)"),
        ("(x == 3)", "(= x 3)"),
        ("(x != 3)", "(distinct x 3)"),
        ("(b && b)", "(and b b)"),
        ("(b || true)", "(or b true)"),
        ("(true => b)", "(=> true b)"),
        ("((f x) = (- 3 x))", "(= (f x) (- 3 x))"),
        (
            "((ite b x 1) >= 99999999999999999999)",
            "(>= (ite b x 1) 99999999999999999999)",
        ),
        ("(= (2 * x) 4)", "(* 2 x)"),
        ("((* 2 x) = 4)", "(= (* 2 x) 4)"),
        ("(= (x - 1) 4)", "(- x 1)"),
        ("(let ((y 1)) (y = 1))", "(= y 1)"),
        ("(let ((f 1)) (f = 1))", "(= f 1)"),
        ("(let ((y 1) (z true)) (y > 3))", "(> y 3)"),
        // More or fewer than three items, or no operator for two.
        ("(x > 3 4)", ""),
        ("(x >)", ""),
        ("(x mod 3)", ""),
        ("(b xor b)", ""),
        ("(b not b)", ""),
        ("(x ite 3)", ""),
        // A type that does not fit, or a name in the wrong role.
        ("(b > 3)", ""),
        ("(x and b)", ""),
        ("(x = b)", ""),
        ("(x = y)", ""),
        ("(x = f)", ""),
        ("(x = -5)", ""),
        ("((x + 1) > 3)", ""),
        ("((f b) > 3)", ""),
        ("((f 1 2) > 3)", ""),
        ("((not x) = b)", ""),
        ("(x = (f 1 2))", ""),
        ("(x = ())", ""),
        ("(x = (f))", ""),
        ("((let ((f 1)) (f 1)) = x)", ""),
        ("(let ((f 1)) (x = (f 1)))", ""),
        // Two unknowns multiplied, and what the solver does not have.
        ("(= (x * x) 4)", ""),
        ("((* x x) = 4)", ""),
        ("((g x) = 4)", ""),
        ("((mod x 2) = 1)", ""),
        ("((div x 2) = 1)", ""),
        ("((abs x) = 1)", ""),
        ("(b implies b)", "(=> b b)"),
        ("(x = 1.5)", ""),
        ("(x ; c\n > 3)", "(> x 3)"),
        ("((f ; c\n 1) > 3)", ""),
    ] {
        let script = format!("{start}{term})");
        let error = refuse(&script);
        let help = said(&error)[2];
        assert_eq!(code(&error), "operator-order", "{script}");
        assert_eq!(said(&error)[1], "SMT-LIB puts the operator first");
        if guess.is_empty() {
            assert_eq!(help, "", "{script}");
            continue;
        }
        assert_eq!(help, format!("did you mean `{guess}`?"), "{script}");
        let diagnostic = &error.report.diagnostics[0];
        let help = diagnostic.help.as_ref().unwrap();
        // The guess replaces more than the marked part.
        assert!(!help.certain && help.replacement.is_none(), "{script}");
    }
    // A message shows 60 characters, and `(= x )` has 6.
    for (digits, guessed) in [(54, true), (55, false)] {
        let number = "1".repeat(digits);
        let error = refuse(&format!("{start}(x = {number}))"));
        let guess = format!("did you mean `(= x {number})`?");
        assert_eq!(said(&error)[2], if guessed { &*guess } else { "" });
    }
    // A name that is bound or declared is no operator.
    for script in [
        "(declare-const x Int) (assert (let ((+ 1)) (= (x + 2) 3)))",
        "(declare-const x Int) (declare-const == Int) (assert (x == 2))",
    ] {
        assert_eq!(code(&refuse(script)), "not-a-function", "{script}");
    }
    // Before an operator, an unknown name stands for a value.
    let error = refuse("(assert (y > 3))");
    assert_eq!(
        said(&error)[2],
        "declare it first, for example `(declare-const y Int)`"
    );
}

#[test]
fn names_from_other_languages_are_translated_where_that_is_certain() {
    for (term, found, part, help) in [
        ("(&& true true)", "unknown-symbol", "&&", "use `and`"),
        ("(|| true true)", "unknown-symbol", "||", "use `or`"),
        ("(!= 1 2)", "unknown-symbol", "!=", "use `distinct`"),
        (
            "(implies true true)",
            "unknown-symbol",
            "implies",
            "use `=>`",
        ),
        ("(iff true true)", "unknown-symbol", "iff", "use `=`"),
        ("(if true 1 2)", "unknown-symbol", "if", "use `ite`"),
        ("(and true && true)", "unknown-symbol", "&&", ""),
        ("(= 1 -5)", "negative-number", "-5", "write `(- 5)`"),
        ("(= 1 -05)", "negative-number", "-05", "write `(- 05)`"),
        ("(= 1 (-5))", "negative-number", "(-5)", "write `(- 5)`"),
        ("(= 1 (-5 2))", "negative-number", "-5", ""),
        ("(-5 < 2)", "negative-number", "-5", "write `(- 5)`"),
        ("(= 1 -1.5)", "negative-number", "-1.5", ""),
        // Written between bars, it is meant as a name.
        (
            "(= 1 |-5|)",
            "unknown-symbol",
            "|-5|",
            "declare it first with `(declare-const -5 TYPE)`",
        ),
        (
            "(|==| 1 2)",
            "unknown-symbol",
            "|==|",
            "declare it first with `(declare-fun == (TYPE ...) TYPE)`",
        ),
    ] {
        let script = format!("(assert {term})");
        let error = refuse(&script);
        assert_eq!(code(&error), found, "{script}");
        assert_eq!(marked(&script, &error), part, "{script}");
        assert_eq!(said(&error)[2], help, "{script}");
    }
    let long = format!("(assert (= 1 -{}))", "9".repeat(70));
    assert_eq!(said(&refuse(&long))[2], "");
}

#[test]
fn a_near_name_fits_the_place_of_the_unknown_one() {
    let start = "(declare-const count Int) (declare-fun color (Int) Int) ";
    for (rest, guess, second) in [
        ("(assert (> cuont 1))", "did you mean `count`?", true),
        ("(assert (> (colour 1) 1))", "did you mean `color`?", true),
        // A name of the other role would be refused in its turn.
        ("(assert (> colour 1))", "", false),
        ("(assert (> (cuont 1) 1))", "", false),
        ("(assert (> -count 1))", "did you mean `(- count)`?", false),
        ("(assert (let ((county 1)) (> countx 1)))", "", false),
        (
            "(assert (let ((value 1)) (> valeu 1)))",
            "did you mean `value`?",
            false,
        ),
        (
            "(define-fun h ((value Int)) Int valeu)",
            "did you mean `value`?",
            false,
        ),
        (
            "(assert (let ((count 1)) (> cuont 1)))",
            "did you mean `count`?",
            false,
        ),
        ("(assert (let ((color 1)) (> (colour 1) 1)))", "", false),
        (
            "(assert (and (let ((value 1)) true) (> valeu 1)))",
            "",
            false,
        ),
        (
            "(push 1) (declare-const total Int) (pop 1) (assert (> totla 1))",
            "",
            false,
        ),
        ("(assert (= flase 1))", "did you mean `false`?", false),
        ("(assert (nto true))", "did you mean `not`?", false),
        ("(assert (iet true 1 2))", "did you mean `ite`?", false),
        // An operator that is not supported would be refused in its turn.
        ("(assert (xro true true))", "", false),
        // The near name is a part of an expression.
        ("(assert (> count+1 1))", "", false),
        ("(assert (> |count+1| 1))", "did you mean `count`?", true),
        (
            "(declare-const flag Bool) (assert (or -flag true))",
            "",
            false,
        ),
        ("(assert (distnct 1 2))", "did you mean `distinct`?", false),
    ] {
        let script = format!("{start}{rest}");
        let error = refuse(&script);
        let help = said(&error)[2];
        let guessed = if help.starts_with("did") { help } else { "" };
        assert_eq!(guessed, guess, "{script}");
        assert_eq!(related(&script, &error).is_some(), second, "{script}");
    }
}

#[test]
fn an_unknown_name_is_declared_with_a_type_only_where_the_place_fixes_it() {
    let start = "(declare-fun f (Int) Int) ";
    for (term, help) in [
        ("y", "Bool"),
        ("(not y)", "Bool"),
        ("(and true y)", "Bool"),
        ("(= 1 (ite y 1 2))", "Bool"),
        ("(= 1 (ite true y 2))", "TYPE"),
        ("(= 1 (ite (= 1 1) y 2))", "TYPE"),
        ("(= 1 (- y))", "Int"),
        ("(= 1 (mod y 2))", "Int"),
        ("(= 1 (abs y))", "Int"),
        ("(= y 1)", "TYPE"),
        ("(= 1 (f y))", "TYPE"),
        ("(let ((z y)) true)", "TYPE"),
        // The name of a binding is no operator.
        ("(let ((and y)) true)", "TYPE"),
        ("(! y :named n)", "TYPE"),
    ] {
        let script = format!("{start}(assert {term})");
        let error = refuse(&script);
        let declare = format!("`(declare-const y {help})`");
        assert!(said(&error)[2].ends_with(&declare), "{script}: {error}");
    }
    // The body is an item of the command, also when the function has the name
    // of an operator.
    for script in ["(define-fun h () Int y)", "(define-fun and () Bool y)"] {
        let error = refuse(script);
        assert!(said(&error)[2].ends_with("`(declare-const y TYPE)`"));
    }
    for script in [
        "(assert (y))".to_owned(),
        format!("(assert {})", "y".repeat(61)),
        "(assert |a\nb|)".into(),
    ] {
        assert_eq!(said(&refuse(&script))[2], "", "{script}");
    }
}

#[test]
fn an_expression_names_what_it_lacks() {
    for (term, message, label, part) in [
        (
            "(let)",
            "`let` needs a list of bindings and one body",
            "the list of bindings and the body are missing",
            "(let)",
        ),
        (
            "(let ())",
            "`let` needs a list of bindings and one body",
            "the body is missing",
            "(let ())",
        ),
        (
            "(let true)",
            "`let` needs a list of bindings and one body",
            "only 1 part is given",
            "(let true)",
        ),
        (
            "(let (x 1))",
            "`let` needs a list of bindings and one body",
            "only 1 part is given",
            "(let (x 1))",
        ),
        (
            "(let ((x 1)) true true)",
            "`let` takes a list of bindings and one body, but 3 parts are given",
            "",
            "(let ((x 1)) true true)",
        ),
        (
            "(let (()) true)",
            "a binding of `let` needs a name and a value",
            "the name and the value are missing",
            "()",
        ),
        (
            "(let ((1)) true)",
            "a binding of `let` needs a name and a value",
            "only 1 part is given",
            "(1)",
        ),
        (
            "(let ((x 1 2)) true)",
            "a binding of `let` takes a name and a value, but 3 parts are given",
            "",
            "(x 1 2)",
        ),
        (
            "(let ((x (f)) y) true)",
            "each binding of `let` must be in brackets with its value",
            "",
            "y",
        ),
        (
            "(let ((x (let)) y) true)",
            "each binding of `let` must be in brackets with its value",
            "",
            "y",
        ),
        (
            "(let (let 5) true)",
            "each binding of `let` must be in brackets with its value",
            "",
            "let",
        ),
        (
            "(let 5 true)",
            "the bindings of `let` must be in brackets",
            "",
            "5",
        ),
        (
            "(let (((f) 1)) true)",
            "a name is needed here, not `(f)`",
            "",
            "(f)",
        ),
        (
            "(let ((z 1)) (5 1))",
            "an expression in brackets must start with an operator or a function",
            "this is not a name",
            "5",
        ),
        (
            "(let ((z (5 1))) true)",
            "an expression in brackets must start with an operator or a function",
            "this is not a name",
            "5",
        ),
        ("(!)", "`!` needs an expression, then attributes", "", "(!)"),
        (
            "(! true :a b c)",
            "`!` needs an expression, then attributes",
            "this is not an attribute",
            "c",
        ),
        (
            "(! true (! true))",
            "`!` needs an expression, then attributes",
            "this is not an attribute",
            "(! true)",
        ),
        (
            "(! (! true) :a)",
            "`!` needs an expression, then attributes",
            "the attributes are missing",
            "(! true)",
        ),
        (
            "(! true (not true))",
            "`!` needs an expression, then attributes",
            "this is not an attribute",
            "(not true)",
        ),
        (
            "(! :named)",
            "`!` needs an expression, then attributes",
            "the expression must come first",
            "(! :named)",
        ),
        (
            "(! :named (n))",
            "`!` needs an expression, then attributes",
            "the expression must come first",
            "(! :named (n))",
        ),
        (
            "(! :named n true)",
            "`!` needs an expression, then attributes",
            "the expression must come first",
            "(! :named n true)",
        ),
        (
            "(let ((x 1 2)))",
            "`let` needs a list of bindings and one body",
            "only 1 part is given",
            "(let ((x 1 2)))",
        ),
    ] {
        let script = format!("(assert {term})");
        let error = refuse(&script);
        assert_eq!(code(&error), "term-shape", "{script}");
        assert_eq!(said(&error)[..2], [message, label], "{script}");
        assert_eq!(marked(&script, &error), part, "{script}");
    }
    // The command before ends like the start of a `let`.
    let script = "(set-info :a (let)) (assert (5 1))";
    assert!(said(&refuse(script))[0].starts_with("an expression"));
}

/// The search for what surrounds a name passes each part of the command at
/// most once, whatever its form.
#[test]
fn the_work_of_explaining_a_name_grows_only_with_its_command() {
    let steps = |script: &str| {
        STEPS.set(0);
        refuse(script);
        STEPS.get()
    };
    for (start, repeated, middle, end) in [
        ("(assert ", "(not ", "y", ")"),
        ("(assert (and ", "true ", "y", ""),
        ("(assert (and ", "(not true) ", "y", ""),
        ("(assert (and ", "|true|", " |y|", ""),
        ("(assert ", "(let ((z ", "(5 1)", ")) true)"),
        ("(assert (let (", "(z 1) ", "(5 1)) true", ""),
    ] {
        let script = |count: usize| {
            let close = if start.contains("(assert (") { ")" } else { "" };
            format!(
                "{start}{}{middle}{}{close})",
                repeated.repeat(count),
                end.repeat(count)
            )
        };
        let (small, large) = (steps(&script(1_000)), steps(&script(8_000)));
        assert!(
            large < 9 * small && large < 2 * script(8_000).len() as u32,
            "{repeated}: {small} {large}"
        );
    }
}

/// What a name stands for, as this test reads the script.
#[derive(Clone, Debug, PartialEq)]
enum Role {
    Constant,
    /// The number of its arguments.
    Function(usize),
    Type,
}

/// What each name of a level stands for, as a type or not, and where it is
/// declared.
type Level<'a> = HashMap<(bool, &'a str), (Role, usize)>;

/// The names that the commands before a refused one left in scope.
#[derive(Default)]
struct Scope<'a> {
    /// Global names are in the first one.
    levels: Vec<Level<'a>>,
    /// Where each constant or function was declared last.
    declared: HashMap<&'a str, usize>,
}

impl<'a> Scope<'a> {
    fn after(commands: &[Item<'a>]) -> Self {
        let mut scope = Self {
            levels: vec![HashMap::new()],
            ..Self::default()
        };
        let mut global = false;
        for command in commands {
            let args = &command.items[1..];
            let role = match command.items[0].text {
                "push" => {
                    scope.levels.push(HashMap::new());
                    continue;
                }
                "pop" => {
                    scope.levels.pop();
                    continue;
                }
                "set-option" => {
                    global = args[1].text == "true";
                    continue;
                }
                "declare-const" => Role::Constant,
                "declare-sort" => Role::Type,
                "declare-fun" | "define-fun" if args[1].items.is_empty() => Role::Constant,
                "declare-fun" | "define-fun" => Role::Function(args[1].items.len()),
                _ => continue,
            };
            let name = args[0].name().unwrap();
            if role != Role::Type {
                scope.declared.insert(name, args[0].start);
            }
            let level = if global { 0 } else { scope.levels.len() - 1 };
            let key = (role == Role::Type, name);
            scope.levels[level].insert(key, (role, args[0].start));
        }
        scope
    }
    fn find(&self, is_type: bool, name: &str) -> Option<&(Role, usize)> {
        self.levels
            .iter()
            .flatten()
            .find(|(key, _)| **key == (is_type, name))
            .map(|(_, found)| found)
    }
}

/// The items from `item` down to the one that holds byte `at`, each with what
/// it is in the one before, and the local names that are visible there.
fn path<'i, 'a>(
    item: &'i Item<'a>,
    at: usize,
    locals: &mut HashSet<&'a str>,
) -> Vec<(&'i Item<'a>, &'static str)> {
    let mut path = vec![(item, "command")];
    let (mut item, mut part) = (item, "command");
    while item.start != at {
        let holds = |child: &Item| (child.start..child.start + child.text.len()).contains(&at);
        let Some(index) = item.items.iter().position(holds) else {
            break;
        };
        let word = item.items[0].name().unwrap_or_default();
        part = match (part, word, index) {
            ("command", "assert", 1) | ("command", "define-fun", 4) => "term",
            ("term", "let", 1) => "bindings",
            ("term", "let" | "!", 3..) | ("term", "!", 2) => "unread",
            ("term", _, 0) => "head",
            ("term", ..) => "term",
            ("bindings", ..) => "binding",
            ("binding", _, 0) => "name",
            ("binding", _, 1) => "term",
            _ => "unread",
        };
        let binds = match path.last().unwrap().1 {
            "command" if part == "term" && index == 4 => Some(2),
            "term" if part == "term" && word == "let" => Some(1),
            _ => None,
        };
        if let Some(binds) = binds {
            let bindings = item.items[binds].items.iter();
            locals.extend(bindings.map(|b| b.items[0].name().unwrap()));
        }
        item = &item.items[index];
        path.push((item, part));
    }
    path
}

/// The operators of SMT-LIB's Core, Ints and Reals theories.
const OPERATORS: [&str; 22] = [
    "not", "=>", "and", "or", "xor", "=", "distinct", "ite", "-", "+", "*", "div", "mod", "abs",
    "<=", "<", ">=", ">", "/", "to_real", "to_int", "is_int",
];
const FOREIGN: [(&str, &str); 7] = [
    ("==", "="),
    ("!=", "distinct"),
    ("&&", "and"),
    ("||", "or"),
    ("implies", "=>"),
    ("iff", "="),
    ("if", "ite"),
];

/// The first text between the marks of a help, and how the script reads when
/// it is followed: `text` stands in place of `item`.
fn replaced(script: &str, item: &Item, text: &str) -> String {
    let end = item.start + item.text.len();
    format!("{}{text}{}", &script[..item.start], &script[end..])
}

/// Compare what the refusal of a formula says with this test's own reading of
/// the script, and follow its advice.
fn what_it_says_is_so(script: &str, error: &SmtError) -> Option<&'static str> {
    let text = error.report.text(Some(script), false);
    let at = error.offset? as usize;
    let label = error.report.diagnostics[0].label.as_deref();
    if label.is_some_and(|label| label.starts_with("in the body of `")) {
        return None;
    }
    let commands = items(script, &mut 0);
    let index = commands.iter().rposition(|command| command.start <= at)?;
    let command = &commands[index];
    if !matches!(command.items.first()?.text, "assert" | "define-fun") {
        return None;
    }
    let mut locals = HashSet::new();
    let scope = Scope::after(&commands[..index]);
    let path = path(command, at, &mut locals);
    let [.., (list, _), (item, part)] = path[..] else {
        return None;
    };
    let name = item.name().unwrap_or_default();
    let first = part == "head";
    let local = locals.contains(name);
    let global = scope.find(false, name).filter(|_| !local);
    let role = global.map(|(role, _)| role.clone());
    let [message, label, help] = said(error);
    let second = first.then(|| list.items.get(1)).flatten();
    let operator = second.and_then(|second| {
        let foreign = FOREIGN.iter().find(|(text, _)| *text == second.text);
        let name = second.name()?;
        let free = !locals.contains(name) && scope.find(false, name).is_none();
        let own = OPERATORS.iter().find(|operator| **operator == name);
        foreign.map(|(_, own)| own).or(own).filter(|_| free)
    });
    let found = code(error);
    let marks_item = marked(script, error) == item.text;
    let follow = |script: &str| SmtSession::default().run_script(script).err();
    let place = related(script, error);
    match found {
        "recursive-definition" => {
            assert_eq!(command.items[1].name(), Some(name), "{text}");
            assert!(!local && role.is_none() && marks_item, "{text}");
        }
        "missing-arguments" => {
            assert!(!first && !local && marks_item, "{text}");
            match role {
                Some(Role::Function(takes)) => {
                    let plural = if takes == 1 { "" } else { "s" };
                    let needs = format!("is a function and needs {takes} argument{plural}");
                    assert!(message.ends_with(&needs), "{text}");
                    assert_eq!(place, Some((global.unwrap().1, "declared here")), "{text}");
                }
                _ => {
                    assert!(OPERATORS.contains(&name), "{text}");
                    assert!(
                        message.ends_with("is an operator and needs arguments"),
                        "{text}"
                    );
                }
            }
        }
        "not-a-function" | "operator-order" => {
            assert!(first && marks_item, "{text}");
            assert_eq!(operator.is_some(), found == "operator-order", "{text}");
            if message.contains("a constant") {
                assert_eq!(role, Some(Role::Constant), "{text}");
            } else if message.contains("a value here") {
                assert!(local || matches!(name, "true" | "false"), "{text}");
            } else {
                assert!(
                    item.name().is_none() && message.starts_with("an expression"),
                    "{text}"
                );
            }
            if found == "not-a-function" {
                let declared = global
                    .map(|(_, at)| *at)
                    .filter(|_| role == Some(Role::Constant));
                assert_eq!(place.map(|(at, _)| at), declared, "{text}");
                let given = list.items.len() - 1;
                let count = label.split(' ').nth(2).and_then(|count| count.parse().ok());
                assert_eq!(count.unwrap_or(0), given, "{text}");
            }
        }
        "negative-number" => {
            let digits = name.strip_prefix('-').unwrap();
            assert!(digits.bytes().all(|b| b.is_ascii_digit()), "{text}");
            assert!(!local && role.is_none(), "{text}");
        }
        "unknown-symbol" => {
            assert!(!local && marks_item, "{text}");
            // Whether a `let` around the name binds it, and holds it in a value.
            let beside = path.iter().any(|(list, part)| {
                let binds = |pair: &Item| pair.items[0].name() == Some(name);
                *part == "bindings" && list.items.iter().any(binds)
            });
            assert_eq!(message.ends_with("has no value here"), beside, "{text}");
            if beside {
                return Some(found);
            }
            assert!(
                role.is_none() || (first && role == Some(Role::Constant)),
                "{text}"
            );
            let is_type = matches!(name, "Int" | "Bool") || scope.find(true, name).is_some();
            let popped = scope.declared.get(name).filter(|_| role.is_none());
            assert_eq!(
                message.ends_with("is a type, not a constant or function"),
                is_type,
                "{text}"
            );
            if !is_type {
                assert_eq!(
                    message.ends_with("is no longer declared"),
                    popped.is_some(),
                    "{text}"
                );
                assert!(
                    popped.is_none() || place.map(|(at, _)| at) == popped.copied(),
                    "{text}"
                );
            }
            if message.ends_with("is not an operator") {
                assert!(
                    FOREIGN.iter().any(|(foreign, _)| *foreign == item.text),
                    "{text}"
                );
            }
        }
        "term-shape" => {
            if let Some(missing) = label.strip_suffix(" missing") {
                let parts = item.items.len() - usize::from(!message.starts_with("a binding"));
                let count = missing.matches("the ").count();
                assert_eq!(parts + count, 2, "{text}");
            }
            let place = match part {
                "bindings" => "the bindings of `let` must be in brackets",
                "name" => "a name is needed here",
                "binding" => "binding of `let`",
                "unread" => "`!` needs an expression",
                _ => "",
            };
            assert!(message.contains(place), "{part}: {text}");
            assert_eq!(part == "name", message.starts_with("a name"), "{text}");
            assert_eq!(
                part == "binding",
                message.contains("binding of `let`"),
                "{text}"
            );
            let heads = message.starts_with("an expression in brackets must");
            assert!(
                !heads || (first && item.name().is_none() && operator.is_none()),
                "{text}"
            );
            if message == "an expression cannot be empty" {
                assert!(item.text == "( )" && marks_item, "{text}");
            }
        }
        _ => return None,
    }
    // Follow the advice. What it was given for must then be in order.
    let diagnostic = &error.report.diagnostics[0];
    let Some(advice) = diagnostic.help.as_ref() else {
        return Some(found);
    };
    let quoted = help.split('`').nth(1);
    if let Some(new) = &advice.replacement {
        let alone = marked(script, error) == list.text && found == "negative-number";
        let part = if alone { list } else { item };
        let next = follow(&replaced(script, part, new));
        let again = next.filter(|next| next.offset == Some(part.start as u32));
        let again = again.map(|next| code(&next));
        let same = [
            "unknown-symbol",
            "negative-number",
            "term-shape",
            "missing-arguments",
            "not-a-function",
        ];
        assert!(
            again.is_none_or(|code| !same.contains(&code)),
            "{again:?} {text}"
        );
        if let Some((at, "a similar name")) = place {
            let near = new.trim_matches('|');
            assert_eq!(
                scope.find(false, near).map(|(_, at)| *at),
                Some(at),
                "{text}"
            );
            assert!(!locals.contains(near), "{text}");
        }
    } else if found == "operator-order" {
        assert_eq!(list.items.len(), 3, "{text}");
        let [left, _, right] = &list.items[..] else {
            unreachable!()
        };
        let swapped = format!("({} {} {})", operator.unwrap(), left.text, right.text);
        assert_eq!(quoted, Some(&*swapped), "{text}");
        if let Some(next) = follow(&replaced(script, list, &swapped)) {
            // The expression is in order, though its place may need another type.
            let inside = list.start..list.start + swapped.len();
            let its_place = next.offset == Some(list.start as u32)
                && matches!(code(&next), "type-mismatch" | "argument-type");
            let at = next.offset.map_or(usize::MAX, |at| at as usize);
            assert!(its_place || !inside.contains(&at), "{text}\n{next}");
        }
    } else if help.starts_with("declare it first") {
        let declare = quoted
            .unwrap()
            .replace("TYPE ...", "Int")
            .replace("TYPE", "Int");
        let next = format!(
            "{}{declare} {}",
            &script[..command.start],
            &script[command.start..]
        );
        if let Some(next) = follow(&next) {
            let there = next.offset == Some((at + declare.len() + 1) as u32);
            // The type is only an example where the help says TYPE.
            let example = quoted.unwrap().contains("TYPE")
                && matches!(code(&next), "type-mismatch" | "argument-type");
            let moved = code(&next) == "operator-order";
            assert!(!there || example || moved, "{text}\n{next}");
        }
    }
    Some(found)
}

/// A random formula in which the names of forms and operators are also names of
/// bindings, parameters and heads.
fn confusing(rng: &mut XorShift, depth: u32) -> String {
    const NAMES: [&str; 24] = [
        "let",
        "!",
        "ite",
        "assert",
        "define-fun",
        "and",
        "not",
        "+",
        "-",
        "=",
        "as",
        "_",
        "forall",
        "lambda",
        "match",
        "par",
        "true",
        "Int",
        "a",
        "b",
        "|let|",
        "if",
        "5",
        "( )",
    ];
    let name = NAMES[rng.below(24) as usize];
    if depth == 0 || rng.below(5) == 0 {
        return name.into();
    }
    let mut next = || confusing(rng, depth - 1);
    let (x, y, z) = (next(), next(), next());
    let other = NAMES[rng.below(24) as usize];
    match rng.below(12) {
        0..3 => format!("( let ( ( {name} {x} ) ( {other} {y} ) ) {z} )"),
        3..5 => format!("( let ( ( {name} {x} ) ) {y} )"),
        5 => format!("( let {x} {y} )"),
        6 => format!("( let ( {x} ( {name} {y} ) ) {z} )"),
        7 => format!("( ! {x} :named {y} )"),
        8 => format!("( {name} )"),
        9 => format!("( {name} {x} )"),
        10 => format!("( {name} {x} {y} )"),
        _ => format!("( {x} {y} {z} )"),
    }
}

/// Wherever such a name stands, the report is about what is there.
#[test]
fn what_is_said_of_a_name_that_is_also_a_form_is_so() {
    let mut rng = XorShift(0xbb67_ae85_84ca_a73b);
    let mut beside = 0;
    for round in 0..5_400 {
        let formula = confusing(&mut rng, 1 + round % 4);
        let parameter = ["let", "!", "ite", "and", "as", "a"][rng.below(6) as usize];
        let script = match rng.below(3) {
            0 => format!("( define-fun f ( ( {parameter} Int ) ) Bool {formula} )"),
            1 => format!("( set-info :a ( let ) ) ( assert {formula} )"),
            _ => format!("( declare-const a Int ) ( assert {formula} )"),
        };
        if let Err(error) = SmtSession::default().run_script(&script) {
            what_it_says_is_so(&script, &error);
            beside += usize::from(said(&error)[0].ends_with("has no value here"));
        }
    }
    assert!(beside > 9, "{beside}");
}

/// Formulas damaged word by word, after declarations that come and go.
#[test]
fn what_is_said_about_a_damaged_formula_is_so() {
    const COMMANDS: [&str; 21] = [
        "( declare-const x Int )",
        "( declare-const |x| Bool )",
        "( declare-const count Int )",
        "( declare-const b Bool )",
        "( declare-const == Int )",
        "( declare-sort S 0 )",
        "( declare-const S Int )",
        "( declare-fun f ( Int ) Int )",
        "( declare-fun g ( Int Bool ) Bool )",
        "( define-fun x ( ) Int 1 )",
        "( define-fun h ( ( v Int ) ) Int ( + v 1 ) )",
        "( push 1 )",
        "( pop 1 )",
        "( set-option :global-declarations true )",
        "( set-option :global-declarations false )",
        "( assert ( = ( f x ) ( + count 1 ) ) )",
        "( assert ( let ( ( y x ) ( f 2 ) ) ( and b ( > y f ) ( g y b ) ) ) )",
        "( assert ( ! ( => b ( ite b ( < x 3 ) ( not b ) ) ) :named n ) )",
        "( assert ( => b ( ( f count ) > 3 ) ) )",
        "( define-fun k ( ( x Int ) ( p Bool ) ) Bool ( or p ( > ( h x ) ( * 2 x ) ) ) )",
        "( define-fun m ( ) Int ( let ( ( m 1 ) ) ( - m count ) ) )",
    ];
    const WORDS: [&str; 34] = [
        "x",
        "|x|",
        "y",
        "b",
        "f",
        "g",
        "h",
        "k",
        "m",
        "p",
        "S",
        "Int",
        "cuont",
        "-count",
        "-5",
        "( -5 )",
        "==",
        "!=",
        "&&",
        "||",
        "=",
        ">",
        "and",
        "xor",
        "mod",
        "true",
        "let",
        "!",
        "( )",
        "( x )",
        "( x > 3 )",
        "( b && b )",
        "7",
        "forall",
    ];
    let mut rng = XorShift(0x6a09_e667_f3bc_c909);
    let mut codes: HashMap<&str, usize> = HashMap::new();
    for _ in 0..3_700 {
        let mut script: Vec<&str> = Vec::new();
        // Most scripts declare every name first, so that a formula is reached.
        let declared = rng.below(4) > 0;
        if declared {
            script.extend(
                [0, 2, 3, 7, 8, 10]
                    .iter()
                    .flat_map(|&i| COMMANDS[i].split(' ')),
            );
        }
        for _ in 0..3 + rng.below(7) {
            let start = if declared { 11 } else { 0 };
            let index = (start + rng.below(21 - start)) as usize;
            let mut command: Vec<&str> = COMMANDS[index].split(' ').collect();
            if index > 14 && rng.below(3) > 0 {
                // Only inside the formula.
                let formula = command.len() as u64 - 4;
                let i = 2 + rng.below(formula) as usize;
                let j = 2 + rng.below(formula) as usize;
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
            if let Some(code) = what_it_says_is_so(&script, &error) {
                *codes.entry(code).or_default() += 1;
                if said(&error)[2].starts_with("did you mean `(") {
                    *codes.entry("swapped").or_default() += 1;
                }
            }
        }
    }
    for code in [
        "unknown-symbol",
        "negative-number",
        "operator-order",
        "swapped",
        "not-a-function",
        "missing-arguments",
        "recursive-definition",
        "term-shape",
    ] {
        assert!(
            codes.get(code).is_some_and(|&n| n >= 2),
            "{code}: {codes:?}"
        );
    }
}

/// The rewrite that the help of `xor` or `abs` gives, put in place of the
/// expression, is true exactly where the expression is; the truth of each case
/// is worked out by hand.
#[test]
fn the_help_for_xor_and_abs_rewrites_the_expression() {
    let start = "(declare-const p Bool) (declare-const q Bool) (declare-const r Bool) \
                 (declare-const x Int) (declare-fun f (Int) Int)";
    for (formula, term, rewrite, cases) in [
        (
            "TERM",
            "(xor p q)",
            "(not (= p q))",
            &[
                ("(assert p) (assert q)", "unsat"),
                ("(assert p) (assert (not q))", "sat"),
                ("(assert (not p)) (assert (not q))", "unsat"),
            ][..],
        ),
        (
            "TERM",
            "(xor p (not q) r)",
            "(not (= (not (= p (not q))) r))",
            &[
                ("(assert p) (assert q) (assert r)", "unsat"),
                ("(assert (not p)) (assert q) (assert (not r))", "unsat"),
                ("(assert p) (assert (not q)) (assert (not r))", "unsat"),
                ("(assert p) (assert (not q)) (assert r)", "sat"),
                ("(assert (not p)) (assert (not q)) (assert (not r))", "sat"),
            ][..],
        ),
        (
            "(= TERM 3)",
            "(abs x)",
            "(ite (< x 0) (- x) x)",
            &[
                ("(assert (= x (- 3)))", "sat"),
                ("(assert (= x 3))", "sat"),
                ("(assert (= x 2))", "unsat"),
            ][..],
        ),
        (
            "(= TERM 1)",
            "(abs (f x))",
            "(ite (< (f x) 0) (- (f x)) (f x))",
            &[
                ("(assert (= (f x) (- 1)))", "sat"),
                ("(assert (= (f x) 0))", "unsat"),
            ][..],
        ),
    ] {
        let script = format!(
            "{start} (assert {}) (check-sat)",
            formula.replace("TERM", term)
        );
        let error = refuse(&script);
        assert_eq!(code(&error), "unsupported-operator", "{script}");
        assert_eq!(marked(&script, &error), &term[1..4], "{script}");
        assert_eq!(
            said(&error)[2],
            format!("write `{rewrite}` instead"),
            "{script}"
        );
        for (case, truth) in cases {
            let rewritten = formula.replace("TERM", rewrite);
            let script = format!("{start} {case} (assert {rewritten}) (check-sat)");
            let answers = SmtSession::default().run_script(&script).expect(&script);
            assert_eq!(answers, [*truth], "{script}");
        }
    }
}

#[test]
fn the_help_for_xor_and_abs_is_general_where_the_parts_cannot_be_quoted() {
    let long = format!("(+ x {})", "1 ".repeat(40));
    let start = "(declare-const p Bool) (declare-const x Int)";
    for (expression, help) in [
        (
            "(xor (and p ; a comment\n p) p)".to_owned(),
            "write `(not (= p q))` in place of `(xor p q)`, and nest it for more formulas",
        ),
        (
            format!("(= (abs {long}) 1)"),
            "write `(ite (< x 0) (- x) x)` in place of `(abs x)`",
        ),
        // A rewrite that copied a part holding `xor`, `abs` or a `:named`
        // annotation would keep a refused operator or name a term twice.
        (
            "(xor (xor p q) p)".to_owned(),
            "write `(not (= p q))` in place of `(xor p q)`, and nest it for more formulas",
        ),
        (
            "(xor (! p :named a) q)".to_owned(),
            "write `(not (= p q))` in place of `(xor p q)`, and nest it for more formulas",
        ),
        (
            "(= (abs (! x :named n)) 1)".to_owned(),
            "write `(ite (< x 0) (- x) x)` in place of `(abs x)`",
        ),
    ] {
        let script = format!("{start} (declare-const q Bool) (assert {expression}) (check-sat)");
        assert_eq!(said(&refuse(&script))[2], help, "{script}");
    }
    // Of nested `abs`, the inner one is reported, and its rewrite holds no
    // `abs`.
    let script = format!("{start} (assert (= (abs (abs x)) 1)) (check-sat)");
    let error = refuse(&script);
    let inner = script.find("(abs x)").unwrap() + 1;
    let mark = marked(&script, &error);
    assert_eq!(mark, "abs");
    assert_eq!(mark.as_ptr() as usize - script.as_ptr() as usize, inner);
    assert_eq!(said(&error)[2], "write `(ite (< x 0) (- x) x)` instead");
}

#[test]
fn a_name_given_twice_at_once_is_refused_with_both_places() {
    let twice = "one `let` gives `x` two values";
    let named = "two parameters are named `x`";
    for (script, message, label, first) in [
        (
            "(assert (let ((x 1) (x 2)) (= x 2)))",
            twice,
            "given a value",
            "x 1",
        ),
        (
            "(assert (let ((|x| 1) (y 3) (x 2)) (= x y)))",
            twice,
            "given a value",
            "|x| 1",
        ),
        // The outer `let` gives `x` its own value, so only the inner one repeats it.
        (
            "(assert (let ((x 1) (w 4)) (let ((y x) (x 5) (x w)) (= x y))))",
            twice,
            "given a value",
            "x 5",
        ),
        (
            "(define-fun f ((y Int)) Int (let ((x y) (x 2)) x))",
            twice,
            "given a value",
            "x y",
        ),
        (
            "(define-fun f ((x Int) (x Int)) Int x)",
            named,
            "named",
            "x Int",
        ),
        (
            "(define-fun f ((y Int) (x Int) (z Int) (x Bool)) Int y)",
            named,
            "named",
            "x Int",
        ),
    ] {
        let error = refuse(script);
        assert_eq!(error.report.diagnostics[0].code, "name-taken", "{script}");
        assert_eq!(
            said(&error),
            [message, &format!("{label} again here"), ""],
            "{script}"
        );
        assert_eq!(marked(script, &error), "x", "{script}");
        let start = script.find(&format!("({first}")).unwrap() + 1;
        let place = format!("{label} here first");
        assert_eq!(related(script, &error), Some((start, &*place)), "{script}");
        let again = error.offset.unwrap() as usize;
        assert!(again > start, "{script}");
    }
}

#[test]
fn a_name_given_again_inside_hides_the_outer_one() {
    // By the scope rules of SMT-LIB: the inner value holds in the inner body.
    let script = "(declare-const x Int) \
        (define-fun f ((x Int) (y Int)) Int (let ((x y) (y x)) (- x y))) \
        (assert (not (= (f 1 5) 4))) \
        (check-sat)";
    assert_eq!(SmtSession::default().run_script(script).unwrap(), ["unsat"]);
    let script =
        "(assert (let ((x 1) (y 2)) (let ((x (+ x y)) (z x)) (and (= x 3) (= z 1))))) (check-sat)";
    assert_eq!(SmtSession::default().run_script(script).unwrap(), ["sat"]);
}
