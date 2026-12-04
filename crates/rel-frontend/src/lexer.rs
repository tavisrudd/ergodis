use std::mem::MaybeUninit;

use super::{
    ErrorCode, Failure, Kind, Token, Workspace, FLAG_DECLARE, FLAG_DOC, FLAG_TYPE, FLAG_VALUE, NONE,
};

/// Packs a 2–7 byte spelling into one word: the first four bytes in the low
/// half and the last four (overlapping for lengths 4–7) in the high half, or
/// the bytes themselves for lengths 2–3. Together with the length this is an
/// exact key: two spellings of equal length agree on every byte if and only if
/// they agree on the two windows.
const fn pack(s: &[u8]) -> u64 {
    let n = s.len();
    assert!(n >= 2 && n <= 7);
    if n < 4 {
        let mut k = (s[0] as u64) | ((s[1] as u64) << 8);
        if n == 3 {
            k |= (s[2] as u64) << 16;
        }
        k
    } else {
        let lo = u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as u64;
        let hi = u32::from_le_bytes([s[n - 4], s[n - 3], s[n - 2], s[n - 1]]) as u64;
        lo | (hi << 32)
    }
}

// Reserved words: exactly the reference keyword table (`rel/ref/lexical-symbols`),
// plus the anonymous variable `_`, which is handled by length alone.
const K_AND: u64 = pack(b"and");
const K_AS: u64 = pack(b"as");
const K_BOUND: u64 = pack(b"bound");
const K_DEF: u64 = pack(b"def");
const K_ELSE: u64 = pack(b"else");
const K_END: u64 = pack(b"end");
const K_ENTITY: u64 = pack(b"entity");
const K_EXISTS: u64 = pack(b"exists");
const K_FALSE: u64 = pack(b"false");
const K_FOR: u64 = pack(b"for");
const K_FORALL: u64 = pack(b"forall");
const K_FROM: u64 = pack(b"from");
const K_IC: u64 = pack(b"ic");
const K_IF: u64 = pack(b"if");
const K_IFF: u64 = pack(b"iff");
const K_IMPLIES: u64 = pack(b"implies");
const K_IN: u64 = pack(b"in");
const K_MODULE: u64 = pack(b"module");
const K_NOT: u64 = pack(b"not");
const K_OR: u64 = pack(b"or");
const K_THEN: u64 = pack(b"then");
const K_TRUE: u64 = pack(b"true");
const K_USE: u64 = pack(b"use");
const K_WHERE: u64 = pack(b"where");
const K_WITH: u64 = pack(b"with");
const K_XOR: u64 = pack(b"xor");
// Contextual spellings: names carrying a flag (see `FLAG_*` in the module root).
const K_DOC: u64 = pack(b"doc");
const K_VALUE: u64 = pack(b"value");
const K_TYPE: u64 = pack(b"type");
const K_DECLARE: u64 = pack(b"declare");

/// Classifies an identifier spelling. Every reserved and contextual word is
/// 1–7 bytes, so a longer spelling is a name after one length test; a shorter
/// one is decided by a length switch and at most a handful of word compares
/// on fixed-width loads, never a byte loop or a runtime-length memcmp. The
/// measured cost is the same as the compiler's own lowering of a string
/// `match` (receipt `performance-v1-keyword-2840757.json`); a first-byte gate
/// was measured too and added nothing (`performance-v1-keyword-5a1e11f.json`).
#[inline]
fn keyword(s: &[u8]) -> (Kind, u16) {
    let n = s.len();
    let key = match n {
        2 | 3 => {
            let mut k = (s[0] as u64) | ((s[1] as u64) << 8);
            if n == 3 {
                k |= (s[2] as u64) << 16;
            }
            k
        }
        4..=7 => {
            let lo = u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as u64;
            let hi = u32::from_le_bytes([s[n - 4], s[n - 3], s[n - 2], s[n - 1]]) as u64;
            lo | (hi << 32)
        }
        1 if s[0] == b'_' => return (Kind::Underscore, 0),
        _ => return (Kind::Name, 0),
    };
    let kind = match (n, key) {
        (2, K_AS) => Kind::As,
        (2, K_IC) => Kind::Ic,
        (2, K_IF) => Kind::If,
        (2, K_IN) => Kind::In,
        (2, K_OR) => Kind::Or,
        (3, K_AND) => Kind::And,
        (3, K_DEF) => Kind::Def,
        (3, K_END) => Kind::End,
        (3, K_FOR) => Kind::For,
        (3, K_IFF) => Kind::Iff,
        (3, K_NOT) => Kind::Not,
        (3, K_USE) => Kind::Use,
        (3, K_XOR) => Kind::Xor,
        (3, K_DOC) => return (Kind::Name, FLAG_DOC),
        (4, K_ELSE) => Kind::Else,
        (4, K_FROM) => Kind::From,
        (4, K_THEN) => Kind::Then,
        (4, K_TRUE) => Kind::True,
        (4, K_WITH) => Kind::With,
        (4, K_TYPE) => return (Kind::Name, FLAG_TYPE),
        (5, K_BOUND) => Kind::Bound,
        (5, K_FALSE) => Kind::False,
        (5, K_WHERE) => Kind::Where,
        (5, K_VALUE) => return (Kind::Name, FLAG_VALUE),
        (6, K_ENTITY) => Kind::Entity,
        (6, K_EXISTS) => Kind::Exists,
        (6, K_FORALL) => Kind::Forall,
        (6, K_MODULE) => Kind::Module,
        (7, K_IMPLIES) => Kind::Implies,
        (7, K_DECLARE) => return (Kind::Name, FLAG_DECLARE),
        _ => Kind::Name,
    };
    (kind, 0)
}

