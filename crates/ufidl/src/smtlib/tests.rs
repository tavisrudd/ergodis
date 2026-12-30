use super::*;

pub(super) const WIDE_TEST_VALUE: u128 = 1 << 70;

/// The refusal of a term of sort `found` where `context` requires
/// `expected`, with the applied function's name and declaration offset.
pub(super) fn mismatch(
    context: &'static str,
    expected: &str,
    found: &str,
    applied: Option<(&str, Option<u32>)>,
) -> Refusal {
    Refusal::SortMismatch(Box::new(SortMismatch {
        context,
        expected: expected.into(),
        found: found.into(),
        applied: applied.map(|(name, declared)| AppliedFunction {
            name: name.into(),
            declared,
        }),
    }))
}

/// The refusal of `found` arguments where `name`, not declared in the
/// current script, takes from `least` to `most`.
pub(super) fn arity(name: &str, least: usize, most: Option<usize>, found: usize) -> Refusal {
    Refusal::Arity(Box::new(ArityMismatch {
        applied: AppliedFunction {
            name: name.into(),
            declared: None,
        },
        least,
        most,
        found,
    }))
}

#[test]
fn wide_refutations_have_checked_certificates() {
    use crate::contract::{MAX_BOUND_ABS, MAX_COEFF_SUM};

    let wide = WIDE_TEST_VALUE;
    // Low digit all ones, two interior zero digits, and one high digit.
    let sparse_digits = (1u128 << 96) + u128::from(u32::MAX);
    let beyond_bound = MAX_BOUND_ABS + 1;
    for assertions in [
        format!("(assert (>= x {wide})) (assert (< x {wide}))"),
        format!(
            "(assert (= x {wide})) (assert (= y {wide}))
             (assert (distinct (f x) (f y)))",
        ),
        format!(
            "(assert (<= x {wide})) (assert (<= y {wide}))
             (assert (= (+ x y) {})) (assert (distinct (f x) (f y)))",
            2 * wide,
        ),
        format!(
            "(assert (<= x (- 0 {max} 1))) (assert (> x (- 0 {max} 1)))",
            max = i64::MAX,
        ),
        format!(
            "(assert (= x 2))
             (assert (distinct (* (- {sparse_digits}) x) (- {twice})))",
            twice = 2 * sparse_digits,
        ),
        format!(
            "(assert (= x 0))
             (assert (distinct (* (+ {wide} x) {wide}) (* {wide} {wide})))",
        ),
        format!(
            "(assert (= x 0)) (assert (distinct (* (+ x 2) {wide}) {}))",
            2 * wide,
        ),
        format!(
            "(assert (= x 1)) (assert (= y 0))
             (assert (distinct (ite (= x 1) (+ (* {MAX_COEFF_SUM} y) x) 0) x))",
        ),
        format!(
            "(assert (= x 0))
             (assert (distinct (f (+ x {beyond_bound})) (f {beyond_bound})))",
        ),
        // Odd right-hand sides: x would be 10^12 + 1/2 and -(2 * 10^12 + 1/2),
        // so the search splits beyond 10^12.
        "(assert (= (* 2 x) 2000000000001))".to_owned(),
        "(assert (= (+ y y) (- 4000000000001)))".to_owned(),
        // The divisor of the coefficients, 2 or 3, does not divide the
        // constant, on both sides of 10^12, of 64 bits and of 2^128.
        "(assert (= (+ (* 2 x) (* 2 y)) 1000000000001))".to_owned(),
        "(assert (= (+ (* 2 x) (* 2 y)) 2000000000001))".to_owned(),
        "(assert (= (- (* 6 x) (* 9 y)) (- 1000000000000)))".to_owned(),
        "(assert (= (+ (* 4000000000000 x) (* 6000000000000 y)) 3000000000001))".to_owned(),
        "(assert (= (+ (* 6 x) (* 10 y) (* (- 14) (f x))) 2000000000001))".to_owned(),
        format!("(assert (= (* 2 x) {}))", wide + 1),
        format!("(assert (= (+ (* 6 x) (* 9 y) (* 15 (f x))) {}))", wide),
        format!("(assert (= (- (* 6 x) (* 9 y)) (- {sparse_digits}1)))"),
        // Neither equation alone is at fault: their sum is 2 (x + y) = odd.
        format!("(assert (= (+ x (f x)) {wide})) (assert (= (+ x (* 2 y)) (+ (f x) {wide} 1)))"),
    ] {
        let script = format!(
            "(declare-const x Int) (declare-const y Int) (declare-fun f (Int) Int)
             {assertions} (check-sat)",
        );
        for congruence in [
            crate::CongruenceMode::Complete,
            crate::CongruenceMode::Early,
        ] {
            let mut options = SmtOptions {
                routing: false,
                pinned_congruence: true,
                ..SmtOptions::default()
            };
            options.search.congruence = congruence;
            let mut verified = false;
            let out = SmtSession::new(options)
                .run_script_with(&script, &mut |check| {
                    let result = check.result.expect("a refutation");
                    assert!(matches!(result, CheckResult::Valid { .. }));
                    crate::verify_result(check.vc, result).expect("refutation verifies");
                    verified = true;
                })
                .unwrap_or_else(|err| panic!("{congruence:?}: {script}: {err:?}"));
            assert!(verified);
            assert_eq!(out, ["unsat"], "{congruence:?}: {script}");
        }
    }
}

#[test]
fn a_wide_route_preserves_narrow_model_values() {
    use crate::contract::MAX_COEFF_SUM;

    let mut session = SmtSession::default();
    session
        .run_script(&format!(
            "(declare-const x Int) (declare-const y Int)
             (assert (<= (+ (* {MAX_COEFF_SUM} x) y) 0))",
        ))
        .expect("the excessive coefficient sum is carried");
    assert!(session.is_wide());
    let mut verified = false;
    let output = session
        .run_script_with(
            "(assert (= x (- 3))) (assert (= y 2)) (check-sat) (get-model)",
            &mut |check| {
                assert_eq!(check.plan.signature & census::bit::WIDE, census::bit::WIDE);
                let result = check.result.expect("a narrow model on the wide route");
                let CheckResult::Invalid { model, .. } = result else {
                    panic!("expected a model, got {result:?}");
                };
                assert_eq!(model.values[1..3], [-3, 2]);
                crate::verify_result(check.vc, result).expect("model verifies");
                verified = true;
            },
        )
        .expect("narrow model is available");
    assert!(verified);
    assert_eq!(
        output,
        [
            "sat",
            "(model\n  (define-fun x () Int (- 3))\n  (define-fun y () Int 2)\n)"
        ],
    );
}

#[test]
fn wide_terms_survive_pop_and_failed_commands_without_affecting_checks() {
    let wide = WIDE_TEST_VALUE;
    for (script, fails) in [
        (format!("(push 1) (assert (= x {wide})) (pop 1)"), false),
        (format!("(assert (and (= x {wide}) (missing x)))"), true),
    ] {
        let mut session = SmtSession::default();
        session.run_script("(declare-const x Int)").unwrap();
        assert!(!session.is_wide());
        assert_eq!(session.run_script(&script).is_err(), fails);
        assert!(session.is_wide());
        assert!(!session.definitions.is_empty());
        assert!(session.assertions.is_empty());
        assert_eq!(
            session.run_script("(assert (= x 0)) (check-sat)").unwrap(),
            ["sat"],
        );
    }
}

#[test]
fn a_wide_search_splits_beyond_the_bound() {
    // x = 1, y = 0, z = 0 satisfies both; the search first meets
    // fractional values near -2.4 * 10^12.
    let script = "(declare-const x Int) (declare-const y Int) (declare-const z Int)
                  (assert (< z x)) (assert (distinct (- x (+ y 4832788383435)) y))
                  (check-sat)
                  (assert (= (* 3 x) 3000000000003)) (assert (= (* 2 y) (- 4000000000002)))
                  (check-sat) (get-model)";
    let mut models = 0;
    let out = SmtSession::default()
        .run_script_with(script, &mut |check| {
            let result = check.result.expect("a model");
            assert!(matches!(result, CheckResult::Invalid { .. }));
            crate::verify_result(check.vc, result).expect("model verifies");
            models += 1;
        })
        .unwrap();
    assert_eq!(models, 2);
    assert_eq!(out[..2], ["sat", "sat"]);
    assert!(
        out[2].contains("(define-fun x () Int 1000000000001)"),
        "{}",
        out[2]
    );
    assert!(
        out[2].contains("(define-fun y () Int (- 2000000000001))"),
        "{}",
        out[2]
    );
}

#[test]
fn a_wide_search_splits_values_of_parts_beyond_64_bits() {
    // The coefficient of x is about -4.8 * 10^31, so the simplex gives x a
    // value with a huge denominator; x = -1, y = 0 satisfies the assertion.
    let script = "(declare-const x Int) (declare-const y Int)
                  (assert (> (* 9223372036854775805 (* (- 5197725359691) x))
                             (+ (- (* 9223372036854775804 y) (+ x x))
                                (* 4674213615193 (+ 2035986019164 x)))))
                  (check-sat)";
    let mut verified = false;
    let out = SmtSession::default()
        .run_script_with(script, &mut |check| {
            let result = check.result.expect("a model");
            assert!(matches!(result, CheckResult::Invalid { .. }));
            crate::verify_result(check.vc, result).expect("model verifies");
            verified = true;
        })
        .unwrap();
    assert!(verified);
    assert_eq!(out, ["sat"]);
}

#[test]
fn equations_between_huge_numbers_have_checked_models() {
    // The divisor of the coefficients, 3, divides 3 * 2^70 and 10^39 - 1.
    for constant in [
        format!("{}", 3 * WIDE_TEST_VALUE),
        "9".repeat(39),
        format!("(- {})", "9".repeat(39)),
    ] {
        let script = format!(
            "(declare-const x Int) (declare-const y Int) (declare-const z Int)
             (assert (= (+ (* 6 x) (* 9 y) (* 15 z)) {constant})) (check-sat)"
        );
        let mut verified = false;
        let out = SmtSession::default()
            .run_script_with(&script, &mut |check| {
                let result = check.result.expect("a model");
                assert!(matches!(result, CheckResult::Invalid { .. }));
                crate::verify_result(check.vc, result).expect("model verifies");
                verified = true;
            })
            .unwrap();
        assert!(verified);
        assert_eq!(out, ["sat"], "{constant}");
    }
}

#[test]
fn a_wide_model_is_checked_and_printed_exactly() {
    // 2^70 = 1180591620717411303424, so x + 1 and -x are exact here.
    let script = format!(
        "(declare-const x Int) (declare-const y Int) (declare-const z Int)
         (assert (= x {WIDE_TEST_VALUE})) (assert (= y (+ x 1))) (assert (= z (- x)))
         (check-sat) (get-model)",
    );
    let output = SmtSession::default().run_script(&script).unwrap();
    assert_eq!(
        output,
        [
            "sat",
            "(model\n  (define-fun x () Int 1180591620717411303424)\n  \
             (define-fun y () Int 1180591620717411303425)\n  \
             (define-fun z () Int (- 1180591620717411303424))\n)",
        ]
    );
}

