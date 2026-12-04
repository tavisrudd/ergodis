use super::*;
use crate::rel_stratified::{CheckerDisagreement, RecordField, RecordKind};
use ergodis_modules::{ABI, OK};

fn invoke(
    instance: &mut Instance,
    operation: u32,
    handle: u64,
    input: &[u8],
    capacity: usize,
) -> Result<Vec<u8>, u32> {
    let mut output = vec![0; capacity];
    let written = instance.call(operation, handle, input, &mut output)?;
    output.truncate(written);
    Ok(output)
}

fn readout(selector: u32, suffix: &[u8]) -> Vec<u8> {
    let mut input = selector.to_le_bytes().to_vec();
    input.extend_from_slice(suffix);
    input
}

fn handle(bytes: Vec<u8>) -> u64 {
    u64::from_le_bytes(bytes.try_into().expect("8-byte handle"))
}

fn u32s(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn assert_result_parity(bounded: &Stratified, direct: &Stratified) {
    assert_eq!(bounded.readout(), direct.readout());
    assert_eq!(bounded.layers(), direct.layers());
    assert_eq!(bounded.complements(), direct.complements());
    assert_eq!(bounded.filters(), direct.filters());
    assert_eq!(bounded.aggregates(), direct.aggregates());
    assert_eq!(bounded.dictionary(), direct.dictionary());
    assert_eq!(bounded.dictionary_base(), direct.dictionary_base());
    assert_eq!(bounded.reports(), direct.reports());
    assert_eq!(bounded.closure(), direct.closure());
    assert_eq!(bounded.filter_facts(), direct.filter_facts());
    assert_eq!(bounded.aggregate_facts(), direct.aggregate_facts());
    assert_eq!(bounded.complement_facts(), direct.complement_facts());
    assert_eq!(bounded.complement_bytes(), direct.complement_bytes());
}

fn direct_default_workspace_summary() -> Vec<u8> {
    const SOURCE: &[u8] = b"def output = {1}\n";
    let mut frontend = FrontendWorkspace::new(FRONTEND_LIMITS).unwrap();
    let mut parsed = frontend.parse(SOURCE).unwrap();
    parsed.admit().unwrap();
    parsed.lower().unwrap();
    let frontend_reserved_bytes = frontend.retained_bytes() as u64;
    let source = SOURCE.to_vec();
    let source_sha256: [u8; 32] = Sha256::digest(&source).into();
    let plan = PreparedPlan {
        source,
        source_sha256,
        rir_fingerprint: frontend.rir().fingerprint(),
        frontend_reserved_bytes,
        frontend,
    };
    let options = EvaluateOptions {
        max_rows: DEFAULT_MAX_ROWS,
        ..EvaluateOptions::default()
    };
    let (bounded, max_layer_workspace_bytes) = rel_stratified::evaluate_with_workspace_limit(
        plan.frontend.rir(),
        &plan.source,
        &[],
        options,
        demand_workspace_budget(&plan),
    )
    .unwrap();
    let direct = rel_stratified::evaluate(plan.frontend.rir(), &plan.source, &[], options).unwrap();
    assert_result_parity(&bounded, &direct);
    let result_sha256 =
        result_identity(&plan.source_sha256, plan.rir_fingerprint, &direct).unwrap();
    let cache = EvaluationCache {
        result: direct,
        result_sha256,
        max_layer_workspace_bytes,
        frontend_reserved_bytes,
    };
    serde_json::to_vec(&make_summary(&plan, &cache).unwrap()).unwrap()
}

const SOURCE: &[u8] = b"def seed = {1}\ndef output(x) = ext(x) and seed(x)\n";
const SEEDED_WORKSPACE: &[u8] = br#"{"version":1,"max_rows":64,"externals":[{"relation":"ext","rows":[[{"kind":1,"text":"1"}]]}]}"#;

struct DirectOracle {
    summary: Vec<u8>,
    relation_page: Vec<u8>,
    value_page: Vec<u8>,
    evidence: Vec<u8>,
    verification: Vec<u8>,
    refusal: Vec<u8>,
    output_relation: u32,
}

fn direct_oracle() -> DirectOracle {
    let source = SOURCE.to_vec();
    let mut frontend = FrontendWorkspace::new(FRONTEND_LIMITS).unwrap();
    let mut parsed = frontend.parse(&source).unwrap();
    parsed.admit().unwrap();
    parsed.lower().unwrap();
    let readout = rel_lowering::readout_of(frontend.rir(), &source);
    let value_id = readout
        .values
        .iter()
        .find(|entry| entry.kind == 1 && entry.text == "1")
        .unwrap()
        .id;
    let external = [("ext".to_owned(), vec![vec![value_id]])];
    let frontend_reserved_bytes = frontend.retained_bytes() as u64;
    let source_sha256: [u8; 32] = Sha256::digest(&source).into();
    let plan = PreparedPlan {
        source,
        source_sha256,
        rir_fingerprint: frontend.rir().fingerprint(),
        frontend_reserved_bytes,
        frontend,
    };
    let budget = demand_workspace_budget(&plan);
    let options = EvaluateOptions {
        max_rows: 64,
        ..EvaluateOptions::default()
    };
    let (result, max_layer_workspace_bytes) = rel_stratified::evaluate_with_workspace_limit(
        plan.frontend.rir(),
        &plan.source,
        &external,
        options,
        budget,
    )
    .unwrap();
    let direct_result =
        rel_stratified::evaluate(plan.frontend.rir(), &plan.source, &external, options).unwrap();
    assert_result_parity(&result, &direct_result);
    let result_sha256 =
        result_identity(&plan.source_sha256, plan.rir_fingerprint, &result).unwrap();
    let cache = EvaluationCache {
        result: result.clone(),
        result_sha256,
        max_layer_workspace_bytes,
        frontend_reserved_bytes,
    };
    let summary = serde_json::to_vec(&make_summary(&plan, &cache).unwrap()).unwrap();

    let output_relation = result
        .readout()
        .relations
        .iter()
        .position(|relation| relation.source == "output")
        .unwrap() as u32;
    let relation = &result.readout().relations[output_relation as usize];
    let width = usize::from(relation.arity).max(1);
    let tuples: Vec<Vec<u32>> = result.closure()[output_relation as usize]
        .chunks_exact(width)
        .map(|row| row[..usize::from(relation.arity)].to_vec())
        .collect();
    let result_sha256_hex = hex_digest(&result_sha256);
    let relation_page = serde_json::to_vec(&RelationPage {
        schema: "rel-relation-page.v1",
        result_sha256: &result_sha256_hex,
        relation: output_relation,
        name: &relation.name,
        source: &relation.source,
        arity: relation.arity,
        auxiliary: relation.auxiliary,
        input: relation.input,
        stratum: relation.stratum,
        columns: &relation.columns,
        offset: 0,
        total_rows: tuples.len() as u32,
        tuples,
    })
    .unwrap();
    let value_page = serde_json::to_vec(&ValuePage {
        schema: "rel-value-page.v1",
        result_sha256: &result_sha256_hex,
        offset: 0,
        total_values: result.readout().values.len() as u32,
        values: result
            .readout()
            .values
            .iter()
            .take(1)
            .map(|value| ValueEntry {
                id: value.id,
                kind: value.kind,
                text: &value.text,
            })
            .collect(),
    })
    .unwrap();
    let (bounded_evidence_result, artifact, _) =
        rel_stratified::evaluate_with_evidence_workspace_limit(
            plan.frontend.rir(),
            &plan.source,
            &external,
            options,
            budget,
        )
        .unwrap();
    assert_result_parity(&result, &bounded_evidence_result);
    let (direct_evidence_result, direct_artifact) = rel_stratified::evaluate_with_evidence(
        plan.frontend.rir(),
        &plan.source,
        &external,
        options,
    )
    .unwrap();
    assert_result_parity(&result, &direct_evidence_result);
    assert_eq!(artifact, direct_artifact);
    let evidence = serde_json::to_vec(&artifact).unwrap();
    let verified =
        rel_evidence_verify::verify_artifact_with_budget(&artifact, MAX_VERIFY_WORKSPACE_BYTES)
            .unwrap();
    let verification = serde_json::to_vec(&VerificationReadout {
        schema: "rel-verification.v1",
        verified: true,
        artifact_sha256: hex_digest(&Sha256::digest(&evidence).into()),
        source_sha256: hex_digest(&Sha256::digest(&plan.source).into()),
        result_sha256: hex_digest(&result_sha256),
        core_contract_identity: hex_digest(&ergodis_contract::implementation_identity()),
        core_checker_identity: hex_digest(&ergodis_verify::implementation_identity()),
        rel_verifier: REL_VERIFIER_LABEL,
        layers: verified.layers,
        source_relations: verified.source_relations as u32,
        complements: verified.complements as u32,
        comparisons: verified.comparisons as u32,
        aggregates: verified.aggregates as u32,
    })
    .unwrap();
    let refusal = Refusal::new(
        EXECUTE,
        Some(RELATION_PAGE),
        CAPACITY,
        "relation-page",
        "page-count",
    )
    .with_bounds(u64::from(MAX_PAGE_ROWS + 1), u64::from(MAX_PAGE_ROWS));
    let refusal = serde_json::to_vec(&RefusalReadout {
        schema: "rel-refusal-readout.v1",
        refusal: Some(&refusal),
    })
    .unwrap();

    let oracle = DirectOracle {
        summary,
        relation_page,
        value_page,
        evidence,
        verification,
        refusal,
        output_relation,
    };
    if std::env::var_os("ERGODIS_PRINT_REL_MODULE_ORACLE").is_some() {
        for (name, bytes) in [
            ("summary", oracle.summary.as_slice()),
            ("relation_page", oracle.relation_page.as_slice()),
            ("value_page", oracle.value_page.as_slice()),
            ("evidence", oracle.evidence.as_slice()),
            ("verification", oracle.verification.as_slice()),
            ("refusal", oracle.refusal.as_slice()),
        ] {
            println!("{name}_hex={}", hex_bytes(bytes));
        }
    }
    oracle
}

struct StratifiedOracle {
    summary: Vec<u8>,
    evidence: Vec<u8>,
    verification: Vec<u8>,
    relation_pages: Vec<(u32, Vec<u8>)>,
    value_page: Vec<u8>,
    layers: u32,
}

const STRATIFIED_SOURCE: &[u8] = include_bytes!("../tests/fixtures/stratified-small.rel");

const RESTRICTED_SOURCE: &[u8] = b"def d = {2; 4}\ndef e = {(1, 2); (3, 4); (2, 1)}\ndef p(x) = exists(y in d: e(x, y) and not e(y, x))\n";

fn stratified_oracle_from(source: &[u8]) -> StratifiedOracle {
    let source = source.to_vec();
    let mut frontend = FrontendWorkspace::new(FRONTEND_LIMITS).unwrap();
    let mut parsed = frontend.parse(&source).unwrap();
    parsed.admit().unwrap();
    parsed.lower().unwrap();
    let frontend_reserved_bytes = frontend.retained_bytes() as u64;
    let source_sha256: [u8; 32] = Sha256::digest(&source).into();
    let plan = PreparedPlan {
        source,
        source_sha256,
        rir_fingerprint: frontend.rir().fingerprint(),
        frontend_reserved_bytes,
        frontend,
    };
    let budget = demand_workspace_budget(&plan);
    let options = EvaluateOptions {
        max_rows: 64,
        ..EvaluateOptions::default()
    };
    let (bounded, max_layer_workspace_bytes) = rel_stratified::evaluate_with_workspace_limit(
        plan.frontend.rir(),
        &plan.source,
        &[],
        options,
        budget,
    )
    .unwrap();
    let direct = rel_stratified::evaluate(plan.frontend.rir(), &plan.source, &[], options).unwrap();
    assert_result_parity(&bounded, &direct);
    assert!(bounded.layers() > 1, "fixture must exercise stratification");
    assert!(
        !bounded.complements().is_empty(),
        "fixture uses `not` and `forall`"
    );

    let result_sha256 =
        result_identity(&plan.source_sha256, plan.rir_fingerprint, &direct).unwrap();
    let cache = EvaluationCache {
        result: direct.clone(),
        result_sha256,
        max_layer_workspace_bytes,
        frontend_reserved_bytes,
    };
    let summary = serde_json::to_vec(&make_summary(&plan, &cache).unwrap()).unwrap();

    let mut relation_pages = Vec::new();
    for (relation_id, relation) in direct.readout().relations.iter().enumerate() {
        if relation.auxiliary {
            continue;
        }
        let width = usize::from(relation.arity).max(1);
        let rows = &direct.closure()[relation_id];
        assert_eq!(rows.len() % width, 0);
        let total_rows = (rows.len() / width) as u32;
        let tuples = rows
            .chunks_exact(width)
            .map(|row| row[..usize::from(relation.arity)].to_vec())
            .collect();
        let result_sha256_hex = hex_digest(&result_sha256);
        let page = RelationPage {
            schema: "rel-relation-page.v1",
            result_sha256: &result_sha256_hex,
            relation: relation_id as u32,
            name: &relation.name,
            source: &relation.source,
            arity: relation.arity,
            auxiliary: relation.auxiliary,
            input: relation.input,
            stratum: relation.stratum,
            columns: &relation.columns,
            offset: 0,
            total_rows,
            tuples,
        };
        relation_pages.push((relation_id as u32, serde_json::to_vec(&page).unwrap()));
    }
    let result_sha256_hex = hex_digest(&result_sha256);
    let value_count = direct.readout().values.len() as u32;
    let value_page = serde_json::to_vec(&ValuePage {
        schema: "rel-value-page.v1",
        result_sha256: &result_sha256_hex,
        offset: 0,
        total_values: value_count,
        values: direct
            .readout()
            .values
            .iter()
            .map(|value| ValueEntry {
                id: value.id,
                kind: value.kind,
                text: &value.text,
            })
            .collect(),
    })
    .unwrap();

    let (bounded_evidence_result, bounded_artifact, _) =
        rel_stratified::evaluate_with_evidence_workspace_limit(
            plan.frontend.rir(),
            &plan.source,
            &[],
            options,
            budget,
        )
        .unwrap();
    assert_result_parity(&direct, &bounded_evidence_result);
    let (direct_evidence_result, artifact) =
        rel_stratified::evaluate_with_evidence(plan.frontend.rir(), &plan.source, &[], options)
            .unwrap();
    assert_result_parity(&direct, &direct_evidence_result);
    assert_eq!(bounded_artifact, artifact);
    let evidence = serde_json::to_vec(&artifact).unwrap();
    let verified =
        rel_evidence_verify::verify_artifact_with_budget(&artifact, MAX_VERIFY_WORKSPACE_BYTES)
            .unwrap();
    let verification = serde_json::to_vec(&VerificationReadout {
        schema: "rel-verification.v1",
        verified: true,
        artifact_sha256: hex_digest(&Sha256::digest(&evidence).into()),
        source_sha256: hex_digest(&Sha256::digest(&plan.source).into()),
        result_sha256: hex_digest(&result_sha256),
        core_contract_identity: hex_digest(&ergodis_contract::implementation_identity()),
        core_checker_identity: hex_digest(&ergodis_verify::implementation_identity()),
        rel_verifier: REL_VERIFIER_LABEL,
        layers: verified.layers,
        source_relations: verified.source_relations as u32,
        complements: verified.complements as u32,
        comparisons: verified.comparisons as u32,
        aggregates: verified.aggregates as u32,
    })
    .unwrap();

    let oracle = StratifiedOracle {
        summary,
        evidence,
        verification,
        relation_pages,
        value_page,
        layers: direct.layers(),
    };
    if std::env::var_os("ERGODIS_PRINT_REL_MODULE_STRATIFIED_ORACLE").is_some() {
        println!("stratified_summary_hex={}", hex_bytes(&oracle.summary));
        println!("stratified_evidence_hex={}", hex_bytes(&oracle.evidence));
        println!(
            "stratified_verification_hex={}",
            hex_bytes(&oracle.verification)
        );
        for (relation, bytes) in &oracle.relation_pages {
            println!("stratified_relation_{relation}_hex={}", hex_bytes(bytes));
        }
        println!(
            "stratified_value_page_hex={}",
            hex_bytes(&oracle.value_page)
        );
    }
    oracle
}

fn hex_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 15) as usize] as char);
    }
    output
}

