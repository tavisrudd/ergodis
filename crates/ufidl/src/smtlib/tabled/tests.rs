use super::*;
use crate::smtlib::{
    SmtAnswer, SmtKernel, SmtKernelRefusal, SmtOptions, SmtRouteOutcome, SmtSession,
};
use crate::verify::verify_result;

/// Declarations and complete tables of `Succ`, `Pred` and `Sum` modulo `n`,
/// and the domains of `x` and `y` over `[0, n)`.
fn tables(n: u32) -> String {
    let mut s = String::from(
        "(declare-fun z () Int) (declare-fun y () Int) (declare-fun x () Int) \
         (declare-fun Succ (Int) Int) (declare-fun Pred (Int) Int) \
         (declare-fun Sum (Int Int) Int) (assert (and",
    );
    for a in 0..n {
        s += &format!(
            " (= (Succ {a}) {}) (= (Pred {a}) {})",
            (a + 1) % n,
            (a + n - 1) % n
        );
        for b in 0..n {
            s += &format!(" (= (Sum {a} {b}) {})", (a + b) % n);
        }
    }
    for v in ["x", "y"] {
        s += " (or";
        for a in 0..n {
            s += &format!(" (= {v} {a})");
        }
        s += ")";
    }
    s + "))"
}

/// `z` equals a modular expression through the tables and differs from
/// every value of the tables' range.
fn through_z(n: u32) -> String {
    let mut s =
        tables(n) + " (assert (= z (Sum (Pred (Sum x (Succ y))) (Sum y (Pred (Sum x y))))))";
    for c in 0..n {
        s += &format!(" (assert (not (= z {c})))");
    }
    s + " (check-sat)"
}

/// Modular sums written with `ite` reductions differ from the tables'.
fn through_ite(n: u32) -> String {
    tables(n)
        + &format!(
            " (assert (or (distinct (ite (< (+ x y) {n}) (+ x y) (- (+ x y) {n})) (Sum x y)) \
             (distinct (Succ x) (ite (> (+ x 1) {m}) (- (+ x 1) {n}) (+ x 1))))) (check-sat)",
            m = n - 1
        )
}

/// Each check's answer and route outcome, with every certificate checked.
fn run(script: &str, routing: bool) -> Vec<(SmtAnswer, SmtRouteOutcome)> {
    let options = SmtOptions {
        routing,
        ..SmtOptions::new(SolveLimits::governed(None))
    };
    run_with(script, options)
}

/// [`run`] under `options`.
fn run_with(script: &str, options: SmtOptions) -> Vec<(SmtAnswer, SmtRouteOutcome)> {
    let mut seen = Vec::new();
    SmtSession::new(options)
        .run_script_with(script, &mut |c| {
            if let Some(res) = c.result {
                if !matches!(res, CheckResult::BudgetExceeded { .. }) {
                    verify_result(c.vc, res).expect("the certificate checks");
                }
            }
            seen.push((c.answer.expect("answered"), c.plan.outcome));
        })
        .expect("script runs");
    seen
}

/// The size of `vc`'s formulas.
fn size(vc: &RefinementVc) -> FormulaSize {
    vc.validated_size().expect("valid")
}

