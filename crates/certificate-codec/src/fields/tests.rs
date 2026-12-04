use super::*;
use crate::DecodeLimits;

#[test]
fn counts_enforce_both_collection_and_integer_bounds() {
    assert_eq!(count(3, 3).unwrap(), 3);
    assert!(matches!(count(4, 3), Err(Error::Limit("dense collection"))));
    #[cfg(target_pointer_width = "64")]
    assert!(matches!(
        count(u32::MAX as usize + 1, usize::MAX),
        Err(Error::Overflow)
    ));
}

#[test]
fn scalar_arrays_round_trip_and_claim_records_before_reading() {
    let narrow = [0, u32::MAX];
    let wide = [0, u64::MAX];
    let mut bytes = Vec::new();
    let mut writer = PayloadWriter {
        sink: &mut bytes,
        remaining: 24,
        failed: false,
    };
    write32(&mut writer, &narrow).unwrap();
    write64(&mut writer, &wide).unwrap();
    assert_eq!(writer.remaining, 0);
    assert_eq!(&bytes[..8], &[0, 0, 0, 0, 255, 255, 255, 255]);
    let limits = DecodeLimits {
        input_bytes: 24,
        records: 4,
        nesting: 2,
        json_bytes: 256,
    };
    let mut source = bytes.as_slice();
    let mut reader = PayloadReader::bounded(&mut source, 24, limits).unwrap();
    assert_eq!(read32(&mut reader, 2).unwrap(), narrow);
    assert_eq!(read64(&mut reader, 2).unwrap(), wide);
    reader.finish().unwrap();
    let mut source = bytes.as_slice();
    let mut reader = PayloadReader::bounded(&mut source, 24, limits).unwrap();
    assert!(matches!(read64(&mut reader, 4), Err(Error::Truncated)));
    assert_eq!(reader.remaining(), 24);
    let mut source = bytes.as_slice();
    let mut reader = PayloadReader::bounded(
        &mut source,
        24,
        DecodeLimits {
            records: 1,
            ..limits
        },
    )
    .unwrap();
    assert!(matches!(
        read32(&mut reader, 2),
        Err(Error::Limit("records"))
    ));
    assert_eq!(reader.remaining(), 24);
}

#[test]
fn scalar_json_keeps_wide_values_as_decimal_strings() {
    let mut bytes = Vec::new();
    let mut writer = JsonWriter {
        sink: &mut bytes,
        stack: Vec::new(),
        root: false,
        max_depth: 2,
    };
    writer.begin_array().unwrap();
    json32(&mut writer, &[0, u32::MAX]).unwrap();
    json64(&mut writer, &[0, u64::MAX]).unwrap();
    writer.end_array().unwrap();
    assert_eq!(bytes, br#"[[0,4294967295],["0","18446744073709551615"]]"#);
}
