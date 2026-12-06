use super::super::{Refusal, SmtSession};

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
fn nary_distinct_and_chained_comparisons() {
    let decls = "(declare-const x Int) (declare-const p Bool) (declare-const q Bool) (declare-const r Bool)";
    assert_eq!(check(decls, "(distinct p q r)"), "unsat");
    assert_eq!(check(decls, "(and (< 1 x 3) (= x 2))"), "sat");
    assert_eq!(check(decls, "(and (< 1 x 3) (distinct x 2))"), "unsat");
    assert_eq!(check(decls, "(distinct x 1 2 x)"), "unsat");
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
        format!("(< (- 0 {max} 1) x)"),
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
