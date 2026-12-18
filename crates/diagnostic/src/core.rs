//! Cold conversion of public contract and replay refusals. The original typed
//! error remains the producer's API; this module does not change the checker.

use crate::{
    Budget, Class, Context, Decimal, Diagnostic, Subject, SubjectKind as K, Trust, TrustKind,
};
use ergodis_contract::datalog::{
    AdmissionRefusal, AtomPosition, BindingObject, BindingReason, BudgetBound, BudgetKnob,
    BudgetObject, BudgetRefusal, BudgetUnit, SourceObject,
};
use ergodis_contract::rule_contract::Error;
use ergodis_verify::datalog_record::{RecordField, ReplayError};

pub fn budget(refusal: &BudgetRefusal, operation: &str) -> Diagnostic {
    let (kind, index) = match refusal.object {
        BudgetObject::Program => (K::Program, None),
        BudgetObject::Relations => (K::Relations, None),
        BudgetObject::Rules => (K::Rules, None),
        BudgetObject::Rule { index } => (K::Rule, Some(index)),
        BudgetObject::Relation { index } => (K::Relation, Some(index)),
        BudgetObject::Evaluation => (K::Evaluation, None),
        BudgetObject::Workspace => (K::Workspace, None),
        BudgetObject::PreparedSource => (K::PreparedSource, None),
        BudgetObject::PreparedEncoding => (K::PreparedEncoding, None),
    };
    let mut subject = Subject::new(kind);
    subject.index = index;
    let mut d = Diagnostic::new("ERG.DATALOG.BUDGET", Class::Budget, operation, subject);
    let bound = match refusal.bound {
        BudgetBound::Domain => "domain",
        BudgetBound::RelationCount => "relation_count",
        BudgetBound::RuleCount => "rule_count",
        BudgetBound::Variables => "variables",
        BudgetBound::PreparedBytes => "prepared_bytes",
        BudgetBound::MaxRows => "max_rows",
        BudgetBound::WorkspaceBytes => "workspace_bytes",
        BudgetBound::Reservation => "reservation",
        BudgetBound::Rounds => "rounds",
    };
    let unit = match refusal.unit {
        BudgetUnit::Values => "values",
        BudgetUnit::Items => "items",
        BudgetUnit::Bytes => "bytes",
        BudgetUnit::Rows => "rows",
        BudgetUnit::Rounds => "rounds",
    };
    let limit_source = if refusal.limit.is_none() {
        "unknown"
    } else if refusal.knob.is_some() {
        "caller"
    } else {
        "contract"
    };
    let retry = if refusal.knob.is_some() {
        "adjust_caller_limit"
    } else {
        "none"
    };
    d.budget = Some(Budget {
        bound: bound.into(),
        object: kind,
        observed: Decimal(refusal.observed),
        limit: refusal.limit.map(Decimal),
        unit: unit.into(),
        round: refusal.round,
        knob: refusal.knob.map(|k| match k {
            BudgetKnob::MaxRows => "max_rows".into(),
        }),
        limit_source: limit_source.into(),
        retry: retry.into(),
        observed_at_least: refusal.observed == u64::MAX,
        limit_at_least: refusal.limit == Some(u64::MAX),
    });
    d
}

fn source_object(object: SourceObject) -> Subject {
    let (kind, index, parent) = match object {
        SourceObject::Program => (K::Program, None, None),
        SourceObject::Relation { index } => (K::Relation, Some(index), None),
        SourceObject::Rule { index } => (K::Rule, Some(index), None),
        SourceObject::Atom {
            rule_index,
            position,
        } => atom(false, rule_index, position),
        SourceObject::Fact { index } => (K::Fact, Some(index), None),
        SourceObject::PreparedSource => (K::PreparedSource, None, None),
        SourceObject::PreparedRelation { index } => (K::PreparedRelation, Some(index), None),
        SourceObject::PreparedRule { index } => (K::PreparedRule, Some(index), None),
        SourceObject::PreparedAtom {
            rule_index,
            position,
        } => atom(true, rule_index, position),
        SourceObject::PreparedFactRelation { index } => {
            (K::PreparedFactRelation, Some(index), None)
        }
        SourceObject::PreparedFact {
            relation_index,
            row_index,
        } => (K::PreparedFact, Some(row_index), Some(relation_index)),
        SourceObject::PreparedFactRecord {
            index,
            relation_index,
        } => (K::PreparedFactRecord, Some(index), Some(relation_index)),
        SourceObject::PreparedEncoding => (K::PreparedEncoding, None, None),
    };
    Subject {
        kind,
        index,
        parent_index: parent,
        span: None,
    }
}

