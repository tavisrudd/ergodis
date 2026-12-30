//! One original source and its bounded normalized clause pools.
use crate::outcome::{Dimensions, ParseError, Refusal, Resource};
use crate::plan::{append_fixed, append_literals, reserve};
use sha2::{Digest, Sha256};
use std::sync::OnceLock;
/// Maximum original source size admitted by the shared parse allowance.
pub const SOURCE_CAP: usize = 128 << 20;
/// The widest clause that is read, in literals as written.
pub const MAX_CLAUSE_WIDTH: usize = 1024;
// Literal counts and pool ends fit u32: at most one literal per two body bytes.
const _: () = assert!(SOURCE_CAP / 2 <= u32::MAX as usize);
/// The scanner is not public.
///
/// ```compile_fail,E0432
/// use ergodis_sat::cnf::scan_dimacs_clauses;
/// ```
#[cfg(doctest)]
struct PrivateScanner;
mod normalize;
mod scanner;
pub use normalize::normalize_clause;
#[cfg(test)]
use scanner::scan_dimacs_clauses;

/// The identity cell is boxed so `Cnf` holds no `UnsafeCell` and clause loops can hoist its pools.
pub struct Source<'a> {
    bytes: &'a [u8],
    identity: Box<OnceLock<[u8; 32]>>,
}
impl<'a> Source<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            identity: Box::default(),
        }
    }
    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }
    pub fn identity(&self) -> &[u8; 32] {
        self.identity
            .get_or_init(|| Sha256::digest(self.bytes).into())
    }
}
/// One accumulator per parse, returned inside Cnf; not cache-line aligned because it is never an array element.
#[repr(C)]
#[derive(Debug, Default)]
pub struct Stats {
    pub raw_literals: u64,
    pub normalized_literals: u64,
    pub raw_widths: [u64; 5],
    pub normalized_widths: [u64; 5],
    pub raw_width_square_sum: u64,
    pub tautologies: u32,
    pub shortened: u32,
    pub source_is_ascii: bool,
    pub non_token_comments: bool,
}
const _: () = assert!(size_of::<Stats>() == 120 && align_of::<Stats>() == 8);
/// Borrowed normalized clauses with original ordinals and no owned storage.
/// Passed by value in registers, never stored in an array; the assertion pins three slices.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClauseView<'a> {
    literals: &'a [i32],
    ends: &'a [u32],
    flags: &'a [u8],
}
const _: () = assert!(
    size_of::<ClauseView>() == 6 * size_of::<usize>()
        && align_of::<ClauseView>() == align_of::<usize>()
);
impl<'a> ClauseView<'a> {
    /// Every clause in ordinal order: None for a tautology, Some(&[]) for a true empty clause.
    #[inline(always)]
    pub fn clauses(self) -> impl ExactSizeIterator<Item = Option<&'a [i32]>> {
        let literals = self.literals;
        self.spans()
            .map(move |span| span.map(|(start, end)| &literals[start as usize..end as usize]))
    }
    /// Every clause's normalized width in ordinal order, without building literal slices.
    #[inline(always)]
    pub fn widths(self) -> impl ExactSizeIterator<Item = Option<u32>> + 'a {
        self.spans()
            .map(|span| span.map(|(start, end)| end - start))
    }
    /// Each clause's literal range in ordinal order, None for a tautology.
    #[inline(always)]
    fn spans(self) -> impl ExactSizeIterator<Item = Option<(u32, u32)>> + 'a {
        let windows = self.ends.array_windows().zip(self.flags);
        windows.map(|(&[start, end], &flag)| (start < end || flag == 0).then_some((start, end)))
    }
    /// The literals of an admitted, non-tautological ordinal. Callers must already have
    /// refused tautologies; in release a tautology reads as an empty clause.
    #[inline(always)]
    pub fn clause(self, ordinal: usize) -> &'a [i32] {
        debug_assert_eq!(self.flags[ordinal], 0, "tautology at an admitted ordinal");
        let ends = &self.ends[ordinal..ordinal + 2];
        &self.literals[ends[0] as usize..ends[1] as usize]
    }
    /// None denotes a tautology or invalid ordinal; Some(&[]) is a true empty clause.
    #[inline(always)]
    pub fn normalized(self, ordinal: usize) -> Option<&'a [i32]> {
        let &end = self.ends.get(1..)?.get(ordinal)?;
        let start = self.ends[ordinal];
        if start == end && self.flags[ordinal] != 0 {
            return None;
        }
        Some(&self.literals[start as usize..end as usize])
    }
    /// None denotes a tautology, true empty clause, or invalid ordinal.
    #[inline(always)]
    pub fn non_empty(self, ordinal: usize) -> Option<&'a [i32]> {
        let &end = self.ends.get(1..)?.get(ordinal)?;
        let start = self.ends[ordinal];
        (start < end).then(|| &self.literals[start as usize..end as usize])
    }
}
pub struct Cnf<'a> {
    source: Source<'a>,
    variables: u32,
    literals: Vec<i32>,
    ends: Vec<u32>,
    /// One for a tautology, zero otherwise.
    flags: Vec<u8>,
    stats: Stats,
}
impl<'a> Cnf<'a> {
    /// Read a source of at most `input_bytes` bytes. A clause of more than [`MAX_CLAUSE_WIDTH`]
    /// literals is refused as `Refusal::NotApplicable(Shape::Width)`; every other size has a
    /// `Capacity` refusal. Each clause is stored sorted and without duplicate literals, and a
    /// tautology only as such.
    pub fn parse(input: &'a [u8], input_bytes: usize) -> Result<Self, ParseError> {
        Self::parse_with(input, input_bytes, |_, _| Ok(()))
    }
    /// Apply caller admission to each clause's raw width and normalized width (None for a
    /// tautology), before reading its suffix. Body scan and incomplete-body syntax errors
    /// carry the header dimensions; the hook's own errors pass unchanged.
    pub fn parse_with<E: From<ParseError>>(
        input: &'a [u8],
        input_bytes: usize,
        mut admit: impl FnMut(u32, Option<u32>) -> Result<(), E>,
    ) -> Result<Self, E> {
        let mut visit = |raw: u32, c: Option<&[i32]>| admit(raw, c.map(|c| c.len() as u32));
        // The source cap also bounds the pools, which are sized by the body.
        let source_cap = Refusal::capacity(Resource::InputBytes, SOURCE_CAP as u64);
        if input.len() > input_bytes {
            let caller_cap = Refusal::capacity(Resource::InputBytes, input_bytes as u64);
            return Err(ParseError::from(caller_cap).into());
        }
        if input.len() > SOURCE_CAP {
            return Err(ParseError::from(source_cap).into());
        }
        let mut remaining = input;
        let mut scanner = scanner::DimacsScanner::default();
        let (variables, clauses) = scanner::scan_dimacs_header(&mut scanner, &mut remaining)?;
        let dimensions = Dimensions { variables, clauses };
        let attach = |stop| match stop {
            Stop::Parse(error) => E::from(ParseError::with_dimensions(error, dimensions)),
            Stop::Visit(error) => error,
        };
        // Each terminator needs a byte and a separator, except the final one.
        // Header claims must fit the actual body before any reservation.
        let body = remaining.len() + 1;
        if clauses as usize > body / 2 {
            scanner::scan_dimacs_body(remaining, &mut scanner, &mut |raw: &mut [i32]| {
                visit(raw.len() as u32, normalize_clause(raw)).map_err(Stop::Visit)
            })
            .map_err(attach)?;
            return Err(attach(Stop::Parse(ParseError::SYNTAX)));
        }
        let mut result = Self {
            source: Source::new(input),
            variables,
            literals: reserve((body - clauses as usize * 2) / 2, source_cap)
                .map_err(ParseError::from)?,
            ends: reserve(clauses as usize + 1, source_cap).map_err(ParseError::from)?,
            flags: reserve(clauses as usize, source_cap).map_err(ParseError::from)?,
            stats: Stats::default(),
        };
        result.ends.push(0);
        struct Materializer<'a, 's, F> {
            cnf: &'a mut Cnf<'s>,
            visit: F,
            removed_widths: [u64; 5],
            complete: bool,
        }
        impl<E, F: FnMut(u32, Option<&[i32]>) -> Result<(), E>> scanner::Visitor<Stop<E>>
            for Materializer<'_, '_, F>
        {
            #[inline(always)]
            fn consume(&mut self, raw: &mut [i32]) -> Result<(), Stop<E>> {
                let width = raw.len() as u32;
                self.cnf.stats.raw_literals += u64::from(width);
                self.cnf.stats.raw_width_square_sum += u64::from(width) * u64::from(width);
                self.cnf.stats.raw_widths[(width as usize).min(4)] += 1;
                let normalized = normalize_clause(raw);
                (self.visit)(width, normalized).map_err(Stop::Visit)?;
                append_fixed(&mut self.cnf.flags, &[u8::from(normalized.is_none())])?;
                if let Some(literals) = normalized {
                    let normalized_width = literals.len() as u32;
                    if normalized_width != width {
                        self.removed_widths[(width as usize).min(4)] += 1;
                        self.cnf.stats.normalized_widths[literals.len().min(4)] += 1;
                        self.cnf.stats.shortened += 1;
                    }
                    // An incomplete body can exceed the reservation derived from its
                    // claimed terminators. Keep admission precedence through the scan;
                    // such a source cannot finish with the declared clause count.
                    if append_literals(&mut self.cnf.literals, literals).is_err() {
                        self.complete = false;
                    }
                } else {
                    self.removed_widths[(width as usize).min(4)] += 1;
                    self.cnf.stats.tautologies += 1;
                }
                append_fixed(&mut self.cnf.ends, &[self.cnf.literals.len() as u32])?;
                Ok(())
            }
        }
        let mut materializer = Materializer {
            cnf: &mut result,
            visit,
            removed_widths: [0; 5],
            complete: true,
        };
        scanner::scan_dimacs_body(remaining, &mut scanner, &mut materializer).map_err(attach)?;
        if !materializer.complete {
            return Err(attach(Stop::Parse(ParseError::SYNTAX)));
        }
        let removed_widths = materializer.removed_widths;
        result.stats.normalized_literals = result.literals.len() as u64;
        for (i, removed) in removed_widths.into_iter().enumerate() {
            result.stats.normalized_widths[i] += result.stats.raw_widths[i] - removed;
        }
        result.stats.source_is_ascii = scanner.source_is_ascii;
        result.stats.non_token_comments = scanner.non_token_comments;
        Ok(result)
    }
    #[inline(always)]
    pub fn view(&self) -> ClauseView<'_> {
        ClauseView {
            literals: &self.literals,
            ends: &self.ends,
            flags: &self.flags,
        }
    }
    /// None denotes a tautology or invalid ordinal; Some(&[]) is a true empty clause.
    #[inline(always)]
    pub fn normalized(&self, ordinal: usize) -> Option<&[i32]> {
        self.view().normalized(ordinal)
    }
    pub fn source(&self) -> &Source<'a> {
        &self.source
    }
    #[inline(always)]
    pub fn dimensions(&self) -> Dimensions {
        Dimensions {
            variables: self.variables,
            clauses: self.flags.len() as u32,
        }
    }
    pub fn stats(&self) -> &Stats {
        &self.stats
    }
    pub fn storage_bytes(&self) -> usize {
        (self.literals.capacity() + self.ends.capacity()) * 4
            + self.flags.capacity()
            + size_of::<OnceLock<[u8; 32]>>()
    }
}
// The parser's own body scan errors take the header dimensions; the caller's pass unchanged.
enum Stop<E> {
    Parse(ParseError),
    Visit(E),
}
impl<E, T: Into<ParseError>> From<T> for Stop<E> {
    fn from(error: T) -> Self {
        Self::Parse(error.into())
    }
}
/// Index a nonzero literal previously validated by the scanner.
pub fn literal_index(literal: i32) -> usize {
    (literal.unsigned_abs() as usize - 1) * 2 + usize::from(literal < 0)
}

#[cfg(test)]
mod tests;