#[test]
fn a_wide_check_refuses_only_explicit_racing() {
    let script = format!(
        "(declare-const x Int) (assert (= x {WIDE_TEST_VALUE}))
         (assert (< x {WIDE_TEST_VALUE})) (check-sat)",
    );
    for parallel in [false, true] {
        let mut session = SmtSession::new(SmtOptions {
            race: true,
            parallel,
            ..SmtOptions::default()
        });
        let err = session.run_script(&script).unwrap_err();
        assert_eq!(err.reason, Refusal::WideThreads);
        let mut session = SmtSession::new(SmtOptions {
            parallel,
            ..SmtOptions::default()
        });
        assert_eq!(session.run_script(&script).unwrap(), ["unsat"]);
    }
}

#[test]
fn a_wide_model_replaces_the_previous_model() {
    let mut session = SmtSession::default();
    assert_eq!(
        session
            .run_script("(declare-const x Int) (check-sat)")
            .unwrap(),
        ["sat"],
    );
    assert!(session.run_script("(get-model)").is_ok());
    let wide = format!("(assert (= x {WIDE_TEST_VALUE})) (check-sat) (get-model)");
    let output = session.run_script(&wide).unwrap();
    assert_eq!(
        output[1],
        "(model\n  (define-fun x () Int 1180591620717411303424)\n)"
    );
}

#[test]
fn get_model_is_refused_once_the_last_check_no_longer_applies() {
    let start = "(declare-const x Int) (push 1) (assert (> x 0)) (check-sat)";
    for change in [
        "(assert (< x 0))",
        "(declare-const y Int)",
        "(declare-fun y () Int)",
        "(declare-fun f (Int) Int)",
        "(declare-sort S 0)",
        "(define-fun d () Int (ite (> x 1) 1 2))",
        "(define-fun d ((v Int)) Int v)",
        "(push 1)",
        "(pop 1)",
    ] {
        let e = SmtSession::default()
            .run_script(&format!("{start} {change} (get-model)"))
            .expect_err(change);
        assert_eq!(e.reason, Refusal::StaleModel, "{change}");
        assert_eq!(e.report.output, "sat\n");
        // Another check gives a model again.
        let out = SmtSession::default()
            .run_script(&format!("{start} {change} (check-sat)"))
            .unwrap();
        let again =
            SmtSession::default().run_script(&format!("{start} {change} (check-sat) (get-model)"));
        assert_eq!(again.is_ok(), out[1] == "sat", "{change}");
    }
    for kept in [
        "(set-info :a b)",
        "(set-option :a b)",
        "(get-model)",
        "(push 0)",
        "(pop 0)",
    ] {
        SmtSession::default()
            .run_script(&format!("{start} {kept} (get-model)"))
            .expect(kept);
    }
    // A refused command changes nothing, so the model stays.
    let mut session = SmtSession::default();
    session.run_script(start).unwrap();
    for refused in [
        "(assert missing)",
        "(declare-const x Int)",
        "(pop 5)",
        "(reset)",
        "(reset-assertions)",
    ] {
        session.run_script(refused).expect_err(refused);
        session.run_script("(get-model)").expect(refused);
    }
}

#[test]
fn get_model_needs_a_satisfiable_check() {
    let reason = |session: &mut SmtSession, script: &str| {
        session.run_script(script).expect_err(script).reason
    };
    let declared = "(declare-const x Int) (get-model)";
    assert_eq!(
        reason(&mut SmtSession::default(), declared),
        Refusal::NoModel
    );
    assert_eq!(
        reason(
            &mut SmtSession::default(),
            "(assert false) (check-sat) (get-model)"
        ),
        Refusal::NoModel
    );
    let mut limited = SmtSession::new(SmtOptions::new(SolveLimits {
        max_branches: 0,
        ..SolveLimits::default()
    }));
    let undecided = "(declare-const p Bool) (declare-const q Bool) (assert (or p q))
                     (assert (or p (not q))) (check-sat)";
    assert_eq!(limited.run_script(undecided).unwrap(), ["unknown"]);
    assert_eq!(reason(&mut limited, "(get-model)"), Refusal::NoModel);
}

#[test]
fn smtlib_incremental_push_pop_and_get_model() {
    let script = r#"
        ; Incremental QF_UFLIA session with push/pop and get-model
        (set-logic QF_UFLIA)
        (declare-const lo Int)
        (declare-const hi Int)
        (declare-const mid Int)
        (declare-fun len (Int) Int)
        (declare-const xs Int)
        (declare-const ys Int)

        (assert (<= 0 lo))
        (assert (<= lo hi))
        (assert (<= (* 2 mid) (+ lo hi)))
        (assert (<= (+ lo hi) (+ (* 2 mid) 1)))

        ; Check valid midpoint property via push/pop
        (push 1)
        (assert (not (and (<= lo mid) (<= mid hi))))
        (check-sat)
        (pop 1)

        ; Check satisfiable off-by-one query and extract model
        (push 1)
        (assert (= xs ys))
        (assert (= lo hi))
        (check-sat)
        (get-model)
        (pop 1)

        ; Check congruence len(xs) == len(ys)
        (push 1)
        (assert (= xs ys))
        (assert (distinct (len xs) (len ys)))
        (check-sat)
        (pop 1)
        (exit)
    "#;
    let mut sess = SmtSession::default();
    let out = sess.run_script(script).expect("SMT-LIB2 script succeeds");
    assert_eq!(out[0], "unsat");
    assert_eq!(out[1], "sat");
    assert!(out[2].starts_with("(model"));
    assert_eq!(out[3], "unsat");
}

#[test]
fn smtlib_header_literals_are_ignored_and_formula_literals_refused() {
    let header = "(set-info :smt-lib-version 2.6) (set-info :source |a\nb|) \
                  (set-info :license \"https://x \"\"y\"\"\") (set-logic QF_UFLIA) \
                  (declare-fun |x y| () Int) (assert (<= |x y| 3)) (check-sat) (exit)";
    let out = SmtSession::default()
        .run_script(header)
        .expect("header literals are ignored");
    assert_eq!(out, ["sat"]);
    let wide = "(declare-fun x () Int) (assert (<= x 123456789012345678901234)) (check-sat)";
    assert_eq!(SmtSession::default().run_script(wide).unwrap(), ["sat"]);

    for refused in [
        "(declare-fun x () Int) (assert (<= x 2.5)) (check-sat)",
        "(declare-fun x () Int) (assert (<= x \"s\")) (check-sat)",
    ] {
        assert!(
            SmtSession::default().run_script(refused).is_err(),
            "{refused} must be refused"
        );
    }
}

#[test]
fn learned_memory_ceiling_returns_unknown() {
    // Four pairwise distinct integers in [0, 2] is unsatisfiable and needs
    // learned clauses to refute.
    let script = "(declare-const a Int) (declare-const b Int) (declare-const c Int) \
                  (declare-const d Int) (assert (distinct a b c d)) \
                  (assert (and (<= 0 a 2) (<= 0 b 2) (<= 0 c 2) (<= 0 d 2))) (check-sat)";
    // Room for the formulas but not for the tableau's reservation.
    let tight = crate::SolveLimits {
        max_learned_bytes: 1 << 16,
        ..crate::SolveLimits::governed(None)
    };
    assert_eq!(
        SmtSession::new(SmtOptions::new(tight))
            .run_script(script)
            .expect("runs"),
        ["unknown"]
    );
    // No room for the formulas: refused before the search.
    let none = crate::SolveLimits {
        max_learned_bytes: 1,
        ..crate::SolveLimits::governed(None)
    };
    let e = SmtSession::new(SmtOptions::new(none))
        .run_script(script)
        .expect_err("over budget");
    assert!(
        matches!(&e.reason, Refusal::Memory(need) if need.budget == 1 && need.needed > 1),
        "{e:?}"
    );
    let governed = crate::SolveLimits::governed(None);
    assert_eq!(
        SmtSession::new(SmtOptions::new(governed))
            .run_script(script)
            .expect("runs"),
        ["unsat"]
    );
}

#[test]
fn governed_limits_lift_counts_and_bound_memory() {
    let g = crate::SolveLimits::governed(Some(std::time::Duration::from_secs(60)));
    if cfg!(target_os = "linux") {
        assert_eq!(g.max_branches, u32::MAX);
        assert_eq!(g.max_simplex_pivots, u32::MAX);
        assert!(g.max_learned_bytes > 0 && g.max_learned_bytes < u64::MAX);
        assert!(g.deadline.is_some());
    }
}

#[test]
fn integer_split_on_an_unbounded_term_terminates() {
    // The relaxation puts f3 at -1/4; the split `f3 <= -1 \/ f3 >= 0` is the
    // propositional tautology `x \/ !x` and its atom must still be decided.
    let script = "(declare-fun f3 () Int) (declare-fun k () Int) \
                  (assert (not (<= 1 f3))) (assert (= k (+ (* 4 f3) 1))) (check-sat)";
    assert_eq!(
        SmtSession::default().run_script(script).expect("runs"),
        ["sat"]
    );
}

#[test]
fn refusals_carry_a_typed_reason_and_offset() {
    let refused = |s: &str| SmtSession::default().run_script(s).expect_err(s);
    let e = refused("(declare-fun x () Int) (assert (<= x 2.5))");
    assert_eq!(
        (e.reason, e.offset),
        (Refusal::UnsupportedLiteral, Some(37))
    );
    let e = refused("(declare-fun x () Real)");
    assert_eq!(e.reason, Refusal::UnsupportedSort("Real".into()));
    let e = refused("(assert (and true)");
    assert!(matches!(e.reason, Refusal::Read(_)));
    let e = refused("(get-model)");
    assert_eq!((e.reason, e.offset), (Refusal::NoModel, Some(0)));
    let e = refused("(pop 1)");
    assert_eq!(e.reason, Refusal::PopUnderflow);
    assert!(e.to_string().starts_with("error[nothing-to-pop]: "));
}

#[test]
fn declarations_and_definitions_leave_scope_with_pop() {
    let refused = |s: &str| SmtSession::default().run_script(s).expect_err(s).reason;
    let ok = |s: &str| SmtSession::default().run_script(s).expect(s);
    // A definition made inside a scope is gone after it, with its declarations.
    assert_eq!(
        refused(
            "(declare-const c Bool) (push 1) (define-fun d () Int (ite c 1 2)) (pop 1) \
             (assert (= d 3)) (check-sat)"
        ),
        Refusal::Undeclared("d".into())
    );
    assert_eq!(
        refused("(push 1) (declare-const y Int) (pop 1) (assert (> y 0))"),
        Refusal::Undeclared("y".into())
    );
    assert_eq!(
        refused("(push 1) (declare-fun g (Int) Int) (pop 1) (assert (> (g 1) 0))"),
        Refusal::Undeclared("g".into())
    );
    assert_eq!(
        refused("(declare-const y Int) (declare-fun y () Bool)"),
        Refusal::Redeclared("y".into())
    );
    assert_eq!(
        refused("(declare-fun and (Bool Bool) Bool)"),
        Refusal::Redeclared("and".into())
    );
    // A name popped out of scope can be declared again with another sort.
    assert_eq!(
        ok("(push 1) (declare-const y Int) (assert (> y 0)) (pop 1) \
            (declare-const y Bool) (assert (not y)) (check-sat)"),
        ["sat"]
    );
}

