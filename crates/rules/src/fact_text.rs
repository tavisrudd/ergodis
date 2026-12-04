//! Tab-separated fact files read into flat integer columns, and flat columns
//! written as such files ([`write`]).
//!
//! A fact file holds one tuple per line. A line is the bytes up to a `\n` or
//! the end of the file; one trailing `\r` is dropped, and a line of ASCII
//! whitespace alone is skipped. Every other line splits on `\t` into exactly
//! `arity` fields, and each field, with ASCII whitespace trimmed from both
//! ends, is one to ten decimal digits whose value fits a `u32`. Anything else
//! refuses the file: a field that is empty, too long, not decimal or too large
//! is [`FactErrorKind::Malformed`], and a line of well-formed fields whose
//! count is not the arity is [`FactErrorKind::Columns`]. The first offending
//! line in file order is the one reported.
//!
//! [`parse`] turns such text into one flat vector of stride `arity`, which is
//! the per-relation layout of `ergodis_contract::datalog::PreparedSource`, and
//! [`read`] does the same for a file. Both write each value straight into the
//! vector they return; no line, field or per-tuple record is materialized.
//!
//! **Parsing.** A line of plain fields (one to eight digits each, single tabs
//! between them, a `\n` after the last) is parsed eight bytes per field at a
//! time: one load finds the field's length from the first non-digit byte and
//! converts its digits with three multiplications. Any other line, including
//! every one this module refuses, takes a byte-at-a-time path that applies the
//! rules above in full, so the fast path only ever accepts lines the full rules
//! accept, with the same values.
//!
//! **Threads.** The text is cut into chunks of about [`CHUNK_BYTES`] that end
//! on line boundaries. With one thread the chunks are parsed in order into a
//! vector sized from an upper bound on the tuple count, and nothing is counted
//! first. With more (the `parallel` feature), a first pass counts each
//! chunk's lines, a prefix sum over those counts gives each chunk its own
//! cache-line-aligned range, and workers parse fixed private chunk ranges.
//! The controller closes alignment padding and gaps from blank lines once
//! after all workers join. The result and the error reported are
//! the same for every thread count.
//!
//! **Files.** On Unix [`read`] maps the file read-only rather than copying it
//! into a buffer, and hands each chunk's pages back to the kernel once the
//! chunk is parsed, so the resident set while reading is the result plus the
//! chunks in flight rather than the result plus the whole text. Elsewhere the
//! file is read into memory and parsed from there.

use std::fmt;
use std::path::Path;

/// Bytes per chunk, before each chunk is extended to the end of its last line.
pub const CHUNK_BYTES: usize = 1 << 20;

/// Why a fact file was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactErrorKind {
    /// A field is empty, longer than ten digits, not decimal, or above
    /// `u32::MAX`.
    Malformed,
    /// A line of well-formed fields has a field count other than the arity.
    Columns,
}

/// The first line of a fact text that breaks its rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FactError {
    /// One-based line number.
    pub line: u64,
    pub kind: FactErrorKind,
    /// The arity the text was read at.
    pub arity: usize,
}

impl fmt::Display for FactError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            FactErrorKind::Malformed => write!(f, "line {}: malformed fact", self.line),
            FactErrorKind::Columns => {
                write!(f, "line {}: expected {} columns", self.line, self.arity)
            }
        }
    }
}

impl std::error::Error for FactError {}

