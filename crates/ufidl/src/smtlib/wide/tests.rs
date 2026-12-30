use super::super::{SmtOptions, SmtSession};
use crate::contract::{TheoryLemma, UnknownReason, UnsatProof, MAX_BOUND_ABS, MAX_COEFF_SUM};
use crate::rat::ExactRat;
use crate::{verify_result, CheckResult, CongruenceMode};

const DECLARE: &str = "(declare-const x Int) (declare-const y Int) (declare-const z Int)
     (declare-const b Bool) (declare-fun f (Int) Int) ";
const HALF: i128 = MAX_BOUND_ABS as i128 / 2;
const BOUND: i128 = MAX_BOUND_ABS as i128;

fn num(n: i128) -> String {
    if n < 0 {
        format!("(- {})", n.unsigned_abs())
    } else {
        n.to_string()
    }
}

/// The output of `script` after [`DECLARE`], the same in both congruence
/// modes, with every model and refutation checked.
fn run(script: &str) -> Vec<String> {
    let script = format!("{DECLARE}{script}");
    let [complete, early] = [CongruenceMode::Complete, CongruenceMode::Early].map(|congruence| {
        let mut options = SmtOptions {
            routing: false,
            pinned_congruence: true,
            ..SmtOptions::default()
        };
        options.search.congruence = congruence;
        SmtSession::new(options)
            .run_script_with(&script, &mut |check| {
                let result = check.result.expect("an answer");
                if !matches!(result, CheckResult::BudgetExceeded { .. }) {
                    verify_result(check.vc, result).expect("the certificate verifies");
                }
            })
            .unwrap_or_else(|err| panic!("{script}: {err:?}"))
    });
    let answers = |out: &[String]| -> Vec<String> {
        let answer = |line: &&String| !line.starts_with("(model");
        out.iter().filter(answer).cloned().collect()
    };
    assert_eq!(answers(&complete), answers(&early), "{script}");
    complete
}

fn assert_answers(script: &str, expected: &[&str]) {
    assert_eq!(run(script), expected, "{script}");
}

#[test]
fn an_equation_without_integer_solutions_is_refuted_beside_bounds() {
    let around = |k: i128| format!("(assert (<= {} x {}))", num(-k), num(k));
    // 4 z - 3 is odd and -2 x - 1646540516864 is even.
    let parity = "(assert (= (- (* 2 (- (* 2 z) 1)) 1)
                             (* (- 2) (- (- (- 823270258432) x)))))";
    let mut scripts: Vec<String> = [
        5,
        HALF - 1,
        BOUND - 1,
        BOUND,
        BOUND + 1,
        3 * BOUND,
        21990232555520,
        21990232555521,
        i64::MAX.into(),
        1 << 70,
    ]
    .iter()
    .map(|&k| around(k) + parity)
    .collect();
    scripts.extend(
        [
            // One side, strict sides, and a bound on another constant.
            "(assert (<= (- 21990232555520) x))",
            "(assert (<= x 21990232555520))",
            "(assert (< (- 3000000000000) x)) (assert (> 3000000000000 x))",
            "(assert (> y 3000000000000))",
        ]
        .map(|bounds| bounds.to_owned() + parity),
    );
    let wide_bounds = around(3 * BOUND) + "(assert (<= (- 3000000000000) y))";
    // The divisor of the coefficients does not divide the constant:
    // 3 and 2000000000000, 7 and 7000000000001, 2 and 2000000000001,
    // 6 and 6000000000003, 5 and 10^30 + 1.
    scripts.extend(
        [
            "(= (+ (* 6 x) (* 9 z) 2000000000000) 0)",
            "(= (- (* 7 x) 7000000000001) (* 14 z))",
            "(= (+ (* 4 x) (* 6 y) 2000000000001) (* 10 z))",
            "(= (- 6000000000003 (* 6 x)) (+ (* 12 y) (* 18 z)))",
            "(= (- (* 5 x) 1000000000000000000000000000001) (* 10 z))",
            "(= (+ (* 4 x) (* 2 (f y)) 2000000000001) (* 6 (f z)))",
        ]
        .map(|equation| format!("{wide_bounds} (assert {equation})")),
    );
    for script in scripts {
        assert_answers(&format!("{script} (check-sat)"), &["unsat"]);
    }
}

