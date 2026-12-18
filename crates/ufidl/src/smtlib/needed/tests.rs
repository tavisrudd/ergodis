use super::super::{SmtOptions, SmtSession};
use crate::contract::{CheckResult, Formula, RefinementVc};
use crate::test_cnf::XorShift;

/// 2^70 + 5.
const BIG: &str = "1180591620717411303429";

/// Sessions with the answers worked out by hand. Each line is one script of
/// the session; a line after `refused:` must be refused.
const SESSIONS: &[(&str, &[&str])] = &[
    // Each popped part leaves `x = 0`, which a narrow model satisfies.
    (
        "(declare-const x Int) (push 1) (assert (= x BIG)) (pop 1)
         (assert (= x 0)) (check-sat)",
        &["sat"],
    ),
    // `x = BIG` and `x < BIG` disagree; both scopes are closed before the second.
    (
        "(declare-const x Int) (push 1) (assert (= x BIG)) (push 1) (assert (< x BIG))
         (check-sat) (pop 2) (assert (= x 0)) (check-sat)",
        &["unsat", "sat"],
    ),
    (
        "(declare-const x Int) (push 1) (assert (= x 1)) (push 1) (assert (< x (- BIG)))
         (check-sat) (pop 1) (check-sat) (pop 1) (assert (= x 2)) (check-sat)",
        &["unsat", "sat", "sat"],
    ),
    // A refused assertion and a refused definition leave nothing behind.
    (
        "(declare-const x Int)
         refused: (assert (and (= x BIG) (missing x)))
         (assert (= x 0)) (check-sat)",
        &["sat"],
    ),
    (
        "(declare-const x Int) (declare-const p Bool)
         refused: (define-fun d () Int (+ (ite p BIG 1) (missing x)))
         (assert (= x 0)) (check-sat)
         (assert (= x (ite p BIG 1))) (check-sat)",
        &["sat", "unsat"],
    ),
    // A definition that no assertion uses constrains nothing.
    (
        "(declare-const x Int) (define-fun big () Int BIG) (assert (= x 0)) (check-sat)",
        &["sat"],
    ),
    // The number is reached through two definitions: `x = BIG + 1` and `x = 0`.
    (
        "(declare-const x Int) (define-fun big () Int BIG) (define-fun more () Int (+ big 1))
         (push 1) (assert (= x more)) (assert (< x big)) (check-sat) (pop 1)
         (assert (= x 0)) (check-sat)
         (assert (= x more)) (check-sat)",
        &["unsat", "sat", "unsat"],
    ),
    // Through `let`, and through a definition with a parameter.
    (
        "(declare-const x Int) (define-fun above ((v Int)) Bool (let ((b BIG)) (and (> v b) (< v b))))
         (push 1) (assert (above x)) (check-sat) (pop 1)
         (assert (= x 0)) (check-sat) (assert (above x)) (check-sat)",
        &["unsat", "sat", "unsat"],
    ),
    // `x` is `BIG` or 0. It is positive, so it is `BIG`, which is not below `BIG`.
    // After `pop` the same `ite` gives the term made before it.
    (
        "(declare-const x Int) (declare-const p Bool)
         (push 1) (assert (= x (ite p BIG 0))) (pop 1) (assert (= x x)) (check-sat)
         (assert (= x (ite p BIG 0))) (assert (> x 0)) (assert (< x BIG)) (check-sat)",
        &["sat", "unsat"],
    ),
    // `BIG` times 1 or 2 is not 0. The radix terms of the product are defined
    // from the `ite` term and recorded before its own definition.
    (
        "(declare-const x Int) (declare-const p Bool)
         (assert (= (* BIG (ite p 1 2)) 0)) (check-sat)",
        &["unsat"],
    ),
    (
        "(declare-const x Int) (declare-const p Bool)
         (push 1) (assert (= x (* BIG (ite p 1 2)))) (pop 1) (assert (= x 3)) (check-sat)
         (assert (= (* BIG (ite p 1 2)) 0)) (check-sat)",
        &["sat", "unsat"],
    ),
    // Only the argument of an application names the `ite` term.
    (
        "(declare-fun f (Int) Int) (declare-const p Bool)
         (push 1) (assert (= (f (ite p BIG 5)) 1)) (pop 1) (check-sat)
         (assert p) (assert (= (f (ite p BIG 5)) 1)) (assert (= (f BIG) 2)) (check-sat)",
        &["sat", "unsat"],
    ),
    // The same two applications deep, for a Boolean argument and a sum.
    (
        "(declare-fun f (Int) Int) (declare-fun g (Bool) Int) (declare-const x Int)
         (declare-const p Bool) (push 1) (assert (= x BIG)) (pop 1)
         (assert (= (f (g (and p (> x 1)))) 1)) (assert (= (f (g false)) 2)) (assert (< x 0))
         (check-sat)",
        &["unsat"],
    ),
    (
        "(declare-fun f (Int) Int) (declare-const x Int) (push 1) (assert (= x BIG)) (pop 1)
         (assert (= x 1)) (assert (= (f (f (+ x 1))) 1)) (assert (= (f (f 2)) 2)) (check-sat)",
        &["unsat"],
    ),
    // A popped large number beside proxies that small assertions still need.
    (
        "(declare-const x Int) (define-fun none () Bool (and (< x 3) (> x 5)))
         (push 1) (assert (> x BIG)) (pop 1) (push 1) (assert none) (check-sat) (pop 1)
         (assert (not none)) (check-sat)",
        &["unsat", "sat"],
    ),
    // A live large number beside a popped one.
    (
        "(declare-const x Int) (declare-const y Int) (push 1) (assert (= y (* 3 BIG))) (pop 1)
         (push 1) (assert (> x BIG)) (assert (< x (+ BIG 1))) (check-sat) (pop 1)
         (assert (= x y)) (assert (= y 4)) (check-sat)",
        &["unsat", "sat"],
    ),
    // Coefficients too large for one row, carried without a large number.
    (
        "(declare-const x Int) (declare-const y Int)
         (push 1) (assert (<= (+ (* 4611686018427387904 x) y) 0)) (assert (= x 1)) (assert (= y 1))
         (check-sat) (pop 1) (assert (= x 1)) (assert (= y 1)) (check-sat)",
        &["unsat", "sat"],
    ),
    // Both declarations outlive `pop`; the assertion does not.
    (
        "(set-option :global-declarations true) (push 1) (declare-const x Int)
         (declare-sort S 0) (declare-fun h (S) Int) (declare-const s S) (declare-const t S)
         (define-fun big () Int BIG) (assert (= (h s) big)) (pop 1)
         (assert (= x 0)) (check-sat)
         (assert (= s t)) (assert (= (h s) big)) (assert (distinct (h t) big)) (check-sat)",
        &["sat", "unsat"],
    ),
    // In the rest, a check after a popped number needs each part of a formula
    // and each argument of an application. `ite p 1 2` is 1 when `p` holds and
    // is never anything but 1 or 2.
    (
        "(declare-const x Int) (declare-const y Int) (declare-const p Bool)
         (push 1) (assert (= x BIG)) (pop 1)
         (assert p) (assert (= y 1)) (assert (distinct y (ite p 1 2))) (check-sat)",
        &["unsat"],
    ),
    // `small` holds at 0, and only a negation names it.
    (
        "(declare-const x Int) (define-fun small () Bool (and (< x 3) (> x (- 5))))
         (push 1) (assert (= x BIG)) (pop 1)
         (assert (= x 0)) (assert (not small)) (check-sat)",
        &["unsat"],
    ),
    (
        "(declare-const x Int) (declare-const p Bool) (push 1) (assert (= x BIG)) (pop 1)
         (push 1) (assert (and (= x 0) (= x (ite p 1 2)))) (check-sat) (pop 1)
         (assert (and (= x (ite p 1 2)) (= x 0))) (check-sat)",
        &["unsat", "unsat"],
    ),
    (
        "(declare-const x Int) (declare-const p Bool) (push 1) (assert (= x BIG)) (pop 1)
         (assert (= x 3))
         (push 1) (assert (or (= x 1) (= x (ite p 1 2)))) (check-sat) (pop 1)
         (assert (or (= x (ite p 1 2)) (= x 1))) (check-sat)",
        &["unsat", "unsat"],
    ),
    // `g 0 1` is both 5 and 6.
    (
        "(declare-const x Int) (declare-const p Bool) (declare-fun g (Int Int) Int)
         (push 1) (assert (= x BIG)) (pop 1)
         (assert p) (assert (= (g 0 (ite p 1 2)) 5)) (assert (= (g 0 1) 6)) (check-sat)",
        &["unsat"],
    ),
    // The argument is true, so `h true` is both 1 and 2. The same for false.
    (
        "(declare-const x Int) (declare-const p Bool) (declare-fun h (Bool) Int)
         (push 1) (assert (= x BIG)) (pop 1)
         (assert p) (assert (= x 2)) (assert (= (h (and p (> x 1))) 1))
         (push 1) (assert (= (h true) 2)) (check-sat) (pop 1)
         (assert (= (h (and p (> x 2))) 3)) (assert (= (h false) 4)) (check-sat)",
        &["unsat", "unsat"],
    ),
];

