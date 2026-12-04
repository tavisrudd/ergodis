use ergodis_certificate_codec::*;
use std::io::{self, Cursor, Read, Write};

const ID: &str = "sample.le.v1";
const SOURCE: [u8; 32] = [0x11; 32];
const ROWS: [(u64, i64); 2] = [(u64::MAX, i64::MIN), (9_007_199_254_740_993, -1)];

struct Sample;
impl DensePayload for Sample {
    fn format_id(&self) -> &str {
        ID
    }
    fn source_identity(&self) -> [u8; 32] {
        SOURCE
    }
    fn encoded_len(&self) -> Result<u64> {
        Ok(39)
    }
    fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> Result<()> {
        w.u8(7)?;
        w.u16(4660)?;
        w.u32(2)?;
        for (value, delta) in ROWS {
            w.u64(value)?;
            w.i64(delta)?;
        }
        Ok(())
    }
}

fn decode(
    _: &Header,
    _: DecodeLimits,
    r: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    let tag = r.u8()?;
    if tag != 7 {
        return Err(Error::NonCanonical("tag"));
    }
    let width = r.u16()?;
    let count = r.u32()?;
    let count = r.claim_records(u64::from(count), 16)?;
    j.begin_object()?;
    j.field("tag")?;
    j.u32(u32::from(tag))?;
    j.field("width")?;
    j.u32(u32::from(width))?;
    j.field("rows")?;
    j.begin_array()?;
    for _ in 0..count {
        j.begin_object()?;
        j.field("value")?;
        j.u64(r.u64()?)?;
        j.field("delta")?;
        j.i64(r.i64()?)?;
        j.end_object()?;
    }
    j.end_array()?;
    j.end_object()
}

fn entries() -> [DecoderRegistration<'static>; 1] {
    [DecoderRegistration {
        source_decoder: None,
        format_id: ID,
        decode,
    }]
}
fn limits() -> DecodeLimits {
    DecodeLimits {
        input_bytes: 4096,
        records: 16,
        nesting: 4,
        json_bytes: 4096,
    }
}
fn read(bytes: &[u8], limits: DecodeLimits) -> Result<(DecodedMetadata, Vec<u8>)> {
    let entries = entries();
    let registry = Registry::new(&entries)?;
    let mut json = Vec::new();
    let metadata =
        DenseReader::new(bytes).decode_json(&registry, limits, Some(&SOURCE), &mut json)?;
    Ok((metadata, json))
}

/// Literal fixture independent of the production scalar writer.
fn golden() -> Vec<u8> {
    let mut bytes = vec![
        1, 0, 0, 0, 69, 82, 71, 68, 69, 78, 83, 0, 80, 0, 0, 0, 12, 0, 0, 0, 0, 0, 0, 0, 39, 0, 0,
        0, 0, 0, 0, 0,
    ];
    bytes.extend([17; 32]);
    bytes.extend(b"sample.le.v1");
    bytes.extend([0, 0, 0, 0]);
    bytes.extend([
        7, 52, 18, 2, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 128, 1,
        0, 0, 0, 0, 0, 32, 0, 255, 255, 255, 255, 255, 255, 255, 255,
    ]);
    bytes
}

pub fn round_trip() {
    let mut encoded = Vec::new();
    let receipt = write_dense(&mut encoded, &Sample).unwrap();
    assert_eq!(encoded, golden());
    assert_eq!(receipt.total_bytes, 119);
    assert_eq!(receipt.payload_bytes, 39);
    assert_eq!(receipt.format_id, ID);
    let (metadata, json) = read(&golden(), limits()).unwrap();
    assert_eq!(metadata.header.source_identity(), &SOURCE);
    assert_eq!(metadata.header.format_id(), ID);
    assert_eq!(metadata.header.payload_bytes(), 39);
    assert_eq!(metadata.header.total_bytes(), 119);
    assert_eq!(metadata.records, 2);
    assert_eq!(metadata.authority, Authority::None);
    let expected = concat!(
        "{\"format\":\"sample.le.v1\",\"source_identity\":\"",
        "1111111111111111111111111111111111111111111111111111111111111111",
        "\",\"authority\":\"none\",\"payload\":{\"tag\":7,\"width\":4660,\"rows\":[",
        "{\"value\":\"18446744073709551615\",\"delta\":\"-9223372036854775808\"},",
        "{\"value\":\"9007199254740993\",\"delta\":\"-1\"}]}}"
    );
    assert_eq!(json, expected.as_bytes());
    assert_eq!(metadata.json_bytes, expected.len() as u64);
    serde_json::from_slice::<serde_json::Value>(&json).unwrap();
}