#[test]
fn global_declarations_outlive_pop_with_their_definitions() {
    let script = "(set-option :global-declarations true) (declare-const a Bool) \
                  (declare-const b Bool) (push 1) (define-fun d () Bool (and a b)) \
                  (declare-const k Int) (pop 1) (assert d) (assert (not a)) (check-sat)";
    assert_eq!(
        SmtSession::default().run_script(script).expect("global"),
        ["unsat"]
    );
    let script = "(set-option :global-declarations true) (declare-const c Bool) (push 1) \
                  (define-fun d () Int (ite c 1 2)) (pop 1) (assert (= d 3)) (check-sat)";
    assert_eq!(
        SmtSession::default()
            .run_script(script)
            .expect("global ite"),
        ["unsat"]
    );
}

/// A definition that outlived a name it uses would take the meaning of a later
/// declaration of that name, so the option holds for a whole session.
#[test]
fn global_declarations_are_refused_once_the_script_has_started() {
    let option = |value| format!("(set-option :global-declarations {value})");
    let definition = "(define-fun g ((v Int)) Int (+ v 1))";
    for start in [
        "(declare-const x Int)",
        "(declare-fun f (Int) Int)",
        "(declare-fun x () Int)",
        "(declare-sort S 0)",
        "(define-fun d () Int 1)",
        definition,
        "(assert true)",
        "(push 1)",
        "(push)",
        // What `pop` removes was there.
        "(push 1) (pop 1)",
        "(push 1) (declare-const x Int) (pop 1)",
    ] {
        for value in ["true", "false"] {
            let late = option(value);
            let script = format!("{start} {late} (check-sat)");
            let error = SmtSession::default().run_script(&script).unwrap_err();
            assert_eq!(error.reason, Refusal::LateGlobalDeclarations, "{script}");
            assert_eq!(error.offset, Some(start.len() as u32 + 1), "{script}");
            // The same in a later script of the session, which then goes on.
            let mut session = SmtSession::default();
            session.run_script(start).unwrap();
            let error = session.run_script(&late).unwrap_err();
            assert_eq!(error.reason, Refusal::LateGlobalDeclarations, "{start}");
            assert_eq!(session.run_script("(check-sat)").unwrap(), ["sat"]);
        }
    }
    // The option at the top held already.
    let twice = format!("{0} (push 1) {0}", option("true"));
    let error = SmtSession::default().run_script(&twice).unwrap_err();
    assert_eq!(error.reason, Refusal::LateGlobalDeclarations);
}

#[test]
fn global_declarations_can_follow_what_declares_nothing() {
    let used = "(push 1) (declare-const x Int) (pop 1) (assert (= x 1)) (check-sat)";
    for before in [
        "",
        "(set-logic QF_UFLIA) (set-info :status sat) (set-option :produce-models true)",
        "(set-option :global-declarations false)",
        "(check-sat)",
        "(push 0)",
    ] {
        let script = format!("{before} (set-option :global-declarations true) {used}");
        let answers = SmtSession::default().run_script(&script).expect(&script);
        assert_eq!(answers.last().unwrap(), "sat", "{script}");
    }
    // A refused command declares nothing.
    let mut session = SmtSession::default();
    session.run_script("(declare-const x Foo)").unwrap_err();
    session.run_script("(assert 1)").unwrap_err();
    session
        .run_script("(set-option :global-declarations true)")
        .unwrap();
    assert_eq!(session.run_script(used).unwrap(), ["sat"]);
}

/// Each script is satisfiable. With the option accepted where it stands, the
/// local name in a definition would be taken for the later one, and the answer
/// would be `unsat`.
#[test]
fn a_definition_cannot_outlive_a_name_that_it_uses() {
    for (local, definition, assertion) in [
        (
            "(declare-fun f (Int) Int)",
            "(define-fun c () Int (f 1))",
            "(not (= c (f 1)))",
        ),
        (
            "(declare-const f Int)",
            "(define-fun c ((v Int)) Int (+ v f))",
            "(not (= (c 0) f))",
        ),
    ] {
        let option = "(set-option :global-declarations true)";
        let rest = format!("(pop 1) {local} (assert {assertion}) (check-sat)");
        let script = format!("(push 1) {local} {option} {definition} {rest}");
        let error = SmtSession::default().run_script(&script).unwrap_err();
        assert_eq!(error.reason, Refusal::LateGlobalDeclarations, "{script}");
        assert_eq!(error.report.diagnostics.len(), 1, "{script}");
        // With the option at the top, the first name is still declared.
        let script = format!("{option} (push 1) {local} {definition} {rest}");
        let error = SmtSession::default().run_script(&script).unwrap_err();
        assert_eq!(error.reason, Refusal::Redeclared("f".into()), "{script}");
        // Without it, the definition leaves scope with the name.
        let script = format!("(push 1) {local} {definition} {rest}");
        let error = SmtSession::default().run_script(&script).unwrap_err();
        assert_eq!(error.reason, Refusal::Undeclared("c".into()), "{script}");
    }
}

#[test]
fn a_script_reads_alike_with_every_kind_of_line_end() {
    let script =
        "(declare-const x Int) ; a constant\n(assert (= x 1)) ; |\n(assert (= x 2))\n(check-sat)";
    let mistake = "(declare-const x Int) ; a constant\n\n(assert (= y 1))";
    for end in ["\n", "\r\n", "\r"] {
        let script = script.replace('\n', end);
        let answers = SmtSession::default().run_script(&script).unwrap();
        assert_eq!(answers, ["unsat"], "{script:?}");
        let script = mistake.replace('\n', end);
        let error = SmtSession::default().run_script(&script).unwrap_err();
        let ergodis_report::Place::Span(span) = error.report.diagnostics[0].place.clone().unwrap()
        else {
            panic!("{script:?}: not a place in the script");
        };
        assert_eq!((span.line, span.column), (3, 12), "{script:?}");
    }
}

/// A label is a second declaration of its name, whatever has the name already.
#[test]
fn a_named_label_needs_a_name_of_its_own() {
    let start = "(declare-const a Bool) (declare-const p Bool) (declare-fun f (Int) Int)
                 (define-fun d () Int 1) (define-fun m ((v Int)) Int v)";
    let twice = |name: &str| Refusal::Redeclared(name.into());
    for (rest, name) in [
        ("(assert (! p :named a))", "a"),
        ("(assert (! p :named p))", "p"),
        ("(assert (! p :named f))", "f"),
        ("(assert (! p :named d))", "d"),
        ("(assert (! p :named m))", "m"),
        ("(assert (! p :named |a|))", "a"),
        ("(assert (! p :named and))", "and"),
        ("(assert (! p :named n :other :named a))", "a"),
        ("(assert (! p :named n)) (assert (! a :named n))", "n"),
        ("(assert (and (! p :named n) (! a :named n)))", "n"),
        ("(assert (! p :named n)) (declare-const n Int)", "n"),
        ("(assert (! p :named n)) (define-fun n () Int 1)", "n"),
        ("(define-fun g () Bool (! p :named a))", "a"),
        ("(define-fun g ((v Int)) Bool (! p :named a))", "a"),
        ("(define-fun g () Bool (! p :named g))", "g"),
        ("(define-fun g ((v Int)) Bool (! p :named g))", "g"),
        (
            "(push 1) (assert (! p :named n)) (push 1) (assert (! p :named n))",
            "n",
        ),
    ] {
        let script = format!("{start} {rest}");
        let error = SmtSession::default().run_script(&script).unwrap_err();
        assert_eq!(error.reason, twice(name), "{rest}");
        let report = &error.report.diagnostics;
        assert_eq!(report.len(), 1, "{rest}");
        let reserved = name == "and";
        let code = ["name-taken", "reserved-name"][usize::from(reserved)];
        assert_eq!(report[0].code, code, "{rest}");
        let beside = usize::from(!reserved && name != "g");
        assert_eq!(report[0].related.len(), beside, "{rest}");
    }
    for rest in [
        // A type has names of its own, and `pop` removes a label.
        "(declare-sort S 0) (assert (! p :named S))",
        "(assert (! p :named S)) (declare-sort S 0)",
        "(push 1) (assert (! p :named n)) (pop 1) (assert (! p :named n))",
        "(push 1) (assert (! p :named n)) (pop 1) (declare-const n Int)",
        // Each use of a function repeats no label.
        "(define-fun g ((v Int)) Bool (or (! p :named n) (> v 1))) (assert (g 2)) (assert (g 3))",
        "(assert (! p :other a :named n :more))",
    ] {
        let script = format!("{start} {rest} (check-sat)");
        let answers = SmtSession::default().run_script(&script).expect(rest);
        assert_eq!(answers, ["sat"], "{rest}");
    }
}