/// A fact file that could not be read or was refused.
#[derive(Debug)]
pub enum ReadError {
    Io(std::io::Error),
    Fact(FactError),
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Io(error) => error.fmt(f),
            ReadError::Fact(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<std::io::Error> for ReadError {
    fn from(error: std::io::Error) -> Self {
        ReadError::Io(error)
    }
}

impl From<FactError> for ReadError {
    fn from(error: FactError) -> Self {
        ReadError::Fact(error)
    }
}

/// Parse fact text into one flat vector of stride `arity`, in line order.
///
/// `threads` above one parses chunks concurrently when the crate is built
/// with the `parallel` feature; without it, or for a text of one chunk, the
/// calling thread parses everything. The result does not depend on it.
/// An arity whose minimum row width cannot fit in `usize` is refused with
/// [`FactErrorKind::Columns`] before parsing or allocating tuple storage.
pub fn parse(bytes: &[u8], arity: usize, threads: usize) -> Result<Vec<u32>, FactError> {
    parse_with(bytes, arity, threads, &|_, _| {})
}

/// [`parse`] over the contents of the file at `path`.
pub fn read(path: &Path, arity: usize, threads: usize) -> Result<Vec<u32>, ReadError> {
    #[cfg(all(unix, not(target_family = "wasm")))]
    {
        let file = std::fs::File::open(path)?;
        let map = mapped::FileMap::new(&file)?;
        Ok(parse_with(map.bytes(), arity, threads, &|start, end| {
            map.release(start, end)
        })?)
    }
    #[cfg(not(all(unix, not(target_family = "wasm"))))]
    {
        let bytes = std::fs::read(path)?;
        Ok(parse(&bytes, arity, threads)?)
    }
}

/// A chunk's first refusal: the byte offset where its line starts, and why.
type Refusal = (usize, FactErrorKind);

/// What a parsed chunk is told it may release: its byte range.
type Release<'r> = &'r (dyn Fn(usize, usize) + Sync);

fn parse_with(
    bytes: &[u8],
    arity: usize,
    threads: usize,
    release: Release<'_>,
) -> Result<Vec<u32>, FactError> {
    if arity.checked_mul(2).is_none() {
        return Err(refusal(bytes, 0, FactErrorKind::Columns, arity));
    }
    let bounds = chunk_bounds(bytes);
    #[cfg(feature = "parallel")]
    {
        let chunks = bounds.len() - 1;
        if threads > 1 && chunks > 1 {
            return parallel::parse(bytes, arity, threads.min(chunks), &bounds, release);
        }
    }
    let _ = threads;
    sequential(bytes, arity, &bounds, release)
}

/// Chunk starts and the end of the text: `bounds[c] .. bounds[c + 1]` is
/// chunk `c`. Each chunk but the last ends just after a `\n`, so every chunk
/// is whole lines. A chunk is empty when one line spans its nominal start.
fn chunk_bounds(bytes: &[u8]) -> Vec<usize> {
    let len = bytes.len();
    let chunks = len.div_ceil(CHUNK_BYTES).max(1);
    let mut bounds = Vec::with_capacity(chunks + 1);
    bounds.push(0);
    for c in 1..chunks {
        let nominal = (c * CHUNK_BYTES).max(bounds[c - 1]);
        // The first line start at or after `nominal`.
        let start = if nominal == 0 || bytes[nominal - 1] == b'\n' {
            nominal
        } else {
            bytes[nominal..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(len, |at| nominal + at + 1)
        };
        bounds.push(start);
    }
    bounds.push(len);
    bounds
}

/// Most tuples `len` bytes of text can hold: a tuple's line has at least
/// `arity` digits and `arity - 1` tabs, and every line but the last a `\n`.
fn tuple_bound(len: usize, arity: usize) -> usize {
    if arity == 0 {
        0
    } else {
        (len + 1) / (2 * arity)
    }
}

/// One thread: every chunk in order into one vector sized by
/// [`tuple_bound`], which is then cut to the tuples found. The vector's
/// untouched tail is address space that was never written, and giving it back
/// moves no data.
fn sequential(
    bytes: &[u8],
    arity: usize,
    bounds: &[usize],
    release: Release<'_>,
) -> Result<Vec<u32>, FactError> {
    let mut out = vec![0u32; tuple_bound(bytes.len(), arity) * arity];
    let mut filled = 0usize;
    for pair in bounds.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        match parse_range(bytes, start, end, arity, &mut out[filled..]) {
            Ok(tuples) => filled += tuples * arity,
            Err((at, kind)) => return Err(refusal(bytes, at, kind, arity)),
        }
        release(start, end);
    }
    out.truncate(filled);
    out.shrink_to_fit();
    Ok(out)
}

/// The error for a refusal at byte `at`, its line counted from the start.
#[cold]
fn refusal(bytes: &[u8], at: usize, kind: FactErrorKind, arity: usize) -> FactError {
    let line = 1 + bytes[..at].iter().filter(|&&b| b == b'\n').count() as u64;
    FactError { line, kind, arity }
}

/// Parse the whole lines in `bytes[start..end]` into `out`, at stride
/// `arity`, and return the tuples written; or the first refusal.
///
/// `out` must hold every tuple the range yields. Bytes past `end` may be read
/// (never interpreted) by the fast path, which looks at most a fixed window
/// ahead and only within `bytes`.
fn parse_range(
    bytes: &[u8],
    start: usize,
    end: usize,
    arity: usize,
    out: &mut [u32],
) -> Result<usize, Refusal> {
    match arity {
        1 => parse_lines::<1>(bytes, start, end, out),
        2 => parse_lines::<2>(bytes, start, end, out),
        3 => parse_lines::<3>(bytes, start, end, out),
        4 => parse_lines::<4>(bytes, start, end, out),
        _ => parse_lines_slow(bytes, start, end, arity, out),
    }
}

/// Bytes the fast path may look at from a line's start: four fields of up to
/// eight digits with their separators, plus the eight-byte load of the last.
const WINDOW: usize = 64;

/// The line loop for one arity: the fast path for plain lines, and the full
/// rules for any line it declines.
#[inline(never)]
fn parse_lines<const A: usize>(
    bytes: &[u8],
    start: usize,
    end: usize,
    out: &mut [u32],
) -> Result<usize, Refusal> {
    let mut at = start;
    let mut tuples = 0usize;
    // The fast path needs its window inside `bytes`; past this it never runs.
    let fast_end = bytes.len().saturating_sub(WINDOW - 1).min(end);
    while at < end {
        if at < fast_end {
            let window: &[u8; WINDOW] = bytes[at..at + WINDOW].try_into().unwrap();
            if let Some((values, used)) = fast_line::<A>(window) {
                let slot: &mut [u32; A] =
                    (&mut out[tuples * A..tuples * A + A]).try_into().unwrap();
                *slot = values;
                tuples += 1;
                at += used;
                continue;
            }
        }
        let (next, tuple) = slow_line(bytes, at, end, A, &mut out[tuples * A..])?;
        tuples += usize::from(tuple);
        at = next;
    }
    Ok(tuples)
}

/// The line loop for an arity the fast path does not cover.
fn parse_lines_slow(
    bytes: &[u8],
    start: usize,
    end: usize,
    arity: usize,
    out: &mut [u32],
) -> Result<usize, Refusal> {
    let mut at = start;
    let mut tuples = 0usize;
    while at < end {
        let (next, tuple) = slow_line(bytes, at, end, arity, &mut out[tuples * arity..])?;
        tuples += usize::from(tuple);
        at = next;
    }
    Ok(tuples)
}

const ZEROS: u64 = 0x3030_3030_3030_3030;
const HIGH: u64 = 0x8080_8080_8080_8080;
/// Added to a byte's digit value, sets its high bit exactly when the value is
/// above nine.
const ABOVE_NINE: u64 = 0x7676_7676_7676_7676;

/// A plain line at the start of `window`: `A` fields of one to eight digits,
/// a tab after each but the last and a `\n` after the last. Its values and
/// its length including the `\n`, or `None` for any other line.
#[inline(always)]
fn fast_line<const A: usize>(window: &[u8; WINDOW]) -> Option<([u32; A], usize)> {
    let mut values = [0u32; A];
    let mut at = 0usize;
    for (column, value) in values.iter_mut().enumerate() {
        let word = u64::from_le_bytes(window[at..at + 8].try_into().unwrap());
        // Each byte's digit value. A byte below `'0'` borrows from the bytes
        // above it, which only disturbs bytes after the first non-digit.
        let digits = word.wrapping_sub(ZEROS);
        // High bit set in each byte that is not a digit: a borrow, or a value
        // above nine. Carries again only move upward.
        let other = (digits.wrapping_add(ABOVE_NINE) | digits) & HIGH;
        // The field's length: the first non-digit byte, or eight.
        let len = (other.trailing_zeros() / 8) as usize;
        let separator = if column + 1 == A { b'\n' } else { b'\t' };
        if len == 0 || window[at + len] != separator {
            return None;
        }
        *value = eight_digits(digits, len);
        at += len + 1;
    }
    Some((values, at))
}

/// The value of the first `len` digits (one to eight) of `digits`, whose
/// bytes are digit values with the most significant first: shifted so that
/// they end at the top byte, behind zeros, then combined pairwise.
#[inline(always)]
fn eight_digits(digits: u64, len: usize) -> u32 {
    let v = digits << (8 * (8 - len));
    let v = (v.wrapping_mul(10 * 256 + 1) >> 8) & 0x00FF_00FF_00FF_00FF;
    let v = (v.wrapping_mul(100 * 65_536 + 1) >> 16) & 0x0000_FFFF_0000_FFFF;
    (v.wrapping_mul(10_000 * (1 << 32) + 1) >> 32) as u32
}

/// One line by the full rules, starting at `at` and ending at the next `\n`
/// or at `end`. Returns where the next line starts and whether a tuple was
/// written to the front of `out`.
#[cold]
#[inline(never)]
fn slow_line(
    bytes: &[u8],
    at: usize,
    end: usize,
    arity: usize,
    out: &mut [u32],
) -> Result<(usize, bool), Refusal> {
    let (stop, next) = match bytes[at..end].iter().position(|&b| b == b'\n') {
        Some(offset) => (at + offset, at + offset + 1),
        None => (end, end),
    };
    let mut line = &bytes[at..stop];
    if let Some(stripped) = line.strip_suffix(b"\r") {
        line = stripped;
    }
    if line.iter().all(u8::is_ascii_whitespace) {
        return Ok((next, false));
    }
    let mut columns = 0usize;
    for field in line.split(|&b| b == b'\t') {
        let field = field.trim_ascii();
        if field.is_empty() || field.len() > 10 || !field.iter().all(u8::is_ascii_digit) {
            return Err((at, FactErrorKind::Malformed));
        }
        let value = field
            .iter()
            .fold(0u64, |value, &digit| value * 10 + u64::from(digit - b'0'));
        let value = u32::try_from(value).map_err(|_| (at, FactErrorKind::Malformed))?;
        // A tuple always fits `out`; a line that turns out to be refused may
        // not, and what it wrote is never read.
        if columns < arity {
            if let Some(slot) = out.get_mut(columns) {
                *slot = value;
            }
        }
        columns += 1;
    }
    if columns != arity {
        return Err((at, FactErrorKind::Columns));
    }
    Ok((next, true))
}

/// Tuples per chunk of an output that [`write`] formats as one piece.
pub const WRITE_CHUNK_TUPLES: usize = 1 << 14;

/// Most decimal digits a `u32` takes.
const MAX_DIGITS: usize = 10;

/// How [`write_batched`] groups formatted text into writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteBatching {
    /// One thread writes at most once per this interval while it is still
    /// formatting: text formatted sooner stays in the buffer. The last write,
    /// once everything is formatted, is never held back, so an output
    /// formatted within the interval is written in one call as soon as it is
    /// done.
    pub min_interval: std::time::Duration,
    /// Most bytes of formatted text held at once, across every thread, and
    /// so the most memory the writer adds. A full buffer is written whatever
    /// the interval; the budget is raised to one chunk when it is smaller.
    pub max_bytes: usize,
}

impl Default for WriteBatching {
    /// Half a second between writes and an 8 MiB buffer.
    fn default() -> Self {
        Self {
            min_interval: std::time::Duration::from_millis(500),
            max_bytes: 8 << 20,
        }
    }
}

/// Write `tuples`, a flat column of stride `arity`, to the file at `path` as
/// fact text: one tuple per line, its values in decimal separated by single
/// tabs, each line ending in `\n`. [`read`] at the same arity returns
/// `tuples`. The writes are grouped by [`WriteBatching::default`].
///
/// `ErrorKind::InvalidInput` when `arity` is zero or does not divide the
/// column's length.
pub fn write(path: &Path, tuples: &[u32], arity: usize, threads: usize) -> std::io::Result<()> {
    write_batched(path, tuples, arity, threads, WriteBatching::default())
}

/// [`write`] with the writes grouped by `batching`.
///
/// The column is cut into chunks of [`WRITE_CHUNK_TUPLES`] tuples. One thread
/// formats them in order into a buffer of `batching.max_bytes` and writes the
/// buffer when it cannot hold the next chunk, when `batching.min_interval`
/// has passed since the last write, and once at the end. With more (the
/// `parallel` feature, on Unix), a first pass sums each chunk's digits, which
/// is its length in bytes, a prefix sum over the lengths gives each chunk its
/// offset in the file, and workers claim blocks of consecutive chunks, each
/// block as many chunks as the worker's share of `batching.max_bytes` holds,
/// format a block into a buffer of their own and write it at its offset in
/// one call. A worker's next block is elsewhere in the file, so the interval
/// does not apply there. The file's bytes are the same for every thread count
/// and every batching.
pub fn write_batched(
    path: &Path,
    tuples: &[u32],
    arity: usize,
    threads: usize,
    batching: WriteBatching,
) -> std::io::Result<()> {
    write_chunked(path, tuples, arity, threads, WRITE_CHUNK_TUPLES, batching)
}

fn write_chunked(
    path: &Path,
    tuples: &[u32],
    arity: usize,
    threads: usize,
    chunk_tuples: usize,
    batching: WriteBatching,
) -> std::io::Result<()> {
    if arity == 0 || !tuples.len().is_multiple_of(arity) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let mut file = std::fs::File::create(path)?;
    #[cfg(all(feature = "parallel", unix, not(target_family = "wasm")))]
    {
        let chunks = (tuples.len() / arity).div_ceil(chunk_tuples);
        if threads > 1 && chunks > 1 {
            return parallel_write::write(
                &file,
                tuples,
                arity,
                threads.min(chunks),
                chunk_tuples,
                batching.max_bytes,
            );
        }
    }
    let _ = threads;
    write_sequential(&mut file, tuples, arity, chunk_tuples, batching)
}

/// One thread's writer: chunks formatted in order into one buffer, which is
/// written when full, when the interval has passed, and at the end.
fn write_sequential(
    out: &mut impl std::io::Write,
    tuples: &[u32],
    arity: usize,
    chunk_tuples: usize,
    batching: WriteBatching,
) -> std::io::Result<()> {
    if tuples.is_empty() {
        return Ok(());
    }
    let chunk = chunk_bytes(chunk_tuples, arity)?;
    let total_chunk = chunk_bytes(tuples.len() / arity, arity)?;
    let mut buffer = vec![0u8; batching.max_bytes.min(total_chunk).max(chunk)];
    let mut filled = 0usize;
    let mut last = Clock::now();
    for piece in tuples.chunks(chunk_tuples * arity) {
        if buffer.len() - filled < chunk_bytes(piece.len() / arity, arity)? {
            out.write_all(&buffer[..filled])?;
            filled = 0;
            last = Clock::now();
        }
        filled += format_chunk(piece, arity, &mut buffer[filled..]);
        if last.passed(batching.min_interval) {
            out.write_all(&buffer[..filled])?;
            filled = 0;
            last = Clock::now();
        }
    }
    if filled > 0 {
        out.write_all(&buffer[..filled])?;
    }
    Ok(())
}

/// The time of the last write, where the target has a clock. WebAssembly
/// without a host clock has none, and its writer then writes only when the
/// buffer is full and at the end.
#[derive(Clone, Copy)]
struct Clock {
    #[cfg(not(target_family = "wasm"))]
    at: std::time::Instant,
}

impl Clock {
    fn now() -> Self {
        Self {
            #[cfg(not(target_family = "wasm"))]
            at: std::time::Instant::now(),
        }
    }

