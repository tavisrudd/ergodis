//! Typed parsing, admission and verification outcomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Sat,
    Unsat,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resource {
    InputBytes,
    WorkspaceBytes,
    Variables,
    ClauseWidth,
    References,
    Work,
    CombinedWork,
    /// Wall time; the limit is in milliseconds.
    WallTime,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Encoding,
    Coverage,
    Width,
    NoWitness,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("not applicable: {0:?}")]
    NotApplicable(Shape),
    #[error("{resource:?} capacity {limit}")]
    Capacity { resource: Resource, limit: u64 },
}
impl Refusal {
    pub const fn capacity(resource: Resource, limit: u64) -> Self {
        Self::Capacity { resource, limit }
    }
    /// A clause wider than a fixed-width reader admits: a source shape rather than a workspace
    /// capacity.
    pub const fn is_clause_width(self) -> bool {
        matches!(
            self,
            Self::Capacity {
                resource: Resource::ClauseWidth,
                ..
            }
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dimensions {
    pub variables: u32,
    pub clauses: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("malformed DIMACS")]
    Malformed { dimensions: Option<Dimensions> },
    #[error("{refusal}")]
    Refused {
        #[source]
        refusal: Refusal,
        dimensions: Option<Dimensions>,
    },
}
impl ParseError {
    pub(crate) const SYNTAX: Self = Self::Malformed { dimensions: None };
    pub(crate) fn with_dimensions(self, dimensions: Dimensions) -> Self {
        let dimensions = Some(dimensions);
        match self {
            Self::Malformed { .. } => Self::Malformed { dimensions },
            Self::Refused { refusal, .. } => Self::Refused {
                refusal,
                dimensions,
            },
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Invariant,
    Arithmetic,
    CheckerRejected,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckError {
    Rejected,
    Refused(Refusal),
}

impl From<Refusal> for ParseError {
    fn from(refusal: Refusal) -> Self {
        Self::Refused {
            refusal,
            dimensions: None,
        }
    }
}
