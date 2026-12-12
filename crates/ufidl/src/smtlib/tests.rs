use super::*;

pub(super) const WIDE_TEST_VALUE: u128 = 1 << 70;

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
fn a_sticky_wide_route_preserves_narrow_model_values() {
    use crate::contract::MAX_COEFF_SUM;

    let mut session = SmtSession::default();
    session
        .run_script(&format!(
            "(declare-const x Int) (declare-const y Int)
             (push 1) (assert (<= (+ (* {MAX_COEFF_SUM} x) y) 0)) (pop 1)",
        ))
        .expect("the excessive coefficient sum is carried");
    assert!(session.is_wide());
    let mut verified = false;
    let output = session
        .run_script_with(
            "(assert (= x 3)) (assert (= y (- 2))) (check-sat) (get-model)",
            &mut |check| {
                let result = check.result.expect("a narrow model on the wide route");
                let CheckResult::Invalid { model, .. } = result else {
                    panic!("expected a model, got {result:?}");
                };
                assert_eq!(model.values[1..3], [3, -2]);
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
            "(model\n  (define-fun x () Int 3)\n  (define-fun y () Int (- 2))\n)"
        ],
    );
}

#[test]
fn wide_route_survives_pop_and_failed_commands() {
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
            session
                .run_script("(assert (= x 0)) (check-sat)")
                .unwrap_err()
                .reason,
            Refusal::WideModel,
        );
    }
}

#[test]
fn a_wide_fractional_value_is_unknown() {
    let script = format!(
        "(declare-const x Int) (assert (= (* 2 x) {})) (check-sat)",
        WIDE_TEST_VALUE + 1,
    );
    assert_eq!(
        SmtSession::default().run_script(&script).unwrap(),
        ["unknown"]
    );
}

#[test]
fn a_wide_model_has_a_typed_refusal() {
    let script = format!("(declare-const x Int) (assert (= x {WIDE_TEST_VALUE})) (check-sat)",);
    let err = SmtSession::default().run_script(&script).unwrap_err();
    assert_eq!(err.reason, Refusal::WideModel);
    assert_eq!(err.reason.code(), "wide-model");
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
        assert_eq!(err.reason.code(), "wide-threads");
        let mut session = SmtSession::new(SmtOptions {
            parallel,
            ..SmtOptions::default()
        });
        assert_eq!(session.run_script(&script).unwrap(), ["unsat"]);
    }
}

#[test]
fn a_wide_model_refusal_clears_the_previous_model() {
    let mut session = SmtSession::default();
    assert_eq!(
        session
            .run_script("(declare-const x Int) (check-sat)")
            .unwrap(),
        ["sat"],
    );
    assert!(session.run_script("(get-model)").is_ok());
    let err = session
        .run_script(&format!("(assert (= x {WIDE_TEST_VALUE})) (check-sat)"))
        .unwrap_err();
    assert_eq!(err.reason, Refusal::WideModel);
    let err = session.run_script("(get-model)").unwrap_err();
    assert_eq!(err.reason, Refusal::NoModel);
    assert!(err.output.is_empty());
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

    for refused in [
        "(declare-fun x () Int) (assert (<= x 2.5)) (check-sat)",
        "(declare-fun x () Int) (assert (<= x \"s\")) (check-sat)",
        "(declare-fun x () Int) (assert (<= x 123456789012345678901234)) (check-sat)",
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
        matches!(&e.reason, Refusal::SolverCapacity(m) if m.0.contains("memory budget")),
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
        (e.reason.code(), e.offset),
        ("unsupported-literal", Some(37))
    );
    let e = refused("(declare-fun x () Real)");
    assert_eq!(e.reason, Refusal::UnsupportedSort("Real".into()));
    let e = refused("(assert (and true)");
    assert!(matches!(e.reason, Refusal::Read(_)));
    let e = refused("(get-model)");
    assert_eq!((e.reason, e.offset), (Refusal::NoModel, Some(0)));
    let e = refused("(pop 1)");
    assert_eq!(e.reason, Refusal::PopUnderflow);
    assert!(e
        .to_string()
        .starts_with("refused (pop-underflow) at byte 0"));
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
fn a_passed_deadline_stops_before_the_first_theory_check() {
    // `x > 0` is decided by one theory check, with no learned clause to
    // trigger the periodic deadline check.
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
                 (! (let ((w (+ v 1))) (> w y)) :named fy)) (assert (f y)) (check-sat)"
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
    assert_eq!(e.output, ["sat"]);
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
    let solo = session(bytes - 1)
        .limits_after(bytes, false)
        .expect_err("over");
    assert!(!solo.0.contains("race"), "{}", solo.0);
    // A race the plan added is named, though the caller asked for none.
    let raced = session(bytes - 1)
        .limits_after(bytes, true)
        .expect_err("over");
    assert!(raced.0.contains("race"), "{}", raced.0);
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
        assert!(matches!(err.reason, Refusal::SolverCapacity(_)));
    }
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
    assert_eq!(e.output.len(), 1);
    let [answered, refused] = &seen[..] else {
        panic!("two checks: {seen:?}");
    };
    assert!(answered.answer.is_ok() && answered.work.is_some());
    assert_eq!(refused.answer, Err(e.reason));
    assert!(matches!(refused.answer, Err(Refusal::SolverCapacity(_))));
    assert_eq!(refused.work, None);
}