    /// Whether `interval` has passed since this time.
    fn passed(self, interval: std::time::Duration) -> bool {
        #[cfg(not(target_family = "wasm"))]
        {
            self.at.elapsed() >= interval
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = interval;
            false
        }
    }
}

/// Most bytes `tuples` tuples of `arity` values format to: every value at
/// its longest, and one separator after each.
fn chunk_bytes(tuples: usize, arity: usize) -> std::io::Result<usize> {
    tuples
        .checked_mul(arity)
        .and_then(|values| values.checked_mul(MAX_DIGITS + 1))
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "tuple chunk size overflows byte buffer length",
            )
        })
}

/// Decimal digits of `value`.
#[inline(always)]
fn digits(value: u32) -> usize {
    1 + usize::from(value >= 10)
        + usize::from(value >= 100)
        + usize::from(value >= 1_000)
        + usize::from(value >= 10_000)
        + usize::from(value >= 100_000)
        + usize::from(value >= 1_000_000)
        + usize::from(value >= 10_000_000)
        + usize::from(value >= 100_000_000)
        + usize::from(value >= 1_000_000_000)
}

/// Bytes `tuples` format to: each value's digits and one separator, a tab or
/// the line's `\n`, after each.
#[cfg(any(test, all(feature = "parallel", unix, not(target_family = "wasm"))))]
fn text_len(tuples: &[u32]) -> usize {
    tuples.iter().map(|&value| digits(value) + 1).sum()
}