/// `IdCharInit`. The reference's lexical page writes
/// `IdCharInit := [a-zA-Zα-ωΑ-Ω_]` and says in prose that an identifier begins
/// with "a Unicode letter, an underscore or a caret", then records that the
/// explicit ranges are "currently incomplete" because of the parser generator.
/// Its own example list contains `ß`, which those ranges do not contain, so the
/// page is self-contradictory and the prose is the wider of the two. The
/// prototype takes the prose: underscore or a character with the Unicode
/// `Alphabetic` property, which is a superset of `[a-zA-Zα-ωΑ-Ω_]` and so meets
/// the "at least Rel richness" target.
#[inline]
fn start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

/// `IdChar := [a-zA-Zα-ωΑ-Ω_0-9]`. The digit class the reference gives is
/// exactly the ASCII digits, so that is what continues an identifier here.
/// `char::is_numeric` — the `N` categories — was wider and let `½`, `²`, `₁`,
/// `١` and the full-width digits glue onto a name, none of which the reference
/// admits anywhere.
#[inline]
fn continuation(c: char) -> bool {
    start(c) || c.is_ascii_digit()
}

/// The byte-order mark. `char::is_whitespace` is the Unicode `White_Space`
/// property, which covers every codepoint of the reference's `spaces` and
/// `newLine` tokens except this one: `U+FEFF` is in the reference's `spaces` set
/// and has `White_Space=No`. It is skipped from the fall-through arm of the
/// character dispatch rather than from the whitespace test, which every
/// non-ASCII character and every `.`, `/`, `"`, `'` and `!` reaches: adding one
/// comparison there cost 4.5 per cent of the comment-string cohort's parse stage
/// (receipt `performance-v1-unicode-d1f24ba.json`).
const BOM: char = '\u{feff}';

/// `U+000C` and `U+0085` are `White_Space` but appear in neither of the
/// reference's `spaces` and `newLine` sets; both are kept, as a superset.
#[inline]
fn space(c: char) -> bool {
    c.is_whitespace()
}

// ASCII lexical classes for the byte-dispatch variant. Bit 0: whitespace,
// bit 1: identifier start, bit 2: identifier continuation, bit 3: a one-byte
// operator or delimiter whose kind is `PUNCT_KIND[b]`, bit 4: that byte also
// begins one or more compound spellings, listed by `COMPOUND_SPAN[b]`, bit 5:
// the caret, which may instead open an entity reference.
// Non-ASCII bytes always take the scalar path, so the table changes no
// accepted language.
const WS: u8 = 1;
const START: u8 = 2;
const CONT: u8 = 4;
const PUNCT: u8 = 8;
const PLEAD: u8 = 16;
/// `^`. It carries `PLEAD` as well, with an empty `COMPOUND_SPAN`, so that the
/// entity-reference test sits inside the compound-lead branch — taken only by
/// `<`, `>`, `+`, `:` and `^` — instead of on the single-byte punctuation path
/// that every delimiter takes.
const CARET: u8 = 32;

/// Kind of the one-byte operator or delimiter `b`, or `Kind::Eof` when `b` is
/// not one. `Eof` is never a punctuation kind, so it marks the empty entry;
/// the `PUNCT` class bit, not this sentinel, is what the scanner tests.
///
/// The bytes deliberately absent are exactly those whose token the first byte
/// does not decide even with the compound table: `.` may open a number as well
/// as `...`, `/` may open a comment, `"` and `'` open literals, and `!` alone
/// is not a token at all. Each of them stays on the shared path below, which is
/// unchanged.
const fn punct_of(b: u8) -> Kind {
    match b {
        b'(' => Kind::LParen,
        b')' => Kind::RParen,
        b'[' => Kind::LBracket,
        b']' => Kind::RBracket,
        b'{' => Kind::LBrace,
        b'}' => Kind::RBrace,
        b',' => Kind::Comma,
        b';' => Kind::Semi,
        b':' => Kind::Colon,
        b'@' => Kind::At,
        b'#' => Kind::Hash,
        b'+' => Kind::Plus,
        b'-' => Kind::Minus,
        b'*' => Kind::Star,
        b'%' => Kind::Percent,
        b'^' => Kind::Power,
        b'=' => Kind::Equal,
        b'<' => Kind::Less,
        b'>' => Kind::Greater,
        b'|' => Kind::Pipe,
        _ => Kind::Eof,
    }
}

