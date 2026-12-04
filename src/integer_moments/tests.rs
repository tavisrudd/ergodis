use super::*;

fn count_case(
    problem: IntegerMomentProblem,
    order: u32,
    minus_five: u32,
    forced: Option<(i32, u32)>,
) -> (u64, u64) {
    let mut workspace = IntegerMomentWorkspace::new(18).unwrap();
    let mut type2 = 0_u64;
    let metrics = enumerate_integer_moments(problem, &mut workspace, |roots| {
        if seidel_integer_spectrum_is_type2(order, minus_five, roots, forced).unwrap() {
            type2 += 1;
        }
    })
    .unwrap();
    (metrics.solutions, type2)
}

#[test]
fn reproduces_all_stage_zero_integer_spectrum_counts() {
    let cases = [
        (
            IntegerMomentProblem {
                degree: 18,
                sum: 210,
                square_sum: 2_490,
                minimum: 6,
                maximum: 17,
            },
            60,
            42,
            None,
            (177, 6),
        ),
        (
            IntegerMomentProblem {
                degree: 18,
                sum: 205,
                square_sum: 2_397,
                minimum: 4,
                maximum: 19,
            },
            59,
            41,
            None,
            (722, 28),
        ),
        (
            IntegerMomentProblem {
                degree: 18,
                sum: 200,
                square_sum: 2_306,
                minimum: 2,
                maximum: 20,
            },
            58,
            40,
            None,
            (2_066, 28),
        ),
        (
            IntegerMomentProblem {
                degree: 12,
                sum: 144,
                square_sum: 1_764,
                minimum: 6,
                maximum: 18,
            },
            60,
            42,
            Some((11, 6)),
            (68, 6),
        ),
    ];
    for (problem, order, minus_five, forced, expected) in cases {
        assert_eq!(count_case(problem, order, minus_five, forced), expected);
    }
}

#[test]
fn repeated_enumeration_reuses_the_exact_workspace() {
    let problem = IntegerMomentProblem {
        degree: 4,
        sum: 10,
        square_sum: 30,
        minimum: 0,
        maximum: 5,
    };
    let mut workspace = IntegerMomentWorkspace::new(4).unwrap();
    let pointers = (
        workspace.values.as_ptr(),
        workspace.next_value.as_ptr(),
        workspace.prefix_sum.as_ptr(),
    );
    for _ in 0..100 {
        let metrics = enumerate_integer_moments(problem, &mut workspace, |_| {}).unwrap();
        assert_eq!(metrics.solutions, 1); // (1,2,3,4)
    }
    assert_eq!(workspace.values.as_ptr(), pointers.0);
    assert_eq!(workspace.next_value.as_ptr(), pointers.1);
    assert_eq!(workspace.prefix_sum.as_ptr(), pointers.2);
}

#[test]
fn moment_enumeration_loop_allocates_nothing() {
    let problem = IntegerMomentProblem {
        degree: 6,
        sum: 21,
        square_sum: 91,
        minimum: 0,
        maximum: 7,
    };
    let mut workspace = IntegerMomentWorkspace::new(6).unwrap();
    let (metrics, events) = ergodis_test_alloc::measure_allocations(|| {
        enumerate_integer_moments(problem, &mut workspace, |_| {}).unwrap()
    });
    assert!(metrics.prefixes > 0);
    assert_eq!(metrics.solutions, 3);
    assert_eq!(events, Default::default());
}