#[test]
fn the_work_fingerprint_covers_the_answer_and_not_the_counters() {
    let model = |values: Vec<i64>, branches_explored| CheckResult::Invalid {
        model: ModelCertificate { values },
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
                Err(Refusal::SolverCapacity(_)) => refused = mid,
                _ => fits = mid,
            }
        }
        fits
    };
    let (one, two) = (least(false), least(true));
    // The session's own copies are held once and each search's are not.
    assert!(one < two && two < 2 * one, "{one} and {two}");
    let Err(Refusal::SolverCapacity(e)) = run(two - 1, true) else {
        panic!("a race needs room for both searches' copies");
    };
    assert!(e.0.contains("each search of a race"), "{e:?}");
    let Err(Refusal::SolverCapacity(e)) = run(one - 1, false) else {
        panic!("one search needs room for its copy");
    };
    assert!(!e.0.contains("race"), "{e:?}");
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
    assert_eq!(out.expect_err("refused").output.len(), 1);
    assert!(seen[0].race.is_some());
    assert!(matches!(seen[1].answer, Err(Refusal::SolverCapacity(_))));
    assert_eq!(seen[1].race, None);
    // A session that does not race reports no race.
    let (out, seen) = run_seen(&mut SmtSession::default(), PIGEONS);
    assert_eq!(out.expect("runs"), ["unsat"]);
    assert_eq!(seen[0].race, None);
}

