use super::super::{Refusal, SmtOptions, SmtSession};
use super::{Formula, Lowering, Reader};
use crate::test_cnf::XorShift;
use crate::verify_result;
use std::fmt::Write;

fn run(script: &str) -> Vec<String> {
    SmtSession::default()
        .run_script(script)
        .unwrap_or_else(|e| panic!("{script}: {e:?}"))
}

fn check(decls: &str, body: &str) -> String {
    let out = run(&format!("{decls} (assert {body}) (check-sat)"));
    out.last().cloned().unwrap_or_default()
}

#[test]
fn let_shadows_and_binds_in_parallel() {
    let x = "(declare-const x Int)";
    assert_eq!(check(x, "(let ((x 1)) (let ((x 2)) (= x 2)))"), "sat");
    assert_eq!(check(x, "(let ((x 1)) (let ((x 2)) (= x 1)))"), "unsat");
    // `y` binds the outer `x`, not the `x` bound beside it.
    assert_eq!(check(x, "(let ((x 1)) (let ((x 2) (y x)) (= y 1)))"), "sat");
    // The let-bound `x` is out of scope after its body.
    assert_eq!(check(x, "(and (let ((x 1)) (= x 1)) (= x 7))"), "sat");
}

#[test]
fn shared_let_dag_stays_linear() {
    let depth = 200;
    let mut body = format!("a{depth}");
    for i in (1..=depth).rev() {
        body = format!(
            "(let ((a{i} (and a{p} (or a{p} (> x {i}))))) {body})",
            p = i - 1
        );
    }
    let script = format!("(let ((a0 (> x 0))) {body})");
    assert_eq!(check("(declare-const x Int)", &script), "sat");
}

#[test]
fn boolean_constants_and_functions_respect_congruence() {
    let decls = "(declare-const x Int) (declare-const y Int) (declare-fun f (Int) Bool) \
                 (declare-const p Bool) (declare-const q Bool) (declare-fun g (Bool) Int)";
    assert_eq!(check(decls, "(and (= x y) (f x) (not (f y)))"), "unsat");
    assert_eq!(check(decls, "(and (f x) (not (f y)))"), "sat");
    assert_eq!(
        check(decls, "(and (= p q) (distinct (g p) (g q)))"),
        "unsat"
    );
    assert_eq!(
        check(decls, "(and (not p) (not q) (distinct (g p) (g q)))"),
        "unsat"
    );
    assert_eq!(
        check(decls, "(and p (not q) (distinct (g p) (g q)))"),
        "sat"
    );
    assert_eq!(check(decls, "(and (= p (> x 3)) p (< x 2))"), "unsat");
}

#[test]
fn integer_ite_is_a_guarded_term() {
    let decls = "(declare-const x Int) (declare-const z Int)";
    assert_eq!(
        check(decls, "(and (= z (ite (> x 0) x (- x))) (< z 0))"),
        "unsat"
    );
    assert_eq!(
        check(decls, "(and (= z (ite (> x 0) x (- x))) (= z 3))"),
        "sat"
    );
}

#[test]
fn uninterpreted_sorts_are_integers() {
    let decls =
        "(declare-sort U 0) (declare-fun a () U) (declare-fun b () U) (declare-fun h (U) Int)";
    assert_eq!(
        check(decls, "(and (= a b) (distinct (h a) (h b)))"),
        "unsat"
    );
    assert_eq!(check(decls, "(distinct (h a) (h b))"), "sat");
}

#[test]
fn define_fun_macros_see_globals_not_caller_lets() {
    let decls = "(declare-const c Int) (define-fun inc ((v Int)) Int (+ v 1)) \
                 (define-fun addc ((v Int)) Int (+ v c)) (define-fun pos () Bool (> c 0))";
    assert_eq!(check(decls, "(let ((v 10)) (= (inc 3) 4))"), "sat");
    assert_eq!(
        check(decls, "(and (= c 5) (let ((c 100)) (= (addc 1) 6)))"),
        "sat"
    );
    assert_eq!(
        check(decls, "(and (= c 5) (let ((c 100)) (= (addc 1) 101)))"),
        "unsat"
    );
    assert_eq!(check(decls, "(and pos (< c 0))"), "unsat");
}

