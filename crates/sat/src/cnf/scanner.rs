use super::MAX_CLAUSE_WIDTH;
use crate::outcome::{ParseError, Refusal, Shape};

/// A wider clause than `MAX_CLAUSE_WIDTH` is a shape this reader does not take, not a capacity.
const WIDTH_REFUSAL: ParseError = ParseError::Refused {
    refusal: Refusal::NotApplicable(Shape::Width),
    dimensions: None,
};

// A concrete visitor can force its body into each target specialization.
pub(super) trait Visitor<E> {
    fn consume(&mut self, clause: &mut [i32]) -> Result<(), E>;
}
impl<E, F: FnMut(&mut [i32]) -> Result<(), E>> Visitor<E> for F {
    #[inline(always)]
    fn consume(&mut self, clause: &mut [i32]) -> Result<(), E> {
        self(clause)
    }
}

/// Visit every clause as written, without storing any.
#[cfg(test)]
pub(super) fn scan_dimacs_clauses<E: From<ParseError>>(
    mut input: &[u8],
    mut consume: impl FnMut(&mut [i32]) -> Result<(), E>,
) -> Result<(u32, u32), E> {
    let mut scanner = DimacsScanner::default();
    let header = scan_dimacs_header(&mut scanner, &mut input)?;
    scan_dimacs_body(input, &mut scanner, &mut consume)?;
    Ok(header)
}

// Stop at the header so callers can prepare bounded clause storage before
// entering the body scan, without tokenizing the body twice. The input
// advances past the header; the remainder is the body.
pub(super) fn scan_dimacs_header(
    scanner: &mut DimacsScanner,
    input: &mut &[u8],
) -> Result<(u32, u32), ParseError> {
    let mut ignore = |_: &mut [i32]| Ok::<(), ParseError>(());
    let used = scanner.scan::<true, _>(input, &mut ignore)?;
    *input = &input[used..];
    if scanner.header.is_none() {
        scanner.byte(b'\n', &mut ignore)?;
    }
    scanner.header.ok_or(ParseError::SYNTAX)
}

#[multiversion::multiversion(
    targets(
        "x86_64+avx+avx2+avx512f+avx512bw+avx512vl+avx512vbmi+avx512vbmi2+bmi1",
        "x86_64+avx+avx2+avx512f+avx512bw+bmi1",
        "x86_64+avx+avx2+bmi1"
    ),
    dispatcher = "direct"
)]
pub(super) fn scan_dimacs_body<E: From<ParseError>>(
    input: &[u8],
    scanner: &mut DimacsScanner,
    consume: &mut impl Visitor<E>,
) -> Result<(), E> {
    multiversion::target::match_target! {
        "x86_64+avx512vbmi+avx512vbmi2+avx512vl" => {
            const _: () = assert!(multiversion::target::target_cfg_f!(all(
                target_feature = "avx512vbmi",
                target_feature = "avx512vbmi2",
                target_feature = "avx512vl"
            )), "batch dispatch requires VBMI, VBMI2 and AVX-512VL together");
            // SAFETY: entry dispatch enables VBMI, VBMI2 and AVX-512VL.
            unsafe { scan_dimacs_body_kernel::<64, true, _>(input, scanner, consume) }
        },
        "x86_64+avx512bw" => {
            // SAFETY: dispatch selects a kernel with AVX-512F and BW enabled.
            unsafe { scan_dimacs_body_kernel::<64, false, _>(input, scanner, consume) }
        },
        "x86_64+avx2" => {
            // SAFETY: dispatch selects a kernel with AVX2 enabled.
            unsafe { scan_dimacs_body_kernel::<32, false, _>(input, scanner, consume) }
        },
        _ => {
            // SAFETY: the zero-width kernel uses only portable operations.
            unsafe { scan_dimacs_body_kernel::<0, false, _>(input, scanner, consume) }
        },
    }
}

