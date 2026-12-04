use ergodis_contract::datalog::{BindingObject, BindingReason, DATALOG_SCHEMA};
use ergodis_contract::rule_contract::{parse_rules, Error, Fact, Program, Relation};
use ergodis_rules::Demand;

fn program(reverse: bool) -> Program {
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 1024,
        relations: vec![
            Relation {
                name: "seed".to_owned(),
                arity: 1,
                input: true,
            },
            Relation {
                name: "path".to_owned(),
                arity: 2,
                input: false,
            },
            Relation {
                name: "out".to_owned(),
                arity: 2,
                input: false,
            },
        ],
        facts: vec![
            Fact {
                relation: "seed".to_owned(),
                tuple: vec![1],
                cost: 1,
            },
            Fact {
                relation: "path".to_owned(),
                tuple: vec![1, 2],
                cost: 1,
            },
        ],
        rules: parse_rules(if reverse {
            "path(x,y) :- path(x,y). out(x,z) :- seed(x), path(z,x)."
        } else {
            "path(x,y) :- path(x,y). out(x,z) :- seed(x), path(x,z)."
        })
        .unwrap(),
        symmetries: vec![],
    }
}

#[test]
fn changed_index_mask_cannot_leak_rows_through_reused_workspace() {
    let first = Demand::builder(program(false))
        .max_rows(32)
        .build()
        .unwrap();
    let second = Demand::builder(program(true)).max_rows(32).build().unwrap();
    let mut reused = first.workspace().unwrap();
    let initial = first.evaluate_into(&mut reused).unwrap();
    let before = first.certificate(&reused).unwrap();
    let mut fresh = second.workspace().unwrap();
    second.evaluate_into(&mut fresh).unwrap();
    assert!(second.rows(&fresh, 2).unwrap().is_empty());
    let error = second.evaluate_into(&mut reused).unwrap_err();
    assert!(matches!(error, Error::DatalogBinding(refusal)
        if refusal.object == BindingObject::Workspace
            && refusal.reason == BindingReason::WorkspaceShapeMismatch));
    assert_eq!(first.certificate(&reused).unwrap(), before);
    assert_eq!(first.rows(&reused, 2).unwrap(), &[1, 2]);
    assert_eq!(first.evaluate_into(&mut reused).unwrap(), initial);
    assert_eq!(first.certificate(&reused).unwrap(), before);
}

#[test]
fn compatible_index_layout_accepts_changed_facts() {
    let first = Demand::builder(program(false))
        .max_rows(32)
        .build()
        .unwrap();
    let mut changed = program(false);
    changed.facts[1].tuple = vec![2, 1];
    let second = Demand::builder(changed).max_rows(32).build().unwrap();
    let mut reused = first.workspace().unwrap();
    first.evaluate_into(&mut reused).unwrap();
    let mut fresh = second.workspace().unwrap();
    let expected = second.evaluate_into(&mut fresh).unwrap();
    assert_eq!(second.evaluate_into(&mut reused).unwrap(), expected);
    for relation in 0..3 {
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

#[test]
fn shorter_initial_fact_set_clears_all_previous_index_heads() {
    let mut first_program = program(false);
    first_program.facts.extend([
        Fact {
            relation: "path".to_owned(),
            tuple: vec![5, 6],
            cost: 1,
        },
        Fact {
            relation: "path".to_owned(),
            tuple: vec![7, 8],
            cost: 1,
        },
    ]);
    let mut second_program = program(false);
    second_program.facts[0].tuple = vec![5];
    second_program.facts[1].tuple = vec![1, 9];
    second_program.facts.extend([
        Fact {
            relation: "out".to_owned(),
            tuple: vec![100, 100],
            cost: 1,
        },
        Fact {
            relation: "out".to_owned(),
            tuple: vec![101, 101],
            cost: 1,
        },
    ]);
    let first = Demand::builder(first_program).max_rows(32).build().unwrap();
    let second = Demand::builder(second_program)
        .max_rows(32)
        .build()
        .unwrap();
    let mut reused = first.workspace().unwrap();
    first.evaluate_into(&mut reused).unwrap();
    let mut fresh = second.workspace().unwrap();
    let expected = second.evaluate_into(&mut fresh).unwrap();
    assert_eq!(second.rows(&fresh, 2).unwrap(), &[100, 100, 101, 101]);
    let actual = second.evaluate_into(&mut reused).unwrap();
    for relation in 0..3 {
        assert_eq!(
            second.rows(&reused, relation).unwrap(),
            second.rows(&fresh, relation).unwrap()
        );
    }
    assert_eq!(actual, expected);
    assert_eq!(second.evaluate_into(&mut reused).unwrap(), expected);
    assert_eq!(
        second.certificate(&reused).unwrap(),
        second.certificate(&fresh).unwrap()
    );
}