#[test]
fn a_nearby_equation_with_integer_solutions_has_a_checked_model() {
    let bounds = "(assert (<= (- 21990232555520) x 21990232555520))";
    for equation in [
        // Both sides even, and both sides odd.
        "(= (- (* 2 (- (* 2 z) 1)) 2) (* (- 2) (- (- (- 823270258432) x))))",
        "(= (- (* 2 (- (* 2 z) 1)) 1) (+ (* 2 x) 1646540516865))",
        "(= (+ (* 6 x) (* 9 z) 2000000000001) 0)",
        "(= (- (* 7 x) 7000000000000) (* 14 z))",
        // An odd coefficient beside the even ones.
        "(= (+ (* 4 x) (* 3 y) 2000000000001) (* 10 z))",
        // The equation may be left out.
        "(or b (= (+ (* 4 x) (* 2 z) 2000000000001) 0))",
        "(distinct (+ (* 4 x) (* 2 z) 2000000000001) 0)",
    ] {
        assert_answers(
            &format!("{bounds} (assert {equation}) (check-sat)"),
            &["sat"],
        );
    }
}

/// The lemmas of a search proof.
fn lemmas(proof: &mut UnsatProof) -> &mut Vec<TheoryLemma> {
    match proof {
        UnsatProof::CdclTheory { lemmas, .. } => lemmas,
        other => panic!("expected a search proof, got {other:?}"),
    }
}

#[test]
fn a_changed_refutation_is_refused() {
    let script = |constant: i64| {
        format!(
            "{DECLARE} (assert (<= (- 3000000000000) x))
             (assert (= (+ (* 4 z) (* 2 x) {constant}) 0)) (check-sat)"
        )
    };
    let mut refutation = None;
    let out = SmtSession::default()
        .run_script_with(&script(2000000000001), &mut |check| {
            refutation = Some((check.vc.clone(), check.result.cloned()));
        })
        .unwrap();
    assert_eq!(out, ["unsat"]);
    let Some((vc, Some(CheckResult::Valid { proof, stats }))) = refutation else {
        panic!("expected a refutation");
    };
    let accepts =
        |vc, proof: UnsatProof| verify_result(vc, &CheckResult::Valid { proof, stats }).is_ok();
    assert!(accepts(&vc, proof.clone()));

    // Each side of the split needs its lemma, with every premise and every
    // multiplier.
    let count = lemmas(&mut proof.clone()).len();
    assert!(count >= 2);
    for i in 0..count {
        let mut without = proof.clone();
        lemmas(&mut without).remove(i);
        assert!(!accepts(&vc, without), "without lemma {i}");
        let premises = lemmas(&mut proof.clone())[i].premises.len();
        for p in 0..premises {
            let mut weaker = proof.clone();
            lemmas(&mut weaker)[i].premises.remove(p);
            assert!(!accepts(&vc, weaker), "lemma {i} without premise {p}");
            let mut scaled = proof.clone();
            let UnsatProof::Farkas { terms, .. } = &mut lemmas(&mut scaled)[i].proof else {
                panic!("expected a linear refutation");
            };
            terms[p].multiplier = &terms[p].multiplier + &ExactRat::ONE;
            assert!(!accepts(&vc, scaled), "lemma {i} with multiplier {p}");
        }
    }

    // The same proof says nothing about an equation that has solutions.
    let mut other = None;
    let out = SmtSession::default()
        .run_script_with(&script(2000000000002), &mut |check| {
            other = Some(check.vc.clone());
        })
        .unwrap();
    assert_eq!(out, ["sat"]);
    assert!(!accepts(&other.expect("a check"), proof));
}

