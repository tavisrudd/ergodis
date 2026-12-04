#![cfg(not(target_arch = "wasm32"))]

use ergodis_contract::{
    datalog::DATALOG_SCHEMA,
    rule_contract::{Atom, Fact, Program, Relation, Rule, Term},
};
use ergodis_datalog_module::{DEFAULT_MAX_ROWS, MAX_OUTPUT_BYTES};
use ergodis_modules::{
    native::{Manifest, Provider},
    BUSY, EXECUTE, PREPARE, RELEASE, STALE, WORKSPACE,
};
use ergodis_rules::demand::Demand;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};

fn source() -> Program {
    let variable = |name: &str| Term::Variable(name.to_owned());
    let atom = |relation: &str, terms: Vec<Term>| Atom {
        relation: relation.to_owned(),
        terms,
    };
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: 4,
        relations: vec![
            Relation {
                name: "edge".to_owned(),
                arity: 2,
                input: true,
            },
            Relation {
                name: "path".to_owned(),
                arity: 2,
                input: false,
            },
        ],
        facts: vec![
            Fact {
                relation: "edge".to_owned(),
                tuple: vec![0, 1],
                cost: 1,
            },
            Fact {
                relation: "edge".to_owned(),
                tuple: vec![1, 2],
                cost: 1,
            },
            Fact {
                relation: "edge".to_owned(),
                tuple: vec![2, 3],
                cost: 1,
            },
        ],
        rules: vec![
            Rule {
                head: atom("path", vec![variable("X"), variable("Y")]),
                body: vec![atom("edge", vec![variable("X"), variable("Y")])],
            },
            Rule {
                head: atom("path", vec![variable("X"), variable("Z")]),
                body: vec![
                    atom("path", vec![variable("X"), variable("Y")]),
                    atom("edge", vec![variable("Y"), variable("Z")]),
                ],
            },
        ],
        symmetries: Vec::new(),
    }
}

fn native_artifact() -> PathBuf {
    let filename = format!(
        "{}ergodis_datalog_module{}",
        env::consts::DLL_PREFIX,
        env::consts::DLL_SUFFIX
    );
    let executable = env::current_exe().expect("integration test executable path");
    let deps = executable.parent().expect("target deps directory");
    let target = deps.parent().expect("target profile directory");
    [deps.join(&filename), target.join(&filename)]
        .into_iter()
        .find(|path| path.is_file())
        .unwrap_or_else(|| panic!("cdylib {filename} not found beside {deps:?} or {target:?}"))
}

fn load_provider() -> Provider {
    let artifact = native_artifact();
    let bytes = fs::read(&artifact).expect("provider artifact bytes");
    let manifest = Manifest {
        abi: ergodis_modules::ABI,
        capability: "finite.datalog".to_owned(),
        schema: DATALOG_SCHEMA.to_owned(),
        target: format!("{}-{}", env::consts::ARCH, env::consts::OS),
        artifact: artifact
            .file_name()
            .expect("artifact filename")
            .to_string_lossy()
            .into_owned(),
        sha256: format!("{:x}", Sha256::digest(&bytes)),
        imports: Vec::new(),
    };
    let manifest = Manifest::inspect(&serde_json::to_vec(&manifest).unwrap()).unwrap();
    // SAFETY: the cdylib is built by this package in the current test run and is immutable here.
    unsafe { Provider::load(artifact.parent().unwrap(), &manifest).unwrap() }
}

fn selector(provider: &Provider, name: &str) -> u32 {
    provider.descriptor()["execution_contract"]["readouts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|readout| readout["name"] == name)
        .unwrap_or_else(|| panic!("descriptor has no readout named {name}"))["id"]
        .as_u64()
        .unwrap() as u32
}

fn output_format<'a>(provider: &'a Provider, name: &str) -> &'a str {
    provider.descriptor()["execution_contract"]["readouts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|readout| readout["name"] == name)
        .unwrap_or_else(|| panic!("descriptor has no readout named {name}"))["output_format"]
        .as_str()
        .unwrap()
}

fn execute_input(selector: u32, body: &[u8]) -> Vec<u8> {
    let mut input = selector.to_le_bytes().to_vec();
    input.extend_from_slice(body);
    input
}

fn call_json(provider: &mut Provider, handle: u64, selector: u32, body: &Value) -> Value {
    let encoded_body = if selector == 0 {
        Vec::new()
    } else {
        serde_json::to_vec(body).unwrap()
    };
    let input = execute_input(selector, &encoded_body);
    let mut output = vec![0; MAX_OUTPUT_BYTES];
    let written = provider
        .call(EXECUTE, handle, &input, &mut output)
        .unwrap_or_else(|status| {
            panic!("selector {selector} refused request {body}: status {status}")
        });
    serde_json::from_slice(&output[..written]).unwrap()
}

fn handle(provider: &mut Provider, operation: u32, input: &[u8], handle: u64) -> u64 {
    let mut output = [0; 8];
    let written = provider
        .call(operation, handle, input, &mut output)
        .unwrap();
    assert_eq!(written, 8);
    u64::from_le_bytes(output)
}

