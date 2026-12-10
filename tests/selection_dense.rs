use ergodis::selection_dense::{self, from_bytes, DECODERS, FORMAT, MAX_BYTES};
use ergodis_certificate_codec::{DecodeLimits, DenseReader, Error, Registry};
use ergodis_verify::capacity_selection::check;

#[path = "support/capacity_selection.rs"]
mod support;
use support::{example_one, example_six, Case};

const LIMITS: DecodeLimits = DecodeLimits {
    input_bytes: 1 << 20,
    records: 1 << 16,
    nesting: 16,
    json_bytes: 1 << 20,
};

fn words(out: &mut Vec<u8>, values: &[u32]) {
    values.iter().for_each(|v| out.extend(v.to_le_bytes()));
}
fn signed(out: &mut Vec<u8>, values: &[i64]) {
    values.iter().for_each(|v| out.extend(v.to_le_bytes()));
}

#[test]
fn example_one_at_budget_seven_has_its_golden_bytes() {
    let case = example_one();
    let bytes = case.artifact(&case.surface(7), 7);
    let mut payload = vec![];
    words(&mut payload, &[1, 1, 3, 7, 1, 7]);
    payload.extend(7u64.to_le_bytes());
    words(&mut payload, &[14, 0]);
    signed(&mut payload, &[12]);
    words(&mut payload, &[0, 0, u32::MAX, 7, 4, 2, 1]);
    let layers: [&[(u32, i64, i64)]; 4] = [
        &[
            (0, 0, 0),
            (2, 3, -2),
            (3, 5, -3),
            (4, 7, -4),
            (5, 8, -5),
            (6, 10, -6),
            (7, 12, -7),
        ],
        &[(0, 0, 0), (2, 3, -2), (4, 7, -4), (6, 10, -6)],
        &[(0, 0, 0), (2, 3, -2)],
        &[(0, 0, 0)],
    ];
    for &(t, score, load) in layers.iter().flat_map(|layer| layer.iter()) {
        words(&mut payload, &[t]);
        signed(&mut payload, &[score, load]);
    }
    assert_eq!(payload.len(), 44 + 8 + 24 + 14 * 20);
    let mut expected = vec![];
    words(&mut expected, &[1]);
    expected.extend(b"ERGDENS\0");
    words(&mut expected, &[88, FORMAT.len() as u32, 0]);
    expected.extend((payload.len() as u64).to_le_bytes());
    expected.extend(case.instance().source_identity(7));
    expected.extend(FORMAT.as_bytes());
    expected.extend(payload);
    assert_eq!(bytes, expected);
}

#[test]
fn records_are_claimed_for_every_array() {
    // k + n + (n + 1) + P records: example 6 at budget 2 has k = 2, n = 2 and
    // three layers of one, two and one breakpoints (divisor 2, top 1).
    let case = example_six();
    let bytes = case.artifact(&case.surface(2), 2);
    let certificate = from_bytes(&bytes, &case.instance().source_identity(2)).unwrap();
    assert_eq!((certificate.divisor, certificate.top), (2, 1));
    let records = 2 + 2 + 3 + u64::from(certificate.breakpoints);
    let registry = Registry::new(DECODERS).unwrap();
    let mut json = vec![];
    let metadata = DenseReader::new(bytes.as_slice())
        .decode_json(&registry, LIMITS, None, &mut json)
        .unwrap();
    assert_eq!(metadata.records, records);
    let json: serde_json::Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(json["payload"]["score"], serde_json::json!(["3", "3"]));
    assert_eq!(json["payload"]["witness"], serde_json::json!([1, 0]));
    let short = DecodeLimits {
        records: records - 1,
        ..LIMITS
    };
    let refused = DenseReader::new(bytes.as_slice()).decode_payload(
        FORMAT,
        short,
        None,
        selection_dense::decode,
    );
    assert!(matches!(refused, Err(Error::Limit("records"))));
    let mut json = vec![];
    let refused = DenseReader::new(bytes.as_slice()).decode_json(&registry, short, None, &mut json);
    assert!(matches!(refused, Err(Error::Limit("records"))));
}