#[test]
fn bounded_seeded_lifecycle_pages_and_certifies_source_binding() {
    let oracle = direct_oracle();
    let mut instance = Instance::new(0x1216_2026);
    let descriptor = invoke(&mut instance, DESCRIBE, 0, &[], 4096).unwrap();
    let descriptor: serde_json::Value = serde_json::from_slice(&descriptor).unwrap();
    assert_eq!(descriptor["capability"], "private.rel-evaluation");
    assert_eq!(descriptor["schema"], "rel-source.utf8.v1");
    assert_eq!(descriptor["source"]["invalid_utf8"], "InvalidUtf8");

    let plan = handle(invoke(&mut instance, PREPARE, 0, SOURCE, 8).unwrap());
    let workspace = handle(invoke(&mut instance, WORKSPACE, plan, SEEDED_WORKSPACE, 8).unwrap());
    let summary_bytes = invoke(
        &mut instance,
        EXECUTE,
        workspace,
        &readout(EVALUATE, &[]),
        oracle.summary.len(),
    )
    .unwrap();
    let summary: serde_json::Value = serde_json::from_slice(&summary_bytes).unwrap();
    assert_eq!(summary_bytes, oracle.summary);
    assert_eq!(summary["schema"], "rel-evaluation-summary.v1");
    assert_eq!(summary["total_rows"], 3);
    assert!(summary["frontend_reserved_bytes"].as_u64().unwrap() > 0);
    assert!(summary["max_layer_workspace_bytes"].as_u64().unwrap() > 0);
    assert_eq!(
        invoke(
            &mut instance,
            EXECUTE,
            workspace,
            &readout(EVALUATE, &[]),
            65_536
        )
        .unwrap(),
        summary_bytes,
        "ordinary readout uses retained result"
    );

    let output_id = oracle.output_relation;
    let relation_payload = u32s(&[output_id, 0, 1]);
    let relation_input = readout(RELATION_PAGE, &relation_payload);
    let relation_page = invoke(
        &mut instance,
        EXECUTE,
        workspace,
        &relation_input,
        oracle.relation_page.len(),
    )
    .unwrap();
    assert_eq!(relation_page, oracle.relation_page);
    let relation_json: serde_json::Value = serde_json::from_slice(&relation_page).unwrap();
    assert_eq!(relation_json["schema"], "rel-relation-page.v1");
    assert_eq!(relation_json["source"], "output");
    assert_eq!(relation_json["total_rows"], 1);
    assert_eq!(relation_json["tuples"].as_array().unwrap().len(), 1);
    assert_eq!(
        invoke(&mut instance, EXECUTE, workspace, &relation_input, 4096).unwrap(),
        relation_page,
        "paging does not rerun evaluation"
    );
    let relation_metadata = invoke(
        &mut instance,
        EXECUTE,
        workspace,
        &readout(RELATION_PAGE, &u32s(&[output_id, 1, 0])),
        4096,
    )
    .unwrap();
    let relation_metadata: serde_json::Value = serde_json::from_slice(&relation_metadata).unwrap();
    assert_eq!(relation_metadata["total_rows"], 1);
    assert_eq!(relation_metadata["offset"], 1);
    assert_eq!(relation_metadata["tuples"], serde_json::json!([]));

    let value_input = readout(VALUE_PAGE, &u32s(&[0, 1]));
    let value_page = invoke(
        &mut instance,
        EXECUTE,
        workspace,
        &value_input,
        oracle.value_page.len(),
    )
    .unwrap();
    assert_eq!(value_page, oracle.value_page);
    let value_json: serde_json::Value = serde_json::from_slice(&value_page).unwrap();
    assert_eq!(value_json["schema"], "rel-value-page.v1");
    assert_eq!(value_json["values"][0]["kind"], 1);
    assert_eq!(value_json["values"][0]["text"], "1");
    let value_metadata = invoke(
        &mut instance,
        EXECUTE,
        workspace,
        &readout(VALUE_PAGE, &u32s(&[1, 0])),
        4096,
    )
    .unwrap();
    let value_metadata: serde_json::Value = serde_json::from_slice(&value_metadata).unwrap();
    assert_eq!(value_metadata["total_values"], 1);
    assert_eq!(value_metadata["offset"], 1);
    assert_eq!(value_metadata["values"], serde_json::json!([]));

    assert_eq!(
        instance.call(
            EXECUTE,
            workspace,
            &readout(EVALUATE_CERTIFIED, &[]),
            &mut [0; 8]
        ),
        Err(CAPACITY),
        "short certificate output is refused after bounded construction"
    );
    let artifact_bytes = invoke(
        &mut instance,
        EXECUTE,
        workspace,
        &readout(EVALUATE_CERTIFIED, &[]),
        MAX_ARTIFACT_BYTES,
    )
    .unwrap();
    assert_eq!(artifact_bytes, oracle.evidence);
    let artifact = rel_evidence_verify::decode_artifact(&artifact_bytes).unwrap();
    assert_eq!(artifact.chain.source_bytes, SOURCE);
    assert_eq!(artifact.chain.external_seeds.len(), 1);
    assert_eq!(artifact.chain.external_seeds[0].source_name, "ext");
    assert_eq!(artifact.chain.external_seeds[0].rows, 1);

    let verify_input = readout(VERIFY_EVIDENCE, &artifact_bytes);
    let expected_artifact_sha256 = hex_digest(&Sha256::digest(&oracle.evidence).into());
    for verify_handle in [0, workspace] {
        let verified =
            invoke(&mut instance, EXECUTE, verify_handle, &verify_input, 65_536).unwrap();
        assert_eq!(verified, oracle.verification);
        let verified: serde_json::Value = serde_json::from_slice(&verified).unwrap();
        assert_eq!(verified["schema"], "rel-verification.v1");
        assert_eq!(verified["verified"], true);
        assert_eq!(verified["artifact_sha256"], expected_artifact_sha256);
        assert_eq!(verified["source_sha256"], summary["source_sha256"]);
        assert_eq!(verified["result_sha256"], summary["result_sha256"]);
        assert_eq!(
            verified["core_contract_identity"],
            hex_digest(&ergodis_contract::implementation_identity())
        );
        assert_eq!(
            verified["core_checker_identity"],
            hex_digest(&ergodis_verify::implementation_identity())
        );
        assert_eq!(verified["rel_verifier"], REL_VERIFIER_LABEL);
    }
    let mut whitespace_variant = oracle.evidence.clone();
    whitespace_variant.push(b' ');
    let variant_readout = invoke(
        &mut instance,
        EXECUTE,
        0,
        &readout(VERIFY_EVIDENCE, &whitespace_variant),
        65_536,
    )
    .unwrap();
    let variant_readout: serde_json::Value = serde_json::from_slice(&variant_readout).unwrap();
    assert_ne!(variant_readout["artifact_sha256"], expected_artifact_sha256);
    assert_eq!(variant_readout["source_sha256"], summary["source_sha256"]);
    assert_eq!(variant_readout["result_sha256"], summary["result_sha256"]);

    let mut changed_source = rel_evidence_verify::decode_artifact(&oracle.evidence).unwrap();
    changed_source.chain.source_bytes[0] ^= 1;
    let changed_source = serde_json::to_vec(&changed_source).unwrap();
    assert_eq!(
        instance.call(
            EXECUTE,
            0,
            &readout(VERIFY_EVIDENCE, &changed_source),
            &mut [0; 65_536]
        ),
        Err(INVALID),
        "verification rejects an artifact whose claimed source bytes no longer match its evidence"
    );
    let mut changed_seed = artifact;
    changed_seed.chain.external_seeds[0].source_name = "seed".into();
    let changed_bytes = serde_json::to_vec(&changed_seed).unwrap();
    assert_eq!(
        instance.call(
            EXECUTE,
            workspace,
            &readout(VERIFY_EVIDENCE, &changed_bytes),
            &mut [0; 65_536]
        ),
        Err(INVALID),
        "workspace-bound verification rejects a changed external seed set"
    );

    let bad_page = readout(RELATION_PAGE, &u32s(&[output_id, 0, MAX_PAGE_ROWS + 1]));
    assert_eq!(
        instance.call(EXECUTE, workspace, &bad_page, &mut [0; 4096]),
        Err(CAPACITY)
    );
    let refusal_input = readout(LAST_REFUSAL, &[]);
    assert_eq!(
        instance.call(EXECUTE, 0, &refusal_input, &mut [0; 1]),
        Err(CAPACITY),
        "short refusal readout retains the existing refusal"
    );
    let refusal_bytes = invoke(&mut instance, EXECUTE, 0, &refusal_input, 4096).unwrap();
    assert_eq!(refusal_bytes, oracle.refusal);
    let refusal: serde_json::Value = serde_json::from_slice(&refusal_bytes).unwrap();
    assert_eq!(refusal["refusal"]["code"], "page-count");
    let empty_refusal = invoke(&mut instance, EXECUTE, 0, &refusal_input, 4096).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&empty_refusal).unwrap()["refusal"],
        serde_json::Value::Null
    );

    assert_eq!(instance.call(RELEASE, workspace, &[], &mut []), Ok(0));
    assert_eq!(instance.call(RELEASE, plan, &[], &mut []), Ok(0));
    assert_eq!(
        instance.call(EXECUTE, workspace, &readout(EVALUATE, &[]), &mut [0; 4096]),
        Err(STALE)
    );
}

