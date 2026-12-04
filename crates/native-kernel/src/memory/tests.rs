use super::*;
use std::{
    cell::{Cell, RefCell},
    os::unix::process::ExitStatusExt,
    process::Command,
};

const B: usize = crate::Scan::BLOCKS;
thread_local! {
    static MAPPING_CALLS: Cell<usize> = const { Cell::new(0) };
    static BASES: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    static FAIL_PROTECTION: Cell<Option<usize>> = const { Cell::new(None) };
    static LAST_ADDRESS: Cell<usize> = const { Cell::new(0) };
}
pub(super) fn mapping_call() {
    MAPPING_CALLS.set(MAPPING_CALLS.get() + 1);
}
pub(super) fn protection(base: *mut u8, flags: i32) -> i32 {
    LAST_ADDRESS.set(base as usize);
    BASES.with(|v| v.borrow_mut().push(base as usize));
    match FAIL_PROTECTION.get() {
        Some(0) => flags | 0x4000_0000,
        Some(left) => {
            FAIL_PROTECTION.set(Some(left - 1));
            flags
        }
        None => flags,
    }
}
fn permissions(address: usize) -> Option<String> {
    std::fs::read_to_string("/proc/self/maps")
        .unwrap()
        .lines()
        .find_map(|line| {
            let mut fields = line.split_whitespace();
            let (lo, hi) = fields.next()?.split_once('-')?;
            let lo = usize::from_str_radix(lo, 16).unwrap();
            let hi = usize::from_str_radix(hi, 16).unwrap();
            (lo <= address && address < hi).then(|| fields.next().unwrap().to_owned())
        })
}
fn child(test: &str, case: &str) -> std::process::Output {
    Command::new("sh")
        .args(["-c", "ulimit -c 0; exec \"$@\"", "--"])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env("NATIVE_MAPPING_CHILD", case)
        .output()
        .unwrap()
}
fn capability() -> Option<Supported> {
    let supported = Supported::detect();
    let features =
        std::is_x86_feature_detected!("avx512f") && std::is_x86_feature_detected!("avx512vl");
    assert_eq!(supported.is_some(), features);
    supported
}
#[test]
fn mapping_ownership_permissions_and_failure_cleanup() {
    if std::env::var("NATIVE_MAPPING_CHILD").as_deref() != Ok("ownership") {
        let output = child(
            "memory::tests::mapping_ownership_permissions_and_failure_cleanup",
            "ownership",
        );
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }
    let Some(supported) = capability() else {
        return;
    };
    for bytes in [0, 1, PAGE - 1, usize::MAX] {
        assert!(Writable::new(&supported, bytes).is_none());
    }
    for bytes in [0, PAGE, 2 * PAGE, 3 * PAGE - 1, usize::MAX] {
        assert!(Scratch::new(&supported, bytes).is_none());
    }
    // This exceeds Linux x86-64 user address space; mmap itself must fail.
    assert!(Writable::new(&supported, (isize::MAX as usize) & !(PAGE - 1)).is_none());
    let mut writable = Writable::new(&supported, PAGE).unwrap();
    let base = writable.mapping.base as usize;
    assert_eq!(permissions(base).as_deref(), Some("rw-p"));
    assert_eq!((writable.bytes_mut().as_ptr() as usize) % 64, 0);
    writable.bytes_mut()[0] = 0xc3;
    writable.bytes_mut()[PAGE - 1] = 7;
    let executable: Executable = writable.protect().unwrap();
    assert_eq!(executable.mapping.base as usize, base);
    assert_eq!(permissions(base).as_deref(), Some("r-xp"));
    use std::os::unix::fs::FileExt;
    let memory = std::fs::File::open("/proc/self/mem").unwrap();
    let mut byte = [0];
    memory.read_exact_at(&mut byte, base as u64).unwrap();
    assert_eq!(byte, [0xc3]);
    memory
        .read_exact_at(&mut byte, (base + PAGE - 1) as u64)
        .unwrap();
    assert_eq!(byte, [7]);
    drop(executable);
    assert!(permissions(base).is_none());
    let mut scratch = Scratch::new(&supported, 3 * PAGE).unwrap();
    let base = scratch.mapping.base as usize;
    assert_eq!(permissions(base).as_deref(), Some("---p"));
    assert_eq!(permissions(base + PAGE).as_deref(), Some("rw-p"));
    assert_eq!(permissions(base + 2 * PAGE).as_deref(), Some("---p"));
    assert_eq!(scratch.bytes_mut().len(), PAGE);
    assert_eq!((scratch.bytes_mut().as_ptr() as usize) % 64, 0);
    scratch.bytes_mut()[0] = 1;
    scratch.bytes_mut()[PAGE - 1] = 2;
    drop(scratch);
    for offset in [0, PAGE, 2 * PAGE] {
        assert!(permissions(base + offset).is_none());
    }
    // Each constructor first acquires a mapping, then the actual OS protection
    // call fails. Observe that the crate unwinds every page, including guards.
    FAIL_PROTECTION.set(Some(0));
    assert!(Writable::new(&supported, PAGE).is_none());
    assert!(permissions(LAST_ADDRESS.get()).is_none());
    FAIL_PROTECTION.set(Some(0));
    assert!(Scratch::new(&supported, 3 * PAGE).is_none());
    let base = LAST_ADDRESS.get();
    for offset in [0, PAGE, 2 * PAGE] {
        assert!(permissions(base + offset).is_none());
    }
    FAIL_PROTECTION.set(Some(1));
    let writable = Writable::new(&supported, PAGE).unwrap();
    let base = writable.mapping.base as usize;
    assert!(writable.protect().is_none());
    assert!(permissions(base).is_none());
    FAIL_PROTECTION.set(None);
}

