use super::*;
use crate::refusal::{RefusalDetail, RefusalRecord};

#[test]
fn verification_request_body_cap_is_exact() {
    assert!(enforce_verification_body_cap(MAX_VERIFY_INPUT_BYTES).is_ok());
    let fault = enforce_verification_body_cap(MAX_VERIFY_INPUT_BYTES + 1).unwrap_err();
    assert_eq!(fault.status, ergodis_modules::CAPACITY);
    assert!(matches!(
        fault.detail,
        RefusalDetail::Protocol {
            reason: "verification_request_body_bytes",
            limit: Some(limit),
            observed: Some(observed),
        } if limit == MAX_VERIFY_INPUT_BYTES as u64 && observed == limit + 1
    ));
}

#[test]
fn output_cap_refusal_does_not_claim_an_exact_size() {
    let fault = Fault::capacity_unknown("ranked_round_blocks_output_bytes", 100);
    assert_eq!(fault.status, ergodis_modules::CAPACITY);
    assert!(matches!(
        fault.detail,
        RefusalDetail::Protocol {
            reason: "ranked_round_blocks_output_bytes",
            limit: Some(100),
            observed: None,
        }
    ));
}

#[test]
fn bounded_json_writer_never_grows_past_its_cap() {
    let mut writer = BoundedJsonWriter::new(64);
    let source = "x".repeat(1024);
    assert!(serde_json::to_writer(&mut writer, &source).is_err());
    assert_eq!(writer.bytes.len(), 64);
    assert!(matches!(writer.failure, Some(WriterFailure::Cap)));
    let fault =
        serialize_json_bounded(&source, 64, "test_output_cap", "test_serialization").unwrap_err();
    assert_eq!(fault.status, ergodis_modules::CAPACITY);
    assert!(matches!(
        fault.detail,
        RefusalDetail::Protocol {
            reason: "test_output_cap",
            limit: Some(64),
            observed: None,
        }
    ));
}

#[test]
fn summary_and_page_maximal_shapes_fit_descriptor_caps() {
    let names = (0..64)
        .map(|index| format!("r{index:0>63}"))
        .collect::<Vec<_>>();
    assert!(names.iter().all(|name| name.len() == 64));
    let relations = names
        .iter()
        .enumerate()
        .map(|(index, name)| RelationSummary {
            index: index as u32,
            name,
            arity: 4,
            input: true,
            tuples: 4096,
        })
        .collect();
    let summary = EvaluationSummary {
        schema: "datalog-result-summary.v1",
        source_id: [u8::MAX; 32],
        rounds: u32::MAX,
        derived: u32::MAX,
        probes: u64::MAX,
        lookups: u64::MAX,
        candidates: u64::MAX,
        relations,
    };
    let summary_bytes = serialize_json_bounded(
        &summary,
        crate::MAX_SUMMARY_OUTPUT_BYTES,
        "result_summary_output_bytes",
        "result_summary_serialization",
    )
    .unwrap();
    assert!(summary_bytes.len() <= crate::MAX_SUMMARY_OUTPUT_BYTES);

    let page = RelationPage {
        schema: "datalog-relation-page.v1",
        relation: u32::MAX,
        arity: 4,
        start: u32::MAX,
        total: u32::MAX,
        tuples: vec![vec![u32::MAX; 4]; MAX_PAGE_ROWS as usize],
    };
    let page_bytes = serialize_json_bounded(
        &page,
        crate::MAX_RELATION_PAGE_OUTPUT_BYTES,
        "relation_page_output_bytes",
        "relation_page_serialization",
    )
    .unwrap();
    assert!(page_bytes.len() <= crate::MAX_RELATION_PAGE_OUTPUT_BYTES);
}

#[test]
fn oversized_verifier_diagnostic_stays_below_refusal_contract() {
    let fault = Fault::checker_rejected(
        "x".repeat(32_768),
        Error::Derivation(ergodis_contract::derivation::Rejection::Coverage),
    );
    let RefusalDetail::Verification {
        detail: Some(detail),
        ..
    } = &fault.detail
    else {
        panic!("expected verifier detail");
    };
    assert_eq!(detail.len(), crate::refusal::MAX_VERIFICATION_DETAIL_BYTES);
    let record = RefusalRecord::new("execute:6".into(), fault);
    let readout = LastRefusalReadout {
        schema: crate::refusal::REFUSAL_SCHEMA,
        refusal: Some(&record),
    };
    let bytes = serialize_json_bounded(
        &readout,
        crate::MAX_REFUSAL_OUTPUT_BYTES,
        "last_refusal_output_bytes",
        "refusal_serialization",
    )
    .unwrap();
    assert!(bytes.len() <= crate::MAX_REFUSAL_OUTPUT_BYTES);
}

#[test]
fn refusals_keep_typed_admission_and_budget_fields() {
    let source = rule_contract::Program {
        schema: "other.v1".into(),
        semiring: "boolean".into(),
        stability: 0,
        domain: 2,
        relations: Vec::new(),
        facts: Vec::new(),
        rules: Vec::new(),
        symmetries: Vec::new(),
    };
    let err = Demand::builder(source)
        .max_rows(DEFAULT_MAX_ROWS)
        .build()
        .unwrap_err();
    let fault = Fault::from_contract(err);
    assert_eq!(fault.status, ergodis_modules::INVALID);
    assert!(matches!(
        fault.detail,
        RefusalDetail::Source { .. } | RefusalDetail::Contract { .. }
    ));
    let diagnostic = fault.diagnostic("prepare").unwrap();
    assert!(matches!(
        diagnostic.code.as_str(),
        "ERG.DATALOG.SOURCE" | "ERG.CORE.SCHEMA" | "ERG.CORE.SOURCE"
    ));
    let bytes = serde_json::to_vec(&fault.detail).unwrap();
    assert!(std::str::from_utf8(&bytes).unwrap().contains("kind"));

    let budget = ergodis_contract::rule_contract::Error::Budget;
    let fault = Fault::from_contract(budget);
    assert_eq!(fault.status, ergodis_modules::CAPACITY);
    assert_eq!(fault.diagnostic("prepare").unwrap().code, "ERG.CORE.BUDGET");
}

#[test]
fn diagnostic_conversion_distinguishes_checker_rejection_from_record_mismatch() {
    let checker = Fault::checker_rejected(
        "Incomplete(4)".into(),
        Error::Derivation(ergodis_contract::derivation::Rejection::Incomplete(4)),
    );
    let checker_diagnostic = checker.diagnostic("execute:6").unwrap();
    assert_eq!(checker_diagnostic.code, "ERG.CHECKER.REJECTED");
    assert_eq!(
        checker_diagnostic.trust.as_ref().unwrap().kind,
        ergodis_diagnostic::TrustKind::CertificateRejected
    );
    assert_eq!(
        checker_diagnostic.cause.as_ref().unwrap().code,
        "ERG.CORE.DERIVATION"
    );

    let record = Fault::from_replay(datalog_record::ReplayError::Record(
        datalog_record::RecordField::Checker,
    ));
    let record_diagnostic = record.diagnostic("execute:8").unwrap();
    assert_eq!(record_diagnostic.code, "ERG.RECORD.MISMATCH");
    assert_eq!(
        record_diagnostic.trust.as_ref().unwrap().kind,
        ergodis_diagnostic::TrustKind::StoredRecordMismatch
    );
}