fn readout_bytes(provider: &mut Provider, handle: u64, selector: u32) -> Vec<u8> {
    let input = selector.to_le_bytes();
    let mut output = vec![0; MAX_OUTPUT_BYTES];
    let written = provider.call(EXECUTE, handle, &input, &mut output).unwrap();
    output.truncate(written);
    output
}

#[test]
fn loaded_provider_matches_demand_and_runs_full_record_lifecycle() {
    let mut provider = load_provider();
    let descriptor = provider.descriptor();
    assert_eq!(descriptor["capability"], "finite.datalog");
    assert_eq!(descriptor["schema"], DATALOG_SCHEMA);
    let selectors = [
        "evaluate-summary",
        "relation-page",
        "derivation-certificate",
        "ranked-certificate",
        "ranked-runs-certificate",
        "ranked-round-blocks-certificate",
        "check-certificate",
        "last-refusal",
        "replay-record",
    ]
    .map(|name| selector(&provider, name));
    assert_eq!(
        selectors
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        9
    );
    assert_eq!(
        output_format(&provider, "ranked-round-blocks-certificate"),
        "finite-boolean-ranked-round-blocks.v1"
    );

    let program = source();
    let program_json = serde_json::to_vec(&program).unwrap();
    let plan_handle = handle(&mut provider, PREPARE, &program_json, 0);
    let workspace_handle = handle(&mut provider, WORKSPACE, &[], plan_handle);

    let expected_plan = Demand::builder(program.clone())
        .max_rows(DEFAULT_MAX_ROWS)
        .build()
        .unwrap();
    let mut expected_workspace = expected_plan.workspace().unwrap();
    let expected_eval = expected_plan
        .evaluate_into(&mut expected_workspace)
        .unwrap();
    let summary_request = execute_input(selectors[0], &[]);
    let mut short_summary = [0; 1];
    assert_eq!(
        provider.call(
            EXECUTE,
            workspace_handle,
            &summary_request,
            &mut short_summary
        ),
        Err(ergodis_modules::CAPACITY)
    );
    let summary = call_json(&mut provider, workspace_handle, selectors[0], &json!({}));
    assert_eq!(summary["schema"], "datalog-result-summary.v1");
    assert_eq!(summary["source_id"], json!(expected_plan.source_id()));
    assert_eq!(summary["rounds"], expected_eval.rounds);
    assert_eq!(summary["derived"], expected_eval.derived);
    assert_eq!(summary["probes"], expected_eval.probes);
    assert_eq!(summary["candidates"], expected_eval.candidates);

    for relation in 0..program.relations.len() as u32 {
        let arity = usize::from(program.relations[relation as usize].arity);
        let expected: Vec<Vec<u32>> = expected_plan
            .rows(&expected_workspace, relation)
            .unwrap()
            .chunks_exact(arity)
            .map(<[u32]>::to_vec)
            .collect();
        let total = summary["relations"][relation as usize]["tuples"]
            .as_u64()
            .unwrap() as usize;
        let mut actual = Vec::new();
        let mut start = 0;
        while start < total {
            let page = call_json(
                &mut provider,
                workspace_handle,
                selectors[1],
                &json!({"relation":relation,"start":start,"count":2}),
            );
            actual.extend(serde_json::from_value::<Vec<Vec<u32>>>(page["tuples"].clone()).unwrap());
            start += 2;
        }
        assert_eq!(actual, expected);
    }

    let certificate_specs = [
        (selectors[2], "finite-boolean-derivation-certificate.v1"),
        (selectors[3], "finite-boolean-ranked-certificate.v1"),
        (selectors[4], "finite-boolean-ranked-runs-certificate.v1"),
        (selectors[5], "finite-boolean-ranked-round-blocks.v1"),
    ];
    let mut artifacts = Vec::new();
    for (selector, format) in certificate_specs {
        let bytes = readout_bytes(&mut provider, workspace_handle, selector);
        let value = if format == "finite-boolean-ranked-round-blocks.v1" {
            Value::Array(bytes.iter().copied().map(Value::from).collect())
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        if format != "finite-boolean-ranked-round-blocks.v1" {
            assert_eq!(value["schema"], format);
        }
        let checked = call_json(
            &mut provider,
            plan_handle,
            selectors[6],
            &json!({"format":format,"certificate":value}),
        );
        assert_eq!(checked["schema"], "finite-boolean-datalog-verification.v1");
        assert_eq!(checked["source_schema"], DATALOG_SCHEMA);
        assert_eq!(checked["certificate_schema"], format);
        artifacts.push((format, value, checked));
    }
    for (format, certificate, record) in artifacts {
        let replay = call_json(
            &mut provider,
            plan_handle,
            selectors[8],
            &json!({"format":format,"certificate":certificate,"record":record}),
        );
        assert_eq!(replay["schema"], "datalog-replay-result.v1");
        assert_eq!(replay["confirmed"], true);
    }

    let mut foreign_provider = load_provider();
    let mut no_output = [];
    let mut handle_output = [0; 8];
    assert_eq!(
        foreign_provider.call(WORKSPACE, plan_handle, &[], &mut handle_output),
        Err(STALE)
    );
    assert_eq!(
        provider.call(RELEASE, plan_handle, &[], &mut no_output),
        Err(BUSY)
    );
    assert_eq!(
        provider.call(RELEASE, workspace_handle, &[], &mut no_output),
        Ok(0)
    );
    let empty_execute = execute_input(selectors[0], &[]);
    assert_eq!(
        provider.call(EXECUTE, workspace_handle, &empty_execute, &mut no_output),
        Err(STALE)
    );
    provider
        .call(RELEASE, plan_handle, &[], &mut no_output)
        .unwrap();
}

#[test]
fn demand_ranked_round_blocks_bounded_path_matches_and_preflights() {
    let program = source();
    let plan = Demand::builder(program)
        .max_rows(DEFAULT_MAX_ROWS)
        .build()
        .unwrap();
    let mut workspace = plan.workspace().unwrap();
    plan.evaluate_into(&mut workspace).unwrap();
    let direct = plan.ranked_round_blocks(&workspace).unwrap();
    assert!(!direct.is_empty());
    assert_eq!(
        plan.ranked_round_blocks_bounded(&workspace, direct.len())
            .unwrap(),
        Some(direct.clone())
    );
    assert_eq!(
        plan.ranked_round_blocks_bounded(&workspace, direct.len() - 1)
            .unwrap(),
        None
    );
}

#[test]
fn nullary_datalog_relation_is_refused_during_prepare() {
    let mut provider = load_provider();
    let mut program = source();
    program.relations[0].arity = 0;
    let program_json = serde_json::to_vec(&program).unwrap();
    let mut output = [0; 8];
    assert_eq!(
        provider.call(PREPARE, 0, &program_json, &mut output),
        Err(ergodis_modules::INVALID)
    );

    let refusal_selector = selector(&provider, "last-refusal");
    let refusal: Value =
        serde_json::from_slice(&readout_bytes(&mut provider, 0, refusal_selector)).unwrap();
    assert_eq!(refusal["refusal"]["refusal"]["kind"], "source");
    assert_eq!(
        refusal["refusal"]["refusal"]["requirement"],
        "nonzero_arity"
    );
}

#[test]
fn refusal_readout_survives_short_buffer_and_clears_after_delivery() {
    let mut provider = load_provider();
    let invalid = br#"{"schema":"not-a-datalog-program"}"#;
    let mut output = [0; 8];
    assert!(provider.call(PREPARE, 0, invalid, &mut output).is_err());
    let refusal_selector = selector(&provider, "last-refusal");
    let request = execute_input(refusal_selector, &[]);
    let mut small = [0; 1];
    assert_eq!(
        provider.call(EXECUTE, 0, &request, &mut small),
        Err(ergodis_modules::CAPACITY)
    );
    let mut adequate = [0; 4096];
    let written = provider.call(EXECUTE, 0, &request, &mut adequate).unwrap();
    let refused: Value = serde_json::from_slice(&adequate[..written]).unwrap();
    assert_eq!(refused["schema"], "datalog-module-refusal.v1");
    assert_eq!(refused["refusal"]["operation"], "prepare");
    assert_eq!(refused["refusal"]["refusal"]["kind"], "contract");
    let written = provider.call(EXECUTE, 0, &request, &mut adequate).unwrap();
    let cleared: Value = serde_json::from_slice(&adequate[..written]).unwrap();
    assert!(cleared["refusal"].is_null());
}

#[test]
fn malformed_certificate_refusal_is_bounded_and_retryable() {
    let mut provider = load_provider();
    let program_json = serde_json::to_vec(&source()).unwrap();
    let plan_handle = handle(&mut provider, PREPARE, &program_json, 0);
    let check = selector(&provider, "check-certificate");
    let malformed = execute_input(
        check,
        br#"{"format":"finite-boolean-derivation-certificate.v1","certificate":{}}"#,
    );
    let mut check_output = [0; 4096];
    assert_eq!(
        provider.call(EXECUTE, plan_handle, &malformed, &mut check_output),
        Err(ergodis_modules::INVALID)
    );

    let refusal_selector = selector(&provider, "last-refusal");
    let request = execute_input(refusal_selector, &[]);
    let mut short = [0; 1];
    assert_eq!(
        provider.call(EXECUTE, 0, &request, &mut short),
        Err(ergodis_modules::CAPACITY)
    );
    let mut output = [0; 4096];
    let written = provider.call(EXECUTE, 0, &request, &mut output).unwrap();
    assert!(written <= 4096);
    let refusal: Value = serde_json::from_slice(&output[..written]).unwrap();
    assert_eq!(refusal["refusal"]["operation"], "execute:6");
    assert_eq!(
        refusal["refusal"]["refusal"]["reason"],
        "certificate_payload_shape"
    );
}

#[test]
fn released_slots_are_recycled_while_live_handles_remain_bounded() {
    let mut provider = load_provider();
    let program_json = serde_json::to_vec(&source()).unwrap();
    let mut output = [0; 8];
    let mut released = Vec::new();
    for _ in 0..40 {
        let written = provider
            .call(PREPARE, 0, &program_json, &mut output)
            .unwrap();
        assert_eq!(written, 8);
        let handle = u64::from_le_bytes(output);
        provider.call(RELEASE, handle, &[], &mut []).unwrap();
        released.push(handle);
    }
    for old_handle in released {
        assert_eq!(
            provider.call(RELEASE, old_handle, &[], &mut []),
            Err(ergodis_modules::STALE)
        );
    }
    let mut live = Vec::new();
    for _ in 0..32 {
        let written = provider
            .call(PREPARE, 0, &program_json, &mut output)
            .unwrap();
        assert_eq!(written, 8);
        live.push(u64::from_le_bytes(output));
    }
    assert_eq!(
        provider.call(PREPARE, 0, &program_json, &mut output),
        Err(ergodis_modules::CAPACITY)
    );
    for handle in live {
        provider.call(RELEASE, handle, &[], &mut []).unwrap();
    }
}

#[test]
fn workspace_reservation_cap_refuses_before_allocating_and_reports_typed_budget() {
    let mut provider = load_provider();
    const RELATION_COUNT: usize = 64;
    const MASK_COUNT: usize = 16;
    let variable = |name: String| Term::Variable(name);
    let relations = (0..RELATION_COUNT)
        .map(|index| Relation {
            name: format!("r{index}"),
            arity: 4,
            input: false,
        })
        .collect();
    let mut rules = Vec::with_capacity(RELATION_COUNT * MASK_COUNT);
    for index in 0..RELATION_COUNT {
        for mask in 0..MASK_COUNT {
            let head_terms = (0..4)
                .map(|column| variable(format!("X{column}")))
                .collect::<Vec<_>>();
            let seed_terms = (0..4)
                .map(|column| {
                    if mask & (1 << column) != 0 {
                        variable(format!("X{column}"))
                    } else {
                        variable(format!("Y{column}"))
                    }
                })
                .collect::<Vec<_>>();
            rules.push(Rule {
                head: Atom {
                    relation: format!("r{index}"),
                    terms: head_terms.clone(),
                },
                body: vec![
                    Atom {
                        relation: "r0".to_owned(),
                        terms: seed_terms,
                    },
                    Atom {
                        relation: format!("r{index}"),
                        terms: head_terms,
                    },
                ],
            });
        }
    }
    let program = Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: ergodis_contract::datalog::max_domain_for_arity(4),
        relations,
        facts: Vec::new(),
        rules,
        symmetries: Vec::new(),
    };
    let demand = Demand::builder(program.clone())
        .max_rows(DEFAULT_MAX_ROWS)
        .build()
        .unwrap();
    let requested = demand.workspace_bytes();
    assert!(
        requested > 64 * 1024 * 1024,
        "reservation is {requested} bytes"
    );

    let program_json = serde_json::to_vec(&program).unwrap();
    let plan = handle(&mut provider, PREPARE, &program_json, 0);
    let mut output = [0; 8];
    assert_eq!(
        provider.call(WORKSPACE, plan, &[], &mut output),
        Err(ergodis_modules::CAPACITY)
    );

    let request = execute_input(selector(&provider, "last-refusal"), &[]);
    let mut readout = [0; 4096];
    let written = provider.call(EXECUTE, 0, &request, &mut readout).unwrap();
    let refused: Value = serde_json::from_slice(&readout[..written]).unwrap();
    let detail = &refused["refusal"]["refusal"];
    assert_eq!(detail["kind"], "budget");
    assert_eq!(detail["bound"], "workspace_bytes");
    assert_eq!(detail["limit"], 64 * 1024 * 1024);
    assert_eq!(detail["observed"], requested);
}

