#![forbid(unsafe_code)]

//! Shared dense certificate framing. Decoding is inspection, never verification.
//!
//! Producers use [`write_dense`] after solving. Consumers use [`DenseReader`]
//! with an explicit [`Registry`]; family callbacks cannot change the envelope.

use std::io::{self, Read, Write};

pub mod completion;
pub mod fields;

pub const VERSION: u32 = 1;
pub const PREFIX_BYTES: u32 = 64;
pub const MAX_IDENTIFIER_BYTES: usize = 255;
const MAGIC: &[u8; 8] = b"ERGDENS\0";

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("certificate I/O: {0}")]
    Io(#[from] io::Error),
    #[error("truncated certificate")]
    Truncated,
    #[error("trailing certificate bytes")]
    Trailing,
    #[error("unsupported envelope version {0}")]
    Version(u32),
    #[error("invalid envelope magic")]
    Magic,
    #[error("invalid format identifier")]
    Identifier,
    #[error("noncanonical header length")]
    HeaderLength,
    #[error("nonzero reserved field or padding")]
    Reserved,
    #[error("certificate arithmetic overflow")]
    Overflow,
    #[error("certificate limit exceeded: {0}")]
    Limit(&'static str),
    #[error("payload length differs from its declared length")]
    LengthMismatch,
    #[error("a previous payload write failed")]
    FailedWrite,
    #[error("unknown format: {0}")]
    UnknownFormat(String),
    #[error("original source required for format: {0}")]
    OriginalSourceRequired(String),
    #[error("original source is not accepted for format: {0}")]
    UnexpectedOriginalSource(String),
    #[error("format refused: {0}")]
    Refused(&'static str),
    #[error("duplicate format registration: {0}")]
    DuplicateFormat(String),
    #[error("source identity differs from the expected source")]
    SourceMismatch,
    #[error("noncanonical payload: {0}")]
    NonCanonical(&'static str),
    #[error("invalid JSON event order")]
    JsonState,
    #[error("JSON output: {0}")]
    Json(#[from] serde_json::Error),
}

fn identifier(value: &[u8]) -> Result<()> {
    if value.is_empty()
        || value.len() > MAX_IDENTIFIER_BYTES
        || !value.iter().all(|byte| (0x21..=0x7e).contains(byte))
    {
        return Err(Error::Identifier);
    }
    Ok(())
}

fn header_bytes(identifier_bytes: usize) -> u32 {
    PREFIX_BYTES + ((identifier_bytes as u32 + 7) & !7)
}

fn exact(reader: &mut dyn Read, bytes: &mut [u8]) -> Result<()> {
    reader.read_exact(bytes).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            Error::Truncated
        } else {
            Error::Io(error)
        }
    })
}

/// A producer's complete answer and witness, borrowed from its retained source.
pub trait DensePayload {
    fn format_id(&self) -> &str;
    fn source_identity(&self) -> [u8; 32];
    /// Checked arithmetic over result counts, without serializing a second time.
    fn encoded_len(&self) -> Result<u64>;
    fn encode_body<W: Write + ?Sized>(&self, writer: &mut PayloadWriter<'_, W>) -> Result<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteReceipt<'a> {
    pub format_id: &'a str,
    pub payload_bytes: u64,
    pub total_bytes: u64,
}

/// Bytes of the artifact `payload` encodes to, header included, for sizing
/// an output buffer before a timed operation starts.
pub fn artifact_bytes(payload: &impl DensePayload) -> Result<u64> {
    sizes(payload).map(|(_, _, total)| total)
}

/// A payload's checked header, payload and total byte counts.
fn sizes(payload: &impl DensePayload) -> Result<(u32, u64, u64)> {
    identifier(payload.format_id().as_bytes())?;
    let header_bytes = header_bytes(payload.format_id().len());
    let payload_bytes = payload.encoded_len()?;
    let total_bytes = u64::from(header_bytes)
        .checked_add(payload_bytes)
        .ok_or(Error::Overflow)?;
    Ok((header_bytes, payload_bytes, total_bytes))
}

/// Emit exactly one envelope and payload, then flush. A failed call has no receipt.
pub fn write_dense<'a, W: Write + ?Sized>(
    sink: &mut W,
    payload: &'a impl DensePayload,
) -> Result<WriteReceipt<'a>> {
    let id = payload.format_id();
    let (header_bytes, payload_bytes, total_bytes) = sizes(payload)?;
    let mut prefix = [0u8; PREFIX_BYTES as usize];
    prefix[0..4].copy_from_slice(&VERSION.to_le_bytes());
    prefix[4..12].copy_from_slice(MAGIC);
    prefix[12..16].copy_from_slice(&header_bytes.to_le_bytes());
    prefix[16..20].copy_from_slice(&(id.len() as u32).to_le_bytes());
    prefix[24..32].copy_from_slice(&payload_bytes.to_le_bytes());
    prefix[32..64].copy_from_slice(&payload.source_identity());
    sink.write_all(&prefix)?;
    sink.write_all(id.as_bytes())?;
    let padding = header_bytes as usize - PREFIX_BYTES as usize - id.len();
    sink.write_all(&[0; 7][..padding])?;
    let mut body = PayloadWriter {
        sink,
        remaining: payload_bytes,
        failed: false,
    };
    payload.encode_body(&mut body)?;
    if body.failed {
        return Err(Error::FailedWrite);
    }
    if body.remaining != 0 {
        return Err(Error::LengthMismatch);
    }
    sink.flush()?;
    Ok(WriteReceipt {
        format_id: id,
        payload_bytes,
        total_bytes,
    })
}

/// Bounded, allocation-free output for native and WASM callers.
/// Completion encodes and flushes one artifact before exposing its bytes.
/// A capacity or encoding failure returns neither bytes nor a receipt.
pub struct SliceSink<'a> {
    buffer: &'a mut [u8],
}