type Meaning = fn(i128, i128) -> bool;

/// Each comparison with its meaning on integers.
const COMPARISONS: [(&str, Meaning); 6] = [
    ("=", |a, b| a == b),
    ("distinct", |a, b| a != b),
    ("<", |a, b| a < b),
    ("<=", |a, b| a <= b),
    (">", |a, b| a > b),
    (">=", |a, b| a >= b),
];

/// Constants on both sides of each number that changes how one is written.
fn edges() -> impl Iterator<Item = i128> {
    [HALF, BOUND, 2 * BOUND, 1 << 32, 1 << 62, 1 << 63, 1 << 64]
        .into_iter()
        .flat_map(|k| [k - 1, k, k + 1])
        .flat_map(|k| [k, -k])
}

#[test]
fn every_comparison_keeps_its_meaning_around_each_limit() {
    // A first constant beyond the bound turns the wide writing on.
    let wide = "(assert (> z 3000000000000))";
    for k in edges() {
        for d in -1..=1 {
            // With x = 3 and y = k + d - 6, the form 2 x + y is k + d.
            let pin = format!("{wide} (assert (= x 3)) (assert (= y {}))", num(k + d - 6));
            let sides = [
                ("(+ (* 2 x) y)".to_owned(), num(k)),
                (format!("(+ (* 2 x) y {})", num(-k)), "0".to_owned()),
            ];
            let (mut script, mut expected) = (pin, Vec::new());
            for (op, holds) in COMPARISONS {
                for (form, constant) in &sides {
                    for (atom, value) in [
                        (format!("({op} {form} {constant})"), holds(k + d, k)),
                        (format!("({op} {constant} {form})"), holds(k, k + d)),
                    ] {
                        for (formula, value) in [(format!("(not {atom})"), !value), (atom, value)] {
                            script += &format!("(push 1) (assert {formula}) (check-sat) (pop 1)");
                            expected.push(if value { "sat" } else { "unsat" });
                        }
                    }
                }
            }
            assert_answers(&script, &expected);
        }
    }
}

#[test]
fn a_strict_comparison_moves_its_bound_by_one() {
    // The only integers strictly between k - 1 and k + 1 are k, with the
    // constants inside the forms, so that every bound is written wide.
    for k in edges() {
        let strict = |low: i128, high: i128| {
            format!(
                "(assert (> z 3000000000000))
                 (assert (> (+ x y {}) 0)) (assert (< (+ x y {}) 0))",
                num(-low),
                num(-high),
            )
        };
        let between = strict(k - 1, k + 1);
        let not_k = format!("(assert (distinct (+ x y {}) 0))", num(-k));
        assert_answers(
            &format!("{between} (check-sat) {not_k} (check-sat)"),
            &["sat", "unsat"],
        );
        assert_answers(&format!("{} (check-sat)", strict(k, k + 1)), &["unsat"]);
    }
}

#[test]
fn a_coefficient_sum_at_its_limit_keeps_the_meaning_of_an_equation() {
    // The coefficients of x and y are c and 2, so c + 2 reaches the limit.
    for c in [-3, -2, -1, 0].map(|d| i128::from(MAX_COEFF_SUM) + d) {
        for c in [c, -c] {
            let fixed = "(assert (= x 1)) (assert (= y 1))";
            for (constant, answer) in [(-c - 2, "sat"), (-c - 1, "unsat")] {
                let form = format!("(+ (* {} x) (* 2 y) {})", num(c), num(constant));
                assert_answers(
                    &format!("{fixed} (assert (= {form} 0)) (check-sat)"),
                    &[answer],
                );
                assert_answers(
                    &format!("{fixed} (assert (distinct 0 {form})) (check-sat)"),
                    &[if answer == "sat" { "unsat" } else { "sat" }],
                );
            }
        }
    }
}

