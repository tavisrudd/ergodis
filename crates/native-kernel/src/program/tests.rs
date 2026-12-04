use super::*;

#[test]
fn forward_uses_shifts_and_assertions_are_checked() {
    let lanes = [[0; 16]; 4];
    let deltas = [0; 32];
    let mut steps = [
        Step {
            op: Op::Input,
            args: [0; 3],
            immediate: 0,
        },
        Step {
            op: Op::Add,
            args: [0; 3],
            immediate: 0,
        },
    ];
    let assertion = [Assertion {
        value: 1,
        mask: 3,
        expected: 2,
    }];
    let footprint = Program::new(&steps, &assertion, &lanes, &deltas)
        .unwrap()
        .footprint()
        .unwrap();
    assert_eq!(footprint.code_bytes % 4096, 0);
    assert_eq!(footprint.scratch_bytes % 4096, 0);
    assert!(footprint.scratch_bytes >= 8192);
    steps[1].args[0] = 1;
    assert!(Program::new(&steps, &[], &lanes, &deltas).is_none());
    steps[1] = Step {
        op: Op::RotateRight,
        args: [0; 3],
        immediate: 32,
    };
    assert!(Program::new(&steps, &[], &lanes, &deltas).is_none());
    assert!(Program::new(&steps[..1], &assertion, &lanes, &deltas).is_none());
    let bad = [Assertion {
        value: 0,
        mask: 1,
        expected: 2,
    }];
    assert!(Program::new(&steps[..1], &bad, &lanes, &deltas).is_none());
}

#[test]
fn every_operation_checks_exactly_its_live_ssa_arguments() {
    let lanes = [[7; 16]; 4];
    let deltas = [3; 32];
    for (op, arity) in [
        (Op::Input, 0),
        (Op::Constant, 0),
        (Op::Add, 2),
        (Op::Sub, 2),
        (Op::Xor, 2),
        (Op::And, 2),
        (Op::RotateRight, 1),
        (Op::ShiftLeft, 1),
        (Op::ShiftRight, 1),
        (Op::Ternary, 3),
    ] {
        let mut args = [u32::MAX; 3];
        args[..arity].fill(0);
        let mut steps = [
            Step {
                op: Op::Input,
                args: [0; 3],
                immediate: 0,
            },
            Step {
                op,
                args,
                immediate: 31,
            },
        ];
        let program = Program::new(&steps, &[], &lanes, &deltas).unwrap();
        assert!(std::ptr::eq(program.steps, &steps));
        assert!(std::ptr::eq(program.lanes, &lanes));
        assert!(std::ptr::eq(program.deltas, &deltas));
        for index in 0..arity {
            steps[1].args[index] = 1;
            assert!(
                Program::new(&steps, &[], &lanes, &deltas).is_none(),
                "{op:?}, argument {index}"
            );
            steps[1].args[index] = 0;
        }
    }
    let empty = Program::new(&[], &[], &lanes, &deltas)
        .unwrap()
        .footprint()
        .unwrap();
    assert_eq!(empty.planner_bytes, 0);
    assert_eq!(empty.code_bytes, 8192);
    assert_eq!(empty.scratch_bytes, 12288);
}
