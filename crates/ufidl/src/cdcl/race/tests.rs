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

fn limit(branches_explored: u32) -> Ended {
    stopped(branches_explored, UnknownReason::Capacity)
}

fn stopped(branches_explored: u32, reason: UnknownReason) -> Ended {
    let stats = CheckStats {
        branches_explored,
        ..CheckStats::default()
    };
    Ended::new(CheckResult::BudgetExceeded { stats }, reason)
}

fn model(branches_explored: u32) -> Ended {
    Ended {
        result: CheckResult::Invalid {
            model: crate::contract::ModelCertificate::narrow(vec![0]),
            stats: CheckStats {
                branches_explored,
                ..CheckStats::default()
            },
        },
        unknown: None,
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
    let other = Control::new(None);
    let quiet = CancelOnPanic(&other);
    drop(quiet);
    assert!(
        !other.cancelled(),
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
    assert!(other.cancelled());
}

#[test]
fn a_panicking_second_search_stops_the_first_and_panics_the_caller() {
    let turns = Turns::new([COMPLETE_WEIGHTS, EARLY_WEIGHTS], u64::MAX);
    let work = |decisions| Work {
        decisions,
        pivot_work: 0,
        congruence_steps: 0,
        learned: 0,
        bytes: 0,
    };
    let early_work = |pivot_work| Work {
        pivot_work,
        ..work(0)
    };
    let first_stopped = AtomicBool::new(false);
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        take_turns(&turns, |i| {
            if i == 1 {
                // Finish the probe, wait for the turn to come back after
                // the first search's head start, then fail.
                assert!(turns
                    .turn(1, early_work(PROBE.div_ceil(EARLY_WEIGHTS.pivot_work)))
                    .is_some());
                panic!("the second search fails");
            }
            // The first search works until it is told to stop; the bound
            // turns a hang into a failure.
            for d in 1..1_000_000u32 {
                if turns.turn(0, work(d)).is_none() {
                    first_stopped.store(true, Ordering::Relaxed);
                    return Ok(limit(0));
                }
            }
            panic!("the first search was never stopped");
        })
    }));
    let panic = outcome.expect_err("the caller panics");
    assert_eq!(
        panic.downcast_ref::<&str>(),
        Some(&"the second search of a portfolio panicked")
    );
    assert!(first_stopped.load(Ordering::Relaxed));
}

#[test]
fn the_schedule_probes_early_then_gives_complete_a_head_start_then_shares() {
    let open = [true, true];
    assert_eq!(next_arm([0, 0], open), 1);
    assert_eq!(next_arm([0, PROBE - 1], open), 1);
    assert_eq!(next_arm([0, PROBE], open), 0);
    assert_eq!(next_arm([HEAD_START - 1, PROBE], open), 0);
    // After the head start, early congruence does SHARE units for each.
    assert_eq!(next_arm([HEAD_START + 10, PROBE], open), 1);
    assert_eq!(next_arm([HEAD_START + 10, PROBE + 10 * SHARE - 1], open), 1);
    assert_eq!(next_arm([HEAD_START + 10, PROBE + 10 * SHARE], open), 0);
    // A closed arm never has the turn.
    assert_eq!(next_arm([0, 0], [true, false]), 0);
    assert_eq!(next_arm([u64::MAX, 0], [false, true]), 1);
}

#[test]
fn reaching_the_shared_ceiling_drops_early_congruence() {
    let turns = Turns::new([COMPLETE_WEIGHTS, EARLY_WEIGHTS], 1000);
    let work = |bytes| Work {
        decisions: 0,
        pivot_work: 0,
        congruence_steps: 0,
        learned: 0,
        bytes,
    };
    assert!(!turns.start(1));
    // Early congruence keeps its probe turn while under the ceiling.
    assert!(turns.turn(1, work(400)).is_some());
    // Complete congruence's bytes bring the sum to the ceiling: early
    // congruence is dropped and complete congruence keeps the turn.
    turns.finish(1, false);
    let turns = Turns::new([COMPLETE_WEIGHTS, EARLY_WEIGHTS], 1000);
    assert!(turns.turn(1, work(400)).is_some());
    {
        let mut state = turns.lock();
        state.holder = 0;
    }
    assert!(turns.turn(0, work(600)).is_some());
    assert!(!turns.lock().open[1]);
    assert!(turns.turn(1, work(400)).is_none(), "a dropped arm stops");
    assert!(
        turns.turn(0, work(700)).is_some(),
        "complete congruence goes on alone"
    );
}