// WIDTH is zero for the portable kernel, 32 with AVX2, or 64 with AVX-512F/BW.
// BATCH additionally requires AVX-512VL, VBMI and VBMI2. The caller must
// enable the corresponding features before entering the loop.
#[inline(always)]
unsafe fn scan_dimacs_body_kernel<const WIDTH: usize, const BATCH: bool, E: From<ParseError>>(
    input: &[u8],
    scanner: &mut DimacsScanner,
    consume: &mut impl Visitor<E>,
) -> Result<(), E> {
    const { assert!((WIDTH == 0 || WIDTH == 32 || WIDTH == 64) && (!BATCH || WIDTH == 64)) };
    #[cfg(test)]
    let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    if WIDTH == 0 {
        scanner.scan::<false, _>(input, consume)?;
    } else {
        #[cfg(target_arch = "x86_64")]
        // SAFETY: the caller enables the features selected by WIDTH.
        unsafe {
            scanner.scan_simd::<WIDTH, BATCH, _>(input, consume)?;
        }
    }
    scanner.byte(b'\n', consume)?;
    let header = scanner.header.ok_or(ParseError::SYNTAX)?;
    if scanner.clause_len != 0 || scanner.observed != header.1 {
        return Err(ParseError::SYNTAX.into());
    }
    Ok(())
}

// One instance per parse, built in the caller's frame and borrowed by every
// scan. The clause buffer sits at offset zero so the vector batch loop
// addresses clause slots from the scanner's own base register; an offset
// buffer costs a second, spilled base. The loop scalars follow it together,
// ahead of the token buffer.
#[repr(C)]
pub(super) struct DimacsScanner {
    clause: [i32; MAX_CLAUSE_WIDTH],
    clause_len: usize,
    token_len: usize,
    header_word: usize,
    header: Option<(u32, u32)>,
    observed: u32,
    header_variables: u32,
    header_clauses: u32,
    line_start: bool,
    comment: bool,
    comment_boundary: bool,
    pub(super) source_is_ascii: bool,
    pub(super) non_token_comments: bool,
    token: [u8; 32],
}
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<DimacsScanner>() == 4184 && align_of::<DimacsScanner>() == 8);
#[cfg(target_pointer_width = "32")]
const _: () = assert!(size_of::<DimacsScanner>() == 4172 && align_of::<DimacsScanner>() == 4);

impl Default for DimacsScanner {
    fn default() -> Self {
        Self {
            clause: [0; MAX_CLAUSE_WIDTH],
            clause_len: 0,
            token_len: 0,
            header_word: 0,
            header: None,
            observed: 0,
            header_variables: 0,
            header_clauses: 0,
            line_start: true,
            comment: false,
            comment_boundary: false,
            source_is_ascii: true,
            non_token_comments: false,
            token: [0; 32],
        }
    }
}

// Complete and split tokens use the same DIMACS transitions.
macro_rules! finish_dimacs_header_line {
    ($scanner:ident) => {
        if $scanner.header_word != 0 {
            if $scanner.header_word != 5 {
                return Err(ParseError::SYNTAX.into());
            }
            $scanner.header = Some(($scanner.header_variables, $scanner.header_clauses));
            $scanner.header_word = 0;
        }
    };
}

macro_rules! begin_dimacs_word {
    ($scanner:ident, $byte:ident, $comment:block) => {
        if $scanner.line_start {
            $scanner.line_start = false;
            if $byte == b'c' {
                $scanner.comment = true;
                $scanner.comment_boundary = true;
                $comment
            }
            if $byte == b'p' {
                if $scanner.header.is_some() || $scanner.observed != 0 || $scanner.clause_len != 0 {
                    return Err(ParseError::SYNTAX.into());
                }
                $scanner.header_word = 1;
            }
        }
    };
}

macro_rules! checked_dimacs_digit {
    ($value:ident, $digit:expr) => {
        $value
            .checked_mul(10)
            .and_then(|value| value.checked_add(u32::from($digit)))
            .ok_or(ParseError::SYNTAX)?
    };
}

// Combine validated decimal digits or reduce a three- to eight-digit word.
macro_rules! dimacs_prefix_value {
    ($first:expr; 1) => {
        u32::from($first)
    };
    ($first:expr, $second:expr; 2) => {
        u32::from($first) * 10 + u32::from($second)
    };
    ($word:expr, $count:expr) => {{
        let mut packed = ($word & 0x0f0f_0f0f_0f0f_0f0f) << ((8 - $count) * 8);
        packed = (packed.wrapping_mul(10) + (packed >> 8)) & 0x00ff_00ff_00ff_00ff;
        packed = (packed.wrapping_mul(100) + (packed >> 16)) & 0x0000_ffff_0000_ffff;
        packed.wrapping_mul(10_000).wrapping_add(packed >> 32) as u32
    }};
}