/// The compound spellings reachable from a `PUNCT` first byte, grouped by that
/// byte. `...` and `!=` are absent because `.` and `!` are not `PUNCT`; the
/// shared path still scans all eight. Groups are disjoint by first byte, and
/// within the one group with more than one member the spellings differ in their
/// second byte, so this order and the shared path's order decide alike.
///
/// Each entry is `(second byte, third byte, width, kind)` rather than a slice,
/// because a `starts_with` over a table-supplied length lowers to an
/// out-of-line libc `memcmp` and measured 5.6 per cent of the scan stage
/// (receipt `performance-v1-punct-7b8b873.json`). A width of 2 ignores the
/// third byte. No second byte here is NUL, so comparing a missing byte as 0
/// rejects, which is what running off the end must do.
const COMPOUND: [(u8, u8, u8, Kind); 6] = [
    (b'+', b'+', 3, Kind::OverrideLeft),
    (b'=', 0, 2, Kind::LessEqual),
    (b':', 0, 2, Kind::RestrictLeft),
    (b'+', b'>', 3, Kind::OverrideRight),
    (b'=', 0, 2, Kind::GreaterEqual),
    (b'>', 0, 2, Kind::RestrictRight),
];

const fn compound_span(b: u8) -> (u8, u8) {
    match b {
        b'<' => (0, 3),
        b'+' => (3, 4),
        b'>' => (4, 5),
        b':' => (5, 6),
        _ => (0, 0),
    }
}

const CLASS: [u8; 128] = {
    let mut t = [0u8; 128];
    let mut i = 0;
    while i < 128 {
        let b = i as u8;
        if matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
            t[i] = WS;
        } else if b == b'_' || b.is_ascii_alphabetic() {
            t[i] = START | CONT;
        } else if b.is_ascii_digit() {
            t[i] = CONT;
        } else if b == b'^' {
            t[i] = PUNCT | PLEAD | CARET;
        } else if punct_of(b) as u16 != Kind::Eof as u16 {
            let (lo, hi) = compound_span(b);
            t[i] = if lo < hi { PUNCT | PLEAD } else { PUNCT };
        }
        i += 1;
    }
    t
};

const PUNCT_KIND: [Kind; 128] = {
    let mut t = [Kind::Eof; 128];
    let mut i = 0;
    while i < 128 {
        t[i] = punct_of(i as u8);
        i += 1;
    }
    t
};

const COMPOUND_SPAN: [(u8, u8); 128] = {
    let mut t = [(0u8, 0u8); 128];
    let mut i = 0;
    while i < 128 {
        t[i] = compound_span(i as u8);
        i += 1;
    }
    t
};

#[inline]
fn class(b: u8) -> u8 {
    if b < 128 {
        CLASS[b as usize]
    } else {
        0
    }
}

#[inline]
fn character<const BYTE_SCAN: bool>(s: &str, p: usize) -> char {
    if BYTE_SCAN && s.as_bytes()[p].is_ascii() {
        s.as_bytes()[p] as char
    } else {
        s[p..]
            .chars()
            .next()
            .expect("position is before end at a UTF-8 boundary")
    }
}

/// Whether the last token written ends an operand, which is what decides a
/// caret: after an operand a caret is the infix power operator, and anywhere
/// else — at the start of the source, after an operator, an opener, a comma or
/// a colon — a caret immediately followed by an identifier start opens an
/// entity reference. This is the one place the scanner looks back, and it is
/// read only at a caret, so no other byte pays for it.
#[inline]
fn ends_operand(slots: &[MaybeUninit<Token>], written: usize) -> bool {
    let Some(index) = written.checked_sub(1) else {
        return false;
    };
    // SAFETY: `scan_into` writes `slots` strictly in order from index 0 and
    // counts every write in `written`, so slot `written - 1` holds an
    // initialized `Token`. `Token` is `Copy` and this reads it by value.
    let previous = unsafe { slots[index].assume_init_read() };
    matches!(
        previous.kind,
        Kind::Name
            | Kind::Number
            | Kind::String
            | Kind::RawString
            // The closing quote run of an interpolated literal ends an operand
            // exactly as a plain string token does.
            | Kind::StringClose
            | Kind::Character
            | Kind::EntityRef
            | Kind::True
            | Kind::False
            | Kind::Underscore
            | Kind::End
            | Kind::Ellipsis
            | Kind::RParen
            | Kind::RBracket
            | Kind::RBrace
    )
}

