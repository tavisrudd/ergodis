use super::super::{SmtOptions, SmtSession};
use super::*;
use serde_json::{json, Value};

/// The document of `script`, and its error's code if it fails. Integers
/// beyond `i64` are written as text.
fn run(script: &str, options: SmtOptions) -> (Value, Option<&'static str>) {
    let mut checks = Vec::new();
    let result = SmtSession::new(options).run_script_with(script, &mut |check| {
        checks.extend(check.outcome(|integer| match i64::try_from(integer) {
            Ok(narrow) => json!(narrow),
            Err(_) => json!(integer.to_string()),
        }));
    });
    let document = serde_json::to_value(SmtResult::new(&result, checks)).unwrap();
    (document, result.err().map(|e| e.report.diagnostics[0].code))
}

#[track_caller]
fn answers(script: &str, output: &str, checks: Value) {
    let (document, error) = run(script, SmtOptions::default());
    assert_eq!(document, json!({ "output": output, "checks": checks }));
    assert_eq!(error, None);
}

fn sat(model: Value) -> Value {
    json!({ "answer": "sat", "model": model, "certificate_checked": true })
}

#[test]
fn a_name_is_its_spelling_without_bars() {
    answers(
        "(declare-const |(| Int)(declare-const |a\nunsat\nb| Bool)(declare-const |x| Int)
         (declare-const || Int)
         (assert (= |(| 1))(assert |a\nunsat\nb|)(assert (= x 2))(assert (= || 3))
         (check-sat)(check-sat)",
        "sat\nsat\n",
        json!([
            sat(json!({ "(": 1, "a\nunsat\nb": true, "x": 2, "": 3 })),
            sat(json!({ "(": 1, "a\nunsat\nb": true, "x": 2, "": 3 })),
        ]),
    );
}

#[test]
fn the_largest_and_smallest_integers_are_exact() {
    answers(
        "(declare-const high Int)(declare-const low Int)(declare-const odd Int)
         (assert (= high 9223372036854775807))
         (assert (= low (- (- 9223372036854775807) 1)))
         (assert (= odd 9007199254740993))
         (check-sat)",
        "sat\n",
        json!([sat(json!({
            "high": 9223372036854775807i64,
            "low": -9223372036854775808i64,
            "odd": 9007199254740993i64,
        }))]),
    );
}

#[test]
fn values_of_declared_types_are_numbered_across_the_types() {
    answers(
        "(declare-sort Color 0)(declare-sort Shape 0)
         (declare-const a Color)(declare-const b Color)(declare-const c Color)
         (declare-const p Shape)(declare-const q Shape)(declare-const r Shape)
         (assert (distinct a b))(assert (= a c))(assert (distinct p q))(assert (= q r))
         (check-sat)(get-model)",
        "sat\n(model
  (define-fun a () Color (as @0 Color))
  (define-fun b () Color (as @1 Color))
  (define-fun c () Color (as @0 Color))
  (define-fun p () Shape (as @0 Shape))
  (define-fun q () Shape (as @1 Shape))
  (define-fun r () Shape (as @1 Shape))
)\n",
        json!([sat(
            json!({ "a": 0, "b": 1, "c": 0, "p": 2, "q": 3, "r": 3 })
        )]),
    );
}

#[test]
fn each_check_has_the_constants_of_its_scope() {
    answers(
        "(declare-const x Int)(declare-fun f (Int) Int)(assert (= x (- 7)))(check-sat)
         (push 1)(declare-const y Int)(assert (= y (+ x 1)))(check-sat)
         (assert (> x 0))(check-sat)
         (pop 1)(check-sat)",
        "sat\nsat\nunsat\nsat\n",
        json!([
            sat(json!({ "x": -7 })),
            sat(json!({ "x": -7, "y": -6 })),
            { "answer": "unsat", "certificate_checked": true },
            sat(json!({ "x": -7 })),
        ]),
    );
}

