use super::super::tests::{arity, mismatch};
use super::super::Commands;
use super::super::{Refusal, SmtOptions, SmtSession};
use super::{pairs, Carry, Formula, LinearExpr, Lowering, Reader, Templates, NONE};
use crate::contract::{MAX_BOUND_ABS, MAX_COEFF_SUM};
use crate::test_cnf::XorShift;
use crate::{verify_result, SolveLimits};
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

/// For each operator and each place a sort is required, terms that fit and
/// terms that do not.
#[test]
fn every_argument_is_checked_against_its_sort() {
    let decls = "(declare-sort S 0) (declare-sort T 0) (declare-const i Int) \
                 (declare-const b Bool) (declare-const s S) (declare-const t T) \
                 (declare-fun f (Int) Int) (declare-fun g (S Bool) T) (declare-fun p (S) Bool) \
                 (define-fun m ((v S) (w Int)) S (ite (= w 0) v s)) (define-fun d () S s)";
    let accepted = [
        "(not b)",
        "(and b (p s) true)",
        "(or b (p s))",
        "(=> b b b)",
        "(= i 1 (f i))",
        "(= b (p s) true)",
        "(= s d (m s 1))",
        "(distinct t (g s b))",
        "(distinct s d (m s 1))",
        "(distinct b true)",
        "(< i 1 2)",
        "(<= i 1)",
        "(> i 1)",
        "(>= i 1)",
        "(= (+ i 1) (- i) (- i 1) (* 2 i))",
        "(= (ite b i 1) 1)",
        "(= (ite b s d) s)",
        "(ite b b (p s))",
        "(= (g (ite b s d) (p s)) t)",
        "(let ((x s) (y i)) (= (m x y) x))",
        "(p (let ((i s)) i))",
        "(p (! s :named n))",
    ];
    let refused = [
        ("(not i)", "i", "Bool", "Int"),
        ("(not s)", "s", "Bool", "S"),
        ("(and b i)", "i", "Bool", "Int"),
        ("(or s b)", "s", "Bool", "S"),
        ("(=> b t b)", "t", "Bool", "T"),
        ("(= i 1 s)", "s", "Int", "S"),
        ("(= s 3)", "3", "S", "Int"),
        ("(= s s t)", "t", "S", "T"),
        ("(= b 1)", "1", "Bool", "Int"),
        ("(distinct s d t)", "t)", "S", "T"),
        ("(distinct i b)", "b", "Int", "Bool"),
        ("(< i s)", "s", "Int", "S"),
        ("(<= s i)", "s", "Int", "S"),
        ("(> i 2 t)", "t", "Int", "T"),
        ("(>= b i)", "b", "Int", "Bool"),
        ("(= (+ i s) 1)", "s", "Int", "S"),
        ("(= (- s) 1)", "s", "Int", "S"),
        ("(= (- i b) 1)", "b", "Int", "Bool"),
        ("(= (* 2 s) 1)", "s", "Int", "S"),
        ("(ite i b b)", "i b", "Bool", "Int"),
        ("(= (ite b s t) s)", "t)", "S", "T"),
        ("(= (ite b i s) i)", "s", "Int", "S"),
        ("(ite b b 1)", "1", "Bool", "Int"),
        ("(= (ite b s s) i)", "i)", "S", "Int"),
        ("(= (f b) 1)", "b", "Int", "Bool"),
        ("(= (f s) 1)", "s", "Int", "S"),
        ("(= (g t b) t)", "t b", "S", "T"),
        ("(= (g s i) t)", "i)", "Bool", "Int"),
        ("(= (g s b) s)", "s)", "T", "S"),
        ("(p i)", "i", "S", "Int"),
        ("(= (m i i) s)", "i i", "S", "Int"),
        ("(= (m s s) s)", "s) s", "Int", "S"),
        ("(= (m s 1) t)", "t)", "S", "T"),
        ("(= d i)", "i", "S", "Int"),
        ("(let ((x s)) (= x 1))", "1", "S", "Int"),
        ("(let ((x 1)) (p x))", "x))", "S", "Int"),
        ("(p (! 1 :named n))", "(! 1", "S", "Int"),
        ("i", "i", "Bool", "Int"),
        ("(f 1)", "(f 1)", "Bool", "Int"),
        ("(let ((x b)) s)", "(let", "Bool", "S"),
    ];
    for simplify in [true, false] {
        let run = |body: &str| {
            let mut session = SmtSession::new(SmtOptions {
                simplify,
                ..SmtOptions::default()
            });
            // The second assertion meets whatever the first left to reuse.
            session.run_script(&format!(
                "{decls} (assert (= (m s 1) (m s 1))) (assert {body}) (check-sat)"
            ))
        };
        for body in accepted {
            run(body).unwrap_or_else(|e| panic!("{body}: {e}"));
        }
        for (body, at, expected, found) in refused {
            let e = run(body).expect_err(body);
            let Refusal::SortMismatch(m) = e.reason else {
                panic!("{body}: {:?}", e.reason);
            };
            assert_eq!((&*m.expected, &*m.found), (expected, found), "{body}");
            let start = decls.len() + " (assert (= (m s 1) (m s 1))) (assert ".len();
            let within = e.offset.map(|o| o as usize - start);
            assert_eq!(within, body.rfind(at), "{body}");
        }
    }
}