/// Whether the caret at `p` opens an entity reference: the next character must
/// be an identifier start and the previous token must not end an operand. Both
/// tests are inline at the call site so that the identifier scan below is
/// reached only by a caret that really opens one, and the scan loop's common
/// path carries no call.
#[inline(always)]
fn caret_opens<const BYTE_SCAN: bool>(
    s: &str,
    p: usize,
    slots: &[MaybeUninit<Token>],
    written: usize,
) -> bool {
    let bytes = s.as_bytes();
    match bytes.get(p + 1) {
        None => false,
        Some(&next) => {
            let starts = if next < 128 {
                CLASS[next as usize] & START != 0
            } else {
                start(character::<BYTE_SCAN>(s, p + 1))
            };
            starts && !ends_operand(slots, written)
        }
    }
}

/// The end of the entity reference whose identifier begins at `q`. The
/// identifier uses exactly the classes a bare name uses, and no keyword lookup
/// runs on it, so `^end` is an entity reference rather than the keyword.
fn entity_reference<const BYTE_SCAN: bool>(s: &str, mut q: usize) -> usize {
    let bytes = s.as_bytes();
    while q < bytes.len() {
        let next = character::<BYTE_SCAN>(s, q);
        if !continuation(next) {
            break;
        }
        q += next.len_utf8();
    }
    q
}

/// Interpolated string literals the scanner may have open at one time. Nesting
/// comes from a string inside a `%( … )` of an outer string, which the reference
/// shows as `"Hello %(from_id["user_%nums"]) and bye"`. The array is a fixed
/// local of [`scan_into`]: it is never grown and exhaustion is
/// `ErrorCode::InterpolationDepth`.
const INTERPOLATION_DEPTH: usize = 8;

/// One open interpolated string literal.
#[repr(C)]
#[derive(Clone, Copy)]
struct Level {
    /// Byte offset of the literal's opening quote, for an unterminated span.
    open: u32,
    /// Parentheses open inside the current `%( … )`, or zero while the scanner
    /// is reading the literal's own body. The main token loop only ever runs
    /// with this above zero, because [`string_body`] returns either having
    /// closed the literal or having opened an interpolation.
    opens: u32,
    /// Quote-run width, 1 or 3.
    width: u8,
}

/// Scans the body of the innermost open interpolated string from `p`, emitting
/// literal parts and interpolated names, and stops at the first boundary the
/// main token loop must handle: either the literal closed, in which case the
/// level is popped, or a `%(` opened, in which case the level's paren count
/// becomes one and the main loop scans the expression. Returns the new cursor.
///
/// This is the whole cost of interpolation on a source that has none: it is
/// reached only from the string branch's first `%` and from the `)` that closes
/// an interpolation, never per token and never per byte.
fn string_body<const BYTE_SCAN: bool>(
    s: &str,
    mut p: usize,
    slots: &mut [MaybeUninit<Token>],
    written: &mut usize,
    levels: &mut [Level; INTERPOLATION_DEPTH],
    depth: &mut usize,
) -> Result<usize, Failure> {
    let bytes = s.as_bytes();
    loop {
        let level = levels[*depth - 1];
        let width = level.width as usize;
        let part = p;
        while p < bytes.len() {
            let b = bytes[p];
            if b == b'\\' {
                let escape = p;
                p += 1;
                if p == bytes.len() {
                    break;
                }
                if !matches!(
                    bytes[p],
                    b'"' | b'\''
                        | b'\\'
                        | b'%'
                        | b'n'
                        | b'r'
                        | b't'
                        | b'b'
                        | b'f'
                        | b'v'
                        | b'a'
                        | b'e'
                ) {
                    let code = if matches!(bytes[p], b'x' | b'u' | b'U' | b'0'..=b'7') {
                        ErrorCode::UnsupportedSyntax
                    } else {
                        ErrorCode::UnexpectedCharacter
                    };
                    return Err(bad(
                        code,
                        escape,
                        p + character::<BYTE_SCAN>(s, p).len_utf8(),
                    ));
                }
                p += character::<BYTE_SCAN>(s, p).len_utf8();
                continue;
            }
            if b == b'%' {
                break;
            }
            if b == b'"' {
                let count = bytes[p..].iter().take_while(|&&q| q == b'"').count();
                if count >= width {
                    break;
                }
                p += count;
                continue;
            }
            p += character::<BYTE_SCAN>(s, p).len_utf8();
        }
        if p > part {
            emit(slots, written, Kind::StringPart, part, p)?;
        }
        if p >= bytes.len() {
            return Err(bad(
                ErrorCode::UnterminatedString,
                level.open as usize,
                bytes.len(),
            ));
        }
        if bytes[p] == b'"' {
            emit(slots, written, Kind::StringClose, p, p + width)?;
            *depth -= 1;
            return Ok(p + width);
        }
        // An unescaped `%`: either `%(` or `%identifier`.
        if bytes.get(p + 1) == Some(&b'(') {
            emit(slots, written, Kind::InterpolationOpen, p, p + 2)?;
            levels[*depth - 1].opens = 1;
            return Ok(p + 2);
        }
        let name = p + 1;
        if name < bytes.len() && start(character::<BYTE_SCAN>(s, name)) {
            let mut q = name;
            while q < bytes.len() {
                let next = character::<BYTE_SCAN>(s, q);
                if !continuation(next) {
                    break;
                }
                q += next.len_utf8();
            }
            // The interpolated name is `InterpolationId` in the reference
            // grammar, a token of its own, so no keyword lookup runs on it and
            // its span excludes the `%`: the node it becomes is an ordinary
            // name reference that admission binds.
            emit(slots, written, Kind::Name, name, q)?;
            p = q;
            continue;
        }
        return Err(bad(ErrorCode::MalformedInterpolation, p, p + 1));
    }
}