/// Run `session`, checking each answer's certificate again.
fn answers(session: &str, options: SmtOptions) -> Vec<String> {
    let mut sess = SmtSession::new(options);
    let mut out = Vec::new();
    for line in session.replace("BIG", BIG).lines() {
        let line = line.trim();
        let (script, refused) = match line.strip_prefix("refused:") {
            Some(script) => (script, true),
            None => (line, false),
        };
        let res = sess.run_script_with(script, &mut |check| {
            if let Some(res) = check.result {
                assert!(!matches!(res, CheckResult::BudgetExceeded { .. }));
                crate::verify_result(check.vc, res).expect("certificate verifies");
            }
        });
        match res {
            Ok(lines) => out.extend(lines),
            Err(e) => {
                assert!(refused, "{session}\n{:?}", e.reason);
                continue;
            }
        }
        assert!(!refused, "accepted {script}");
    }
    out
}

#[test]
fn only_numbers_that_live_assertions_reach_affect_a_check() {
    for &(session, expected) in SESSIONS {
        for simplify in [true, false] {
            let options = SmtOptions {
                simplify,
                ..SmtOptions::default()
            };
            assert_eq!(answers(session, options), expected, "{session}");
        }
    }
}

/// What the only check of `script` was sent: the number of formulas, and
/// whether it took the wide route.
fn sent(session: &mut SmtSession, script: &str) -> (usize, bool) {
    let mut seen = None;
    // A wide check with a model is refused after the check is seen.
    let _ = session.run_script_with(script, &mut |check| {
        let wide = check.plan.signature & super::super::census::bit::WIDE != 0;
        seen = Some((check.vc.assumptions.len(), wide));
    });
    seen.expect("one check")
}