/// SMT-LIB gives a label only to a term in which each name has a meaning
/// without the `let`s and parameters around it.
#[test]
fn a_label_stands_only_on_an_expression_without_names_bound_around_it() {
    let start = "(declare-const p Bool) (declare-const y Int) (declare-fun x (Int) Int)
                 (define-fun m ((v Int)) Bool (> v 0))";
    // The name, and which place of it in the text after `start` is marked.
    for (rest, name, place) in [
        ("(assert (let ((x 1)) (! (= x 1) :named n)))", "x", 1),
        ("(assert (let ((x 1)) (! (= y 1 x) :named n)))", "x", 1),
        ("(assert (let ((x true)) (! x :named n)))", "x", 1),
        ("(assert (let ((|a b| true)) (! |a b| :named n)))", "a b", 1),
        // It hides a declared name.
        ("(assert (let ((y 1)) (! (= y 1) :named n)))", "y", 1),
        ("(assert (let ((x 1)) (! (m x) :named n)))", "x", 1),
        // Through other brackets, other labels and another `let`.
        (
            "(assert (let ((x 1)) (! (or p (not (= x 1))) :named n)))",
            "x",
            1,
        ),
        (
            "(assert (let ((x 1)) (! (! (= x 1) :other) :named n)))",
            "x",
            1,
        ),
        (
            "(assert (let ((x 1)) (! (or (! p :named k) (= x 1)) :named n)))",
            "x",
            1,
        ),
        (
            "(assert (let ((x 1)) (! (let ((z 2)) (= x z)) :named n)))",
            "x",
            1,
        ),
        (
            "(assert (let ((x 1)) (! (let ((x x)) (= x 2)) :named n)))",
            "x",
            2,
        ),
        (
            "(assert (let ((x 1)) (let ((z 2)) (! (= x 2) :named n))))",
            "x",
            1,
        ),
        // Only the inner label is on such an expression.
        (
            "(assert (! (let ((x 1)) (! (= x 1) :named k)) :named n))",
            "x",
            1,
        ),
        // In the value of a `let` name.
        (
            "(assert (let ((x p)) (let ((z (! x :named n))) z)))",
            "x",
            1,
        ),
        ("(define-fun g ((v Int)) Bool (! (> v 1) :named n))", "v", 1),
        (
            "(define-fun g ((v Int)) Bool (let ((z v)) (! (> z 1) :named n)))",
            "z",
            1,
        ),
        (
            "(define-fun g ((v Int)) Bool (let ((v 2)) (! (> v 1) :named n)))",
            "v",
            2,
        ),
        (
            "(define-fun g () Bool (let ((x 1)) (! (= x 1) :named n)))",
            "x",
            1,
        ),
    ] {
        let script = format!("{start} {rest}");
        let error = SmtSession::default().run_script(&script).unwrap_err();
        let reason = Refusal::LabelledLocal(name.into());
        assert_eq!(error.reason, reason, "{rest}");
        let words = |at: &(usize, &str)| {
            let around = |c: Option<char>| c.is_none_or(|c| " ()|".contains(c));
            let (before, after) = (&rest[..at.0], &rest[at.0 + name.len()..]);
            around(before.chars().last()) && around(after.chars().next())
        };
        let mut places = rest.match_indices(name).filter(words);
        let at = start.len() + 1 + places.nth(place).unwrap().0;
        assert_eq!(error.offset, Some(at as u32), "{rest}");
        assert_eq!(error.report.diagnostics.len(), 1, "{rest}");
        assert_eq!(error.report.diagnostics[0].code, "label-scope", "{rest}");
    }
    for rest in [
        "(assert (let ((x 1)) (! p :named n)))",
        "(assert (let ((x 1)) (! (let ((x 2)) (= x 2)) :named n)))",
        "(assert (! (let ((x 1)) (= x 1)) :named n))",
        "(assert (let ((x (! p :named n))) x))",
        // After the labelled expression, the names can be used again.
        "(assert (let ((x 1)) (and (! p :named n) (= x 1))))",
        "(assert (let ((x 1)) (and (! (! p :named n) :named k) (= x 1))))",
        // The parameter `v` of `m` has its value inside the expression.
        "(assert (let ((x 1)) (and (! (m 1) :named n) (m x))))",
        // Only the expression counts, and not what else the `!` holds.
        "(assert (let ((x 1)) (! p :named n :other x)))",
        // Without a label an annotation may stand on any expression.
        "(assert (let ((x 1)) (! (= x 1) :other n)))",
        "(define-fun g ((v Int)) Bool (or (! p :named n) (> v 1))) (assert (g 2))",
        "(define-fun g ((v Int)) Bool (! (> v 1) :other n)) (assert (g 2))",
    ] {
        let script = format!("{start} {rest} (check-sat)");
        let answers = SmtSession::default().run_script(&script).expect(rest);
        assert_eq!(answers, ["sat"], "{rest}");
    }
}

/// The outer label of two nested ones stands later in the text.
#[test]
fn a_repeated_label_is_marked_at_its_second_place() {
    for formula in [
        "(! (! p :named n) :named n)",
        "(and (! p :named n) (! p :named n))",
        "(! (! p :named m) :named n :named n)",
    ] {
        let script = format!("(declare-const p Bool) (assert {formula})");
        let error = SmtSession::default().run_script(&script).unwrap_err();
        let places: Vec<u32> = script
            .match_indices("named n")
            .map(|(at, _)| at as u32 + 6)
            .collect();
        assert_eq!(error.offset, Some(places[1]), "{script}");
        let [first] = &error.report.diagnostics[0].related[..] else {
            panic!("{script}: the first place is not shown");
        };
        let ergodis_report::Place::Span(span) = &first.place else {
            panic!("{script}: not a place in the script");
        };
        assert_eq!(span.column as u32, places[0] + 1, "{script}");
    }
}

#[test]
fn a_refused_command_declares_none_of_its_labels() {
    let mut session = SmtSession::default();
    session.run_script("(declare-const p Bool)").unwrap();
    for refused in [
        "(assert (and (! p :named n) missing))",
        "(assert (and (! p :named n) (! p :named p)))",
        "(define-fun p () Bool (! p :named n))",
        "(define-fun g () Int (! p :named n))",
    ] {
        session.run_script(refused).unwrap_err();
    }
    session.run_script("(declare-const n Int)").unwrap();
}

#[test]
fn definitions_persist_across_scripts_of_one_session() {
    let mut sess = SmtSession::default();
    sess.run_script(
        "(declare-const x Int) (define-fun inc ((v Int)) Int (+ v 1)) \
         (define-fun big () Bool (> x 10))",
    )
    .expect("definitions");
    assert_eq!(
        sess.run_script("(push 1) (assert (= (inc x) x)) (check-sat) (pop 1)")
            .expect("macro from an earlier script"),
        ["unsat"]
    );
    assert_eq!(
        sess.run_script("(assert big) (assert (= (inc x) 12)) (check-sat)")
            .expect("definition from an earlier script"),
        ["sat"]
    );
}

#[test]
fn governed_limits_hold_without_a_memory_reading() {
    let g = crate::SolveLimits::governed_with(None, Some(std::time::Duration::from_secs(5)));
    assert_eq!(g.max_learned_bytes, crate::solver::FALLBACK_LEARNED_BYTES);
    assert_eq!(g.max_branches, u32::MAX);
    assert!(g.deadline.is_some(), "the deadline is kept");
}

#[test]
fn a_passed_deadline_stops_the_check_before_it_decides() {
    // `x > 0` would be decided by one theory check; with the deadline
    // already passed, the encoding stops before its first formula.
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, TermDef::Var { name: "x".into() }],
        assumptions: vec![Formula::Atom {
            atom: crate::Atom::DiffLe {
                lhs: 0,
                rhs: 1,
                bound: -1,
            },
        }],
        goal: Formula::False,
    };
    let expired = crate::SolveLimits::governed_with(Some(1 << 30), Some(std::time::Duration::ZERO));
    assert!(matches!(
        crate::check_vc_cdcl(&vc, expired).expect("runs"),
        CheckResult::BudgetExceeded { .. }
    ));
}

#[test]
fn a_search_stopped_in_its_encoding_reports_the_timeout() {
    // The deadline has passed before the search starts, so the encoding
    // stops it; a stop inside the tableau maps through the same governor.
    let vc = RefinementVc {
        terms: vec![TermDef::Zero, TermDef::Var { name: "x".into() }],
        assumptions: vec![Formula::Atom {
            atom: crate::Atom::DiffLe {
                lhs: 0,
                rhs: 1,
                bound: -1,
            },
        }],
        goal: Formula::False,
    };
    let expired = crate::SolveLimits::governed_with(Some(1 << 30), Some(std::time::Duration::ZERO));
    let ended = crate::cdcl::single(&vc, expired, Default::default()).expect("runs");
    assert_eq!(ended.unknown, Some(UnknownReason::Timeout));
}

#[test]
fn deep_nesting_lowers_into_shallow_formulas() {
    let depth = 300_000;
    let script = format!(
        "(declare-const a Bool) (assert {}a{}) (check-sat)",
        "(not ".repeat(depth),
        ")".repeat(depth)
    );
    let res = std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(move || SmtSession::default().run_script(&script))
        .expect("thread")
        .join()
        .expect("no stack overflow");
    // Proxies keep each formula shallow, so solving and checking the
    // definitions they need stay within the stack.
    assert_eq!(res.expect("decided"), ["sat"]);
    let depth = 3_000;
    let script = format!(
        "(declare-const a Bool) (assert {}a{}) (check-sat)",
        "(not ".repeat(depth),
        ")".repeat(depth)
    );
    assert_eq!(
        SmtSession::default().run_script(&script).expect("decided"),
        ["sat"]
    );
}

#[test]
fn push_and_pop_counts_are_bounded_before_any_work() {
    let refused = |s: &str| SmtSession::default().run_script(s).expect_err(s).reason;
    assert_eq!(
        refused("(declare-const x Int) (push 1) (push 100000000000) (check-sat)"),
        Refusal::ScopeCapacity
    );
    assert_eq!(
        refused("(push 2) (pop 100000000000)"),
        Refusal::PopUnderflow
    );
    assert_eq!(
        SmtSession::default()
            .run_script("(declare-const x Int) (push 3) (assert (< x 0)) (pop 2) (pop 1) (assert (> x 0)) (check-sat)")
            .expect("runs"),
        ["sat"]
    );
}

#[test]
fn recursive_and_exponential_templates_are_refused() {
    let refused = |s: &str| {
        SmtSession::new(SmtOptions {
            simplify: false,
            ..SmtOptions::default()
        })
        .run_script(s)
        .expect_err(s)
        .reason
    };
    assert_eq!(
        refused(
            "(declare-const x Int) (define-fun f ((v Int)) Int (f v)) \
             (assert (= (f x) 1)) (check-sat)"
        ),
        Refusal::RecursiveDefinition("f".into())
    );
    // A body may name only what is declared when it is defined, so templates
    // can never form a cycle.
    assert_eq!(
        refused(
            "(declare-const x Int) (define-fun f ((v Int)) Int (h v)) \
             (define-fun h ((v Int)) Int (f v)) (assert (= (h x) 1)) (check-sat)"
        ),
        Refusal::Undeclared("h".into())
    );
    assert_eq!(
        refused(
            "(define-fun f ((v Int)) Bool (> v y)) (declare-const y Int) \
             (assert (f 1)) (check-sat)"
        ),
        Refusal::Undeclared("y".into())
    );
    // Parameters, the body's own let names and annotation names are fine.
    assert_eq!(
        SmtSession::default()
            .run_script(
                "(declare-const y Int) (define-fun f ((v Int)) Bool \
                 (! (let ((w (+ v 1))) (> w y)) :note fy)) (assert (f y)) (check-sat)"
            )
            .expect("well formed"),
        ["sat"]
    );
    // Each template applies the previous one twice: 2^40 applications.
    let mut s = String::from("(declare-const x Int) (define-fun f0 ((v Int)) Int v)");
    for i in 1..=40 {
        s.push_str(&format!(
            " (define-fun f{i} ((v Int)) Int (- (f{p} v) (f{p} v)))",
            p = i - 1
        ));
    }
    s.push_str(" (assert (= (f40 x) 0)) (check-sat)");
    assert_eq!(refused(&s), Refusal::ExpansionCapacity);
}

#[test]
fn application_names_stay_short_under_nesting() {
    let depth = 2_000;
    let script = format!(
        "(declare-fun f (Int) Int) (declare-const x Int) (assert (= {}x{} 0))",
        "(f ".repeat(depth),
        ")".repeat(depth)
    );
    let mut sess = SmtSession::default();
    sess.run_script(&script).expect("lowers");
    let bytes: usize = sess
        .terms
        .iter()
        .map(|t| match t {
            TermDef::App { name, .. } | TermDef::Var { name } => name.len(),
            TermDef::Zero => 0,
        })
        .sum();
    assert!(bytes < 16 * depth, "{bytes} name bytes for depth {depth}");
}

#[test]
fn scripts_of_many_distinct_short_names_are_read() {
    let names: Vec<String> = (0..20_000).map(|i| format!("a{i}")).collect();
    let script = format!("(set-info :names ({})) (check-sat)", names.join(" "));
    assert_eq!(
        SmtSession::default().run_script(&script).expect("reads"),
        ["sat"]
    );
}

