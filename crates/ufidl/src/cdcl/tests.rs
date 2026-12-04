use super::*;
use crate::verify::verify_result;

fn var(name: &str) -> TermDef {
    TermDef::Var {
        name: name.to_string(),
    }
}

fn app(name: &str, func: &str, args: Vec<u32>) -> TermDef {
    TermDef::App {
        name: name.to_string(),
        func: func.to_string(),
        args,
    }
}

fn diff(lhs: u32, rhs: u32, bound: i64) -> Formula {
    Formula::Atom {
        atom: Atom::DiffLe { lhs, rhs, bound },
    }
}

fn lin(terms: Vec<(u32, i64)>, bound: i64) -> Formula {
    Formula::Atom {
        atom: Atom::LinearLe { terms, bound },
    }
}

#[test]
fn cdcl_avoids_exponential_blowup_on_12_branch_shared_theory_conflict() {
    // 12 independent Boolean disjunctions (2^12 = 4096 paths) plus a shared 2-literal
    // contradiction `x >= 1 /\ x <= 0` that only needs 1 theory-conflict lemma!
    let mut terms = vec![TermDef::Zero, var("x")];
    for k in 0..12 {
        terms.push(var(&format!("b{k}")));
    }
    let mut assumptions = vec![diff(0, 1, -1), diff(1, 0, 0)]; // x >= 1, x <= 0
    for k in 0..12 {
        let bk = (k + 2) as u32;
        assumptions.push(Formula::Or {
            items: vec![diff(bk, 0, 0), diff(0, bk, -1)],
        });
    }
    let vc = RefinementVc {
        terms,
        assumptions,
        goal: Formula::False,
    };
    let res = check_vc_cdcl(&vc, SolveLimits::default()).expect("cdcl succeeds");
    match &res {
        CheckResult::Valid { stats, .. } => {
            assert!(
                stats.idl_runs <= 4,
                "CDCL(T) should learn the 2-literal conflict in <= 4 IDL runs, got {}",
                stats.idl_runs
            );
        }
        other => panic!("expected Valid, got {other:?}"),
    }
    verify_result(&vc, &res).expect("theory lemmas verified");
}

#[test]
fn cdcl_handles_uflia_append_midpoint_and_counterexample() {
    // Append length: len(xs) >= 1, len(ys) >= 1, len(append) == len(xs) + len(ys) => len(append) >= 2
    let vc_valid = RefinementVc {
        terms: vec![
            TermDef::Zero,
            var("xs"),
            var("ys"),
            app("append(xs, ys)", "append", vec![1, 2]),
            app("len(xs)", "len", vec![1]),
            app("len(ys)", "len", vec![2]),
            app("len(append(xs, ys))", "len", vec![3]),
        ],
        assumptions: vec![
            diff(0, 4, -1),
            diff(0, 5, -1),
            lin(vec![(6, 1), (4, -1), (5, -1)], 0),
            lin(vec![(6, -1), (4, 1), (5, 1)], 0),
        ],
        goal: diff(0, 6, -2),
    };
    let r1 = check_vc_cdcl(&vc_valid, SolveLimits::default()).expect("cdcl valid");
    assert!(matches!(r1, CheckResult::Valid { .. }));
    verify_result(&vc_valid, &r1).expect("verified");

    // Invalid VC: 2*x + y <= 10, x >= 0, y >= 0 => x <= 4
    let vc_invalid = RefinementVc {
        terms: vec![TermDef::Zero, var("x"), var("y")],
        assumptions: vec![lin(vec![(1, 2), (2, 1)], 10), diff(0, 1, 0), diff(0, 2, 0)],
        goal: diff(1, 0, 4),
    };
    let r2 = check_vc_cdcl(&vc_invalid, SolveLimits::default()).expect("cdcl invalid");
    assert!(matches!(r2, CheckResult::Invalid { .. }));
    verify_result(&vc_invalid, &r2).expect("counterexample verified");
}
