#![cfg(feature = "parallel")]

use ergodis_contract::datalog::DATALOG_SCHEMA;
use ergodis_contract::rule_contract::{parse_rules, Fact, Program, Relation};
use ergodis_rules::Demand;

#[test]
fn excessive_thread_request_is_clamped_before_parallel_preparation() {
    assert!(
        std::panic::catch_unwind(|| { std::hint::black_box(usize::MAX) * std::hint::black_box(2) })
            .is_err(),
        "this regression must run with overflow checks enabled"
    );
    let source = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 1 << 19,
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
        facts: (0..1 << 18)
            .map(|value| Fact {
                relation: "seed".to_owned(),
                tuple: vec![value],
                cost: 1,
            })
            .collect(),
        rules: parse_rules("out(x) :- seed(x), seed(x).").unwrap(),
        symmetries: vec![],
    };
    let attempt = std::panic::catch_unwind(|| Demand::builder(source).threads(usize::MAX).build());
    assert!(
        attempt.is_ok(),
        "thread request must be clamped before chunk arithmetic"
    );
    assert!(attempt.unwrap().is_ok());
}