/// Each arm's solo result under the portfolio's limits.
fn alone(vc: &RefinementVc, i: usize) -> CheckResult {
    let base = CdclOptions::default();
    check_vc_cdcl_with(vc, limits(), arms(base)[i]).expect("solves")
}

#[test]
fn a_portfolio_gives_the_answering_arm_its_solo_result_the_same_way_each_run() {
    for vc in [pigeons(7, false), pigeons(6, true), hard_unless_early(11)] {
        let (Ended { result: done, .. }, report) =
            check_vc_cdcl_portfolio(&vc, limits(), CdclOptions::default(), false).expect("runs");
        verify_result(&vc, &done).expect("certificate verifies");
        let mode = report.answered.expect("an arm answers");
        let i = usize::from(mode == CongruenceMode::Early);
        assert_eq!(done, alone(&vc, i));
        assert_eq!(report.arms[i], done.stats());
        let (again, report_again) =
            check_vc_cdcl_portfolio(&vc, limits(), CdclOptions::default(), false).expect("runs");
        assert_eq!(
            (again.result, report_again.answered, report_again.arms),
            (done, report.answered, report.arms)
        );
    }
}

#[test]
fn early_congruence_answering_in_its_probe_leaves_complete_congruence_unbuilt() {
    let vc = hard_unless_early(11);
    let (done, report) =
        check_vc_cdcl_portfolio(&vc, limits(), CdclOptions::default(), false).expect("runs");
    verify_result(&vc, &done.result).expect("certificate verifies");
    assert_eq!(report.answered, Some(CongruenceMode::Early));
    assert_eq!(report.arms[0], CheckStats::default(), "{report:?}");
}

#[test]
fn a_portfolio_arm_at_a_limit_leaves_the_other_to_go_on() {
    // Early congruence runs out of decisions in its probe on a pigeonhole
    // it cannot refute quickly; complete congruence then answers alone.
    let vc = pigeons(6, true);
    let solo_complete = alone(&vc, 0);
    let tight = SolveLimits {
        max_branches: solo_complete.stats().branches_explored + 1,
        ..limits()
    };
    let (done, report) =
        check_vc_cdcl_portfolio(&vc, tight, CdclOptions::default(), false).expect("runs");
    verify_result(&vc, &done.result).expect("certificate verifies");
    assert!(report.answered.is_some(), "{report:?}");
    // An invalid input is an error, as for one search.
    let invalid = RefinementVc {
        terms: vec![TermDef::Zero],
        assumptions: vec![Formula::Atom {
            atom: Atom::Eq { lhs: 0, rhs: 9 },
        }],
        goal: Formula::False,
    };
    check_vc_cdcl_portfolio(&invalid, limits(), CdclOptions::default(), false)
        .expect_err("invalid input");
}

#[test]
fn diversification_epochs_use_only_portfolio_counted_work() {
    let turns = Turns::new([COMPLETE_WEIGHTS, EARLY_WEIGHTS], u64::MAX);
    turns.finish(1, false);
    let control = Control::new(Some((&turns, 0)));
    let mut work = Work {
        decisions: (EPOCH_WORK[0].div_ceil(COMPLETE_WEIGHTS.decision) - 1) as u32,
        pivot_work: 0,
        congruence_steps: 0,
        learned: 0,
        bytes: 0,
    };
    assert_eq!(control.turn(work), Some(None));
    work.decisions += 1;
    assert_eq!(control.turn(work), Some(NonZeroU64::new(1)));
    assert_eq!(control.turn(work), Some(None), "an epoch is offered once");
    work.decisions = (5 * EPOCH_WORK[0]).div_ceil(COMPLETE_WEIGHTS.decision) as u32;
    assert_eq!(control.turn(work), Some(NonZeroU64::new(5)));
    assert_eq!(
        control.turn(work),
        Some(None),
        "a jump offers only the highest epoch once"
    );
    assert_eq!(
        Control::new(None).turn(work),
        Some(None),
        "races keep their order"
    );
    turns.finish(0, true);
    work.decisions *= 2;
    assert_eq!(control.turn(work), None, "stopping takes precedence");

    let turns = Turns::new([COMPLETE_WEIGHTS, EARLY_WEIGHTS], u64::MAX);
    turns.finish(0, false);
    let control = Control::new(Some((&turns, 1)));
    work.decisions = 0;
    work.pivot_work = EPOCH_WORK[1].div_ceil(EARLY_WEIGHTS.pivot_work) - 1;
    assert_eq!(control.turn(work), Some(None));
    work.pivot_work += 1;
    assert_eq!(control.turn(work), Some(NonZeroU64::new(1)));
    assert_eq!(control.turn(work), Some(None));
}