/// Reachability along a chain of `nodes` values: every value is derived, so
/// the derived relation needs `nodes` rows.
fn chain(nodes: u32) -> Program {
    let variable = |name: &str| Term::Variable(name.to_owned());
    let atom = |relation: &str, terms: Vec<Term>| Atom {
        relation: relation.to_owned(),
        terms,
    };
    let relation = |name: &str, arity: u8, input: bool| Relation {
        name: name.to_owned(),
        arity,
        input,
    };
    let mut facts = vec![Fact {
        relation: "start".to_owned(),
        tuple: vec![0],
        cost: 1,
    }];
    facts.extend((1..nodes).map(|node| Fact {
        relation: "edge".to_owned(),
        tuple: vec![node - 1, node],
        cost: 1,
    }));
    Program {
        schema: DATALOG_SCHEMA.to_owned(),
        semiring: "boolean".to_owned(),
        stability: 0,
        domain: nodes,
        relations: vec![
            relation("start", 1, true),
            relation("edge", 2, true),
            relation("reach", 1, false),
        ],
        facts,
        rules: vec![
            Rule {
                head: atom("reach", vec![variable("X")]),
                body: vec![atom("start", vec![variable("X")])],
            },
            Rule {
                head: atom("reach", vec![variable("Y")]),
                body: vec![
                    atom("reach", vec![variable("X")]),
                    atom("edge", vec![variable("X"), variable("Y")]),
                ],
            },
        ],
        symmetries: Vec::new(),
    }
}

