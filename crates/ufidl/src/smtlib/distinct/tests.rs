use super::*;
use crate::smtlib::tests::{lowered, size};
use crate::smtlib::{
    SmtAnswer, SmtKernel, SmtKernelRefusal, SmtOptions, SmtRouteOutcome, SmtSession,
};
use crate::verify::verify_result;

/// `n` distinct keys `x1` to `xn` in `[0, n]`, `m` unary functions each
/// permuting the keys, and the goal equating two chains of functions over
/// `ite` terms of key sums, as the satisfiable hash benchmarks are written.
fn hash(n: usize, m: usize) -> String {
    let mut s = String::new();
    for j in 1..=m {
        s += &format!("(declare-fun h{j} (Int) Int) ");
    }
    for i in 1..=n {
        s += &format!("(declare-fun x{i} () Int) ");
    }
    s += "(assert (and";
    for j in 1..=m {
        for a in 1..=n {
            for b in a + 1..=n {
                s += &format!(" (distinct (h{j} x{a}) (h{j} x{b}))");
            }
        }
    }
    for j in 1..=m {
        for a in 1..=n {
            s += " (or";
            for b in 1..=n {
                s += &format!(" (= (h{j} x{a}) x{b})");
            }
            s += ")";
        }
    }
    for a in 1..=n {
        for b in a + 1..=n {
            s += &format!(" (distinct x{a} x{b})");
        }
    }
    for a in 1..=n {
        s += &format!(" (<= 0 x{a}) (< x{a} {})", n + 1);
    }
    let side = |k: usize| {
        format!(
            "(h1 (h1 (h{m} (ite (< (+ x1 x{k}) {c}) (+ x1 x{k}) x1))))",
            c = n + 1
        )
    };
    s + &format!(" (= {} {}))) (check-sat)", side(n), side(2))
}

/// Keys `x1` to `x3` in `[0, 3]`, distinct, and `body`'s declarations and
/// assertions.
fn keys3(body: &str) -> String {
    "(declare-fun x1 () Int) (declare-fun x2 () Int) (declare-fun x3 () Int) \
     (declare-fun f (Int) Int) (declare-fun g (Int) Int) \
     (assert (and (distinct x1 x2) (distinct x1 x3) (distinct x2 x3) \
     (<= 0 x1) (< x1 4) (<= 0 x2) (< x2 4) (<= 0 x3) (< x3 4))) "
        .to_owned()
        + body
        + " (check-sat)"
}

/// `f` permuting the keys: distinct on every key, each one of the keys.
fn permutes(f: &str) -> String {
    let mut s = format!(
        "(assert (and (distinct ({f} x1) ({f} x2)) (distinct ({f} x1) ({f} x3)) \
         (distinct ({f} x2) ({f} x3))))"
    );
    for a in 1..=3 {
        s += &format!(" (assert (or (= ({f} x{a}) x1) (= ({f} x{a}) x2) (= ({f} x{a}) x3)))");
    }
    s
}

fn decided(script: &str, limits: SolveLimits) -> Result<CheckResult, FiniteRefusal> {
    let vc = lowered(script);
    let res = decide(&vc, limits, size(&vc));
    if let Ok(res @ CheckResult::Invalid { .. }) = &res {
        verify_result(&vc, res).expect("the model checks");
    }
    res
}

/// The kernel's model, and the nodes it tried.
fn sat(script: &str) -> u32 {
    match decided(script, SolveLimits::default()) {
        Ok(CheckResult::Invalid { stats, .. }) => stats.branches_explored,
        other => panic!("expected a model, got {other:?}"),
    }
}

/// The answer, the route's outcome and the nodes or decisions a session
/// takes, with checked certificates, routing on or off.
fn session(script: &str, routing: bool) -> (SmtAnswer, SmtRouteOutcome, u32) {
    let options = SmtOptions {
        routing,
        ..SmtOptions::new(SolveLimits::governed(None))
    };
    let mut seen = None;
    SmtSession::new(options)
        .run_script_with(script, &mut |c| {
            let stats = match c.result.expect("a result") {
                CheckResult::Invalid { stats, .. }
                | CheckResult::Valid { stats, .. }
                | CheckResult::BudgetExceeded { stats } => stats.branches_explored,
            };
            seen = Some((c.answer.expect("answered"), c.plan.outcome, stats));
        })
        .expect("script runs");
    seen.expect("one check")
}

