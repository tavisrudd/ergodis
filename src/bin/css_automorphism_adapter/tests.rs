use super::*;

#[test]
fn parses_full_image_generators_and_extracts_one_colour() {
    let output = b"[fixing partition]\n 0 1\n 3 2\n 1 0\n 2 3\nlevel 1: test\n";
    let full = parse_dreadnaut_generators(output, 4).unwrap();
    assert_eq!(full, [vec![0, 1, 3, 2], vec![1, 0, 2, 3]]);
    let coordinates = coordinate_generators(full, 2, 2).unwrap();
    assert_eq!(coordinates, [vec![1, 0], vec![0, 1]]);
}

#[test]
fn rejects_partition_crossing_and_incomplete_backend_output() {
    assert!(coordinate_generators(vec![vec![2, 1, 0, 3]], 2, 2).is_err());
    assert!(parse_dreadnaut_generators(b"0 1\nlevel 1: test\n", 4).is_err());
}

#[test]
fn exact_admission_filters_an_observable_breaking_symmetry() {
    let physical = Matrix::new::<2>(1, 4, vec![1, 1, 1, 1]).unwrap();
    let logical = Matrix::new::<2>(1, 4, vec![1, 0, 1, 0]).unwrap();
    assert!(admissible_generator(&physical, &logical, &[2, 3, 0, 1]).unwrap());
    assert!(!admissible_generator(&physical, &logical, &[1, 0, 2, 3]).unwrap());
}
