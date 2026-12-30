use super::*;
#[path = "../../tests/support/composition_case.rs"]
mod composition_case;
use composition_case::rectangular;

const EXAMPLE: &str = r#"{
    "field_order": 2,
    "rows": 1,
    "cols": 1,
    "inner": [
        {"label": [0], "cost": 0},
        {"label": [1], "cost": 1}
    ],
    "outer_blocks": [[1], [1]],
    "query": [1]
}"#;

#[test]
fn composition_matches_the_native_library_example() {
    let response: CompositionResponse =
        serde_json::from_str(&solve_json(EXAMPLE).unwrap()).unwrap();
    assert_eq!(response.cost, Some(1));
    assert!(response.reachable);
    assert_eq!(response.local_labels.len(), 2);
    assert!(response.transitions_examined > 0);
}

#[derive(Deserialize)]
struct ParityCase {
    blocks: usize,
    query: u8,
    cost: u32,
    local_labels: Vec<Vec<u8>>,
    transitions: u64,
}

#[test]
fn bounded_corpus_matches_the_python_oracle() {
    let cases: Vec<ParityCase> =
        serde_json::from_str(include_str!("../tests/fixtures/composition_parity.json")).unwrap();
    for case in cases {
        let request = serde_json::json!({
            "field_order": 2,
            "rows": 1,
            "cols": 1,
            "inner": [
                {"label": [0], "cost": 0},
                {"label": [1], "cost": 1}
            ],
            "outer_blocks": vec![vec![1]; case.blocks],
            "query": [case.query]
        });
        let response: CompositionResponse =
            serde_json::from_str(&solve_json(&request.to_string()).unwrap()).unwrap();
        assert_eq!(response.cost, Some(case.cost));
        assert_eq!(response.local_labels, case.local_labels);
        assert_eq!(response.transitions_examined, case.transitions);
    }
}

#[test]
fn rejects_unsupported_fields() {
    let error =
        solve_json(&EXAMPLE.replace("\"field_order\": 2", "\"field_order\": 9")).unwrap_err();
    assert!(error.contains("unsupported prime 9"));
}

#[test]
fn legacy_all_prime_fields_and_gf4() {
    for order in 2..=251 {
        let supported = order == 4 || (2..order).all(|d| order % d != 0);
        let request = EXAMPLE.replace("\"field_order\": 2", &format!("\"field_order\": {order}"));
        let result = solve_json(&request);
        assert_eq!(result.is_ok(), supported, "order {order}");
    }
}

#[test]
fn canonical_rectangular_target_table() {
    let input = composition_case::rectangular_target();
    let response: ComposeOutput =
        serde_json::from_str(&compose_native_json(&input.to_string()).unwrap()).unwrap();
    assert_eq!(response.cost, Some(7));
    assert_eq!(response.local_labels[0].data, [1, 2]);
}

#[test]
fn canonical_rejects_bad_geometry_before_compilation() {
    let mut input = rectangular();
    input["inner"]["cols"] = serde_json::json!(4096);
    input["outer_blocks"][0]["rows"] = serde_json::json!(4096);
    assert!(compose_native_json(&input.to_string())
        .unwrap_err()
        .contains("matrix entry count"));
    let mut input = rectangular();
    input["target"]["rows"] = serde_json::json!(1);
    assert!(compose_native_json(&input.to_string())
        .unwrap_err()
        .contains("target is 1 by 2, but it must be 2 by 2"));
    let mut input = rectangular();
    input["outer_blocks"][0]["cols"] = serde_json::json!(2);
    assert!(compose_native_json(&input.to_string())
        .unwrap_err()
        .contains("outer_blocks[0] has 2 columns, but inner has 1 row"));
}

#[test]
fn rejects_oversized_matrices_before_allocation() {
    let error = solve_json(&EXAMPLE.replace("\"rows\": 1", "\"rows\": 4097")).unwrap_err();
    assert!(error.contains("matrix entry count"));
}

#[test]
fn rejects_oversized_json_before_deserialization() {
    let error = solve_json(&" ".repeat(MAX_JSON_BYTES + 1)).unwrap_err();
    assert_eq!(error, format!("request exceeds {MAX_JSON_BYTES} bytes"));
}

#[test]
fn dense_composition_keeps_the_existing_result_json() {
    for document in [
        include_str!("../../examples/data/compose.json"),
        include_str!("../../examples/data/compose-gf4.json"),
    ] {
        let mut request = composition_dense::CompositionDenseRequest::new(document).unwrap();
        let bytes = request.solve_dense().unwrap();
        let dense: serde_json::Value =
            serde_json::from_str(&request.result_json(&bytes).unwrap()).unwrap();
        let old: serde_json::Value =
            serde_json::from_str(&compose_native_json(document).unwrap()).unwrap();
        assert_eq!(dense, old);
    }
}
