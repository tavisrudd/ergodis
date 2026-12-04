use super::*;
use std::collections::HashSet;

#[test]
fn flat_integer_oracle_handles_the_maximum_i32_endpoint() {
    let (_, problem) = integer_moment_spec(
        "integer-moment:flat:1:2147483647:4611686014132420609:2147483647:2147483647",
    )
    .unwrap();
    let result =
        flat_integer_moment_enumeration(problem, &mut [0], &mut [0], &mut [0; 2], &mut [0; 2]);
    assert_eq!(result, (1, hash_integer_moment_solution(&[i32::MAX])));
}

#[test]
fn flat_integer_oracle_matches_envelopes_at_integer_endpoints() {
    for values in [vec![i32::MIN], vec![i32::MAX - 1, i32::MAX], vec![-1, 0, 1]] {
        let degree = values.len();
        let problem = IntegerMomentProblem {
            degree: degree as u32,
            sum: values.iter().map(|&value| i64::from(value)).sum(),
            square_sum: values
                .iter()
                .map(|&value| i64::from(value) * i64::from(value))
                .sum(),
            minimum: values[0],
            maximum: values[degree - 1],
        };
        let mut workspace = IntegerMomentWorkspace::new(problem.degree).unwrap();
        let mut checksum = 0_u64;
        let expected = enumerate_integer_moments(problem, &mut workspace, |solution| {
            checksum = checksum.wrapping_add(hash_integer_moment_solution(solution));
        })
        .unwrap();
        let result = flat_integer_moment_enumeration(
            problem,
            &mut vec![0; degree],
            &mut vec![0; degree],
            &mut vec![0; degree + 1],
            &mut vec![0; degree + 1],
        );
        assert_eq!(result, (expected.solutions, checksum));
    }
}

#[test]
fn gf4_hamming_basis_is_projective_and_simplex_constant_weight() {
    let dimension = 4;
    let basis = gf4_hamming_dual_basis(dimension);
    assert_eq!(basis.cols(), 85);
    let columns: HashSet<_> = (0..basis.cols())
        .map(|column| basis.column(column).into_vec())
        .collect();
    assert_eq!(columns.len(), basis.cols());
    assert!(columns.iter().all(|column| {
        column.iter().any(|&entry| entry != 0)
            && column.iter().find(|&&entry| entry != 0) == Some(&1)
    }));

    for packed in 1..4usize.pow(dimension as u32) {
        let mut weight = 0;
        for column in 0..basis.cols() {
            let mut value = FieldElement::<Gf4>::new(0).unwrap();
            for row in 0..dimension {
                let factor = FieldElement::<Gf4>::new((packed >> (2 * row)) as u8 & 3).unwrap();
                let entry = FieldElement::<Gf4>::new(basis.row(row)[column]).unwrap();
                value = value + factor * entry;
            }
            weight += usize::from(value.value() != 0);
        }
        assert_eq!(weight, 64);
    }
}

#[test]
fn lcg_jump_matches_scalar_steps() {
    for steps in [0, 1, 2, 3, 17, 1_000, 1_000_000] {
        let mut scalar = 0xA17E_5EEDu64;
        for _ in 0..steps {
            next_u32(&mut scalar);
        }
        assert_eq!(advance_lcg(0xA17E_5EED, steps), scalar);
    }
}

#[test]
fn streaming_fixture_matches_materialized_problem_and_witness() {
    let materialized = graded_scheduler_problem_with(4, 2, 80, 64, 2719080173, true);
    let streaming = graded_scheduler_problem_streaming_4(2, 80, 64, 2719080173);
    assert_eq!(
        streaming.solve_adaptive().unwrap(),
        materialized.solve_adaptive().unwrap()
    );
}
