//! Typed reasons an SMT-LIB script is refused.
//!
//! Lowering returns a `Refused`, and the session an [`SmtError`], whose
//! report the `explain` module writes after the failure. A [`Refusal`] has no
//! text of its own.

use super::explain;
use super::reader::{ReadError, ReadErrorCode, Reader};
use crate::contract::{Invalid, UfidlError};
use ergodis_report::Report;
use std::fmt;

/// Why a script was refused. A variant carries the data that names the
/// construct, never preformatted text.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refusal {
    /// The reader stopped on malformed input or a reader capacity.
    Read(ReadErrorCode),
    /// A command or term lacks the shape SMT-LIB requires; names the construct.
    Malformed(&'static str),
    /// A symbol that is not UTF-8.
    NotUtf8,
    UnsupportedCommand(Box<str>),
    UnsupportedSort(Box<str>),
    /// A decimal, hexadecimal, binary or string literal inside a formula.
    UnsupportedLiteral,
    /// A function or constant symbol with no declaration or definition in scope.
    Undeclared(Box<str>),
    /// A declaration of a name that already has a meaning in scope, or of a
    /// reserved name.
    Redeclared(Box<str>),
    /// A name that one `let` binds twice, or one `define-fun` gives to two
    /// parameters.
    Repeated(Box<str>),
    /// A `:named` label on a term that uses this name of a `let` or a
    /// parameter around it.
    LabelledLocal(Box<str>),
    /// `:global-declarations` set after a declaration, a definition, an
    /// assertion or a `push`.
    LateGlobalDeclarations,
    /// An arithmetic operator this frontend does not lower, such as `div`.
    UnsupportedOperator(Box<str>),
    /// Multiplication of two non-constant terms.
    Nonlinear,
    /// An integer literal beyond the signed 64-bit range.
    LiteralRange,
    /// Checked expression arithmetic outside the signed 64-bit range. The
    /// lowering takes it as the signal to compute the value exactly, with
    /// radix terms, so no script path reaches it; its report remains as a
    /// defensive path.
    Overflow,
    /// A term of one sort where another is required.
    SortMismatch(Box<SortMismatch>),
    /// A function or operator applied to the wrong number of arguments.
    Arity(Box<ArityMismatch>),
    /// `pop` below the first assertion level.
    PopUnderflow,
    /// `push` beyond the most assertion levels a session holds.
    ScopeCapacity,
    /// A `define-fun` that uses its own name.
    RecursiveDefinition(Box<str>),
    /// Template expansion exceeding the lowering work bound.
    ExpansionCapacity,
    /// An application of a function to more arguments than the solver admits,
    /// with their number.
    ArgumentCapacity(Box<AppliedFunction>, usize),
    /// A `distinct` of this many arguments, which compares more pairs than one
    /// check admits formula nodes.
    DistinctCapacity(usize),
    /// More terms in the session than the solver admits: constants, distinct
    /// applications, and terms that lowering adds.
    TermCapacity,
    /// More nodes in the formulas of a check than the solver admits.
    FormulaCapacity,
    /// The formulas of a check need more memory than the session allows.
    Memory(Box<MemoryNeed>),
    /// The caller's deadline passed before the script's first command ran, or
    /// while the script waited for more of its text. Later, the checks left
    /// answer `unknown` instead.
    Deadline,
    /// `get-model` before any `check-sat`, or after one that did not answer
    /// `sat`.
    NoModel,
    /// `get-model` after a command that changed the assertions, declarations
    /// or scopes the last `check-sat` answered for.
    StaleModel,
    /// An explicit race was requested on the single-search wide route.
    WideThreads,
    /// The solver failed on a check within its limits.
    Internal(UfidlError),
    /// The solver's certificate failed independent verification.
    CertificateRejected(UfidlError),
}

impl From<Invalid> for Refusal {
    fn from(invalid: Invalid) -> Self {
        match invalid {
            Invalid::Terms(_) => Self::TermCapacity,
            Invalid::Nodes => Self::FormulaCapacity,
            Invalid::Form(error) => Self::Internal(error),
        }
    }
}

/// The two sorts of a [`Refusal::SortMismatch`]. The offset of its
/// [`SmtError`] is that of the term whose sort is `found`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SortMismatch {
    /// The construct that requires `expected`.
    pub context: &'static str,
    /// The sorts as SMT-LIB 2 writes them.
    pub expected: Box<str>,
    pub found: Box<str>,
    /// The function or operator whose argument was refused.
    pub applied: Option<AppliedFunction>,
}

/// The argument counts of a [`Refusal::Arity`]. The offset of its
/// [`SmtError`] is that of the application.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ArityMismatch {
    pub applied: AppliedFunction,
    /// The fewest arguments it takes.
    pub least: usize,
    /// The most arguments it takes, if there is a most.
    pub most: Option<usize>,
    /// The arguments it was given.
    pub found: usize,
}

/// The bytes of a [`Refusal::Memory`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MemoryNeed {
    /// An estimate of what the formulas of the check need.
    pub needed: u64,
    pub budget: u64,
    /// Whether two searches race, each with its own copy of the formulas.
    pub race: bool,
}

/// A declared or defined function, or a built-in operator, a script applies.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AppliedFunction {
    pub name: Box<str>,
    /// Byte offset of its declaration, unless it is built in or an earlier
    /// script of the session declared it.
    pub declared: Option<u32>,
}

/// A refusal on its way out of lowering, and the node of the part at fault: in
/// the script, or in the body of a defined function.
#[derive(Debug)]
pub(super) struct Refused {
    pub(super) reason: Refusal,
    pub(super) node: u32,
}

/// Why a script was refused, as a typed reason and as a report.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SmtError {
    pub reason: Refusal,
    /// Byte offset of the part at fault, when known. For a mistake inside the
    /// body of a defined function, it is that of the application that uses it.
    pub offset: Option<u32>,
    /// What to tell the person who wrote the script: `reason` first, then, when
    /// the script was given whole, the mistakes of the commands after it that
    /// correcting an earlier one cannot remove. Its `output` holds what
    /// the script printed before it was refused, each response followed by a
    /// newline. [`Report::text`] marks the lines when it is given the script.
    pub report: Report,
    /// The end of the script to give [`Report::text`]: the end of the last
    /// command that the report shows, or of the item that holds a mistake in
    /// reading. The excerpt then shows the same text whether the rest of the
    /// script had arrived or not.
    pub excerpt_end: u32,
}

impl SmtError {
    pub(super) fn unread(rd: &Reader, script: &str, error: ReadError) -> Self {
        Self {
            reason: Refusal::Read(error.code),
            offset: Some(error.offset),
            report: explain::unread(rd, script, error),
            excerpt_end: rd.excerpt_end(script.as_bytes(), error),
        }
    }

    /// The error of a script whose time ran out at its end, `script_end`.
    pub(super) fn late(script_end: usize) -> Self {
        Self {
            reason: Refusal::Deadline,
            offset: None,
            report: explain::late(),
            excerpt_end: script_end as u32,
        }
    }

    /// `script` up to [`SmtError::excerpt_end`], for showing the error's
    /// places.
    pub fn excerpt<'s>(&self, script: &'s [u8]) -> &'s [u8] {
        &script[..(self.excerpt_end as usize).min(script.len())]
    }
}

impl fmt::Display for SmtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.report.fmt(f)
    }
}

impl std::error::Error for SmtError {}