#[test]
fn a_checked_answer_is_reported_as_its_verdict_allows() {
    let decided = || {
        Ok(CheckResult::Invalid {
            model: ModelCertificate { values: vec![0] },
            stats: CheckStats::default(),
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
    assert!(matches!(res, Some(CheckResult::Invalid { .. })));
    // A rejected certificate is refused and keeps the result.
    let (answer, res) = settle(decided(), |_| Some(Err(rejected())));
    assert_eq!(answer, Err(Refusal::CertificateRejected(rejected())));
    assert!(res.is_some());
    // A limit is not checked; a solver error has no result.
    let limit = Ok(CheckResult::BudgetExceeded {
        stats: CheckStats::default(),
    });
    let (answer, res) = settle(limit, |_| panic!("a limit has no certificate"));
    assert_eq!(answer, Ok(SmtAnswer::Unknown));
    assert!(res.is_some());
    let (answer, res) = settle(Err(Refusal::SolverCapacity(rejected())), |_| {
        panic!("nothing to check")
    });
    assert_eq!(answer, Err(Refusal::SolverCapacity(rejected())));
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
    sess.definitions.iter().any(|f| mentions(f, k))
}

#[test]
fn a_deadline_during_lowering_keeps_the_definitions_of_shared_terms() {
    // Each macro doubles the one before it, so the second conjunct expands
    // past any deadline a test can wait for, after the `ite` is built.
    let mut script = String::from(
        "(declare-const x Int) (declare-const p Bool) (define-fun f0 ((z Int)) Int (+ z 1))",
    );
    for i in 1..=30 {
        script += &format!(
            " (define-fun f{i} ((z Int)) Int (+ (f{prev} z) (f{prev} (+ z {offset}))))",
            prev = i - 1,
            offset = 1u64 << i
        );
    }
    script += " (assert (and (= x (ite p 1 2)) (= x (f30 x))))";
    let soon = crate::SolveLimits {
        deadline: Some(std::time::Instant::now() + std::time::Duration::from_millis(20)),
        ..crate::SolveLimits::default()
    };
    let mut sess = SmtSession::new(SmtOptions::new(soon));
    let e = sess.run_script(&script).expect_err("stops");
    // A slow host may run out of expansion budget first; either refusal
    // comes after the `ite` is built.
    assert!(
        matches!(e.reason, Refusal::Deadline | Refusal::ExpansionCapacity),
        "{e:?}"
    );
    // The session refuses every later script once its deadline has passed,
    // so check the invariant directly: every shared term is defined.
    assert_eq!(sess.ite_ids.len(), 1);
    for &k in sess.ite_ids.values() {
        assert!(defined(&sess, k), "term {k}");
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
fn symbol_restoring_pop_invalidates_global_template_applications() {
    for simplify in [false, true] {
        let mut session = SmtSession::new(SmtOptions {
            simplify,
            ..SmtOptions::default()
        });
        session
            .run_script(
                "(push 1) (declare-const x Int)
             (set-option :global-declarations true)
             (define-fun f ((v Int)) Int (+ v x))
             (assert (= (f 1) 2)) (pop 1)",
            )
            .expect("scoped x and global f");
        assert!(session.template_values.is_empty());
        let failed = session.run_script("(assert (= (f 1) 2))").unwrap_err();
        assert_eq!(failed.reason, Refusal::Undeclared("x".into()));
        let out = session
            .run_script(
                "(declare-const x Int) (assert (= x 5))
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
        // The current admission check treats x as known everywhere because
        // it is a let binder somewhere in the body, even outside that let.
        session
            .run_script("(define-fun f ((v Int)) Int (+ (let ((x v)) x) x))")
            .expect("currently admitted");
        assert_eq!(
            session
                .run_script("(assert (= (f 1) 3))")
                .unwrap_err()
                .reason,
            Refusal::Undeclared("x".into())
        );
        assert!(session.template_values.is_empty());
        let out = session
            .run_script(
                "(declare-const x Int) (assert (= x 2))
             (assert (= (f 1) 3)) (check-sat)",
            )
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
fn cached_templates_do_not_bypass_recursion_or_body_sort_checks() {
    let mut session = SmtSession::default();
    session
        .run_script(
            "(define-fun f ((v Int)) Int (+ (let ((g v)) g) (g v)))
         (define-fun g ((v Int)) Int v) (assert (= (g 1) 1))",
        )
        .expect("the existing validator admits the hidden forward name");
    assert_eq!(session.template_values.len(), 1);
    assert_eq!(
        session
            .run_script("(assert (= (f 1) 2))")
            .unwrap_err()
            .reason,
        Refusal::RecursiveDefinition("g".into())
    );
    assert_eq!(session.template_values.len(), 1);
    session
        .run_script("(define-fun bad ((v Int)) Bool (+ v 1))")
        .unwrap();
    assert_eq!(
        session.run_script("(assert (bad 1))").unwrap_err().reason,
        Refusal::SortMismatch("define-fun body")
    );
    assert_eq!(session.template_values.len(), 1);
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
        Refusal::SortMismatch("define-fun argument"),
    );
    assert_eq!(session.terms.len(), terms);
    assert!(session.definitions.is_empty());
    assert!(session.template_values.is_empty());
}
