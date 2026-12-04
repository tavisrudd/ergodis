//! Cold conversion of private Rel refusals to the public diagnostic envelope.
//! The typed producer errors and ordinary evaluator output remain unchanged.

use crate::rel_stratified::{Error, EvidenceField, ExternalInputIssue, RecordField, RecordKind};
use ergodis_diagnostic::{
    core, Budget, ByteSpan, Class, Context, Decimal, Diagnostic, DiagnosticError, Subject,
    SubjectKind, Trust, TrustKind,
};
use ergodis_rel_frontend::{
    Budget as RelBudget, ErrorCode, Failure, LowerFailure, SemanticFailure, NONE,
};

fn span(source: &[u8], start: u32, end: u32, related: u32) -> Result<ByteSpan, DiagnosticError> {
    ByteSpan::from_source(source, start, end, (related != NONE).then_some(related))
        .ok_or(DiagnosticError::Invalid)
}

fn source_subject(
    source: &[u8],
    start: u32,
    end: u32,
    related: u32,
) -> Result<Subject, DiagnosticError> {
    let mut subject = Subject::new(SubjectKind::RelSource);
    subject.span = Some(span(source, start, end, related)?);
    Ok(subject)
}

fn complete(diagnostic: Diagnostic) -> Result<Diagnostic, DiagnosticError> {
    diagnostic.encode()?;
    Ok(diagnostic)
}

pub fn syntax(source: &[u8], failure: Failure) -> Result<Diagnostic, DiagnosticError> {
    if failure.code.is_semantic() || failure.code.is_lowering() {
        return Err(DiagnosticError::Invalid);
    }
    let mut d = Diagnostic::new(
        failure.code.id(),
        Class::Syntax,
        "parse",
        source_subject(source, failure.start, failure.end, failure.related)?,
    );
    d.context.push(Context::new(
        "expected_kind",
        format!("{:?}", failure.expected),
    ));
    d.context
        .push(Context::new("expected_kind_id", failure.expected as u16));
    complete(d)
}

pub fn semantic(source: &[u8], failure: SemanticFailure) -> Result<Diagnostic, DiagnosticError> {
    if !failure.code.is_semantic() {
        return Err(DiagnosticError::Invalid);
    }
    let mut d = Diagnostic::new(
        failure.code.id(),
        Class::Source,
        "admit",
        source_subject(source, failure.start, failure.end, failure.related)?,
    );
    if failure.code == ErrorCode::ArityMismatch {
        d.context.push(Context::new("found_arity", failure.found));
        d.context
            .push(Context::new("expected_arity", failure.expected));
    }
    complete(d)
}

pub fn lowering(source: &[u8], failure: LowerFailure) -> Result<Diagnostic, DiagnosticError> {
    if !failure.code.is_lowering()
        || (failure.code == ErrorCode::BackendBudget
            && matches!(
                failure.budget,
                RelBudget::None
                    | RelBudget::GroundBody
                    | RelBudget::ClosedForall
                    | RelBudget::ClosedNegation
            ))
    {
        return Err(DiagnosticError::Invalid);
    }
    let mut d = Diagnostic::new(
        failure.code.id(),
        if failure.code == ErrorCode::BackendBudget {
            Class::Budget
        } else {
            Class::Source
        },
        "lower",
        source_subject(source, failure.start, failure.end, failure.related)?,
    );
    if failure.code == ErrorCode::BackendBudget {
        let (bound, unit) = rel_budget(failure.budget);
        d.budget = Some(Budget {
            bound: bound.into(),
            object: SubjectKind::RelLowering,
            observed: Decimal(u64::from(failure.found)),
            limit: Some(Decimal(u64::from(failure.limit))),
            unit: unit.into(),
            round: None,
            knob: None,
            limit_source: "backend".into(),
            retry: "none".into(),
            observed_at_least: failure.found == u32::MAX,
            limit_at_least: failure.limit == u32::MAX,
        });
    } else {
        d.context
            .push(Context::new("lowering_shape", failure.budget.name()));
    }
    complete(d)
}

fn rel_budget(budget: RelBudget) -> (&'static str, &'static str) {
    match budget {
        RelBudget::None => ("none", "items"),
        RelBudget::Relations => ("relations", "relations"),
        RelBudget::Rules => ("rules", "rules"),
        RelBudget::Literals => ("literals", "literals"),
        RelBudget::Terms => ("terms", "terms"),
        RelBudget::Values => ("values", "values"),
        RelBudget::Facts => ("facts", "facts"),
        RelBudget::Arity => ("arity", "arguments"),
        RelBudget::Variables => ("variables", "variables"),
        RelBudget::Domain => ("domain", "values"),
        RelBudget::Disjuncts => ("disjuncts", "disjuncts"),
        RelBudget::Depth => ("depth", "levels"),
        RelBudget::Parts => ("parts", "parts"),
        RelBudget::Columns => ("columns", "columns"),
        RelBudget::BodyAtoms => ("body_atoms", "atoms"),
        RelBudget::GroundBody => ("ground_body", "items"),
        RelBudget::Complement => ("complement", "facts"),
        RelBudget::ClosedNegation => ("closed_negation", "variables"),
        RelBudget::ClosedForall => ("closed_forall", "items"),
        RelBudget::LayerTuples => ("layer_tuples", "tuples"),
        RelBudget::Filter => ("filter", "pairs"),
        RelBudget::RowCapacity => ("row_capacity", "rows"),
    }
}