#[test]
fn differences_that_leave_64_bits_keep_their_meaning() {
    let (min, max) = (i128::from(i64::MIN), i128::from(i64::MAX));
    // x - y is a - b, and the sides of the comparison are x - a and y - b.
    for (a, b) in [
        (min, max),
        (max, min),
        (min, 1),
        (max, -1),
        (min, min),
        (max, max),
    ] {
        for (op, holds) in COMPARISONS {
            for d in -1..=1 {
                let script = format!(
                    "(assert (= x {})) (assert (= y {}))
                     (assert ({op} (- x {}) (- y {}))) (check-sat)",
                    num(a + d),
                    num(b),
                    num(a),
                    num(b),
                );
                assert_answers(&script, &[if holds(d, 0) { "sat" } else { "unsat" }]);
            }
        }
    }
}

#[test]
fn wide_comparisons_keep_their_meaning_in_chains_and_terms() {
    let odd = "(= (+ (* 4 x) (* 2 z) 2000000000001) 0)";
    let even = "(= (+ (* 4 x) (* 2 z) 2000000000002) 0)";
    for (assertion, answer) in [
        // An equation without solutions is false wherever it stands.
        (format!("(or {odd} b (not b))"), "sat"),
        (format!("(and (not b) (or {odd} b))"), "unsat"),
        (format!("(and (not b) (or {even} b))"), "sat"),
        (format!("(=> (not {odd}) false)"), "unsat"),
        (format!("(=> {odd} false)"), "sat"),
        (format!("(ite {odd} true false)"), "unsat"),
        (format!("(ite {odd} false true)"), "sat"),
        (format!("(= y (ite {odd} 1 2) 1)"), "unsat"),
        (format!("(let ((e {odd})) (or e (and b e)))"), "unsat"),
        (format!("(let ((e {even})) (or e (and b e)))"), "sat"),
        (format!("(= {odd} b true)"), "unsat"),
        // Chains: each neighbouring pair holds, and distinct every pair.
        (
            "(= (+ (* 4 x) 2000000000001) (* 2 z) (* 2 y))".to_owned(),
            "unsat",
        ),
        (
            "(= (+ (* 4 x) 2000000000002) (* 2 z) (* 2 y))".to_owned(),
            "sat",
        ),
        (
            "(<= (+ (* 4 x) (* 2 y)) 2000000000001 (+ (* 4 x) (* 2 y)))".to_owned(),
            "unsat",
        ),
        (
            "(< 3000000000000 (+ x y) 3000000000002 (+ x y 2))".to_owned(),
            "sat",
        ),
        (
            "(< 3000000000000 (+ x y) 3000000000002 (+ x y 1))".to_owned(),
            "unsat",
        ),
        (
            "(and (< 3000000000000 x 3000000000003) (< 3000000000000 y 3000000000003)
                  (< 3000000000000 z 3000000000003) (distinct x y z))"
                .to_owned(),
            "unsat",
        ),
    ] {
        assert_answers(&format!("(assert {assertion}) (check-sat)"), &[answer]);
    }
}

#[test]
fn an_equation_in_two_assertions_is_one_equation() {
    // 4 x + 2 z = -2000000000001 as two inequalities, each written in
    // several ways, in both orders and on both sides of a push.
    let at_most = [
        "(<= (+ (* 4 x) (* 2 z) 2000000000001) 0)",
        "(<= (+ (* 4 x) (* 2 z)) (- 2000000000001))",
        "(not (> (+ (* 4 x) (* 2 z)) (- 2000000000001)))",
    ];
    let at_least = [
        "(>= (+ (* 4 x) (* 2 z) 2000000000001) 0)",
        "(>= (+ (* 4 x) (* 2 z)) (- 2000000000001))",
        "(<= 0 (+ (* 4 x) (* 2 z) 2000000000001))",
    ];
    let bound = "(assert (<= (- 3000000000000) x))";
    for le in at_most {
        for ge in at_least {
            for (first, second) in [(le, ge), (ge, le)] {
                assert_answers(
                    &format!("{bound} (assert {first}) (assert {second}) (check-sat)"),
                    &["unsat"],
                );
                assert_answers(
                    &format!(
                        "{bound} (assert {first}) (check-sat)
                         (push 1) (assert {second}) (check-sat) (pop 1) (check-sat)
                         (push 1) (assert {second}) (check-sat) (pop 1)"
                    ),
                    &["sat", "unsat", "sat", "unsat"],
                );
            }
        }
    }
}

