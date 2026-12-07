use super::*;
use crate::contract::{CheckResult, UnsatProof};
use crate::smtlib::{SmtAnswer, SmtPlan, SmtSession};

/// Each check's printed answer, plan, and whether its proof is
/// [`UnsatProof::DirectFalse`], under `options`.
fn checks_with(script: &str, options: SmtOptions) -> Vec<(SmtAnswer, SmtPlan, bool)> {
    let mut seen = Vec::new();
    SmtSession::new(options)
        .run_script_with(script, &mut |c| {
            let direct = matches!(
                c.result,
                Some(CheckResult::Valid {
                    proof: UnsatProof::DirectFalse,
                    ..
                })
            );
            seen.push((c.answer.expect("answered"), c.plan, direct));
        })
        .expect("script runs");
    seen
}

/// [`checks_with`] with routing and lowering simplification both `on` or
/// both off.
fn checks(script: &str, on: bool) -> Vec<(SmtAnswer, SmtPlan, bool)> {
    let options = SmtOptions {
        routing: on,
        simplify: on,
        ..SmtOptions::default()
    };
    checks_with(script, options)
}

/// Two `ite` terms of one condition and equal branch forms, compared.
const SHARED_ITE: &str = "(declare-const v Int) (declare-const w Int) \
     (assert (<= 0 v 3)) (assert (<= 0 w 3)) \
     (assert (distinct (ite (= v w) 1 (+ v v)) (ite (= v w) 1 (* 2 v)))) (check-sat)";

#[test]
fn shared_ite_terms_and_folding_refute_at_lowering_with_a_checked_proof() {
    let [(answer, plan, direct)] = checks(SHARED_ITE, true)[..] else {
        panic!("one check");
    };
    assert_eq!(answer, SmtAnswer::Unsat);
    assert_eq!(plan.class, "constant-false-conjunct");
    assert!(plan.applied && direct);
    // With the plan off the search finds the same answer.
    let [(answer, plan, direct)] = checks(SHARED_ITE, false)[..] else {
        panic!("one check");
    };
    assert_eq!(answer, SmtAnswer::Unsat);
    assert!(!plan.applied && !direct);
}

/// A class that sets every search setting a class can set.
const EVERY_SETTING: Class = Class {
    name: "every-setting",
    priority: 15,
    required: bit::CONSTAPP,
    forbidden: 0,
    settings: Settings {
        route: Route::Search,
        congruence: Some(CongruenceMode::Early),
        race_with_threads: true,
        portfolio: true,
    },
};

#[test]
fn a_pinned_congruence_keeps_simplification_and_the_other_settings() {
    let options = SmtOptions {
        pinned_congruence: true,
        ..SmtOptions::default()
    };
    // Sharing and folding still make the goal false, and the class still
    // refutes it without search.
    let [(answer, plan, direct)] = checks_with(SHARED_ITE, options)[..] else {
        panic!("one check");
    };
    assert_eq!(answer, SmtAnswer::Unsat);
    assert!(plan.applied && direct);
    let chains = &EVERY_SETTING;
    let pinned = route(chains, &options);
    assert_eq!(pinned.search, options.search);
    let parallel = SmtOptions {
        parallel: true,
        ..options
    };
    assert!(route(chains, &parallel).race);
}

#[test]
fn constant_comparisons_fold_to_their_values() {
    let script = "(declare-const x Int) (assert (< x 5)) (push 1) (assert (< 3 2)) (check-sat) \
                  (pop 1) (assert (and (<= 2 2) (distinct 1 2))) (check-sat)";
    let seen = checks(script, true);
    assert_eq!(seen[0].0, SmtAnswer::Unsat);
    assert!(seen[0].2);
    // The false conjunct left with its scope; the true ones fold away.
    assert_eq!(seen[1].0, SmtAnswer::Sat);
    assert_eq!(seen[1].1.signature & bit::TOPFALSE, 0);
}

#[test]
fn shared_ite_terms_stay_valid_after_pop() {
    let script = "(declare-const p Bool) (declare-const x Int) \
                  (push 1) (assert (= x (ite p 4 7))) (check-sat) (pop 1) \
                  (assert (not p)) (assert (= x (+ (ite p 4 7) 1))) (check-sat) (get-model)";
    for on in [true, false] {
        let seen = checks(script, on);
        assert_eq!(seen[0].0, SmtAnswer::Sat);
        assert_eq!(seen[1].0, SmtAnswer::Sat);
    }
}

#[test]
fn a_class_sets_only_the_settings_it_names_and_races_only_with_threads() {
    let caller = SmtOptions::default();
    let general = route(&CLASSES[0], &caller);
    assert_eq!(general.search, caller.search);
    assert_eq!(general.route, Route::Search);
    assert!(!general.race);
    let chains = &EVERY_SETTING;
    let single = route(chains, &caller);
    assert_eq!(single.search.congruence, CongruenceMode::Early);
    assert!(!single.race);
    let parallel = SmtOptions {
        parallel: true,
        ..caller
    };
    assert!(route(chains, &parallel).race);
    let off = SmtOptions {
        routing: false,
        ..parallel
    };
    assert_eq!(route(chains, &off).search, caller.search);
    assert!(!route(chains, &off).race);
    assert_eq!(route(&CLASSES[1], &off).route, Route::Search);
    assert_eq!(route(&CLASSES[1], &caller).route, Route::Refuted);
}