pub fn stratified(source: &[u8], error: &Error) -> Result<Diagnostic, DiagnosticError> {
    let d = match error {
        Error::Lowering(failure) => return lowering(source, *failure),
        Error::Core(error) => core::contract(error, "evaluate"),
        Error::CheckersDisagree(disagreement) => {
            let mut subject = Subject::new(SubjectKind::LayerRelationRow);
            subject.index = Some(disagreement.relation_index);
            subject.parent_index = Some(disagreement.layer);
            let mut d = Diagnostic::new(
                "ERG.CHECKER.DISAGREEMENT",
                Class::Checker,
                "cross_check",
                subject,
            );
            d.context
                .push(Context::new("relation", &disagreement.relation));
            d.context.push(Context::new("row", disagreement.row));
            d.context.push(Context::new(
                "evaluated",
                serde_json::to_string(&disagreement.evaluated)
                    .map_err(|_| DiagnosticError::Malformed)?,
            ));
            d.context.push(Context::new(
                "checked",
                serde_json::to_string(&disagreement.checked)
                    .map_err(|_| DiagnosticError::Malformed)?,
            ));
            d.trust = Some(Trust {
                kind: TrustKind::CheckerDisagreement,
                scope: "layer".into(),
                first_failed_field: Some("closure".into()),
            });
            d
        }
        Error::RecordMismatch { kind, index, field } => {
            let mut subject = Subject::new(SubjectKind::RelRecord);
            subject.index = u32::try_from(*index).ok();
            let mut d = Diagnostic::new(
                "ERG.RECORD.MISMATCH",
                Class::Record,
                "verify_record",
                subject,
            );
            let field = record_field(*field);
            d.context
                .push(Context::new("record_kind", record_kind(*kind)));
            d.context.push(Context::new("record_index", index));
            d.context.push(Context::new("field", field));
            d.trust = Some(Trust {
                kind: TrustKind::StoredRecordMismatch,
                scope: "record".into(),
                first_failed_field: Some(field.into()),
            });
            d
        }
        Error::RouteBudget {
            layer,
            failure,
            projected,
            limit,
        } => {
            if failure.code != ErrorCode::BackendBudget {
                return Err(DiagnosticError::Invalid);
            }
            let mut d = lowering(source, *failure)?;
            d.subject.parent_index = Some(*layer);
            if let Some(budget) = &mut d.budget {
                budget.observed = Decimal(*projected);
                budget.limit = Some(Decimal(*limit));
                budget.observed_at_least = *projected == u64::MAX;
                budget.limit_at_least = *limit == u64::MAX;
                budget.object = SubjectKind::StratifiedRoute;
                budget.limit_source = "route".into();
            }
            d
        }
        Error::LayerRefusal {
            layer,
            relation,
            source_span,
            refusal,
            lower_failure,
        } => {
            let mut d = core::budget(refusal, "evaluate_layer");
            d.subject.parent_index = Some(*layer);
            if let Some(relation) = relation {
                d.context
                    .push(Context::new("rir_relation_index", relation.rir_index));
                d.context.push(Context::new("rir_relation", &relation.name));
            }
            if let Some(site) = source_span {
                d.subject.span = Some(span(source, site.start, site.end, NONE)?);
            }
            if let Some(failure) = lower_failure {
                d.cause = Some(Box::new(lowering(source, *failure)?));
            }
            d
        }
        Error::WorkspaceLimit {
            layer,
            requested_bytes,
            limit_bytes,
        } => {
            let mut subject = Subject::new(SubjectKind::Workspace);
            subject.index = Some(*layer);
            let mut d = Diagnostic::new(
                "ERG.REL.WORKSPACE_LIMIT",
                Class::Budget,
                "prepare_layer",
                subject,
            );
            d.budget = Some(Budget {
                bound: "workspace_bytes".into(),
                object: SubjectKind::Workspace,
                observed: Decimal(*requested_bytes),
                limit: Some(Decimal(*limit_bytes)),
                unit: "bytes".into(),
                round: None,
                knob: None,
                limit_source: "provider".into(),
                retry: "none".into(),
                observed_at_least: *requested_bytes == u64::MAX,
                limit_at_least: *limit_bytes == u64::MAX,
            });
            d
        }
        Error::WeightedSeed => Diagnostic::new(
            "ERG.REL.WEIGHTED_SEED",
            Class::Binding,
            "seed",
            Subject::new(SubjectKind::WeightedSeed),
        ),
        Error::ExternalInput {
            relation,
            issue,
            tuple,
            expected,
            actual,
            value,
        } => {
            let mut d = Diagnostic::new(
                "ERG.REL.EXTERNAL_INPUT",
                Class::Source,
                "seed",
                Subject::new(SubjectKind::ExternalInput),
            );
            d.context.push(Context::new("relation", relation));
            let issue = match issue {
                ExternalInputIssue::UnknownRelation => "unknown_relation",
                ExternalInputIssue::DuplicateName => "duplicate_name",
                ExternalInputIssue::NotInput => "not_input",
                ExternalInputIssue::WrongArity => "wrong_arity",
                ExternalInputIssue::ValueOutOfDomain => "value_out_of_domain",
            };
            d.context.push(Context::new("issue", issue));
            if let Some(v) = tuple {
                d.context.push(Context::new("tuple", v));
            }
            if let Some(v) = expected {
                d.context.push(Context::new("expected", v));
            }
            if let Some(v) = actual {
                d.context.push(Context::new("actual", v));
            }
            if let Some(v) = value {
                d.context.push(Context::new("value", v));
            }
            d
        }
        Error::EvidenceInvariant { layer, field } => {
            let mut subject = Subject::new(SubjectKind::LayerEvidence);
            subject.index = Some(*layer);
            let mut d = Diagnostic::new(
                "ERG.REL.EVIDENCE_INVARIANT",
                Class::Binding,
                "verify_evidence",
                subject,
            );
            d.context
                .push(Context::new("field", evidence_field(*field)));
            d.trust = Some(Trust {
                kind: TrustKind::BindingFailure,
                scope: "layer_evidence".into(),
                first_failed_field: Some(evidence_field(*field).into()),
            });
            d
        }
    };
    let mut d = d;
    if d.subject.span.is_none() {
        d.context.push(Context::new(
            "source_sha256",
            ergodis_diagnostic::hex_digest(source),
        ));
    }
    complete(d)
}

