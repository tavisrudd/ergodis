use super::*;

#[test]
fn compact_queries_preserve_counts_choices_and_exact_counters() {
    let mut kernel = AllocationKernel::new(
        r#"{"dimensions":3,"families":[[[1,0,1]],[[0,1,1]]],"maxima":[2,2,1]}"#,
    )
    .unwrap();
    kernel.build_surface().unwrap();
    for capacities in [[0, 0, 1], [0, 1, 1], [2, 2, 1]] {
        let dense = kernel.query_dense(&capacities).unwrap();
        let json: serde_json::Value =
            serde_json::from_str(&kernel.query_json(&capacities).unwrap()).unwrap();
        assert_eq!(
            &dense[..4],
            &[1, json["scheduled"].as_u64().unwrap() as u32, 2, 0]
        );
        assert_eq!(
            u64::from(dense[4]) | (u64::from(dense[5]) << 32),
            json["work_units"].as_u64().unwrap()
        );
        assert_eq!(
            u64::from(dense[6]) | (u64::from(dense[7]) << 32),
            json["workspace_bytes"].as_u64().unwrap()
        );
        assert_eq!(
            dense[8..],
            json["choices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap() as u32)
                .collect::<Vec<_>>()
        );
    }
}
