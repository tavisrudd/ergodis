#![cfg(feature = "parallel")]

use ergodis_contract::datalog::{BindingObject, BindingReason, DATALOG_SCHEMA};
use ergodis_contract::rule_contract::{parse_rules, Error, Fact, Program, Relation};
use ergodis_rules::Demand;

fn program(identity: bool) -> Program {
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 32768,
        relations: vec![
            Relation {
                name: "seed".to_owned(),
                arity: 1,
                input: true,
            },
            Relation {
                name: "out".to_owned(),
                arity: 1,
                input: false,
            },
        ],
        facts: (0..16384)
            .map(|value| Fact {
                relation: "seed".to_owned(),
                tuple: vec![value],
                cost: 1,
            })
            .collect(),
        rules: parse_rules(if identity {
            "out(x) :- seed(x). out(x) :- out(x)."
        } else {
            "out(x) :- seed(x)."
        })
        .unwrap(),
        symmetries: vec![],
    }
}

#[test]
fn changed_step_count_cannot_overrun_parallel_exchange() {
    let first = Demand::builder(program(false))
        .max_rows(32768)
        .threads(2)
        .build()
        .unwrap();
    let second = Demand::builder(program(true))
        .max_rows(32768)
        .threads(2)
        .build()
        .unwrap();
    let mut workspace = first.workspace().unwrap();
    let initial = first.evaluate_into(&mut workspace).unwrap();
    let before = first.certificate(&workspace).unwrap();
    let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        second.evaluate_into(&mut workspace)
    }));
    let error = attempt
        .expect("incompatible exchange must not panic")
        .unwrap_err();
    assert!(matches!(error, Error::DatalogBinding(refusal)
        if refusal.object == BindingObject::Workspace
            && refusal.reason == BindingReason::WorkspaceShapeMismatch));
    assert_eq!(first.certificate(&workspace).unwrap(), before);
    assert_eq!(first.evaluate_into(&mut workspace).unwrap(), initial);
    assert_eq!(first.certificate(&workspace).unwrap(), before);
}

#[test]
fn compatible_parallel_steps_accept_changed_facts() {
    let first = Demand::builder(program(false))
        .max_rows(32768)
        .threads(2)
        .build()
        .unwrap();
    let mut changed = program(false);
    for fact in &mut changed.facts {
        fact.tuple[0] *= 2;
    }
    let second = Demand::builder(changed)
        .max_rows(32768)
        .threads(2)
        .build()
        .unwrap();
    let mut reused = first.workspace().unwrap();
    first.evaluate_into(&mut reused).unwrap();
    let mut fresh = second.workspace().unwrap();
    let expected = second.evaluate_into(&mut fresh).unwrap();
    assert_eq!(second.evaluate_into(&mut reused).unwrap(), expected);
    for relation in 0..2 {
        assert_eq!(
            second.rows(&reused, relation).unwrap(),
            second.rows(&fresh, relation).unwrap()
        );
    }
    assert_eq!(
        second.certificate(&reused).unwrap(),
        second.certificate(&fresh).unwrap()
    );
}