#[test]
fn shared_template_expansion_uses_linear_frames() {
    let depth = 40;
    let mut script = String::from("(declare-const x Int) (define-fun f0 ((v Int)) Int v)");
    for i in 1..=depth {
        write!(
            script,
            " (define-fun f{i} ((v Int)) Int (- (f{prev} v) (f{prev} v)))",
            prev = i - 1,
        )
        .unwrap();
    }
    write!(script, " (assert (= (f{depth} x) 0)) (check-sat)").unwrap();
    let src = script.as_bytes();
    let mut reader = Reader::with_capacity(src.len());
    reader.read(src).expect("reads");
    let mut session = SmtSession::default();
    let mut lowering = Lowering::new(&reader, src, Default::default(), None, true);
    let initial_budget = lowering.budget;
    let mut out = Vec::new();
    session
        .run_commands(&reader, &mut lowering, &mut out, &mut |_| {})
        .expect("lowers and checks");
    assert_eq!(out, ["sat"]);
    assert_eq!(session.template_values.len(), depth + 1);
    let frames = initial_budget - lowering.budget;
    assert!(frames <= 12 * (depth as u64 + 1), "{frames} frames");
}

#[test]
fn macro_keys_use_argument_values_and_preserve_lexical_scope() {
    let mut session = SmtSession::default();
    let out = session
        .run_script(
            "(declare-const c Int) (declare-const v Int)
             (define-fun addc ((v Int)) Int (+ v c))
             (define-fun twice ((v Int)) Int (+ (addc v) (addc v)))
             (assert (= c 5)) (assert (= v 20))
             (assert (let ((c 100) (v 1)) (= (addc v) 6)))
             (assert (let ((c 200) (v 1)) (= (twice v) 12)))
             (assert (let ((c 300) (v 2)) (= (twice v) 14)))
             (assert (let ((c 400) (v 2)) (= (addc v) 7)))
             (check-sat)",
        )
        .expect("lowers and checks");
    assert_eq!(out, ["sat"]);
    assert_eq!(session.template_values.len(), 4);
    for (script, reason) in [
        (
            "(assert (= (addc 1 2) 6))",
            Refusal::Arity("define-fun application".into()),
        ),
        (
            "(assert (= (addc true) 6))",
            Refusal::SortMismatch("define-fun argument"),
        ),
    ] {
        assert_eq!(session.run_script(script).unwrap_err().reason, reason);
        assert_eq!(session.template_values.len(), 4);
    }
}

#[test]
fn a_compound_boolean_macro_shares_one_proxy_for_both_polarities() {
    let mut session = SmtSession::default();
    let out = session
        .run_script(
            "(declare-const x Int)
             (define-fun in_range ((v Int)) Bool (and (<= 1 v) (<= v 2)))
             (assert (in_range x)) (check-sat)",
        )
        .expect("first application has a checked proxy definition");
    assert_eq!(out, ["sat"]);
    assert_eq!(session.template_values.len(), 1);
    assert_eq!(session.definitions.len(), 1);
    assert_eq!(session.terms.len(), 3);
    let out = session
        .run_script(
            "(assert (in_range (+ 0 x))) (check-sat)
             (assert (not (in_range x))) (check-sat)",
        )
        .expect("shared proxy has a checked definition");
    assert_eq!(out, ["sat", "unsat"]);
    assert_eq!(session.template_values.len(), 1);
    assert_eq!(session.definitions.len(), 1);
    assert_eq!(session.terms.len(), 3);
    let [first, positive, Formula::Not { inner }] = session.assertions.as_slice() else {
        panic!("expected the cached result asserted in both polarities");
    };
    assert!(matches!(first, Formula::Atom { .. }));
    assert_eq!(first, positive);
    assert_eq!(inner.as_ref(), positive);
}