fn atom(prepared: bool, rule: u32, position: AtomPosition) -> (K, Option<u32>, Option<u32>) {
    match position {
        AtomPosition::Head => (
            if prepared {
                K::PreparedHeadAtom
            } else {
                K::HeadAtom
            },
            None,
            Some(rule),
        ),
        AtomPosition::Body { index } => (
            if prepared {
                K::PreparedBodyAtom
            } else {
                K::BodyAtom
            },
            Some(index),
            Some(rule),
        ),
    }
}

pub fn source(refusal: &ergodis_contract::datalog::SourceRefusal, operation: &str) -> Diagnostic {
    let mut d = Diagnostic::new(
        "ERG.DATALOG.SOURCE",
        Class::Source,
        operation,
        source_object(refusal.object),
    );
    use ergodis_contract::datalog::SourceRequirement as R;
    let requirement = match refusal.requirement {
        R::NonemptyRelations => "nonempty_relations",
        R::NoSymmetries => "no_symmetries",
        R::Identifier => "identifier",
        R::NonzeroArity => "nonzero_arity",
        R::ArityAtMostMax => "arity_at_most_max",
        R::UniqueRelationName => "unique_relation_name",
        R::NonemptyBody => "nonempty_body",
        R::BodyAtMostMax => "body_at_most_max",
        R::RelationExists => "relation_exists",
        R::ArityMatches => "arity_matches",
        R::ConstantInDomain => "constant_in_domain",
        R::VariableIdentifier => "variable_identifier",
        R::VariableIndexInRange => "variable_index_in_range",
        R::CanonicalVariableNumbering => "canonical_variable_numbering",
        R::VariableBoundByBody => "variable_bound_by_body",
        R::HeadNotInput => "head_not_input",
        R::FactArityMatches => "fact_arity_matches",
        R::FactValuesInDomain => "fact_values_in_domain",
        R::CanonicalBooleanCost => "canonical_boolean_cost",
        R::FactStrideMatches => "fact_stride_matches",
        R::FactCountMatchesRecords => "fact_count_matches_records",
        R::FactRelationOrder => "fact_relation_order",
        R::FactRelationExists => "fact_relation_exists",
        R::FactIndexMatches => "fact_index_matches",
        R::FactOffsetMatches => "fact_offset_matches",
        R::FactPoolLengthMatches => "fact_pool_length_matches",
        R::VariableCountMatches => "variable_count_matches",
        R::FactCountMatchesRelations => "fact_count_matches_relations",
        R::CanonicalSerialization => "canonical_serialization",
    };
    d.context.push(Context::new("requirement", requirement));
    d
}

pub fn binding(refusal: &ergodis_contract::datalog::BindingRefusal, operation: &str) -> Diagnostic {
    let object = match refusal.object {
        BindingObject::PreparedEncoding => K::PreparedEncoding,
        BindingObject::AdmittedSource => K::AdmittedSource,
        BindingObject::Workspace => K::Workspace,
    };
    let reason = match refusal.reason {
        BindingReason::IdentityMismatch => "identity_mismatch",
        BindingReason::RoundTripMismatch => "round_trip_mismatch",
        BindingReason::WorkspaceShapeMismatch => "workspace_shape_mismatch",
    };
    let mut d = Diagnostic::new(
        "ERG.DATALOG.BINDING",
        Class::Binding,
        operation,
        Subject::new(object),
    );
    d.context.push(Context::new("reason", reason));
    d.trust = Some(Trust {
        kind: TrustKind::BindingFailure,
        scope: "source".into(),
        first_failed_field: Some(reason.into()),
    });
    d
}