/// Format whole tuples of stride `arity` into the start of `out` and return
/// the bytes written. `out` must hold [`chunk_bytes`] of them.
fn format_chunk(tuples: &[u32], arity: usize, out: &mut [u8]) -> usize {
    match arity {
        1 => format_lines::<1>(tuples, out),
        2 => format_lines::<2>(tuples, out),
        3 => format_lines::<3>(tuples, out),
        4 => format_lines::<4>(tuples, out),
        _ => format_lines_any(tuples, arity, out),
    }
}

/// The line loop for one arity.
#[inline(never)]
fn format_lines<const A: usize>(tuples: &[u32], out: &mut [u8]) -> usize {
    let mut at = 0;
    for tuple in tuples.chunks_exact(A) {
        for (column, &value) in tuple.iter().enumerate() {
            at = put_decimal(value, out, at);
            out[at] = if column + 1 == A { b'\n' } else { b'\t' };
            at += 1;
        }
    }
    at
}

/// The line loop for an arity above four.
#[inline(never)]
fn format_lines_any(tuples: &[u32], arity: usize, out: &mut [u8]) -> usize {
    let mut at = 0;
    for tuple in tuples.chunks_exact(arity) {
        for (column, &value) in tuple.iter().enumerate() {
            at = put_decimal(value, out, at);
            out[at] = if column + 1 == arity { b'\n' } else { b'\t' };
            at += 1;
        }
    }
    at
}