impl<'a> SliceSink<'a> {
    pub fn new(buffer: &'a mut [u8]) -> Self {
        Self { buffer }
    }

    pub fn finish<'p>(
        self,
        payload: &'p impl DensePayload,
    ) -> Result<(WriteReceipt<'p>, &'a [u8])> {
        let mut cursor = io::Cursor::new(self.buffer);
        let receipt = write_dense(&mut cursor, payload)?;
        let written = cursor.position() as usize;
        Ok((receipt, &cursor.into_inner()[..written]))
    }
}

/// Bounded scalar output. Families never write framing themselves.
pub struct PayloadWriter<'a, W: Write + ?Sized> {
    sink: &'a mut W,
    remaining: u64,
    failed: bool,
}

impl<W: Write + ?Sized> PayloadWriter<'_, W> {
    pub fn bytes(&mut self, bytes: &[u8]) -> Result<()> {
        if self.failed {
            return Err(Error::FailedWrite);
        }
        if bytes.len() as u64 > self.remaining {
            self.failed = true;
            return Err(Error::LengthMismatch);
        }
        if let Err(error) = self.sink.write_all(bytes) {
            self.failed = true;
            return Err(Error::Io(error));
        }
        self.remaining -= bytes.len() as u64;
        Ok(())
    }
    pub fn u8(&mut self, value: u8) -> Result<()> {
        self.bytes(&[value])
    }
    pub fn u16(&mut self, value: u16) -> Result<()> {
        self.bytes(&value.to_le_bytes())
    }
    pub fn u32(&mut self, value: u32) -> Result<()> {
        self.bytes(&value.to_le_bytes())
    }
    pub fn u64(&mut self, value: u64) -> Result<()> {
        self.bytes(&value.to_le_bytes())
    }
    pub fn i64(&mut self, value: i64) -> Result<()> {
        self.bytes(&value.to_le_bytes())
    }
}

/// Validated framing only. The source identity is a producer claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    format_id: String,
    source_identity: [u8; 32],
    payload_bytes: u64,
    total_bytes: u64,
}

impl Header {
    pub fn format_id(&self) -> &str {
        &self.format_id
    }
    pub fn source_identity(&self) -> &[u8; 32] {
        &self.source_identity
    }
    pub fn payload_bytes(&self) -> u64 {
        self.payload_bytes
    }
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }
}

