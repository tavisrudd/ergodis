use super::*;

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
        SmtSession::new(tight).run_script(script).expect("runs"),
        ["unknown"]
    );
    // No room for the formulas: refused before the search.
    let none = crate::SolveLimits {
        max_learned_bytes: 1,
        ..crate::SolveLimits::governed(None)
    };
    let e = SmtSession::new(none)
        .run_script(script)
        .expect_err("over budget");
    assert!(
        matches!(&e.reason, Refusal::SolverCapacity(m) if m.0.contains("memory budget")),
        "{e:?}"
    );
    let governed = crate::SolveLimits::governed(None);
    assert_eq!(
        SmtSession::new(governed).run_script(script).expect("runs"),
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
        check_vc_cdcl(&vc, expired).expect("runs"),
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
    let refused = |s: &str| SmtSession::default().run_script(s).expect_err(s).reason;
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
    let e = SmtSession::default().run_script(&s).expect_err("bounded");
    assert_eq!(e.reason, Refusal::ExpansionCapacity);
}

#[test]
fn a_passed_deadline_stops_reading_and_lowering() {
    let past = crate::SolveLimits {
        deadline: Some(std::time::Instant::now()),
        ..crate::SolveLimits::default()
    };
    let e = SmtSession::new(past)
        .run_script("(declare-const x Int) (assert (> x 0))")
        .expect_err("deadline");
    assert_eq!(e.reason, Refusal::Deadline);
}

#[test]
fn certificate_checking_is_timed_apart_and_can_be_skipped() {
    let script = "(declare-const a Int) (declare-const b Int) (declare-const c Int) \
                  (assert (distinct a b c)) (assert (and (<= 0 a 1) (<= 0 b 1) (<= 0 c 1))) \
                  (check-sat)";
    let mut checked = SmtSession::default();
    checked.set_timing(true);
    assert_eq!(checked.run_script(script).expect("runs"), ["unsat"]);
    let t = checked.times();
    assert!(t.solve_ns > 0 && t.check_ns > 0, "{t:?}");
    let mut unchecked = SmtSession::default();
    unchecked.set_timing(true);
    unchecked.set_checking(false);
    assert_eq!(unchecked.run_script(script).expect("runs"), ["unsat"]);
    assert_eq!(unchecked.times().check_ns, 0);
}

#[test]
fn a_default_session_does_not_read_the_clock() {
    // Browser WebAssembly has no clock, so timing stays off unless asked for.
    let mut session = SmtSession::default();
    assert_eq!(
        session
            .run_script("(declare-const x Int) (assert (> x 0)) (check-sat)")
            .expect("runs"),
        ["sat"]
    );
    assert_eq!(session.times(), SmtTimes::default());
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
    let bytes = formula_bytes(size, 3);
    let session = |budget| {
        SmtSession::new(crate::SolveLimits {
            max_learned_bytes: budget,
            ..crate::SolveLimits::default()
        })
    };
    let exact = session(bytes).limits_after(bytes).expect("fits");
    assert_eq!(exact.max_learned_bytes, 0);
    assert_eq!(
        session(bytes + 7)
            .limits_after(bytes)
            .expect("fits")
            .max_learned_bytes,
        7
    );
    assert!(session(bytes - 1).limits_after(bytes).is_err());
}

#[test]
fn coefficient_sums_up_to_the_limit_are_solved() {
    // 2^61 + 2^61 = 2^62 is at the limit; one more is past it.
    let script = |c: &str| {
        format!(
            "(declare-const x Int) (declare-const y Int) \
             (assert (<= (+ (* 2305843009213693952 x) (* {c} y)) 0)) \
             (assert (>= x 1)) (check-sat)"
        )
    };
    assert_eq!(
        SmtSession::default()
            .run_script(&script("2305843009213693952"))
            .expect("decided"),
        ["sat"]
    );
    let e = SmtSession::default()
        .run_script(&script("2305843009213693953"))
        .expect_err("past the limit");
    assert!(matches!(e.reason, Refusal::SolverCapacity(_)), "{e:?}");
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
