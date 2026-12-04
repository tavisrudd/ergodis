use ergodis_contract::datalog::MAX_RELATIONS;
use ergodis_contract::rule_contract::Error;
use ergodis_contract::weighted::{decode_weighted_result, encode_weighted_result, WeightedResult};

#[test]
fn accepted_result_encoding_round_trips_at_relation_count_boundary() {
    for count in [MAX_RELATIONS - 1, MAX_RELATIONS] {
        let result = WeightedResult {
            relation_counts: vec![1; count],
            tuples: vec![0; count],
            costs: vec![7; count],
        };
        let arities = vec![1; count];
        let bytes = encode_weighted_result(&result, 1, &arities).unwrap();
        assert_eq!(decode_weighted_result(&bytes, 1, &arities).unwrap(), result);
    }
    let count = MAX_RELATIONS + 1;
    let result = WeightedResult {
        relation_counts: vec![0; count],
        tuples: vec![],
        costs: vec![],
    };
    let arities = vec![1; count];
    assert_eq!(
        encode_weighted_result(&result, 1, &arities),
        Err(Error::Source)
    );
    let mut bytes = (count as u32).to_le_bytes().to_vec();
    bytes.resize(4 + count * 4, 0);
    assert_eq!(
        decode_weighted_result(&bytes, 1, &arities),
        Err(Error::Source)
    );
}