#[test]
fn the_work_of_a_check_does_not_grow_with_popped_numbers() {
    for popped in [1, 10, 200] {
        let mut session = SmtSession::default();
        session
            .run_script("(declare-const x Int) (declare-const p Bool)")
            .unwrap();
        for i in 0..popped {
            session
                .run_script(&format!(
                    "(push 1) (assert (= x (ite p (- {i}{BIG}) 7))) (pop 1)"
                ))
                .unwrap();
        }
        assert!(session.definitions.len() >= 3 * popped);
        // Two definitions of the `ite` term and one assertion.
        assert_eq!(
            sent(
                &mut session,
                "(push 1) (assert (= x (ite p 1 2))) (check-sat)"
            ),
            (3, false)
        );
        assert_eq!(session.needed().read, 2);
        // 2^70 + 5 needs the unit, 2^32, 2^64 and itself.
        assert_eq!(
            sent(
                &mut session,
                &format!("(pop 1) (assert (> x {BIG})) (check-sat)")
            ),
            (5, true)
        );
        assert_eq!(session.needed().read, 4);
    }
}

#[test]
fn a_shared_definition_is_read_once() {
    // Each definition uses the one before it twice, so there are 2^60 paths.
    let mut script =
        String::from("(declare-const x Int) (declare-const p Bool) (define-fun d0 () Int x)");
    for i in 1..=60 {
        let last = i - 1;
        script += &format!(" (define-fun d{i} () Int (ite p (+ d{last} {BIG}) d{last}))");
    }
    let mut session = SmtSession::default();
    session.run_script(&script).unwrap();
    session.run_script("(assert (= d60 0))").unwrap();
    // Two for each `ite` term, and the four of the number.
    assert_eq!(session.needed().read, 2 * 60 + 4);
}