pub fn malformed_frames() {
    let original = golden();
    for length in 0..original.len() {
        assert!(
            matches!(read(&original[..length], limits()), Err(Error::Truncated)),
            "cut {length}"
        );
    }
    let foreign = [0; 64];
    assert!(matches!(read(&foreign, limits()), Err(Error::Magic)));
    let mut trailing = original.clone();
    trailing.push(0);
    assert!(matches!(read(&trailing, limits()), Err(Error::Trailing)));
    for (offset, value) in [
        (0, 2),
        (4, 0),
        (12, 79),
        (16, 0),
        (20, 1),
        (64, 32),
        (76, 1),
    ] {
        let mut bytes = original.clone();
        bytes[offset] = value;
        let error = read(&bytes, limits()).unwrap_err();
        assert!(match offset {
            0 => matches!(error, Error::Version(2)),
            4 => matches!(error, Error::Magic),
            12 => matches!(error, Error::HeaderLength),
            16 | 64 => matches!(error, Error::Identifier),
            _ => matches!(error, Error::Reserved),
        });
    }
    let mut bytes = original.clone();
    bytes[24..32].fill(255);
    assert!(matches!(read(&bytes, limits()), Err(Error::Overflow)));
    let mut bytes = original.clone();
    bytes[24] = 40;
    assert!(matches!(read(&bytes, limits()), Err(Error::LengthMismatch)));
    let mut bytes = original.clone();
    bytes[24] = 38;
    assert!(matches!(read(&bytes, limits()), Err(Error::Truncated)));
    let mut bytes = original;
    bytes[80] = 8;
    assert!(matches!(
        read(&bytes, limits()),
        Err(Error::NonCanonical("tag"))
    ));
}

pub fn registration_and_source() {
    let entries = entries();
    let duplicate = [entries[0], entries[0]];
    assert!(matches!(
        Registry::new(&duplicate),
        Err(Error::DuplicateFormat(_))
    ));
    let invalid = [DecoderRegistration {
        source_decoder: None,
        format_id: "",
        decode,
    }];
    assert!(matches!(Registry::new(&invalid), Err(Error::Identifier)));
    let mut wrong_case = golden();
    wrong_case[64] = b'S';
    assert!(matches!(
        read(&wrong_case, limits()),
        Err(Error::UnknownFormat(_))
    ));
    let registry = Registry::new(&entries).unwrap();
    let mut json = Vec::new();
    assert!(matches!(
        DenseReader::new(&golden()[..]).decode_json(&registry, limits(), Some(&[0; 32]), &mut json),
        Err(Error::SourceMismatch)
    ));
    assert!(json.is_empty());
    let mut claimed = golden();
    claimed[32] ^= 1;
    let metadata = DenseReader::new(&claimed[..])
        .decode_json(&registry, limits(), None, &mut json)
        .unwrap();
    assert_eq!(metadata.authority, Authority::None);
    // A changed but structurally valid answer still carries no verification.
    claimed[87] ^= 1;
    DenseReader::new(&claimed[..])
        .decode_json(&registry, limits(), None, &mut Vec::new())
        .unwrap();
    assert!(matches!(
        DenseReader::new(&golden()[..]).decode_json(
            &Registry::new(&[]).unwrap(),
            limits(),
            None,
            &mut Vec::new()
        ),
        Err(Error::UnknownFormat(_))
    ));
}