#[test]
fn a_constant_and_its_negation_name_one_term() {
    let k = 3 * BOUND + 1;
    let mut session = SmtSession::default();
    session
        .run_script(&format!("{DECLARE} (assert (= (+ (* 4 x) (* 2 z) {k}) 0))"))
        .unwrap();
    let terms = session.terms.len();
    // The same form, its negation, and the other ways to name -k beside it.
    for same in [
        format!("(= (- {k}) (+ (* 4 x) (* 2 z)))"),
        format!("(= (- (- {k}) (* 4 x)) (* 2 z))"),
        format!("(<= (- (- (* 4 x)) (* 2 z) {k}) 0)"),
        format!("(>= (+ (* 4 x) (* 2 z) {k}) 0)"),
    ] {
        session.run_script(&format!("(assert {same})")).unwrap();
        assert_eq!(session.terms.len(), terms, "{same}");
    }
    // With x = 1 and z = 2 the form 4 x + 2 z is 8, not -k or k.
    let pin = "(push 1) (assert (= x 1)) (assert (= z 2)) (check-sat) (pop 1)";
    assert_eq!(session.run_script(pin).unwrap(), ["unsat"]);
}

#[test]
fn a_term_equal_to_a_wide_constant_is_congruent_to_it() {
    for k in edges().filter(|k| k.abs() > 6) {
        let (k, minus) = (num(k), num(-k));
        for equation in [
            format!("(= (- x {k}) 0)"),
            format!("(= (+ x {minus}) 0)"),
            format!("(= (- {k} x) 0)"),
            format!("(= 5 (+ (- x {k}) 5))"),
        ] {
            let script = format!(
                "(assert (> z 3000000000000)) (assert {equation}) (check-sat)
                 (push 1) (assert (distinct (f x) (f {k}))) (check-sat) (pop 1)
                 (push 1) (assert (distinct (f x) (f {minus}))) (check-sat) (pop 1)
                 (assert (distinct x {k})) (check-sat)"
            );
            assert_answers(&script, &["sat", "unsat", "sat", "unsat"]);
        }
    }
}

#[test]
fn a_model_shows_the_value_a_wide_equation_gives() {
    for (equation, value) in [
        ("(= (- x 3000000000001) 0)", "3000000000001"),
        ("(= (+ x 3000000000001) 0)", "(- 3000000000001)"),
        ("(= (+ (* 2 x) 6000000000002) 0)", "(- 3000000000001)"),
    ] {
        let out = run(&format!("(assert {equation}) (check-sat) (get-model)"));
        assert_eq!(out[0], "sat");
        let line = format!("(define-fun x () Int {value})");
        assert!(out[1].contains(&line), "{}", out[1]);
    }
}

#[test]
fn a_wide_constant_is_defined_for_as_long_as_it_is_used() {
    // The constant is made inside a scope that is popped, used again in
    // another scope with either sign, and then not used at all.
    let k = 3 * BOUND + 1;
    assert_answers(
        &format!(
            "(push 1) (assert (= (+ x {k}) 0)) (check-sat) (pop 1)
             (push 1) (assert (= (+ x {k}) 0)) (assert (= x 0)) (check-sat) (pop 1)
             (push 1) (assert (= x {k})) (assert (>= x {})) (check-sat) (pop 1)
             (push 1) (assert (= (- x {k}) 0)) (assert (>= x {k})) (check-sat) (pop 1)
             (assert (= x 0)) (check-sat)
             (assert (<= (+ x {k}) 0)) (check-sat)",
            k + 1,
        ),
        &["sat", "unsat", "unsat", "sat", "sat", "unsat"],
    );
}