#[test]
fn stratified_fixture_reaches_real_abi_with_exact_typed_pages_and_certificate() {
    check_stratified_abi(STRATIFIED_SOURCE);
}

#[test]
fn restricted_existentials_reach_real_abi_with_exact_pages_and_certificate() {
    check_stratified_abi(RESTRICTED_SOURCE);
}

fn check_stratified_abi(source: &[u8]) {
    let oracle = stratified_oracle_from(source);
    assert!(oracle.layers > 1);

    let mut instance = Instance::new(0x1216_2031);
    let plan = handle(invoke(&mut instance, PREPARE, 0, source, 8).unwrap());
    let workspace = handle(invoke(&mut instance, WORKSPACE, plan, &u32s(&[64]), 8).unwrap());

    let summary = invoke(
        &mut instance,
        EXECUTE,
        workspace,
        &readout(EVALUATE, &[]),
        65_536,
    )
    .unwrap();
    assert_eq!(summary, oracle.summary);
    let summary_json: serde_json::Value = serde_json::from_slice(&summary).unwrap();
    assert!(summary_json["layers"].as_u64().unwrap() > 1);
    assert!(summary_json["complement_facts"].as_u64().unwrap() > 0);
    let bounded_reservations = summary_json["frontend_reserved_bytes"].as_u64().unwrap()
        + summary_json["max_layer_workspace_bytes"].as_u64().unwrap()
        + source.len() as u64;
    assert!(
        bounded_reservations <= 8 * 1024 * 1024,
        "the fixed frontend plus actual Demand layer reservation fits this small-memory case"
    );

    for (relation_id, expected_page) in &oracle.relation_pages {
        let page_json: serde_json::Value = serde_json::from_slice(expected_page).unwrap();
        let row_count = page_json["total_rows"].as_u64().unwrap() as u32;
        assert!(row_count <= MAX_PAGE_ROWS);
        let page_input = readout(RELATION_PAGE, &u32s(&[*relation_id, 0, row_count]));
        let actual = invoke(&mut instance, EXECUTE, workspace, &page_input, 65_536).unwrap();
        assert_eq!(&actual, expected_page, "relation ID {relation_id}");
    }
    let value_count: u32 = serde_json::from_slice::<serde_json::Value>(&oracle.value_page).unwrap()
        ["total_values"]
        .as_u64()
        .unwrap()
        .try_into()
        .unwrap();
    assert!(value_count <= MAX_PAGE_ROWS);
    let value_page = invoke(
        &mut instance,
        EXECUTE,
        workspace,
        &readout(VALUE_PAGE, &u32s(&[0, value_count])),
        65_536,
    )
    .unwrap();
    assert_eq!(value_page, oracle.value_page);

    let evidence = invoke(
        &mut instance,
        EXECUTE,
        workspace,
        &readout(EVALUATE_CERTIFIED, &[]),
        MAX_ARTIFACT_BYTES,
    )
    .unwrap();
    assert_eq!(evidence, oracle.evidence);
    let artifact = rel_evidence_verify::decode_artifact(&evidence).unwrap();
    assert_eq!(artifact.chain.source_bytes, source);
    assert!(artifact.chain.layers.len() > 1);
    let verification_input = readout(VERIFY_EVIDENCE, &evidence);
    let verification = invoke(&mut instance, EXECUTE, 0, &verification_input, 65_536).unwrap();
    assert_eq!(verification, oracle.verification);
    let verification_json: serde_json::Value = serde_json::from_slice(&verification).unwrap();
    assert!(verification_json["layers"].as_u64().unwrap() > 1);
    assert!(verification_json["complements"].as_u64().unwrap() > 0);

    assert_eq!(instance.call(RELEASE, workspace, &[], &mut []), Ok(0));
    assert_eq!(instance.call(RELEASE, plan, &[], &mut []), Ok(0));
}

