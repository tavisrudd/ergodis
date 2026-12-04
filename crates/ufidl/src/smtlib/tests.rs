use super::*;

#[test]
fn smtlib_incremental_push_pop_and_get_model() {
    let script = r#"
        ; Incremental QF_UFLIA session with push/pop and get-model
        (set-logic QF_UFLIA)
        (declare-const lo Int)
        (declare-const hi Int)
        (declare-const mid Int)
        (declare-fun len (Int) Int)
        (declare-const xs Int)
        (declare-const ys Int)

        (assert (<= 0 lo))
        (assert (<= lo hi))
        (assert (<= (* 2 mid) (+ lo hi)))
        (assert (<= (+ lo hi) (+ (* 2 mid) 1)))

        ; Check valid midpoint property via push/pop
        (push 1)
        (assert (not (and (<= lo mid) (<= mid hi))))
        (check-sat)
        (pop 1)

        ; Check satisfiable off-by-one query and extract model
        (push 1)
        (assert (= xs ys))
        (assert (= lo hi))
        (check-sat)
        (get-model)
        (pop 1)

        ; Check congruence len(xs) == len(ys)
        (push 1)
        (assert (= xs ys))
        (assert (distinct (len xs) (len ys)))
        (check-sat)
        (pop 1)
        (exit)
    "#;
    let mut sess = SmtSession::default();
    let out = sess.run_script(script).expect("SMT-LIB2 script succeeds");
    assert_eq!(out[0], "unsat");
    assert_eq!(out[1], "sat");
    assert!(out[2].starts_with("(model"));
    assert_eq!(out[3], "unsat");
}