#[test]
fn template_expansion_is_bounded_per_script() {
    // Each application of f16 runs about 2^17 frames; every assert alone is
    // well within the bound, but all of them together are not.
    let mut s = String::from("(declare-const x Int) (define-fun f0 ((v Int)) Int v)");
    for i in 1..=16 {
        s.push_str(&format!(
            " (define-fun f{i} ((v Int)) Int (+ (f{p} v) (f{p} v)))",
            p = i - 1
        ));
    }
    for i in 0..100 {
        s.push_str(&format!(" (assert (> (f16 x) {i}))"));
    }
    let e = SmtSession::new(SmtOptions {
        simplify: false,
        ..SmtOptions::default()
    })
    .run_script(&s)
    .expect_err("bounded");
    assert_eq!(e.reason, Refusal::ExpansionCapacity);
}

#[test]
fn a_passed_deadline_stops_reading_and_lowering() {
    let past = crate::SolveLimits {
        deadline: Some(std::time::Instant::now()),
        ..crate::SolveLimits::default()
    };
    let e = SmtSession::new(SmtOptions::new(past))
        .run_script("(declare-const x Int) (assert (> x 0))")
        .expect_err("deadline");
    assert_eq!(e.reason, Refusal::Deadline);
}

/// The owned parts of one check's record.
#[derive(Debug)]
struct Seen {
    index: u64,
    answer: Result<SmtAnswer, Refusal>,
    work: Option<SmtWork>,
    race: Option<RaceReport>,
    times: SmtTimes,
}

/// Run `script` in `session`, keeping each check's record.
fn run_seen(session: &mut SmtSession, script: &str) -> (Result<Vec<String>, SmtError>, Vec<Seen>) {
    let mut seen = Vec::new();
    let out = session.run_script_with(script, &mut |c| {
        seen.push(Seen {
            index: c.index,
            answer: c.answer.map_err(Clone::clone),
            work: c.result.map(SmtWork::of),
            race: c.race,
            times: c.times,
        })
    });
    (out, seen)
}

const PIGEONS: &str = "(declare-const a Int) (declare-const b Int) (declare-const c Int) \
                       (assert (distinct a b c)) \
                       (assert (and (<= 0 a 1) (<= 0 b 1) (<= 0 c 1))) (check-sat)";

#[test]
fn initial_clause_refutation_leaves_no_state_after_pop() {
    let script = "(declare-const x Int) (declare-fun f (Int) Int) \
                  (assert (<= (f x) 0)) (push 1) (assert (> (f x) 0)) \
                  (check-sat) (pop 1) (check-sat)";
    let mut session = SmtSession::new(SmtOptions {
        routing: false,
        ..SmtOptions::default()
    });
    let (out, seen) = run_seen(&mut session, script);
    assert_eq!(out.expect("checks verify"), ["unsat", "sat"]);
    assert_eq!(seen[0].answer, Ok(SmtAnswer::Unsat));
    let work = seen[0].work.expect("initial clause certificate");
    assert_eq!(work.stats, CheckStats::default());
    assert_eq!(work.lemmas, 0);
    assert_eq!(work.learned_clauses, 1);
    assert_eq!(seen[1].answer, Ok(SmtAnswer::Sat));
    let (fresh, fresh_seen) = run_seen(
        &mut SmtSession::new(session.options),
        "(declare-const x Int) (declare-fun f (Int) Int) \
         (assert (<= (f x) 0)) (check-sat)",
    );
    assert_eq!(fresh.expect("fresh check verifies"), ["sat"]);
    assert_eq!(seen[1].work, fresh_seen[0].work);
}

#[test]
fn certificate_checking_is_timed_apart_and_can_be_skipped() {
    let timed = SmtOptions {
        timing: true,
        ..SmtOptions::default()
    };
    let (out, seen) = run_seen(&mut SmtSession::new(timed), PIGEONS);
    assert_eq!(out.expect("runs"), ["unsat"]);
    let t = seen[0].times;
    assert!(t.solve_ns > 0 && t.check_ns > 0, "{t:?}");
    let unchecked = SmtOptions {
        checking: false,
        ..timed
    };
    let (out, seen) = run_seen(&mut SmtSession::new(unchecked), PIGEONS);
    assert_eq!(out.expect("runs"), ["unsat"]);
    assert_eq!(seen[0].times.check_ns, 0);
}

#[test]
fn a_default_session_does_not_read_the_clock() {
    // Browser WebAssembly has no clock, so timing stays off unless asked for.
    let (out, seen) = run_seen(
        &mut SmtSession::default(),
        "(declare-const x Int) (assert (> x 0)) (check-sat)",
    );
    assert_eq!(out.expect("runs"), ["sat"]);
    assert_eq!(seen[0].times, SmtTimes::default());
}

#[test]
fn a_refusal_keeps_the_answers_printed_before_it() {
    let e = SmtSession::default()
        .run_script("(declare-const x Int) (assert (> x 0)) (check-sat) (assert (> y 0))")
        .expect_err("y is undeclared");
    assert_eq!(e.reason, Refusal::Undeclared("y".into()));
    assert_eq!(e.report.output, "sat\n");
}

#[test]
fn formula_memory_is_charged_to_the_budget() {
    let size = FormulaSize {
        nodes: 10,
        linear_entries: 4,
    };
    let bytes = formula_bytes(size, 3, 1);
    let session = |budget| {
        SmtSession::new(SmtOptions::new(crate::SolveLimits {
            max_learned_bytes: budget,
            ..crate::SolveLimits::default()
        }))
    };
    let exact = session(bytes).limits_after(bytes, false).expect("fits");
    assert_eq!(exact.max_learned_bytes, 0);
    assert_eq!(
        session(bytes + 7)
            .limits_after(bytes, false)
            .expect("fits")
            .max_learned_bytes,
        7
    );
    // A race the plan added is named, though the caller asked for none.
    for race in [false, true] {
        let over = session(bytes - 1).limits_after(bytes, race);
        let need = MemoryNeed {
            needed: bytes,
            budget: bytes - 1,
            race,
        };
        assert_eq!(over.expect_err("over"), Refusal::Memory(Box::new(need)));
    }
    for literal in [1, WIDE_TEST_VALUE] {
        let mut seen = false;
        let err = session(0)
            .run_script_with(
                &format!("(declare-const x Int) (assert (= x {literal})) (check-sat)"),
                &mut |check| {
                    assert_eq!(check.plan.outcome, SmtRouteOutcome::OverBudget);
                    seen = true;
                },
            )
            .unwrap_err();
        assert!(seen);
        assert!(matches!(err.reason, Refusal::Memory(_)));
    }
}

#[test]
fn formulas_over_the_budget_are_refused_before_they_are_copied() {
    let mut script = String::from("(declare-const x Int) (declare-const y Int)");
    for i in 0..1000 {
        std::fmt::Write::write_fmt(
            &mut script,
            format_args!("(assert (<= (+ (* 2 x) (* 3 y)) {i}))"),
        )
        .unwrap();
    }
    let copied = |budget| {
        let mut session = SmtSession::new(SmtOptions::new(crate::SolveLimits {
            max_learned_bytes: budget,
            ..crate::SolveLimits::default()
        }));
        session.run_script(&script).expect("no check yet");
        ergodis_test_alloc::peak_bytes(|| session.check_sat(&mut |_| {}))
    };
    let (answer, solving) = copied(u64::MAX);
    assert_eq!(answer, Ok(SmtAnswer::Sat));
    let (answer, refusing) = copied(1 << 12);
    assert!(matches!(answer, Err(Refusal::Memory(_))));
    // A copy holds at least two pairs of 16 bytes for each formula.
    assert!(solving > 32_000, "{solving} bytes");
    assert!(refusing < 1000, "{refusing} bytes");
}

#[test]
fn coefficient_sums_at_and_above_the_limit_are_solved() {
    // 2^61 + 2^61 = 2^62 is at the limit; one more is past it.
    let script = |c: &str| {
        format!(
            "(declare-const x Int) (declare-const y Int) \
             (assert (<= (+ (* 2305843009213693952 x) (* {c} y)) 0)) \
             (assert (>= x 1)) (check-sat)"
        )
    };
    for coefficient in ["2305843009213693952", "2305843009213693953"] {
        assert_eq!(
            SmtSession::default()
                .run_script(&script(coefficient))
                .expect("decided"),
            ["sat"],
        );
    }
    // 2^32 coefficients and wide rows, as in standard benchmarks.
    let xs: Vec<String> = (0..600).map(|i| format!("x{i}")).collect();
    let decls: String = xs
        .iter()
        .map(|x| format!("(declare-const {x} Int) "))
        .collect();
    let wide = format!(
        "{decls}(assert (= (+ {}) (* 4294967296 x0))) (assert (>= x1 1)) (check-sat)",
        xs.join(" ")
    );
    assert_eq!(
        SmtSession::default().run_script(&wide).expect("decided"),
        ["sat"]
    );
}

#[test]
fn each_check_reports_its_answer_and_identical_runs_identical_work() {
    let mut session = SmtSession::default();
    let script = format!("{PIGEONS} (push 1) (assert false) (check-sat) (pop 1)");
    let (out, seen) = run_seen(&mut session, &script);
    assert_eq!(out.expect("runs"), ["unsat", "unsat"]);
    let indices: Vec<u64> = seen.iter().map(|s| s.index).collect();
    assert_eq!(indices, [0, 1]);
    assert!(seen.iter().all(|s| s.answer == Ok(SmtAnswer::Unsat)));
    // Indices count the session's checks across scripts.
    let (_, later) = run_seen(&mut session, "(check-sat)");
    assert_eq!(later[0].index, 2);
    let work = |script: &str| {
        let (out, seen) = run_seen(&mut SmtSession::default(), script);
        out.expect("runs");
        seen[0].work.expect("an answer")
    };
    let w = work(PIGEONS);
    assert!(w.lemmas + w.learned_clauses > 0, "{w:?}");
    assert_eq!(w, work(PIGEONS));
    let other = work("(declare-const a Int) (assert (<= 0 a 1)) (check-sat)");
    assert_eq!((other.lemmas, other.learned_clauses), (0, 0));
    assert_ne!(other.fingerprint, w.fingerprint);
}

#[test]
fn a_refused_check_reports_its_refusal_and_no_result() {
    let mut session = SmtSession::new(SmtOptions::new(crate::SolveLimits {
        max_learned_bytes: 1 << 12,
        ..crate::SolveLimits::default()
    }));
    // Enough assertions that the formulas alone exceed the memory budget,
    // so the second check is refused before it solves.
    let mut script = String::from("(declare-const a Int) (assert (<= 0 a 1)) (check-sat)");
    for k in 0..400 {
        script.push_str(&format!("(assert (or (<= a {k}) (>= a {})))", k + 2));
    }
    script.push_str("(check-sat)");
    let (out, seen) = run_seen(&mut session, &script);
    let e = out.expect_err("refused");
    assert_eq!(e.report.output.lines().count(), 1);
    let [answered, refused] = &seen[..] else {
        panic!("two checks: {seen:?}");
    };
    assert!(answered.answer.is_ok() && answered.work.is_some());
    assert_eq!(refused.answer, Err(e.reason));
    assert!(matches!(refused.answer, Err(Refusal::Memory(_))));
    assert_eq!(refused.work, None);
}