/// Caller-selected bounds, required even for cold inspection.
#[derive(Clone, Copy, Debug)]
pub struct DecodeLimits {
    pub input_bytes: u64,
    pub records: u64,
    /// Maximum JSON nesting, including the common output object.
    pub nesting: u32,
    pub json_bytes: u64,
}

/// Bounded input shared by payload decoders and explicit record bindings.
pub struct PayloadReader<'a> {
    source: &'a mut dyn Read,
    remaining: u64,
    records: u64,
    max_records: u64,
}

impl<'a> PayloadReader<'a> {
    /// Read one explicitly sized record stream with the common byte/record bounds.
    /// This does not add framing or establish source or proof authority.
    pub fn bounded(source: &'a mut dyn Read, bytes: u64, limits: DecodeLimits) -> Result<Self> {
        if bytes > limits.input_bytes {
            return Err(Error::Limit("input bytes"));
        }
        Ok(Self {
            source,
            remaining: bytes,
            records: 0,
            max_records: limits.records,
        })
    }
    pub fn remaining(&self) -> u64 {
        self.remaining
    }
    pub fn bytes(&mut self, bytes: &mut [u8]) -> Result<()> {
        if bytes.len() as u64 > self.remaining {
            return Err(Error::Truncated);
        }
        exact(self.source, bytes)?;
        self.remaining -= bytes.len() as u64;
        Ok(())
    }
    pub fn u8(&mut self) -> Result<u8> {
        let mut b = [0; 1];
        self.bytes(&mut b)?;
        Ok(b[0])
    }
    pub fn u16(&mut self) -> Result<u16> {
        let mut b = [0; 2];
        self.bytes(&mut b)?;
        Ok(u16::from_le_bytes(b))
    }
    pub fn u32(&mut self) -> Result<u32> {
        let mut b = [0; 4];
        self.bytes(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }
    pub fn u64(&mut self) -> Result<u64> {
        let mut b = [0; 8];
        self.bytes(&mut b)?;
        Ok(u64::from_le_bytes(b))
    }
    pub fn i64(&mut self) -> Result<i64> {
        let mut b = [0; 8];
        self.bytes(&mut b)?;
        Ok(i64::from_le_bytes(b))
    }
    /// Require exact consumption and EOF before publishing a decoded record.
    pub fn finish(&mut self) -> Result<()> {
        if self.remaining != 0 {
            return Err(Error::LengthMismatch);
        }
        let mut extra = [0; 1];
        loop {
            match self.source.read(&mut extra) {
                Ok(0) => return Ok(()),
                Ok(_) => return Err(Error::Trailing),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(Error::Io(error)),
            }
        }
    }

    /// Account decoded records in a bounded legacy codec after its bytes were read.
    pub fn account_records(&mut self, count: u64) -> Result<()> {
        let records = self.records.checked_add(count).ok_or(Error::Overflow)?;
        if records > self.max_records {
            return Err(Error::Limit("records"));
        }
        self.records = records;
        Ok(())
    }

    /// Claim every array/tree count before allocating or iterating it.
    /// `minimum_bytes` must be a positive lower bound for one record.
    pub fn claim_records(&mut self, count: u64, minimum_bytes: u64) -> Result<usize> {
        if minimum_bytes == 0 {
            return Err(Error::NonCanonical("zero record width"));
        }
        let bytes = count.checked_mul(minimum_bytes).ok_or(Error::Overflow)?;
        if bytes > self.remaining {
            return Err(Error::Truncated);
        }
        let records = self.records.checked_add(count).ok_or(Error::Overflow)?;
        if records > self.max_records {
            return Err(Error::Limit("records"));
        }
        let count = usize::try_from(count).map_err(|_| Error::Overflow)?;
        self.records = records;
        Ok(count)
    }
}

/// One structural payload decoder. It must consume its whole payload and emit
/// exactly one JSON value. It neither verifies nor re-proves a claim.
pub type DecodeFn =
    fn(&Header, DecodeLimits, &mut PayloadReader<'_>, &mut JsonWriter<'_>) -> Result<()>;

/// Explicit original source encoding; no source-format guessing.
#[derive(Clone, Copy)]
pub struct OriginalSource<'a> {
    pub format_id: &'a str,
    pub bytes: &'a [u8],
}
pub type SourceDecodeFn = fn(
    &Header,
    DecodeLimits,
    OriginalSource<'_>,
    &mut PayloadReader<'_>,
    &mut JsonWriter<'_>,
) -> Result<()>;