#[test]
fn a_constant_false_template_keeps_its_plan_class() {
    for body in ["false", "(and v false)"] {
        let script = format!(
            "(declare-const p Bool) (declare-const q Bool)
             (define-fun r ((v Bool)) Bool {body})
             (define-fun nested ((v Bool)) Bool (r v))
             (push 1) (assert (r q)) (check-sat) (pop 1)
             (push 1) (assert (r q)) (check-sat) (pop 1)
             (push 1)
             (assert (or q (r p))) (check-sat)
             (assert (r p)) (check-sat) (pop 1)
             (push 1) (assert (and q (and p (nested p)))) (check-sat) (pop 1)
             (push 1) (assert (not (nested p))) (check-sat) (pop 1)
             (assert (nested p)) (check-sat)",
        );
        for simplify in [false, true] {
            let mut session = SmtSession::new(SmtOptions {
                simplify,
                ..SmtOptions::default()
            });
            let mut classes = Vec::new();
            let out = session
                .run_script_with(&script, &mut |check| {
                    classes.push(check.plan.class);
                    verify_result(check.vc, check.result.unwrap()).expect("certificate verifies");
                })
                .expect("checks inline false conjuncts");
            assert_eq!(
                out,
                ["unsat", "unsat", "sat", "unsat", "unsat", "sat", "unsat"],
            );
            assert_eq!(
                classes,
                [
                    "constant-false-conjunct",
                    "constant-false-conjunct",
                    "general",
                    "constant-false-conjunct",
                    "constant-false-conjunct",
                    "general",
                    "constant-false-conjunct",
                ],
            );
            assert_eq!(session.template_values.len(), if simplify { 3 } else { 0 });
            assert!(session.definitions.is_empty());
        }
    }
}

#[test]
fn shared_boolean_template_definitions_stay_linear() {
    for depth in [50, 100, 200, 400] {
        let mut script = String::from(
            "(declare-const x Int) (define-fun f0 ((v Int)) Bool (or (< v 0) (> v 1)))",
        );
        for i in 1..=depth {
            write!(
                script,
                " (define-fun f{i} ((v Int)) Bool (and (f{prev} v) (f{prev} v)))",
                prev = i - 1,
            )
            .unwrap();
        }
        // The explicit false takes the direct refutation route after lowering.
        write!(script, " (assert (f{depth} x)) (assert false) (check-sat)").unwrap();
        let mut session = SmtSession::default();
        let mut nodes = None;
        let out = session
            .run_script_with(&script, &mut |check| {
                nodes = Some(super::super::tests::size(check.vc).nodes);
            })
            .expect("the Boolean chain lowers");
        assert_eq!(out, ["unsat"]);
        assert_eq!(session.template_values.len(), depth + 1);
        let nodes = nodes.expect("one check");
        assert!(
            nodes <= 16 * (depth + 1) + 3,
            "{depth} levels, {nodes} nodes"
        );
    }
}

#[test]
fn a_redefined_scoped_template_gets_a_distinct_key() {
    let mut session = SmtSession::default();
    let out = session
        .run_script(
            "(push 1) (define-fun f ((v Int)) Int (+ v 1))
             (assert (= (f 2) 3)) (check-sat)",
        )
        .expect("checks first definition");
    assert_eq!(out, ["sat"]);
    let first = session.template_values.keys().next().unwrap().0;
    session.run_script("(pop 1)").expect("pops template");
    assert!(session.template_values.is_empty());
    let out = session
        .run_script("(define-fun f ((v Int)) Int (+ v 2)) (assert (= (f 2) 4)) (check-sat)")
        .expect("checks new definition");
    assert_eq!(out, ["sat"]);
    assert_ne!(session.template_values.keys().next().unwrap().0, first);
}