/// The diagnostic of a checker's own source admission failure: the same one
/// admission itself would give.
pub fn admission(refusal: &AdmissionRefusal, operation: &str) -> Diagnostic {
    match refusal {
        AdmissionRefusal::Budget(r) => budget(r, operation),
        AdmissionRefusal::Source(r) => source(r, operation),
        AdmissionRefusal::Binding(r) => binding(r, operation),
        AdmissionRefusal::Schema => contract(&Error::Schema, operation),
        AdmissionRefusal::Encoding => contract(&Error::Encoding, operation),
        AdmissionRefusal::Other => contract(&Error::Source, operation),
    }
}

pub fn contract(error: &Error, operation: &str) -> Diagnostic {
    use ergodis_contract::{derivation::Rejection as D, ranked::Rejection as R};
    match error {
        Error::DatalogBudget(r) => budget(r, operation),
        Error::DatalogSource(r) => source(r, operation),
        Error::DatalogBinding(r) => binding(r, operation),
        Error::Derivation(D::Admission(r)) | Error::Ranked(R::Admission(r)) => {
            admission(r, operation)
        }
        other => {
            let (code, class, reason): (&str, Class, Option<&str>) = match other {
                Error::Schema => ("ERG.CORE.SCHEMA", Class::Source, None),
                Error::Source => ("ERG.CORE.SOURCE", Class::Source, None),
                Error::Budget => ("ERG.CORE.BUDGET", Class::Budget, None),
                Error::Syntax => ("ERG.CORE.SYNTAX", Class::Syntax, None),
                Error::Symmetry => ("ERG.CORE.SYMMETRY", Class::Source, None),
                Error::Invariance => ("ERG.CORE.INVARIANCE", Class::Certificate, None),
                Error::Binding => ("ERG.CORE.BINDING", Class::Binding, None),
                Error::Support => ("ERG.CORE.SUPPORT", Class::Certificate, None),
                Error::Encoding => ("ERG.CORE.ENCODING", Class::Source, None),
                Error::CostLimit { .. } => ("ERG.CORE.COST_LIMIT", Class::Budget, None),
                Error::Replay(r) => (
                    "ERG.CORE.REPLAY",
                    Class::Certificate,
                    Some(replay_reason(*r)),
                ),
                Error::Derivation(r) => (
                    "ERG.CORE.DERIVATION",
                    Class::Certificate,
                    Some(derivation_reason(*r).0),
                ),
                Error::Ranked(r) => (
                    "ERG.CORE.RANKED",
                    Class::Certificate,
                    Some(ranked_reason(*r).0),
                ),
                _ => unreachable!(),
            };
            let mut d = Diagnostic::new(code, class, operation, Subject::new(K::Contract));
            if let Some(reason) = reason {
                d.context.push(Context::new("rejection", reason));
            }
            match other {
                Error::CostLimit { relation, tuple } => {
                    let tuple: Vec<String> = tuple.iter().map(u32::to_string).collect();
                    d.context.push(Context::new("relation", relation));
                    d.context.push(Context::new("tuple", tuple.join(",")));
                }
                Error::Derivation(r) => {
                    if let Some(index) = derivation_reason(*r).1 {
                        d.context.push(Context::new("index", index));
                    }
                }
                Error::Ranked(r) => {
                    let (_, relation, row) = ranked_reason(*r);
                    if let Some(relation) = relation {
                        d.context.push(Context::new("relation_index", relation));
                    }
                    if let Some(row) = row {
                        d.context.push(Context::new("row_index", row));
                    }
                    if let ergodis_contract::ranked::Rejection::Codec(codec) = r {
                        d.context
                            .push(Context::new("codec_reason", codec_reason(*codec)));
                    }
                }
                _ => {}
            }
            if matches!(class, Class::Certificate) {
                d.trust = Some(Trust {
                    kind: TrustKind::CertificateRejected,
                    scope: "certificate".into(),
                    first_failed_field: None,
                });
            }
            d
        }
    }
}

fn replay_reason(error: ergodis_contract::composition_graph::Error) -> &'static str {
    use ergodis_contract::composition_graph::Error as E;
    match error {
        E::Shape => "shape",
        E::Budget => "budget",
        E::Allocation => "allocation",
        E::Claim => "claim",
        E::Stale => "stale",
        E::SequenceOverflow => "sequence_overflow",
        E::Saturated(_) => "saturated",
    }
}