pub fn resource_limits() {
    let mut cap = limits();
    cap.input_bytes = 118;
    assert!(matches!(
        read(&golden(), cap),
        Err(Error::Limit("input bytes"))
    ));
    cap.input_bytes = 63;
    assert!(matches!(
        read(&golden(), cap),
        Err(Error::Limit("input bytes"))
    ));
    let mut cap = limits();
    cap.records = 1;
    assert!(matches!(read(&golden(), cap), Err(Error::Limit("records"))));
    let mut cap = limits();
    cap.nesting = 3;
    assert!(matches!(read(&golden(), cap), Err(Error::Limit("nesting"))));
    cap.nesting = 0;
    assert!(matches!(read(&golden(), cap), Err(Error::Limit("nesting"))));
    let length = read(&golden(), limits()).unwrap().1.len() as u64;
    let mut cap = limits();
    cap.json_bytes = length;
    read(&golden(), cap).unwrap();
    cap.json_bytes -= 1;
    assert!(matches!(
        read(&golden(), cap),
        Err(Error::Limit("JSON bytes"))
    ));
    cap.json_bytes = 0;
    assert!(matches!(
        read(&golden(), cap),
        Err(Error::Limit("JSON bytes"))
    ));
}

struct ChoppyReader {
    source: Cursor<Vec<u8>>,
    interrupt: bool,
}
impl Read for ChoppyReader {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.interrupt = !self.interrupt;
        if self.interrupt {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let take = bytes.len().min(2);
        self.source.read(&mut bytes[..take])
    }
}
#[derive(Default)]
struct Sink {
    bytes: Vec<u8>,
    flushes: u32,
    zero: bool,
    broken: bool,
    flush_error: bool,
    interrupt: bool,
}
impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.broken {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        if self.zero {
            return Ok(0);
        }
        self.interrupt = !self.interrupt;
        if self.interrupt {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let take = bytes.len().min(3);
        self.bytes.extend_from_slice(&bytes[..take]);
        Ok(take)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.flushes += 1;
        if self.flush_error {
            Err(io::ErrorKind::BrokenPipe.into())
        } else {
            Ok(())
        }
    }
}

pub fn short_io_and_flush() {
    let mut storage = [0; 128];
    let (receipt, bytes) = SliceSink::new(&mut storage).finish(&Sample).unwrap();
    assert_eq!(bytes, golden());
    assert_eq!(receipt.total_bytes, bytes.len() as u64);
    for capacity in 0..golden().len() {
        let result = SliceSink::new(&mut storage[..capacity]).finish(&Sample);
        assert!(matches!(result, Err(Error::Io(_))), "capacity {capacity}");
    }
    // Incorrect declared lengths cannot publish a receipt or completed bytes.
    assert!(matches!(
        SliceSink::new(&mut storage).finish(&Incorrect {
            length: 40,
            ignore: false
        }),
        Err(Error::LengthMismatch)
    ));
    let mut sink = Sink::default();
    write_dense(&mut sink, &Sample).unwrap();
    assert_eq!(sink.bytes, golden());
    assert_eq!(sink.flushes, 1);
    let entries = entries();
    let registry = Registry::new(&entries).unwrap();
    let source = ChoppyReader {
        source: Cursor::new(golden()),
        interrupt: false,
    };
    let mut sink = Sink::default();
    DenseReader::new(source)
        .decode_json(&registry, limits(), None, &mut sink)
        .unwrap();
    assert_eq!(sink.bytes, read(&golden(), limits()).unwrap().1);
    assert_eq!(sink.flushes, 1);
    for mut sink in [
        Sink {
            zero: true,
            ..Sink::default()
        },
        Sink {
            broken: true,
            ..Sink::default()
        },
        Sink {
            flush_error: true,
            ..Sink::default()
        },
    ] {
        assert!(write_dense(&mut sink, &Sample).is_err());
        assert!(DenseReader::new(&golden()[..])
            .decode_json(&registry, limits(), None, &mut sink)
            .is_err());
    }
}