fn last_refusal(provider: &mut Provider) -> Value {
    let refusal_selector = selector(provider, "last-refusal");
    let request = execute_input(refusal_selector, &[]);
    let mut readout = [0; 4096];
    let written = provider.call(EXECUTE, 0, &request, &mut readout).unwrap();
    serde_json::from_slice(&readout[..written]).unwrap()
}

#[test]
fn prepare_request_sets_the_row_bound_and_keeps_the_source_identity() {
    let mut provider = load_provider();
    let nodes = DEFAULT_MAX_ROWS + 904;
    let program = chain(nodes);
    let program_json = serde_json::to_vec(&program).unwrap();
    let summary_selector = selector(&provider, "evaluate-summary");
    let mut output = [0; 8];

    // A bare program keeps the default bound, which this chain exceeds.
    let plan = handle(&mut provider, PREPARE, &program_json, 0);
    let workspace = handle(&mut provider, WORKSPACE, &[], plan);
    let mut summary = vec![0; MAX_OUTPUT_BYTES];
    assert_eq!(
        provider.call(
            EXECUTE,
            workspace,
            &execute_input(summary_selector, &[]),
            &mut summary
        ),
        Err(ergodis_modules::CAPACITY)
    );
    let refused = last_refusal(&mut provider);
    assert_eq!(refused["refusal"]["refusal"]["bound"], "max_rows");
    let bare_source = Demand::builder(program.clone())
        .max_rows(DEFAULT_MAX_ROWS)
        .build()
        .unwrap()
        .source_id();

    // The same program in a prepare request with a sufficient bound.
    let request = |max_rows: u32| {
        serde_json::to_vec(&json!({
            "schema": ergodis_datalog_module::PREPARE_REQUEST_SCHEMA,
            "max_rows": max_rows,
            "program": program,
        }))
        .unwrap()
    };
    let plan = handle(&mut provider, PREPARE, &request(nodes), 0);
    let workspace = handle(&mut provider, WORKSPACE, &[], plan);
    let summary = call_json(&mut provider, workspace, summary_selector, &json!({}));
    assert_eq!(summary["derived"], nodes);
    assert_eq!(summary["source_id"], json!(bare_source));
    let certificate_selector = selector(&provider, "derivation-certificate");
    let check_selector = selector(&provider, "check-certificate");
    let certificate = readout_bytes(&mut provider, workspace, certificate_selector);
    let certificate: Value = serde_json::from_slice(&certificate).unwrap();
    let checked = call_json(
        &mut provider,
        plan,
        check_selector,
        &json!({"format":"finite-boolean-derivation-certificate.v1","certificate":certificate}),
    );
    assert_eq!(checked["schema"], "finite-boolean-datalog-verification.v1");
    assert_eq!(checked["source_id"], json!(bare_source));

    // Row bounds outside one to the evaluator ceiling are typed refusals.
    for (max_rows, limit) in [
        (0, 1),
        (
            ergodis_datalog_module::MAX_REQUESTED_ROWS + 1,
            ergodis_datalog_module::MAX_REQUESTED_ROWS,
        ),
    ] {
        assert_eq!(
            provider.call(PREPARE, 0, &request(max_rows), &mut output),
            Err(ergodis_modules::CAPACITY)
        );
        let refused = last_refusal(&mut provider);
        let detail = &refused["refusal"]["refusal"];
        assert_eq!(detail["kind"], "budget");
        assert_eq!(detail["bound"], "max_rows");
        assert_eq!(detail["observed"], max_rows);
        assert_eq!(detail["limit"], limit);
    }

    // A malformed request is refused as a protocol error, not a program.
    let malformed = serde_json::to_vec(&json!({
        "schema": ergodis_datalog_module::PREPARE_REQUEST_SCHEMA,
        "max_rows": nodes,
        "program": program,
        "extra": true,
    }))
    .unwrap();
    assert_eq!(
        provider.call(PREPARE, 0, &malformed, &mut output),
        Err(ergodis_modules::INVALID)
    );
    assert_eq!(
        last_refusal(&mut provider)["refusal"]["refusal"]["reason"],
        "prepare_request"
    );
}

