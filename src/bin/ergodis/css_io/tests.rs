use super::*;

#[test]
fn sparse_coordinates_keep_shape_and_refuse_duplicates_and_out_of_range_entries() {
    let matrix = dense_matrix(&[vec![0, 2], vec![]], 3).unwrap();
    assert_eq!((matrix.rows(), matrix.cols()), (2, 3));
    assert_eq!(matrix.row(0), &[1, 0, 1]);
    assert_eq!(matrix.row(1), &[0, 0, 0]);
    assert!(dense_matrix(&[vec![1, 1]], 3)
        .unwrap_err()
        .to_string()
        .contains("repeats coordinate 1"));
    assert!(dense_matrix(&[vec![3]], 3)
        .unwrap_err()
        .to_string()
        .contains("outside a 3-column matrix"));
    assert_eq!(dense_matrix(&[], 3).unwrap().rows(), 0);
}

#[test]
fn json_output_is_flushed_and_existing_files_are_preserved() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("proposal.json");
    let value = serde_json::json!({"images": [1, 0]});
    write_create_new(&path, "creating", &value).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes, b"{\"images\":[1,0]}\n");
    assert_eq!(
        blake3_file(&path).unwrap(),
        blake3::hash(&bytes).to_hex().as_str()
    );
    assert!(write_create_new(&path, "creating", &serde_json::json!({})).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(blake3_file(&directory.path().join("missing")).is_err());
}
