use super::small::{GROWN, SPARE};
use super::*;
use crate::contract::{Atom, CheckResult, Formula, RefinementVc, TermDef, UnknownReason};
use crate::solver::SolveLimits;
use crate::test_cnf::XorShift;
use crate::{CongruenceMode, SmtOptions, SmtSession};

/// The answers to `script`, every certificate checked, and the tableaus
/// replaced, with `spare` entries reserved beyond the input's or the usual
/// reserve.
fn answers(script: &str, spare: Option<usize>, congruence: CongruenceMode) -> (Vec<String>, u32) {
    SPARE.set(spare);
    GROWN.set(0);
    let mut options = SmtOptions {
        routing: false,
        pinned_congruence: true,
        ..SmtOptions::new(SolveLimits::governed_with(Some(1 << 30), None))
    };
    options.search.congruence = congruence;
    let out = SmtSession::new(options)
        .run_script_with(script, &mut |check| {
            let result = check.result.expect("a result");
            assert!(
                !matches!(result, CheckResult::BudgetExceeded { .. }),
                "{script}"
            );
            crate::verify_result(check.vc, result).expect("certificate verifies");
        })
        .unwrap_or_else(|e| panic!("{e:?}: {script}"));
    SPARE.set(None);
    (out, GROWN.get())
}

/// A random script over eight constants and a unary function, with checks at
/// changing depths of `push`.
fn random_script(rng: &mut XorShift) -> String {
    let mut script = String::from("(declare-fun f (Int) Int)");
    for i in 0..8 {
        script += &format!("(declare-const x{i} Int)(assert (<= (- 9) x{i} 9))");
    }
    let mut depth = 0;
    for _ in 0..12 {
        let mut term = || match rng.below(4) {
            0 => format!("(f x{})", rng.below(8)),
            _ => format!("x{}", rng.below(8)),
        };
        let (a, b, c) = (term(), term(), term());
        let k = ["(- 2)", "(- 1)", "0", "1", "2", "3"][rng.below(6) as usize];
        let line = match rng.below(9) {
            0 => format!("(assert (not (= {a} {b})))"),
            1 => format!("(assert (or (< {a} {b}) (> {b} (+ {c} {k}))))"),
            2 => format!("(assert (<= (+ {a} {b}) (+ {c} {k})))"),
            3 => format!("(assert (or (= {a} {b}) (< (+ {b} (* 2 {c})) {k})))"),
            4 => format!("(assert (distinct {a} {b} {c}))"),
            5 => format!("(assert (= (+ {a} {k}) {b}))"),
            6 => "(push 1)".to_owned(),
            7 if depth > 0 => "(pop 1)(check-sat)".to_owned(),
            _ => "(check-sat)".to_owned(),
        };
        depth += i32::from(line.starts_with("(push")) - i32::from(line.starts_with("(pop"));
        script += &line;
    }
    script + "(check-sat)"
}

#[test]
fn a_tableau_replaced_during_a_search_gives_the_same_answers() {
    let mut rng = XorShift(0x6007_ab1e_0000_0001);
    let (mut grown, mut sat, mut unsat) = (0, 0, 0);
    for _ in 0..150 {
        let script = random_script(&mut rng);
        for congruence in [CongruenceMode::Complete, CongruenceMode::Early] {
            let (large, never) = answers(&script, None, congruence);
            assert_eq!(never, 0);
            for spare in [0, 12] {
                let (small, times) = answers(&script, Some(spare), congruence);
                assert_eq!(small, large, "{congruence:?} {spare}: {script}");
                grown += times;
            }
            sat += large.iter().filter(|a| *a == "sat").count();
            unsat += large.iter().filter(|a| *a == "unsat").count();
        }
    }
    assert!(grown > 300, "{grown} tableaus replaced");
    assert!(sat > 100 && unsat > 100, "{sat} sat, {unsat} unsat");
}

/// `x1 < x2 < ... < xn`, each as a clause with a second way out, so that the
/// search asserts one difference at a time.
fn chain(n: u32) -> RefinementVc {
    let mut terms = vec![TermDef::Zero];
    terms.extend((1..=n).map(|i| TermDef::Var {
        name: format!("x{i}"),
    }));
    let diff = |lhs, rhs, bound| Formula::Atom {
        atom: Atom::DiffLe { lhs, rhs, bound },
    };
    RefinementVc {
        terms,
        assumptions: (1..n)
            .map(|i| Formula::Or {
                items: vec![diff(i, i + 1, -1), diff(i + 1, i, -4)],
            })
            .collect(),
        goal: Formula::False,
    }
}