#[test]
fn prepare_request_program_meets_the_program_byte_limit() {
    let mut provider = load_provider();
    let limit = ergodis_contract::rule_contract::MAX_BYTES;
    let mut output = [0; 8];
    // A program string of exactly the limit, embedded raw, fits the request
    // headroom yet is refused for its own size.
    let padding = "x".repeat(limit - 2);
    let request = format!(
        "{{\"schema\":\"{}\",\"max_rows\":1,\"program\":\"{padding}\"}}",
        ergodis_datalog_module::PREPARE_REQUEST_SCHEMA
    );
    assert!(request.len() <= limit + ergodis_datalog_module::PREPARE_REQUEST_HEADROOM_BYTES);
    assert_eq!(
        provider.call(PREPARE, 0, request.as_bytes(), &mut output),
        Err(ergodis_modules::INVALID)
    );
    let padding = "x".repeat(limit - 1);
    let request = format!(
        "{{\"schema\":\"{}\",\"max_rows\":1,\"program\":\"{padding}\"}}",
        ergodis_datalog_module::PREPARE_REQUEST_SCHEMA
    );
    assert_eq!(
        provider.call(PREPARE, 0, request.as_bytes(), &mut output),
        Err(ergodis_modules::CAPACITY)
    );
    let refused = last_refusal(&mut provider);
    assert_eq!(
        refused["refusal"]["refusal"]["reason"],
        "program_json_bytes"
    );
    assert_eq!(refused["refusal"]["refusal"]["observed"], limit + 1);
}