fn derivation_reason(
    error: ergodis_contract::derivation::Rejection,
) -> (&'static str, Option<u32>) {
    use ergodis_contract::derivation::Rejection as R;
    match error {
        R::Admission(_) => ("admission", None),
        R::Binding => ("binding", None),
        R::Coverage => ("coverage", None),
        R::Rule(i) => ("rule", Some(i)),
        R::Premise(i) => ("premise", Some(i)),
        R::Rank(i) => ("rank", Some(i)),
        R::Unification(i) => ("unification", Some(i)),
        R::Head(i) => ("head", Some(i)),
        R::Duplicate(i) => ("duplicate", Some(i)),
        R::Incomplete(i) => ("incomplete", Some(i)),
    }
}

fn ranked_reason(
    error: ergodis_contract::ranked::Rejection,
) -> (&'static str, Option<u32>, Option<u32>) {
    use ergodis_contract::ranked::Rejection as R;
    match error {
        R::Admission(_) => ("admission", None, None),
        R::Binding => ("binding", None, None),
        R::Coverage(i) => ("coverage", Some(i), None),
        R::Duplicate(i, j) => ("duplicate", Some(i), Some(j)),
        R::Unjustified(i, j) => ("unjustified", Some(i), Some(j)),
        R::Incomplete(i) => ("incomplete", Some(i), None),
        R::Codec(_) => ("codec", None, None),
    }
}

fn codec_reason(error: ergodis_contract::ranked::RankedCompactError) -> &'static str {
    use ergodis_contract::ranked::RankedCompactError as E;
    match error {
        E::Schema => "schema",
        E::Binding => "binding",
        E::RelationCount => "relation_count",
        E::RelationOrder => "relation_order",
        E::InvalidDomain => "invalid_domain",
        E::InvalidArity => "invalid_arity",
        E::InputRelation => "input_relation",
        E::ZeroRank => "zero_rank",
        E::RankOrder => "rank_order",
        E::ZeroCount => "zero_count",
        E::TupleCoverage => "tuple_coverage",
        E::NonMonotone => "non_monotone",
        E::DuplicateKey => "duplicate_key",
        E::OutOfUniverse => "out_of_universe",
        E::InvalidTag => "invalid_tag",
        E::NonCanonicalVarint => "non_canonical_varint",
        E::BitmapPadding => "bitmap_padding",
        E::Truncated => "truncated",
        E::TrailingBytes => "trailing_bytes",
        E::NonCanonical => "non_canonical",
        E::LengthOverflow => "length_overflow",
        E::InputLimit => "input_limit",
    }
}

fn record_field(field: RecordField) -> &'static str {
    match field {
        RecordField::Schema => "schema",
        RecordField::SourceSchema => "source_schema",
        RecordField::SourceId => "source_id",
        RecordField::CertificateSchema => "certificate_schema",
        RecordField::Certificate => "certificate",
        RecordField::Contract => "contract",
        RecordField::Checker => "checker",
    }
}

pub fn replay(error: &ReplayError, operation: &str) -> Diagnostic {
    match error {
        ReplayError::Rejected(error) => {
            let cause = contract(error, operation);
            let certificate =
                matches!(cause.class, Class::Certificate) || matches!(error, Error::Binding);
            let mut d = Diagnostic::new(
                "ERG.CHECKER.REJECTED",
                cause.class,
                operation,
                Subject::new(if certificate {
                    K::Certificate
                } else {
                    K::Source
                }),
            );
            d.trust = Some(Trust {
                kind: if certificate {
                    TrustKind::CertificateRejected
                } else {
                    TrustKind::CheckerRejected
                },
                scope: if certificate { "certificate" } else { "source" }.into(),
                first_failed_field: None,
            });
            d.cause = Some(Box::new(cause));
            d
        }
        ReplayError::Record(field) => {
            let field = record_field(*field);
            let mut d = Diagnostic::new(
                "ERG.RECORD.MISMATCH",
                Class::Record,
                operation,
                Subject::new(K::VerificationRecord),
            );
            d.context.push(Context::new("field", field));
            d.trust = Some(Trust {
                kind: TrustKind::StoredRecordMismatch,
                scope: "record".into(),
                first_failed_field: Some(field.into()),
            });
            d
        }
    }
}

#[cfg(test)]
mod tests;