#[test]
fn printing_a_model_changes_only_the_output() {
    let script = "(declare-const x Int)(declare-const on Bool)(assert (= x (- 7)))(assert (not on))(check-sat)";
    let checks = json!([sat(json!({ "x": -7, "on": false }))]);
    answers(script, "sat\n", checks.clone());
    answers(
        &format!("{script}(get-model)"),
        "sat\n(model\n  (define-fun on () Bool false)\n  (define-fun x () Int (- 7))\n)\n",
        checks,
    );
}

#[test]
fn a_mistake_keeps_the_checks_before_it() {
    let script = "(declare-const x Int)(assert (= x 3))(check-sat)(assert (> y 1))(check-sat)";
    let (document, error) = run(script, SmtOptions::default());
    let checks = json!([sat(json!({ "x": 3 }))]);
    assert_eq!(document, json!({ "output": "sat\n", "checks": checks }));
    assert_eq!(error, Some("unknown-symbol"));
    // A model value beyond 64 bits is an answer like any other.
    let script = "(declare-const x Int)(check-sat)(assert (= x 18446744073709551616))(check-sat)";
    let checks = json!([
        sat(json!({ "x": 0 })),
        sat(json!({ "x": "18446744073709551616" }))
    ]);
    answers(script, "sat\nsat\n", checks);
}

#[test]
fn an_unchecked_answer_says_so_and_a_race_does_not_matter() {
    let script = "(declare-const x Int)(assert (= x 3))(check-sat)(assert (> x 3))(check-sat)
                  (pop 0)(declare-const y Int)(check-sat)";
    for checking in [false, true] {
        for race in [false, true] {
            let mut options = SmtOptions::default();
            (options.checking, options.race) = (checking, race);
            let (document, error) = run(script, options);
            let checks = json!([
                { "answer": "sat", "model": { "x": 3 }, "certificate_checked": checking },
                { "answer": "unsat", "certificate_checked": checking },
                { "answer": "unsat", "certificate_checked": checking },
            ]);
            let output = "sat\nunsat\nunsat\n";
            assert_eq!(document, json!({ "output": output, "checks": checks }));
            assert_eq!(error, None);
        }
    }
}

fn unknown(reason: &str) -> Value {
    json!([{ "answer": "unknown", "reason": reason }])
}

#[test]
fn a_split_needs_its_lower_side_within_64_bits() {
    // `x` is half of an odd number, so it has no value. The search shows that
    // by a split into the integers on each side of the half.
    for (twice, inside) in [
        ("1999999999999", true),         // 999999999999 and 10^12
        ("2000000000001", true),         // 10^12 and 1000000000001
        ("(- 2000000000001)", true),     // -1000000000001 and -10^12
        ("18446744073709551613", true),  // 2^63 - 2 and 2^63 - 1
        ("18446744073709551615", true),  // 2^63 - 1 and 2^63
        ("18446744073709551617", false), // 2^63 and 2^63 + 1
        ("36893488147419103233", false), // 2^64 and 2^64 + 1
    ] {
        let script = format!("(declare-const x Int)(assert (= (* 2 x) {twice}))(check-sat)");
        match inside {
            true => answers(
                &script,
                "unsat\n",
                json!([{ "answer": "unsat", "certificate_checked": true }]),
            ),
            false => answers(&script, "unknown\n", unknown("integer-range")),
        }
    }
}

#[test]
fn a_small_fraction_of_huge_numbers_is_split() {
    // The first two equations give `a` the value 4/13 and `e` -5/13, so no
    // integers satisfy them. Each later one divides by 10^6, so `z` is
    // 4 / (13 * 10^24): a small value whose denominator has more than 64
    // bits, which the search splits like any other.
    answers(
        "(declare-const z Int)(declare-const d Int)(declare-const c Int)
         (declare-const b Int)(declare-const a Int)(declare-const e Int)
         (declare-const big Int)
         (assert (= (+ (* 7 a) (* 3 e)) 1))(assert (= (+ (* 5 a) (* 4 e)) 0))
         (assert (= (* 1000000 b) a))(assert (= (* 1000000 c) b))
         (assert (= (* 1000000 d) c))(assert (= (* 1000000 z) d))
         (assert (> big 36893488147419103232))
         (check-sat)",
        "unsat\n",
        json!([{ "answer": "unsat", "certificate_checked": true }]),
    );
}