/// The canonical prepared encoding of [`chain`]: the same relations and
/// rules, with the facts in the order prepared admission numbers them.
fn chain_encoding(nodes: u32) -> Vec<u8> {
    use ergodis_contract::datalog::{
        PreparedAtom, PreparedRelation, PreparedRule, PreparedSource, Slot,
    };
    let relations = [
        PreparedRelation {
            name: "start",
            arity: 1,
            input: true,
        },
        PreparedRelation {
            name: "edge",
            arity: 2,
            input: true,
        },
        PreparedRelation {
            name: "reach",
            arity: 1,
            input: false,
        },
    ];
    let x = [Slot::Variable(0)];
    let y = [Slot::Variable(1)];
    let xy = [Slot::Variable(0), Slot::Variable(1)];
    let base = [PreparedAtom {
        relation: 0,
        slots: &x,
    }];
    let step = [
        PreparedAtom {
            relation: 2,
            slots: &x,
        },
        PreparedAtom {
            relation: 1,
            slots: &xy,
        },
    ];
    let rules = [
        PreparedRule {
            head: PreparedAtom {
                relation: 2,
                slots: &x,
            },
            body: &base,
            variables: 1,
        },
        PreparedRule {
            head: PreparedAtom {
                relation: 2,
                slots: &y,
            },
            body: &step,
            variables: 2,
        },
    ];
    let edges: Vec<u32> = (1..nodes).flat_map(|node| [node - 1, node]).collect();
    let facts: [&[u32]; 3] = [&[0], &edges, &[]];
    let source = PreparedSource {
        domain: nodes,
        relations: &relations,
        rules: &rules,
        facts: &facts,
    };
    Demand::prepared_builder(&source)
        .build()
        .unwrap()
        .prepared_encoding()
        .unwrap()
}

fn prepared_request(max_rows: u32, encoding: &[u8]) -> Vec<u8> {
    let mut request = ergodis_datalog_module::PREPARED_REQUEST_SCHEMA
        .as_bytes()
        .to_vec();
    request.push(0);
    request.extend_from_slice(&max_rows.to_le_bytes());
    request.extend_from_slice(encoding);
    request
}

fn without_source_id(mut certificate: Value) -> Value {
    certificate.as_object_mut().unwrap().remove("source_id");
    certificate
}