struct Incorrect {
    length: u64,
    ignore: bool,
}
impl DensePayload for Incorrect {
    fn format_id(&self) -> &str {
        ID
    }
    fn source_identity(&self) -> [u8; 32] {
        SOURCE
    }
    fn encoded_len(&self) -> Result<u64> {
        Ok(self.length)
    }
    fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> Result<()> {
        if self.ignore {
            let _ = w.u8(0);
            Ok(())
        } else {
            Sample.encode_body(w)
        }
    }
}
pub fn producer_length_failures() {
    for length in [0, 38, 40] {
        assert!(matches!(
            write_dense(
                &mut Vec::new(),
                &Incorrect {
                    length,
                    ignore: false
                }
            ),
            Err(Error::LengthMismatch)
        ));
    }
    assert!(matches!(
        write_dense(
            &mut Vec::new(),
            &Incorrect {
                length: 0,
                ignore: true
            }
        ),
        Err(Error::FailedWrite)
    ));
    let mut bytes = Vec::new();
    assert!(matches!(
        write_dense(
            &mut bytes,
            &Incorrect {
                length: u64::MAX,
                ignore: false
            }
        ),
        Err(Error::Overflow)
    ));
    assert!(bytes.is_empty());
}

fn no_value(
    _: &Header,
    _: DecodeLimits,
    _: &mut PayloadReader<'_>,
    _: &mut JsonWriter<'_>,
) -> Result<()> {
    Ok(())
}
fn unfinished(
    _: &Header,
    _: DecodeLimits,
    _: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    j.begin_array()
}
fn bad_order(
    _: &Header,
    _: DecodeLimits,
    _: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    j.end_array()
}
fn unread(
    _: &Header,
    _: DecodeLimits,
    _: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    j.null()
}
fn overflow(
    _: &Header,
    _: DecodeLimits,
    r: &mut PayloadReader<'_>,
    _: &mut JsonWriter<'_>,
) -> Result<()> {
    r.claim_records(u64::MAX, 2).map(|_| ())
}
fn zero_width(
    _: &Header,
    _: DecodeLimits,
    r: &mut PayloadReader<'_>,
    _: &mut JsonWriter<'_>,
) -> Result<()> {
    r.claim_records(0, 0).map(|_| ())
}
fn scalars(
    _: &Header,
    actual_limits: DecodeLimits,
    r: &mut PayloadReader<'_>,
    j: &mut JsonWriter<'_>,
) -> Result<()> {
    assert_eq!(actual_limits.input_bytes, 4096);
    assert_eq!(actual_limits.records, 16);
    assert_eq!(actual_limits.nesting, 4);
    assert_eq!(actual_limits.json_bytes, 4096);
    let mut bytes = [0; 39];
    r.bytes(&mut bytes)?;
    j.begin_object()?;
    j.field("escaped\"key")?;
    j.string("\n\\\"")?;
    j.field("flags")?;
    j.begin_array()?;
    j.bool(true)?;
    j.bool(false)?;
    j.null()?;
    j.end_array()?;
    j.end_object()
}
pub fn decoder_contracts() {
    for (callback, expected) in [
        (no_value as DecodeFn, 0),
        (unfinished, 0),
        (bad_order, 0),
        (unread, 1),
        (overflow, 2),
        (zero_width, 3),
    ] {
        let entries = [DecoderRegistration {
            source_decoder: None,
            format_id: ID,
            decode: callback,
        }];
        let result = DenseReader::new(&golden()[..]).decode_json(
            &Registry::new(&entries).unwrap(),
            limits(),
            None,
            &mut Vec::new(),
        );
        assert!(match expected {
            0 => matches!(result, Err(Error::JsonState)),
            1 => matches!(result, Err(Error::LengthMismatch)),
            2 => matches!(result, Err(Error::Overflow)),
            _ => matches!(result, Err(Error::NonCanonical("zero record width"))),
        });
    }
    let entries = [DecoderRegistration {
        source_decoder: None,
        format_id: ID,
        decode: scalars,
    }];
    let mut output = Vec::new();
    DenseReader::new(&golden()[..])
        .decode_json(
            &Registry::new(&entries).unwrap(),
            limits(),
            None,
            &mut output,
        )
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(
        value["payload"]["flags"],
        serde_json::json!([true, false, null])
    );
    assert_eq!(value["payload"]["escaped\"key"], "\n\\\"");
}