#[test]
fn guards_and_sealed_code_reject_writes() {
    let Some(supported) = capability() else {
        return;
    };
    match std::env::var("NATIVE_MAPPING_CHILD").as_deref() {
        Ok("lower") => {
            let scratch = Scratch::new(&supported, 3 * PAGE).unwrap();
            fault(scratch.mapping.base.wrapping_add(PAGE - 1));
        }
        Ok("upper") => {
            let scratch = Scratch::new(&supported, 3 * PAGE).unwrap();
            fault(scratch.mapping.base.wrapping_add(2 * PAGE));
        }
        Ok("sealed") => {
            let executable = Writable::new(&supported, PAGE).unwrap().protect().unwrap();
            fault(executable.mapping.base);
        }
        _ => {}
    }
    for case in ["lower", "upper", "sealed"] {
        let output = child("memory::tests::guards_and_sealed_code_reject_writes", case);
        assert_eq!(
            output.status.signal(),
            Some(libc::SIGSEGV),
            "{case}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn packing() -> ([[u32; 16]; 4], [u32; 32]) {
    let lanes = std::array::from_fn(|phase| std::array::from_fn(|lane| (phase * 16 + lane) as u32));
    let deltas = std::array::from_fn(|bit| if bit < 26 { 1_u32 << (bit + 6) } else { 0 });
    (lanes, deltas)
}
#[test]
fn generated_ranges_match_word_operations_and_masks() {
    if std::env::var("NATIVE_MAPPING_CHILD").as_deref() != Ok("execution") {
        let result = child(
            "memory::tests::generated_ranges_match_word_operations_and_masks",
            "execution",
        );
        assert!(
            result.status.success(),
            "{:?}: {}{}",
            result.status,
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let Some(supported) = capability() else {
        return;
    };
    let (lanes, deltas) = packing();
    let steps = [crate::Step {
        op: crate::Op::Input,
        args: [0; 3],
        immediate: 0,
    }];
    let assertions = [crate::Assertion {
        value: 0,
        mask: u32::MAX,
        expected: 42,
    }];
    let program = crate::Program::new(&steps, &assertions, &lanes, &deltas).unwrap();
    let mut kernel = compile(supported, &program, |_| Ok::<_, ()>(()))
        .unwrap()
        .unwrap();
    let hit = kernel.scan(0, 2).unwrap();
    assert_eq!(hit.next_block, B as u64);
    assert_eq!(hit.cohorts, 1);
    let mut first = [0; B];
    first[0] = 1_u64 << 42;
    assert_eq!(hit.masks, first);
    let miss = kernel.scan(1, 2).unwrap();
    assert_eq!(miss.next_block, 1 + 2 * B as u64);
    assert_eq!(miss.cohorts, 2);
    assert_eq!(miss.masks, [0; B]);
}

fn evaluate(steps: &[crate::Step], input: u32) -> Vec<u32> {
    use crate::Op;
    let mut values: Vec<u32> = Vec::new();
    for step in steps {
        let get = |arg: usize| values[step.args[arg] as usize];
        let value = match step.op {
            Op::Input => input,
            Op::Constant => step.args[0],
            Op::Add => get(0).wrapping_add(get(1)),
            Op::Sub => get(0).wrapping_sub(get(1)),
            Op::Xor => get(0) ^ get(1),
            Op::And => get(0) & get(1),
            Op::RotateRight => get(0).rotate_right(u32::from(step.immediate)),
            Op::ShiftLeft => get(0) << step.immediate,
            Op::ShiftRight => get(0) >> step.immediate,
            Op::Ternary => (0..32).fold(0, |word, bit| {
                let index = (((get(0) >> bit) & 1) << 2)
                    | (((get(1) >> bit) & 1) << 1)
                    | ((get(2) >> bit) & 1);
                word | (((u32::from(step.immediate) >> index) & 1) << bit)
            }),
        };
        values.push(value);
    }
    values
}
fn input_word(lanes: &[[u32; 16]; 4], deltas: &[u32; 32], block: u32, lane: usize) -> u32 {
    let gray = block ^ (block >> 1);
    deltas
        .iter()
        .enumerate()
        .fold(lanes[lane / 16][lane % 16], |word, (bit, &delta)| {
            if gray & (1 << bit) != 0 {
                word ^ delta
            } else {
                word
            }
        })
}
#[test]
fn every_ssa_operation_lane_phase_strip_and_endpoint_agrees() {
    if std::env::var("NATIVE_MAPPING_CHILD").as_deref() != Ok("operations") {
        let result = child(
            "memory::tests::every_ssa_operation_lane_phase_strip_and_endpoint_agrees",
            "operations",
        );
        assert!(
            result.status.success(),
            "{:?}: {}{}",
            result.status,
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let Some(_supported) = capability() else {
        return;
    };
    use crate::{Assertion, Op, Program, Step};
    let (lanes, deltas) = packing();
    let steps = [
        Step {
            op: Op::Input,
            args: [0; 3],
            immediate: 0,
        },
        Step {
            op: Op::Constant,
            args: [0x9e3779b9, 0, 0],
            immediate: 0,
        },
        Step {
            op: Op::Add,
            args: [0, 1, 0],
            immediate: 0,
        },
        Step {
            op: Op::Sub,
            args: [2, 1, 0],
            immediate: 0,
        },
        Step {
            op: Op::Xor,
            args: [3, 1, 0],
            immediate: 0,
        },
        Step {
            op: Op::And,
            args: [4, 1, 0],
            immediate: 0,
        },
        Step {
            op: Op::RotateRight,
            args: [5, 0, 0],
            immediate: 7,
        },
        Step {
            op: Op::ShiftLeft,
            args: [6, 0, 0],
            immediate: 3,
        },
        Step {
            op: Op::ShiftRight,
            args: [7, 0, 0],
            immediate: 4,
        },
        Step {
            op: Op::Ternary,
            args: [8, 0, 1],
            immediate: 0xca,
        },
        Step {
            op: Op::RotateRight,
            args: [1, 0, 0],
            immediate: 11,
        },
        Step {
            op: Op::ShiftLeft,
            args: [1, 0, 0],
            immediate: 7,
        },
        Step {
            op: Op::ShiftRight,
            args: [1, 0, 0],
            immediate: 13,
        },
        Step {
            op: Op::Add,
            args: [1, 0, 0],
            immediate: 0,
        },
        Step {
            op: Op::Ternary,
            args: [1, 0, 8],
            immediate: 0x96,
        },
        Step {
            op: Op::Ternary,
            args: [8, 1, 0],
            immediate: 0xe8,
        },
        Step {
            op: Op::Ternary,
            args: [0, 0, 0],
            immediate: 0x96,
        },
        Step {
            op: Op::Xor,
            args: [0, 0, 0],
            immediate: 0,
        },
    ];
    for value in 0..steps.len() {
        for start in [0, 1, 7, 8, 63, 64, 1023, (1 << 26) - 1, u32::MAX - 2] {
            let expected = evaluate(&steps, input_word(&lanes, &deltas, start + 1, 42))[value];
            let assertions = [Assertion {
                value: value as u32,
                mask: u32::MAX,
                expected,
            }];
            let program = Program::new(&steps, &assertions, &lanes, &deltas).unwrap();
            let mut kernel = compile(capability().unwrap(), &program, |_| Ok::<_, ()>(()))
                .unwrap()
                .unwrap();
            let scan = kernel.scan(start, 1).unwrap();
            let masks = std::array::from_fn(|strip| {
                (0..64).fold(0_u64, |mask, lane| {
                    if evaluate(
                        &steps,
                        input_word(&lanes, &deltas, start + strip as u32, lane),
                    )[value]
                        == expected
                    {
                        mask | (1 << lane)
                    } else {
                        mask
                    }
                })
            });
            assert_eq!(scan.masks, masks, "value {value}, block {start}");
            assert_eq!(scan.next_block, u64::from(start) + B as u64);
            assert_eq!(scan.cohorts, 1);
            assert!(abi_preserved(&mut kernel));
        }
    }
    for lane in 0..64 {
        let start = lane as u32;
        let assertions = [Assertion {
            value: 0,
            mask: u32::MAX,
            expected: input_word(&lanes, &deltas, start + (lane % B) as u32, lane),
        }];
        let program = Program::new(&steps[..1], &assertions, &lanes, &deltas).unwrap();
        let mut kernel = compile(capability().unwrap(), &program, |_| Ok::<_, ()>(()))
            .unwrap()
            .unwrap();
        let scan = kernel.scan(start, 1).unwrap();
        let mut expected = [0; B];
        expected[lane % B] = 1 << lane;
        assert_eq!(scan.masks, expected);
    }
    for cohort in [1, 2, 3, 10, 21, 42, 85] {
        let last = B as u32 * cohort + B as u32 - 1;
        let assertions = [Assertion {
            value: 0,
            mask: u32::MAX,
            expected: input_word(&lanes, &deltas, last, 42),
        }];
        let program = Program::new(&steps[..1], &assertions, &lanes, &deltas).unwrap();
        let mut kernel = compile(capability().unwrap(), &program, |_| Ok::<_, ()>(()))
            .unwrap()
            .unwrap();
        let scan = kernel.scan(0, u64::from(cohort) + 1).unwrap();
        assert_eq!(scan.cohorts, u64::from(cohort) + 1);
        assert_eq!(scan.next_block, u64::from(last) + 1);
        let mut expected = [0; B];
        expected[B - 1] = 1 << 42;
        assert_eq!(scan.masks, expected);
    }
    let assertions = [
        Assertion {
            value: 0,
            mask: 1,
            expected: 0,
        },
        Assertion {
            value: 0,
            mask: 1,
            expected: 1,
        },
    ];
    let program = Program::new(&steps[..1], &assertions, &lanes, &deltas).unwrap();
    let mut kernel = compile(capability().unwrap(), &program, |_| Ok::<_, ()>(()))
        .unwrap()
        .unwrap();
    let scan = kernel.scan(u32::MAX - (2 * B as u32 - 1), 2).unwrap();
    assert_eq!(scan.cohorts, 2);
    assert_eq!(scan.next_block, 1_u64 << 32);
    assert_eq!(scan.masks, [0; B]);
    let program = Program::new(&steps[..1], &[], &lanes, &deltas).unwrap();
    let mut kernel = compile(capability().unwrap(), &program, |_| Ok::<_, ()>(()))
        .unwrap()
        .unwrap();
    assert_eq!(kernel.scan(0, 1).unwrap().masks, [u64::MAX; B]);
    assert_eq!(kernel.scan(0, 0).unwrap().cohorts, 0);
    assert!(kernel.scan(u32::MAX, 1).is_none());
    assert!(kernel.scan(0, u64::MAX).is_none());
}
#[test]
fn compile_refusals_release_every_mapping_and_share_the_grant() {
    if std::env::var("NATIVE_MAPPING_CHILD").as_deref() != Ok("refusal") {
        let result = child(
            "memory::tests::compile_refusals_release_every_mapping_and_share_the_grant",
            "refusal",
        );
        assert!(
            result.status.success(),
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let Some(_supported) = capability() else {
        return;
    };
    let (lanes, deltas) = packing();
    let steps = [crate::Step {
        op: crate::Op::Input,
        args: [0; 3],
        immediate: 0,
    }];
    let assertions = [crate::Assertion {
        value: 0,
        mask: 1,
        expected: 1,
    }];
    let program = crate::Program::new(&steps, &assertions, &lanes, &deltas).unwrap();
    for cap in 0..=6 {
        BASES.with(|v| v.borrow_mut().clear());
        let mut used = 0;
        let result = compile(capability().unwrap(), &program, |n| {
            if used + n > cap {
                Err(())
            } else {
                used += n;
                Ok(())
            }
        });
        if cap < 6 {
            assert!(result.is_err());
            assert_eq!(used, cap);
        } else {
            assert!(result.as_ref().unwrap().is_some());
        }
        drop(result);
        BASES.with(|v| {
            for &base in v.borrow().iter() {
                assert!(permissions(base).is_none());
            }
        });
    }
    for fail_after in 0..3 {
        BASES.with(|v| v.borrow_mut().clear());
        FAIL_PROTECTION.set(Some(fail_after));
        assert!(
            compile(capability().unwrap(), &program, |_| Ok::<_, ()>(()))
                .unwrap()
                .is_none()
        );
        FAIL_PROTECTION.set(None);
        BASES.with(|v| {
            for &base in v.borrow().iter() {
                assert!(permissions(base).is_none());
            }
        });
    }
    let mut used = 0;
    let mut debit = |n| {
        if used + n > 7 {
            Err(())
        } else {
            used += n;
            Ok(())
        }
    };
    let first = compile(capability().unwrap(), &program, &mut debit)
        .unwrap()
        .unwrap();
    BASES.with(|v| v.borrow_mut().clear());
    assert!(compile(capability().unwrap(), &program, &mut debit).is_err());
    assert_eq!(used, 7);
    BASES.with(|v| {
        for &base in v.borrow().iter() {
            assert!(permissions(base).is_none());
        }
    });
    drop(first);
}
#[test]
fn warm_scans_allocate_and_map_nothing() {
    let Some(supported) = capability() else {
        return;
    };
    let (lanes, deltas) = packing();
    let steps = [crate::Step {
        op: crate::Op::Constant,
        args: [0; 3],
        immediate: 0,
    }];
    let assertions = [crate::Assertion {
        value: 0,
        mask: 1,
        expected: 1,
    }];
    let program = crate::Program::new(&steps, &assertions, &lanes, &deltas).unwrap();
    let mut kernel = compile(supported, &program, |_| Ok::<_, ()>(()))
        .unwrap()
        .unwrap();
    kernel.scan(0, 100).unwrap();
    let mappings = MAPPING_CALLS.get();
    let (_, allocations) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..64 {
            let scan = kernel.scan(0, 100).unwrap();
            assert_eq!(scan.cohorts, 100);
            assert_eq!(scan.masks, [0; B]);
        }
    });
    assert_eq!(
        allocations.allocations + allocations.reallocations + allocations.deallocations,
        0
    );
    assert_eq!(MAPPING_CALLS.get(), mappings);
}

fn stress_steps() -> (Vec<crate::Step>, [u32; 24]) {
    use crate::{Op, Step};
    let mut steps = Vec::new();
    let mut emit = |op, args, immediate| {
        let id = steps.len() as u32;
        steps.push(Step {
            op,
            args,
            immediate,
        });
        id
    };
    let input = emit(Op::Input, [0; 3], 0);
    let mut words = std::array::from_fn(|i| {
        let k = emit(
            Op::Constant,
            [0x9e3779b9_u32.wrapping_mul(i as u32 + 1), 0, 0],
            0,
        );
        emit(Op::Add, [input, k, 0], 0)
    });
    for round in 0..32 {
        let [a, b, c, w] = [
            words[round % 8],
            words[(round + 1) % 8],
            words[(round + 2) % 8],
            words[8 + round % 16],
        ];
        let rotations = [6, 11, 25].map(|n| emit(Op::RotateRight, [a, 0, 0], n));
        let sigma = emit(Op::Ternary, rotations, 0x96);
        let ch = emit(Op::Ternary, [a, b, c], 0xca);
        let sum = emit(Op::Add, [w, sigma, 0], 0);
        let sum = emit(Op::Add, [sum, ch, 0], 0);
        let r0 = emit(Op::RotateRight, [w, 0, 0], 7);
        let r1 = emit(Op::RotateRight, [w, 0, 0], 18);
        let shifted = emit(Op::ShiftRight, [w, 0, 0], 3);
        let schedule = emit(Op::Ternary, [r0, r1, shifted], 0x96);
        words[8 + round % 16] = emit(Op::Add, [schedule, words[8 + (round + 9) % 16], 0], 0);
        let sum = emit(Op::Add, [sum, words[(round + 4) % 8], 0], 0);
        let maj = emit(Op::Ternary, [a, b, c], 0xe8);
        words[round % 8] = emit(Op::Add, [sum, maj, 0], 0);
    }
    (steps, words)
}

#[test]
fn counted_range_profile() {
    let Ok(directory) = std::env::var("NATIVE_RANGE_PROFILE") else {
        return;
    };
    use std::os::unix::fs::FileExt;
    let Some(supported) = capability() else {
        return;
    };
    let (lanes, deltas) = packing();
    crate::allocate::EMBEDDED.set(std::env::var_os("NATIVE_FULL_CONSTANTS").is_none());
    let stress = std::env::var_os("NATIVE_RANGE_STRESS").is_some();
    let (steps, outputs) = if stress {
        let (steps, outputs) = stress_steps();
        (steps, outputs.to_vec())
    } else {
        (
            vec![crate::Step {
                op: crate::Op::Constant,
                args: [0; 3],
                immediate: 0,
            }],
            vec![0],
        )
    };
    let mut assertions = Vec::new();
    if stress {
        assertions.extend(outputs.iter().map(|&value| crate::Assertion {
            value,
            mask: 0,
            expected: 0,
        }));
        assertions.push(crate::Assertion {
            value: outputs[0],
            mask: 1,
            expected: 0,
        });
    }
    assertions.push(crate::Assertion {
        value: outputs[0],
        mask: 1,
        expected: 1,
    });
    let program = crate::Program::new(&steps, &assertions, &lanes, &deltas).unwrap();
    let mut kernel = compile(supported, &program, |_| Ok::<_, ()>(()))
        .unwrap()
        .unwrap();
    let base = kernel.image.mapping.base as usize;
    let mut image = vec![0; kernel.image.mapping.bytes];
    std::fs::File::open("/proc/self/mem")
        .unwrap()
        .read_exact_at(&mut image, base as u64)
        .unwrap();
    std::fs::write(std::path::Path::new(&directory).join("kernel.bin"), &image).unwrap();
    eprintln!("native image base={base:#x} bytes={}", image.len());
    let (repeats, cohorts) = if stress { (8, 1 << 16) } else { (128, 1 << 20) };
    eprintln!("steps={} cohorts={cohorts} repeats={repeats}", steps.len());
    for _ in 0..repeats {
        let scan = std::hint::black_box(&mut kernel).scan(0, cohorts).unwrap();
        assert_eq!(scan.cohorts, cohorts);
        assert_eq!(scan.masks, [0; B]);
    }
}

fn compile_policy(program: &crate::Program<'_>, trivial: bool) -> Kernel {
    let previous = crate::allocate::TRIVIAL.replace(trivial);
    let embedded = crate::allocate::EMBEDDED.replace(!trivial);
    let result = compile(capability().unwrap(), program, |_| Ok::<_, ()>(()));
    crate::allocate::TRIVIAL.set(previous);
    crate::allocate::EMBEDDED.set(embedded);
    result.unwrap().unwrap()
}
#[test]
fn register_and_slot_reuse_matches_trivial_values_and_masks() {
    if std::env::var("NATIVE_MAPPING_CHILD").as_deref() != Ok("allocation") {
        let result = child(
            "memory::tests::register_and_slot_reuse_matches_trivial_values_and_masks",
            "allocation",
        );
        assert!(
            result.status.success(),
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let Some(_supported) = capability() else {
        return;
    };
    let (lanes, deltas) = packing();
    let (steps, outputs) = stress_steps();
    assert_eq!(steps.len(), 529);
    for final_only in [false, true] {
        for (sample, lane) in [0, 15, 16, 31, 32, 47, 48, 63].into_iter().enumerate() {
            let start = [0, 1, 7, 63, (1 << 26) - 1][sample % 5];
            let wanted = input_word(&lanes, &deltas, start + (sample % B) as u32, lane);
            let values = evaluate(&steps, wanted);
            let checked: Vec<usize> = if final_only {
                outputs.iter().map(|&v| v as usize).collect()
            } else {
                (0..steps.len()).collect()
            };
            let assertions: Vec<_> = checked
                .iter()
                .map(|&value| crate::Assertion {
                    value: value as u32,
                    mask: u32::MAX,
                    expected: values[value],
                })
                .collect();
            let program = crate::Program::new(&steps, &assertions, &lanes, &deltas).unwrap();
            let mut old = compile_policy(&program, true);
            if final_only {
                crate::allocate::SPILLS.with(|events| *events.borrow_mut() = Some(Vec::new()));
            }
            let mut new = compile_policy(&program, false);
            if final_only {
                let events =
                    crate::allocate::SPILLS.with(|events| events.borrow_mut().take().unwrap());
                let mut last = vec![0; steps.len()];
                for (position, step) in steps.iter().enumerate() {
                    for &input in step.inputs() {
                        last[input as usize] = position;
                    }
                }
                // An assertion runs right after the step producing its value.
                for assertion in &assertions {
                    let last = &mut last[assertion.value as usize];
                    *last = (*last).max(assertion.value as usize);
                }
                let mut previous = std::collections::BTreeMap::new();
                let mut reused = false;
                for (slot, owner, position) in events {
                    if let Some(old_owner) = previous.insert(slot, owner) {
                        assert_ne!(old_owner, owner);
                        assert!(last[old_owner as usize] < position as usize);
                        reused = true;
                    }
                }
                assert!(reused, "final-output program must recycle a spill slot");
            }
            let expected = std::array::from_fn(|strip| {
                (0..64).fold(0, |mask, candidate| {
                    let actual = evaluate(
                        &steps,
                        input_word(&lanes, &deltas, start + strip as u32, candidate),
                    );
                    mask | (u64::from(checked.iter().all(|&value| actual[value] == values[value]))
                        << candidate)
                })
            });
            assert!(expected.iter().any(|&mask| mask != 0));
            let a = old.scan(start, 1).unwrap();
            let b = new.scan(start, 1).unwrap();
            assert_eq!(a, b);
            assert_eq!(b.masks, expected);
            assert!(abi_preserved(&mut new));
            new.scan(start, 1).unwrap();
            let mappings = MAPPING_CALLS.get();
            let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
                for _ in 0..16 {
                    assert_eq!(new.scan(start, 1).unwrap(), b);
                }
            });
            assert_eq!(
                events.allocations + events.reallocations + events.deallocations,
                0
            );
            assert_eq!(MAPPING_CALLS.get(), mappings);
        }
    }
    for truth in 0..=255 {
        for dying in 0..3 {
            use crate::{Assertion, Op, Program, Step};
            let steps = [
                Step {
                    op: Op::Input,
                    args: [0; 3],
                    immediate: 0,
                },
                Step {
                    op: Op::RotateRight,
                    args: [0; 3],
                    immediate: 1,
                },
                Step {
                    op: Op::RotateRight,
                    args: [0; 3],
                    immediate: 2,
                },
                Step {
                    op: Op::Ternary,
                    args: [0, 1, 2],
                    immediate: truth,
                },
            ];
            let expected = evaluate(&steps, 42)[3];
            let mut assertions: Vec<_> = (0..3)
                .filter(|&v| v != dying)
                .map(|value| Assertion {
                    value,
                    mask: 0,
                    expected: 0,
                })
                .collect();
            assertions.push(Assertion {
                value: 3,
                mask: u32::MAX,
                expected,
            });
            let program = Program::new(&steps, &assertions, &lanes, &deltas).unwrap();
            let mut old = compile_policy(&program, true);
            let mut new = compile_policy(&program, false);
            let expected_masks = std::array::from_fn(|strip| {
                (0..64).fold(0, |mask, candidate| {
                    mask | (u64::from(
                        evaluate(&steps, input_word(&lanes, &deltas, strip as u32, candidate))[3]
                            == expected,
                    ) << candidate)
                })
            });
            assert_eq!(old.scan(0, 1).unwrap().masks, expected_masks);
            assert_eq!(
                new.scan(0, 1).unwrap().masks,
                expected_masks,
                "truth {truth}, dying input {dying}"
            );
        }
    }
}

fn masks_for(steps: &[crate::Step], assertions: &[crate::Assertion], start: u32) -> [u64; B] {
    let (lanes, deltas) = packing();
    std::array::from_fn(|strip| {
        (0..64).fold(0, |mask, candidate| {
            let values = evaluate(
                steps,
                input_word(&lanes, &deltas, start + strip as u32, candidate),
            );
            let hit = assertions
                .iter()
                .all(|a| values[a.value as usize] & a.mask == a.expected);
            mask | (u64::from(hit) << candidate)
        })
    })
}
#[test]
fn memory_and_operands_and_full_mask_assertions_match_word_semantics() {
    if std::env::var("NATIVE_MAPPING_CHILD").as_deref() != Ok("conjunction") {
        let result = child(
            "memory::tests::memory_and_operands_and_full_mask_assertions_match_word_semantics",
            "conjunction",
        );
        assert!(
            result.status.success(),
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let Some(_supported) = capability() else {
        return;
    };
    use crate::{Assertion, Op, Program, Step};
    let (lanes, deltas) = packing();
    let step = |op, args, immediate| Step {
        op,
        args,
        immediate,
    };
    let steps = [
        step(Op::Input, [0; 3], 0),
        step(Op::RotateRight, [0; 3], 9),
        step(Op::And, [0, 1, 0], 0),
        step(Op::And, [1, 2, 0], 0),
    ];
    for start in [0, 5, 64, (1 << 26) - 1] {
        let target = evaluate(
            &steps,
            input_word(&lanes, &deltas, start + B as u32 - 1, 37),
        );
        for mask in [u32::MAX, 0x0fff_ffff] {
            let assertions = [
                Assertion {
                    value: 2,
                    mask,
                    expected: target[2] & mask,
                },
                Assertion {
                    value: 3,
                    mask: u32::MAX,
                    expected: target[3],
                },
            ];
            let program = Program::new(&steps, &assertions, &lanes, &deltas).unwrap();
            let expected = masks_for(&steps, &assertions, start);
            assert_ne!(expected[B - 1], 0);
            for trivial in [true, false] {
                let mut kernel = compile_policy(&program, trivial);
                assert_eq!(kernel.scan(start, 1).unwrap().masks, expected);
                assert!(abi_preserved(&mut kernel));
            }
        }
    }
}
#[test]
fn early_exits_keep_exact_masks_for_rejecting_and_hitting_cohorts() {
    if std::env::var("NATIVE_MAPPING_CHILD").as_deref() != Ok("early") {
        let result = child(
            "memory::tests::early_exits_keep_exact_masks_for_rejecting_and_hitting_cohorts",
            "early",
        );
        assert!(
            result.status.success(),
            "{}{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    }
    let Some(_supported) = capability() else {
        return;
    };
    use crate::{Assertion, Program};
    let (lanes, deltas) = packing();
    let (steps, outputs) = stress_steps();
    // An early intermediate runs its assertion long before the final words exist.
    let early = 100;
    let check = |value: u32, mask: u32, values: &[u32]| Assertion {
        value,
        mask,
        expected: values[value as usize] & mask,
    };
    for (sample, lane) in [0, 15, 16, 31, 32, 47, 48, 63].into_iter().enumerate() {
        let strip = sample % B;
        let start = [0, 1, 7, 63, (1 << 26) - 1][sample % 5];
        let values = evaluate(
            &steps,
            input_word(&lanes, &deltas, start + strip as u32, lane),
        );
        let single: Vec<_> = [early, outputs[3], outputs[0], outputs[17]]
            .into_iter()
            .map(|v| check(v, u32::MAX, &values))
            .collect();
        let multiple = [check(early, 1, &values), check(outputs[5], 2, &values)];
        let mut rejecting = single.clone();
        rejecting[0].expected ^= 1;
        for (assertions, kind) in [
            (&single[..], "single"),
            (&multiple[..], "multiple"),
            (&rejecting[..], "rejecting"),
        ] {
            let program = Program::new(&steps, assertions, &lanes, &deltas).unwrap();
            let expected = masks_for(&steps, assertions, start);
            match kind {
                // Blocks past the packed delta bits repeat input words, so other
                // strips may hit the same lane.
                "single" => assert_eq!(expected[strip], 1 << lane),
                "multiple" => assert!(expected.iter().all(|m| m.count_ones() > 1)),
                _ => assert_eq!(expected, [0; B]),
            }
            for trivial in [true, false] {
                let mut kernel = compile_policy(&program, trivial);
                assert_eq!(
                    kernel.scan(start, 1).unwrap().masks,
                    expected,
                    "{kind} lane {lane} trivial {trivial}"
                );
                assert!(abi_preserved(&mut kernel));
                if kind == "single" && start >= 7 {
                    // Rejected cohorts exit early and the scan still stops at the hit.
                    let (first, before) = (start % B as u32, u64::from(start / B as u32));
                    let scan = kernel.scan(first, before + 2).unwrap();
                    assert_eq!(scan.cohorts, before + 1);
                    assert_eq!(scan.next_block, u64::from(start) + B as u64);
                    assert_eq!(scan.masks, expected);
                }
            }
        }
    }
}