#[test]
fn raw_compound_boolean_arguments_receive_distinct_proxies() {
    let mut session = SmtSession::default();
    let out = session
        .run_script(
            "(declare-const x Int)
             (define-fun pass ((v Bool)) Bool v)
             (assert (pass (and (<= 1 x) (<= x 2))))
             (assert (not (pass (and (<= 1 x) (<= x 2))))) (check-sat)",
        )
        .expect("both proxy definitions verify");
    assert_eq!(out, ["unsat"]);
    // Each raw argument is shared separately before it is used as a key.
    // These applications therefore never share a cache entry.
    assert_eq!(session.template_values.len(), 2);
    assert_eq!(session.definitions.len(), 2);
}

#[test]
fn random_narrow_templates_agree_with_the_as_written_reference() {
    let mut rng = XorShift(0x6a09_e667_f3bc_c908);
    for _ in 0..40 {
        let offset = rng.below(5);
        let gap = 1 + rng.below(4);
        let limit = rng.below(10);
        let negation = rng.below(2) == 0;
        let constraint = format!("(outside {gap} flag)");
        let constraint = if negation {
            format!("(not {constraint})")
        } else {
            constraint
        };
        let script = format!(
            "(declare-const x Int)
             (define-fun shifted ((v Int)) Int (+ v x {offset}))
             (define-fun outside ((v Int) (enabled Bool)) Bool
               (or (and enabled (< (shifted v) 2)) (> (shifted v) {limit})))
             (assert (and (<= 0 x) (<= x 4)))
             (push 1)
             (assert (let ((flag (and (<= x 3) (>= x 1))))
               (and (or (outside {gap} flag) (= x 0)) {constraint})))
             (check-sat) (pop 1) (check-sat)",
        );
        let solve = |simplify| {
            let mut session = SmtSession::new(SmtOptions {
                simplify,
                ..SmtOptions::default()
            });
            let mut checked = 0;
            let out = session
                .run_script_with(&script, &mut |check| {
                    let result = check.result.expect("a result");
                    verify_result(check.vc, result).expect("certificate verifies");
                    checked += 1;
                })
                .unwrap_or_else(|e| panic!("{script}: {e:?}"));
            assert_eq!(checked, 2);
            if simplify {
                assert_eq!(session.template_values.len(), 2);
                // One proxy for the let-bound argument and one for the
                // compound Boolean template result shared by both calls.
                assert_eq!(session.definitions.len(), 2);
            } else {
                assert!(session.template_values.is_empty());
                assert_eq!(session.definitions.len(), 1);
            }
            out
        };
        assert_eq!(solve(true), solve(false), "{script}");
    }
}

#[test]
fn nary_distinct_and_chained_comparisons() {
    let decls = "(declare-const x Int) (declare-const p Bool) (declare-const q Bool) (declare-const r Bool)";
    assert_eq!(check(decls, "(distinct p q r)"), "unsat");
    assert_eq!(check(decls, "(and (< 1 x 3) (= x 2))"), "sat");
    assert_eq!(check(decls, "(and (< 1 x 3) (distinct x 2))"), "unsat");
    assert_eq!(check(decls, "(distinct x 1 2 x)"), "unsat");
}

#[test]
fn comparison_arity_names_the_operator_after_evaluating_arguments() {
    for op in ["<", "<=", ">", ">="] {
        for (arg, reason) in [
            ("v", Refusal::Arity(op.into())),
            ("(+ true)", Refusal::SortMismatch("integer argument")),
        ] {
            let comparison = format!("({op} {arg})");
            for script in [
                format!("(declare-const v Int) (assert {comparison})"),
                format!("(define-fun cmp ((v Int)) Bool {comparison}) (assert (cmp 0))",),
            ] {
                let err = SmtSession::default().run_script(&script).unwrap_err();
                assert_eq!(err.reason, reason, "{script}");
            }
        }
    }
}