// Classify the first eight bytes together, then collapse digit pairs, groups
// of four and the full word. Short tails retain checked scalar accumulation.
macro_rules! scan_dimacs_digits {
    ($bytes:ident, $offset:ident) => {{
        'digits: {
            let mut value = 0_u32;
            if let Some(chunk) = $bytes.get($offset..).and_then(<[u8]>::first_chunk::<8>) {
                // Little-endian decoding puts the first digit in the low byte on every host.
                let word = u64::from_le_bytes(*chunk);
                // Most short clauses use one- and two-digit literals. Extract
                // those directly from the loaded word before the full reduction.
                let first = (word as u8).wrapping_sub(b'0');
                if first <= 9 {
                    let second = ((word >> 8) as u8).wrapping_sub(b'0');
                    if second > 9 {
                        $offset += 1;
                        break 'digits dimacs_prefix_value!(first; 1);
                    }
                    let third = ((word >> 16) as u8).wrapping_sub(b'0');
                    if third > 9 {
                        $offset += 2;
                        break 'digits dimacs_prefix_value!(first, second; 2);
                    }
                }
                // Carries after a non-digit cannot change the first marked byte.
                let invalid = (word.wrapping_add(0x4646_4646_4646_4646)
                    | word.wrapping_sub(0x3030_3030_3030_3030))
                    & 0x8080_8080_8080_8080;
                let count = (invalid.trailing_zeros() / 8) as usize;
                if count != 0 {
                    value = dimacs_prefix_value!(word, count);
                    $offset += count;
                }
                if count < 8 {
                    break 'digits value;
                }
            }
            while $offset < $bytes.len() {
                let digit = $bytes[$offset].wrapping_sub(b'0');
                if digit > 9 {
                    break;
                }
                value = checked_dimacs_digit!(value, digit);
                $offset += 1;
            }
            value
        }
    }};
}

// Return whitespace, digit, sign and newline masks for one complete block.
// The caller must enable AVX2 for 32 bytes or AVX-512F/BW for 64 bytes.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn dimacs_byte_masks<const WIDTH: usize>(bytes: &[u8]) -> [u64; 4] {
    use core::arch::x86_64::*;
    const { assert!(WIDTH == 0 || WIDTH == 32 || WIDTH == 64) };
    if WIDTH == 32 {
        let chunk = bytes.first_chunk::<32>().unwrap();
        // SAFETY: chunk contains the full load and the caller enables AVX2.
        unsafe {
            let input = _mm256_loadu_si256(chunk.as_ptr().cast());
            let newline = _mm256_cmpeq_epi8(input, _mm256_set1_epi8(b'\n' as i8));
            let whitespace = _mm256_or_si256(
                _mm256_or_si256(
                    newline,
                    _mm256_cmpeq_epi8(input, _mm256_set1_epi8(b' ' as i8)),
                ),
                _mm256_or_si256(
                    _mm256_cmpeq_epi8(input, _mm256_set1_epi8(b'\t' as i8)),
                    _mm256_cmpeq_epi8(
                        _mm256_or_si256(input, _mm256_set1_epi8(1)),
                        _mm256_set1_epi8(13),
                    ),
                ),
            );
            let digit = _mm256_sub_epi8(input, _mm256_set1_epi8(b'0' as i8));
            let digits = _mm256_cmpeq_epi8(
                _mm256_max_epu8(digit, _mm256_set1_epi8(9)),
                _mm256_set1_epi8(9),
            );
            let signs = _mm256_or_si256(
                _mm256_cmpeq_epi8(input, _mm256_set1_epi8(b'+' as i8)),
                _mm256_cmpeq_epi8(input, _mm256_set1_epi8(b'-' as i8)),
            );
            [whitespace, digits, signs, newline]
                .map(|mask| _mm256_movemask_epi8(mask) as u32 as u64)
        }
    } else {
        let chunk = bytes.first_chunk::<64>().unwrap();
        // SAFETY: chunk contains the full load and the caller enables AVX-512F/BW.
        unsafe {
            let input = _mm512_loadu_si512(chunk.as_ptr().cast());
            let newline = _mm512_cmpeq_epi8_mask(input, _mm512_set1_epi8(b'\n' as i8));
            let whitespace = newline
                | _mm512_cmpeq_epi8_mask(input, _mm512_set1_epi8(b' ' as i8))
                | _mm512_cmpeq_epi8_mask(input, _mm512_set1_epi8(b'\t' as i8))
                | _mm512_cmpeq_epi8_mask(
                    _mm512_or_si512(input, _mm512_set1_epi8(1)),
                    _mm512_set1_epi8(13),
                );
            let digit = _mm512_sub_epi8(input, _mm512_set1_epi8(b'0' as i8));
            let digits = _mm512_cmple_epu8_mask(digit, _mm512_set1_epi8(9));
            let signs = _mm512_cmpeq_epi8_mask(input, _mm512_set1_epi8(b'+' as i8))
                | _mm512_cmpeq_epi8_mask(input, _mm512_set1_epi8(b'-' as i8));
            [whitespace, digits, signs, newline]
        }
    }
}