/// Tracks the parenthesis balance of the innermost open interpolation and
/// reports whether this token closed it. Inlined at both emit sites, and reached
/// only while a literal is open, so the main token loop's common path carries
/// one test of a zero counter and no call.
#[inline(always)]
fn interpolation_paren(
    kind: Kind,
    levels: &mut [Level; INTERPOLATION_DEPTH],
    depth: usize,
) -> bool {
    let level = &mut levels[depth - 1];
    debug_assert!(level.opens > 0, "the main loop only runs inside `%( … )`");
    if kind == Kind::LParen {
        level.opens = level.opens.saturating_add(1);
    } else if kind == Kind::RParen && level.opens > 0 {
        level.opens -= 1;
        return level.opens == 0;
    }
    false
}

/// Writes one token into the pool's spare capacity at the cursor.
///
/// `Vec::push` tests the allocated capacity itself, on top of the scanner's own
/// test against `Limits::tokens`, and must reload the pool's base pointer and
/// length every token because a push may reallocate. Neither can happen here:
/// the pool is reserved to at least `Limits::tokens` before scanning and
/// `slots` is never grown, so one bound test decides, the base pointer and the
/// bound arrive in registers as the slice argument, and the pool's length is
/// written back once, by [`scan`], when scanning stops.
#[inline]
fn emit(
    slots: &mut [MaybeUninit<Token>],
    written: &mut usize,
    kind: Kind,
    a: usize,
    b: usize,
) -> Result<(), Failure> {
    emit_flagged(slots, written, kind, 0, a, b)
}

#[inline]
fn emit_flagged(
    slots: &mut [MaybeUninit<Token>],
    written: &mut usize,
    kind: Kind,
    flags: u16,
    a: usize,
    b: usize,
) -> Result<(), Failure> {
    let t = Token {
        start: a as u32,
        end: b as u32,
        kind,
        flags,
        reserved: 0,
    };
    match slots.get_mut(*written) {
        Some(slot) => {
            slot.write(t);
            *written += 1;
            Ok(())
        }
        None => Err(Failure::at(ErrorCode::TokenCapacity, t, Kind::Eof)),
    }
}

fn bad(code: ErrorCode, a: usize, b: usize) -> Failure {
    Failure {
        start: a as u32,
        end: b as u32,
        related: NONE,
        code,
        expected: Kind::Eof,
    }
}

/// Scans `s` into the workspace's token pool.
///
/// The pool's length is zero on entry — the caller clears it — so its whole
/// capacity is spare and the scan writes through that spare capacity with a
/// local cursor instead of pushing. The bound is `Limits::tokens`, clamped to
/// the capacity actually reserved so the slice cannot be shorter than the
/// bound the scanner tests against. The pool's length is set once here, on the
/// failing path as well as the succeeding one, so a failed scan leaves exactly
/// the tokens it had produced, as pushing did.
pub(super) fn scan<const BYTE_SCAN: bool>(s: &str, w: &mut Workspace) -> Result<(), Failure> {
    debug_assert!(w.tokens.is_empty(), "the caller clears the token pool");
    let bound = (w.limits.tokens as usize).min(w.tokens.capacity());
    let mut written = 0usize;
    let result =
        scan_into::<BYTE_SCAN>(s, &mut w.tokens.spare_capacity_mut()[..bound], &mut written);
    // SAFETY: `scan_into` writes the pool's spare capacity strictly in order
    // from index 0 and counts each write in `written`, so the first `written`
    // slots hold initialized `Token`s; the pool's length was zero on entry, so
    // those slots are the pool's first `written` elements. `written` never
    // exceeds `bound`, which is at most the reserved capacity. `Token` is
    // `Copy` with no destructor, so the slots past `written` need no drop and
    // the values a previous scan left there are overwritten or unreachable.
    unsafe { w.tokens.set_len(written) };
    result
}