#[test]
fn deep_let_chains_lower_without_recursion() {
    let depth = 50_000;
    let mut s = String::from("(declare-const x Int) (assert ");
    for i in 0..depth {
        s.push_str(&format!(
            "(let ((v{i} {})) ",
            if i == 0 {
                "1".to_string()
            } else {
                format!("v{}", i - 1)
            }
        ));
    }
    s.push_str(&format!("(= v{} 1)", depth - 1));
    s.push_str(&")".repeat(depth));
    s.push_str(") (check-sat)");
    let out = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || SmtSession::default().run_script(&s).expect("deep let"))
        .expect("thread")
        .join()
        .expect("no stack overflow");
    assert_eq!(out, ["sat"]);
}

#[test]
fn integer_arithmetic_beyond_64_bits_is_refused_not_wrapped() {
    let max = i64::MAX;
    let x = "(declare-const x Int)";
    for body in [
        // 2^62 * 4 wraps to 0 in unchecked arithmetic.
        "(and (= x (* 4611686018427387904 4)) (= x 0))".to_string(),
        format!("(= x (+ {max} 1))"),
        format!("(= x (- (- {max}) 2))"),
        format!("(= x (* (+ x 2) {max}))"),
        format!("(< (+ x (- 0 {max} 1)) 0)"),
        format!("(< (* (- 0 {max} 1) x) 0)"),
    ] {
        let e = SmtSession::default()
            .run_script(&format!("{x} (assert {body}) (check-sat)"))
            .expect_err(&body);
        assert_eq!(e.reason, Refusal::Overflow, "{body}");
    }
    // A doubling let chain reaches a coefficient of 2^63 at its last step.
    let mut body = "(= v63 0)".to_string();
    for i in (1..64).rev() {
        body = format!("(let ((v{i} (+ v{p} v{p}))) {body})", p = i - 1);
    }
    let e = SmtSession::default()
        .run_script(&format!("{x} (assert (let ((v0 (+ x 1))) {body}))"))
        .expect_err("doubling chain");
    assert_eq!(e.reason, Refusal::Overflow);
}

#[test]
fn dense_wide_literals_extend_one_radix_chain() {
    use num_bigint::BigInt;

    let mut session = SmtSession::default();
    session.run_script("(declare-const x Int)").unwrap();
    let mut previous_digits = 0;
    for bits in [512usize, 1_024, 2_048] {
        let dense = (BigInt::from(1u8) << bits) - 1u8;
        let digits = bits / u32::BITS as usize;
        let terms = session.terms.len();
        let definitions = session.definitions.len();
        let script = format!("(assert (= x {dense}))");
        session.run_script(&script).expect("lowers a dense literal");
        // One term per newly needed radix digit and one for the literal.
        let added = digits - previous_digits + 1;
        assert_eq!(session.terms.len() - terms, added, "{bits} bits");
        assert_eq!(
            session.definitions.len() - definitions,
            added,
            "{bits} bits"
        );

        let counts = (session.terms.len(), session.definitions.len());
        session.run_script(&script).expect("reuses the literal");
        assert_eq!((session.terms.len(), session.definitions.len()), counts);
        previous_digits = digits;
    }
}

#[test]
fn equivalent_wide_constants_share_application_arguments_and_fold() {
    use crate::contract::MAX_BOUND_ABS;

    let wide = super::super::tests::WIDE_TEST_VALUE;
    for (value, equality_first) in [
        (wide, false),
        (MAX_BOUND_ABS as u128 + 1, false),
        (MAX_BOUND_ABS as u128 + 1, true),
    ] {
        check_wide_constant_sharing(value, equality_first);
    }
}