impl DimacsScanner {
    // Complete tokens borrow their input directly. The bounded carry buffer
    // holds a token that reaches the end of the input or a vector block's
    // handoff to the scalar tail, and an overlong zero-padded token.
    #[inline(always)]
    fn scan<const HEADER: bool, E: From<ParseError>>(
        &mut self,
        bytes: &[u8],
        consume: &mut impl Visitor<E>,
    ) -> Result<usize, E> {
        let mut offset = 0;
        while offset < bytes.len() {
            if self.comment {
                while offset < bytes.len() && bytes[offset] != b'\n' {
                    self.source_is_ascii &= bytes[offset].is_ascii();
                    if self.comment_boundary {
                        self.non_token_comments |= !bytes[offset].is_ascii_whitespace();
                        self.comment_boundary = false;
                    }
                    offset += 1;
                }
                if offset == bytes.len() {
                    break;
                }
            }
            let byte = bytes[offset];
            if self.token_len != 0 {
                self.byte(byte, consume)?;
                offset += 1;
                if HEADER && self.header.is_some() {
                    break;
                }
                continue;
            }
            if byte.is_ascii_whitespace() {
                if byte == b'\n' {
                    finish_dimacs_header_line!(self);
                    self.comment = false;
                    self.line_start = true;
                }
                offset += 1;
                if HEADER && self.header.is_some() {
                    break;
                }
                continue;
            }
            begin_dimacs_word!(self, byte, {
                offset += 1;
                continue;
            });
            let start = offset;
            if self.header_word == 0 || self.header_word >= 3 {
                let negative = byte == b'-';
                if negative || byte == b'+' {
                    offset += 1;
                }
                let digits_start = offset;
                let magnitude = scan_dimacs_digits!(bytes, offset);
                if offset < bytes.len() {
                    if offset == digits_start || !bytes[offset].is_ascii_whitespace() {
                        return Err(ParseError::SYNTAX.into());
                    }
                    self.finish_number(magnitude, negative, consume)?;
                    continue;
                }
            } else {
                while offset < bytes.len() && !bytes[offset].is_ascii_whitespace() {
                    offset += 1;
                }
                if offset < bytes.len() {
                    self.finish_word(&bytes[start..offset], consume)?;
                    continue;
                }
            }
            for &byte in &bytes[start..offset] {
                self.byte(byte, consume)?;
            }
        }
        Ok(offset)
    }