#[test]
fn a_let_name_cannot_be_applied_as_the_function_it_hides() {
    let script = |body| {
        format!("(declare-fun f (Int) Int) (define-fun g ((v Int)) Int (f v)) (assert {body})")
    };
    for hidden in ["(let ((f 3)) (= (f 1) 3))", "(let ((g 3)) (= (g 1) 3))"] {
        let e = SmtSession::default()
            .run_script(&script(hidden))
            .unwrap_err();
        assert!(matches!(e.reason, Refusal::Undeclared(_)), "{hidden}");
    }
    // A template's body sees its own function, not the caller's binding.
    run(&script("(let ((f 3)) (= (g 1) f))"));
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
    let carry = Carry::new(Templates::default());
    let mut lowering = Lowering::new(&reader, src, carry, None, true);
    lowering.allow(reader.node_count());
    let initial_budget = lowering.budget;
    let mut out = Vec::new();
    let mut print = |line: &str| {
        out.push(line.to_owned());
        true
    };
    let commands = Commands {
        from: reader.first(),
        stop: NONE,
        shares: false,
        late: false,
    };
    session
        .run_commands(&reader, &mut lowering, commands, &mut print, &mut |_| {})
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
        ("(assert (= (addc 1 2) 6))", arity("addc", 1, Some(1), 2)),
        (
            "(assert (= (addc true) 6))",
            mismatch("argument", "Int", "Bool", Some(("addc", None))),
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
            ("v", arity(op, 2, None, 1)),
            (
                "(- true)",
                mismatch("argument", "Int", "Bool", Some(("-", None))),
            ),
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
fn one_argument_of_a_connective_sum_or_product_is_the_result() {
    let decls = "(declare-const b Bool) (declare-const x Int)";
    for same in [
        "(= (and b) b)",
        "(= (or b) b)",
        "(= (+ x) x)",
        "(= (* x) x)",
        "(= (and (or (and b))) b)",
    ] {
        assert_eq!(check(decls, &format!("(not {same})")), "unsat", "{same}");
        assert_eq!(check(decls, same), "sat", "{same}");
    }
    for (term, expected, found) in [
        ("(and x)", "Bool", "Int"),
        ("(or x)", "Bool", "Int"),
        ("(= (+ b) 1)", "Int", "Bool"),
        ("(= (* b) 1)", "Int", "Bool"),
    ] {
        let e = SmtSession::default()
            .run_script(&format!("{decls} (assert {term})"))
            .unwrap_err();
        let Refusal::SortMismatch(m) = e.reason else {
            panic!("{term}: {:?}", e.reason);
        };
        assert_eq!((&*m.expected, &*m.found), (expected, found), "{term}");
    }
}

/// Each operator with too few, enough and too many arguments, asserted and in
/// the body of an unused definition.
#[test]
fn every_operator_counts_its_arguments() {
    let decls = "(declare-const b Bool) (declare-const x Int) (declare-fun f (Int Int) Bool) \
                 (define-fun m ((v Int)) Bool (> v 0))";
    // The name, an argument, whether the result is an integer, and the
    // fewest and most arguments.
    let many = usize::MAX;
    for (name, arg, integer, least, most) in [
        ("not", "b", false, 1, 1),
        ("and", "b", false, 1, many),
        ("or", "b", false, 1, many),
        ("=>", "b", false, 2, many),
        ("=", "x", false, 2, many),
        ("=", "b", false, 2, many),
        ("distinct", "x", false, 2, many),
        ("distinct", "b", false, 2, many),
        ("ite", "b", false, 3, 3),
        ("<", "x", false, 2, many),
        ("<=", "x", false, 2, many),
        (">", "x", false, 2, many),
        (">=", "x", false, 2, many),
        ("+", "x", true, 1, many),
        ("-", "x", true, 1, many),
        ("*", "2", true, 1, many),
        ("f", "x", false, 2, 2),
        ("m", "x", false, 1, 1),
        ("div", "x", true, 2, many),
        ("mod", "x", true, 2, 2),
        ("abs", "x", true, 1, 1),
    ] {
        for n in 0..=4 {
            let mut term = format!("({name}{})", format!(" {arg}").repeat(n));
            if integer {
                term = format!("(= {term} 1)");
            }
            let lowered = !matches!(name, "div" | "mod" | "abs");
            for (script, lowered) in [
                (format!("{decls} (assert {term})"), lowered),
                (
                    format!("{decls} (define-fun u ((w Int)) Bool {term})"),
                    true,
                ),
            ] {
                let reason =
                    SmtSession::default()
                        .run_script(&script)
                        .map_err(|e| match e.reason {
                            // `f` and `m` are declared in the script.
                            Refusal::Arity(mut m) => {
                                m.applied.declared = None;
                                Refusal::Arity(m)
                            }
                            reason => reason,
                        });
                let expected = if !(least..=most).contains(&n) {
                    Err(arity(name, least, (most != many).then_some(most), n))
                } else if !lowered {
                    Err(Refusal::UnsupportedOperator(name.into()))
                } else {
                    Ok(Vec::new())
                };
                assert_eq!(reason, expected, "{script}");
            }
        }
    }
    let refused = |script: &str| SmtSession::default().run_script(script).unwrap_err().reason;
    assert_eq!(
        refused("(assert (xor true false))"),
        Refusal::UnsupportedOperator("xor".into())
    );
    assert_eq!(
        refused("(declare-fun xor (Bool Bool) Bool)"),
        Refusal::Redeclared("xor".into())
    );
}

#[test]
fn an_annotation_holds_one_term_and_attributes() {
    for good in ["(! b :a)", "(! b :a c :b (d e) :c :d 1)", "(! b :named n)"] {
        run(&format!("(declare-const b Bool) (assert {good})"));
    }
    for bad in ["(!)", "(! b)", "(! b b)", "(! b false :a)", "(! b :a c d)"] {
        let script = format!("(declare-const b Bool) (assert {bad})");
        let e = SmtSession::default().run_script(&script).unwrap_err();
        assert_eq!(e.reason, Refusal::Malformed("annotation"), "{bad}");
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

/// 2^64 + 2^32 - 1, a literal beyond 64 bits with two radix digits.
const WIDE: &str = "18446744078004518911";

#[test]
fn integer_arithmetic_beyond_64_bits_is_exact() {
    let max = i64::MAX;
    let x = "(declare-const x Int)";
    for (body, answer) in [
        // 2^62 * 4 is 2^64, which unchecked arithmetic wraps to 0.
        (
            "(and (= x (* 4611686018427387904 4)) (= x 0))".to_string(),
            "unsat",
        ),
        ("(= x (* 4611686018427387904 4))".to_string(), "sat"),
        (format!("(= x (+ {max} 1))"), "sat"),
        (format!("(and (= x (+ {max} 1)) (< x {max}))"), "unsat"),
        (format!("(= x (- (- {max}) 2))"), "sat"),
        (
            format!("(and (= x (- (- {max}) 2)) (> x (- {max})))"),
            "unsat",
        ),
        // `x < 2^63` and `-2^63 * x < 0`, that is `x > 0`.
        (format!("(< (+ x (- 0 {max} 1)) 0)"), "sat"),
        (format!("(< (* (- 0 {max} 1) x) 0)"), "sat"),
        (format!("(and (< (* (- 0 {max} 1) x) 0) (< x 1))"), "unsat"),
        // (2^63 - 2) * x = -2 * (2^63 - 1) has no integer solution.
        (format!("(= x (* (+ x 2) {max}))"), "unsat"),
        // A wide literal times a term times a large constant, in each order:
        // the product is positive exactly when x is.
        (
            format!("(> (* {w} x {k}) 0)", w = WIDE, k = 1u64 << 62),
            "sat",
        ),
        (
            format!("(> (* x {w} {k}) 0)", w = WIDE, k = 1u64 << 62),
            "sat",
        ),
        (
            format!("(> (* {k} x {w}) 0)", w = WIDE, k = 1u64 << 62),
            "sat",
        ),
        (
            format!(
                "(and (> (* {w} x {k}) 0) (< x 1))",
                w = WIDE,
                k = 1u64 << 62
            ),
            "unsat",
        ),
        (
            format!(
                "(and (> (* x {w} {k}) 0) (< x 1))",
                w = WIDE,
                k = 1u64 << 62
            ),
            "unsat",
        ),
        // Large coefficients alone, as in `27670116110564327421 * x > 0`.
        ("(> (* 27670116110564327421 x) 0)".to_string(), "sat"),
        (format!("(> (* {max} (* 3 x)) 1)"), "sat"),
        (format!("(and (> (* {max} (* 3 x)) 1) (< x 1))"), "unsat"),
        // x > 0 would need x = -2^63 * x; otherwise x is the else branch.
        (
            format!("(= x (ite (> x 0) (* (- 0 {max} 1) x) 5))"),
            "unsat",
        ),
        (
            format!("(= x (ite (> x 0) (* (- 0 {max} 1) x) (- 5)))"),
            "sat",
        ),
    ] {
        let script = format!("{x} (assert {body}) (check-sat)");
        let output = SmtSession::default().run_script(&script);
        assert_eq!(output.expect(&body), [answer], "{body}");
    }
    // A doubling let chain reaches a coefficient of 2^63 at its last step:
    // 2^63 * (x + 1) = 0 holds only at x = -1.
    let mut body = "(= v63 0)".to_string();
    for i in (1..64).rev() {
        body = format!("(let ((v{i} (+ v{p} v{p}))) {body})", p = i - 1);
    }
    let script = format!("{x} (assert (let ((v0 (+ x 1))) {body})) (check-sat) (get-model)");
    let output = SmtSession::default()
        .run_script(&script)
        .expect("doubling chain");
    assert_eq!(output, ["sat", "(model\n  (define-fun x () Int (- 1))\n)"]);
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
    assert_eq!(e.reason, Refusal::DistinctCapacity(5794));
    assert_eq!(
        check(&decls, &format!("(distinct {})", args[..12].join(" "))),
        "sat"
    );
}

#[test]
fn the_pairs_of_a_distinct_are_counted_past_32_bits() {
    for (arguments, count) in [
        (2, 1),
        (5794, 16_782_321),
        // 65,536 * 65,535 fits in 32 bits, and 65,537 * 65,536 does not.
        (65_536, 2_147_450_880),
        (65_537, 2_147_516_416),
        (92_682, 4_294_930_221),
        (92_683, 4_295_022_903),
        (1 << 30, 576_460_751_766_552_576),
    ] {
        assert_eq!(pairs(arguments), count, "{arguments}");
    }
}

/// Validation calls a formula too deep, a number too large or an application of
/// too many arguments a fault, so no script may reach them.
#[test]
fn every_check_keeps_within_the_limits_that_only_lowering_can_break() {
    let nested = |open: &str, depth: usize, close: &str| {
        format!("{}p{}", open.repeat(depth), close.repeat(depth))
    };
    let mut formulas = Vec::new();
    for depth in [1021, 1023, 1024] {
        for (open, close) in [
            ("(not ", ")"),
            ("(and p (or p ", "))"),
            ("(=> ", " p)"),
            ("(=> p ", ")"),
            ("(= p ", ")"),
            ("(ite p ", " p)"),
            ("(= 0 (ite ", " 1 2))"),
            ("(m ", ")"),
        ] {
            formulas.push(nested(open, depth, close));
        }
        formulas.push(format!("(=> {}p)", "p ".repeat(depth)));
    }
    let (half, bound) = (MAX_BOUND_ABS / 2, MAX_BOUND_ABS);
    for n in [half - 1, half, half + 1, bound, bound + 1] {
        for op in ["=", "distinct", "<="] {
            for (left, right) in [
                (format!("(+ x {n})"), format!("(- y {n})")),
                (format!("(- x {n})"), format!("(+ y {n})")),
                (format!("(+ x {n})"), format!("(- {n})")),
                (format!("(- (* 2 x) {n})"), format!("(* 3 {n})")),
                (format!("(ite p (+ x {n}) (- {n}))"), format!("(- y {n})")),
                (format!("(f (+ x {n}))"), format!("(- {n})")),
            ] {
                formulas.push(format!("({op} {left} {right})"));
            }
        }
    }
    let sum = MAX_COEFF_SUM as i64;
    for n in [sum / 2, sum / 2 + 1, sum - 1, sum, sum + 1, i64::MAX - 1] {
        for op in ["=", "distinct", "<"] {
            formulas.push(format!("({op} (+ (* {n} x) y) (* {n} z))"));
            formulas.push(format!("({op} (f (+ (* {n} x) (* {n} y))) {bound})"));
            formulas.push(format!("({op} (ite p (* {n} x) (* {n} y)) (* 2 z))"));
        }
    }
    for simplify in [true, false] {
        // No search: only the check that lowering builds matters.
        let options = SmtOptions {
            simplify,
            ..SmtOptions::new(SolveLimits {
                max_learned_bytes: 0,
                ..SolveLimits::default()
            })
        };
        let start = "(declare-const p Bool) (declare-fun f (Int) Int) (declare-const x Int) \
                     (declare-const y Int) (declare-const z Int) \
                     (define-fun m ((v Bool)) Bool (not (and v p)))";
        for formula in &formulas {
            // A session remembers that it has met a large number.
            let mut session = SmtSession::new(options);
            let mut sizes = 0;
            let script = format!("{start} (assert {formula}) (check-sat)");
            let error = session.run_script_with(&script, &mut |check| {
                let size = check.vc.validated_size();
                sizes += 1;
                assert!(size.is_ok(), "{size:?}: {formula:.80}");
            });
            let reason = error.expect_err("no memory").reason;
            let refused_first = reason == Refusal::Overflow && sizes == 0;
            let checked = matches!(reason, Refusal::Memory(_)) && sizes == 1;
            assert!(refused_first || checked, "{reason:?}: {formula:.80}");
        }
    }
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

#[test]
fn a_difference_that_leaves_64_bits_leaves_its_minuend_unchanged() {
    let form = |constant: i64, coeffs: &[(u32, i64)]| LinearExpr {
        coeffs: coeffs.iter().copied().collect(),
        constant,
    };
    let lhs = form(5, &[(1, 3), (2, i64::MIN + 1), (4, 7)]);
    // 3 - 1 = 2, then (i64::MIN + 1) - 2 overflows: the first step is undone.
    let mut changed = lhs.clone();
    assert!(!changed.negatable_sub_assign(&form(0, &[(1, 1), (2, 2)])));
    assert_eq!(changed, lhs);
    // (i64::MIN + 1) - 1 is i64::MIN, which has no negation; term 3 is new
    // and term 4 empties, and both are restored as they were.
    let mut changed = lhs.clone();
    assert!(!changed.negatable_sub_assign(&form(0, &[(2, 1), (3, 9), (4, 7)])));
    assert_eq!(changed, lhs);
    let mut changed = lhs.clone();
    assert!(!changed.negatable_sub_assign(&form(i64::MIN, &[])));
    assert_eq!(changed, lhs);
    // 5 - 1 = 4, 3 - 3 = 0 drops term 1, and term 3 enters with -2.
    let mut changed = lhs.clone();
    assert!(changed.negatable_sub_assign(&form(1, &[(1, 3), (3, 2)])));
    assert_eq!(changed, form(4, &[(2, i64::MIN + 1), (3, -2), (4, 7)]));
}
