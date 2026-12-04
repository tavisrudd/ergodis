use super::*;

#[test]
fn sparse_rows_reject_out_of_range_and_duplicate_coordinates() {
    assert!(sparse_rows(&[vec![3]], 3).is_err());
    assert!(sparse_rows(&[vec![1, 1]], 3).is_err());
    assert_eq!(sparse_rows(&[vec![0, 2]], 3).unwrap(), vec![0b101]);
}

#[test]
fn sparse_rows_refuses_dense_size_overflow() {
    let rows = vec![Vec::new(); 65];
    let error = sparse_rows(&rows, usize::MAX).unwrap_err();
    assert_eq!(error.to_string(), "dense row matrix size overflow");
}

#[test]
fn sparse_replay_rejects_physical_and_logical_failures() {
    let problem = SparseProblem {
        label: "fixture".into(),
        coordinate_count: 4,
        physical_checks: vec![vec![0, 1]],
        logical_observations: vec![vec![2]],
    };
    verify_sparse_witness(&problem, &[2]).unwrap();
    assert!(verify_sparse_witness(&problem, &[0]).is_err());
    assert!(verify_sparse_witness(&problem, &[0, 1]).is_err());
    assert!(verify_sparse_witness(&problem, &[2, 2]).is_err());
}