#[test]
fn default_workspace_reservations_fit_small_memory_case() {
    const SMALL_SOURCE: &[u8] = b"def output = {1}\n";
    let mut instance = Instance::new(0x1216_2034);
    let plan = handle(invoke(&mut instance, PREPARE, 0, SMALL_SOURCE, 8).unwrap());
    let workspace = handle(invoke(&mut instance, WORKSPACE, plan, &[], 8).unwrap());
    let summary_bytes = invoke(
        &mut instance,
        EXECUTE,
        workspace,
        &readout(EVALUATE, &[]),
        65_536,
    )
    .unwrap();
    let direct_summary = direct_default_workspace_summary();
    assert_eq!(summary_bytes, direct_summary);
    if std::env::var_os("ERGODIS_PRINT_REL_MODULE_DEFAULT_ORACLE").is_some() {
        println!("small_default_source_hex={}", hex_bytes(SMALL_SOURCE));
        println!("small_default_workspace_input=empty");
        println!("small_default_summary_hex={}", hex_bytes(&direct_summary));
        let summary_sha256: [u8; 32] = Sha256::digest(&direct_summary).into();
        println!(
            "small_default_summary_sha256={}",
            hex_digest(&summary_sha256)
        );
    }
    let summary: serde_json::Value = serde_json::from_slice(&summary_bytes).unwrap();
    assert_eq!(summary["total_rows"], 1);
    assert_eq!(summary["relation_rows"], serde_json::json!([1]));
    let reservations = summary["frontend_reserved_bytes"].as_u64().unwrap()
        + summary["max_layer_workspace_bytes"].as_u64().unwrap()
        + SMALL_SOURCE.len() as u64;
    assert!(
        reservations <= 8 * 1024 * 1024,
        "default row limit, fixed frontend pools, source and actual Demand reservation fit this small-memory case"
    );
}

#[test]
fn workspace_rejects_untyped_or_non_input_seed_rows() {
    let mut instance = Instance::new(0x1216_2027);
    let plan = handle(invoke(&mut instance, PREPARE, 0, SOURCE, 8).unwrap());
    let bad = br#"{"version":1,"max_rows":64,"externals":[{"relation":"output","rows":[]}]}"#;
    assert_eq!(
        instance.call(WORKSPACE, plan, bad, &mut [0; 8]),
        Err(INVALID)
    );
    let refusal = invoke(&mut instance, EXECUTE, 0, &readout(LAST_REFUSAL, &[]), 4096).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&refusal).unwrap()["refusal"]["code"],
        "external-relation-not-input"
    );

    let unknown_value = br#"{"version":1,"max_rows":64,"externals":[{"relation":"ext","rows":[[{"kind":1,"text":"99"}]]}]}"#;
    assert_eq!(
        instance.call(WORKSPACE, plan, unknown_value, &mut [0; 8]),
        Err(INVALID)
    );
}