fn name(bits: u16) -> &'static str {
    class(Signature(bits)).name
}

#[test]
fn every_signature_has_a_class_and_the_general_search_takes_the_rest() {
    assert_eq!(name(0), "general");
    assert_eq!(name(bit::SORT), "general");
    assert_eq!(name(bit::SORT | bit::NONUNARY), "general");
    assert_eq!(name(bit::CONSTAPP | bit::ITEBOOL), "general");
    assert_eq!(
        name(bit::WIDE | bit::MACRO | bit::BOOLSYM | bit::NONUNARY | bit::CONSTAPP),
        "general"
    );
    assert!(TABLE.iter().all(|&c| (c as usize) < CLASSES.len()));
}

#[test]
fn each_class_takes_its_cube_and_priority_settles_overlaps() {
    let finite = bit::TERMDOM | bit::VARCLIQUE | bit::ALLBOUNDED;
    let tabled = bit::NONUNARY | bit::CONSTAPP | bit::ALLTABLED | bit::SMALLDOM;
    assert_eq!(name(finite), "bounded-distinct-variables");
    assert_eq!(name(finite | bit::TOPFALSE), "constant-false-conjunct");
    assert_eq!(name(tabled), "tabled-functions-small-domains");
    assert_eq!(name(bit::CONSTAPP), "constant-argument-applications");
    // Tables and permutation traits together: the tabled class outranks.
    assert_eq!(
        name(bit::ALLTABLED | bit::SMALLDOM | finite),
        "tabled-functions-small-domains"
    );
    // A forbidden bit sends a class's cube elsewhere.
    assert_eq!(name(tabled | bit::SORT), "general");
}

#[test]
fn applications_of_constants_take_turns_unless_pinned_or_raced() {
    let class = class(Signature(bit::CONSTAPP));
    let caller = SmtOptions::default();
    let routed = route(class, &caller);
    assert!(routed.portfolio && !routed.race);
    assert_eq!(routed.search, caller.search);
    let pinned = SmtOptions {
        pinned_congruence: true,
        ..caller
    };
    assert!(!route(class, &pinned).portfolio);
    let raced = SmtOptions {
        race: true,
        ..caller
    };
    assert!(!route(class, &raced).portfolio);
    let off = SmtOptions {
        routing: false,
        ..caller
    };
    assert!(!route(class, &off).portfolio);
    for other in CLASSES.iter().filter(|c| c.name != class.name) {
        assert!(!other.settings.portfolio, "{}", other.name);
    }
}

#[test]
fn two_classes_of_equal_priority_sharing_a_signature_fail_the_build() {
    let mut classes = CLASSES;
    classes[2].priority = classes[3].priority;
    // The tabled and permutation cubes overlap where both sets of bits hold.
    let tie = build(&classes).expect_err("equal-priority overlap is refused");
    assert_eq!((tie.first, tie.second), (2, 3));
    assert_eq!(tie.signature & classes[2].required, classes[2].required);
    assert_eq!(tie.signature & classes[3].required, classes[3].required);
    // Disjoint cubes of equal priority build.
    let mut disjoint = CLASSES;
    disjoint[4].priority = disjoint[2].priority;
    disjoint[4].forbidden |= bit::ALLTABLED;
    assert!(build(&disjoint).is_ok());
}

#[test]
fn the_plan_does_not_depend_on_the_order_classes_are_listed() {
    let mut reversed = CLASSES;
    reversed.reverse();
    let other = build(&reversed).expect("builds");
    for s in 0..SIGNATURES {
        let a = CLASSES[TABLE[s] as usize].name;
        let b = reversed[other[s] as usize].name;
        assert_eq!(a, b, "signature {s:#x}");
    }
}

#[test]
fn stopping_the_end_facts_never_changes_the_plan() {
    for s in 0..SIGNATURES as u16 {
        let settled = s & bit::SETTLED;
        // Every value with more settled bits must also not gather.
        if gathers(settled) {
            continue;
        }
        for more in 0..=bit::SETTLED {
            let later = settled | more;
            assert!(!gathers(later), "{later:#x}");
            let base = (s & !bit::END) | later;
            let mut e = 0u16;
            loop {
                assert_eq!(TABLE[(base | e) as usize], TABLE[base as usize]);
                if e == bit::END {
                    break;
                }
                e = e.wrapping_sub(bit::END) & bit::END;
            }
        }
    }
    // Sorts and wide literals settle the general search.
    assert!(!gathers(bit::SORT));
    assert!(!gathers(bit::WIDE));
    assert!(gathers(0));
    assert!(gathers(bit::CONSTAPP | bit::NONUNARY));
}
