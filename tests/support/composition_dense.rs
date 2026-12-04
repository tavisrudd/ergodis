use crate::dense::header_length;
use ergodis::composition_dense::{
    decode_result, replay_bytes, PreparedComposition, BROWSER_LIMITS, DECODERS,
};
use ergodis::composition_io::{compose, parse_bounded};
use ergodis_certificate_codec::{DenseReader, Error, Registry};
use serde_json::{json, Value};
#[path = "composition_case.rs"]
mod composition_case;

const PRIME: &str = include_str!("../../examples/data/compose.json");
const GF4: &str = include_str!("../../examples/data/compose-gf4.json");
fn produce(document: &str) -> (PreparedComposition, Vec<u8>) {
    let mut prepared = PreparedComposition::new(document).unwrap();
    let bytes = prepared.solve_dense().unwrap();
    assert!(prepared.solve_dense().is_err());
    let output =
        serde_json::to_value(compose(parse_bounded(document).unwrap(), false).unwrap()).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&prepared.result_json(&bytes).unwrap()).unwrap(),
        output
    );
    assert_eq!(
        serde_json::to_value(
            decode_result(&bytes, BROWSER_LIMITS, Some(prepared.source_identity())).unwrap()
        )
        .unwrap(),
        output
    );
    let mut projected = Vec::new();
    DenseReader::new(bytes.as_slice())
        .decode_json(
            &Registry::new(&DECODERS).unwrap(),
            BROWSER_LIMITS,
            Some(prepared.source_identity()),
            &mut projected,
        )
        .unwrap();
    let mut expected = output;
    for field in ["compiled_labels", "transitions_examined"] {
        expected[field] = json!(expected[field].as_u64().unwrap().to_string());
    }
    assert_eq!(
        serde_json::from_slice::<Value>(&projected).unwrap()["payload"],
        expected
    );
    (prepared, bytes)
}