#[derive(Clone, Copy)]
pub struct DecoderRegistration<'a> {
    pub format_id: &'a str,
    pub decode: DecodeFn,
    /// Presence declares that conversion requires an explicitly encoded source.
    pub source_decoder: Option<SourceDecodeFn>,
}
impl DecoderRegistration<'_> {
    pub const fn requires_source(&self) -> bool {
        self.source_decoder.is_some()
    }
}

/// Immutable caller-composed registration; no implicit global registrations.
pub struct Registry<'a> {
    entries: &'a [DecoderRegistration<'a>],
}

impl<'a> Registry<'a> {
    pub fn new(entries: &'a [DecoderRegistration<'a>]) -> Result<Self> {
        for (index, entry) in entries.iter().enumerate() {
            identifier(entry.format_id.as_bytes())?;
            if entries[..index]
                .iter()
                .any(|old| old.format_id == entry.format_id)
            {
                return Err(Error::DuplicateFormat(entry.format_id.to_owned()));
            }
        }
        Ok(Self { entries })
    }
    fn find(&self, id: &str) -> Result<&DecoderRegistration<'_>> {
        self.entries
            .iter()
            .find(|entry| entry.format_id == id)
            .ok_or_else(|| Error::UnknownFormat(id.to_owned()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authority {
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedMetadata {
    pub header: Header,
    pub records: u64,
    pub json_bytes: u64,
    pub authority: Authority,
}

/// Reads exactly one closed artifact. No legacy guessing or version fallback.
pub struct DenseReader<R> {
    source: R,
}

impl<R: Read> DenseReader<R> {
    pub fn new(source: R) -> Self {
        Self { source }
    }

    fn header(&mut self, limit: u64) -> Result<Header> {
        if limit < u64::from(PREFIX_BYTES) {
            return Err(Error::Limit("input bytes"));
        }
        let mut prefix = [0; PREFIX_BYTES as usize];
        exact(&mut self.source, &mut prefix)?;
        let word = |offset| u32::from_le_bytes(prefix[offset..offset + 4].try_into().unwrap());
        if &prefix[4..12] != MAGIC {
            return Err(Error::Magic);
        }
        if word(0) != VERSION {
            return Err(Error::Version(word(0)));
        }
        let length = word(16) as usize;
        if !(1..=MAX_IDENTIFIER_BYTES).contains(&length) {
            return Err(Error::Identifier);
        }
        let header_bytes = header_bytes(length);
        if word(12) != header_bytes {
            return Err(Error::HeaderLength);
        }
        if word(20) != 0 {
            return Err(Error::Reserved);
        }
        let payload_bytes = u64::from_le_bytes(prefix[24..32].try_into().unwrap());
        let total_bytes = u64::from(header_bytes)
            .checked_add(payload_bytes)
            .ok_or(Error::Overflow)?;
        if total_bytes > limit {
            return Err(Error::Limit("input bytes"));
        }
        let mut id = [0; MAX_IDENTIFIER_BYTES];
        exact(&mut self.source, &mut id[..length])?;
        identifier(&id[..length])?;
        let padding_bytes = header_bytes as usize - PREFIX_BYTES as usize - length;
        let mut padding = [0; 7];
        exact(&mut self.source, &mut padding[..padding_bytes])?;
        if padding.iter().any(|&byte| byte != 0) {
            return Err(Error::Reserved);
        }
        Ok(Header {
            format_id: String::from_utf8(id[..length].to_vec()).map_err(|_| Error::Identifier)?,
            source_identity: prefix[32..64].try_into().unwrap(),
            payload_bytes,
            total_bytes,
        })
    }

    /// Decode a known format to an owned family value without JSON. The callback
    /// must perform structural decoding only; successful decoding grants no proof
    /// authority. The value is returned only after exact payload and EOF checks.
    /// JSON nesting/output limits do not apply when no JSON is produced.
    pub fn decode_payload<T>(
        &mut self,
        format_id: &str,
        limits: DecodeLimits,
        expected_source: Option<&[u8; 32]>,
        decode: impl FnOnce(&Header, DecodeLimits, &mut PayloadReader<'_>) -> Result<T>,
    ) -> Result<T> {
        let header = self.header(limits.input_bytes)?;
        if header.format_id() != format_id {
            return Err(Error::UnknownFormat(header.format_id().to_owned()));
        }
        if expected_source.is_some_and(|expected| expected != header.source_identity()) {
            return Err(Error::SourceMismatch);
        }
        let mut payload = PayloadReader::bounded(&mut self.source, header.payload_bytes, limits)?;
        let value = decode(&header, limits, &mut payload)?;
        payload.finish()?;
        Ok(value)
    }

    /// Convert to a common inspection envelope, with decimal strings for wide
    /// integers. Output may be partial on failure and must not be published.
    pub fn decode_json(
        &mut self,
        registry: &Registry<'_>,
        limits: DecodeLimits,
        expected_source: Option<&[u8; 32]>,
        output: &mut dyn Write,
    ) -> Result<DecodedMetadata> {
        self.decode_json_with_source(registry, limits, expected_source, None, output)
    }

    pub fn decode_json_with_source(
        &mut self,
        registry: &Registry<'_>,
        limits: DecodeLimits,
        expected_source: Option<&[u8; 32]>,
        original_source: Option<OriginalSource<'_>>,
        output: &mut dyn Write,
    ) -> Result<DecodedMetadata> {
        completion::require_text_outside_window()?;
        let header = self.header(limits.input_bytes)?;
        if original_source.is_some_and(|s| s.bytes.len() as u64 > limits.input_bytes) {
            return Err(Error::Limit("original source bytes"));
        }
        if expected_source.is_some_and(|expected| expected != header.source_identity()) {
            return Err(Error::SourceMismatch);
        }
        let entry = registry.find(header.format_id())?;
        if entry.requires_source() && original_source.is_none() {
            return Err(Error::OriginalSourceRequired(header.format_id().to_owned()));
        }
        if !entry.requires_source() && original_source.is_some() {
            return Err(Error::UnexpectedOriginalSource(
                header.format_id().to_owned(),
            ));
        }
        if limits.nesting == 0 {
            return Err(Error::Limit("nesting"));
        }
        let mut output = Output {
            sink: output,
            written: 0,
            limit: limits.json_bytes,
            limited: false,
        };
        let mut payload = PayloadReader::bounded(&mut self.source, header.payload_bytes, limits)?;
        let result: Result<()> = (|| {
            output.write_all(b"{\"format\":")?;
            serde_json::to_writer(&mut output, header.format_id())?;
            output.write_all(b",\"source_identity\":\"")?;
            for byte in header.source_identity {
                write!(&mut output, "{byte:02x}")?;
            }
            output.write_all(b"\",\"authority\":\"none\",\"payload\":")?;
            let mut json = JsonWriter {
                sink: &mut output,
                stack: Vec::new(),
                root: false,
                max_depth: limits.nesting - 1,
            };
            if let Some(decode) = entry.source_decoder {
                decode(
                    &header,
                    limits,
                    original_source.ok_or_else(|| {
                        Error::OriginalSourceRequired(header.format_id().to_owned())
                    })?,
                    &mut payload,
                    &mut json,
                )?;
            } else {
                (entry.decode)(&header, limits, &mut payload, &mut json)?;
            }
            json.finish()?;
            payload.finish()?;
            output.write_all(b"}")?;
            output.flush()?;
            Ok(())
        })();
        if output.limited {
            return Err(Error::Limit("JSON bytes"));
        }
        result?;
        Ok(DecodedMetadata {
            header,
            records: payload.records,
            json_bytes: output.written,
            authority: Authority::None,
        })
    }
}

struct Output<'a> {
    sink: &'a mut dyn Write,
    written: u64,
    limit: u64,
    limited: bool,
}
impl Write for Output<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.limit - self.written {
            self.limited = true;
            return Err(io::Error::other("JSON output limit"));
        }
        let written = self.sink.write(bytes)?;
        self.written += written as u64;
        Ok(written)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.sink.flush()
    }
}

#[derive(Clone, Copy)]
enum Container {
    Array { first: bool },
    Object { first: bool, value_pending: bool },
}

/// Structural streaming JSON output. Wide integers always become decimal
/// strings. Event order, total output bytes and nesting are bounded.
pub struct JsonWriter<'a> {
    sink: &'a mut dyn Write,
    stack: Vec<Container>,
    root: bool,
    max_depth: u32,
}

