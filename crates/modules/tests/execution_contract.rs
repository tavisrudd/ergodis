#![cfg(feature = "native")]
use ergodis_modules::native::ExecutionContract;

#[test]
fn bounded_readout_catalogs_admit_sixty_four_distinct_entries() {
    for (count, accepted) in [(0, false), (32, true), (33, true), (64, true), (65, false)] {
        let readouts: Vec<_> = (0..count)
            .map(|i| {
                serde_json::json!({
                    "id":i,"name":format!("readout-{i}"),"input_format":"empty.v1",
                    "output_format":"result.le.v1","output_stride":4,"effect":"readout"
                })
            })
            .collect();
        let contract: ExecutionContract = serde_json::from_value(serde_json::json!({
            "version":1,"selector":"u32-le-prefix","readouts":readouts
        }))
        .unwrap();
        assert_eq!(
            contract.validate().is_ok(),
            accepted,
            "catalog size {count}"
        );
    }
}