fn check_wide_constant_sharing(wide: u128, equality_first: bool) {
    let equality = format!("(assert (= x {wide}))");
    let applications = format!("(assert (= (f {wide}) (f (+ {} 1))))", wide - 1);
    let (first, second) = if equality_first {
        (equality, applications)
    } else {
        (applications, equality)
    };
    let script = format!(
        "(declare-const x Int) (declare-fun f (Int) Int)
         {first} {second}
         (assert (<= x {wide}))
         (assert (distinct {wide} (+ {} 1))) (check-sat)",
        wide - 1,
    );
    let mut session = SmtSession::default();
    let out = session
        .run_script_with(&script, &mut |check| {
            assert_eq!(check.plan.class, "constant-false-conjunct");
            let apps: Vec<_> = check
                .vc
                .terms
                .iter()
                .filter_map(|term| match term {
                    crate::TermDef::App { func, args, .. } if func == "f" => Some(args),
                    _ => None,
                })
                .collect();
            assert_eq!(apps.len(), 1, "equal values use one application term");
            let arg = apps[0][0];
            assert!(check.vc.assumptions.iter().any(|formula| matches!(
                formula,
                Formula::Atom { atom: crate::Atom::Eq { lhs, rhs } }
                    if [*lhs, *rhs].contains(&arg) && [*lhs, *rhs].contains(&1)
            )));
            assert!(check.vc.assumptions.iter().any(|formula| matches!(
                formula,
                Formula::Atom { atom: crate::Atom::DiffLe { lhs: 1, rhs, bound: 0 } }
                    if *rhs == arg
            )));
            verify_result(check.vc, check.result.unwrap()).expect("certificate verifies");
        })
        .expect("wide constants lower");
    assert_eq!(out, ["unsat"]);
}

#[test]
fn arithmetic_from_small_operands_interns_a_large_function_argument() {
    let half = crate::contract::MAX_BOUND_ABS / 2 + 1;
    for expr in [
        format!("(+ {half} {half})"),
        format!("(- {half} (- {half}))"),
        format!("(* {half} 2)"),
    ] {
        let mut session = SmtSession::default();
        session
            .run_script(&format!(
                "(declare-fun f (Int) Int) (assert (= (f {expr}) (f {expr})))",
            ))
            .expect("large arithmetic arguments lower");
        assert!(session.is_wide());
        assert_eq!(session.app_ids.len(), 1, "{expr}");
    }
}

#[test]
fn a_cached_large_operand_remains_possible_without_activating_the_wide_route() {
    let half = crate::contract::MAX_BOUND_ABS / 2 + 1;
    for (script, fails) in [
        (
            "(push 1) (assert (let ((unused (large 0))) true)) (pop 1)",
            false,
        ),
        ("(assert (let ((unused (large 0))) (missing 0)))", true),
    ] {
        let mut session = SmtSession::default();
        session
            .run_script(&format!(
                "(declare-fun f (Int) Int) (define-fun large ((v Int)) Int (+ {half} {half}))",
            ))
            .expect("defines a template without evaluating it");
        assert!(!session.needs_wide_operands());
        assert_eq!(session.run_script(script).is_err(), fails);
        assert_eq!(session.template_values.len(), 1);
        assert!(session.needs_wide_operands());
        assert!(!session.is_wide());
        assert!(session.definitions.is_empty());

        session
            .run_script("(assert (= (f (large 0)) (f (large 0))))")
            .expect("uses the cached constant as a function argument");
        assert_eq!(session.template_values.len(), 1);
        assert_eq!(session.app_ids.len(), 1);
        assert!(session.is_wide());
    }
}

#[test]
fn comparison_carries_only_out_of_range_bounds_and_coefficients() {
    use crate::contract::{MAX_BOUND_ABS, MAX_COEFF_SUM};

    for (assertion, carried) in [
        (format!("(<= x {MAX_BOUND_ABS})"), false),
        (format!("(>= x (- {MAX_BOUND_ABS}))"), false),
        (format!("(> x {MAX_BOUND_ABS})"), true),
        (format!("(< x (- {MAX_BOUND_ABS}))"), true),
        (format!("(<= (+ (* {} x) y) 0)", MAX_COEFF_SUM - 1), false),
        (format!("(<= (+ (* {MAX_COEFF_SUM} x) y) 0)"), true),
    ] {
        let mut session = SmtSession::default();
        let out = session
            .run_script_with(
                &format!(
                    "(declare-const x Int) (declare-const y Int)
                     (assert {assertion}) (assert false) (check-sat)",
                ),
                &mut |check| {
                    check.vc.validated_size().expect("atom obeys the contract");
                },
            )
            .unwrap_or_else(|err| panic!("{assertion}: {err:?}"));
        assert_eq!(out, ["unsat"]);
        assert_eq!(!session.definitions.is_empty(), carried, "{assertion}");
    }
}