#[test]
fn hidden_arithmetic_inputs_reject_external_seeds_and_seed_records() {
    let source = b"def output(z) = z = 1 + 2\n";
    let mut frontend = FrontendWorkspace::new(FRONTEND_LIMITS).unwrap();
    let mut parsed = frontend.parse(source).unwrap();
    parsed.admit().unwrap();
    parsed.lower_boolean().unwrap();
    let source_readout = rel_lowering::readout_of(frontend.rir(), source);
    let hidden = source_readout
        .relations
        .iter()
        .find(|r| r.input && r.auxiliary)
        .unwrap();
    let external = vec![(hidden.source.clone(), Vec::new())];
    assert!(matches!(
        rel_stratified::external_seed_inventory(frontend.rir(), source, &external),
        Err(rel_stratified::Error::ExternalInput {
            issue: rel_stratified::ExternalInputIssue::NotInput,
            ..
        })
    ));
    assert!(matches!(
        rel_stratified::evaluate_with_evidence(
            frontend.rir(),
            source,
            &external,
            EvaluateOptions::default()
        ),
        Err(rel_stratified::Error::ExternalInput {
            issue: rel_stratified::ExternalInputIssue::NotInput,
            ..
        })
    ));
    let (_, mut artifact) = rel_stratified::evaluate_with_evidence(
        frontend.rir(),
        source,
        &[],
        EvaluateOptions::default(),
    )
    .unwrap();
    rel_evidence_verify::verify_artifact(&artifact).unwrap();
    artifact
        .chain
        .external_seeds
        .push(rel_stratified::ExternalSeed {
            source_name: hidden.source.clone(),
            prepared_relation: String::new(),
            arity: hidden.arity,
            rows: 0,
            digest: [0; 32],
        });
    let error = rel_evidence_verify::verify_artifact(&artifact)
        .unwrap_err()
        .to_string();
    assert!(error.contains("not a free input relation"), "{error}");

    let mut instance = Instance::new(0x1216_2028);
    let plan = handle(invoke(&mut instance, PREPARE, 0, source, 8).unwrap());
    let request = serde_json::to_vec(&serde_json::json!({
        "version": 1, "max_rows": 64,
        "externals": [{"relation": hidden.source, "rows": []}],
    }))
    .unwrap();
    assert_eq!(
        instance.call(WORKSPACE, plan, &request, &mut [0; 8]),
        Err(INVALID)
    );
    let refusal = invoke(&mut instance, EXECUTE, 0, &readout(LAST_REFUSAL, &[]), 4096).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&refusal).unwrap()["refusal"]["code"],
        "external-relation-not-input"
    );
}

#[test]
fn external_seed_inventory_matches_certificate_with_duplicate_and_source_rows() {
    let source = b"def domain = {1; 2}\ndef ext = {1}\ndef output(x) = ext(x)\n";
    let mut frontend = FrontendWorkspace::new(FRONTEND_LIMITS).unwrap();
    let mut parsed = frontend.parse(source).unwrap();
    parsed.admit().unwrap();
    parsed.lower().unwrap();
    let readout = rel_lowering::readout_of(frontend.rir(), source);
    let id = |text: &str| {
        readout
            .values
            .iter()
            .find(|value| value.kind == 1 && value.text == text)
            .unwrap()
            .id
    };
    let external = vec![(
        "ext".to_owned(),
        vec![vec![id("1")], vec![id("2")], vec![id("2")]],
    )];

    let inventory =
        rel_stratified::external_seed_inventory(frontend.rir(), source, &external).unwrap();
    let (_, artifact) = rel_stratified::evaluate_with_evidence(
        frontend.rir(),
        source,
        &external,
        EvaluateOptions::default(),
    )
    .unwrap();
    assert_eq!(inventory, artifact.chain.external_seeds);
    assert_eq!(inventory.len(), 1);
    assert_eq!(inventory[0].source_name, "ext");
    assert_eq!(
        inventory[0].rows, 2,
        "source fact 1 and repeated external 2 canonicalize as a set"
    );
}

#[test]
fn ambiguous_seed_names_and_unicode_refusal_details_are_safe() {
    let mut frontend = FrontendWorkspace::new(FRONTEND_LIMITS).unwrap();
    let mut parsed = frontend.parse(SOURCE).unwrap();
    parsed.admit().unwrap();
    parsed.lower().unwrap();
    let mut source_readout = rel_lowering::readout_of(frontend.rir(), SOURCE);
    let relation = source_readout
        .relations
        .iter()
        .find(|relation| relation.source == "seed")
        .unwrap()
        .clone();
    source_readout.relations.push(relation);
    assert_eq!(
        unique_source_relation(&source_readout, "seed"),
        Err(SourceRelationIssue::Ambiguous),
        "a duplicate flattened source label must never silently pick the first lowered ID"
    );

    let mut instance = Instance::new(0x1216_2032);
    let plan = handle(invoke(&mut instance, PREPARE, 0, SOURCE, 8).unwrap());
    let long_name = format!("{}é", "a".repeat(255));
    assert_eq!(long_name.len(), 257);
    let request = serde_json::json!({
        "version": 1,
        "max_rows": 64,
        "externals": [{"relation": long_name, "rows": []}]
    })
    .to_string();
    assert_eq!(
        instance.call(WORKSPACE, plan, request.as_bytes(), &mut [0; 8]),
        Err(INVALID)
    );
    let refusal = invoke(&mut instance, EXECUTE, 0, &readout(LAST_REFUSAL, &[]), 4096).unwrap();
    let refusal: serde_json::Value = serde_json::from_slice(&refusal).unwrap();
    let detail = refusal["refusal"]["detail"].as_str().unwrap();
    assert_eq!(detail.len(), 255);
    assert_eq!(detail, "a".repeat(255));
    assert_eq!(refusal["refusal"]["code"], "unknown-external-relation");
}

#[test]
fn layer_budget_refusal_keeps_unknown_limit_without_inventing_a_source_span() {
    let budget = BudgetRefusal {
        bound: BudgetBound::Reservation,
        object: BudgetObject::Relation { index: 3 },
        observed: 8192,
        limit: None,
        unit: BudgetUnit::Bytes,
        round: Some(2),
        knob: None,
    };
    let refusal = evaluation_refusal(
        EVALUATE,
        rel_stratified::Error::LayerRefusal {
            layer: 7,
            relation: Some(rel_stratified::LayerRelation {
                rir_index: 4,
                name: "mapped".into(),
            }),
            source_span: None,
            refusal: budget,
            lower_failure: None,
        },
        b"x",
    );
    let value = serde_json::to_value(refusal).unwrap();
    assert_eq!(value["layer"], 7);
    assert!(value.get("start").is_none());
    assert!(value.get("end").is_none());
    assert_eq!(value["found"], 8192);
    assert!(value.get("limit").is_none());
    assert_eq!(value["relation"]["rir_index"], 4);
    assert_eq!(value["relation"]["name"], "mapped");
    assert_eq!(value["budget"]["bound"], "reservation");
    assert_eq!(value["budget"]["object"]["kind"], "relation");
    assert_eq!(value["budget"]["object"]["index"], 3);
    assert_eq!(value["budget"]["observed"], 8192);
    assert!(value["budget"]["limit"].is_null());
    assert_eq!(value["budget"]["unit"], "bytes");
    assert_eq!(value["budget"]["round"], 2);
    assert!(value["budget"]["knob"].is_null());

    let with_span = evaluation_refusal(
        EVALUATE,
        rel_stratified::Error::LayerRefusal {
            layer: 9,
            relation: None,
            source_span: Some(ergodis_rel_frontend::lower::Span { start: 41, end: 45 }),
            refusal: BudgetRefusal {
                bound: BudgetBound::MaxRows,
                object: BudgetObject::Evaluation,
                observed: 11,
                limit: Some(10),
                unit: BudgetUnit::Rows,
                round: None,
                knob: Some(BudgetKnob::MaxRows),
            },
            lower_failure: None,
        },
        b"x",
    );
    let value = serde_json::to_value(with_span).unwrap();
    assert_eq!(value["layer"], 9);
    assert_eq!(value["start"], 41);
    assert_eq!(value["end"], 45);
    assert_eq!(value["budget"]["limit"], 10);
    assert_eq!(value["budget"]["knob"], "max_rows");

    let long_name = format!("{}é", "a".repeat(255));
    let mut instance = Instance::new(0x1219_0001);
    instance.last_refusal = Some(evaluation_refusal(
        EVALUATE,
        rel_stratified::Error::LayerRefusal {
            layer: 10,
            relation: Some(rel_stratified::LayerRelation {
                rir_index: 5,
                name: long_name,
            }),
            source_span: None,
            refusal: budget,
            lower_failure: None,
        },
        b"x",
    ));
    let bytes = invoke(&mut instance, EXECUTE, 0, &readout(LAST_REFUSAL, &[]), 4096).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["refusal"]["relation"]["name"], "a".repeat(255));
    assert_eq!(value["refusal"]["relation"]["name_truncated"], true);
}

