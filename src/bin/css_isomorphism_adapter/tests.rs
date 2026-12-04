use super::*;

#[test]
fn parses_complete_mapping_and_extracts_coordinate_colour() {
    let output = b"noise\nh and h' are identical.\n0-1 1-0 2-3 3-2\n";
    let full = parse_dreadnaut_isomorphism(output, 4).unwrap();
    assert_eq!(full, [1, 0, 3, 2]);
    assert_eq!(coordinate_images(&full, 2, 2).unwrap(), [1, 0]);
}

#[test]
fn rejects_incomplete_and_partition_crossing_mappings() {
    assert!(parse_dreadnaut_isomorphism(b"not identical\n", 4).is_err());
    assert!(parse_dreadnaut_isomorphism(b"h and h' are identical.\n0-0 1-1 2-2\n", 4).is_err());
    assert!(coordinate_images(&[2, 1, 0, 3], 2, 2).is_err());
}