struct Empty<'a>(&'a str);
impl DensePayload for Empty<'_> {
    fn format_id(&self) -> &str {
        self.0
    }
    fn source_identity(&self) -> [u8; 32] {
        SOURCE
    }
    fn encoded_len(&self) -> Result<u64> {
        Ok(0)
    }
    fn encode_body<W: Write + ?Sized>(&self, _: &mut PayloadWriter<'_, W>) -> Result<()> {
        Ok(())
    }
}

pub fn identifier_boundaries() {
    for length in 1..=MAX_IDENTIFIER_BYTES {
        let id = "x".repeat(length);
        let mut bytes = Vec::new();
        let payload = Empty(&id);
        let receipt = write_dense(&mut bytes, &payload).unwrap();
        assert_eq!(receipt.total_bytes, 64 + ((length as u64 + 7) & !7));
        let entries = [DecoderRegistration {
            source_decoder: None,
            format_id: &id,
            decode: unread,
        }];
        DenseReader::new(&bytes[..])
            .decode_json(
                &Registry::new(&entries).unwrap(),
                limits(),
                Some(&SOURCE),
                &mut Vec::new(),
            )
            .unwrap();
        if !length.is_multiple_of(8) {
            bytes[64 + length] = 1;
            assert!(matches!(
                DenseReader::new(&bytes[..]).decode_json(
                    &Registry::new(&entries).unwrap(),
                    limits(),
                    None,
                    &mut Vec::new()
                ),
                Err(Error::Reserved)
            ));
        }
    }
    for id in ["", "has space", "\n", "\u{7f}", "é", &"x".repeat(256)] {
        assert!(matches!(
            write_dense(&mut Vec::new(), &Empty(id)),
            Err(Error::Identifier)
        ));
    }
    let mut bytes = golden();
    bytes[16..20].copy_from_slice(&256u32.to_le_bytes());
    assert!(matches!(read(&bytes, limits()), Err(Error::Identifier)));
    let mut bytes = golden();
    bytes[83..87].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(read(&bytes, limits()), Err(Error::Truncated)));
}

pub fn typed_payload() {
    let input = [1, 0, 0, 0];
    let mut source = input.as_slice();
    let mut reader = PayloadReader::bounded(&mut source, 4, limits()).unwrap();
    assert!(reader.claim_records(2, 4).is_err());
    reader.claim_records(1, 4).unwrap();
    assert_eq!(reader.u32().unwrap(), 1);
    reader.finish().unwrap();
    let mut source = input.as_slice();
    let mut reader = PayloadReader::bounded(&mut source, 4, limits()).unwrap();
    assert!(matches!(reader.finish(), Err(Error::LengthMismatch)));
    let mut source = input.as_slice();
    let mut reader = PayloadReader::bounded(&mut source, 3, limits()).unwrap();
    assert!(matches!(reader.u32(), Err(Error::Truncated)));
    let mut low = limits();
    low.input_bytes = 3;
    assert!(PayloadReader::bounded(&mut source, 4, low).is_err());
    let mut source = input.as_slice();
    low = limits();
    low.records = 0;
    let mut reader = PayloadReader::bounded(&mut source, 4, low).unwrap();
    assert!(reader.claim_records(1, 4).is_err());
    let mut source = input.as_slice();
    let mut reader = PayloadReader::bounded(&mut source, 0, limits()).unwrap();
    assert!(matches!(reader.finish(), Err(Error::Trailing)));

    let parse = |_: &Header, _: DecodeLimits, r: &mut PayloadReader<'_>| -> Result<_> {
        assert_eq!(r.u8()?, 7);
        assert_eq!(r.u16()?, 4660);
        let count = r.u32()?;
        r.claim_records(u64::from(count), 16)?;
        let mut rows = Vec::new();
        for _ in 0..count {
            rows.push((r.u64()?, r.i64()?));
        }
        Ok(rows)
    };
    let read = |bytes: &[u8], limits| {
        DenseReader::new(bytes).decode_payload(ID, limits, Some(&SOURCE), parse)
    };
    let bytes = golden();
    assert_eq!(read(&bytes, limits()).unwrap(), ROWS);
    for end in [0, 63, 80, bytes.len() - 1] {
        assert!(matches!(
            read(&bytes[..end], limits()),
            Err(Error::Truncated)
        ));
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(matches!(read(&extra, limits()), Err(Error::Trailing)));
    let mut wrong = bytes.clone();
    wrong[32] ^= 1;
    assert!(matches!(read(&wrong, limits()), Err(Error::SourceMismatch)));
    let mut wrong = bytes.clone();
    wrong[64] = b'x';
    assert!(matches!(
        read(&wrong, limits()),
        Err(Error::UnknownFormat(_))
    ));
    assert!(matches!(
        read(
            &bytes,
            DecodeLimits {
                records: 0,
                ..limits()
            }
        ),
        Err(Error::Limit("records"))
    ));
    assert!(matches!(
        read(
            &bytes,
            DecodeLimits {
                input_bytes: 0,
                ..limits()
            }
        ),
        Err(Error::Limit("input bytes"))
    ));
    assert!(matches!(
        DenseReader::new(bytes.as_slice()).decode_payload(ID, limits(), None, |_, _, _| Ok(())),
        Err(Error::LengthMismatch)
    ));
    assert_eq!(
        read(
            &bytes,
            DecodeLimits {
                nesting: 0,
                json_bytes: 0,
                ..limits()
            }
        )
        .unwrap(),
        ROWS
    );
}

