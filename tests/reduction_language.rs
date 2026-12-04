use ergodis::admission::{AdmissionError, SearchMode};
use ergodis::reduction_language::{
    execute, execute_json, Document, Execution, LanguageError, Validation,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn corpus() -> Value {
    serde_json::from_str(include_str!("fixtures/admission_semantics.json")).unwrap()
}

fn sample() -> Document {
    serde_json::from_value(corpus()["cases"][0]["document"].clone()).unwrap()
}

/// Replay returned labels, not the implementation's choice of tied witness.
fn replay(document: &Document, labels: &[Vec<u8>]) -> u32 {
    let p = &document.problem;
    assert_eq!(labels.len(), p.blocks.len());
    let mut costs = BTreeMap::new();
    for label in &p.labels {
        costs
            .entry(&label.values)
            .and_modify(|cost: &mut u32| *cost = (*cost).min(label.cost))
            .or_insert(label.cost);
    }
    let mut output = vec![0; p.target.len()];
    let mut cost = 0_u32;
    for (block, label) in p.blocks.iter().zip(labels) {
        cost = cost.checked_add(costs[label]).unwrap();
        for row in 0..p.output_rows as usize {
            for col in 0..p.inner_cols as usize {
                let sum: u32 = (0..p.inner_rows as usize)
                    .map(|k| {
                        u32::from(block[row * p.inner_rows as usize + k])
                            * u32::from(label[k * p.inner_cols as usize + col])
                    })
                    .sum();
                output[row * p.inner_cols as usize + col] ^= (sum % 2) as u8;
            }
        }
    }
    assert_eq!(output, p.target);
    cost
}

#[test]
fn native_document_execution_conforms_to_independent_finite_semantics() {
    for case in corpus()["cases"].as_array().unwrap() {
        let document: Document = serde_json::from_value(case["document"].clone()).unwrap();
        let expected = &case["expected"];
        let encoded = execute_json(&case["document"].to_string()).unwrap();
        let execution: Execution = serde_json::from_str(&encoded).unwrap();
        match execution {
            Execution::Refuted {
                mode,
                choices,
                rejected_block,
                local_labels,
                ..
            } => {
                assert_eq!(document.validation, Validation::Check);
                assert_eq!(mode, document.mode);
                assert_eq!(expected["valid_restriction"], false, "{}", case["name"]);
                replay(&document, &local_labels);
                let canonical: BTreeMap<_, _> = document
                    .problem
                    .labels
                    .iter()
                    .map(|label| (label.values.clone(), ()))
                    .collect();
                let keys: Vec<_> = canonical.keys().collect();
                for (choice, label) in choices.iter().zip(&local_labels) {
                    assert_eq!(keys[*choice as usize], label);
                }
                assert_ne!(
                    local_labels[rejected_block as usize]
                        [document.candidate.parameters.coordinate as usize],
                    document.candidate.parameters.value
                );
            }
            Execution::Solved {
                mode,
                validation,
                coverage,
                receipt,
                answer,
                retained_labels,
                ..
            } => {
                assert_eq!(mode, document.mode);
                assert_eq!(
                    u64::from(retained_labels),
                    expected["retained_labels"].as_u64().unwrap()
                );
                if document.validation == Validation::Check {
                    assert_eq!(expected["valid_restriction"], true);
                    assert_eq!(validation, "Admitted");
                    assert_eq!(coverage, "CompleteFiniteProblem");
                    let receipt = receipt.unwrap();
                    assert_eq!(
                        receipt.feasible_assignments,
                        expected["feasible_count"].as_u64().unwrap()
                    );
                    assert_eq!(expected["restricted_cost"], expected["full_cost"]);
                } else {
                    assert_eq!(validation, "Unchecked");
                    assert_eq!(coverage, "RestrictedOnly");
                    assert!(receipt.is_none());
                }
                if let Some(answer) = answer {
                    assert_eq!(
                        u64::from(answer.cost),
                        expected["restricted_cost"].as_u64().unwrap()
                    );
                    assert_eq!(replay(&document, &answer.local_labels), answer.cost);
                    assert!(answer.local_labels.iter().all(|label| label
                        [document.candidate.parameters.coordinate as usize]
                        == document.candidate.parameters.value));
                } else {
                    assert!(expected["restricted_cost"].is_null());
                }
            }
        }
    }
}

#[test]
fn rejects_ambiguous_or_unbounded_documents_without_authority() {
    let document = sample();
    let mut value = serde_json::to_value(&document).unwrap();
    value["schema"] = json!(2);
    assert!(matches!(
        execute_json(&value.to_string()),
        Err(LanguageError::Schema)
    ));
    value["schema"] = json!(1);
    value["receipt"] = json!({"admitted": true});
    assert!(matches!(
        execute_json(&value.to_string()),
        Err(LanguageError::Json(_))
    ));
    let encoded = serde_json::to_string(&document).unwrap();
    let duplicate = encoded.replacen("\"schema\":1", "\"schema\":1,\"schema\":1", 1);
    assert!(matches!(
        execute_json(&duplicate),
        Err(LanguageError::Json(_))
    ));
    assert!(matches!(
        execute_json(&" ".repeat((1 << 20) + 1)),
        Err(LanguageError::InputLimit)
    ));
    let mut bad = document.clone();
    bad.problem.inner_rows = u32::MAX;
    assert!(matches!(execute(&bad), Err(LanguageError::Domain)));
    bad = document.clone();
    bad.problem.labels[0].values[0] = 2;
    assert!(matches!(execute(&bad), Err(LanguageError::Domain)));
    bad = document.clone();
    bad.problem.blocks[0].pop();
    assert!(matches!(execute(&bad), Err(LanguageError::Domain)));
    bad = document.clone();
    bad.problem.labels[0].cost = u32::MAX;
    assert!(matches!(execute(&bad), Err(LanguageError::CostRange)));
    bad = document.clone();
    bad.budget.max_assignments = 0;
    assert!(matches!(
        execute(&bad),
        Err(LanguageError::Admission(AdmissionError::Budget))
    ));
    bad = document.clone();
    bad.budget.max_cell_updates = 0;
    assert!(matches!(
        execute(&bad),
        Err(LanguageError::Admission(AdmissionError::Budget))
    ));
    bad = document.clone();
    bad.validation = Validation::Skip;
    assert!(matches!(execute(&bad), Err(LanguageError::MissingCheck)));
    bad.mode = SearchMode::Heuristic;
    assert!(matches!(
        execute(&bad),
        Ok(Execution::Solved { receipt: None, .. })
    ));
    bad.candidate.parameters.coordinate = u32::MAX;
    assert!(matches!(
        execute(&bad),
        Err(LanguageError::Admission(AdmissionError::Parameter))
    ));
}

#[test]
fn origin_is_bound_syntax_not_admission_authority() {
    let mut document = sample();
    let first = match execute(&document).unwrap() {
        Execution::Solved {
            receipt: Some(receipt),
            ..
        } => receipt,
        _ => panic!("sample must be admitted"),
    };
    document.candidate.parameter_origin.kind = ergodis::admission::OriginKind::Generated;
    let second = match execute(&document).unwrap() {
        Execution::Solved {
            receipt: Some(receipt),
            ..
        } => receipt,
        _ => panic!("origin change must not change validity"),
    };
    assert_eq!(first.problem, second.problem);
    assert_ne!(first.candidate, second.candidate);
    assert_eq!(first.feasible_assignments, second.feasible_assignments);
}