#[test]
fn invalid_utf8_is_frontend_refusal_and_abi_empty_buffers_are_null_safe() {
    let mut instance = Instance::new(0x1216_2028);
    assert_eq!(
        instance.call(PREPARE, 0, &[0xff], &mut [0; 8]),
        Err(INVALID)
    );
    let refusal = invoke(&mut instance, EXECUTE, 0, &readout(LAST_REFUSAL, &[]), 4096).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&refusal).unwrap()["refusal"]["code"],
        "InvalidUtf8"
    );

    // SAFETY: this test passes a live context and null pointers only for zero-length buffers.
    unsafe {
        let context = ergodis_create(0x1216_2029);
        assert!(!context.is_null());
        let mut written = 7;
        let status = ergodis_invoke(
            context,
            RELEASE,
            0,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            &mut written,
        );
        assert_eq!(status, STALE);
        assert_eq!(written, 0);
        ergodis_destroy(context);
    }
    assert!(ergodis_alloc((MAX_OUTPUT_BYTES + 1) as u32).is_null());
    // SAFETY: null is explicitly accepted by ergodis_free.
    unsafe { ergodis_free(std::ptr::null_mut(), 0) };
    let buffer = ergodis_alloc(0);
    assert!(!buffer.is_null());
    // SAFETY: the exact buffer and length from ergodis_alloc are returned.
    unsafe { ergodis_free(buffer, 0) };
}

#[test]
fn abi_written_out_parameter_accepts_unaligned_storage_and_stays_zero_on_refusal() {
    // SAFETY: the context is live and all supplied buffers are valid, disjoint
    // allocations; the written storage is intentionally offset by one byte.
    unsafe {
        let context = ergodis_create(0x1216_2034);
        assert!(!context.is_null());

        let mut refusal_storage = [0xa5u8; 6];
        let refusal_written = refusal_storage.as_mut_ptr().add(1).cast::<u32>();
        let refusal_status = ergodis_invoke(
            context,
            RELEASE,
            0,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            refusal_written,
        );
        assert_eq!(refusal_status, STALE);
        assert_eq!(refusal_storage, [0xa5, 0, 0, 0, 0, 0xa5]);

        let mut output = [0; 4096];
        let mut success_storage = [0xa5u8; 5];
        let success_written = success_storage.as_mut_ptr().add(1).cast::<u32>();
        let success_status = ergodis_invoke(
            context,
            DESCRIBE,
            0,
            std::ptr::null(),
            0,
            output.as_mut_ptr(),
            output.len() as u32,
            success_written,
        );
        assert_eq!(success_status, OK);
        let written = std::ptr::read_unaligned(success_written);
        let output_end = output.iter().rposition(|byte| *byte != 0).unwrap() + 1;
        assert_eq!(written as usize, output_end);
        serde_json::from_slice::<serde_json::Value>(&output[..written as usize]).unwrap();
        assert_eq!(success_storage[0], 0xa5);
        assert_eq!(&success_storage[1..5], &written.to_ne_bytes());

        ergodis_destroy(context);
    }
}

#[test]
fn descriptor_and_execute_distinguish_unsupported_from_malformed_selectors() {
    let mut instance = Instance::new(0x1216_2033);
    let descriptor_bytes = invoke(&mut instance, DESCRIBE, 0, &[], 4096).unwrap();
    let descriptor: serde_json::Value = serde_json::from_slice(&descriptor_bytes).unwrap();
    assert_eq!(
        descriptor["status_policy"]["unknown_selector_status"],
        UNSUPPORTED
    );
    assert_eq!(
        descriptor["status_policy"]["malformed_known_selector_status"],
        INVALID
    );
    assert_eq!(
        descriptor["status_policy"]["statuses"]["unsupported"],
        UNSUPPORTED
    );
    assert_eq!(descriptor["status_policy"]["statuses"]["invalid"], INVALID);
    let readouts = descriptor["execution_contract"]["readouts"]
        .as_array()
        .unwrap();
    assert_eq!(readouts[3]["id"], LAST_REFUSAL);
    assert_eq!(readouts[3]["name"], "last-refusal");
    assert_eq!(readouts[6]["id"], LAST_DIAGNOSTIC);
    assert_eq!(readouts[6]["name"], "last-diagnostic");
    assert_eq!(readouts[6]["input_format"], "empty.v1");
    assert_eq!(readouts[6]["output_format"], "ergodis-diagnostic.v1");
    assert_eq!(
        readouts[6]["output_max_bytes"],
        DIAGNOSTIC_READOUT_MAX_BYTES
    );
    assert_eq!(readouts[6]["effect"], "readout");
    assert_eq!(
        descriptor["limits"]["execute_input_bytes"].as_u64(),
        Some(MAX_INPUT_BYTES as u64)
    );
    let manifest = ergodis_modules::native::Manifest {
        abi: ABI,
        capability: "private.rel-evaluation".into(),
        schema: "rel-source.utf8.v1".into(),
        target: format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
        artifact: "libergodis_rel_module.so".into(),
        sha256: "0".repeat(64),
        imports: Vec::new(),
    };
    ergodis_modules::native::inspect_descriptor(&descriptor_bytes, &manifest)
        .expect("descriptor follows the public native host's strict execution contract schema");

    assert_eq!(
        instance.call(EXECUTE, 0, &readout(99, &[]), &mut [0; 4096]),
        Err(UNSUPPORTED)
    );
    let unknown_refusal =
        invoke(&mut instance, EXECUTE, 0, &readout(LAST_REFUSAL, &[]), 4096).unwrap();
    let unknown_refusal: serde_json::Value = serde_json::from_slice(&unknown_refusal).unwrap();
    assert_eq!(unknown_refusal["refusal"]["status"], UNSUPPORTED);
    assert_eq!(unknown_refusal["refusal"]["code"], "unsupported-selector");
    assert_eq!(
        instance.call(EXECUTE, 0, &readout(EVALUATE, &[0]), &mut [0; 4096]),
        Err(INVALID)
    );
}

#[test]
fn diagnostic_readout_is_one_shot_and_preserves_exact_non_ascii_source_bytes() {
    let source =
        "def words = {\"é\"}\ndef seed(x) = {1}\ndef output(x, y) = seed(x, y)\n".as_bytes();
    let mut instance = Instance::new(0x1221_0001);
    assert_eq!(
        instance.call(
            EXECUTE,
            0,
            &readout(LAST_DIAGNOSTIC, &[]),
            &mut [0; DIAGNOSTIC_READOUT_MAX_BYTES]
        ),
        Err(STALE),
        "an empty diagnostic slot is unavailable"
    );
    assert_eq!(instance.call(PREPARE, 0, source, &mut [0; 8]), Err(INVALID));

    let legacy_refusal = invoke(
        &mut instance,
        EXECUTE,
        0,
        &readout(LAST_REFUSAL, &[]),
        MAX_REFUSAL_BYTES,
    )
    .unwrap();
    let legacy_refusal: serde_json::Value = serde_json::from_slice(&legacy_refusal).unwrap();
    assert_eq!(legacy_refusal["refusal"]["code"], "ArityMismatch");

    assert_eq!(
        instance.call(EXECUTE, 0, &readout(LAST_DIAGNOSTIC, &[]), &mut [0; 1]),
        Err(CAPACITY),
        "an undersized diagnostic readout does not consume it"
    );
    let bytes = invoke(
        &mut instance,
        EXECUTE,
        0,
        &readout(LAST_DIAGNOSTIC, &[]),
        DIAGNOSTIC_READOUT_MAX_BYTES,
    )
    .unwrap();
    let diagnostic = Diagnostic::decode(&bytes).unwrap();
    assert_eq!(diagnostic.code, "REL0402");
    assert_eq!(diagnostic.class, ergodis_diagnostic::Class::Source);
    assert_eq!(diagnostic.operation, "admit");
    let start = source
        .windows(b"seed".len())
        .rposition(|window| window == b"seed")
        .unwrap();
    let span = diagnostic.subject.span.unwrap();
    assert_eq!(span.start, start as u32);
    assert_eq!(span.end, (start + b"seed".len()) as u32);
    let source_digest: [u8; 32] = Sha256::digest(source).into();
    assert_eq!(span.source_sha256, hex_digest(&source_digest));
    assert_eq!(
        instance.call(
            EXECUTE,
            0,
            &readout(LAST_DIAGNOSTIC, &[]),
            &mut [0; DIAGNOSTIC_READOUT_MAX_BYTES]
        ),
        Err(STALE),
        "a successful diagnostic read consumes it once"
    );

    assert_eq!(instance.call(PREPARE, 0, source, &mut [0; 8]), Err(INVALID));
    assert_eq!(
        instance.call(DESCRIBE, 0, &[], &mut [0; 4096]),
        Ok(DESCRIPTION.len()),
        "a successful ordinary call clears the previous diagnostic"
    );
    assert_eq!(
        instance.call(
            EXECUTE,
            0,
            &readout(LAST_DIAGNOSTIC, &[]),
            &mut [0; DIAGNOSTIC_READOUT_MAX_BYTES]
        ),
        Err(STALE)
    );
}