/// The search's answer with routing off.
fn searched(script: &str) -> SmtAnswer {
    session(script, false).0
}

#[test]
fn hash_shapes_take_the_prototype_s_nodes_within_the_bound() {
    for (n, nodes) in [(3, 16), (4, 25), (5, 36), (6, 49)] {
        for m in [3, 5] {
            let tried = sat(&hash(n, m));
            assert!(tried as usize <= (n + 1) * (n + 1), "{n} keys: {tried}");
            assert_eq!(tried, nodes, "{n} keys, {m} functions");
            let routed = (
                SmtAnswer::Sat,
                SmtRouteOutcome::Kernel(SmtKernel::Distinct),
                nodes,
            );
            assert_eq!(session(&hash(n, m), true), routed);
        }
    }
}

#[test]
fn injectivity_needs_an_application_on_every_key() {
    // `f` has no application on `x3`, so `f x3` may equal `f x1`.
    let body = "(assert (and (distinct (f x1) (f x2)) (or (= (f x1) x1) (= (f x1) x2) \
                (= (f x1) x3)) (or (= (f x2) x1) (= (f x2) x2) (= (f x2) x3)))) \
                (assert (= (f x1) (f x3)))";
    sat(&keys3(body));
}

#[test]
fn injectivity_needs_one_of_domains_within_the_keys() {
    // `f x1` may be `w`, the value no key takes, where `g` is free.
    let body = permutes("g")
        + &permutes("f").replace("(or (= (f x1) x1)", "(or (= (f x1) w) (= (f x1) x1)")
        + " (assert (= (g (f x1)) (g (f x2))))";
    let script = keys3(&body).replace(
        "(declare-fun f",
        "(declare-fun w () Int) (assert (and (<= 0 w) (< w 4))) (declare-fun f",
    );
    sat(&script);
}

#[test]
fn injectivity_needs_one_clique_per_function() {
    // `f x3` differs from `y`, not from `f x1`.
    let body = permutes("f")
        .replace(" (distinct (f x1) (f x3))", "")
        .replace(" (distinct (f x2) (f x3))", "")
        .replace("(and (distinct (f x1) (f x2)))", "(distinct (f x1) (f x2))")
        + " (declare-fun y () Int) (assert (and (<= 0 y) (< y 4) (distinct (f x3) y)))"
        + " (assert (= (f x1) (f x3)))";
    sat(&keys3(&body));
}

#[test]
fn a_chain_that_switches_functions_is_not_walked() {
    let body = permutes("f") + &permutes("g") + " (assert (= (f (g x1)) (g (f x2))))";
    let script = keys3(&body);
    assert_eq!(searched(&script), SmtAnswer::Sat);
    sat(&script);
}

#[test]
fn two_clique_members_reading_one_cell_fail() {
    // `f y` must differ from `f x1`, so `y` must differ from `x1`.
    let body = "(declare-fun y () Int) (assert (and (<= 0 y) (< y 4) \
                (distinct (f x1) (f y)) (= y x2)))";
    sat(&keys3(body));
    let body = "(declare-fun y () Int) (assert (and (<= 0 y) (< y 4) \
                (distinct (f x1) (f y)) (= y x1)))";
    let script = keys3(body);
    assert_eq!(
        decided(&script, SolveLimits::default()).err(),
        Some(FiniteRefusal::Exhausted)
    );
    assert_eq!(searched(&script), SmtAnswer::Unsat);
}