#[test]
fn the_work_fingerprint_covers_the_answer_and_not_the_counters() {
    let model = |values: Vec<i64>, branches_explored| CheckResult::Invalid {
        model: ModelCertificate::narrow(values),
        stats: CheckStats {
            branches_explored,
            ..CheckStats::default()
        },
    };
    let a = SmtWork::of(&model(vec![0, 1], 3));
    assert_eq!(
        a.fingerprint,
        SmtWork::of(&model(vec![0, 1], 9)).fingerprint
    );
    assert_ne!(
        a.fingerprint,
        SmtWork::of(&model(vec![0, 2], 3)).fingerprint
    );
    let exceeded = SmtWork::of(&CheckResult::BudgetExceeded {
        stats: CheckStats::default(),
    });
    assert_ne!(a.fingerprint, exceeded.fingerprint);
}

#[test]
fn a_race_charges_each_search_its_own_normal_form_and_clauses() {
    let script = "(declare-const a Int) (declare-const b Int) \
                  (assert (or (<= a 0) (>= b 3))) (assert (< a b)) (check-sat)";
    let run = |budget: u64, race: bool| {
        let mut session = SmtSession::new(SmtOptions {
            race,
            ..SmtOptions::new(crate::SolveLimits {
                max_learned_bytes: budget,
                ..crate::SolveLimits::default()
            })
        });
        session.run_script(script).map_err(|e| e.reason)
    };
    // The least budget that is not refused for its formulas, by bisection.
    let least = |race: bool| {
        let (mut refused, mut fits) = (0u64, 1u64 << 30);
        while fits - refused > 1 {
            let mid = refused + (fits - refused) / 2;
            match run(mid, race) {
                Err(Refusal::Memory(_)) => refused = mid,
                _ => fits = mid,
            }
        }
        fits
    };
    let (one, two) = (least(false), least(true));
    // The session's own copies are held once and each search's are not.
    assert!(one < two && two < 2 * one, "{one} and {two}");
    let Err(Refusal::Memory(need)) = run(two - 1, true) else {
        panic!("a race needs room for both searches' copies");
    };
    assert!(need.race && need.needed == two, "{need:?}");
    let Err(Refusal::Memory(need)) = run(one - 1, false) else {
        panic!("one search needs room for its copy");
    };
    assert!(!need.race && need.needed == one, "{need:?}");
    assert_eq!(run(1 << 30, true).expect("a race fits"), ["sat"]);
}

#[test]
fn a_race_reports_on_each_check_it_runs() {
    let racing = |limits| SmtOptions {
        race: true,
        ..SmtOptions::new(limits)
    };
    let (out, seen) = run_seen(
        &mut SmtSession::new(racing(crate::SolveLimits::default())),
        PIGEONS,
    );
    assert_eq!(out.expect("runs"), ["unsat"]);
    let report = seen[0].race.expect("a race reports");
    assert!(
        report.answered.is_some() && report.thread_ns > 0,
        "{report:?}"
    );
    // A check that is refused reports no race.
    let mut script = String::from("(declare-const a Int) (assert (<= 0 a 1)) (check-sat)");
    for k in 0..4000 {
        script.push_str(&format!("(assert (or (<= a {k}) (>= a {})))", k + 2));
    }
    script.push_str("(check-sat)");
    let tight = racing(crate::SolveLimits {
        max_learned_bytes: 1 << 20,
        ..crate::SolveLimits::default()
    });
    let (out, seen) = run_seen(&mut SmtSession::new(tight), &script);
    assert_eq!(out.expect_err("refused").report.output.lines().count(), 1);
    assert!(seen[0].race.is_some());
    assert!(matches!(seen[1].answer, Err(Refusal::Memory(_))));
    assert_eq!(seen[1].race, None);
    // A session that does not race reports no race.
    let (out, seen) = run_seen(&mut SmtSession::default(), PIGEONS);
    assert_eq!(out.expect("runs"), ["unsat"]);
    assert_eq!(seen[0].race, None);
}

#[test]
fn a_checked_answer_is_reported_as_its_verdict_allows() {
    let decided = || {
        Ok(Ended {
            result: CheckResult::Invalid {
                model: ModelCertificate::narrow(vec![0]),
                stats: CheckStats::default(),
            },
            unknown: None,
        })
    };
    let rejected = || UfidlError("forged".into());
    assert_eq!(settle(decided(), |_| None).0, Ok(SmtAnswer::Sat));
    assert_eq!(SmtAnswer::Unknown.to_string(), "unknown");
    assert_eq!(
        settle(decided(), |_| Some(Ok(Verdict::Verified))).0,
        Ok(SmtAnswer::Sat)
    );
    // A check that runs out of time reports `unknown` and keeps the result.
    let (answer, res) = settle(decided(), |_| Some(Ok(Verdict::DeadlinePassed)));
    assert_eq!(answer, Ok(SmtAnswer::Unknown));
    let res = res.unwrap();
    assert!(matches!(res.result, CheckResult::Invalid { .. }));
    assert_eq!(res.unknown, Some(UnknownReason::Timeout));
    // A rejected certificate is refused and keeps the result.
    let (answer, res) = settle(decided(), |_| Some(Err(rejected())));
    assert_eq!(answer, Err(Refusal::CertificateRejected(rejected())));
    assert!(res.is_some());
    // A limit is not checked; a solver error has no result.
    let stopped = CheckResult::BudgetExceeded {
        stats: CheckStats::default(),
    };
    let limit = Ended::new(stopped, UnknownReason::Memory);
    let (answer, res) = settle(Ok(limit.clone()), |_| panic!("a limit has no certificate"));
    assert_eq!(answer, Ok(SmtAnswer::Unknown));
    assert_eq!(res, Some(limit));
    let (answer, res) = settle(Err(Refusal::Internal(rejected())), |_| {
        panic!("nothing to check")
    });
    assert_eq!(answer, Err(Refusal::Internal(rejected())));
    assert!(res.is_none());
}

#[test]
fn each_check_of_a_script_is_timed_on_its_own_and_lends_its_input() {
    let timed = SmtOptions {
        timing: true,
        ..SmtOptions::default()
    };
    let script = format!("{PIGEONS} (push 1) (assert (= a 0)) (check-sat) (pop 1)");
    let mut session = SmtSession::new(timed);
    let mut assumptions = Vec::new();
    let mut times = Vec::new();
    let out = session.run_script_with(&script, &mut |c| {
        assert_eq!(c.vc.goal, Formula::False);
        assumptions.push(c.vc.assumptions.len());
        times.push(c.times);
    });
    assert_eq!(out.expect("runs"), ["unsat", "unsat"]);
    // The second check sees the pushed assertion.
    assert_eq!(assumptions.len(), 2);
    assert!(assumptions[1] > assumptions[0], "{assumptions:?}");
    for t in &times {
        assert!(t.solve_ns > 0 && t.check_ns > 0, "{t:?}");
    }
}

#[test]
fn a_failed_command_keeps_the_definitions_of_terms_it_shared() {
    // A command builds a shared `ite` term and then fails. A later assertion
    // of the same `ite` gets the same term, which must stay defined. The
    // condition `c` is a parameterless definition of a compound formula, so
    // every use of it is the same proxy literal and the term is shared.
    let decls = "(declare-const x Int) (declare-const p Bool) (declare-const q Bool) \
                 (define-fun c () Bool (and p q))";
    let failing = [
        // An undeclared name after the `ite` in an assertion.
        "(assert (and (= x (ite p 1 2)) (foo)))",
        "(assert (and (= x (ite c 1 2)) (foo)))",
        // The same in a definition's body.
        "(define-fun d () Int (+ (ite p 1 2) (foo)))",
        "(define-fun d () Int (+ (ite c 1 2) (foo)))",
    ];
    for failed in failing {
        let mut sess = SmtSession::default();
        sess.run_script(decls).expect("declares");
        assert!(sess.run_script(failed).is_err(), "{failed}");
        let shared = sess.ite_ids.len();
        assert_eq!(shared, 1, "{failed}");
        let cond = if failed.contains("ite c") { "c" } else { "p" };
        let out = sess
            .run_script(&format!(
                "(assert (= x (ite {cond} 1 2))) (assert (= x 5)) (check-sat)"
            ))
            .expect("runs");
        assert_eq!(out, ["unsat"], "{failed}");
        assert_eq!(sess.ite_ids.len(), shared, "the later `ite` is shared");
    }
}

/// Whether some session definition mentions term `k`.
fn defined(sess: &SmtSession, k: u32) -> bool {
    fn mentions(f: &Formula, k: u32) -> bool {
        match f {
            Formula::Atom { atom } => match atom {
                Atom::Eq { lhs, rhs } | Atom::Neq { lhs, rhs } => *lhs == k || *rhs == k,
                Atom::DiffLe { lhs, rhs, .. } => *lhs == k || *rhs == k,
                Atom::LinearLe { terms, .. } => terms.iter().any(|&(t, _)| t == k),
            },
            Formula::Not { inner } => mentions(inner, k),
            Formula::Implies { lhs, rhs } => mentions(lhs, k) || mentions(rhs, k),
            Formula::And { items } | Formula::Or { items } => items.iter().any(|i| mentions(i, k)),
            _ => false,
        }
    }
    sess.definitions
        .iter()
        .any(|d| d.term == k && mentions(&d.formula, k))
}

