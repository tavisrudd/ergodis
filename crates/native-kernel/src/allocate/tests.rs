use super::*;
#[test]
fn capacity_exhaustion_is_in_band() {
    let lanes = [[0; 16]; 4];
    let deltas = [0; 32];
    let program = Program::new(&[], &[], &lanes, &deltas).unwrap();
    assert_eq!(
        emit(&program, &mut [0; 16], &mut |_| Ok::<_, ()>(())),
        Ok(None)
    );
}

#[test]
fn emission_checks_capacity_after_writing_and_reports_its_actual_extent() {
    let lanes = [[0; 16]; 4];
    let deltas = [0; 32];
    let steps = [Step {
        op: Op::Input,
        args: [0; 3],
        immediate: 0,
    }];
    let assertions = [Assertion {
        value: 0,
        mask: 1,
        expected: 1,
    }];
    let program = Program::new(&steps, &assertions, &lanes, &deltas).unwrap();
    let mut short = [0xcc; 640];
    assert_eq!(
        emit(&program, &mut short, &mut |_| Ok::<_, ()>(())),
        Ok(None)
    );
    assert!(short.iter().any(|&byte| byte != 0xcc));
    let program = Program::new(&steps, &[], &lanes, &deltas).unwrap();
    let reserved = program.footprint().unwrap().code_bytes;
    let mut image = vec![0xcc; reserved];
    let used = emit(&program, &mut image, &mut |_| Ok::<_, ()>(()))
        .unwrap()
        .unwrap();
    assert!(used < reserved);
    assert!(image[used..].iter().all(|&byte| byte == 0xcc));
}

#[test]
fn next_use_recycles_dying_registers_and_aligned_spill_slots() {
    let lanes = [[0; 16]; 4];
    let deltas = [0; 32];
    // Two more inputs than register groups force exactly two spills.
    let n = GROUPS as u32 + 2;
    let mut steps = vec![
        Step {
            op: Op::Input,
            args: [0; 3],
            immediate: 0
        };
        n as usize
    ];
    for wave in 0..3 {
        for id in wave * n..(wave + 1) * n {
            steps.push(Step {
                op: Op::Add,
                args: [id, id, 0],
                immediate: 0,
            });
        }
    }
    let assertions: Vec<_> = (3 * n..4 * n)
        .map(|value| Assertion {
            value,
            mask: 0,
            expected: 0,
        })
        .collect();
    let program = Program::new(&steps, &assertions, &lanes, &deltas).unwrap();
    let mut bytes = vec![0; program.footprint().unwrap().code_bytes];
    let mut code = Code::<false> {
        steps: &[],
        limit: bytes.len() - 8192,
        constants: bytes.len() - 8192,
        bytes: &mut bytes,
        at: 0,
        cohort: 0,
        phase: 0,
        high: 0,
        exits: 0,
    };
    let mut allocation = Allocation::new(&program, &mut |_| Ok::<_, ()>(()))
        .unwrap()
        .unwrap();
    for (id, step) in steps.iter().enumerate() {
        let dying_register = step
            .inputs()
            .first()
            .map(|&v| allocation.values[v as usize].register);
        code.step(id, step, &mut allocation).unwrap();
        if let Some(r) = dying_register.filter(|&r| r != NONE) {
            assert_eq!(allocation.values[id].register, r);
        }
        // Assertions read each final value right after its step.
        code.checks(id, &program, &mut allocation, &mut |_| Ok::<_, ()>(()))
            .unwrap()
            .unwrap();
        if id == GROUPS {
            assert!(matches!(allocation.source(n - 2, 0), Some(Base(7, 0))));
        }
        if id == GROUPS + 1 {
            let second = (STRIPS * 64) as i32;
            assert!(matches!(allocation.source(n - 1, 0), Some(Base(7, d)) if d == second));
            allocation.free.push(steps.len() as u32);
            let before = code.at;
            assert!(allocation.output(0, &[], &mut code).is_none());
            assert_eq!(code.at, before);
        }

        let resident: Vec<_> = allocation
            .values
            .iter()
            .filter(|v| v.register != NONE)
            .map(|v| v.register)
            .collect();
        for r in resident {
            assert_eq!(
                allocation.values.iter().filter(|v| v.register == r).count(),
                1
            );
        }
    }
    assert!(allocation.slots <= 4);
    assert!(allocation.slots < steps.len() as u32 / 4);
    let (last, next) = (3 * n as usize, 3 * n as usize + 1);
    let head = allocation.values[last].next;
    allocation.values[last].next = allocation.uses.len() as u32;
    assert!(allocation.advance(&[last as u32], steps.len()).is_none());
    allocation.values[last].next = head;
    allocation.values[last].next = NONE;
    allocation.release(&[last as u32]);
    assert!(allocation.source(last as u32, 0).is_none());
    allocation.values[next].register = NONE;
    allocation.values[next].slot = allocation.slots;
    assert!(allocation.source(next as u32, 0).is_none());
}