fn record_kind(kind: RecordKind) -> &'static str {
    match kind {
        RecordKind::Shape => "shape",
        RecordKind::Complement => "complement",
        RecordKind::Filter => "filter",
        RecordKind::Aggregate => "aggregate",
        RecordKind::Totals => "totals",
    }
}

fn record_field(field: RecordField) -> &'static str {
    match field {
        RecordField::Relation => "relation",
        RecordField::Arity => "arity",
        RecordField::ColumnDomains => "column_domains",
        RecordField::Source => "source",
        RecordField::Dictionary => "dictionary",
        RecordField::Layer => "layer",
        RecordField::Uses => "uses",
        RecordField::ColumnType => "column_type",
        RecordField::DomainShape => "domain_shape",
        RecordField::DomainValues => "domain_values",
        RecordField::Universe => "universe",
        RecordField::Limit => "limit",
        RecordField::Closure => "closure",
        RecordField::FactCount => "fact_count",
        RecordField::ClosureCount => "closure_count",
        RecordField::ClosureInside => "closure_inside",
        RecordField::Digest => "digest",
        RecordField::Operator => "operator",
        RecordField::Column => "column",
        RecordField::GroupColumns => "group_columns",
        RecordField::DictionaryBefore => "dictionary_before",
        RecordField::Interned => "interned",
        RecordField::RelationCount => "relation_count",
        RecordField::DictionaryShape => "dictionary_shape",
        RecordField::DictionaryBase => "dictionary_base",
        RecordField::Layers => "layers",
        RecordField::Reports => "reports",
        RecordField::Domain => "domain",
        RecordField::ValueIds => "value_ids",
        RecordField::Values => "values",
        RecordField::RelationShape => "relation_shape",
        RecordField::RelationNames => "relation_names",
        RecordField::ComplementFacts => "complement_facts",
        RecordField::ComplementBytes => "complement_bytes",
        RecordField::FilterFacts => "filter_facts",
        RecordField::AggregateFacts => "aggregate_facts",
        RecordField::AggregateValue => "aggregate_value",
        RecordField::Literal => "literal",
        RecordField::Materialization => "materialization",
    }
}

fn evidence_field(field: EvidenceField) -> &'static str {
    match field {
        EvidenceField::PreparedSource => "prepared_source",
        EvidenceField::PreparedIdentity => "prepared_identity",
        EvidenceField::RelationMetadata => "relation_metadata",
        EvidenceField::InputDigest => "input_digest",
        EvidenceField::Materialization => "materialization",
        EvidenceField::ExternalSeed => "external_seed",
        EvidenceField::CertificateEncoding => "certificate_encoding",
    }
}

#[cfg(test)]
mod tests;