#[test]
fn a_carried_bound_keeps_only_its_used_constant_and_reuses_it() {
    let limit = crate::contract::MAX_BOUND_ABS;
    for comparison in [format!("(> x {limit})"), format!("(< x (- {limit}))")] {
        let mut session = SmtSession::default();
        session
            .run_script("(declare-const x Int)")
            .expect("declares the symbolic operand");
        let before = (session.terms.len(), session.definitions.len());
        let script = format!("(assert {comparison})");
        session
            .run_script(&script)
            .expect("carries the strict bound");
        let carried = (session.terms.len(), session.definitions.len());
        // One unit, one radix power and the constant used by the inequality.
        assert_eq!(carried, (before.0 + 3, before.1 + 3), "{comparison}");
        session
            .run_script("(push 1)")
            .expect("opens a repeated assertion scope");
        session
            .run_script(&script)
            .expect("reuses the carried bound");
        session.run_script("(pop 1)").expect("closes the scope");
        session.run_script(&script).expect("reuses after pop");
        assert_eq!((session.terms.len(), session.definitions.len()), carried);
    }
}

#[test]
fn a_strict_comparison_at_the_half_bound_threshold_carries() {
    let half = crate::contract::MAX_BOUND_ABS / 2;
    let quarter = half / 2;
    for (operand, carries) in [
        ((half - 1).to_string(), false),
        (format!("(+ {quarter} {quarter})"), true),
        (format!("(- {quarter} (- {quarter}))"), true),
        (format!("(* {quarter} 2)"), true),
    ] {
        let mut session = SmtSession::default();
        session
            .run_script(&format!(
                "(declare-const x Int) (declare-const y Int)
                 (define-fun offset () Int {operand})",
            ))
            .expect("defines the comparison offset");
        assert_eq!(session.needs_wide_operands(), carries, "{operand}");
        assert!(!session.is_wide(), "an offset alone creates no radix terms");

        let out = session
            .run_script_with(
                "(assert (= x 0)) (assert (= y 0))
                 (assert (< (+ x offset) (- y offset))) (check-sat)",
                &mut |check| {
                    check
                        .vc
                        .validated_size()
                        .expect("comparison obeys the contract");
                    verify_result(check.vc, check.result.unwrap()).expect("refutation verifies");
                },
            )
            .expect("checks comparison");
        assert_eq!(out, ["unsat"], "{operand}");
        assert_eq!(session.is_wide(), carries, "{operand}");
        assert_eq!(!session.definitions.is_empty(), carries, "{operand}");
    }
}

#[test]
fn a_coefficient_sum_of_two_to_the_sixty_four_is_carried() {
    let coefficient = 1u64 << 61;
    let mut script = String::new();
    for i in 0..8 {
        write!(script, "(declare-const x{i} Int) ").unwrap();
    }
    script.push_str("(assert (<= (+");
    for i in 0..8 {
        write!(script, " (* {coefficient} x{i})").unwrap();
    }
    script.push_str(") 0)) (assert false) (check-sat)");

    let mut session = SmtSession::default();
    let out = session
        .run_script_with(&script, &mut |check| {
            check
                .vc
                .validated_size()
                .expect("carried row obeys the contract");
        })
        .expect("coefficient sum carries without wrapping");
    assert_eq!(out, ["unsat"]);
    assert!(session.is_wide());
    assert!(!session.definitions.is_empty());
}