#[test]
fn large_coefficients_take_the_wide_route_only_in_scope() {
    // The radix term of `x` is not defined from the unit.
    let mut session = SmtSession::default();
    let script = "(declare-const x Int) (declare-const y Int) (push 1)
                  (assert (<= (+ (* 4611686018427387904 x) y) 0)) (check-sat)";
    assert!(sent(&mut session, script).1);
    assert!(!sent(&mut session, "(pop 1) (assert (= x 1)) (check-sat)").1);
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "without its definition")]
fn leaving_out_a_needed_definition_panics() {
    let mut session = SmtSession::default();
    session
        .run_script(&format!("(declare-const x Int) (assert (= x {BIG}))"))
        .unwrap();
    let mut needed = session.needed();
    let last = needed.definitions.len() - 1;
    needed.definitions[last] = false;
    let vc = RefinementVc {
        terms: session.terms.clone(),
        assumptions: session.assertions.clone(),
        goal: Formula::False,
    };
    session.assert_defined(&vc, Some(&needed));
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "which nothing defines")]
fn losing_a_definition_panics() {
    let mut session = SmtSession::default();
    session
        .run_script("(declare-const x Int) (declare-const p Bool) (assert (= x (ite p 1 2)))")
        .unwrap();
    session.definitions.clear();
    let _ = session.run_script("(check-sat)");
}

#[test]
fn a_session_without_large_numbers_sends_every_definition() {
    // No assertion names `d`. The session's checks stay as they always were.
    let mut session = SmtSession::default();
    let script = "(declare-const p Bool) (declare-const q Bool)
                  (define-fun d () Bool (and p q)) (assert p) (check-sat)";
    assert_eq!(sent(&mut session, script), (2, false));
    // Once the session holds a large number, the definition is left out.
    let script = format!("(push 1) (assert (= (ite p {BIG} 1) 1)) (pop 1) (check-sat)");
    assert_eq!(sent(&mut session, &script), (1, false));
}

#[test]
fn any_needed_large_number_makes_the_check_wide() {
    // Whichever assertion is read last, the large number counts.
    let wide = format!("(assert (= x (ite p {BIG} 1)))");
    let narrow = "(assert (= y (ite p 4 5)))";
    for (first, last) in [(&*wide, narrow), (narrow, &*wide)] {
        let script = format!(
            "(declare-const x Int) (declare-const y Int) (declare-const p Bool)
             {first} {last} (check-sat)"
        );
        assert!(sent(&mut SmtSession::default(), &script).1, "{script}");
    }
}

