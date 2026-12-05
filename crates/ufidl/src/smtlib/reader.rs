//! Allocation-free SMT-LIB 2 reader.
//!
//! One fused loop scans bytes and builds a flat pre-order node pool: every
//! node records its source span and the index of its next sibling; a list
//! records its first child, and a symbol or keyword records its interned id.
//! Nesting uses an explicit frame stack, never recursion. All pools are
//! reserved by [`Reader::with_capacity`]; [`Reader::read`] never grows them and
//! reports capacity exhaustion as a [`ReadError`] with the byte offset.
//!
//! `|quoted|` symbols intern by their content, so `|x|` and `x` share an id as
//! SMT-LIB 2 requires. Numerals of any length keep only their span; their value
//! is decided where it is used.

/// Index meaning "no node" or "no symbol".
pub const NONE: u32 = u32::MAX;

/// Deepest list nesting a reader reserves for, independent of input size.
pub const MAX_DEPTH: usize = 1 << 20;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    List,
    Symbol,
    Keyword,
    Numeral,
    Decimal,
    Hexadecimal,
    Binary,
    String,
}

/// One parsed element. `start..end` spans the element's bytes; for a quoted
/// symbol or a string it spans the content between the delimiters.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub start: u32,
    pub end: u32,
    /// Next sibling in the enclosing list or at top level, or [`NONE`].
    pub next: u32,
    /// First child of a list, interned id of a symbol or keyword, else [`NONE`].
    pub data: u32,
}

const _: () = assert!(std::mem::size_of::<Node>() == 16 && std::mem::align_of::<Node>() == 4);

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SymbolSpan {
    start: u32,
    end: u32,
    hash: u32,
    /// Table slot holding this symbol, so a reset clears only used slots.
    slot: u32,
}

const _: () =
    assert!(std::mem::size_of::<SymbolSpan>() == 16 && std::mem::align_of::<SymbolSpan>() == 4);

#[repr(C)]
#[derive(Clone, Copy)]
struct Frame {
    list: u32,
    last: u32,
}

