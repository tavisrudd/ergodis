use super::*;
use crate::smtlib::SmtSession;

/// The signature of `script`'s assertions, lowered without `check-sat`.
fn signature(script: &str) -> u16 {
    let mut sess = SmtSession::default();
    sess.run_script(script).expect("script lowers");
    sess.census.signature().0
}

fn has(script: &str, bits: u16) -> bool {
    signature(script) & bits == bits
}

#[test]
fn declarations_settle_their_bits() {
    assert_eq!(signature("(declare-const x Int)"), 0);
    assert!(has("(declare-sort U 0)", bit::SORT));
    assert!(has("(define-fun two () Int 2)", bit::MACRO));
    assert!(has("(declare-const p Bool)", bit::BOOLSYM));
    assert!(has("(declare-fun f (Int) Bool)", bit::BOOLSYM));
    assert!(has("(declare-fun f (Int Int) Int)", bit::NONUNARY));
    assert!(!has("(declare-fun f (Int) Int)", bit::NONUNARY));
}

#[test]
fn a_failed_command_leaves_no_trace_in_the_census() {
    let mut sess = SmtSession::default();
    sess.run_script("(declare-fun g (Int) Int) (declare-const x Int) (assert (= (g 0) 1))")
        .expect("lowers");
    let before = sess.census.signature();
    // The undeclared function comes after a table entry, an application of
    // constants, a Boolean `ite` and a wide literal in the same assertion.
    let failed = "(assert (and (= (g 1) 0) (ite (< x 1) (< x 2) (< x 3)) \
                  (<= x 100000000000000000000) (missing x)))";
    assert!(sess.run_script(failed).is_err());
    assert_eq!(sess.census.signature(), before);
    // A declaration that fails leaves no table slot.
    assert!(sess.run_script("(declare-fun g (Int) Int)").is_err());
    sess.run_script("(assert (= (g 1) 0))").expect("lowers");
    assert_eq!(sess.census.signature().0 & bit::ALLTABLED, bit::ALLTABLED);
}

#[test]
fn global_declarations_outlive_pop_in_the_census() {
    let mut sess = SmtSession::default();
    sess.run_script(
        "(set-option :global-declarations true) (push 1) (declare-const p Bool) (pop 1)",
    )
    .expect("runs");
    assert_eq!(sess.census.signature().0 & bit::BOOLSYM, bit::BOOLSYM);
    let mut scoped = SmtSession::default();
    scoped
        .run_script("(push 1) (declare-const p Bool) (pop 1)")
        .expect("runs");
    assert_eq!(scoped.census.signature().0 & bit::BOOLSYM, 0);
}

#[test]
fn applications_and_ite_set_their_first_occurrence_bits() {
    let decl = "(declare-fun f (Int) Int) (declare-const x Int) (declare-const p Bool)";
    assert!(has(&format!("{decl} (assert (= (f 3) x))"), bit::CONSTAPP));
    assert!(!has(&format!("{decl} (assert (= (f x) 3))"), bit::CONSTAPP));
    assert!(has(
        &format!("{decl} (assert (ite p (< x 1) (> x 2)))"),
        bit::ITEBOOL
    ));
    assert!(!has(
        &format!("{decl} (assert (= x (ite p 1 2)))"),
        bit::ITEBOOL
    ));
}

#[test]
fn a_false_top_level_conjunct_sets_topfalse() {
    let decl = "(declare-const x Int)";
    assert!(has(
        &format!("{decl} (assert (and (< x 3) false))"),
        bit::TOPFALSE
    ));
    assert!(!has(
        &format!("{decl} (assert (or (< x 3) false))"),
        bit::TOPFALSE
    ));
}

#[test]
fn complete_tables_over_a_small_domain_set_alltabled_and_smalldom() {
    let mut s = String::from("(declare-fun g (Int Int) Int) (declare-const x Int)");
    for a in 0..3 {
        for b in 0..3 {
            s += &format!(" (assert (= (g {a} {b}) {}))", (a + b) % 3);
        }
    }
    s += " (assert (or (= x 0) (= x 1) (= x 2)))";
    assert!(has(&s, bit::ALLTABLED | bit::SMALLDOM));
    // One entry short of complete.
    let short = s.replacen(" (assert (= (g 0 0) 0))", "", 1);
    assert!(!has(&short, bit::ALLTABLED));
    assert!(has(&short, bit::SMALLDOM));
}

#[test]
fn a_large_domain_product_clears_smalldom() {
    let mut s = String::from("(declare-const x Int) (declare-const y Int)");
    for v in ["x", "y"] {
        let items: String = (0..65).map(|c| format!(" (= {v} {c})")).collect();
        s += &format!(" (assert (or{items}))");
    }
    assert!(!has(&s, bit::SMALLDOM));
}

