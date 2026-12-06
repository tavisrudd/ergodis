use super::*;
use crate::cdcl::check_vc_cdcl_with;
use crate::cdcl::tests::pigeons;
use crate::contract::{Atom, Formula, TermDef};
use crate::verify::verify_result;

fn limits() -> SolveLimits {
    SolveLimits::governed_with(Some(1 << 30), None)
}

/// The limits each arm of a race under [`limits`] runs with.
fn arm_limits() -> SolveLimits {
    SolveLimits::governed_with(Some(1 << 29), None)
}

#[test]
fn a_race_gives_the_answering_arm_its_solo_result() {
    for vc in [pigeons(7, false), pigeons(6, true)] {
        let base = CdclOptions::default();
        let (done, report) = check_vc_cdcl_race(&vc, limits(), base).expect("runs");
        verify_result(&vc, &done).expect("certificate verifies");
        let mode = report.answered.expect("an arm answers");
        let i = usize::from(mode != base.congruence);
        let alone = check_vc_cdcl_with(&vc, arm_limits(), arms(base)[i]).expect("solves");
        assert_eq!(done, alone);
        assert_eq!(report.arms[i], done.stats());
        assert!(report.thread_ns > 0, "{report:?}");
    }
}

/// A propositional pigeonhole of `n` pigeons in `n - 1` holes over
/// arithmetic atoms on separate variables, which no search here finishes
/// in reasonable time, beside `x = y` and `f(x) < f(y)`, which early
/// congruence refutes before its first decision.
fn hard_unless_early(n: u32) -> RefinementVc {
    let var = |name: String| TermDef::Var { name };
    let app = |name: &str, arg: u32| TermDef::App {
        name: name.into(),
        func: "f".into(),
        args: vec![arg],
    };
    let mut terms = vec![
        TermDef::Zero,
        var("x".into()),
        var("y".into()),
        app("f(x)", 1),
        app("f(y)", 2),
    ];
    let le = |lhs: u32, rhs: u32, bound: i64| Formula::Atom {
        atom: Atom::DiffLe { lhs, rhs, bound },
    };
    let mut assumptions = vec![
        Formula::Atom {
            atom: Atom::Eq { lhs: 1, rhs: 2 },
        },
        le(3, 4, -1),
    ];
    // Pigeon `p` sits in hole `h` when variable `at(p, h)` is at most 0.
    let at = |p: u32, h: u32| 5 + p * (n - 1) + h;
    for p in 0..n {
        for h in 0..n - 1 {
            terms.push(var(format!("at{p}_{h}")));
        }
        assumptions.push(Formula::Or {
            items: (0..n - 1).map(|h| le(at(p, h), 0, 0)).collect(),
        });
    }
    for h in 0..n - 1 {
        for p in 0..n {
            for q in 0..p {
                assumptions.push(Formula::Or {
                    items: vec![le(0, at(p, h), -1), le(0, at(q, h), -1)],
                });
            }
        }
    }
    RefinementVc {
        terms,
        assumptions,
        goal: Formula::False,
    }
}

#[test]
fn a_race_cancels_the_arm_that_has_not_answered() {
    let vc = hard_unless_early(11);
    // The deadline only bounds this test if cancellation is broken.
    let timeout = std::time::Duration::from_secs(120);
    let limits = SolveLimits::governed_with(Some(1 << 30), Some(timeout));
    let start = Instant::now();
    let (done, report) = check_vc_cdcl_race(&vc, limits, CdclOptions::default()).expect("runs");
    verify_result(&vc, &done).expect("certificate verifies");
    assert_eq!(report.answered, Some(CongruenceMode::Early));
    assert_eq!(report.arms[1].branches_explored, 0, "{report:?}");
    assert!(
        start.elapsed() < timeout / 4,
        "the complete-assignment arm ran on after the answer: {report:?}"
    );
}

#[test]
fn branch_and_pivot_limits_apply_to_each_arm() {
    let vc = pigeons(7, false);
    let tight = SolveLimits {
        max_branches: 10,
        ..limits()
    };
    let (done, report) = check_vc_cdcl_race(&vc, tight, CdclOptions::default()).expect("runs");
    assert!(matches!(done, CheckResult::BudgetExceeded { .. }));
    assert_eq!(report.answered, None);
    // Each arm stops at its own eleventh decision: twenty-two between them.
    for arm in report.arms {
        assert_eq!(arm.branches_explored, 11);
    }
    let few_pivots = SolveLimits {
        max_simplex_pivots: 5,
        ..limits()
    };
    let (done, report) = check_vc_cdcl_race(&vc, few_pivots, CdclOptions::default()).expect("runs");
    assert!(matches!(done, CheckResult::BudgetExceeded { .. }));
    for arm in report.arms {
        assert!((5..=6).contains(&arm.simplex_pivots), "{report:?}");
    }
}

fn limit(branches_explored: u32) -> CheckResult {
    CheckResult::BudgetExceeded {
        stats: CheckStats {
            branches_explored,
            ..CheckStats::default()
        },
    }
}