#[test]
fn typed_evaluation_budget_refusal_emits_a_diagnostic() {
    let source = b"def domain = {1; 2}\ndef output(x) = ext(x)\n";
    let mut instance = Instance::new(0x1221_0002);
    let plan = handle(invoke(&mut instance, PREPARE, 0, source, 8).unwrap());
    let workspace_request = br#"{"version":1,"max_rows":1,"externals":[{"relation":"ext","rows":[[{"kind":1,"text":"1"}],[{"kind":1,"text":"2"}]]}]}"#;
    let workspace = handle(invoke(&mut instance, WORKSPACE, plan, workspace_request, 8).unwrap());
    assert_eq!(
        instance.call(EXECUTE, workspace, &readout(EVALUATE, &[]), &mut [0; 4096]),
        Err(CAPACITY)
    );
    let bytes = invoke(
        &mut instance,
        EXECUTE,
        0,
        &readout(LAST_DIAGNOSTIC, &[]),
        DIAGNOSTIC_READOUT_MAX_BYTES,
    )
    .unwrap();
    let diagnostic = Diagnostic::decode(&bytes).unwrap();
    assert_eq!(diagnostic.code, "ERG.DATALOG.BUDGET");
    assert_eq!(diagnostic.class, ergodis_diagnostic::Class::Budget);
    assert_eq!(diagnostic.operation, "evaluate_layer");
    assert!(diagnostic.budget.is_some());
}

#[test]
fn typed_checker_and_record_failures_keep_distinct_diagnostics() {
    let checker = evaluation_refusal(
        EVALUATE,
        rel_stratified::Error::CheckersDisagree(CheckerDisagreement {
            layer: 2,
            relation_index: 3,
            relation: "output".into(),
            row: 4,
            evaluated: Some(vec![1]),
            checked: None,
        }),
        b"x",
    )
    .diagnostic
    .unwrap();
    let record = evaluation_refusal(
        EVALUATE,
        rel_stratified::Error::RecordMismatch {
            kind: RecordKind::Complement,
            index: 5,
            field: RecordField::Digest,
        },
        b"x",
    )
    .diagnostic
    .unwrap();
    assert_eq!(checker.code, "ERG.CHECKER.DISAGREEMENT");
    assert_eq!(
        checker.trust.unwrap().kind,
        ergodis_diagnostic::TrustKind::CheckerDisagreement
    );
    assert_eq!(record.code, "ERG.RECORD.MISMATCH");
    assert_eq!(
        record.trust.unwrap().kind,
        ergodis_diagnostic::TrustKind::StoredRecordMismatch
    );
}

#[test]
fn oversized_diagnostic_candidate_is_unavailable() {
    let mut diagnostic = Diagnostic::new(
        "ERG.REL.EXTERNAL_INPUT",
        ergodis_diagnostic::Class::Source,
        "seed",
        ergodis_diagnostic::Subject::new(ergodis_diagnostic::SubjectKind::ExternalInput),
    );
    for index in 0..ergodis_diagnostic::MAX_CONTEXT {
        let name = format!("field_{index}");
        diagnostic
            .context
            .push(ergodis_diagnostic::Context::new(&name, "x".repeat(256)));
    }
    assert!(diagnostic.encode().is_err());
    let refusal = Refusal::new(EXECUTE, Some(EVALUATE), INVALID, "test", "test")
        .with_diagnostic(Some(diagnostic));
    assert!(refusal.diagnostic.is_none());
    let mut instance = Instance::new(0x1221_0003);
    instance.last_diagnostic = refusal.diagnostic;
    assert_eq!(
        instance.call(
            EXECUTE,
            0,
            &readout(LAST_DIAGNOSTIC, &[]),
            &mut [0; DIAGNOSTIC_READOUT_MAX_BYTES]
        ),
        Err(STALE)
    );
}

#[test]
fn full_artifact_payload_fits_selector_prefixed_input_cap() {
    let mut instance = Instance::new(0x1216_2030);
    let mut at_limit = vec![0; MAX_INPUT_BYTES];
    at_limit[..4].copy_from_slice(&VERIFY_EVIDENCE.to_le_bytes());
    assert_eq!(
        instance.call(EXECUTE, 0, &at_limit, &mut [0; 65_536]),
        Err(INVALID),
        "a 16 MiB artifact payload reaches the decoder instead of the outer I/O cap"
    );
    drop(at_limit);
    let beyond_limit = vec![0; MAX_INPUT_BYTES + 1];
    assert_eq!(
        instance.call(EXECUTE, 0, &beyond_limit, &mut []),
        Err(CAPACITY),
        "only artifact bytes plus the 4-byte selector fit the input cap"
    );
}

#[test]
fn prepare_and_workspace_limits_refuse_without_losing_live_state() {
    let mut instance = Instance::new(0x1216_2035);
    let oversized_source = vec![b'x'; MAX_SOURCE_BYTES + 1];
    assert_eq!(
        instance.call(PREPARE, 0, &oversized_source, &mut [0; 8]),
        Err(CAPACITY)
    );
    let refusal = invoke(&mut instance, EXECUTE, 0, &readout(LAST_REFUSAL, &[]), 4096).unwrap();
    let refusal: serde_json::Value = serde_json::from_slice(&refusal).unwrap();
    assert_eq!(refusal["refusal"]["operation"], PREPARE);
    assert_eq!(refusal["refusal"]["code"], "SourceLimit");
    assert_eq!(refusal["refusal"]["found"], (MAX_SOURCE_BYTES + 1) as u64);
    assert_eq!(refusal["refusal"]["limit"], MAX_SOURCE_BYTES as u64);

    let plan = handle(invoke(&mut instance, PREPARE, 0, SOURCE, 8).unwrap());
    assert_eq!(
        instance.call(WORKSPACE, plan, &u32s(&[MAX_ROWS + 1]), &mut [0; 8]),
        Err(CAPACITY)
    );
    let refusal = invoke(&mut instance, EXECUTE, 0, &readout(LAST_REFUSAL, &[]), 4096).unwrap();
    let refusal: serde_json::Value = serde_json::from_slice(&refusal).unwrap();
    assert_eq!(refusal["refusal"]["operation"], WORKSPACE);
    assert_eq!(refusal["refusal"]["code"], "row-limit");
    assert_eq!(refusal["refusal"]["found"], u64::from(MAX_ROWS + 1));
    assert_eq!(refusal["refusal"]["limit"], u64::from(MAX_ROWS));

    let workspace = handle(invoke(&mut instance, WORKSPACE, plan, &u32s(&[64]), 8).unwrap());
    assert_eq!(instance.call(RELEASE, workspace, &[], &mut []), Ok(0));
    assert_eq!(instance.call(RELEASE, plan, &[], &mut []), Ok(0));
}

#[test]
fn compound_negations_reach_real_abi_with_exact_pages_and_certificate() {
    check_stratified_abi(include_bytes!("../tests/fixtures/formula-negation.rel"));
}

#[test]
fn qualified_restrictions_reach_real_abi_with_exact_pages_and_certificate() {
    check_stratified_abi(include_bytes!(
        "../tests/fixtures/qualified-restrictions.rel"
    ));
}