#[test]
fn permutation_constraints_set_the_finite_bits() {
    let mut s = String::from("(declare-fun h (Int) Int)");
    let vars = ["a", "b", "c"];
    for v in vars {
        s += &format!(" (declare-const {v} Int) (assert (and (<= 0 {v}) (< {v} 4)))");
    }
    s += " (assert (distinct a b c))";
    for v in vars {
        let items: String = vars.iter().map(|w| format!(" (= (h {v}) {w})")).collect();
        s += &format!(" (assert (or{items}))");
    }
    let sig = signature(&s);
    let finite = bit::TERMDOM | bit::VARCLIQUE | bit::ALLBOUNDED;
    assert_eq!(sig & finite, finite, "{sig:#x}");
    // A variable outside the disequalities and bounds clears both.
    let more = format!("{s} (declare-const d Int)");
    assert_eq!(signature(&more) & finite, bit::TERMDOM);
    // An application of variables without a domain clears TERMDOM.
    let undomained = format!("{s} (assert (< (h (+ a 0)) (h b) 9))");
    assert_eq!(signature(&undomained) & finite, finite);
    let open = format!("{s} (declare-fun k (Int) Int) (assert (< (k a) 9))");
    assert_eq!(signature(&open) & bit::TERMDOM, 0);
    // An application first made in a popped scope, or in a failed command,
    // counts again when it is asserted later, so TERMDOM still holds.
    let mut sess = SmtSession::default();
    sess.run_script("(declare-fun h (Int) Int) (declare-const a Int) (declare-const b Int)")
        .expect("lowers");
    sess.run_script("(push 1) (assert (< (h a) 9)) (pop 1)")
        .expect("runs");
    assert!(sess.run_script("(assert (and (< (h b) 9) (foo)))").is_err());
    sess.run_script("(assert (or (= (h a) a) (= (h a) b))) (assert (or (= (h b) a) (= (h b) b)))")
        .expect("lowers");
    assert_eq!(sess.census.signature().0 & bit::TERMDOM, bit::TERMDOM);
}

#[test]
fn pop_restores_the_census_of_the_enclosing_scope() {
    let base = "(declare-const x Int) (assert (< x 3))";
    let mut sess = SmtSession::default();
    sess.run_script(base).expect("lowers");
    let outer = sess.census.signature();
    sess.run_script("(push 2) (declare-sort U 0) (assert false)")
        .expect("lowers");
    assert_ne!(sess.census.signature(), outer);
    sess.run_script("(pop 1)").expect("pops");
    assert_eq!(sess.census.signature(), outer);
    sess.run_script("(push 1) (assert false) (pop 2)")
        .expect("pops");
    assert_eq!(sess.census.signature(), outer);
}

#[test]
fn census_updates_do_not_allocate() {
    let mut census = Census::default();
    let f = census.next_slot();
    census.declare_func(2, Sort::Int);
    for t in 1..=4 {
        census.declare_const(t, Sort::Int);
    }
    // One table entry `f(c, c) = 0` per round.
    let entries: Vec<[LinearExpr; 2]> = (0..100)
        .map(|round| [LinearExpr::term(10 + round, 1), LinearExpr::constant(0)])
        .collect();
    let conjuncts = Formula::And {
        items: vec![
            Formula::Atom {
                atom: Atom::Neq { lhs: 1, rhs: 2 },
            },
            Formula::Atom {
                atom: Atom::DiffLe {
                    lhs: 3,
                    rhs: 0,
                    bound: 7,
                },
            },
            Formula::Or {
                items: vec![
                    Formula::Atom {
                        atom: Atom::Eq { lhs: 4, rhs: 0 },
                    },
                    Formula::And {
                        items: vec![
                            Formula::Atom {
                                atom: Atom::DiffLe {
                                    lhs: 4,
                                    rhs: 0,
                                    bound: 1,
                                },
                            },
                            Formula::Atom {
                                atom: Atom::DiffLe {
                                    lhs: 0,
                                    rhs: 4,
                                    bound: -1,
                                },
                            },
                        ],
                    },
                ],
            },
            Formula::Or {
                items: vec![
                    Formula::Atom {
                        atom: Atom::Eq { lhs: 9, rhs: 1 },
                    },
                    Formula::Atom {
                        atom: Atom::Eq { lhs: 9, rhs: 2 },
                    },
                ],
            },
        ],
    };
    // Each round opens a scope, runs one command that fails and one that
    // succeeds, and closes the scope again.
    let rounds = |census: &mut Census| {
        let outer = census.signature();
        let mut inner = Signature::default();
        for (round, entry) in entries.iter().enumerate() {
            let round = round as u32;
            census.push(1);
            for fails in [true, false] {
                let mark = census.mark();
                let args = Arguments::Constants {
                    largest: round,
                    negative: false,
                };
                census.application(10 + round, f, args);
                census.int_equality(entry);
                census.application(200 + round, f, Arguments::Variables);
                census.bool_ite();
                census.assert(&conjuncts);
                if fails {
                    census.fail(mark);
                } else {
                    census.commit();
                }
            }
            inner = census.signature();
            census.pop(1);
            assert_eq!(census.signature(), outer);
        }
        inner
    };
    // The first pass sizes the scope stack and the trail.
    rounds(&mut census);
    let (sig, events) =
        ergodis_test_alloc::measure_current_thread_allocations(|| rounds(&mut census));
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    assert_eq!(
        sig.0 & (bit::CONSTAPP | bit::ITEBOOL),
        bit::CONSTAPP | bit::ITEBOOL
    );
}