#[test]
fn an_epoch_waits_for_its_arms_turn_before_being_delivered() {
    let turns = Turns::new([COMPLETE_WEIGHTS, EARLY_WEIGHTS], u64::MAX);
    let work = Work {
        decisions: 0,
        pivot_work: EPOCH_WORK[1].div_ceil(EARLY_WEIGHTS.pivot_work),
        congruence_steps: 0,
        learned: 0,
        bytes: 0,
    };
    let (send, receive) = mpsc::sync_channel(1);
    thread::scope(|scope| {
        let turns = &turns;
        scope.spawn(move || {
            let _finish = FinishOnPanic(turns, 1);
            assert!(!turns.start(1));
            let first = turns.turn(1, work);
            let repeated = turns.turn(1, work);
            send.send((first, repeated)).unwrap();
        });
        let _finish = FinishOnPanic(turns, 0);
        assert!(!turns.start(0));
        assert_eq!(turns.lock().epochs[1], NonZeroU64::new(1));
        assert!(
            receive.try_recv().is_err(),
            "early still waits for its turn"
        );
        turns.finish(0, false);
        assert_eq!(
            receive.recv().unwrap(),
            (Some(NonZeroU64::new(1)), Some(None))
        );
    });
}

#[test]
fn a_single_arm_keeps_short_solo_results() {
    let options = CdclOptions::default();
    let mut sat = pigeons(5, false);
    sat.assumptions.pop();
    for (vc, limits, answered) in [
        (pigeons(5, false), limits(), Some(CongruenceMode::Complete)),
        (sat, limits(), Some(CongruenceMode::Complete)),
        (
            pigeons(5, false),
            SolveLimits {
                max_branches: 0,
                ..limits()
            },
            None,
        ),
    ] {
        let turns = Turns::new([COMPLETE_WEIGHTS, EARLY_WEIGHTS], u64::MAX);
        let control = Control::new(Some((&turns, 0)));
        let start = Some(Instant::now());
        let (done, report) =
            without_second_thread(&vc, limits, options, &turns, &control, start).unwrap();
        let elapsed = elapsed_ns(start);
        let expected = check_vc_cdcl_with(&vc, limits, options).unwrap();
        assert_eq!(done.result, expected);
        assert_eq!(report.answered, answered);
        assert_eq!(report.arms, [expected.stats(), CheckStats::default()]);
        assert!(report.thread_ns <= elapsed);
        assert_eq!(turns.lock().epochs, [None; 2]);
    }
}

#[test]
fn diversified_searches_replay_refutations_and_models() {
    let mut sat = pigeons(7, false);
    let escape = sat.terms.len() as u32;
    sat.terms.push(TermDef::Var {
        name: "escape".into(),
    });
    let hard = Formula::And {
        items: std::mem::take(&mut sat.assumptions),
    };
    sat.assumptions.push(Formula::Or {
        items: vec![
            Formula::Not {
                inner: Box::new(Formula::Atom {
                    atom: Atom::DiffLe {
                        lhs: escape,
                        rhs: 0,
                        bound: 0,
                    },
                }),
            },
            hard,
        ],
    });
    let options = CdclOptions::default();
    let bounded = SolveLimits {
        max_branches: 20_000,
        ..limits()
    };
    for (vc, is_sat) in [(pigeons(7, false), false), (sat, true)] {
        let run = || {
            // Accelerate the existing work clock so this bounded fixture
            // reaches epochs without needing billions of instructions.
            let weights = Weights {
                decision: EPOCH_WORK[1],
                pivot_work: 0,
                congruence_step: 0,
                learned: 0,
            };
            let turns = Turns::new([weights; 2], u64::MAX);
            turns.finish(1, false);
            let control = Control::new(Some((&turns, 0)));
            let done = solo(&vc, bounded, options, Some(&control))
                .expect("solves")
                .result;
            assert!(turns.lock().epochs[0].is_some(), "diversification ran");
            done
        };
        let done = run();
        verify_result(&vc, &done).expect("diversified certificate verifies");
        assert!(!matches!(done, CheckResult::BudgetExceeded { .. }));
        assert_eq!(matches!(done, CheckResult::Invalid { .. }), is_sat);
        assert_eq!(run(), done, "epochs repeat the exact result and work");
        let plain = check_vc_cdcl_with(&vc, bounded, options).expect("solo solves");
        assert_ne!(done.stats(), plain.stats(), "the restart hook must run");
    }
}