impl JsonWriter<'_> {
    fn value(&mut self) -> Result<()> {
        match self.stack.last_mut() {
            Some(Container::Array { first }) => {
                if !*first {
                    self.sink.write_all(b",")?;
                }
                *first = false;
            }
            Some(Container::Object { value_pending, .. }) => {
                if !*value_pending {
                    return Err(Error::JsonState);
                }
                *value_pending = false;
            }
            None => {
                if self.root {
                    return Err(Error::JsonState);
                }
                self.root = true;
            }
        }
        Ok(())
    }
    pub fn field(&mut self, name: &str) -> Result<()> {
        let Some(Container::Object {
            first,
            value_pending,
        }) = self.stack.last_mut()
        else {
            return Err(Error::JsonState);
        };
        if *value_pending {
            return Err(Error::JsonState);
        }
        if !*first {
            self.sink.write_all(b",")?;
        }
        *first = false;
        *value_pending = true;
        serde_json::to_writer(&mut self.sink, name)?;
        self.sink.write_all(b":")?;
        Ok(())
    }
    fn begin(&mut self, container: Container, byte: u8) -> Result<()> {
        if self.stack.len() as u64 >= u64::from(self.max_depth) {
            return Err(Error::Limit("nesting"));
        }
        self.value()?;
        self.sink.write_all(&[byte])?;
        self.stack.push(container);
        Ok(())
    }
    pub fn begin_array(&mut self) -> Result<()> {
        self.begin(Container::Array { first: true }, b'[')
    }
    pub fn begin_object(&mut self) -> Result<()> {
        self.begin(
            Container::Object {
                first: true,
                value_pending: false,
            },
            b'{',
        )
    }
    pub fn end_array(&mut self) -> Result<()> {
        if !matches!(self.stack.last(), Some(Container::Array { .. })) {
            return Err(Error::JsonState);
        }
        self.stack.pop();
        self.sink.write_all(b"]")?;
        Ok(())
    }
    pub fn end_object(&mut self) -> Result<()> {
        if !matches!(
            self.stack.last(),
            Some(Container::Object {
                value_pending: false,
                ..
            })
        ) {
            return Err(Error::JsonState);
        }
        self.stack.pop();
        self.sink.write_all(b"}")?;
        Ok(())
    }
    pub fn string(&mut self, value: &str) -> Result<()> {
        self.value()?;
        serde_json::to_writer(&mut self.sink, value)?;
        Ok(())
    }
    pub fn u32(&mut self, value: u32) -> Result<()> {
        self.value()?;
        serde_json::to_writer(&mut self.sink, &value)?;
        Ok(())
    }
    /// Emit a narrow signed integer as an exact JSON number.
    pub fn i32(&mut self, value: i32) -> Result<()> {
        self.value()?;
        serde_json::to_writer(&mut self.sink, &value)?;
        Ok(())
    }
    pub fn bool(&mut self, value: bool) -> Result<()> {
        self.value()?;
        self.sink
            .write_all(if value { b"true" } else { b"false" })?;
        Ok(())
    }
    pub fn null(&mut self) -> Result<()> {
        self.value()?;
        self.sink.write_all(b"null")?;
        Ok(())
    }
    pub fn u64(&mut self, value: u64) -> Result<()> {
        self.value()?;
        write!(self.sink, "\"{value}\"")?;
        Ok(())
    }
    pub fn i64(&mut self, value: i64) -> Result<()> {
        self.value()?;
        write!(self.sink, "\"{value}\"")?;
        Ok(())
    }
    fn finish(self) -> Result<()> {
        if !self.root || !self.stack.is_empty() {
            Err(Error::JsonState)
        } else {
            Ok(())
        }
    }
}