/// Write `value`'s decimal digits at `out[at..]`, last digit first, and
/// return the position after them.
#[inline(always)]
fn put_decimal(mut value: u32, out: &mut [u8], at: usize) -> usize {
    let end = at + digits(value);
    for slot in out[at..end].iter_mut().rev() {
        *slot = b'0' + (value % 10) as u8;
        value /= 10;
    }
    end
}

#[cfg(all(feature = "parallel", unix, not(target_family = "wasm")))]
mod parallel_write {
    use super::{chunk_bytes, format_chunk, text_len};
    use crate::workers::{self, Slot};
    use std::fs::File;
    use std::os::unix::fs::FileExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// One chunk's length in bytes on a cache line of its own.
    #[repr(C, align(64))]
    struct Length(AtomicU64);
    const _: () = assert!(size_of::<Length>() == 64 && align_of::<Length>() == 64);

    /// A worker's buffer and the first write error it met.
    type Scratch = (Vec<u8>, Option<std::io::Error>);

    pub(super) fn write(
        file: &File,
        tuples: &[u32],
        arity: usize,
        threads: usize,
        chunk_tuples: usize,
        max_bytes: usize,
    ) -> std::io::Result<()> {
        let stride = chunk_tuples * arity;
        let chunks = tuples.len().div_ceil(stride);
        let chunk = |c: usize| &tuples[c * stride..((c + 1) * stride).min(tuples.len())];
        // Pass one: each chunk's length, then each chunk's offset.
        let lengths: Vec<Length> = (0..chunks).map(|_| Length(AtomicU64::new(0))).collect();
        workers::run(chunks, threads, &|_, c| {
            lengths[c]
                .0
                .store(text_len(chunk(c)) as u64, Ordering::Relaxed);
        });
        let mut offsets = Vec::with_capacity(chunks + 1);
        let mut total = 0u64;
        offsets.push(0);
        for length in &lengths {
            total += length.0.load(Ordering::Relaxed);
            offsets.push(total);
        }
        file.set_len(total)?;
        // Pass two: each block of consecutive chunks formatted in its
        // worker's buffer and written at its offset in one call. A block is
        // as many chunks as the worker's share of the byte budget holds.
        let per_chunk = chunk_bytes(chunk_tuples, arity)?;
        let block = (max_bytes / threads / per_chunk).max(1);
        let blocks = chunks.div_ceil(block);
        let scratch: Vec<Slot<Scratch>> = (0..threads.min(blocks))
            .map(|_| Slot::new((vec![0u8; block * per_chunk], None)))
            .collect();
        workers::run(blocks, threads, &|worker, b| {
            scratch[worker].with(|(buffer, error)| {
                if error.is_some() {
                    return;
                }
                let first = b * block;
                let mut len = 0;
                for c in first..chunks.min(first + block) {
                    len += format_chunk(chunk(c), arity, &mut buffer[len..]);
                }
                let end = chunks.min(first + block);
                debug_assert_eq!(len as u64, offsets[end] - offsets[first]);
                if let Err(failure) = file.write_all_at(&buffer[..len], offsets[first]) {
                    *error = Some(failure);
                }
            });
        });
        for slot in scratch {
            if let (_, Some(error)) = slot.into_inner() {
                return Err(error);
            }
        }
        Ok(())
    }
}