#[test]
fn header_checks_entry_capacity_before_any_write() {
    let lanes = [[0; 16]; 4];
    let deltas = [0; 32];
    let program = Program::new(&[], &[], &lanes, &deltas).unwrap();
    for limit in 0..ENTRY.len() {
        let mut bytes = [0xcc; 1024];
        let mut code = Code::<false> {
            steps: &[],
            bytes: &mut bytes,
            at: 0,
            limit,
            constants: 128,
            cohort: 0,
            phase: 0,
            high: 0,
            exits: 0,
        };
        assert!(code.head(&program).is_none());
        assert!(bytes.iter().all(|&b| b == 0xcc));
    }
}

pub(super) fn assignment(slot: u32, owner: u32, position: u32) {
    SPILLS.with(|events| {
        if let Some(events) = events.borrow_mut().as_mut() {
            events.push((slot, owner, position));
        }
    });
}

#[test]
fn pressure_spills_the_live_operand_with_the_farthest_future_use() {
    let lanes = [[0; 16]; 4];
    let deltas = [0; 32];
    let mut steps = vec![
        Step {
            op: Op::Input,
            args: [0; 3],
            immediate: 0
        };
        GROUPS
    ];
    steps.push(Step {
        op: Op::Add,
        args: [0, 1, 0],
        immediate: 0,
    });
    let g = GROUPS as u32;
    steps.push(Step {
        op: Op::Add,
        args: [g, 2, 0],
        immediate: 0,
    });
    // Later steps read the inputs in a fixed order, so input 0 has the farthest use.
    for value in (3..GROUPS as u32).chain([1, 0]) {
        steps.push(Step {
            op: Op::Add,
            args: [value, value, 0],
            immediate: 0,
        });
    }
    let assertions: Vec<_> = (g + 1..steps.len() as u32)
        .map(|value| Assertion {
            value,
            mask: 0,
            expected: 0,
        })
        .collect();
    let program = Program::new(&steps, &assertions, &lanes, &deltas).unwrap();
    let mut bytes = vec![0; program.footprint().unwrap().code_bytes];
    let mut code = Code::<false> {
        steps: &[],
        limit: bytes.len() - 4096,
        constants: bytes.len() - 4096,
        bytes: &mut bytes,
        at: 0,
        cohort: 0,
        phase: 0,
        high: 0,
        exits: 0,
    };
    let mut allocation = Allocation::new(&program, &mut |_| Ok::<_, ()>(()))
        .unwrap()
        .unwrap();
    for (id, step) in steps[..GROUPS].iter().enumerate() {
        code.step(id, step, &mut allocation).unwrap();
    }
    let register = allocation.values[0].register;
    let closer = allocation.values[GROUPS - 1].register;
    code.step(GROUPS, &steps[GROUPS], &mut allocation).unwrap();
    assert_eq!(allocation.values[GROUPS].register, register);
    assert_eq!(allocation.values[0].register, NONE);
    assert!(allocation.values[0].next != NONE);
    assert!(matches!(allocation.source(0, 0), Some(Base(7, 0))));
    assert_eq!(allocation.values[GROUPS - 1].register, closer);
}

#[test]
fn full_mask_assertions_compare_without_a_conjunction() {
    let lanes = [[0; 16]; 4];
    let deltas = [0; 32];
    let steps = [Step {
        op: Op::Input,
        args: [0; 3],
        immediate: 0,
    }];
    let emitted = |mask| {
        let assertions = [Assertion {
            value: 0,
            mask,
            expected: 0,
        }];
        let program = Program::new(&steps, &assertions, &lanes, &deltas).unwrap();
        let mut bytes = vec![0; 8192];
        let mut code = Code::<true> {
            steps: &steps,
            limit: 4096,
            constants: 4096,
            bytes: &mut bytes,
            at: 0,
            cohort: 0,
            phase: 0,
            high: 0,
            exits: 0,
        };
        let mut allocation = Allocation::new(&program, &mut |_| Ok::<_, ()>(()))
            .unwrap()
            .unwrap();
        code.step(0, &steps[0], &mut allocation).unwrap();
        allocation.advance(&[0], 1).unwrap();
        let start = code.at;
        code.assertion(code.constant(1), &assertions[0], &allocation)
            .unwrap();
        code.at - start
    };
    // Each strip drops exactly one VPANDD with a broadcast RIP operand.
    let vpandd = encode::vector(V::And, 30, 0, SplatRip(0), None, None)
        .unwrap()
        .len;
    assert_eq!(emitted(0x0fff_ffff) - emitted(u32::MAX), STRIPS * vpandd);
}