#[test]
fn disabling_simplification_keeps_wide_templates_as_written() {
    let mut session = SmtSession::new(SmtOptions {
        simplify: false,
        ..SmtOptions::default()
    });
    let wide = super::super::tests::WIDE_TEST_VALUE;
    let out = session
        .run_script(&format!(
            "(define-fun same ((v Int)) Int v)
             (assert (= (same {wide}) (same {wide}))) (assert false) (check-sat)",
        ))
        .expect("wide encoding works with simplification disabled");
    assert_eq!(out, ["unsat"]);
    assert!(session.template_values.is_empty());
    assert!(!session.definitions.is_empty());
}

#[test]
fn undeclared_symbols_and_unlowered_operators_are_refused() {
    let refused = |s: &str| SmtSession::default().run_script(s).expect_err(s).reason;
    let x = "(declare-const x Int)";
    // `-5` is a symbol in SMT-LIB, not a numeral.
    assert_eq!(
        refused("(assert (> -5 0)) (check-sat)"),
        Refusal::Undeclared("-5".into())
    );
    assert_eq!(
        refused(&format!(
            "{x} (assert (distinct (h x) (h x x))) (check-sat)"
        )),
        Refusal::Undeclared("h".into())
    );
    for op in ["mod", "div"] {
        assert_eq!(
            refused(&format!("{x} (assert (= ({op} x 2) 5)) (check-sat)")),
            Refusal::UnsupportedOperator(op.into())
        );
    }
    assert_eq!(
        refused(&format!("{x} (assert (= (abs x) (- 1))) (check-sat)")),
        Refusal::UnsupportedOperator("abs".into())
    );
}

#[test]
fn nested_and_or_chains_flatten_without_proxies() {
    // Deeper than the proxy threshold, within the solver's formula capacity.
    let depth = 1_500;
    let x = "(declare-const x Int)";
    let chain = |op: &str, last: &str| {
        let mut body = "(> x 0)".to_string();
        for i in 0..depth {
            body = format!("({op} {body} (distinct x {i}))");
        }
        format!("{x} (assert ({op} {body} {last})) (check-sat)")
    };
    let mut sess = SmtSession::default();
    assert_eq!(
        sess.run_script(&chain("and", "(< x 2)"))
            .expect("and chain"),
        ["unsat"]
    );
    // A flattened chain needs no proxy terms: only term 0 and `x`.
    assert_eq!(sess.terms.len(), 2);
    assert_eq!(
        SmtSession::default()
            .run_script(&chain("or", "(= x 5)"))
            .expect("or chain"),
        ["sat"]
    );
}

#[test]
fn wide_distinct_is_refused_before_building_its_pairs() {
    // 5794 arguments need 16,782,321 pairs, past the node limit of 2^24;
    // 5793 would need 16,776,528.
    let args: Vec<String> = (0..5794).map(|i| format!("x{i}")).collect();
    let decls: String = args
        .iter()
        .map(|a| format!("(declare-const {a} Int) "))
        .collect();
    let e = SmtSession::default()
        .run_script(&format!("{decls}(assert (distinct {}))", args.join(" ")))
        .expect_err("too wide");
    assert_eq!(e.reason, Refusal::NodeCapacity("distinct"));
    assert_eq!(
        check(&decls, &format!("(distinct {})", args[..12].join(" "))),
        "sat"
    );
}

#[test]
fn cached_boolean_literals_keep_their_depth_and_shared_argument() {
    let mut session = SmtSession::default();
    let out = session
        .run_script(
            "(declare-const p Bool) (declare-const q Bool)
         (define-fun flip ((v Bool)) Bool (not v))
         (assert (let ((b (or p q))) (or (flip b) (flip b))))
         (check-sat)",
        )
        .expect("shared Boolean argument and negative literal result");
    assert_eq!(out, ["sat"]);
    assert_eq!(session.template_values.len(), 1);
    let (value, depth) = session.template_values.values().next().unwrap();
    assert!(matches!(value, super::Value::B(crate::Formula::Not { .. })));
    assert_eq!(*depth, 2);
}