#[test]
fn prepared_and_wire_requests_agree_apart_from_the_source_identity() {
    use ergodis_contract::datalog::{prepared_identity, PREPARED_SCHEMA};
    let mut provider = load_provider();
    let nodes = 96;
    let program = chain(nodes);
    let encoding = chain_encoding(nodes);
    let wire_request = serde_json::to_vec(&json!({
        "schema": ergodis_datalog_module::PREPARE_REQUEST_SCHEMA,
        "max_rows": nodes,
        "program": program,
    }))
    .unwrap();
    let summary_selector = selector(&provider, "evaluate-summary");
    let page_selector = selector(&provider, "relation-page");
    let check_selector = selector(&provider, "check-certificate");
    let replay_selector = selector(&provider, "replay-record");

    let mut prepared = Vec::new();
    for input in [wire_request, prepared_request(nodes, &encoding)] {
        let plan = handle(&mut provider, PREPARE, &input, 0);
        let workspace = handle(&mut provider, WORKSPACE, &[], plan);
        let summary = call_json(&mut provider, workspace, summary_selector, &json!({}));
        let mut relations = Vec::new();
        for (index, relation) in summary["relations"].as_array().unwrap().iter().enumerate() {
            let total = relation["tuples"].as_u64().unwrap() as u32;
            let mut rows = Vec::new();
            let mut start = 0;
            while start < total {
                let page = call_json(
                    &mut provider,
                    workspace,
                    page_selector,
                    &json!({"relation":index,"start":start,"count":256}),
                );
                rows.extend(
                    serde_json::from_value::<Vec<Vec<u32>>>(page["tuples"].clone()).unwrap(),
                );
                start += 256;
            }
            relations.push(rows);
        }
        let mut certificates = Vec::new();
        for name in [
            "derivation-certificate",
            "ranked-certificate",
            "ranked-runs-certificate",
        ] {
            let format = output_format(&provider, name).to_owned();
            let id = selector(&provider, name);
            let bytes = readout_bytes(&mut provider, workspace, id);
            let certificate: Value = serde_json::from_slice(&bytes).unwrap();
            let record = call_json(
                &mut provider,
                plan,
                check_selector,
                &json!({"format":format,"certificate":certificate}),
            );
            assert_eq!(record["source_id"], summary["source_id"]);
            let replay = call_json(
                &mut provider,
                plan,
                replay_selector,
                &json!({"format":format,"certificate":certificate,"record":record}),
            );
            assert_eq!(replay["confirmed"], true);
            certificates.push((format, certificate, record));
        }
        let blocks_selector = selector(&provider, "ranked-round-blocks-certificate");
        let blocks = readout_bytes(&mut provider, workspace, blocks_selector);
        let record = call_json(
            &mut provider,
            plan,
            check_selector,
            &json!({"format":"finite-boolean-ranked-round-blocks.v1","certificate":blocks}),
        );
        assert_eq!(record["source_id"], summary["source_id"]);
        prepared.push((plan, summary, relations, certificates, blocks.len()));
    }

    let (wire_plan, wire_summary, wire_relations, wire_certificates, wire_blocks) = &prepared[0];
    let (prepared_plan, summary, relations, certificates, blocks) = &prepared[1];
    assert_eq!(summary["source_id"], json!(prepared_identity(&encoding)));
    assert_ne!(summary["source_id"], wire_summary["source_id"]);
    for field in ["rounds", "derived", "probes", "candidates", "relations"] {
        assert_eq!(summary[field], wire_summary[field], "{field}");
    }
    assert_eq!(relations, wire_relations);
    assert_eq!(blocks, wire_blocks);
    for ((format, certificate, record), (wire_format, wire_certificate, wire_record)) in
        certificates.iter().zip(wire_certificates)
    {
        assert_eq!(format, wire_format);
        assert_eq!(record["source_schema"], PREPARED_SCHEMA);
        assert_eq!(wire_record["source_schema"], DATALOG_SCHEMA);
        assert_eq!(
            record["certificate_schema"],
            wire_record["certificate_schema"]
        );
        assert_eq!(
            without_source_id(certificate.clone()),
            without_source_id(wire_certificate.clone())
        );
        // A certificate binds to the source form that produced it.
        for (plan, foreign) in [
            (*prepared_plan, wire_certificate),
            (*wire_plan, certificate),
        ] {
            let request =
                serde_json::to_vec(&json!({"format":format,"certificate":foreign})).unwrap();
            let mut output = vec![0; 4096];
            assert_eq!(
                provider.call(
                    EXECUTE,
                    plan,
                    &execute_input(check_selector, &request),
                    &mut output
                ),
                Err(ergodis_modules::INVALID)
            );
        }
    }
}

#[test]
fn prepared_requests_outside_the_contract_are_refused_cleanly() {
    let mut provider = load_provider();
    let nodes = 16;
    let encoding = chain_encoding(nodes);
    let mut output = [0; 8];
    let mut refused = |provider: &mut Provider, input: &[u8], status: u32| {
        assert_eq!(provider.call(PREPARE, 0, input, &mut output), Err(status));
        last_refusal(provider)["refusal"]["refusal"].clone()
    };

    // The tag must be followed by a zero byte and a four-byte row bound.
    let tag = ergodis_datalog_module::PREPARED_REQUEST_SCHEMA.as_bytes();
    let mut no_zero = tag.to_vec();
    no_zero.push(1);
    no_zero.extend_from_slice(&nodes.to_le_bytes());
    for input in [
        tag.to_vec(),
        no_zero,
        prepared_request(nodes, &[])[..tag.len() + 3].to_vec(),
    ] {
        assert_eq!(
            refused(&mut provider, &input, ergodis_modules::INVALID)["reason"],
            "prepared_request"
        );
    }

    // Row bounds outside one to the evaluator ceiling are typed refusals.
    for (max_rows, limit) in [
        (0, 1),
        (
            ergodis_datalog_module::MAX_REQUESTED_ROWS + 1,
            ergodis_datalog_module::MAX_REQUESTED_ROWS,
        ),
    ] {
        let detail = refused(
            &mut provider,
            &prepared_request(max_rows, &encoding),
            ergodis_modules::CAPACITY,
        );
        assert_eq!(detail["kind"], "budget");
        assert_eq!(detail["bound"], "max_rows");
        assert_eq!(detail["observed"], max_rows);
        assert_eq!(detail["limit"], limit);
    }

    // The encoding has its own byte limit, checked before decoding.
    let limit = ergodis_datalog_module::MAX_PREPARED_SOURCE_BYTES;
    let oversized = prepared_request(nodes, &vec![0; limit + 1]);
    let detail = refused(&mut provider, &oversized, ergodis_modules::CAPACITY);
    assert_eq!(detail["reason"], "prepared_source_bytes");
    assert_eq!(detail["limit"], limit);
    assert_eq!(detail["observed"], limit + 1);

    // A truncated encoding, trailing bytes and facts out of canonical order
    // are refused by the decoder; a row bound too small for the program is
    // refused when evaluation needs the row.
    let truncated = prepared_request(nodes, &encoding[..encoding.len() - 1]);
    let mut trailing = prepared_request(nodes, &encoding);
    trailing.push(0);
    let mut unsorted = encoding.clone();
    // The last edge tuple is (nodes - 2, nodes - 1), just before the empty
    // `reach` fact list; swap it with the one before it.
    let reach_count = unsorted.len() - 4;
    let last = reach_count - 8;
    let previous = last - 8;
    let (head, tail) = unsorted.split_at_mut(last);
    head[previous..previous + 8].swap_with_slice(&mut tail[..8]);
    for input in [truncated, trailing, prepared_request(nodes, &unsorted)] {
        refused(&mut provider, &input, ergodis_modules::INVALID);
    }

    // The provider still prepares a well-formed request afterwards.
    let plan = handle(
        &mut provider,
        PREPARE,
        &prepared_request(nodes, &encoding),
        0,
    );
    let workspace = handle(&mut provider, WORKSPACE, &[], plan);
    let summary_selector = selector(&provider, "evaluate-summary");
    let summary = call_json(&mut provider, workspace, summary_selector, &json!({}));
    assert_eq!(summary["derived"], nodes);
}