/// Run `script` in `session` with a deadline `left` from the moment it has been
/// read, so that the time reading takes does not count: what it prints, and
/// why it is refused, if it is. With no time left the first command still runs
/// as if the time ended in it.
fn run_once_read(
    session: &mut SmtSession,
    script: &str,
    left: std::time::Duration,
    on_check: &mut dyn FnMut(&SmtCheck<'_>),
) -> (Vec<String>, Option<Refusal>) {
    let src = script.as_bytes();
    let (rd, read) = Reader::of(src);
    read.expect("reads");
    let deadline = Some(Instant::now() + left);
    session.options.limits.deadline = deadline;
    let carry = Carry::new(std::mem::take(&mut session.templates));
    let mut low = Lowering::new(&rd, src, carry, deadline, session.options.simplify);
    low.allow(rd.node_count());
    let commands = Commands {
        from: rd.first(),
        stop: NONE,
        shares: false,
        late: false,
    };
    let mut lines = Vec::new();
    let mut print = |line: &str| {
        lines.push(line.to_owned());
        true
    };
    let ran = session.run_commands(&rd, &mut low, commands, &mut print, on_check);
    let refused = ran.err().map(|(_, e)| e.reason);
    session.definitions.extend(low.take_pending());
    session.templates = low.finish().templates();
    (lines, refused)
}

/// Definitions of `f0` to `f30`, where each uses the one before it twice, so
/// `f30` expands into far more steps than lowering runs between two reads of
/// the clock.
fn doubling() -> String {
    let mut script = String::from("(define-fun f0 ((z Int)) Int (+ z 1))");
    for i in 1..=30 {
        let (last, step) = (i - 1, 1u64 << i);
        script +=
            &format!("(define-fun f{i} ((z Int)) Int (+ (f{last} z) (f{last} (+ z {step}))))");
    }
    script
}

#[test]
fn a_deadline_during_lowering_keeps_the_definitions_of_shared_terms() {
    // The time is over from the start, and the clock is first read while the
    // second conjunct expands, after the `ite` is built.
    let script = format!(
        "(declare-const x Int)(declare-const p Bool){}\
         (assert (and (= x (ite p 1 2)) (= x (f30 x))))",
        doubling()
    );
    let mut sess = SmtSession::default();
    let ran = run_once_read(&mut sess, &script, Default::default(), &mut |_| {});
    assert_eq!(ran, (Vec::new(), None));
    // The assertion has no effect past the deadline.
    assert!(sess.assertions.is_empty());
    // The session refuses every later script once its deadline has passed,
    // so check the invariant directly: every shared term is defined.
    assert_eq!(sess.ite_ids.len(), 1);
    for &k in sess.ite_ids.values() {
        assert!(defined(&sess, k), "term {k}");
    }
}

/// Far less than the check of [`pigeonhole`] takes.
const TIGHT: std::time::Duration = std::time::Duration::from_millis(60);

/// `pigeons` pigeons in one hole fewer, which has no short refutation.
fn pigeonhole(pigeons: usize) -> String {
    let mut script = String::new();
    for p in 0..pigeons {
        script += &format!(
            "(declare-const p{p} Int)(assert (<= 1 p{p} {}))",
            pigeons - 1
        );
        for q in 0..p {
            script += &format!("(assert (not (= p{q} p{p})))");
        }
    }
    script
}

/// What a script prints and why it is refused when its time ends in its first
/// check, or before that check on a slow host, and how many checks it reports.
fn after_a_timeout(rest: &str) -> (Vec<String>, Option<Refusal>, u64) {
    let mut checks = 0;
    let script = format!("{}(check-sat){rest}", pigeonhole(14));
    let mut session = SmtSession::default();
    let (lines, refused) = run_once_read(&mut session, &script, TIGHT, &mut |_| checks += 1);
    (lines, refused, checks)
}

#[test]
fn every_check_after_a_timeout_is_unknown_however_long_the_script() {
    let tail = "(push 1)(assert (= (f 2) 1))(check-sat)(pop 1)";
    for asserts in [0, 1, 100, 20_000] {
        let long = "(assert (<= (+ p1 p2 p3) 20))".repeat(asserts);
        let rest = format!("(declare-fun f (Int) Int){long}{tail}(check-sat)(exit)(check-sat)");
        let (lines, refused, checks) = after_a_timeout(&rest);
        assert_eq!((refused, checks), (None, 3), "{asserts}");
        assert_eq!(lines, ["unknown"; 3], "{asserts}");
    }
}

#[test]
fn a_command_that_prints_is_still_checked_after_a_timeout() {
    for (rest, reason, unknown) in [
        ("(check-sat p1)", Refusal::Malformed("arguments"), 1),
        ("(check-sat)(get-model)(check-sat)", Refusal::NoModel, 2),
        (
            "(assert (> y 1))(get-info :name)",
            Refusal::UnsupportedCommand("get-info".into()),
            1,
        ),
        ("(assert true)(get-model)", Refusal::StaleModel, 1),
    ] {
        let (lines, refused, _) = after_a_timeout(rest);
        assert_eq!(refused, Some(reason), "{rest}");
        assert_eq!(lines, vec!["unknown"; unknown], "{rest}");
    }
}

#[test]
fn a_time_that_ends_in_an_assertion_leaves_the_next_checks_unknown() {
    // The time is over from the start, and the clock is first read in the
    // expansion of the first assertion.
    let script = format!(
        "{}(assert (= 0 (f30 1)))(assert false)(check-sat)",
        doubling()
    );
    let mut session = SmtSession::default();
    let ran = run_once_read(&mut session, &script, Default::default(), &mut |_| {});
    assert_eq!(ran, (vec!["unknown".to_owned()], None));
    assert!(session.assertions.is_empty());
}

#[test]
fn long_numbers_do_not_outlast_the_deadline() {
    // Each value takes thousands of times as long as a 64-bit one.
    let time = std::time::Duration::from_millis(200);
    for digits in [300, 2_000, 20_000] {
        let number = "9".repeat(digits);
        let script = format!(
            "(declare-const x Int)(declare-const y Int)\
             (assert (< {number} (+ (* 3 x) (* 5 y)) (* 2 {number})))(check-sat)"
        );
        let start = Instant::now();
        let (lines, refused) =
            run_once_read(&mut SmtSession::default(), &script, time, &mut |_| {});
        assert_eq!((lines.len(), refused), (1, None), "{digits}");
        // A debug build on a loaded host stays well within this.
        assert!(
            start.elapsed() < std::time::Duration::from_secs(30),
            "{digits}: {:?}",
            start.elapsed()
        );
    }
}

/// The size of `vc`'s formulas.
pub(super) fn size(vc: &RefinementVc) -> FormulaSize {
    vc.validated_size().expect("valid")
}

/// The lowered verification condition of the script's only check.
pub(super) fn lowered(script: &str) -> RefinementVc {
    let options = SmtOptions {
        routing: false,
        checking: false,
        ..SmtOptions::default()
    };
    let mut vc = None;
    SmtSession::new(options)
        .run_script_with(script, &mut |c| vc = Some(c.vc.clone()))
        .expect("script runs");
    vc.expect("one check")
}

#[test]
fn assertion_only_pop_keeps_shared_template_definitions() {
    for uses in [1, 2] {
        let mut session = SmtSession::default();
        let out = session
            .run_script(&format!(
                "(declare-const x Int)
                 (define-fun f ((v Int)) Bool (and (< 0 v) (< v 3)))
                 (push 1) {} (check-sat) (pop 1)
                 (assert (not (f x))) (check-sat)",
                "(assert (f x)) ".repeat(uses),
            ))
            .expect("proxy survives assertion-only pop");
        assert_eq!(out, ["sat", "sat"]);
        assert_eq!(session.template_values.len(), 1);
        assert_eq!(session.definitions.len(), 1);
    }
}

#[test]
fn symbol_restoring_pop_invalidates_template_applications() {
    for simplify in [false, true] {
        let mut session = SmtSession::new(SmtOptions {
            simplify,
            ..SmtOptions::default()
        });
        session
            .run_script(
                "(push 1) (declare-const x Int)
             (define-fun f ((v Int)) Int (+ v x))
             (assert (= (f 1) 2)) (pop 1)",
            )
            .expect("scoped x and f");
        assert!(session.template_values.is_empty());
        let failed = session.run_script("(assert (= (f 1) 2))").unwrap_err();
        assert_eq!(failed.reason, Refusal::Undeclared("f".into()));
        let out = session
            .run_script(
                "(declare-const x Int) (assert (= x 5))
             (define-fun f ((v Int)) Int (+ v x))
             (assert (= (f 1) 6)) (check-sat)",
            )
            .expect("new declaration has a fresh term");
        assert_eq!(out, ["sat"]);
    }
}

#[test]
fn a_failed_command_keeps_a_completed_template_application() {
    for uses in [1, 2] {
        let mut session = SmtSession::default();
        session
            .run_script(
                "(declare-const x Int)
                 (define-fun f ((v Int)) Bool (and (< 0 v) (< v 3)))",
            )
            .unwrap();
        assert!(session
            .run_script(&format!(
                "(assert (and {}(missing)))",
                "(f x) ".repeat(uses)
            ))
            .is_err());
        assert_eq!(session.template_values.len(), 1);
        assert_eq!(session.definitions.len(), 1);
        let terms = session.terms.len();
        assert_eq!(
            session
                .run_script("(assert (not (f x))) (assert (= x 1)) (check-sat)")
                .unwrap(),
            ["unsat"]
        );
        assert_eq!(session.terms.len(), terms);
        assert_eq!(session.template_values.len(), 1);
    }
}

#[test]
fn a_hidden_free_name_cannot_leave_a_cached_failed_application() {
    for simplify in [false, true] {
        let mut session = SmtSession::new(SmtOptions {
            simplify,
            ..SmtOptions::default()
        });
        // A let binder names nothing outside its let.
        let hidden = "(define-fun f ((v Int)) Int (+ (let ((x v)) x) x))";
        assert_eq!(
            session.run_script(hidden).unwrap_err().reason,
            Refusal::Undeclared("x".into())
        );
        session
            .run_script(&format!("(push 1) (declare-const x Int) {hidden} (pop 1)"))
            .expect("f is defined beside x");
        assert_eq!(
            session
                .run_script("(assert (= (f 1) 3))")
                .unwrap_err()
                .reason,
            Refusal::Undeclared("f".into())
        );
        assert!(session.template_values.is_empty());
        let out = session
            .run_script(&format!(
                "(declare-const x Int) (assert (= x 2)) {hidden}
             (assert (= (f 1) 3)) (check-sat)"
            ))
            .expect("the failed call left no stale result");
        assert_eq!(out, ["sat"]);
        session
            .run_script("(push 1) (assert (= (f 1) 3)) (pop 1)")
            .unwrap();
        assert_eq!(
            session
                .run_script("(assert (= (f 1) 4)) (check-sat)")
                .unwrap(),
            ["unsat"]
        );
    }
}

#[test]
fn argument_sort_failures_do_not_create_earlier_boolean_proxies() {
    let mut session = SmtSession::new(SmtOptions {
        simplify: false,
        ..SmtOptions::default()
    });
    session
        .run_script(
            "(declare-const p Bool) (declare-const q Bool)
         (define-fun f ((b Bool) (v Int)) Bool b)",
        )
        .unwrap();
    let terms = session.terms.len();
    assert_eq!(
        session
            .run_script("(assert (f (and p q) true))")
            .unwrap_err()
            .reason,
        mismatch("argument", "Int", "Bool", Some(("f", None))),
    );
    assert_eq!(session.terms.len(), terms);
    assert!(session.definitions.is_empty());
    assert!(session.template_values.is_empty());
}

#[test]
fn a_definition_is_checked_when_it_is_made_and_adds_nothing() {
    let mut session = SmtSession::default();
    session
        .run_script("(declare-sort S 0) (declare-const s S) (declare-fun f (S) Int)")
        .unwrap();
    let terms = session.terms.len();
    for (script, reason) in [
        (
            "(define-fun d ((v S)) S (+ (f v) 1))",
            mismatch("define-fun body", "S", "Int", None),
        ),
        (
            "(define-fun d ((v Int)) Int (f v))",
            mismatch("argument", "S", "Int", Some(("f", None))),
        ),
        (
            "(define-fun d ((v S)) Int (f v v))",
            arity("f", 1, Some(1), 2),
        ),
    ] {
        assert_eq!(session.run_script(script).unwrap_err().reason, reason);
    }
    // A product of parameters or an operator lowering refuses is refused
    // only where it is applied.
    session
        .run_script(
            "(define-fun mul ((v Int) (w Int)) Int (* v w)) (define-fun half ((v Int)) Int (div v 2))
             (define-fun big ((v S)) Bool (and (= v s) (< (f v) 99999999999999999999999)))",
        )
        .expect("well sorted");
    assert_eq!(session.terms.len(), terms);
    assert!(session.definitions.is_empty());
    assert!(!session.needs_wide_operands());
    let refused =
        |script: &str, session: &mut SmtSession| session.run_script(script).unwrap_err().reason;
    assert_eq!(
        refused("(assert (= (half 2) 1))", &mut session),
        Refusal::UnsupportedOperator("div".into())
    );
    assert_eq!(
        session
            .run_script("(assert (= (mul 2 (f s)) 6)) (check-sat)")
            .unwrap(),
        ["sat"]
    );
}

#[test]
fn a_sort_mismatch_locates_the_argument_and_the_declaration() {
    let script = "(declare-fun |f g| (Int |my sort|) Int) (declare-const b Bool) \
                  (assert (= (|f g| 1 b) 1))"
        .replace("(declare-fun", "(declare-sort |my sort| 0) (declare-fun");
    let e = SmtSession::default().run_script(&script).unwrap_err();
    let at = |text: &str| script.find(text).map(|i| i as u32);
    assert_eq!(e.offset, at("b) 1)"));
    assert_eq!(
        e.reason,
        mismatch(
            "argument",
            "|my sort|",
            "Bool",
            Some(("f g", at("f g| (Int"))),
        )
    );
}

#[test]
fn an_arity_refusal_locates_the_declaration() {
    for script in [
        "(declare-fun f (Int) Bool) (assert (f 1 2))",
        "(define-fun f ((v Int)) Bool (> v 0)) (assert (f 1 2))",
    ] {
        let mut session = SmtSession::default();
        let e = session.run_script(script).unwrap_err();
        assert_eq!(e.offset, script.find("(f 1 2)").map(|i| i as u32));
        let Refusal::Arity(m) = e.reason else {
            panic!("{script}: {:?}", e.reason);
        };
        let declared = script.find("f (").map(|i| i as u32);
        assert_eq!(m.applied.declared, declared, "{script}");
        // An offset in an earlier script is not given.
        let e = session.run_script("(assert (f 1 2))").unwrap_err();
        assert_eq!(e.reason, arity("f", 1, Some(1), 2));
    }
}

#[test]
fn a_model_gives_constants_of_a_declared_sort_abstract_values() {
    let out = SmtSession::default()
        .run_script(
            "(declare-sort S 0) (declare-sort |T 1| 0) (declare-const a S) (declare-const b S)
             (declare-const c S) (declare-const t |T 1|)
             (assert (= a c)) (assert (distinct a b)) (check-sat) (get-model)",
        )
        .unwrap();
    assert_eq!(
        out[1],
        "(model\n  (define-fun a () S (as @0 S))\n  (define-fun b () S (as @1 S))\n  \
         (define-fun c () S (as @0 S))\n  (define-fun t () |T 1| (as @0 |T 1|))\n)"
    );
}

#[test]
fn a_constant_false_assertion_does_not_hide_a_solver_limit() {
    let vc = RefinementVc {
        terms: vec![
            TermDef::Zero,
            TermDef::App {
                name: "a".into(),
                func: "f".into(),
                args: vec![0; 17],
            },
        ],
        assumptions: vec![Formula::False],
        goal: Formula::False,
    };
    let routed = plan::Routed {
        route: plan::Route::Refuted,
        ..plan::route(&plan::CLASSES[0], &SmtOptions::default())
    };
    let size = vc.validated_within(MAX_TERMS, MAX_FORMULA_NODES);
    let size = size.map_err(Refusal::from);
    let (decided, ..) = SmtSession::default().decide(&vc, size, routed);
    assert!(matches!(decided, Err(Refusal::Internal(_))));
}

/// A function may be declared with any number of parameters, and is refused
/// where a formula uses it with more than the solver admits.
#[test]
fn a_function_of_too_many_arguments_is_refused_where_it_is_used() {
    let (types, values) = (" Int".repeat(17), " 1".repeat(17));
    let declare = format!("(declare-fun h ({types}) Int)");
    let start = format!("{declare} (define-fun g ((v Int)) Int (h{values}))");
    let run = |rest: &str| SmtSession::default().run_script(&format!("{start} {rest}"));
    assert_eq!(run("(check-sat)").expect("no use"), ["sat"]);
    for used in [
        format!("(assert (= 1 (h{values})))"),
        "(assert (= 1 (g 1)))".into(),
        format!("(define-fun c () Int (h{values}))"),
    ] {
        let error = run(&used).expect_err(&used);
        let Refusal::ArgumentCapacity(applied, 17) = &error.reason else {
            panic!("{used}: {error:?}");
        };
        assert_eq!((&*applied.name, applied.declared), ("h", Some(13)));
        let diagnostic = &error.report.diagnostics[0];
        assert_eq!(diagnostic.code, "arguments");
        assert_eq!(
            diagnostic.message,
            "`h` takes 17 arguments, but a function can have at most 16"
        );
        assert_eq!(
            error.report.value,
            Some(ergodis_report::LimitValue::Count(16))
        );
    }
    // A wrong count is the mistake to report first.
    let error = run("(assert (= 1 (h 1)))").expect_err("one argument");
    assert!(matches!(error.reason, Refusal::Arity(_)));
    let sixteen = format!(
        "(declare-fun k ({}) Int) (assert (= 1 (k{}))) (check-sat)",
        " Int".repeat(16),
        " 1".repeat(16)
    );
    assert_eq!(run(&sixteen).expect("at the limit"), ["sat"]);
}

/// A name can be both a type and a constant, and each is declared in its own
/// level.
#[test]
fn a_type_and_a_constant_of_one_name_leave_scope_apart() {
    for (outer, declare, used) in [
        (
            "(declare-sort S 0)",
            "(declare-const S Int)",
            "(assert (> S 1))",
        ),
        (
            "(declare-sort S 0)",
            "(declare-fun S (Int) Int)",
            "(assert (> (S 1) 1))",
        ),
        (
            "(declare-const S Int)",
            "(declare-sort S 0)",
            "(declare-const a S)",
        ),
    ] {
        let script = format!("{outer} (push 1) {declare} {used} (check-sat) (pop 1)");
        let mut session = SmtSession::default();
        assert_eq!(session.run_script(&script).expect(&script), ["sat"]);
        // The inner declaration is gone and the outer one is still there.
        session.run_script(declare).expect(declare);
        let again = session.run_script(outer).unwrap_err();
        assert_eq!(again.reason, Refusal::Redeclared("S".into()), "{script}");
    }
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "takes about 2 s optimized and minutes unoptimized; run with --release"
)]
fn row_splits_are_kept_beside_equations_with_large_coefficients() {
    // Equations through function applications with coefficients near 10^8
    // and bounded constants: the row splits decide both checks, and
    // parameter splits in their place did not within 20 seconds.
    let script = [
        "(declare-fun f (Int) Int)",
        "(declare-const x0 Int)",
        "(declare-const x1 Int)",
        "(declare-const x2 Int)",
        "(declare-const x3 Int)",
        "(declare-const x4 Int)",
        "(declare-const x5 Int)",
        "(declare-const p0 Bool)",
        "(declare-const p1 Bool)",
        "(assert (= (+ (* (- 503449) x5) (* 7 x3) 427279297) (f x0)))",
        "(assert (or (= p1 (>= (+ (* 300538 x5) (* (- 6) (f x0)) (* 8 x3) (* (- 6) (ite p0 x5 x0)) 436384114) x4)) (<= (+ (* 9 x5) (* (- 1) x4) 754101915) (f x4))))",
        "(assert (= (+ (* (- 103783383) (f x2)) (* (- 2) (f x3)) (* (- 615711133) x1) (* (- 420333) x3) (- 10)) x0))",
        "(assert (<= (- 446835) x2 446835))",
        "(assert (<= (- 26308) x1 26308))",
        "(assert (<= (- 5) x0 5))",
        "(check-sat)",
        "(push 1)",
        "(assert (> (+ (* 192919900 (f x4)) (* 163074 (ite p1 x3 x4)) (* 126150 x3) (- 903758088)) 0))",
        "(assert (or (> (+ (* (- 76) x2) (* 1 x4) (* 1 (f x3)) (- 1)) 0) (= (+ (* (- 803816046) (f (+ x5 1))) (* 9 x5) (* 15 x2) (* (- 7) (f x3)) 200941130) (ite p1 x4 x3))))",
        "(assert (>= (+ (* 207614 (f x0)) (* 6 x0) (* (- 607556869) x5) (* (- 3) x1) (- 252877645)) 0))",
        "(assert (= p1 (= (+ (* (- 773977343) x0) (- 953846851)) 0)))",
        "(check-sat)",
        "(pop 1)",
    ]
    .join("\n");
    // The governed limits of the command, without a time limit.
    let limits = SolveLimits::governed(None);
    assert_eq!(
        SmtSession::new(SmtOptions::new(limits))
            .run_script(&script)
            .expect("runs"),
        ["sat", "sat"]
    );
}

