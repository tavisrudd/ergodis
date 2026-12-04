use super::WeightedRepairProblem;
#[test]
fn cold_readout_preserves_narrow_and_wide_loads_and_empty_demands() {
    for magnitude in [1, 256, 65536] {
        let source = vec![vec![vec![magnitude, 0], vec![0, magnitude]], vec![]];
        let problem =
            WeightedRepairProblem::from_families(&[magnitude, magnitude], &source).unwrap();
        let mut actual = problem.materialize_families();
        let mut expected = source;
        actual[0].sort();
        expected[0].sort();
        assert_eq!(actual, expected);
    }
    let problem = WeightedRepairProblem::from_families(&[1], &[vec![vec![1], vec![2]]]).unwrap();
    assert_eq!(problem.materialize_families(), vec![vec![vec![1]]]);
}