#[test]
fn checked_repair_readout_covers_every_fact_and_refuses_infeasible_policy() {
    use ergodis_contract::datalog::{
        admit_prepared, encode_prepared, PreparedAtom, PreparedRelation, PreparedRule,
        PreparedSource, Slot,
    };
    let relations = [
        PreparedRelation {
            name: "p",
            arity: 1,
            input: true,
        },
        PreparedRelation {
            name: "q",
            arity: 2,
            input: false,
        },
    ];
    let heads = [
        [Slot::Constant(0), Slot::Constant(0)],
        [Slot::Constant(1), Slot::Constant(0)],
    ];
    let values = [
        [Slot::Constant(0)],
        [Slot::Constant(1)],
        [Slot::Constant(2)],
        [Slot::Constant(3)],
    ];
    let bodies = [
        [
            PreparedAtom {
                relation: 0,
                slots: &values[0],
            },
            PreparedAtom {
                relation: 0,
                slots: &values[1],
            },
        ],
        [
            PreparedAtom {
                relation: 0,
                slots: &values[2],
            },
            PreparedAtom {
                relation: 0,
                slots: &values[3],
            },
        ],
    ];
    let rules: Vec<_> = heads
        .iter()
        .zip(&bodies)
        .map(|(head, body)| PreparedRule {
            head: PreparedAtom {
                relation: 1,
                slots: head,
            },
            body,
            variables: 0,
        })
        .collect();
    let prepared = PreparedSource {
        domain: 4,
        relations: &relations,
        rules: &rules,
        facts: &[&[0, 1, 2, 3], &[]],
    };
    let admitted = admit_prepared(&prepared).unwrap();
    let request = prepared_request(8, &encode_prepared(&admitted).unwrap());
    let mut provider = load_provider();
    let plan = handle(&mut provider, PREPARE, &request, 0);
    let selector = selector(&provider, "checked-repair");
    let policy = json!({"relation":1,"forbidden":[[0,0],[1,0]],"required":[]});
    let checked = call_json(&mut provider, plan, selector, &policy);
    assert_eq!(checked["schema"], "datalog-checked-repair.v1");
    assert_eq!(checked["accepted"], true);
    assert_eq!(checked["source_id"], json!(admitted.source_id()));
    assert_eq!(checked["fact_count"], 4);
    assert_eq!(checked["unit_cost"], 1);
    assert_eq!(checked["deletions"], json!([1, 4]));
    assert_eq!(checked["lower_budgets"], 2);
    assert_eq!(checked["required_count"], 0);
    let impossible = json!({"relation":1,"forbidden":[[0,0],[1,0]],"required":[[0,0]]});
    assert!(provider
        .call(
            EXECUTE,
            plan,
            &execute_input(selector, &serde_json::to_vec(&impossible).unwrap()),
            &mut [0; 4096]
        )
        .is_err());
    let wrong_shape = json!({"relation":1,"forbidden":[[0,0]],"required":[]});
    assert!(provider
        .call(
            EXECUTE,
            plan,
            &execute_input(selector, &serde_json::to_vec(&wrong_shape).unwrap()),
            &mut [0; 4096]
        )
        .is_err());
    let wire = handle(
        &mut provider,
        PREPARE,
        &serde_json::to_vec(&source()).unwrap(),
        0,
    );
    assert!(provider
        .call(
            EXECUTE,
            wire,
            &execute_input(selector, &serde_json::to_vec(&policy).unwrap()),
            &mut [0; 4096]
        )
        .is_err());
}
