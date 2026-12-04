use ergodis_contract::datalog::{
    AtomPosition, BindingObject, BindingReason, BudgetBound, BudgetKnob, BudgetObject,
    BudgetRefusal, BudgetUnit, SourceObject, SourceRefusal, SourceRequirement,
};
use ergodis_contract::rule_contract::Error;
use ergodis_diagnostic::Diagnostic;
use ergodis_modules::{BUSY, CAPACITY, INVALID, STALE, UNSUPPORTED};
use ergodis_verify::datalog_record::ReplayError;
use serde::Serialize;

pub(crate) const REFUSAL_SCHEMA: &str = "datalog-module-refusal.v1";
pub(crate) const MAX_VERIFICATION_DETAIL_BYTES: usize = 512;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct RefusalRecord {
    pub schema: &'static str,
    pub operation: String,
    pub status: u32,
    pub refusal: RefusalDetail,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum RefusalDetail {
    Budget {
        bound: &'static str,
        object: BudgetObjectView,
        limit: Option<u64>,
        observed: u64,
        unit: &'static str,
        round: Option<u32>,
        knob: Option<&'static str>,
    },
    Source {
        object: SourceObjectView,
        requirement: &'static str,
    },
    Binding {
        object: &'static str,
        reason: &'static str,
    },
    Protocol {
        reason: &'static str,
        limit: Option<u64>,
        observed: Option<u64>,
    },
    Contract {
        reason: &'static str,
    },
    Verification {
        reason: &'static str,
        detail: Option<String>,
    },
    RecordMismatch {
        field: &'static str,
    },
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum BudgetObjectView {
    Program,
    Relations,
    Rules,
    Rule { index: u32 },
    Relation { index: u32 },
    Evaluation,
    Workspace,
    PreparedSource,
    PreparedEncoding,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum SourceObjectView {
    Program,
    Relation {
        index: u32,
    },
    Rule {
        index: u32,
    },
    Atom {
        rule_index: u32,
        position: AtomPositionView,
    },
    Fact {
        index: u32,
    },
    PreparedSource,
    PreparedRelation {
        index: u32,
    },
    PreparedRule {
        index: u32,
    },
    PreparedAtom {
        rule_index: u32,
        position: AtomPositionView,
    },
    PreparedFactRelation {
        index: u32,
    },
    PreparedFact {
        relation_index: u32,
        row_index: u32,
    },
    PreparedFactRecord {
        index: u32,
        relation_index: u32,
    },
    PreparedEncoding,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum AtomPositionView {
    Head,
    Body { index: u32 },
}

#[derive(Debug)]
pub(crate) struct Fault {
    pub status: u32,
    pub detail: RefusalDetail,
    diagnostic: Option<Box<DiagnosticSource>>,
}

#[derive(Debug)]
enum DiagnosticSource {
    Contract(Error),
    Replay(ReplayError),
    Budget(BudgetRefusal),
}

impl DiagnosticSource {
    fn convert(&self, operation: &str) -> Diagnostic {
        match self {
            Self::Contract(error) => ergodis_diagnostic::core::contract(error, operation),
            Self::Replay(error) => ergodis_diagnostic::core::replay(error, operation),
            Self::Budget(refusal) => ergodis_diagnostic::core::budget(refusal, operation),
        }
    }
}

impl Fault {
    pub fn protocol(reason: &'static str) -> Self {
        Self {
            status: INVALID,
            detail: RefusalDetail::Protocol {
                reason,
                limit: None,
                observed: None,
            },
            diagnostic: None,
        }
    }

    pub fn capacity(reason: &'static str, limit: u64, observed: u64) -> Self {
        Self {
            status: CAPACITY,
            detail: RefusalDetail::Protocol {
                reason,
                limit: Some(limit),
                observed: Some(observed),
            },
            diagnostic: None,
        }
    }

    pub fn capacity_unknown(reason: &'static str, limit: u64) -> Self {
        Self {
            status: CAPACITY,
            detail: RefusalDetail::Protocol {
                reason,
                limit: Some(limit),
                observed: None,
            },
            diagnostic: None,
        }
    }

    pub fn stale_handle(handle: u64) -> Self {
        Self {
            status: STALE,
            detail: RefusalDetail::Protocol {
                reason: "stale_or_foreign_handle",
                limit: None,
                observed: Some(handle),
            },
            diagnostic: None,
        }
    }

    pub fn stale(reason: &'static str) -> Self {
        Self {
            status: STALE,
            detail: RefusalDetail::Protocol {
                reason,
                limit: None,
                observed: None,
            },
            diagnostic: None,
        }
    }

    pub fn unsupported(reason: &'static str) -> Self {
        Self {
            status: UNSUPPORTED,
            detail: RefusalDetail::Protocol {
                reason,
                limit: None,
                observed: None,
            },
            diagnostic: None,
        }
    }

    pub fn busy(reason: &'static str) -> Self {
        Self {
            status: BUSY,
            detail: RefusalDetail::Protocol {
                reason,
                limit: None,
                observed: None,
            },
            diagnostic: None,
        }
    }

    pub fn checker_rejected(detail: String, error: Error) -> Self {
        Self {
            status: INVALID,
            detail: RefusalDetail::Verification {
                reason: "certificate_rejected",
                detail: Some(bounded_detail(detail)),
            },
            diagnostic: Some(Box::new(DiagnosticSource::Replay(ReplayError::Rejected(
                error,
            )))),
        }
    }

    pub fn from_replay(error: ReplayError) -> Self {
        match &error {
            ReplayError::Rejected(rejection) => Self {
                status: INVALID,
                detail: RefusalDetail::Verification {
                    reason: "record_replay_rejected",
                    detail: Some(bounded_detail(format!("{rejection:?}"))),
                },
                diagnostic: Some(Box::new(DiagnosticSource::Replay(error))),
            },
            ReplayError::Record(field) => Self {
                status: INVALID,
                detail: RefusalDetail::RecordMismatch {
                    field: match field {
                        ergodis_verify::datalog_record::RecordField::Schema => "schema",
                        ergodis_verify::datalog_record::RecordField::SourceSchema => {
                            "source_schema"
                        }
                        ergodis_verify::datalog_record::RecordField::SourceId => "source_id",
                        ergodis_verify::datalog_record::RecordField::CertificateSchema => {
                            "certificate_schema"
                        }
                        ergodis_verify::datalog_record::RecordField::Certificate => "certificate",
                        ergodis_verify::datalog_record::RecordField::Contract => "contract",
                        ergodis_verify::datalog_record::RecordField::Checker => "checker",
                    },
                },
                diagnostic: Some(Box::new(DiagnosticSource::Replay(error))),
            },
        }
    }

    pub fn diagnostic(&self, operation: &str) -> Option<Diagnostic> {
        self.diagnostic
            .as_ref()
            .map(|source| source.convert(operation))
    }

    pub fn from_contract(error: Error) -> Self {
        let diagnostic = Some(Box::new(DiagnosticSource::Contract(error.clone())));
        match error {
            Error::DatalogBudget(refusal) => Self::budget(refusal),
            Error::DatalogSource(refusal) => Self::source(refusal),
            Error::DatalogBinding(refusal) => Self::binding(refusal),
            other => Self {
                status: if matches!(other, Error::Budget) {
                    CAPACITY
                } else {
                    INVALID
                },
                detail: RefusalDetail::Contract {
                    reason: contract_error_tag(&other),
                },
                diagnostic,
            },
        }
    }

    pub fn datalog_budget(
        bound: BudgetBound,
        observed: u64,
        limit: u64,
        unit: BudgetUnit,
        knob: Option<BudgetKnob>,
    ) -> Self {
        Self::budget(BudgetRefusal {
            bound,
            object: BudgetObject::Workspace,
            limit: Some(limit),
            observed,
            unit,
            round: None,
            knob,
        })
    }

    fn budget(value: BudgetRefusal) -> Self {
        Self {
            status: CAPACITY,
            detail: RefusalDetail::Budget {
                bound: budget_bound(value.bound),
                object: budget_object(value.object),
                limit: value.limit,
                observed: value.observed,
                unit: budget_unit(value.unit),
                round: value.round,
                knob: value.knob.map(budget_knob),
            },
            diagnostic: Some(Box::new(DiagnosticSource::Budget(value))),
        }
    }

    fn source(value: SourceRefusal) -> Self {
        Self {
            status: INVALID,
            detail: RefusalDetail::Source {
                object: source_object(value.object),
                requirement: source_requirement(value.requirement),
            },
            diagnostic: Some(Box::new(DiagnosticSource::Contract(Error::DatalogSource(
                value,
            )))),
        }
    }

    fn binding(value: ergodis_contract::datalog::BindingRefusal) -> Self {
        Self {
            status: INVALID,
            detail: RefusalDetail::Binding {
                object: match value.object {
                    BindingObject::PreparedEncoding => "prepared_encoding",
                    BindingObject::AdmittedSource => "admitted_source",
                    BindingObject::Workspace => "workspace",
                },
                reason: match value.reason {
                    BindingReason::IdentityMismatch => "identity_mismatch",
                    BindingReason::RoundTripMismatch => "round_trip_mismatch",
                    BindingReason::WorkspaceShapeMismatch => "workspace_shape_mismatch",
                },
            },
            diagnostic: Some(Box::new(DiagnosticSource::Contract(Error::DatalogBinding(
                value,
            )))),
        }
    }
}

fn bounded_detail(mut detail: String) -> String {
    if detail.len() > MAX_VERIFICATION_DETAIL_BYTES {
        let mut end = MAX_VERIFICATION_DETAIL_BYTES;
        while !detail.is_char_boundary(end) {
            end -= 1;
        }
        detail.truncate(end);
    }
    detail
}

impl RefusalRecord {
    pub fn new(operation: String, fault: Fault) -> Self {
        Self {
            schema: REFUSAL_SCHEMA,
            operation,
            status: fault.status,
            refusal: fault.detail,
        }
    }
}

fn budget_bound(value: BudgetBound) -> &'static str {
    match value {
        BudgetBound::Domain => "domain",
        BudgetBound::RelationCount => "relation_count",
        BudgetBound::RuleCount => "rule_count",
        BudgetBound::Variables => "variables",
        BudgetBound::PreparedBytes => "prepared_bytes",
        BudgetBound::MaxRows => "max_rows",
        BudgetBound::WorkspaceBytes => "workspace_bytes",
        BudgetBound::Reservation => "reservation",
        BudgetBound::Rounds => "rounds",
    }
}

fn budget_object(value: BudgetObject) -> BudgetObjectView {
    match value {
        BudgetObject::Program => BudgetObjectView::Program,
        BudgetObject::Relations => BudgetObjectView::Relations,
        BudgetObject::Rules => BudgetObjectView::Rules,
        BudgetObject::Rule { index } => BudgetObjectView::Rule { index },
        BudgetObject::Relation { index } => BudgetObjectView::Relation { index },
        BudgetObject::Evaluation => BudgetObjectView::Evaluation,
        BudgetObject::Workspace => BudgetObjectView::Workspace,
        BudgetObject::PreparedSource => BudgetObjectView::PreparedSource,
        BudgetObject::PreparedEncoding => BudgetObjectView::PreparedEncoding,
    }
}

fn budget_unit(value: BudgetUnit) -> &'static str {
    match value {
        BudgetUnit::Values => "values",
        BudgetUnit::Items => "items",
        BudgetUnit::Bytes => "bytes",
        BudgetUnit::Rows => "rows",
        BudgetUnit::Rounds => "rounds",
    }
}

fn budget_knob(value: BudgetKnob) -> &'static str {
    match value {
        BudgetKnob::MaxRows => "max_rows",
    }
}

fn source_object(value: SourceObject) -> SourceObjectView {
    match value {
        SourceObject::Program => SourceObjectView::Program,
        SourceObject::Relation { index } => SourceObjectView::Relation { index },
        SourceObject::Rule { index } => SourceObjectView::Rule { index },
        SourceObject::Atom {
            rule_index,
            position,
        } => SourceObjectView::Atom {
            rule_index,
            position: atom_position(position),
        },
        SourceObject::Fact { index } => SourceObjectView::Fact { index },
        SourceObject::PreparedSource => SourceObjectView::PreparedSource,
        SourceObject::PreparedRelation { index } => SourceObjectView::PreparedRelation { index },
        SourceObject::PreparedRule { index } => SourceObjectView::PreparedRule { index },
        SourceObject::PreparedAtom {
            rule_index,
            position,
        } => SourceObjectView::PreparedAtom {
            rule_index,
            position: atom_position(position),
        },
        SourceObject::PreparedFactRelation { index } => {
            SourceObjectView::PreparedFactRelation { index }
        }
        SourceObject::PreparedFact {
            relation_index,
            row_index,
        } => SourceObjectView::PreparedFact {
            relation_index,
            row_index,
        },
        SourceObject::PreparedFactRecord {
            index,
            relation_index,
        } => SourceObjectView::PreparedFactRecord {
            index,
            relation_index,
        },
        SourceObject::PreparedEncoding => SourceObjectView::PreparedEncoding,
    }
}

fn atom_position(value: AtomPosition) -> AtomPositionView {
    match value {
        AtomPosition::Head => AtomPositionView::Head,
        AtomPosition::Body { index } => AtomPositionView::Body { index },
    }
}

fn source_requirement(value: SourceRequirement) -> &'static str {
    match value {
        SourceRequirement::NonemptyRelations => "nonempty_relations",
        SourceRequirement::NoSymmetries => "no_symmetries",
        SourceRequirement::Identifier => "identifier",
        SourceRequirement::NonzeroArity => "nonzero_arity",
        SourceRequirement::ArityAtMostMax => "arity_at_most_max",
        SourceRequirement::UniqueRelationName => "unique_relation_name",
        SourceRequirement::NonemptyBody => "nonempty_body",
        SourceRequirement::BodyAtMostMax => "body_at_most_max",
        SourceRequirement::RelationExists => "relation_exists",
        SourceRequirement::ArityMatches => "arity_matches",
        SourceRequirement::ConstantInDomain => "constant_in_domain",
        SourceRequirement::VariableIdentifier => "variable_identifier",
        SourceRequirement::VariableIndexInRange => "variable_index_in_range",
        SourceRequirement::CanonicalVariableNumbering => "canonical_variable_numbering",
        SourceRequirement::VariableBoundByBody => "variable_bound_by_body",
        SourceRequirement::HeadNotInput => "head_not_input",
        SourceRequirement::FactArityMatches => "fact_arity_matches",
        SourceRequirement::FactValuesInDomain => "fact_values_in_domain",
        SourceRequirement::CanonicalBooleanCost => "canonical_boolean_cost",
        SourceRequirement::FactStrideMatches => "fact_stride_matches",
        SourceRequirement::FactCountMatchesRecords => "fact_count_matches_records",
        SourceRequirement::FactRelationOrder => "fact_relation_order",
        SourceRequirement::FactRelationExists => "fact_relation_exists",
        SourceRequirement::FactIndexMatches => "fact_index_matches",
        SourceRequirement::FactOffsetMatches => "fact_offset_matches",
        SourceRequirement::FactPoolLengthMatches => "fact_pool_length_matches",
        SourceRequirement::VariableCountMatches => "variable_count_matches",
        SourceRequirement::FactCountMatchesRelations => "fact_count_matches_relations",
        SourceRequirement::CanonicalSerialization => "canonical_serialization",
    }
}

fn contract_error_tag(error: &Error) -> &'static str {
    match error {
        Error::Schema => "schema",
        Error::Source => "source",
        Error::Budget => "budget",
        Error::Syntax => "syntax",
        _ => "rule_contract",
    }
}
