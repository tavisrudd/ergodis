use super::{
    evaluate, evaluate_with_evidence, Error, EvaluateOptions, ExternalInputIssue, MaterializedKind,
};
use ergodis_rel_frontend::{Limits, Workspace};

fn lower(source: &[u8]) -> Workspace {
    let mut workspace = Workspace::new(Limits::default()).expect("workspace");
    let mut parsed = workspace.parse(source).expect("parse");
    parsed.admit().expect("admit");
    parsed.lower().expect("lower");
    workspace
}

#[test]
fn external_names_arity_and_duplicates_have_named_errors() {
    let source = b"def output(x) = ext(x)\n";
    let workspace = lower(source);

    let unknown = [("missing".to_owned(), Vec::new())];
    assert!(matches!(
        evaluate(workspace.rir(), source, &unknown, EvaluateOptions::default()),
        Err(Error::ExternalInput {
            issue: ExternalInputIssue::UnknownRelation,
            relation,
            ..
        }) if relation == "missing"
    ));

    let wrong_arity = [("ext".to_owned(), vec![Vec::new()])];
    assert!(matches!(
        evaluate(
            workspace.rir(),
            source,
            &wrong_arity,
            EvaluateOptions::default()
        ),
        Err(Error::ExternalInput {
            issue: ExternalInputIssue::WrongArity,
            expected: Some(1),
            actual: Some(0),
            ..
        })
    ));

    let out_of_domain = workspace.rir().domain();
    let bad_value = [("ext".to_owned(), vec![vec![out_of_domain]])];
    assert!(matches!(
        evaluate(
            workspace.rir(),
            source,
            &bad_value,
            EvaluateOptions::default()
        ),
        Err(Error::ExternalInput {
            issue: ExternalInputIssue::ValueOutOfDomain,
            value: Some(value),
            ..
        }) if value == out_of_domain
    ));

    let derived_relation = [("output".to_owned(), Vec::new())];
    assert!(matches!(
        evaluate(
            workspace.rir(),
            source,
            &derived_relation,
            EvaluateOptions::default()
        ),
        Err(Error::ExternalInput {
            issue: ExternalInputIssue::NotInput,
            ..
        })
    ));

    let duplicate = [
        ("ext".to_owned(), Vec::new()),
        ("ext".to_owned(), Vec::new()),
    ];
    assert!(matches!(
        evaluate(
            workspace.rir(),
            source,
            &duplicate,
            EvaluateOptions::default()
        ),
        Err(Error::ExternalInput {
            issue: ExternalInputIssue::DuplicateName,
            ..
        })
    ));
}

#[test]
fn shared_comparison_maps_each_literal_and_transfers_both_certificates() {
    let source = b"def base = {1; 2}\n\
                       def filtered(x, y, z) = base(x) and base(y) and base(z) and x < y and x < z\n";
    let workspace = lower(source);
    let (result, artifact) =
        evaluate_with_evidence(workspace.rir(), source, &[], EvaluateOptions::default())
            .expect("checked evidence evaluation");

    assert_eq!(result.filters.len(), 1);
    assert_eq!(result.filters[0].uses, 2);
    let layer = &artifact.chain.layers[0];
    assert!(!layer.trace_certificate.is_empty());
    assert!(!layer.ranked_certificate.is_empty());
    assert_eq!(layer.materializations.len(), 2);
    assert!(layer
        .materializations
        .iter()
        .all(|mapping| mapping.kind == MaterializedKind::Comparison));

    let bytes = serde_json::to_vec(&artifact).expect("encode artifact");
    let decoded: super::EvidenceArtifact = serde_json::from_slice(&bytes).expect("decode artifact");
    assert_eq!(decoded.result, artifact.result);
    assert_eq!(decoded.chain, artifact.chain);
}

#[test]
fn shared_aggregate_maps_each_literal_use() {
    let source = b"def base = {(1, 4); (1, 5); (2, 9)}\n\
                       def min1(k, n) = n = min[v: base(k, v)]\n\
                       def min2(k, n) = n = min[v: base(k, v)]\n";
    let workspace = lower(source);
    let (result, artifact) =
        evaluate_with_evidence(workspace.rir(), source, &[], EvaluateOptions::default())
            .expect("checked aggregate evidence evaluation");

    assert_eq!(result.aggregates.len(), 1);
    assert_eq!(result.aggregates[0].uses, 2);
    let aggregate_layer = result.aggregates[0].layer;
    assert!(aggregate_layer > 0);
    let evidence_layer = artifact
        .chain
        .layers
        .iter()
        .find(|layer| layer.layer == aggregate_layer)
        .expect("aggregate's reading layer is captured");
    let materializations = &evidence_layer.materializations;
    assert_eq!(materializations.len(), 2);
    assert!(materializations
        .iter()
        .all(|mapping| mapping.kind == MaterializedKind::Aggregate));
}

#[test]
fn evidence_replay_capacities_do_not_change_the_rir_fingerprint() {
    let source = b"def base = {1}\n";
    let default_workspace = lower(source);
    let mut limits = Limits::default();
    limits.source_bytes += 1;
    let mut larger_workspace = Workspace::new(limits).expect("larger workspace");
    let mut parsed = larger_workspace.parse(source).expect("parse");
    parsed.admit().expect("admit");
    parsed.lower().expect("lower");
    assert_eq!(
        default_workspace.rir().fingerprint(),
        larger_workspace.rir().fingerprint()
    );
    assert_eq!(
        larger_workspace.rir().source_limits().source_bytes,
        limits.source_bytes
    );
}