#[test]
fn a_larger_tableau_is_charged_before_it_is_reserved() {
    let vc = chain(60);
    let end = |ceiling| {
        SPARE.set(Some(100));
        GROWN.set(0);
        let limits = SolveLimits {
            max_learned_bytes: ceiling,
            ..SolveLimits::governed_with(None, None)
        };
        let ended = crate::cdcl::single(&vc, limits, crate::CdclOptions::default());
        SPARE.set(None);
        (ended.expect("no internal error"), GROWN.get())
    };
    let (ended, grown) = end(1 << 30);
    assert!(matches!(ended.result, CheckResult::Invalid { .. }));
    assert!(grown > 0);
    crate::verify_result(&vc, &ended.result).expect("model verifies");
    // The first tableau fits, with a little for the search, and a second does
    // not.
    let mut table = AtomTable::new();
    crate::cnf::encode_vc(&vc, &mut table, |_, _| {});
    SPARE.set(Some(100));
    let first = Tableau::new(vc.terms.len(), &table)
        .expect("tableau")
        .reserved_bytes() as u64;
    let (ended, grown) = end(first + (1 << 20));
    assert_eq!(ended.unknown, Some(UnknownReason::Memory));
    assert_eq!(grown, 0);
}

#[test]
fn a_grown_tableau_grows_again_only_when_it_filled_quickly() {
    let table = AtomTable::new();
    let mut t = Tableau::new(3, &table).expect("tableau");
    assert!(!t.can_grow(), "nothing was refused");
    t.pivot_work = u64::MAX / 2;
    t.no_room = true;
    assert!(t.can_grow(), "the first time whatever the work");
    for _ in 0..3 {
        t.grow(&table, |_| true).expect("a larger tableau");
        assert!(!t.can_grow(), "a new tableau has refused nothing");
        t.no_room = true;
        // Only the rewrites since the tableau was built count.
        t.pivot_work += REWRITES_PER_ENTRY * t.rows.slots() as u64;
        assert!(t.can_grow());
        t.pivot_work += 1;
        assert!(!t.can_grow());
    }
}

#[test]
fn a_larger_tableau_asks_for_the_bytes_it_then_holds() {
    // Differences, which add the lists of a repair, and a search that has
    // added forms of more terms since the first tableau was built.
    let mut table = AtomTable::new();
    for x in 1..40 {
        table.intern(Atom::DiffLe {
            lhs: x,
            rhs: x + 1,
            bound: -1,
        });
    }
    for (long, wide) in [(false, false), (true, false), (false, true)] {
        let mut t = Tableau::new(42, &table).expect("tableau");
        if wide {
            t.prepare_wide();
        }
        for k in 2..if long { 3_000 } else { 2 } {
            table.intern(Atom::LinearLe {
                terms: (1..=12).map(|x| (x, 1 + (k * i64::from(x)) % 97)).collect(),
                bound: k,
            });
        }
        let mut asked = 0;
        let admit = |bytes| {
            asked = bytes;
            true
        };
        t.grow(&table, admit).expect("a larger tableau");
        assert_eq!(asked, t.reserved_bytes());
        // A refusal comes before any table is allocated: what is left are the
        // forms, sorted to count them.
        let forms = asked / 8;
        let (refused, peak) = ergodis_test_alloc::peak_bytes(|| t.grow(&table, |_| false));
        assert_eq!(refused, Err(Unbuilt::Memory));
        assert!(peak < forms, "{peak} of {asked} bytes");
    }
}

#[test]
fn room_doubles_up_to_the_worst_case_and_the_index_range() {
    let room = |n, forms, entries, doublings| Room::new(n, forms, entries, doublings);
    let first = room(1294, 1293, 2586, 0).expect("fits");
    // 8 rows per term are more than 4,096.
    assert_eq!((first.extra_rows, first.rows), (10_352, 11_645));
    assert_eq!(first.slots, 1 << 20);
    let second = room(1294, 1293, 2586, 1).expect("fits");
    assert_eq!((second.extra_rows, second.slots), (20_704, 1 << 21));
    // Ten terms in each of 4,096 rows are the worst case.
    assert_eq!(room(10, 0, 0, 0).expect("fits").slots, 40_960);
    assert_eq!(room(1 << 20, 0, 0, 10).expect("fits").slots, 1 << 30);
    assert_eq!(room(1 << 20, 0, 0, 11), None);
    assert_eq!(room(2, 0, 0, 64), None);
}