pub fn narrow_signed_json() {
    struct Signed;
    impl DensePayload for Signed {
        fn format_id(&self) -> &str {
            ID
        }
        fn source_identity(&self) -> [u8; 32] {
            SOURCE
        }
        fn encoded_len(&self) -> Result<u64> {
            Ok(12)
        }
        fn encode_body<W: Write + ?Sized>(&self, w: &mut PayloadWriter<'_, W>) -> Result<()> {
            for v in [i32::MIN, 0, i32::MAX] {
                w.u32(v as u32)?;
            }
            Ok(())
        }
    }
    fn signed(
        _: &Header,
        _: DecodeLimits,
        r: &mut PayloadReader<'_>,
        j: &mut JsonWriter<'_>,
    ) -> Result<()> {
        j.begin_array()?;
        for _ in 0..3 {
            j.i32(r.u32()? as i32)?;
        }
        j.end_array()
    }
    let mut bytes = Vec::new();
    write_dense(&mut bytes, &Signed).unwrap();
    let entries = [DecoderRegistration {
        source_decoder: None,
        format_id: ID,
        decode: signed,
    }];
    let mut out = Vec::new();
    DenseReader::new(bytes.as_slice())
        .decode_json(
            &Registry::new(&entries).unwrap(),
            limits(),
            Some(&SOURCE),
            &mut out,
        )
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(json["payload"], serde_json::json!([i32::MIN, 0, i32::MAX]));
}

pub fn unexpected_original_source() {
    let mut bytes = Vec::new();
    write_dense(&mut bytes, &Sample).unwrap();
    let mut output = Vec::new();
    let source = OriginalSource {
        format_id: "sample-source.v1",
        bytes: &[],
    };
    let result = DenseReader::new(bytes.as_slice()).decode_json_with_source(
        &Registry::new(&entries()).unwrap(),
        limits(),
        None,
        Some(source),
        &mut output,
    );
    assert!(matches!(result,Err(Error::UnexpectedOriginalSource(id)) if id==ID));
    assert!(output.is_empty());
}

#[cfg(target_arch = "wasm32")]
pub fn run() -> u32 {
    round_trip();
    malformed_frames();
    registration_and_source();
    resource_limits();
    short_io_and_flush();
    producer_length_failures();
    decoder_contracts();
    identifier_boundaries();
    typed_payload();
    narrow_signed_json();
    unexpected_original_source();
    11
}