/// The lowered verification condition of the script's only check.
fn lowered(script: &str) -> RefinementVc {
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
fn small_moduli_are_refuted_by_the_kernel_with_checked_certificates() {
    for n in 2..=6 {
        for script in [through_z(n), through_ite(n)] {
            assert_eq!(
                run(&script, true),
                [(SmtAnswer::Unsat, SmtRouteOutcome::Kernel(SmtKernel::Tabled))],
                "modulus {n}"
            );
            let [(answer, outcome)] = run(&script, false)[..] else {
                panic!("one check");
            };
            assert_eq!(
                (answer, outcome),
                (SmtAnswer::Unsat, SmtRouteOutcome::Search)
            );
        }
    }
}

#[test]
fn a_case_meeting_every_conjunct_is_a_checked_model() {
    let script = tables(4) + " (assert (= (Sum x y) 1)) (assert (= (Succ y) 3)) (check-sat)";
    assert_eq!(
        run(&script, true),
        [(SmtAnswer::Sat, SmtRouteOutcome::Kernel(SmtKernel::Tabled))]
    );
    let vc = lowered(&script);
    let Ok(CheckResult::Invalid { model, .. }) = decide(&vc, SolveLimits::default(), size(&vc))
    else {
        panic!("a model");
    };
    verify_result(
        &vc,
        &CheckResult::Invalid {
            model,
            stats: CheckStats::default(),
        },
    )
    .expect("the model checks");
}

/// The kernel's answer on the script's lowered check, called directly.
fn refusal(script: &str) -> Option<TabledRefusal> {
    {
        let vc = lowered(script);
        decide(&vc, SolveLimits::default(), size(&vc))
    }
    .err()
}

#[test]
fn an_argument_outside_its_table_falls_back_to_the_search() {
    // In the case `x = 4`, `Succ x` has no table entry; every other case is
    // refuted, so the kernel cannot decide.
    let script = tables(4) + " (assert (= (Succ x) 100)) (check-sat)";
    let script = script.replace("(or (= x 0)", "(or (= x 4) (= x 0)");
    assert_eq!(refusal(&script), Some(TabledRefusal::OutsideTable));
    let refused = SmtKernelRefusal::Tabled(TabledRefusal::OutsideTable);
    assert_eq!(
        run(&script, true),
        [(SmtAnswer::Sat, SmtRouteOutcome::Refused(refused))]
    );
}

#[test]
fn undetermined_terms_cycles_and_bad_tables_are_refused() {
    let free = tables(3) + " (declare-fun w () Int) (assert (> w (Succ x))) (check-sat)";
    assert_eq!(refusal(&free), Some(TabledRefusal::Undetermined));
    let cycle = tables(3) + " (assert (= z (Succ z))) (check-sat)";
    assert_eq!(refusal(&cycle), Some(TabledRefusal::Cycle));
    let conflict = tables(3) + " (assert (= (Succ 1) 0)) (check-sat)";
    assert_eq!(refusal(&conflict), Some(TabledRefusal::TableConflict));
    let negative = tables(3) + " (assert (= (Succ (- 1)) 2)) (check-sat)";
    assert_eq!(refusal(&negative), Some(TabledRefusal::TableSize));
    let mut wide = tables(17).replace(
        "(declare-fun z () Int)",
        "(declare-fun z () Int) (declare-fun w () Int)",
    );
    wide += " (assert (or";
    for a in 0..17 {
        wide += &format!(" (= w {a})");
    }
    wide += ")) (assert (= (Sum w (Sum x y)) 100)) (check-sat)";
    assert_eq!(refusal(&wide), Some(TabledRefusal::DomainSize));
}

#[test]
fn enumeration_does_not_allocate() {
    let vc = lowered(&through_ite(4));
    let kernel = Kernel::new(&vc, size(&vc), u64::MAX).expect("read within budget");
    let mut work = Work::new(&kernel);
    let mut stats = CheckStats::default();
    let mut rounds = || {
        for _ in 0..8 {
            assert!(matches!(
                kernel.enumerate(&mut work, &mut stats, None),
                Outcome::Refuted
            ));
        }
    };
    rounds();
    let ((), events) = ergodis_test_alloc::measure_current_thread_allocations(rounds);
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn an_implication_with_a_compound_guard_is_checked_not_taken_as_a_definition() {
    // The `ite` term is defined by its two guarded definitions; the
    // implication equating `z` with it has a compound guard and must be
    // checked. Its guard holds, so `z = 7` contradicts it in every case.
    let script = tables(2)
        + " (assert (= z 7)) (assert (=> (and (= (Succ 0) 1) (= (Succ 1) 0)) \
           (= z (ite (= x 0) 5 6)))) (check-sat)";
    let vc = lowered(&script);
    let res = decide(&vc, SolveLimits::default(), size(&vc)).expect("decided");
    assert!(matches!(res, CheckResult::Valid { .. }));
    verify_result(&vc, &res).expect("the certificate checks");
    // The census leaves this script to the search; with routing on or off
    // the session answers the same.
    for routing in [true, false] {
        assert_eq!(run(&script, routing)[0].0, SmtAnswer::Unsat);
    }
}

/// `ite` branch `k = 4e18 * x`, past 64 bits when `x = 3`; the case
/// `x = 0` is refuted.
fn overflowing() -> String {
    tables(2).replace("(or (= x 0) (= x 1))", "(or (= x 0) (= x 3))")
        + " (assert (> (ite (= x 0) 0 (* 4000000000000000000 x)) 5)) (check-sat)"
}

#[test]
fn a_value_past_64_bits_is_refused_as_overflow() {
    assert_eq!(refusal(&overflowing()), Some(TabledRefusal::Overflow));
}

#[test]
fn each_refusal_the_census_routes_falls_back_with_a_checked_answer() {
    // `Sum(2, 2)` written as a second, conflicting `Sum(1, 1)`: the entry
    // count still makes the table complete for the census.
    let conflict = tables(3).replace("(= (Sum 2 2) 1)", "(= (Sum 1 1) 0)")
        + " (assert (= (Sum x y) 2)) (check-sat)";
    let cases = [
        (
            tables(3) + " (declare-fun w () Int) (assert (> w (Succ x))) (check-sat)",
            TabledRefusal::Undetermined,
        ),
        (
            tables(3) + " (assert (= z (Succ z))) (check-sat)",
            TabledRefusal::Cycle,
        ),
        (conflict, TabledRefusal::TableConflict),
        (overflowing(), TabledRefusal::Overflow),
    ];
    for (script, reason) in cases {
        let [(answer, outcome)] = run(&script, true)[..] else {
            panic!("one check");
        };
        assert_eq!(
            outcome,
            SmtRouteOutcome::Refused(SmtKernelRefusal::Tabled(reason)),
            "{reason:?}"
        );
        // `run` checked the search's certificate; the search with routing
        // off answers the same.
        assert_eq!(answer, run(&script, false)[0].0, "{reason:?}");
    }
}

#[test]
fn a_workspace_past_the_budget_falls_back_to_the_search() {
    let script = through_z(3);
    let vc = lowered(&script);
    let size = vc.validated_size().expect("valid");
    // Room for the formulas and nothing more.
    let formulas = super::super::formula_bytes(size, vc.terms.len(), 1);
    let mut options = SmtOptions::new(SolveLimits::governed(None));
    options.limits.max_learned_bytes = formulas + 64;
    let mut seen = Vec::new();
    SmtSession::new(options)
        .run_script_with(&script, &mut |c| seen.push((c.answer.ok(), c.plan.outcome)))
        .expect("script runs");
    let refused = SmtKernelRefusal::Tabled(TabledRefusal::Memory);
    assert_eq!(
        seen,
        [(Some(SmtAnswer::Unknown), SmtRouteOutcome::Refused(refused))]
    );
}

#[test]
fn a_model_through_a_guarded_term_is_checked() {
    let script = tables(4)
        + " (assert (= (Sum x y) (ite (< (+ x y) 4) (+ x y) (- (+ x y) 4)))) \
           (assert (= (Sum x y) 3)) (assert (> x 1)) (check-sat)";
    assert_eq!(
        run(&script, true),
        [(SmtAnswer::Sat, SmtRouteOutcome::Kernel(SmtKernel::Tabled))]
    );
}

#[test]
fn a_passed_deadline_answers_unknown_while_enumerating_or_proving() {
    let vc = lowered(&through_z(3));
    let past = Some(std::time::Instant::now());
    let limits = SolveLimits {
        deadline: past,
        ..SolveLimits::default()
    };
    assert!(matches!(
        decide(&vc, limits, size(&vc)),
        Ok(CheckResult::BudgetExceeded { .. })
    ));
    let kernel = Kernel::new(&vc, size(&vc), u64::MAX).expect("read within budget");
    let mut work = Work::new(&kernel);
    let mut stats = CheckStats::default();
    assert!(matches!(
        kernel.enumerate(&mut work, &mut stats, None),
        Outcome::Refuted
    ));
    let proof = Proof::new(&kernel, &mut work, u64::MAX, past).build(&mut stats);
    assert!(matches!(proof, Err(Halt::Deadline)));
}

#[test]
fn a_certificate_past_the_budget_falls_back_to_the_search() {
    let script = through_z(3);
    let vc = lowered(&script);
    let kernel = Kernel::new(&vc, size(&vc), u64::MAX).expect("read within budget");
    // Room for the workspace and one byte of certificate.
    let room = kernel.charged + 1;
    drop(kernel);
    assert!(Kernel::new(&vc, size(&vc), room).is_ok());
    let limits = SolveLimits {
        max_learned_bytes: room,
        ..SolveLimits::default()
    };
    assert_eq!(
        decide(&vc, limits, size(&vc)).err(),
        Some(TabledRefusal::Memory)
    );
    // Through a session the search then runs within the same limits and
    // answers as it does alone. Its own setup reserves more than the
    // kernel's whole certificate on every small script, so here both stop at
    // the budget; the search alone needs tens of megabytes even for a
    // trivial contradiction over many cases.
    let formulas = super::super::formula_bytes(size(&vc), vc.terms.len(), 1);
    let mut options = SmtOptions::new(SolveLimits::governed(None));
    options.limits.max_learned_bytes = formulas + room;
    let alone = run_with(
        &script,
        SmtOptions {
            routing: false,
            ..options
        },
    );
    let mut seen = Vec::new();
    SmtSession::new(options)
        .run_script_with(&script, &mut |c| {
            if let Some(res) = c.result {
                if !matches!(res, CheckResult::BudgetExceeded { .. }) {
                    verify_result(c.vc, res).expect("the certificate checks");
                }
            }
            seen.push((c.answer.ok(), c.plan.outcome));
        })
        .expect("script runs");
    let refused = SmtKernelRefusal::Tabled(TabledRefusal::Memory);
    assert_eq!(
        seen,
        [(Some(alone[0].0), SmtRouteOutcome::Refused(refused))]
    );
}

#[test]
fn a_sum_past_128_bits_is_noted_as_overflow() {
    // Coefficients past the input's validated limits, which only a direct
    // call can give, make the sum overflow rather than read undetermined.
    let entries = [(1, i64::MAX); 4];
    let (val, known) = ([0, i64::MAX], [true, true]);
    let mut flags = Flags::default();
    assert_eq!(weighted_sum(&entries, 0, &val, &known, &mut flags), None);
    assert!(flags.overflow);
    let mut flags = Flags::default();
    assert_eq!(
        weighted_sum(&entries[..1], 0, &val, &known, &mut flags),
        Some(i128::from(i64::MAX) * i128::from(i64::MAX))
    );
    assert!(!flags.overflow);
}

#[test]
fn setup_charges_its_memory_before_allocating_it() {
    // A completed setup allocates no more than it charged.
    let vc = lowered(&through_z(4));
    let (kernel, peak) = ergodis_test_alloc::peak_bytes(|| {
        Kernel::new(&vc, size(&vc), u64::MAX).expect("read within budget")
    });
    assert!(peak as u64 <= kernel.charged, "{peak} > {}", kernel.charged);
    // A table of 60,000 cells past the budget is refused before it is
    // allocated.
    let wide = tables(2) + " (assert (= (Succ 59999) 0)) (check-sat)";
    let vc = lowered(&wide);
    let budget = 100_000;
    let (read, peak) = ergodis_test_alloc::peak_bytes(|| Kernel::new(&vc, size(&vc), budget).err());
    assert_eq!(read, Some(TabledRefusal::Memory));
    assert!((peak as u64) < budget, "{peak}");
}

#[test]
fn formulas_past_the_budget_are_labelled_over_budget() {
    let mut options = SmtOptions::new(SolveLimits::governed(None));
    options.limits.max_learned_bytes = 64;
    let mut seen = Vec::new();
    let _ = SmtSession::new(options).run_script_with(&through_z(3), &mut |c| {
        seen.push((c.answer.is_err(), c.plan.outcome))
    });
    assert_eq!(seen, [(true, SmtRouteOutcome::OverBudget)]);
}

#[test]
fn the_search_route_labels_formulas_past_the_budget_over_budget_too() {
    // A script the census leaves to the search.
    let script = "(declare-fun a () Int) (assert (> a 2)) (check-sat)";
    let mut options = SmtOptions::new(SolveLimits::governed(None));
    options.limits.max_learned_bytes = 64;
    let mut seen = Vec::new();
    let _ = SmtSession::new(options).run_script_with(script, &mut |c| {
        seen.push((c.answer.is_err(), c.plan.outcome))
    });
    assert_eq!(seen, [(true, SmtRouteOutcome::OverBudget)]);
}

/// A hand-built check, past the input's validated limits: `x` ranges over
/// `items`, a conjunct sums four copies of `x * i64::MAX` (past 128 bits
/// when `x = i64::MAX`), `x <= 0` follows it when `refute` is set, and `w`, which
/// nothing determines, is bounded last.
fn overflowing_probe(items: &[i64], refute: bool) -> RefinementVc {
    let atom = |atom: Atom| Formula::Atom { atom };
    let item = |c: i64| match c {
        0 => atom(Atom::Eq { lhs: 1, rhs: 0 }),
        c => Formula::And {
            items: vec![
                atom(Atom::DiffLe {
                    lhs: 1,
                    rhs: 0,
                    bound: c,
                }),
                atom(Atom::DiffLe {
                    lhs: 0,
                    rhs: 1,
                    bound: -c,
                }),
            ],
        },
    };
    let var = |name: &str| TermDef::Var { name: name.into() };
    RefinementVc {
        terms: vec![TermDef::Zero, var("x"), var("w")],
        assumptions: vec![
            Formula::Or {
                items: items.iter().map(|&c| item(c)).collect(),
            },
            atom(Atom::LinearLe {
                terms: vec![(1, i64::MAX); 4],
                bound: 0,
            }),
            if refute {
                atom(Atom::DiffLe {
                    lhs: 1,
                    rhs: 0,
                    bound: 0,
                })
            } else {
                Formula::True
            },
            atom(Atom::DiffLe {
                lhs: 2,
                rhs: 0,
                bound: 5,
            }),
        ],
        goal: Formula::False,
    }
}

#[test]
fn an_overflowing_probe_refuses_as_overflow_only_in_its_own_case() {
    let size = FormulaSize {
        nodes: 16,
        linear_entries: 4,
    };
    let limits = SolveLimits::default();
    // Every case has `x = i64::MAX`: the sum overflows and `w` is open.
    let big = i64::MAX;
    assert_eq!(
        decide(&overflowing_probe(&[big, big], false), limits, size).err(),
        Some(TabledRefusal::Overflow)
    );
    // `x = i64::MAX` overflows but `x <= 0` refutes it; the next case, `x = 0`, is
    // open only through `w`, so its reason must not carry the first case's
    // overflow.
    assert_eq!(
        decide(&overflowing_probe(&[big, 0], true), limits, size).err(),
        Some(TabledRefusal::Undetermined)
    );
}