const _: () = assert!(std::mem::size_of::<Frame>() == 8 && std::mem::align_of::<Frame>() == 4);

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadErrorCode {
    SourceTooLarge,
    UnexpectedClose,
    UnclosedList,
    UnterminatedQuotedSymbol,
    UnterminatedString,
    InvalidByte,
    InvalidLiteral,
    NodeCapacity,
    SymbolCapacity,
    DepthCapacity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadError {
    pub code: ReadErrorCode,
    pub offset: u32,
}

const WS: u8 = 0;
const OPEN: u8 = 1;
const CLOSE: u8 = 2;
const SEMI: u8 = 3;
const BAR: u8 = 4;
const QUOTE: u8 = 5;
const COLON: u8 = 6;
const HASH: u8 = 7;
const DIGIT: u8 = 8;
const SYM: u8 = 9;
const BAD: u8 = 10;

const CLASS: [u8; 256] = {
    let mut t = [BAD; 256];
    t[b' ' as usize] = WS;
    t[b'\t' as usize] = WS;
    t[b'\n' as usize] = WS;
    t[b'\r' as usize] = WS;
    t[0x0c] = WS;
    t[b'(' as usize] = OPEN;
    t[b')' as usize] = CLOSE;
    t[b';' as usize] = SEMI;
    t[b'|' as usize] = BAR;
    t[b'"' as usize] = QUOTE;
    t[b':' as usize] = COLON;
    t[b'#' as usize] = HASH;
    let mut c = b'0';
    while c <= b'9' {
        t[c as usize] = DIGIT;
        c += 1;
    }
    let mut c = b'a';
    while c <= b'z' {
        t[c as usize] = SYM;
        t[(c - b'a' + b'A') as usize] = SYM;
        c += 1;
    }
    let extra = b"~!@$%^&*_-+=<>.?/";
    let mut i = 0;
    while i < extra.len() {
        t[extra[i] as usize] = SYM;
        i += 1;
    }
    t
};

/// Bytes that may continue a simple symbol, keyword or numeral.
const CONTINUES: [bool; 256] = {
    let mut t = [false; 256];
    let mut b = 0;
    while b < 256 {
        let c = CLASS[b];
        t[b] = c == SYM || c == DIGIT || c == COLON || c == HASH;
        b += 1;
    }
    t
};

#[inline(always)]
fn continues(b: u8) -> bool {
    CONTINUES[b as usize]
}

const HASH_SEED: u32 = 0x811c_9dc5;

/// One FNV-1a step, applied while a spelling is scanned.
#[inline(always)]
fn hash_step(hash: u32, b: u8) -> u32 {
    (hash ^ b as u32).wrapping_mul(0x0100_0193)
}

/// Presized workspace and result of one read.
pub struct Reader {
    nodes: Vec<Node>,
    kinds: Vec<NodeKind>,
    symbols: Vec<SymbolSpan>,
    slots: Vec<u32>,
    stack: Vec<Frame>,
    first: u32,
}

impl Reader {
    /// Reserve pools for inputs of up to `max_bytes` bytes. Nodes are bounded
    /// by the byte count; the symbol table holds at least `max_bytes / 8`
    /// distinct spellings, which suits ordinary scripts. Reserved pages are
    /// touched only as the read uses them.
    pub fn with_capacity(max_bytes: usize) -> Self {
        Self::with_capacities(max_bytes, max_bytes / 8)
    }

    /// Reserve pools for inputs of up to `max_bytes` bytes and at least
    /// `max_symbols` distinct spellings, kept at half load. A spelling and
    /// its separator take two bytes or more, so `max_bytes / 2` symbols
    /// always suffice.
    pub fn with_capacities(max_bytes: usize, max_symbols: usize) -> Self {
        let nodes = max_bytes.max(1);
        let slots = max_symbols.saturating_mul(2).max(128).next_power_of_two();
        Self {
            nodes: Vec::with_capacity(nodes),
            kinds: Vec::with_capacity(nodes),
            symbols: Vec::with_capacity(slots / 2),
            slots: vec![NONE; slots],
            stack: Vec::with_capacity(max_bytes.min(MAX_DEPTH) + 1),
            first: NONE,
        }
    }

    /// Read `src`, replacing the previous result. Never grows a pool.
    pub fn read(&mut self, src: &[u8]) -> Result<(), ReadError> {
        if src.len() >= NONE as usize || src.len() > self.nodes.capacity() {
            return Err(ReadError {
                code: ReadErrorCode::SourceTooLarge,
                offset: 0,
            });
        }
        self.nodes.clear();
        self.kinds.clear();
        // Clear only the slots the previous read filled, so the reset costs
        // the previous symbol count rather than the table size.
        for s in &self.symbols {
            self.slots[s.slot as usize] = NONE;
        }
        self.symbols.clear();
        self.stack.clear();
        self.stack.push(Frame {
            list: NONE,
            last: NONE,
        });
        self.first = NONE;
        let len = src.len();
        let mut i = 0usize;
        while i < len {
            let b = src[i];
            match CLASS[b as usize] {
                WS => i += 1,
                SEMI => {
                    while i < len && src[i] != b'\n' {
                        i += 1;
                    }
                }
                OPEN => {
                    let id = self.push(NodeKind::List, i, i + 1, NONE)?;
                    if self.stack.len() == self.stack.capacity() {
                        return Err(err(ReadErrorCode::DepthCapacity, i));
                    }
                    self.stack.push(Frame {
                        list: id,
                        last: NONE,
                    });
                    i += 1;
                }
                CLOSE => {
                    if self.stack.len() == 1 {
                        return Err(err(ReadErrorCode::UnexpectedClose, i));
                    }
                    let frame = self.stack.pop().unwrap_or(Frame {
                        list: NONE,
                        last: NONE,
                    });
                    self.nodes[frame.list as usize].end = (i + 1) as u32;
                    i += 1;
                }
                BAR => {
                    let start = i + 1;
                    let mut j = start;
                    let mut hash = HASH_SEED;
                    while j < len && src[j] != b'|' {
                        hash = hash_step(hash, src[j]);
                        j += 1;
                    }
                    if j == len {
                        return Err(err(ReadErrorCode::UnterminatedQuotedSymbol, i));
                    }
                    let sym = self.intern(src, start, j, hash, i)?;
                    self.push(NodeKind::Symbol, start, j, sym)?;
                    i = j + 1;
                }
                QUOTE => {
                    let start = i + 1;
                    let mut j = start;
                    loop {
                        if j == len {
                            return Err(err(ReadErrorCode::UnterminatedString, i));
                        }
                        if src[j] == b'"' {
                            if j + 1 < len && src[j + 1] == b'"' {
                                j += 2;
                                continue;
                            }
                            break;
                        }
                        j += 1;
                    }
                    self.push(NodeKind::String, start, j, NONE)?;
                    i = j + 1;
                }
                DIGIT => {
                    let start = i;
                    while i < len && CLASS[src[i] as usize] == DIGIT {
                        i += 1;
                    }
                    let mut kind = NodeKind::Numeral;
                    if i < len && src[i] == b'.' {
                        i += 1;
                        let frac = i;
                        while i < len && CLASS[src[i] as usize] == DIGIT {
                            i += 1;
                        }
                        if i == frac {
                            return Err(err(ReadErrorCode::InvalidLiteral, start));
                        }
                        kind = NodeKind::Decimal;
                    }
                    if i < len && continues(src[i]) {
                        return Err(err(ReadErrorCode::InvalidLiteral, start));
                    }
                    self.push(kind, start, i, NONE)?;
                }
                HASH => {
                    let start = i;
                    let kind = match src.get(i + 1) {
                        Some(b'x') => NodeKind::Hexadecimal,
                        Some(b'b') => NodeKind::Binary,
                        _ => return Err(err(ReadErrorCode::InvalidLiteral, i)),
                    };
                    i += 2;
                    let digits = i;
                    while i < len && src[i].is_ascii_hexdigit() {
                        if kind == NodeKind::Binary && src[i] != b'0' && src[i] != b'1' {
                            return Err(err(ReadErrorCode::InvalidLiteral, start));
                        }
                        i += 1;
                    }
                    if i == digits || (i < len && continues(src[i])) {
                        return Err(err(ReadErrorCode::InvalidLiteral, start));
                    }
                    self.push(kind, start, i, NONE)?;
                }
                SYM | COLON => {
                    let start = i;
                    let mut hash = hash_step(HASH_SEED, b);
                    i += 1;
                    while i < len && continues(src[i]) {
                        hash = hash_step(hash, src[i]);
                        i += 1;
                    }
                    let kind = if b == b':' {
                        NodeKind::Keyword
                    } else {
                        NodeKind::Symbol
                    };
                    let sym = self.intern(src, start, i, hash, start)?;
                    self.push(kind, start, i, sym)?;
                }
                _ => return Err(err(ReadErrorCode::InvalidByte, i)),
            }
        }
        if self.stack.len() != 1 {
            let open = self.stack[self.stack.len() - 1].list;
            return Err(err(
                ReadErrorCode::UnclosedList,
                self.nodes[open as usize].start as usize,
            ));
        }
        Ok(())
    }

    #[inline(always)]
    fn push(
        &mut self,
        kind: NodeKind,
        start: usize,
        end: usize,
        data: u32,
    ) -> Result<u32, ReadError> {
        if self.nodes.len() == self.nodes.capacity() {
            return Err(err(ReadErrorCode::NodeCapacity, start));
        }
        let id = self.nodes.len() as u32;
        self.nodes.push(Node {
            start: start as u32,
            end: end as u32,
            next: NONE,
            data,
        });
        self.kinds.push(kind);
        let top = self.stack.len() - 1;
        let frame = &mut self.stack[top];
        if frame.last != NONE {
            self.nodes[frame.last as usize].next = id;
        } else if frame.list != NONE {
            self.nodes[frame.list as usize].data = id;
        } else {
            self.first = id;
        }
        frame.last = id;
        Ok(id)
    }

    /// Return the id of the spelling `src[start..end]`, whose [`hash_step`]
    /// hash the caller computed while scanning it, adding it if new.
    #[inline(always)]
    fn intern(
        &mut self,
        src: &[u8],
        start: usize,
        end: usize,
        hash: u32,
        at: usize,
    ) -> Result<u32, ReadError> {
        let mask = self.slots.len() - 1;
        let mut slot = hash as usize & mask;
        loop {
            let id = self.slots[slot];
            if id == NONE {
                break;
            }
            let s = self.symbols[id as usize];
            if s.hash == hash && same_bytes(src, s.start as usize, s.end as usize, start, end) {
                return Ok(id);
            }
            slot = (slot + 1) & mask;
        }
        if self.symbols.len() == self.symbols.capacity() {
            return Err(err(ReadErrorCode::SymbolCapacity, at));
        }
        let id = self.symbols.len() as u32;
        self.symbols.push(SymbolSpan {
            start: start as u32,
            end: end as u32,
            hash,
            slot: slot as u32,
        });
        self.slots[slot] = id;
        Ok(id)
    }

    /// First top-level node, or [`NONE`] for an empty script.
    pub fn first(&self) -> u32 {
        self.first
    }

    pub fn node(&self, id: u32) -> Node {
        self.nodes[id as usize]
    }

    pub fn kind(&self, id: u32) -> NodeKind {
        self.kinds[id as usize]
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn symbol_count(&self) -> usize {
        self.symbols.len()
    }

    /// Spelling of an interned symbol id within the source it was read from.
    pub fn symbol<'s>(&self, src: &'s [u8], sym: u32) -> &'s [u8] {
        let s = self.symbols[sym as usize];
        &src[s.start as usize..s.end as usize]
    }
}

#[inline(always)]
fn err(code: ReadErrorCode, offset: usize) -> ReadError {
    ReadError {
        code,
        offset: offset as u32,
    }
}

/// Byte-wise span equality, written as an index loop so no `memcmp` call is
/// emitted. A slice-and-zip form measured more instructions and cycles here.
#[inline(always)]
fn same_bytes(src: &[u8], a: usize, a_end: usize, b: usize, b_end: usize) -> bool {
    if a_end - a != b_end - b {
        return false;
    }
    let mut k = 0;
    while a + k < a_end {
        if src[a + k] != src[b + k] {
            return false;
        }
        k += 1;
    }
    true
}

#[cfg(test)]
mod tests;