#[cfg(feature = "parallel")]
mod parallel {
    use super::{parse_range, refusal, FactError, Refusal, Release};
    use crate::workers::{self, Slot};
    use std::sync::atomic::{AtomicU64, Ordering};

    /// One chunk's line count on a cache line of its own, so that workers
    /// finishing neighbouring chunks never write the same line.
    #[repr(C, align(64))]
    struct Counted(AtomicU64);
    const _: () = assert!(size_of::<Counted>() == 64 && align_of::<Counted>() == 64);

    /// One chunk of the parse pass: its range of the result, and how parsing
    /// it ended.
    type Claim<'o> = (&'o mut [u32], Result<usize, Refusal>);

    /// Lines in `bytes[start..end]`, a range of whole lines: its `\n` bytes, and
    /// one more for a final line without one. A bound on the tuples it yields.
    fn lines(bytes: &[u8], start: usize, end: usize) -> usize {
        let range = &bytes[start..end];
        // Whole 64-byte blocks, each summed in byte lanes, which a count over
        // the bytes one at a time does not compile to.
        let mut blocks = range.chunks_exact(64);
        let mut newlines = 0usize;
        for block in &mut blocks {
            let mut count = 0u8;
            for &byte in block {
                count += u8::from(byte == b'\n');
            }
            newlines += usize::from(count);
        }
        newlines += blocks.remainder().iter().filter(|&&b| b == b'\n').count();
        newlines + usize::from(range.last().is_some_and(|&b| b != b'\n'))
    }

    pub(super) fn parse(
        bytes: &[u8],
        arity: usize,
        threads: usize,
        bounds: &[usize],
        release: Release<'_>,
    ) -> Result<Vec<u32>, FactError> {
        let chunks = bounds.len() - 1;
        // Pass one: each chunk's line count, a bound on its tuples.
        let counts: Vec<Counted> = (0..chunks).map(|_| Counted(AtomicU64::new(0))).collect();
        workers::run(chunks, threads, &|_, c| {
            let count = lines(bytes, bounds[c], bounds[c + 1]) as u64;
            counts[c].0.store(count, Ordering::Relaxed);
        });
        let total: usize = counts
            .iter()
            .map(|c| c.0.load(Ordering::Relaxed) as usize)
            .sum();

        // Each parse range starts on a whole cache line, including a leading
        // bias for an allocator that aligns u32 more narrowly. The controller
        // later removes this padding without changing the returned Vec API.
        const LANE: usize = 64 / size_of::<u32>();
        let padding: usize = counts
            .iter()
            .map(|count| {
                let words = count.0.load(Ordering::Relaxed) as usize * arity;
                words.next_multiple_of(LANE) - words
            })
            .sum();
        let mut out = vec![0u32; total * arity + padding + LANE];
        let leading = (64 - out.as_ptr() as usize % 64) % 64 / size_of::<u32>();
        let mut claims: Vec<Slot<Claim<'_>>> = Vec::with_capacity(chunks);
        let mut rest = &mut out[leading..];
        for count in &counts {
            let words = count.0.load(Ordering::Relaxed) as usize * arity;
            let (padded, tail) = rest.split_at_mut(words.next_multiple_of(LANE));
            let range = &mut padded[..words];
            debug_assert_eq!(range.as_ptr() as usize % 64, 0);
            claims.push(Slot::new((range, Ok(0))));
            rest = tail;
        }
        workers::run(chunks, threads, &|_, c| {
            claims[c].with(|(range, outcome)| {
                *outcome = parse_range(bytes, bounds[c], bounds[c + 1], arity, range);
            });
            release(bounds[c], bounds[c + 1]);
        });
        let mut produced = Vec::with_capacity(chunks);
        for claim in claims {
            let (_, outcome) = claim.into_inner();
            match outcome {
                Ok(tuples) => produced.push(tuples),
                Err((at, kind)) => return Err(refusal(bytes, at, kind, arity)),
            }
        }

        // Controller-only compaction includes alignment gaps and blank lines.
        // copy_within is a bulk boundary operation, outside the parse loops.
        let mut filled = 0usize;
        let mut start = leading;
        for (count, &tuples) in counts.iter().zip(&produced) {
            let len = tuples * arity;
            if start != filled {
                out.copy_within(start..start + len, filled);
            }
            filled += len;
            start += (count.0.load(Ordering::Relaxed) as usize * arity).next_multiple_of(LANE);
        }
        out.truncate(filled);
        Ok(out)
    }
}