#[test]
fn answers_agree_with_the_search_on_generated_inputs() {
    // Goals over chains of up to two functions on keys and sums, some
    // unsatisfiable; the kernel answers only `sat`, and refuses otherwise.
    let mut seed = 0x2545_f491_u64;
    let mut next = |m: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % m
    };
    let fs = ["f", "g"];
    for _ in 0..24 {
        let term = |next: &mut dyn FnMut(u64) -> u64| {
            let mut t = match next(3) {
                0 => format!("x{}", 1 + next(3)),
                1 => format!("(ite (< (+ x1 x{a}) 4) (+ x1 x{a}) x1)", a = 2 + next(2)),
                _ => format!("(ite (< x{a} 2) x{a} 3)", a = 1 + next(3)),
            };
            for _ in 0..next(3) {
                t = format!("({} {t})", fs[next(2) as usize]);
            }
            t
        };
        let (a, b) = (term(&mut next), term(&mut next));
        let rel = if next(4) == 0 { "distinct" } else { "=" };
        let body = permutes("f") + &permutes("g") + &format!(" (assert ({rel} {a} {b}))");
        let script = keys3(&body);
        let expected = searched(&script);
        match decided(&script, SolveLimits::default()) {
            Ok(CheckResult::Invalid { .. }) => assert_eq!(expected, SmtAnswer::Sat, "{body}"),
            Err(FiniteRefusal::Exhausted) => assert_eq!(expected, SmtAnswer::Unsat, "{body}"),
            other => panic!("{body}: {other:?}"),
        }
        // Through a session the class routes to the kernel, which answers
        // every satisfiable input and leaves the rest to the search.
        let (answer, outcome, _) = session(&script, true);
        let kernel = match expected {
            SmtAnswer::Sat => SmtRouteOutcome::Kernel(SmtKernel::Distinct),
            _ => SmtRouteOutcome::Refused(SmtKernelRefusal::Distinct(FiniteRefusal::Exhausted)),
        };
        assert_eq!((answer, outcome), (expected, kernel), "{body}");
    }
}

#[test]
fn refusals_are_typed() {
    let binary = keys3("(declare-fun p (Int Int) Int) (assert (= (p x1 x2) x3))");
    assert_eq!(
        decided(&binary, SolveLimits::default()).err(),
        Some(FiniteRefusal::NotFinite)
    );
    let wide = keys3("(declare-fun y () Int) (assert (and (<= 0 y) (< y 100) (= (f y) x1)))");
    assert_eq!(
        decided(&wide, SolveLimits::default()).err(),
        Some(FiniteRefusal::DomainSize)
    );
    let tight = SolveLimits {
        max_learned_bytes: 1 << 10,
        ..SolveLimits::default()
    };
    assert_eq!(
        decided(&hash(3, 3), tight).err(),
        Some(FiniteRefusal::Memory)
    );
    let past = SolveLimits {
        deadline: Some(std::time::Instant::now()),
        ..SolveLimits::default()
    };
    assert!(matches!(
        decided(&hash(6, 3), past),
        Ok(CheckResult::BudgetExceeded { .. })
    ));
}

#[test]
fn the_node_cap_refuses() {
    // Eight pairwise distinct variables over seven values: forward checking
    // finds each branch empty only deep down.
    let mut s = String::new();
    for i in 0..8 {
        s += &format!("(declare-fun v{i} () Int) (assert (and (<= 0 v{i}) (< v{i} 7))) ");
    }
    for a in 0..8 {
        for b in a + 1..8 {
            s += &format!("(assert (distinct v{a} v{b})) ");
        }
    }
    s += "(check-sat)";
    assert_eq!(
        decided(&s, SolveLimits::default()).err(),
        Some(FiniteRefusal::Exhausted)
    );
}

