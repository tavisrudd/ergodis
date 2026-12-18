#![forbid(unsafe_code)]

//! Versioned, bounded diagnostic interchange. A diagnostic describes a refusal;
//! it is never a verification record or an authorization to trust saved data.
//! Producers retain their own typed errors. Conversion and serialization are
//! cold operations performed after a refusal.

pub mod core;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

pub const SCHEMA: &str = "ergodis-diagnostic.v1";
pub const MAX_BYTES: usize = 4096;
pub const MAX_CONTEXT: usize = 16;
pub const MAX_CAUSE_DEPTH: usize = 2;

/// Stable codes accepted in schema v1. Rel frontend codes are in the REL table
/// below and keep their existing spelling.
pub const CODES: &[&str] = &[
    "ERG.DATALOG.BUDGET",
    "ERG.DATALOG.SOURCE",
    "ERG.DATALOG.BINDING",
    "ERG.CORE.SCHEMA",
    "ERG.CORE.SOURCE",
    "ERG.CORE.BUDGET",
    "ERG.CORE.SYNTAX",
    "ERG.CORE.SYMMETRY",
    "ERG.CORE.INVARIANCE",
    "ERG.CORE.BINDING",
    "ERG.CORE.REPLAY",
    "ERG.CORE.SUPPORT",
    "ERG.CORE.DERIVATION",
    "ERG.CORE.RANKED",
    "ERG.CORE.ENCODING",
    "ERG.CORE.COST_LIMIT",
    "ERG.CHECKER.REJECTED",
    "ERG.RECORD.MISMATCH",
    "ERG.CHECKER.DISAGREEMENT",
    "ERG.REL.EXTERNAL_INPUT",
    "ERG.REL.WEIGHTED_SEED",
    "ERG.REL.EVIDENCE_INVARIANT",
    "ERG.REL.WORKSPACE_LIMIT",
];

pub const REL_CODES: &[&str] = &[
    "REL0001", "REL0002", "REL0003", "REL0004", "REL0005", "REL0101", "REL0102", "REL0103",
    "REL0104", "REL0105", "REL0106", "REL0201", "REL0202", "REL0203", "REL0204", "REL0205",
    "REL0206", "REL0207", "REL0208", "REL0301", "REL0401", "REL0402", "REL0403", "REL0404",
    "REL0405", "REL0406", "REL0407", "REL0501", "REL0502", "REL0503", "REL0504", "REL0505",
    "REL0506", "REL0507",
];

pub fn known_code(code: &str) -> bool {
    CODES.contains(&code) || REL_CODES.contains(&code)
}

/// A decimal string on the wire, preserving all `u64` values in JavaScript.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decimal(pub u64);

impl Serialize for Decimal {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for Decimal {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        if value.is_empty()
            || (value.len() > 1 && value.starts_with('0'))
            || !value.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(serde::de::Error::custom("noncanonical decimal u64"));
        }
        value
            .parse::<u64>()
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Syntax,
    Source,
    Budget,
    Binding,
    Certificate,
    Record,
    Checker,
    Runtime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ByteSpan {
    /// SHA-256 of the exact source bytes, not a display path.
    pub source_sha256: String,
    pub start: u32,
    pub end: u32,
    pub related_start: Option<u32>,
}

impl ByteSpan {
    pub fn from_source(
        source: &[u8],
        start: u32,
        end: u32,
        related_start: Option<u32>,
    ) -> Option<Self> {
        if start > end
            || usize::try_from(end).ok()? > source.len()
            || related_start.is_some_and(|i| usize::try_from(i).map_or(true, |i| i > source.len()))
        {
            return None;
        }
        Some(Self {
            source_sha256: hex_digest(source),
            start,
            end,
            related_start,
        })
    }
}

/// Structural location. Indices are source-order coordinates; `span` is a byte
/// range bound to the exact source bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubjectKind {
    Program,
    Relations,
    Rules,
    Rule,
    Relation,
    Evaluation,
    Workspace,
    PreparedSource,
    PreparedEncoding,
    HeadAtom,
    BodyAtom,
    Fact,
    PreparedRelation,
    PreparedRule,
    PreparedHeadAtom,
    PreparedBodyAtom,
    PreparedFactRelation,
    PreparedFact,
    PreparedFactRecord,
    AdmittedSource,
    Contract,
    Certificate,
    Source,
    VerificationRecord,
    RelSource,
    LayerRelationRow,
    RelRecord,
    WeightedSeed,
    ExternalInput,
    LayerEvidence,
    RelLowering,
    StratifiedRoute,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subject {
    pub kind: SubjectKind,
    pub index: Option<u32>,
    pub parent_index: Option<u32>,
    pub span: Option<ByteSpan>,
}

impl Subject {
    pub fn new(kind: SubjectKind) -> Self {
        Self {
            kind,
            index: None,
            parent_index: None,
            span: None,
        }
    }
}

/// Ordered, named facts. Names and values are capped by the interchange
/// validator; callers must not put secrets or unbounded source snippets here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    pub name: String,
    pub value: String,
}