#[cfg(all(unix, not(target_family = "wasm")))]
mod mapped {
    use std::fs::File;
    use std::os::fd::AsRawFd;

    /// A file mapped read-only into this process.
    ///
    /// The mapping is private and never written. It reads what the file holds,
    /// so the file must not be truncated or rewritten while it is mapped: a
    /// truncated page faults with `SIGBUS`, as for any mapped reader.
    pub(super) struct FileMap {
        ptr: *const u8,
        len: usize,
    }

    // SAFETY: the mapping is read-only and owned by this value alone; shared
    // access hands out `&[u8]` only, which is `Sync`.
    unsafe impl Sync for FileMap {}

    /// The host's page size, which `madvise` ranges are aligned to.
    fn page_size() -> usize {
        // SAFETY: `sysconf` with a valid name has no preconditions.
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        usize::try_from(size).unwrap_or(4096).max(1)
    }

    impl FileMap {
        pub(super) fn new(file: &File) -> std::io::Result<Self> {
            let len = usize::try_from(file.metadata()?.len())
                .map_err(|_| std::io::Error::from(std::io::ErrorKind::FileTooLarge))?;
            if len == 0 {
                return Ok(Self {
                    ptr: std::ptr::NonNull::<u8>::dangling().as_ptr(),
                    len: 0,
                });
            }
            // SAFETY: a null hint, a non-zero length, read-only protection and
            // an open descriptor at offset zero ask for a fresh private
            // mapping of the file; the result is checked against `MAP_FAILED`.
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ,
                    libc::MAP_PRIVATE,
                    file.as_raw_fd(),
                    0,
                )
            };
            if std::ptr::eq(ptr, libc::MAP_FAILED) {
                return Err(std::io::Error::last_os_error());
            }
            Ok(Self {
                ptr: ptr.cast(),
                len,
            })
        }

        pub(super) fn bytes(&self) -> &[u8] {
            // SAFETY: `ptr` addresses `len` readable bytes for as long as `self`
            // lives (or is dangling with `len` zero), and nothing writes them.
            unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
        }

        /// Hand the whole pages inside `start..end` back to the kernel. They
        /// stay in the page cache and stay mapped; a later read faults them in
        /// again with the same contents, so this changes the resident set and
        /// never what [`FileMap::bytes`] reads.
        pub(super) fn release(&self, start: usize, end: usize) {
            let page = page_size();
            let first = start.div_ceil(page) * page;
            let last = end.min(self.len) / page * page;
            if last > first {
                // SAFETY: `first..last` is page aligned and inside this
                // mapping, and `MADV_DONTNEED` on a private file mapping that
                // was never written only drops page table entries.
                unsafe {
                    libc::madvise(
                        self.ptr.add(first).cast_mut().cast(),
                        last - first,
                        libc::MADV_DONTNEED,
                    )
                };
            }
        }
    }

    impl Drop for FileMap {
        fn drop(&mut self) {
            if self.len != 0 {
                // SAFETY: `ptr` and `len` are the mapping `new` made, released
                // once, and no borrow of `bytes` outlives `self`.
                unsafe { libc::munmap(self.ptr.cast_mut().cast(), self.len) };
            }
        }
    }
}

#[cfg(test)]
mod tests;