pub fn golden() {
    let (source, bytes) = produce(PRIME);
    let expected = [1u32, 1, 2, 1]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .chain([2u64, 2].into_iter().flat_map(u64::to_le_bytes))
        .chain([1u32, 1, 1].into_iter().flat_map(u32::to_le_bytes))
        .chain([1u8])
        .collect::<Vec<_>>();
    assert_eq!(&bytes[header_length(&bytes)..], expected);
    // Independent SHA-256 binding of the exact fixture bytes.
    assert_eq!(
        *source.source_identity(),
        [
            114, 168, 84, 171, 129, 152, 155, 75, 70, 55, 22, 101, 213, 39, 137, 238, 24, 188, 224,
            248, 225, 191, 63, 241, 164, 159, 236, 16, 61, 86, 75, 135
        ]
    );
    replay_bytes(&bytes, PRIME, BROWSER_LIMITS).unwrap();
}
pub fn fields_and_geometry() {
    for document in [
        GF4.to_string(),
        composition_case::rectangular_target().to_string(),
    ] {
        let (_, bytes) = produce(&document);
        replay_bytes(&bytes, &document, BROWSER_LIMITS).unwrap();
    }
    let mut zero: Value = serde_json::from_str(PRIME).unwrap();
    zero["target"]["data"] = json!([0]);
    let document = zero.to_string();
    let (_, bytes) = produce(&document);
    assert_eq!(
        decode_result(&bytes, BROWSER_LIMITS, None).unwrap().cost,
        Some(0)
    );
    replay_bytes(&bytes, &document, BROWSER_LIMITS).unwrap();
    let mut duplicate: Value = serde_json::from_str(PRIME).unwrap();
    let mut more_expensive = duplicate["inner"]["entries"][1].clone();
    more_expensive["cost"] = json!(9);
    duplicate["inner"]["entries"]
        .as_array_mut()
        .unwrap()
        .push(more_expensive);
    let document = duplicate.to_string();
    let (_, bytes) = produce(&document);
    assert_eq!(
        decode_result(&bytes, BROWSER_LIMITS, None).unwrap().cost,
        Some(2)
    );
    replay_bytes(&bytes, &document, BROWSER_LIMITS).unwrap();
    let mut input: Value = serde_json::from_str(PRIME).unwrap();
    for prime in 2..=251u8 {
        if (2..prime).any(|d| prime % d == 0) {
            continue;
        }
        input["prime"] = json!(prime);
        let document = input.to_string();
        let (_, bytes) = produce(&document);
        replay_bytes(&bytes, &document, BROWSER_LIMITS).unwrap();
    }
}
pub fn corruption_and_binding() {
    let (source, bytes) = produce(PRIME);
    let at = header_length(&bytes);
    // Version, feasibility, cost, label count, rows, columns, cell count and data.
    for offset in [0, 4, 8, 12, 32, 36, 40, 44] {
        let mut bad = bytes.clone();
        bad[at + offset] ^= 1;
        assert!(
            replay_bytes(&bad, PRIME, BROWSER_LIMITS).is_err(),
            "payload field at {offset}"
        );
    }
    // Common version, magic, header/id lengths, reserved word, body length,
    // source identity and format identifier are all checked before replay.
    for offset in [0, 4, 12, 16, 20, 24, 32, 64] {
        let mut bad = bytes.clone();
        bad[offset] ^= 1;
        assert!(
            replay_bytes(&bad, PRIME, BROWSER_LIMITS).is_err(),
            "envelope field at {offset}"
        );
    }
    for (offset, value) in [(4, 2), (16, 0), (24, 0), (44, 2), (44, 3)] {
        let mut bad = bytes.clone();
        bad[at + offset] = value;
        assert!(replay_bytes(&bad, PRIME, BROWSER_LIMITS).is_err());
    }
    let mut bad = bytes.clone();
    bad[at + 20] = 1; // Compiled labels must fit the compact u32 record space.
    assert!(replay_bytes(&bad, PRIME, BROWSER_LIMITS).is_err());
    let mut changed_labels = bytes.clone();
    changed_labels[at + 16] ^= 1;
    assert!(decode_result(&changed_labels, BROWSER_LIMITS, None).is_ok());
    assert!(replay_bytes(&changed_labels, PRIME, BROWSER_LIMITS).is_err());
    // Transition work is a producer claim, rather than witness authority.
    let mut changed_work = bytes.clone();
    changed_work[at + 24] ^= 1;
    replay_bytes(&changed_work, PRIME, BROWSER_LIMITS).unwrap();
    assert_eq!(
        decode_result(
            &changed_work,
            BROWSER_LIMITS,
            Some(source.source_identity())
        )
        .unwrap()
        .transitions_examined,
        3
    );
    assert_eq!(
        serde_json::from_str::<Value>(&source.result_json(&changed_work).unwrap()).unwrap()
            ["transitions_examined"],
        json!(3)
    );
    // Every strict prefix covers truncation at and within every framing,
    // scalar and matrix field, including all records in the larger cases.
    for document in [
        PRIME.to_string(),
        GF4.to_string(),
        composition_case::rectangular_target().to_string(),
    ] {
        let (_, complete) = produce(&document);
        for end in 0..complete.len() {
            assert!(
                replay_bytes(&complete[..end], &document, BROWSER_LIMITS).is_err(),
                "truncation at {end}"
            );
        }
    }
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(matches!(
        replay_bytes(&trailing, PRIME, BROWSER_LIMITS),
        Err(Error::Trailing)
    ));
    let different = format!("{PRIME}\n");
    assert!(matches!(
        replay_bytes(&bytes, &different, BROWSER_LIMITS),
        Err(Error::SourceMismatch)
    ));
    let other = PreparedComposition::new(&different).unwrap();
    assert!(matches!(
        other.result_json(&bytes),
        Err(Error::SourceMismatch)
    ));
    let mut bad = bytes.clone();
    bad[at] = 2;
    assert!(decode_result(&bad, BROWSER_LIMITS, Some(source.source_identity())).is_err());
    let mut limits = BROWSER_LIMITS;
    limits.records = 0;
    assert!(decode_result(&bytes, limits, None).is_err());
    limits = BROWSER_LIMITS;
    limits.input_bytes = bytes.len() as u64 - 1;
    assert!(decode_result(&bytes, limits, None).is_err());
}
pub fn negative_and_admission() {
    let mut input: Value = serde_json::from_str(PRIME).unwrap();
    input["target"]["data"] = json!([2]);
    let document = input.to_string();
    let (_, bytes) = produce(&document);
    let decoded = decode_result(&bytes, BROWSER_LIMITS, None).unwrap();
    assert!(!decoded.feasible && decoded.cost.is_none() && decoded.local_labels.is_empty());
    assert!(matches!(
        replay_bytes(&bytes, &document, BROWSER_LIMITS),
        Err(Error::Refused(_))
    ));
    let mut bad = bytes.clone();
    bad[header_length(&bytes) + 8] = 1;
    assert!(decode_result(&bad, BROWSER_LIMITS, None).is_err());
    assert!(
        PreparedComposition::new(&" ".repeat(ergodis::composition_io::MAX_JSON_BYTES + 1)).is_err()
    );
    input["inner"]["cols"] = json!(4097);
    assert!(PreparedComposition::new(&input.to_string()).is_err());
}
pub fn run() -> u32 {
    golden();
    fields_and_geometry();
    corruption_and_binding();
    negative_and_admission();
    4
}