#[test]
fn cube_values_that_a_function_splits_on_do_not_repeat_the_trial() {
    // The search splits one term four times, and the cube test then gives
    // integer values that a disequality or a function's consistency splits
    // on three ways, with no integer split of that term. Run again at the
    // same count, the trial gives such values each time and the search
    // drifts until its limit.
    let script = "(declare-fun f (Int) Int)
        (declare-const x0 Int) (declare-const x1 Int) (declare-const x2 Int)
        (declare-const x3 Int) (declare-const x4 Int) (declare-const x5 Int)
        (declare-const x6 Int) (declare-const x7 Int) (declare-const x8 Int)
        (assert (= (+ (* (- 1) x2) x0 (f x3) (* 62 x0)) 85))
        (assert (> (+ (* (- 39) x7) (f (+ x1 (- 2))) (* (- 3) x7)) (- 114)))
        (assert (or (> (+ (* 2 x1) (* 27 (f (+ x2 (- 2)))) (* 42 x8)) 4) (= x3 (+ x3 (* 25 x1)))))
        (assert (or (= (+ (* (- 65) x1) (* (- 32) x0) (* (- 2) x5)) 1)
                    (> (+ (* (- 60) x2) (* (- 1) x4)) (- 22))))
        (assert (or (<= (+ (* (- 13) (f x4)) (* 3 x8) x4) (- 75)) (<= (f x6) 36)))
        (assert (distinct (f x5) (f (+ x7 2))))
        (assert (= (+ (* 39 (f x2)) x4 (* (- 1) x2)) (- 2)))
        (assert (= (+ (* (- 29) x6) x8) 32))
        (check-sat)";
    let mut session = SmtSession::new(SmtOptions::new(SolveLimits {
        max_branches: 50_000,
        ..SolveLimits::default()
    }));
    assert_eq!(session.run_script(script).expect("runs"), ["sat"]);
}