#[test]
fn an_oversized_payload_is_refused_before_reading() {
    // A header announcing one byte more than the cap, followed by nothing.
    let case = example_one();
    let mut bytes = case.artifact(&case.surface(7), 7);
    bytes[24..32].copy_from_slice(&(MAX_BYTES + 1).to_le_bytes());
    bytes.truncate(88);
    let limits = DecodeLimits {
        input_bytes: u64::MAX,
        ..LIMITS
    };
    let refused = DenseReader::new(bytes.as_slice()).decode_payload(
        FORMAT,
        limits,
        None,
        selection_dense::decode,
    );
    assert!(matches!(
        refused,
        Err(Error::Limit("capacity selection certificate"))
    ));
}

#[test]
fn decoding_refuses_malformed_payloads() {
    let case = example_one();
    let bytes = case.artifact(&case.surface(7), 7);
    let identity = case.instance().source_identity(7);
    let at = |offset: usize| 88 + offset;
    let changed = |offset: usize, value: u32| {
        let mut copy = bytes.clone();
        copy[at(offset)..at(offset) + 4].copy_from_slice(&value.to_le_bytes());
        from_bytes(&copy, &identity)
    };
    assert!(matches!(changed(0, 2), Err(Error::Version(2))));
    assert!(matches!(changed(4, 0), Err(Error::NonCanonical(_))));
    assert!(matches!(changed(4, 5), Err(Error::NonCanonical(_))));
    assert!(matches!(changed(8, 4097), Err(Error::Limit(_))));
    assert!(matches!(changed(36, 1), Err(Error::NonCanonical(_))));
    // Layer 0's count, so the counts no longer sum to P.
    assert!(matches!(
        changed(40 + 8 + 12, 6),
        Err(Error::NonCanonical(_))
    ));
    assert!(from_bytes(&bytes[..bytes.len() - 1], &identity).is_err());
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(from_bytes(&longer, &identity).is_err());
    assert!(matches!(
        from_bytes(&bytes, &case.instance().source_identity(6)),
        Err(Error::SourceMismatch)
    ));
}

/// Every byte of `case`'s artifact at `budget`, with its low and high bit
/// flipped in turn: the result is refused, or it still proves exactly the
/// original claim. Only the checked fields can do the latter, by loosening the
/// proof: the divisor, the top capacity and the breakpoints (capacities and
/// values). Returns the accepted flips in each of those three regions.
fn accepted_changed_bytes(case: &Case, maximum: u32, budget: u32) -> [usize; 3] {
    let instance = case.instance();
    let identity = instance.source_identity(budget);
    let bytes = case.artifact(&case.surface(maximum), budget);
    let original = from_bytes(&bytes, &identity).unwrap();
    let claim = check(&instance, &original).unwrap();
    let claim = (
        claim.score().to_vec(),
        claim.load(),
        claim.witness().to_vec(),
    );
    let k = case.priority as usize;
    let n = original.witness.len();
    let breakpoints = 88 + 44 + 8 * k + 8 * n;
    let mut accepted = [0; 3];
    for byte in 0..bytes.len() {
        for bit in [0x01, 0x80] {
            let mut copy = bytes.clone();
            copy[byte] ^= bit;
            let Ok(decoded) = from_bytes(&copy, &identity) else {
                continue;
            };
            if let Ok(checked) = check(&instance, &decoded) {
                let got = (
                    checked.score().to_vec(),
                    checked.load(),
                    checked.witness().to_vec(),
                );
                assert_eq!(got, claim, "byte {byte}");
                assert_eq!(checked.budget(), budget);
                let region = match byte {
                    104..108 => 0,
                    108..112 => 1,
                    _ if byte >= breakpoints => 2,
                    _ => panic!("byte {byte} is pinned"),
                };
                accepted[region] += 1;
            }
        }
    }
    accepted
}

#[test]
fn a_changed_byte_is_refused_or_proves_the_same_claim() {
    let one = accepted_changed_bytes(&example_one(), 7, 7);
    let saturated = accepted_changed_bytes(&example_one(), 12, 12);
    let six = accepted_changed_bytes(&example_six(), 2, 2);
    // No divisor flip divides every feasible load and keeps the top within
    // the budget's capacity. Only the saturated certificate's top (10 at
    // budget 12) can move, to 11. Every certificate has breakpoint flips that
    // only loosen a bound, such as a raised slack value in layer 0.
    assert_eq!([one[0], saturated[0], six[0]], [0, 0, 0]);
    assert_eq!([one[1], saturated[1], six[1]], [0, 1, 0]);
    assert!(one[2] > 0 && saturated[2] > 0 && six[2] > 0);
}