#[test]
fn a_race_has_a_reason_only_when_both_searches_stopped_for_it() {
    use UnknownReason::{Capacity, IntegerRange, Memory, NotRecorded, Timeout};
    let arms = arms(CdclOptions::default());
    let reason = |first, second, answered| {
        let outcomes = [Ok(first), Ok(second)];
        let (ended, _) = conclude(arms, outcomes, answered, 7).expect("ok");
        ended.unknown
    };
    for same in [Capacity, IntegerRange, Memory, NotRecorded, Timeout] {
        assert_eq!(reason(stopped(1, same), stopped(2, same), None), Some(same));
    }
    for (first, second) in [
        (Timeout, Memory),
        (Memory, IntegerRange),
        (IntegerRange, Timeout),
        (NotRecorded, Timeout),
        (Timeout, NotRecorded),
    ] {
        let reason = reason(stopped(1, first), stopped(2, second), None);
        assert_eq!(reason, Some(NotRecorded), "{first:?} {second:?}");
    }
    // What stopped the other search is nothing to an answered check.
    assert_eq!(reason(model(1), stopped(2, NotRecorded), Some(0)), None);
    assert_eq!(reason(stopped(1, Memory), model(2), Some(1)), None);
}

#[test]
fn a_dropped_arm_counts_only_when_the_other_had_stopped() {
    use UnknownReason::{IntegerRange, Memory, NotRecorded, Timeout};
    let work = |bytes| Work {
        decisions: 0,
        pivot_work: 0,
        congruence_steps: 0,
        learned: 0,
        bytes,
    };
    let turns = || Turns::new([COMPLETE_WEIGHTS, EARLY_WEIGHTS], 1000);
    // Neither arm was dropped.
    let both = turns();
    assert_eq!(both.reason([Some(Timeout), Some(Timeout)]), Timeout);
    assert_eq!(both.reason([Some(Timeout), Some(Memory)]), NotRecorded);
    // Early congruence was dropped, and the other went on to the deadline.
    let went_on = turns();
    went_on.lock().holder = 0;
    assert!(went_on.turn(0, work(1000)).is_some());
    assert_eq!(went_on.reason([Some(Timeout), Some(NotRecorded)]), Timeout);
    // Complete congruence had stopped, then the ceiling stopped the other.
    let alone = turns();
    alone.finish(0, false);
    assert!(alone.turn(1, work(1000)).is_none());
    assert_eq!(alone.reason([Some(Memory), Some(NotRecorded)]), Memory);
    let reason = alone.reason([Some(IntegerRange), Some(NotRecorded)]);
    assert_eq!(reason, NotRecorded);
}

#[test]
fn two_searches_past_the_deadline_or_the_ceiling_say_so() {
    let vc = pigeons(7, false);
    let past = SolveLimits {
        deadline: Some(Instant::now()),
        ..limits()
    };
    // No room for what a search reserves before it starts.
    let full = SolveLimits {
        max_learned_bytes: 64,
        ..limits()
    };
    let few = SolveLimits {
        max_branches: 1,
        ..limits()
    };
    for (limits, reason) in [
        (past, UnknownReason::Timeout),
        (full, UnknownReason::Memory),
        (few, UnknownReason::Capacity),
    ] {
        let options = CdclOptions::default();
        let (ended, _) = race(&vc, limits, options).expect("runs");
        assert_eq!(ended.unknown, Some(reason));
        let (ended, _) = check_vc_cdcl_portfolio(&vc, limits, options, false).expect("runs");
        assert_eq!(ended.unknown, Some(reason));
    }
}

#[test]
fn a_portfolio_reads_the_clock_only_when_timing_is_on() {
    let vc = pigeons(6, true);
    let (_, report) =
        check_vc_cdcl_portfolio(&vc, limits(), CdclOptions::default(), false).expect("runs");
    assert_eq!(report.thread_ns, 0);
    let (_, report) =
        check_vc_cdcl_portfolio(&vc, limits(), CdclOptions::default(), true).expect("runs");
    assert!(report.thread_ns > 0, "{report:?}");
}