#[test]
fn the_search_does_not_allocate() {
    let vc = lowered(&hash(5, 4));
    let (k, shape) = Setup::distinct(&vc, size(&vc), u64::MAX).expect("read within budget");
    let mut search = Search::new(&k, &shape, u64::MAX).expect("sized within budget");
    let mut stats = CheckStats::default();
    let (found, events) =
        ergodis_test_alloc::measure_current_thread_allocations(|| search.run(&mut stats, None));
    assert_eq!(found, Ok(true));
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn a_search_past_the_budget_refuses_after_setup() {
    let vc = lowered(&hash(4, 3));
    let (k, _) = Setup::distinct(&vc, size(&vc), u64::MAX).expect("read within budget");
    let budget = k.charged + 1;
    assert!(Setup::distinct(&vc, size(&vc), budget).is_ok());
    let limits = SolveLimits {
        max_learned_bytes: budget,
        ..SolveLimits::default()
    };
    assert_eq!(
        decide(&vc, limits, size(&vc)).err(),
        Some(FiniteRefusal::Memory)
    );
}

#[test]
fn setup_for_the_search_charges_its_memory_before_allocating_it() {
    let vc = lowered(&hash(5, 4));
    let (read, peak) = ergodis_test_alloc::peak_bytes(|| {
        Setup::distinct(&vc, size(&vc), u64::MAX).expect("read within budget")
    });
    assert!(peak as u64 <= read.0.charged, "{peak} > {}", read.0.charged);
}

#[test]
fn a_repeated_disequality_does_not_make_a_clique() {
    // Three edges, one repeated, over three variables: `x1` and `x3` may
    // be equal, and must be.
    let mut s = String::new();
    for v in ["x1", "x2", "x3"] {
        s += &format!("(declare-fun {v} () Int) (assert (and (<= 0 {v}) (< {v} 4))) ");
    }
    s += "(assert (distinct x1 x2)) (assert (distinct x1 x2)) (assert (distinct x2 x3)) \
          (assert (= x1 x3)) (check-sat)";
    sat(&s);
}

#[test]
fn a_variable_without_two_bounds_is_refused() {
    let script = keys3("(declare-fun y () Int) (assert (and (<= 0 y) (= (f y) x1)))");
    assert_eq!(
        decided(&script, SolveLimits::default()).err(),
        Some(FiniteRefusal::NotFinite)
    );
}

#[test]
fn a_model_failing_its_check_is_refused() {
    let vc = lowered(&hash(3, 3));
    let Ok(CheckResult::Invalid { model, stats }) = decide(&vc, SolveLimits::default(), size(&vc))
    else {
        panic!("expected a model");
    };
    let mut values = model.values;
    let x1 = vc
        .terms
        .iter()
        .position(|t| matches!(t, crate::contract::TermDef::Var { name } if name == "x1"))
        .expect("x1 is a term");
    values[x1] += 100;
    assert_eq!(
        answer(&vc, values, stats).err(),
        Some(FiniteRefusal::ModelRejected)
    );
}

#[test]
fn undo_restores_the_root_state_after_a_backtracking_search() {
    let vc = lowered(&hash(4, 3));
    let (k, shape) = Setup::distinct(&vc, size(&vc), u64::MAX).expect("read within budget");
    let mut search = Search::new(&k, &shape, u64::MAX).expect("sized within budget");
    assert!(search.propagate());
    let root = search.trail.len();
    let snapshot = |s: &Search<'_, '_>| {
        (
            s.slot_of.clone(),
            s.first_reader.clone(),
            s.fixed.clone(),
            s.mask.clone(),
        )
    };
    let before = snapshot(&search);
    let mut stats = CheckStats::default();
    assert_eq!(search.run(&mut stats, None), Ok(true));
    assert!(stats.branches_explored > 4, "the search backtracked");
    search.undo(root);
    assert_eq!(snapshot(&search), before);
    // A slot fixed and still queued, as a failed propagation leaves it.
    let open = (0..search.mask.len() as u32)
        .find(|&s| before.3[s as usize].count_ones() > 1)
        .expect("an open slot at the root");
    search.node += 1;
    let mut changed = false;
    let lowest = before.3[open as usize] & before.3[open as usize].wrapping_neg();
    assert!(search.narrow(open, lowest, &mut changed));
    assert_eq!(search.fixed, [open]);
    search.undo(root);
    assert_eq!(snapshot(&search), before);
}