/// An expression of sort `Bool` or `Int` over the constants and functions of
/// [`DECLARED`] and small numbers, kept in `pool` for use again.
fn expression(rng: &mut XorShift, pool: &mut [Vec<String>; 2], bool: bool, depth: u64) -> String {
    let kind = usize::from(bool);
    if !pool[kind].is_empty() && rng.below(5) == 0 {
        let i = rng.below(pool[kind].len() as u64) as usize;
        return pool[kind][i].clone();
    }
    if depth == 0 {
        return match (bool, rng.below(4)) {
            (true, 0) => "q".into(),
            (true, _) => "p".into(),
            (_, 0) => "x".into(),
            (_, 1) => "y".into(),
            _ => rng.below(4).to_string(),
        };
    }
    let mut of = |bool| expression(rng, pool, bool, depth - 1);
    let (p, q, a, b) = (of(true), of(true), of(false), of(false));
    let text = match (bool, rng.below(8)) {
        (true, 0) => format!("(and {p} {q})"),
        (true, 1) => format!("(or {p} {q})"),
        (true, 2) => format!("(not {p})"),
        (true, 3) => format!("(=> {p} {q})"),
        (true, 4) => format!("(< {a} {b})"),
        (true, 5) => format!("(distinct {a} {b})"),
        (true, _) => format!("(= {a} {b})"),
        (_, 0) => format!("(+ {a} {b})"),
        (_, 1) => format!("(g {a} {b})"),
        (_, 2) => format!("(g {b} (+ {a} 1))"),
        (_, 3) => format!("(h {p})"),
        (_, 4) => format!("(f {a})"),
        _ => format!("(ite {p} {a} {b})"),
    };
    pool[kind].push(text.clone());
    text
}

const DECLARED: &str = "(declare-const x Int) (declare-const y Int) (declare-const p Bool)
    (declare-const q Bool) (declare-fun f (Int) Int) (declare-fun g (Int Int) Int)
    (declare-fun h (Bool) Int)";

/// The expected answer is that of a session in which no large number has
/// appeared. It sends every definition, so it does not choose any.
#[test]
fn popped_and_refused_numbers_never_change_an_answer() {
    let mut rng = XorShift(0x510e_527f_ade6_82d1);
    let mut seen = [0; 2];
    for _ in 0..15 {
        let mut session = SmtSession::default();
        session.run_script(DECLARED).unwrap();
        let mut pool = [Vec::new(), Vec::new()];
        for _ in 0..10 {
            let [a, b] = [0; 2].map(|_| expression(&mut rng, &mut pool, false, 2));
            let gone = format!("(assert (= {a} (ite (= {b} 1) {BIG} {b})))");
            session
                .run_script(&format!("(push 1) {gone} (pop 1)"))
                .unwrap();
            session
                .run_script(&format!("(assert (and (< {b} {BIG}) (= {a} missing)))"))
                .unwrap_err();
            let mut live = Vec::new();
            for (name, values) in [("x", 4), ("y", 4), ("p", 2), ("q", 2)] {
                let value = rng.below(values);
                let value = match (values, value) {
                    (2, 0) => "false".into(),
                    (2, _) => "true".into(),
                    _ => value.to_string(),
                };
                live.push(format!("(assert (= {name} {value}))"));
            }
            for _ in 0..1 + rng.below(3) {
                let formula = expression(&mut rng, &mut pool, true, 3);
                // Any assertion can be the first or the last.
                let at = rng.below(live.len() as u64 + 1) as usize;
                live.insert(at, format!("(assert {formula})"));
            }
            let live = format!("(push 1) {} (check-sat)", live.join(" "));
            let fresh = SmtSession::default().run_script(&format!("{DECLARED} {live}"));
            let answer = session.run_script(&live);
            assert_eq!(answer, fresh, "{live}");
            seen[usize::from(answer.unwrap() == ["sat"])] += 1;
            session.run_script("(pop 1)").unwrap();
        }
    }
    assert!(seen.iter().all(|&n| n > 15), "{seen:?}");
}