fn model(branches_explored: u32) -> CheckResult {
    CheckResult::Invalid {
        model: crate::contract::ModelCertificate { values: vec![0] },
        stats: CheckStats {
            branches_explored,
            ..CheckStats::default()
        },
    }
}

#[test]
fn an_error_from_either_arm_is_the_races_error_even_beside_an_answer() {
    let arms = arms(CdclOptions::default());
    let broken = || Err(UfidlError("a broken invariant".into()));
    for (outcomes, first) in [
        ([Ok(model(3)), broken()], Some(0)),
        ([broken(), Ok(model(3))], Some(1)),
        ([broken(), Ok(limit(3))], Some(0)),
        ([broken(), broken()], Some(1)),
    ] {
        let e = conclude(arms, outcomes, first, 7).expect_err("the error surfaces");
        assert_eq!(e, UfidlError("a broken invariant".into()));
    }
    // An invalid input fails both searches of a real race.
    let invalid = RefinementVc {
        terms: vec![TermDef::Zero],
        assumptions: vec![Formula::Atom {
            atom: Atom::Eq { lhs: 0, rhs: 9 },
        }],
        goal: Formula::False,
    };
    check_vc_cdcl_race(&invalid, limits(), CdclOptions::default()).expect_err("invalid input");
}

#[test]
fn a_race_reports_both_arms_whoever_answers_and_when_neither_does() {
    let arms = arms(CdclOptions::default());
    let (done, report) = conclude(arms, [Ok(limit(40)), Ok(model(3))], Some(1), 7).expect("ok");
    assert_eq!(done, model(3));
    assert_eq!(report.answered, Some(CongruenceMode::Early));
    assert_eq!(report.arms.map(|s| s.branches_explored), [40, 3]);
    assert_eq!(report.thread_ns, 7);
    let (done, report) = conclude(arms, [Ok(limit(40)), Ok(limit(50))], None, 7).expect("ok");
    assert_eq!(done, limit(40));
    assert_eq!(report.answered, None);
    assert_eq!(report.arms.map(|s| s.branches_explored), [40, 50]);
}

#[test]
fn an_arm_at_a_limit_leaves_the_other_to_answer() {
    // The complete-assignment arm cannot finish the pigeonhole and stops
    // at its decision limit; early congruence answers without a decision.
    let vc = hard_unless_early(11);
    let tight = SolveLimits {
        max_branches: 50,
        ..limits()
    };
    let (done, report) = check_vc_cdcl_race(&vc, tight, CdclOptions::default()).expect("runs");
    verify_result(&vc, &done).expect("certificate verifies");
    assert_eq!(report.answered, Some(CongruenceMode::Early));
    assert_eq!(report.arms.map(|s| s.branches_explored), [51, 0]);
}

/// The least power of two of learned bytes with which `options` alone
/// answers `vc`.
fn least_ceiling(vc: &RefinementVc, options: CdclOptions) -> u64 {
    (10..40)
        .map(|k| 1u64 << k)
        .find(|&bytes| {
            let limits = SolveLimits::governed_with(Some(bytes), None);
            let limits = SolveLimits {
                max_learned_bytes: bytes,
                ..limits
            };
            let done = check_vc_cdcl_with(vc, limits, options).expect("runs");
            !matches!(done, CheckResult::BudgetExceeded { .. })
        })
        .expect("some ceiling is enough")
}

#[test]
fn each_arm_holds_half_of_the_learned_memory_ceiling() {
    let vc = pigeons(7, false);
    let [first, second] = arms(CdclOptions::default());
    let needs = [least_ceiling(&vc, first), least_ceiling(&vc, second)];
    let with = |bytes: u64| {
        let limits = SolveLimits {
            max_learned_bytes: bytes,
            ..limits()
        };
        check_vc_cdcl_race(&vc, limits, CdclOptions::default()).expect("runs")
    };
    // Half of the smaller need is too little for either arm.
    let (done, report) = with(needs[0].min(needs[1]));
    assert!(
        matches!(done, CheckResult::BudgetExceeded { .. }),
        "{needs:?}"
    );
    assert_eq!(report.answered, None);
    // Twice the larger need gives each arm what it needs alone.
    let (done, _) = with(2 * needs[0].max(needs[1]));
    verify_result(&vc, &done).expect("certificate verifies");
}

#[test]
fn a_panicking_arm_cancels_the_other() {
    let other = AtomicBool::new(false);
    let quiet = CancelOnPanic(&other);
    drop(quiet);
    assert!(
        !other.load(Ordering::Relaxed),
        "an arm that ends normally cancels nothing"
    );
    let joined = thread::scope(|scope| {
        scope
            .spawn(|| {
                let _cancel_other = CancelOnPanic(&other);
                panic!("an arm fails");
            })
            .join()
    });
    assert!(joined.is_err());
    assert!(other.load(Ordering::Relaxed));
}