impl Context {
    pub fn new(name: &str, value: impl ToString) -> Self {
        Self {
            name: name.into(),
            value: value.to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub bound: String,
    pub object: SubjectKind,
    pub observed: Decimal,
    pub limit: Option<Decimal>,
    pub unit: String,
    pub round: Option<u32>,
    pub knob: Option<String>,
    pub limit_source: String,
    pub retry: String,
    /// True for a saturating projection: `observed` is a lower bound.
    pub observed_at_least: bool,
    /// True when a narrow producer field may have saturated its ceiling.
    pub limit_at_least: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustKind {
    CertificateRejected,
    CheckerRejected,
    StoredRecordMismatch,
    CheckerDisagreement,
    BindingFailure,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trust {
    pub kind: TrustKind,
    pub scope: String,
    pub first_failed_field: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diagnostic {
    pub schema: String,
    pub code: String,
    pub class: Class,
    pub severity: Severity,
    pub operation: String,
    pub message_key: String,
    pub subject: Subject,
    pub context: Vec<Context>,
    pub budget: Option<Budget>,
    pub trust: Option<Trust>,
    pub cause: Option<Box<Diagnostic>>,
    /// Stable content identifier on the wire. Use [`Diagnostic::content_id`]
    /// for an in-memory value, since public fields may be edited after decode.
    diagnostic_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiagnosticError {
    Invalid,
    TooLarge,
    Malformed,
}

impl std::fmt::Display for DiagnosticError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self {
            Self::Invalid => "invalid diagnostic fields or identity",
            Self::TooLarge => "diagnostic exceeds the byte limit",
            Self::Malformed => "malformed diagnostic JSON",
        };
        f.write_str(message)
    }
}

impl std::error::Error for DiagnosticError {}

impl Diagnostic {
    pub fn new(code: &str, class: Class, operation: &str, subject: Subject) -> Self {
        Self {
            schema: SCHEMA.into(),
            code: code.into(),
            class,
            severity: Severity::Error,
            operation: operation.into(),
            message_key: code.into(),
            subject,
            context: Vec::new(),
            budget: None,
            trust: None,
            cause: None,
            diagnostic_id: String::new(),
        }
    }

    fn validate(&self, depth: usize) -> Result<(), DiagnosticError> {
        if depth > MAX_CAUSE_DEPTH
            || self.schema != SCHEMA
            || !known_code(&self.code)
            || self.message_key != self.code
            || self.operation.len() > 64
            || self.operation.is_empty()
            || self.context.len() > MAX_CONTEXT
            || self
                .context
                .iter()
                .any(|c| c.name.len() > 64 || c.value.len() > 256)
            || self.budget.as_ref().is_some_and(|b| {
                [
                    b.bound.as_str(),
                    b.unit.as_str(),
                    b.limit_source.as_str(),
                    b.retry.as_str(),
                ]
                .iter()
                .any(|v| v.len() > 64)
                    || b.knob.as_ref().is_some_and(|v| v.len() > 64)
            })
            || self.trust.as_ref().is_some_and(|t| {
                t.scope.len() > 64 || t.first_failed_field.as_ref().is_some_and(|v| v.len() > 64)
            })
            || self.subject.span.as_ref().is_some_and(|s| {
                s.start > s.end
                    || s.source_sha256.len() != 64
                    || !s
                        .source_sha256
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            })
            || matches!(
                self.code.as_str(),
                "ERG.DATALOG.BUDGET" | "ERG.REL.WORKSPACE_LIMIT" | "REL0503"
            ) && self.budget.is_none()
            || self.budget.as_ref().is_some_and(|b| {
                (b.limit.is_none() && b.limit_source != "unknown")
                    || (b.limit.is_some() && b.limit_source == "unknown")
                    || (b.limit_at_least && b.limit.is_none())
            })
            || match self.code.as_str() {
                "ERG.RECORD.MISMATCH" => self
                    .trust
                    .as_ref()
                    .is_none_or(|t| t.kind != TrustKind::StoredRecordMismatch),
                "ERG.CHECKER.DISAGREEMENT" => self
                    .trust
                    .as_ref()
                    .is_none_or(|t| t.kind != TrustKind::CheckerDisagreement),
                "ERG.CHECKER.REJECTED" => self.trust.as_ref().is_none_or(|t| {
                    !matches!(
                        t.kind,
                        TrustKind::CheckerRejected | TrustKind::CertificateRejected
                    )
                }),
                _ => false,
            }
        {
            return Err(DiagnosticError::Invalid);
        }
        if let Some(cause) = &self.cause {
            cause.validate(depth + 1)?;
        }
        Ok(())
    }

    fn seal(&mut self) -> Result<(), DiagnosticError> {
        if let Some(cause) = &mut self.cause {
            cause.seal()?;
        }
        self.validate(0)?;
        self.diagnostic_id.clear();
        let bytes = serde_json::to_vec(self).map_err(|_| DiagnosticError::Malformed)?;
        self.diagnostic_id = hex_digest(&bytes);
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, DiagnosticError> {
        let mut value = self.clone();
        value.seal()?;
        let bytes = serde_json::to_vec(&value).map_err(|_| DiagnosticError::Malformed)?;
        if bytes.len() > MAX_BYTES {
            return Err(DiagnosticError::TooLarge);
        }
        Ok(bytes)
    }

    /// Compute the identifier of the current fields, without claiming that
    /// the source or any saved verification record is trusted.
    pub fn content_id(&self) -> Result<String, DiagnosticError> {
        let mut value = self.clone();
        value.seal()?;
        Ok(value.diagnostic_id)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, DiagnosticError> {
        if bytes.len() > MAX_BYTES {
            return Err(DiagnosticError::TooLarge);
        }
        let value: Self = serde_json::from_slice(bytes).map_err(|_| DiagnosticError::Malformed)?;
        value.validate(0)?;
        let mut expected = value.clone();
        expected.seal()?;
        // Sealing preserves the cause chain, so corresponding nodes must agree.
        let received = std::iter::successors(Some(&value), |node| node.cause.as_deref());
        let sealed = std::iter::successors(Some(&expected), |node| node.cause.as_deref());
        if received
            .zip(sealed)
            .any(|(received, sealed)| received.diagnostic_id != sealed.diagnostic_id)
        {
            return Err(DiagnosticError::Invalid);
        }
        Ok(value)
    }
}

pub fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests;
