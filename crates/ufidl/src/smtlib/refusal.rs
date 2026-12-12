//! Typed reasons an SMT-LIB script is refused.
//!
//! Lowering and the session return [`SmtError`], whose [`Refusal`] can be
//! tallied by kind with [`Refusal::code`]. Text is produced only by the
//! [`fmt::Display`] implementations, for the command layer.

use super::reader::{ReadError, ReadErrorCode};
use crate::contract::UfidlError;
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
    /// An arithmetic operator this frontend does not lower, such as `div`.
    UnsupportedOperator(Box<str>),
    /// Multiplication of two non-constant terms.
    Nonlinear,
    /// An integer literal beyond the signed 64-bit range.
    LiteralRange,
    /// Checked expression arithmetic outside the signed 64-bit range.
    Overflow,
    /// A Boolean where an integer is required, or the reverse; names the construct.
    SortMismatch(&'static str),
    /// A function or operator applied to the wrong number of arguments.
    Arity(Box<str>),
    /// `pop` below the first assertion level.
    PopUnderflow,
    /// `push` beyond the most assertion levels a session holds.
    ScopeCapacity,
    /// A `define-fun` template that applies itself or a later template.
    RecursiveDefinition(Box<str>),
    /// Template expansion exceeding the lowering work bound.
    ExpansionCapacity,
    /// A construct whose lowering needs more formula nodes than one check
    /// admits; names the construct.
    NodeCapacity(&'static str),
    /// The caller's deadline passed while reading or lowering.
    Deadline,
    /// `get-model` without a preceding satisfiable `check-sat`.
    NoModel,
    /// A consistent wide-route model cannot yet be represented by i64 values.
    WideModel,
    /// An explicit race was requested on the single-search wide route.
    WideThreads,
    /// The assembled check exceeds a solver contract limit.
    SolverCapacity(UfidlError),
    /// The solver's certificate failed independent verification.
    CertificateRejected(UfidlError),
}

impl Refusal {
    /// Stable kebab-case name of the refusal kind, for tallies.
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::Read(_) => "read",
            Refusal::Malformed(_) => "malformed",
            Refusal::NotUtf8 => "not-utf8",
            Refusal::UnsupportedCommand(_) => "unsupported-command",
            Refusal::UnsupportedSort(_) => "unsupported-sort",
            Refusal::UnsupportedLiteral => "unsupported-literal",
            Refusal::Undeclared(_) => "undeclared",
            Refusal::UnsupportedOperator(_) => "unsupported-operator",
            Refusal::Redeclared(_) => "redeclared",
            Refusal::Nonlinear => "nonlinear",
            Refusal::LiteralRange => "literal-range",
            Refusal::Overflow => "integer-overflow",
            Refusal::SortMismatch(_) => "sort-mismatch",
            Refusal::Arity(_) => "arity",
            Refusal::PopUnderflow => "pop-underflow",
            Refusal::ScopeCapacity => "scope-capacity",
            Refusal::RecursiveDefinition(_) => "recursive-definition",
            Refusal::ExpansionCapacity => "expansion-capacity",
            Refusal::NodeCapacity(_) => "node-capacity",
            Refusal::Deadline => "deadline",
            Refusal::NoModel => "no-model",
            Refusal::WideModel => "wide-model",
            Refusal::WideThreads => "wide-threads",
            Refusal::SolverCapacity(_) => "solver-capacity",
            Refusal::CertificateRejected(_) => "certificate-rejected",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Read(code) => write!(f, "SMT-LIB 2 read error {code:?}"),
            Refusal::Malformed(what) => write!(f, "malformed {what}"),
            Refusal::NotUtf8 => f.write_str("symbol is not UTF-8"),
            Refusal::UnsupportedCommand(c) => write!(f, "unsupported command '{c}'"),
            Refusal::UnsupportedSort(s) => write!(f, "unsupported sort '{s}' outside QF_UFLIA"),
            Refusal::UnsupportedLiteral => f.write_str("unsupported literal outside QF_UFLIA"),
            Refusal::Undeclared(s) => write!(f, "undeclared symbol '{s}'"),
            Refusal::UnsupportedOperator(s) => write!(f, "unsupported operator '{s}'"),
            Refusal::Redeclared(s) => write!(f, "'{s}' is already declared or reserved"),
            Refusal::Nonlinear => f.write_str("nonlinear multiplication is outside QF_UFLIA"),
            Refusal::LiteralRange => f.write_str("integer literal exceeds the 64-bit range"),
            Refusal::Overflow => f.write_str("integer arithmetic exceeds the 64-bit range"),
            Refusal::SortMismatch(what) => write!(f, "sort mismatch in {what}"),
            Refusal::Arity(name) => write!(f, "{name} has the wrong number of arguments"),
            Refusal::PopUnderflow => f.write_str("pop on an empty assertion stack"),
            Refusal::ScopeCapacity => f.write_str("push exceeds the assertion level limit"),
            Refusal::RecursiveDefinition(s) => write!(f, "'{s}' is applied recursively"),
            Refusal::ExpansionCapacity => f.write_str("template expansion exceeds the work bound"),
            Refusal::NodeCapacity(what) => write!(f, "{what} exceeds the formula node limit"),
            Refusal::Deadline => f.write_str("the deadline passed before the script was lowered"),
            Refusal::NoModel => f.write_str("get-model without a satisfiable check-sat"),
            Refusal::WideModel => f.write_str("wide route needs a model value outside i64"),
            Refusal::WideThreads => f.write_str("wide route does not support racing"),
            Refusal::SolverCapacity(e) => write!(f, "solver limit: {e}"),
            Refusal::CertificateRejected(e) => write!(f, "certificate rejected: {e}"),
        }
    }
}

/// A refusal and the byte offset of the construct it names, when known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmtError {
    pub reason: Refusal,
    pub offset: Option<u32>,
    /// Lines the script printed before the refused command, such as earlier
    /// `check-sat` answers.
    pub output: Vec<String>,
}

impl SmtError {
    pub(super) fn at(reason: Refusal, offset: u32) -> Self {
        Self {
            reason,
            offset: Some(offset),
            output: Vec::new(),
        }
    }
}

impl From<Refusal> for SmtError {
    fn from(reason: Refusal) -> Self {
        Self {
            reason,
            offset: None,
            output: Vec::new(),
        }
    }
}

impl From<ReadError> for SmtError {
    fn from(e: ReadError) -> Self {
        Self::at(Refusal::Read(e.code), e.offset)
    }
}

impl fmt::Display for SmtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "refused ({})", self.reason.code())?;
        if let Some(at) = self.offset {
            write!(f, " at byte {at}")?;
        }
        write!(f, ": {}", self.reason)
    }
}

impl std::error::Error for SmtError {}