#[test]
fn a_search_without_room_says_memory() {
    let script = "(declare-const x Int)(declare-const y Int)
                  (assert (or (< x y) (> x (+ y 1))))(check-sat)";
    let mut options = SmtOptions::default();
    // Room for the formulas but not for what the search reserves.
    options.limits.max_learned_bytes = 1 << 16;
    let (document, error) = run(script, options);
    assert_eq!(document["checks"], unknown("memory"));
    assert_eq!(error, None);
    // With a race both searches stop so.
    options.race = true;
    assert_eq!(run(script, options).0["checks"], unknown("memory"));
}

/// `x0 < x1 < ... < x(n-1)`, with `x0 > low` when given.
fn strict_chain(n: usize, low: Option<i64>) -> String {
    let mut script: String = (0..n)
        .map(|i| format!("(declare-const x{i} Int)"))
        .collect();
    for i in 0..n - 1 {
        script += &format!("(assert (< x{i} x{}))", i + 1);
    }
    if let Some(low) = low {
        script += &format!("(assert (> x0 {low}))");
    }
    script + "(check-sat)"
}

#[test]
fn a_long_chain_of_strict_inequalities_is_sat() {
    // Pivoting this chain would fill the tableau's rows in quadratically.
    let n = 5000;
    let (document, error) = run(&strict_chain(n, Some(3)), SmtOptions::default());
    assert_eq!(error, None);
    let check = &document["checks"][0];
    assert_eq!(check["answer"], "sat");
    assert_eq!(check["certificate_checked"], true);
    let value = |i: usize| {
        check["model"][format!("x{i}")]
            .as_i64()
            .expect("an integer")
    };
    assert!(value(0) > 3);
    assert!((1..n).all(|i| value(i) > value(i - 1)));
}

#[test]
fn a_long_closed_chain_of_strict_inequalities_is_unsat() {
    let n = 5000;
    let script = strict_chain(n, None).replace(
        "(check-sat)",
        &format!("(assert (< x{} x0))(check-sat)", n - 1),
    );
    let (document, error) = run(&script, SmtOptions::default());
    assert_eq!(error, None);
    assert_eq!(
        document["checks"][0],
        json!({ "answer": "unsat", "certificate_checked": true })
    );
}

/// The answer and whether its certificate was checked, for `script`, with
/// the limits the command uses.
fn checked_answer(script: &str) -> (String, bool) {
    let options = SmtOptions::new(crate::solver::SolveLimits::governed(None));
    let (document, error) = run(script, options);
    assert_eq!(error, None);
    let check = &document["checks"][0];
    let answer = check["answer"].as_str().expect("an answer").to_owned();
    (answer, check["certificate_checked"] == true)
}

#[test]
fn a_chain_with_a_disjunction_is_decided_after_the_first_check() {
    // The disjunction is decided after the chain's first check, so the
    // later checks need the potentials too.
    let n = 3000;
    let last = n - 1;
    for (or, answer) in [
        (format!("(or (< x{last} x0) (> x0 x5))"), "unsat"),
        (format!("(or (< x{last} x0) (> x0 (- x5 10)))"), "sat"),
    ] {
        let script =
            strict_chain(n, None).replace("(check-sat)", &format!("(assert {or})(check-sat)"));
        assert_eq!(checked_answer(&script), (answer.to_owned(), true), "{or}");
    }
}

#[test]
fn a_chain_of_function_values_is_sat() {
    let n = 3000;
    let mut script = String::from("(declare-fun f (Int) Int)");
    for i in 0..n {
        script += &format!("(declare-const x{i} Int)");
    }
    for i in 0..n - 1 {
        script += &format!("(assert (< (f x{i}) (f x{})))", i + 1);
    }
    script += "(check-sat)";
    assert_eq!(checked_answer(&script), ("sat".to_owned(), true));
}