    // A block leaves its final partial token untouched for the next block or
    // the scalar tail. Unusual states and the bounded tail retain the
    // portable transitions.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    unsafe fn scan_simd<const WIDTH: usize, const BATCH: bool, E: From<ParseError>>(
        &mut self,
        mut bytes: &[u8],
        consume: &mut impl Visitor<E>,
    ) -> Result<(), E> {
        const { assert!(WIDTH == 0 || WIDTH == 32 || WIDTH == 64) };
        let (limit, clauses) = if BATCH {
            let (variables, clauses) = self.header.ok_or(ParseError::SYNTAX)?;
            (variables.min(i32::MAX as u32), clauses)
        } else {
            (0, 0)
        };
        let mut clause_start = 0_u16;
        'blocks: loop {
            while self.comment || self.token_len != 0 || self.header_word != 0 {
                let Some((&byte, rest)) = bytes.split_first() else {
                    break;
                };
                if BATCH {
                    self.compact_pending_clause(&mut clause_start)?;
                }
                self.byte(byte, consume)?;
                bytes = rest;
            }
            // Complete numeric batches preserve the ready state. Re-enter
            // byte transitions only after an exceptional word changes it.
            'ready: loop {
                let Some(block) = bytes.get(..WIDTH + 8) else {
                    break 'blocks;
                };
                // SAFETY: the whole block is present and the caller enables its ISA.
                let [whitespace, digits, signs, newlines] =
                    unsafe { dimacs_byte_masks::<WIDTH>(block) };
                let mut packed = 0;
                if BATCH {
                    let window = block.first_chunk::<72>().unwrap();
                    // SAFETY: BATCH entry enables byte permutes, compression and
                    // masked lane arithmetic; window bounds every source load.
                    let (advance, metadata) = unsafe {
                        self.scan_vbmi_block(
                            window,
                            [whitespace, digits, signs, newlines],
                            limit,
                            clauses,
                            &mut clause_start,
                            consume,
                        )?
                    };
                    if let Some(advance) = advance {
                        bytes = &bytes[advance..];
                        continue 'ready;
                    }
                    self.compact_pending_clause(&mut clause_start)?;
                    packed = metadata;
                }
                let valid = u64::MAX >> (64 - WIDTH);
                let mut cursor = 0;
                loop {
                    let remaining = u64::MAX << cursor;
                    let content = !whitespace & valid & remaining;
                    if content == 0 {
                        self.line_start |= newlines & remaining != 0;
                        bytes = &bytes[WIDTH..];
                        if BATCH {
                            continue 'ready;
                        }
                        continue 'blocks;
                    }
                    let metadata = packed as u8;
                    let start = if BATCH && packed != 0 {
                        self.line_start = metadata & 64 != 0;
                        packed >>= 8;
                        usize::from(metadata & 63)
                    } else {
                        let start = content.trailing_zeros() as usize & (WIDTH - 1);
                        self.line_start |= newlines & remaining & ((1_u64 << start) - 1) != 0;
                        start
                    };
                    let byte = block[start];
                    if self.line_start && matches!(byte, b'c' | b'p') {
                        self.byte(byte, consume)?;
                        bytes = &bytes[start + 1..];
                        continue 'blocks;
                    }
                    let endings = whitespace & (u64::MAX << start);
                    if endings == 0 {
                        if start == 0 {
                            break 'blocks;
                        }
                        bytes = &bytes[start..];
                        if BATCH {
                            continue 'ready;
                        }
                        continue 'blocks;
                    }
                    let end = endings.trailing_zeros() as usize & (WIDTH - 1);
                    let signed = signs & (1_u64 << start) != 0;
                    let digit_start = start + usize::from(signed);
                    if end <= digit_start {
                        return Err(ParseError::SYNTAX.into());
                    }
                    let length = end - digit_start;
                    let token_digits = (u64::MAX >> (64 - length)) << digit_start;
                    if digits & token_digits != token_digits {
                        return Err(ParseError::SYNTAX.into());
                    }
                    let magnitude = if length <= 8 {
                        // The block's extra eight bytes cover every digit lookahead.
                        let chunk = block[digit_start..].first_chunk::<8>().unwrap();
                        let word = u64::from_le_bytes(*chunk);
                        match length {
                            1 => dimacs_prefix_value!((word as u8) & 15; 1),
                            2 => {
                                dimacs_prefix_value!((word as u8) & 15, ((word >> 8) as u8) & 15; 2)
                            }
                            _ => dimacs_prefix_value!(word, length),
                        }
                    } else {
                        parse_dimacs_decimal(&block[digit_start..end])?
                    };
                    self.line_start = false;
                    self.finish_number(magnitude, byte == b'-', consume)?;
                    cursor = end;
                }
            }
        }
        if BATCH {
            self.compact_pending_clause(&mut clause_start)?;
        }
        self.scan::<false, _>(bytes, consume).map(drop)
    }

    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn compact_pending_clause(&mut self, start: &mut u16) -> Result<(), ParseError> {
        let from = usize::from(*start);
        if from == 0 {
            return Ok(());
        }
        let mut offset = 0;
        while offset + 8 <= self.clause_len {
            let chunk = *self
                .clause
                .get(from + offset..)
                .and_then(|tail| tail.first_chunk::<8>())
                .ok_or(WIDTH_REFUSAL)?;
            let target = self
                .clause
                .get_mut(offset..)
                .and_then(|tail| tail.first_chunk_mut::<8>())
                .ok_or(WIDTH_REFUSAL)?;
            *target = chunk;
            offset += 8;
        }
        for lane in 0..8 {
            if offset + lane < self.clause_len {
                let value = *self.clause.get(from + offset + lane).ok_or(WIDTH_REFUSAL)?;
                *self.clause.get_mut(offset + lane).ok_or(WIDTH_REFUSAL)? = value;
            }
        }
        *start = 0;
        Ok(())
    }

    // Compact only eight starts in registers; no position buffer is written.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    unsafe fn scan_vbmi_block<E: From<ParseError>>(
        &mut self,
        block: &[u8; 72],
        masks: [u64; 4],
        limit: u32,
        clauses: u32,
        clause_start: &mut u16,
        consume: &mut impl Visitor<E>,
    ) -> Result<(Option<usize>, u64), E> {
        use core::arch::x86_64::*;
        const BATCH_WORDS: usize = core::mem::size_of::<__m256i>() / core::mem::size_of::<i32>();
        let [white, digits, signs, newlines] = masks;
        let content = !white;
        let starts = content & ((white << 1) | 1);
        let ends = white & (content << 1);
        // SAFETY: the caller enables AVX-512F/BW/VL, VBMI and VBMI2. block
        // holds the whole 64-byte source; permutes select only its low six bits.
        unsafe {
            let positions = _mm512_setr_epi64(
                0x0706050403020100,
                0x0f0e0d0c0b0a0908,
                0x1716151413121110,
                0x1f1e1d1c1b1a1918,
                0x2726252423222120,
                0x2f2e2d2c2b2a2928,
                0x3736353433323130,
                0x3f3e3d3c3b3a3938,
            );
            let end_bytes = _mm512_maskz_compress_epi8(ends, positions);
            let last =
                (_mm_cvtsi128_si64(_mm512_castsi512_si128(end_bytes)) as u64 >> 56) as usize & 63;
            if last == 0 {
                return Ok((None, 0));
            }
            // Positions use six bits and an optional-sign bit. Line flags
            // are only needed by the ordered exceptional-word path below.
            let metadata =
                _mm512_mask_add_epi8(positions, signs, positions, _mm512_set1_epi8(-128));
            let metadata = _mm512_maskz_compress_epi8(starts, metadata);
            'decode: {
                let invalid = content & !(digits | (signs & starts));
                let mut first = usize::from(*clause_start);
                let origin = first + self.clause_len;
                // Do not numerically decode comment text or another lexical exception.
                if invalid & ((1_u64 << last) - 1) != 0 || origin > self.clause.len() - BATCH_WORDS
                {
                    break 'decode;
                }
                let firsts = _mm512_cvtepu8_epi64(_mm512_castsi512_si128(metadata));
                let offsets = _mm512_and_si512(firsts, _mm512_set1_epi64(63));
                let signed = _mm512_srli_epi64(firsts, 7);
                let endings = _mm512_cvtepu8_epi64(_mm512_castsi512_si128(end_bytes));
                let lengths = _mm512_sub_epi64(endings, _mm512_add_epi64(offsets, signed));
                let bad_lengths = _mm512_cmp_epu64_mask(
                    _mm512_set1_epi64(7),
                    _mm512_sub_epi64(lengths, _mm512_set1_epi64(1)),
                    _MM_CMPINT_LT,
                );
                if bad_lengths != 0 {
                    break 'decode;
                }
                let source = _mm512_loadu_si512(block.as_ptr().cast());
                let first_bytes = _mm512_permutexvar_epi8(metadata, source);
                let negative =
                    _mm512_cmpeq_epi8_mask(first_bytes, _mm512_set1_epi8(b'-' as i8)) as u8;
                let repeat = _mm512_setr_epi64(
                    0,
                    0x0101010101010101,
                    0x0202020202020202,
                    0x0303030303030303,
                    0x0404040404040404,
                    0x0505050505050505,
                    0x0606060606060606,
                    0x0707070707070707,
                );
                let controls = _mm512_add_epi8(
                    _mm512_permutexvar_epi8(repeat, end_bytes),
                    _mm512_set1_epi64(-0x0001020304050608_i64),
                );
                let words = _mm512_permutexvar_epi8(controls, source);
                let padding = _mm512_sllv_epi64(
                    _mm512_set1_epi64(-1),
                    _mm512_slli_epi64(_mm512_sub_epi64(_mm512_set1_epi64(8), lengths), 3),
                );
                let words =
                    _mm512_and_si512(_mm512_and_si512(words, _mm512_set1_epi8(15)), padding);
                let pairs = _mm512_maddubs_epi16(words, _mm512_set1_epi16(0x010a));
                let quads = _mm512_madd_epi16(pairs, _mm512_set1_epi32(0x00010064));
                let values = _mm512_add_epi32(
                    _mm512_mullo_epi32(quads, _mm512_set1_epi32(10_000)),
                    _mm512_srli_epi64(quads, 32),
                );
                let values = _mm512_cvtepi64_epi32(values);
                if _mm256_cmp_epu32_mask(_mm256_set1_epi32(limit as i32), values, _MM_CMPINT_LT)
                    != 0
                {
                    break 'decode;
                }
                let values =
                    _mm256_mask_sub_epi32(values, negative, _mm256_setzero_si256(), values);
                let mut zeroes = u32::from(_mm256_cmpeq_epi32_mask(values, _mm256_setzero_si256()));
                let slots = self
                    .clause
                    .get_mut(origin..)
                    .and_then(|slots| slots.first_chunk_mut::<BATCH_WORDS>())
                    .ok_or(WIDTH_REFUSAL)?;
                // SAFETY: first_chunk_mut proves slots holds BATCH_WORDS initialized
                // i32 values, exactly the 32 bytes written by this unaligned store.
                // Terminators select disjoint clauses within that literal stream.
                _mm256_storeu_si256(slots.as_mut_ptr().cast(), values);
                self.line_start = false;
                while zeroes != 0 {
                    let end = origin + zeroes.trailing_zeros() as usize;
                    self.consume_body_clause::<false, _>(clauses, first..end, consume)?;
                    first = end + 1;
                    zeroes &= zeroes - 1;
                }
                self.clause_len = origin + BATCH_WORDS - first;
                *clause_start = if self.clause_len == 0 {
                    0
                } else {
                    first as u16
                };
                return Ok((Some(last), 0));
            }
            let lines = white
                .wrapping_add(newlines)
                .wrapping_add(u64::from(self.line_start));
            let line_flags = _mm512_maskz_mov_epi8(lines, _mm512_set1_epi8(64));
            let line_flags = _mm512_maskz_compress_epi8(starts, line_flags);
            let metadata = _mm512_or_si512(metadata, line_flags);
            Ok((
                None,
                _mm_cvtsi128_si64(_mm512_castsi512_si128(metadata)) as u64,
            ))
        }
    }

    #[inline(always)]
    fn byte<E: From<ParseError>>(
        &mut self,
        byte: u8,
        consume: &mut impl Visitor<E>,
    ) -> Result<(), E> {
        if self.comment {
            self.source_is_ascii &= byte.is_ascii();
            if self.comment_boundary {
                self.non_token_comments |= !byte.is_ascii_whitespace();
                self.comment_boundary = false;
            }
            if byte == b'\n' {
                self.comment = false;
                self.line_start = true;
            }
            return Ok(());
        }
        if byte.is_ascii_whitespace() {
            if self.token_len != 0 {
                self.finish_token(consume)?;
            }
            if byte == b'\n' {
                finish_dimacs_header_line!(self);
                self.line_start = true;
            }
        } else {
            begin_dimacs_word!(self, byte, { return Ok(()) });
            if self.token_len == self.token.len() {
                // Keep one leading zero so invalid tokens cannot become valid
                // after compaction. Valid padded integers need bounded storage.
                let sign = usize::from(matches!(self.token[0], b'+' | b'-'));
                let zeros = self.token[sign..]
                    .iter()
                    .take_while(|&&digit| digit == b'0')
                    .count();
                if zeros < 2 {
                    return Err(ParseError::SYNTAX.into());
                }
                let removed = zeros - 1;
                for index in 0..32 {
                    if index > sign && index < 32 - removed {
                        self.token[index] = self.token[index + removed];
                    }
                }
                self.token_len -= removed;
            }
            self.token[self.token_len] = byte;
            self.token_len += 1;
        }
        Ok(())
    }

    #[inline(always)]
    fn finish_token<E: From<ParseError>>(
        &mut self,
        consume: &mut impl Visitor<E>,
    ) -> Result<(), E> {
        let token = self.token;
        let length = self.token_len;
        self.token_len = 0;
        self.finish_word(&token[..length], consume)
    }

    #[inline(always)]
    fn finish_word<E: From<ParseError>>(
        &mut self,
        word: &[u8],
        consume: &mut impl Visitor<E>,
    ) -> Result<(), E> {
        if matches!(self.header_word, 1 | 2) {
            match self.header_word {
                1 if word == b"p" => (),
                2 if word == b"cnf" => (),
                _ => return Err(ParseError::SYNTAX.into()),
            }
            self.header_word += 1;
            return Ok(());
        }
        let (digits, negative) = match word {
            [b'-', rest @ ..] => (rest, true),
            [b'+', rest @ ..] => (rest, false),
            _ => (word, false),
        };
        let magnitude = parse_dimacs_decimal(digits)?;
        self.finish_number(magnitude, negative, consume)
    }

    #[inline(always)]
    fn finish_number<E: From<ParseError>>(
        &mut self,
        magnitude: u32,
        negative: bool,
        consume: &mut impl Visitor<E>,
    ) -> Result<(), E> {
        match self.header_word {
            3 | 4 if negative => return Err(ParseError::SYNTAX.into()),
            3 => {
                self.header_variables = magnitude;
                self.header_word = 4;
                return Ok(());
            }
            4 => {
                self.header_clauses = magnitude;
                self.header_word = 5;
                return Ok(());
            }
            0 => (),
            _ => return Err(ParseError::SYNTAX.into()),
        }
        let (variables, clauses) = self.header.ok_or(ParseError::SYNTAX)?;
        let literal = i32::try_from(magnitude).map_err(|_| ParseError::SYNTAX)?;
        let literal = if negative { -literal } else { literal };
        if literal == i32::MIN || literal.unsigned_abs() > variables {
            return Err(ParseError::SYNTAX.into());
        }
        self.finish_body_literal(literal, clauses, consume)
    }

    // Byte transitions clear their pending prefix here. A batch instead
    // publishes its final pending span after all of its callbacks complete.
    #[inline(always)]
    fn consume_body_clause<const CLEAR: bool, E: From<ParseError>>(
        &mut self,
        clauses: u32,
        range: std::ops::Range<usize>,
        consume: &mut impl Visitor<E>,
    ) -> Result<(), E> {
        if self.observed == clauses {
            return Err(ParseError::SYNTAX.into());
        }
        let clause = self.clause.get_mut(range).ok_or(WIDTH_REFUSAL)?;
        consume.consume(clause)?;
        if CLEAR {
            self.clause_len = 0;
        }
        self.observed = self.observed.checked_add(1).ok_or(ParseError::SYNTAX)?;
        Ok(())
    }

    #[inline(always)]
    fn finish_body_literal<E: From<ParseError>>(
        &mut self,
        literal: i32,
        clauses: u32,
        consume: &mut impl Visitor<E>,
    ) -> Result<(), E> {
        if literal == 0 {
            self.consume_body_clause::<true, _>(clauses, 0..self.clause_len, consume)?;
        } else {
            if self.clause_len >= self.clause.len() {
                return Err(WIDTH_REFUSAL.into());
            }
            self.clause[self.clause_len] = literal;
            self.clause_len += 1;
        }
        Ok(())
    }
}

/// Checked decimal accumulation over the scanner's bounded ASCII token.
#[inline(always)]
fn parse_dimacs_decimal(digits: &[u8]) -> Result<u32, ParseError> {
    if digits.is_empty() {
        return Err(ParseError::SYNTAX);
    }
    let mut offset = 0;
    let value = scan_dimacs_digits!(digits, offset);
    if offset != digits.len() {
        return Err(ParseError::SYNTAX);
    }
    Ok(value)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "scanner/tests/visitor.rs"]
mod visitor;
