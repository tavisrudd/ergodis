use super::*;
use crate::field::Prime;

#[test]
fn successive_specialization_preserves_a_nonzero_residual() {
    // Q(x,y) = x + y over F_5, with x varying fastest.
    let selector = DenseSelector::<Prime<5>>::new([1, 1], [0, 1, 1, 0]).unwrap();
    let mut workspace = selector.workspace();
    let mut evidence = Vec::new();
    let answer = selector
        .select_nonzero_with_sink(&mut workspace, |step| {
            evidence.push(step);
            Ok::<_, Infallible>(())
        })
        .unwrap();
    assert_eq!(&*answer.assignment, &[0, 1]);
    assert_eq!(answer.partial_tests, 3);
    assert_eq!(selector.evaluate(&answer.assignment).unwrap(), 1);
    assert_eq!(
        evidence,
        vec![
            SelectorStep {
                variable: 0,
                value: 0,
                residual_nonzero: true,
            },
            SelectorStep {
                variable: 1,
                value: 0,
                residual_nonzero: false,
            },
            SelectorStep {
                variable: 1,
                value: 1,
                residual_nonzero: true,
            },
        ]
    );
}

#[test]
fn shape_zero_and_degree_fail_closed() {
    assert_eq!(
        DenseSelector::<Prime<5>>::new([1, 1], [0, 1]).unwrap_err(),
        SelectorError::Shape
    );
    assert_eq!(
        DenseSelector::<Prime<5>>::new([0], [0]).unwrap_err(),
        SelectorError::Zero
    );
    assert_eq!(
        DenseSelector::<Prime<5>>::new([5], [1, 0, 0, 0, 0, 0]).unwrap_err(),
        SelectorError::DegreeBound
    );
}

#[test]
fn all_bivariate_quadratics_over_f3_obey_the_mq_bound() {
    for encoded in 1_u32..3_u32.pow(9) {
        let mut value = encoded;
        let mut coefficients = [0_u8; 9];
        for coefficient in &mut coefficients {
            *coefficient = (value % 3) as u8;
            value /= 3;
        }
        let selector = DenseSelector::<Prime<3>>::new([2, 2], coefficients).unwrap();
        let mut workspace = selector.workspace();
        let answer = selector.select_nonzero(&mut workspace).unwrap();
        assert!(answer.partial_tests <= 6);
        assert_ne!(selector.evaluate(&answer.assignment).unwrap(), 0);
    }
}

#[test]
fn sparse_and_dense_specialization_agree_exhaustively_over_f3() {
    for encoded in 1_u32..3_u32.pow(9) {
        let mut value = encoded;
        let mut coefficients = [0_u8; 9];
        let mut terms = Vec::new();
        for (index, coefficient) in coefficients.iter_mut().enumerate() {
            *coefficient = (value % 3) as u8;
            value /= 3;
            if *coefficient != 0 {
                terms.push((index as u64, *coefficient));
            }
        }
        let dense = DenseSelector::<Prime<3>>::new([2, 2], coefficients).unwrap();
        let sparse = SparseSelector::<Prime<3>>::new([2, 2], terms).unwrap();
        let dense_answer = dense.select_nonzero(&mut dense.workspace()).unwrap();
        let sparse_answer = sparse.select_nonzero(&mut sparse.workspace()).unwrap();
        assert_eq!(sparse_answer, dense_answer);
        assert_eq!(
            sparse.evaluate(&sparse_answer.assignment).unwrap(),
            dense.evaluate(&dense_answer.assignment).unwrap()
        );
    }
}

#[test]
fn compiled_selector_dispatches_at_the_storage_crossover() {
    let sparse_terms = (0..32)
        .map(|term| ((term * 3_125 / 32) as u64, (term % 6 + 1) as u8))
        .collect::<Vec<_>>();
    let automatic =
        CompiledSelector::<Prime<7>>::from_terms([4; 5], sparse_terms.clone(), Default::default())
            .unwrap();
    assert_eq!(automatic.backend(), SelectorBackend::Sparse);
    let forced_dense =
        CompiledSelector::<Prime<7>>::from_terms([4; 5], sparse_terms, SelectorStrategy::Dense)
            .unwrap();
    assert_eq!(forced_dense.backend(), SelectorBackend::Dense);
    let automatic_answer = automatic
        .select_nonzero(&mut automatic.workspace())
        .unwrap();
    let dense_answer = forced_dense
        .select_nonzero(&mut forced_dense.workspace())
        .unwrap();
    assert_eq!(automatic_answer, dense_answer);

    let full_terms = (0..3_125)
        .map(|term| (term as u64, (term % 6 + 1) as u8))
        .collect();
    let full = CompiledSelector::<Prime<7>>::from_terms([4; 5], full_terms, SelectorStrategy::Auto)
        .unwrap();
    assert_eq!(full.backend(), SelectorBackend::Dense);
}