fn scan_into<const BYTE_SCAN: bool>(
    s: &str,
    slots: &mut [MaybeUninit<Token>],
    written: &mut usize,
) -> Result<(), Failure> {
    let bytes = s.as_bytes();
    let mut p = 0;
    // Interpolated string literals currently open. `depth` is zero for every
    // source without interpolation, and the two tests against it below are the
    // only cost such a source pays.
    let mut levels = [Level {
        open: 0,
        opens: 0,
        width: 1,
    }; INTERPOLATION_DEPTH];
    let mut depth = 0usize;
    'token: while p < bytes.len() {
        let a = p;
        // Under byte dispatch, an ASCII byte's lexical class is already decided
        // by the table, and `classified` carries that fact to the shared path
        // below so it does not re-derive what the class bits have answered.
        // Under scalar dispatch both are compile-time constants and every test
        // below is exactly the one it was before.
        let classified = BYTE_SCAN && bytes[p] < 128;
        let k = if classified {
            CLASS[bytes[p] as usize]
        } else {
            0
        };
        if BYTE_SCAN {
            // Byte-class fast path for ASCII whitespace, identifiers and
            // single-byte punctuation; every other byte falls through to the
            // shared scalar logic below.
            let b = bytes[p];
            if k & WS != 0 {
                p += 1;
                continue;
            }
            // `raw"` opens a raw string, which the shared logic below scans.
            if k & START != 0 && !(b == b'r' && bytes[p..].starts_with(b"raw\"")) {
                p += 1;
                while p < bytes.len() {
                    let n = bytes[p];
                    if class(n) & CONT != 0 {
                        p += 1;
                    } else if n < 128 {
                        break;
                    } else {
                        let next = character::<BYTE_SCAN>(s, p);
                        if !continuation(next) {
                            break;
                        }
                        p += next.len_utf8();
                    }
                }
                let (kind, flags) = keyword(&bytes[a..p]);
                emit_flagged(slots, written, kind, flags, a, p)?;
                continue;
            }
            if k & PUNCT != 0 {
                if k & PLEAD == 0 {
                    // One byte, one kind, read from the table. Nothing this
                    // byte can be followed by changes either.
                    p += 1;
                    let kind = PUNCT_KIND[b as usize];
                    emit(slots, written, kind, a, p)?;
                    if depth != 0 && interpolation_paren(kind, &mut levels, depth) {
                        p = string_body::<BYTE_SCAN>(
                            s,
                            p,
                            slots,
                            written,
                            &mut levels,
                            &mut depth,
                        )?;
                    }
                    continue;
                }
                if k & CARET != 0 && caret_opens::<BYTE_SCAN>(s, p, slots, *written) {
                    p = entity_reference::<BYTE_SCAN>(s, p + 1);
                    emit(slots, written, Kind::EntityRef, a, p)?;
                    continue;
                }
                // A compound lead: at most three candidate spellings, indexed
                // by this first byte, decide instead of a linear scan over all
                // eight. Each is one or two byte comparisons against bytes that
                // read as 0 past the end of the source, which no spelling has.
                let one = bytes.get(p + 1).copied().unwrap_or(0);
                let two = bytes.get(p + 2).copied().unwrap_or(0);
                let (lo, hi) = COMPOUND_SPAN[b as usize];
                let mut kind = PUNCT_KIND[b as usize];
                let mut width = 1;
                let mut i = lo;
                while i < hi {
                    let (second, third, spelling, compound) = COMPOUND[i as usize];
                    if one == second && (spelling == 2 || two == third) {
                        kind = compound;
                        width = spelling as usize;
                        break;
                    }
                    i += 1;
                }
                p += width;
                emit(slots, written, kind, a, p)?;
                continue;
            }
        }
        let c = character::<BYTE_SCAN>(s, p);
        // A classified byte is not whitespace: the `WS` bit is exactly
        // `char::is_whitespace` over ASCII, and a set bit continued above.
        if !classified && space(c) {
            p += c.len_utf8();
            continue;
        }
        if s[p..].starts_with("//") {
            p += 2;
            while p < bytes.len() && bytes[p] != b'\n' {
                p += 1;
            }
            continue;
        }
        if s[p..].starts_with("/*") {
            p += 2;
            while p + 1 < bytes.len() && &bytes[p..p + 2] != b"*/" {
                p += 1;
            }
            if p + 1 == bytes.len() || p == bytes.len() {
                return Err(bad(ErrorCode::UnterminatedComment, a, bytes.len()));
            }
            p += 2;
            continue;
        }
        let raw = s[p..].starts_with("raw\"");
        if c == '"' || c == '\'' || raw {
            if raw {
                p += 3;
            }
            let quote = bytes[p];
            let triple = quote == b'"' && bytes[p..].starts_with(b"\"\"\"");
            let width = if raw {
                let count = bytes[p..].iter().take_while(|&&b| b == b'"').count();
                if count == 2 {
                    1
                } else if count % 2 == 1 {
                    count
                } else {
                    return Err(bad(ErrorCode::UnexpectedCharacter, p, p + count));
                }
            } else if triple {
                3
            } else {
                1
            };
            p += width;
            let mut closed = false;
            let mut units = 0;
            while p < bytes.len() {
                if !raw && bytes[p] == b'\\' {
                    let escape = p;
                    p += 1;
                    if p == bytes.len() {
                        break;
                    }
                    if !matches!(
                        bytes[p],
                        b'"' | b'\''
                            | b'\\'
                            | b'%'
                            | b'n'
                            | b'r'
                            | b't'
                            | b'b'
                            | b'f'
                            | b'v'
                            | b'a'
                            | b'e'
                    ) {
                        let code = if matches!(bytes[p], b'x' | b'u' | b'U' | b'0'..=b'7') {
                            ErrorCode::UnsupportedSyntax
                        } else {
                            ErrorCode::UnexpectedCharacter
                        };
                        return Err(bad(
                            code,
                            escape,
                            p + character::<BYTE_SCAN>(s, p).len_utf8(),
                        ));
                    }
                    p += character::<BYTE_SCAN>(s, p).len_utf8();
                    units += 1;
                    continue;
                }
                if !raw && quote == b'"' && bytes[p] == b'%' {
                    // Interpolation. The literal stops being one token here:
                    // emit the opening quote run and the literal part scanned so
                    // far, open a level, and let `string_body` carry on. Raw
                    // strings and character literals never reach this branch,
                    // which is the reference's rule for both.
                    if depth == INTERPOLATION_DEPTH {
                        return Err(bad(ErrorCode::InterpolationDepth, a, p));
                    }
                    let body = a + width;
                    emit(slots, written, Kind::StringOpen, a, body)?;
                    if p > body {
                        emit(slots, written, Kind::StringPart, body, p)?;
                    }
                    levels[depth] = Level {
                        open: a as u32,
                        opens: 0,
                        width: width as u8,
                    };
                    depth += 1;
                    p = string_body::<BYTE_SCAN>(s, p, slots, written, &mut levels, &mut depth)?;
                    continue 'token;
                }
                if bytes[p] == quote {
                    let count = bytes[p..].iter().take_while(|&&b| b == quote).count();
                    if count >= width {
                        p += width;
                        closed = true;
                        break;
                    }
                    p += count;
                    units += count;
                    continue;
                }
                p += character::<BYTE_SCAN>(s, p).len_utf8();
                units += 1;
            }
            if !closed {
                return Err(bad(ErrorCode::UnterminatedString, a, bytes.len()));
            }
            if quote == b'\'' && units != 1 {
                return Err(bad(ErrorCode::UnexpectedCharacter, a, p));
            }
            emit(
                slots,
                written,
                if raw {
                    Kind::RawString
                } else if quote == b'\'' {
                    Kind::Character
                } else {
                    Kind::String
                },
                a,
                p,
            )?;
            continue;
        }
        // A classified byte is not an identifier start either. The `START` bit
        // is exactly `start` over ASCII, and the one case that sets it and
        // still falls through — `raw"` — was consumed by the literal branch
        // above, which always continues or returns.
        if !classified && start(c) {
            p += c.len_utf8();
            while p < bytes.len() {
                let next = character::<BYTE_SCAN>(s, p);
                if !continuation(next) {
                    break;
                }
                p += next.len_utf8();
            }
            let (kind, flags) = keyword(&bytes[a..p]);
            emit_flagged(slots, written, kind, flags, a, p)?;
            continue;
        }
        // For a classified byte that reached here the `START` bit is clear, so
        // the `CONT` bit is set exactly for the ASCII digits.
        let digit = if classified {
            k & CONT != 0
        } else {
            c.is_ascii_digit()
        };
        if digit || (c == '.' && bytes.get(p + 1).is_some_and(u8::is_ascii_digit)) {
            // Radix literals are outside this prototype's admitted literal set.
            // Reject the whole spelling instead of silently splitting 0 + x1f.
            if c == '0'
                && bytes
                    .get(p + 1)
                    .is_some_and(|b| matches!(b, b'x' | b'X' | b'o' | b'O' | b'b' | b'B'))
            {
                p += 2;
                while p < bytes.len() && continuation(character::<BYTE_SCAN>(s, p)) {
                    p += character::<BYTE_SCAN>(s, p).len_utf8();
                }
                return Err(bad(ErrorCode::UnsupportedSyntax, a, p));
            }
            let leading_dot = c == '.';
            p += 1;
            while p < bytes.len() && bytes[p].is_ascii_digit() {
                p += 1;
            }
            if !leading_dot
                && p < bytes.len()
                && bytes[p] == b'.'
                && bytes.get(p + 1) != Some(&b'.')
            {
                p += 1;
                while p < bytes.len() && bytes[p].is_ascii_digit() {
                    p += 1;
                }
            }
            if bytes.get(p) == Some(&b'_') {
                return Err(bad(ErrorCode::UnsupportedSyntax, a, p + 1));
            }
            if p < bytes.len() && matches!(bytes[p], b'e' | b'E') {
                p += 1;
                if p < bytes.len() && matches!(bytes[p], b'+' | b'-') {
                    p += 1;
                }
                let digits = p;
                while p < bytes.len() && bytes[p].is_ascii_digit() {
                    p += 1;
                }
                if p == digits {
                    return Err(bad(ErrorCode::MalformedExponent, a, p));
                }
            }
            if bytes.get(p) == Some(&b'_') {
                return Err(bad(ErrorCode::UnsupportedSyntax, a, p + 1));
            }
            emit(slots, written, Kind::Number, a, p)?;
            continue;
        }
        // The caret. Under byte dispatch the class table has already sent it
        // through the branch above, so this is the scalar variant's copy of the
        // same decision and the two must agree exactly.
        if c == '^' && caret_opens::<BYTE_SCAN>(s, p, slots, *written) {
            p = entity_reference::<BYTE_SCAN>(s, p + 1);
            emit(slots, written, Kind::EntityRef, a, p)?;
            continue;
        }
        let mut compound = None;
        for (spelling, kind) in [
            ("...", Kind::Ellipsis),
            ("<++", Kind::OverrideLeft),
            ("++>", Kind::OverrideRight),
            ("<=", Kind::LessEqual),
            (">=", Kind::GreaterEqual),
            ("!=", Kind::NotEqual),
            ("<:", Kind::RestrictLeft),
            (":>", Kind::RestrictRight),
        ] {
            if s[p..].starts_with(spelling) {
                compound = Some((spelling.len(), kind));
                break;
            }
        }
        if let Some((length, kind)) = compound {
            p += length;
            emit(slots, written, kind, a, p)?;
            continue;
        }
        let kind = match c {
            '(' => Kind::LParen,
            ')' => Kind::RParen,
            '[' => Kind::LBracket,
            ']' => Kind::RBracket,
            '{' => Kind::LBrace,
            '}' => Kind::RBrace,
            ',' => Kind::Comma,
            ';' => Kind::Semi,
            ':' => Kind::Colon,
            '.' => Kind::Dot,
            '…' => Kind::Ellipsis,
            '@' => Kind::At,
            '#' => Kind::Hash,
            '+' => Kind::Plus,
            '-' => Kind::Minus,
            '*' | '×' => Kind::Star,
            '/' | '÷' => Kind::Slash,
            '%' => Kind::Percent,
            '^' => Kind::Power,
            '=' => Kind::Equal,
            '<' => Kind::Less,
            '>' => Kind::Greater,
            '≤' => Kind::LessEqual,
            '≥' => Kind::GreaterEqual,
            '≠' => Kind::NotEqual,
            '∧' => Kind::And,
            '∨' => Kind::Or,
            '¬' => Kind::Not,
            '⇒' => Kind::Implies,
            '⇐' => Kind::LeftImplies,
            '⇔' | '≡' => Kind::Iff,
            '⊻' | '⇎' | '≢' => Kind::Xor,
            '∪' | '⊔' => Kind::Union,
            '∩' | '⊓' => Kind::Intersection,
            '∈' => Kind::In,
            '∃' => Kind::Exists,
            '∀' => Kind::Forall,
            '|' => Kind::Pipe,
            '⊗' | '⊙' => Kind::CustomMul,
            '⊕' => Kind::CustomAdd,
            '∼' | '≼' | '≽' | '≺' | '≻' | '→' | '←' | '≈' | '⊆' | '⊇' | '⊂' | '⊃' => {
                Kind::CustomOp
            }
            // Everything the spellings above do not name. The reference's
            // `Operator` token ends with the whole Mathematical Operators block,
            // `$[∀-⋿]`, and every spelling of that block with a kind of
            // its own has already matched, so the rest of it is a custom infix
            // operator; the byte-order mark is whitespace. Both tests sit here,
            // on the path that was already about to fail, rather than in the
            // dispatch above, where they were measured to cost.
            _ => {
                if ('\u{2200}'..='\u{22ff}').contains(&c) {
                    Kind::CustomOp
                } else if c == BOM {
                    p += c.len_utf8();
                    continue;
                } else {
                    return Err(bad(ErrorCode::UnexpectedCharacter, p, p + c.len_utf8()));
                }
            }
        };
        p += c.len_utf8();
        emit(slots, written, kind, a, p)?;
        if depth != 0 && interpolation_paren(kind, &mut levels, depth) {
            p = string_body::<BYTE_SCAN>(s, p, slots, written, &mut levels, &mut depth)?;
        }
    }
    if depth != 0 {
        // The source ended inside a `%( … )`; the literal that opened it is
        // unterminated.
        return Err(bad(
            ErrorCode::UnterminatedString,
            levels[depth - 1].open as usize,
            bytes.len(),
        ));
    }
    emit(slots, written, Kind::Eof, p, p)
}
