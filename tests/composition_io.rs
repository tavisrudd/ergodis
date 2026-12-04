use ergodis::composition_io::{compose, ComposeInput};
use serde_json::json;

#[test]
fn shared_document_roundtrip_preserves_target_table_and_field() {
    for field in [
        json!({"kind":"prime","order":17}),
        json!({"kind":"binary-extension","degree":2,"modulus":[1,1,1]}),
    ] {
        let document = json!({"field":field,
            "inner":{"rows":1,"cols":1,"entries":[{"label":{"rows":1,"cols":1,"data":[1]},"cost":2}]},
            "target_inner":{"rows":1,"cols":1,"entries":[{"label":{"rows":1,"cols":1,"data":[1]},"cost":9}]},
            "target_block":0,"outer_blocks":[{"rows":1,"cols":1,"data":[1]}],
            "target":{"rows":1,"cols":1,"data":[1]}});
        let parsed: ComposeInput = serde_json::from_value(document).unwrap();
        let encoded = serde_json::to_vec(&parsed).unwrap();
        let replay = serde_json::from_slice(&encoded).unwrap();
        let direct = compose(parsed, false).unwrap();
        let result = compose(replay, false).unwrap();
        assert_eq!(result.cost, Some(9));
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            serde_json::to_value(direct).unwrap()
        );
    }
}