fn finite_domain_provider_records(panel: &serde_json::Value) -> Vec<serde_json::Value> {
    let mut records = Vec::new();
    for case in panel["cases"].as_array().unwrap() {
        let source = case["source_utf8"].as_str().unwrap();
        if case.get("expected_refusal").is_some() {
            let mut instance = Instance::new(0x2080);
            let mut handles = None;
            if case["expected_stage"] == "evaluate" {
                let plan = handle(invoke(&mut instance, PREPARE, 0, source.as_bytes(), 8).unwrap());
                let workspace =
                    handle(invoke(&mut instance, WORKSPACE, plan, &u32s(&[64]), 8).unwrap());
                assert_eq!(
                    instance.call(
                        EXECUTE,
                        workspace,
                        &readout(EVALUATE, &[]),
                        &mut [0; 65_536]
                    ),
                    Err(INVALID),
                    "{}",
                    case["name"]
                );
                handles = Some((plan, workspace));
            } else {
                assert_eq!(
                    instance.call(PREPARE, 0, source.as_bytes(), &mut [0; 8]),
                    Err(INVALID),
                    "{}",
                    case["name"]
                );
            }
            let diagnostic = invoke(
                &mut instance,
                EXECUTE,
                0,
                &readout(LAST_DIAGNOSTIC, &[]),
                DIAGNOSTIC_READOUT_MAX_BYTES,
            )
            .unwrap();
            assert_eq!(
                Diagnostic::decode(&diagnostic).unwrap().code,
                case["expected_refusal"].as_str().unwrap()
            );
            if let Some((plan, workspace)) = handles {
                assert_eq!(instance.call(RELEASE, workspace, &[], &mut []), Ok(0));
                assert_eq!(instance.call(RELEASE, plan, &[], &mut []), Ok(0));
            }
            records.push(serde_json::json!({"name":case["name"],"source":source,"diagnostic_hex":hex_bytes(&diagnostic)}));
            continue;
        }
        let mut frontend = FrontendWorkspace::new(FRONTEND_LIMITS).unwrap();
        let mut parsed = frontend.parse(source.as_bytes()).unwrap();
        parsed.admit().unwrap();
        parsed.lower_boolean().unwrap();
        let direct = rel_stratified::evaluate(
            frontend.rir(),
            source.as_bytes(),
            &[],
            EvaluateOptions {
                max_rows: 64,
                ..EvaluateOptions::default()
            },
        )
        .unwrap();
        let relation_id = direct
            .readout()
            .relations
            .iter()
            .position(|r| r.source == case["relation"].as_str().unwrap())
            .unwrap();
        assert!(!direct.readout().relations[relation_id].auxiliary);
        let mut instance = Instance::new(0x2080);
        let plan = handle(invoke(&mut instance, PREPARE, 0, source.as_bytes(), 8).unwrap());
        let workspace = handle(invoke(&mut instance, WORKSPACE, plan, &u32s(&[64]), 8).unwrap());
        let summary = invoke(
            &mut instance,
            EXECUTE,
            workspace,
            &readout(EVALUATE, &[]),
            65_536,
        )
        .unwrap();
        let page = invoke(
            &mut instance,
            EXECUTE,
            workspace,
            &readout(
                RELATION_PAGE,
                &u32s(&[
                    relation_id as u32,
                    0,
                    case["expected_tuples"].as_array().unwrap().len() as u32,
                ]),
            ),
            65_536,
        )
        .unwrap();
        let values = invoke(
            &mut instance,
            EXECUTE,
            workspace,
            &readout(
                VALUE_PAGE,
                &u32s(&[0, direct.readout().values.len() as u32]),
            ),
            65_536,
        )
        .unwrap();
        let decoded_page: serde_json::Value = serde_json::from_slice(&page).unwrap();
        let decoded_values: serde_json::Value = serde_json::from_slice(&values).unwrap();
        let text_by_id: std::collections::BTreeMap<_, _> = decoded_values["values"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| {
                (
                    value["id"].as_u64().unwrap(),
                    value["text"].as_str().unwrap(),
                )
            })
            .collect();
        let actual: std::collections::BTreeSet<Vec<String>> = decoded_page["tuples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                row.as_array()
                    .unwrap()
                    .iter()
                    .map(|value| text_by_id[&value.as_u64().unwrap()].to_owned())
                    .collect()
            })
            .collect();
        let expected: std::collections::BTreeSet<Vec<String>> = case["expected_tuples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                row.as_array()
                    .unwrap()
                    .iter()
                    .map(|value| {
                        value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| value.to_string())
                    })
                    .collect()
            })
            .collect();
        assert_eq!(actual, expected, "{source}");
        assert_eq!(
            decoded_page["total_rows"].as_u64().unwrap() as usize,
            expected.len()
        );
        let evidence = invoke(
            &mut instance,
            EXECUTE,
            workspace,
            &readout(EVALUATE_CERTIFIED, &[]),
            MAX_ARTIFACT_BYTES,
        )
        .unwrap();
        let artifact = rel_evidence_verify::decode_artifact(&evidence).unwrap();
        assert_eq!(artifact.chain.source_bytes, source.as_bytes());
        if let Some(index) = artifact
            .result
            .aggregates
            .iter()
            .position(|record| record.operator >= 5)
        {
            let mut altered = artifact.clone();
            altered.result.aggregates[index].operator =
                if altered.result.aggregates[index].operator == 5 {
                    6
                } else {
                    5
                };
            assert!(rel_evidence_verify::verify_artifact_with_budget(
                &altered,
                MAX_VERIFY_WORKSPACE_BYTES
            )
            .is_err());
            let mut altered = artifact.clone();
            altered.result.aggregates[index].column = 0;
            assert!(rel_evidence_verify::verify_artifact_with_budget(
                &altered,
                MAX_VERIFY_WORKSPACE_BYTES
            )
            .is_err());
        }

        rel_evidence_verify::verify_artifact_with_budget(&artifact, MAX_VERIFY_WORKSPACE_BYTES)
            .unwrap();
        let verification = invoke(
            &mut instance,
            EXECUTE,
            workspace,
            &readout(VERIFY_EVIDENCE, &evidence),
            65_536,
        )
        .unwrap();
        let checked: serde_json::Value = serde_json::from_slice(&verification).unwrap();
        assert_eq!(checked["verified"], true);
        assert_eq!(instance.call(RELEASE, workspace, &[], &mut []), Ok(0));
        assert_eq!(instance.call(RELEASE, plan, &[], &mut []), Ok(0));
        records.push(serde_json::json!({
            "name": case["name"], "source": source, "relation": relation_id,
            "summary_hex": hex_bytes(&summary), "page_hex": hex_bytes(&page),
            "values_hex": hex_bytes(&values), "value_count": direct.readout().values.len(),
            "evidence_hex": hex_bytes(&evidence), "verification_hex": hex_bytes(&verification),
        }));
    }
    records
}

#[test]
fn computed_union_sources_reach_provider_with_checked_original_tuples() {
    let panel: serde_json::Value =
        serde_json::from_str(include_str!("../tests/fixtures/computed-domains-v1.json")).unwrap();
    let records = finite_domain_provider_records(&panel);
    if std::env::var_os("ERGODIS_PRINT_COMPUTED_DOMAIN_ORACLE").is_some() {
        println!(
            "computed_domain_oracle={}",
            serde_json::to_string(&records).unwrap()
        );
    }
}

#[test]
fn lexical_singleton_sources_reach_provider_with_checked_original_tuples() {
    let panel: serde_json::Value =
        serde_json::from_str(include_str!("../tests/fixtures/lexical-singletons-v1.json")).unwrap();
    let records = finite_domain_provider_records(&panel);
    if std::env::var_os("ERGODIS_PRINT_SINGLETON_DOMAIN_ORACLE").is_some() {
        println!(
            "singleton_domain_oracle={}",
            serde_json::to_string(&records).unwrap()
        );
    }
}

#[test]
fn signed_integer_sources_reach_provider_with_checked_original_tuples() {
    let panel: serde_json::Value =
        serde_json::from_str(include_str!("../tests/fixtures/integer-arithmetic-v1.json")).unwrap();
    let records = finite_domain_provider_records(&panel);
    if std::env::var_os("ERGODIS_PRINT_INTEGER_ARITHMETIC_ORACLE").is_some() {
        println!(
            "integer_arithmetic_oracle={}",
            serde_json::to_string(&records).unwrap()
        );
    }
}

#[test]
fn positive_aggregate_bodies_reach_provider_with_checked_original_tuples() {
    let panel: serde_json::Value = serde_json::from_str(include_str!(
        "../tests/fixtures/multi-application-aggregates-v1.json"
    ))
    .unwrap();
    let records = finite_domain_provider_records(&panel);
    if std::env::var_os("ERGODIS_PRINT_AGGREGATE_BODY_ORACLE").is_some() {
        println!(
            "aggregate_body_oracle={}",
            serde_json::to_string(&records).unwrap()
        );
    }
}