#[test]
fn a_fraction_beyond_64_bits_is_split_where_no_equation_holds_it() {
    // 2^70 = 1180591620717411303424, which leaves the remainder 1 when
    // divided by 3. Its half and its third are beyond 64 bits.
    let k = 1i128 << 70;
    for (low, factor, high, answer) in [
        // The only number between them is odd.
        (k, 2, k + 2, "unsat"),
        (-k - 2, 2, -k, "unsat"),
        // Of 2^70 + 1, + 2 and + 3, the second is divisible by 3.
        (k, 3, k + 4, "sat"),
        (-k - 4, 3, -k, "sat"),
        // Neither 2^70 + 3 nor + 4 is.
        (k + 2, 3, k + 5, "unsat"),
    ] {
        for form in ["x", "(f x)", "(+ x y)"] {
            let script = format!(
                "(assert (< {} (* {factor} {form}) {})) (check-sat)",
                num(low),
                num(high),
            );
            assert_answers(&script, &[answer]);
        }
    }
    // (2^70 + 2) / 3
    let out = run(&format!(
        "(assert (< {k} (* 3 x) {})) (check-sat) (get-model)",
        k + 4
    ));
    let line = "(define-fun x () Int 393530540239137101142)";
    assert!(out[1].contains(line), "{}", out[1]);
}

/// Both scripts are unsatisfiable, but the search cannot tell.
#[test]
fn a_fraction_too_far_or_split_too_often_is_beyond_the_range() {
    let far = 1i128 << 62;
    for script in [
        // x would be 2^123 + 1/2, and the check defines no power of 2^32
        // above the first, with which a split reaches 2^94.
        format!("(assert (= y {far})) (assert (= z (* {far} y))) (assert (< z (* 2 x) (+ z 2)))"),
        // No multiple of 3 is one or two more than another. Splits on x and
        // y never end, since each moves the other.
        format!(
            "(assert (<= {} (- (* 3 x) (* 6 y)) {})) (assert (<= {far}00 x))",
            3 * far * far + 1,
            3 * far * far + 2,
        ),
    ] {
        let mut reason = None;
        let out = SmtSession::default()
            .run_script_with(&format!("{DECLARE} {script} (check-sat)"), &mut |check| {
                reason = check.unknown;
            })
            .unwrap();
        assert_eq!(out, ["unknown"], "{script}");
        assert_eq!(reason, Some(UnknownReason::IntegerRange), "{script}");
    }
}

/// Nothing bounds the terms of the inequality, and splits on two of them move
/// the other without end; rounded values satisfy it.
#[test]
fn an_inequality_beside_a_large_number_is_satisfied_by_rounding() {
    let inequality = "(>= x (+ (* (- 6) (f 1)) 500000000003 (* 3 z) (* 5 x) (* 3 y)))";
    for beside in [
        // z = 0, y = 0, f(1) = 0 and x = -125000000001 satisfy each script.
        "(distinct (+ z 1000000000002) 1)",
        "(distinct z (- 1000000000001))",
        "(not (= (+ z 1000000000002) 1))",
        "(not (= z (- 1000000000001)))",
        "(or (< z (- 1000000000001)) (> z (- 1000000000001)))",
        "(> z (- 1000000000001))",
        "(<= y 3000000000000)",
        "(distinct (f z) 3000000000000)",
        "(distinct x (- 3000000000000))",
    ] {
        assert_answers(
            &format!("(assert {beside}) (assert {inequality}) (check-sat)"),
            &["sat"],
        );
    }
}
