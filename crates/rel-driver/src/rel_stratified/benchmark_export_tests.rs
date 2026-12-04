use super::{
    evaluate_benchmark, verify_records, write_layer_expected, write_prepared_layer,
    EvaluateOptions, LayerExportError, PreparedAtom, PreparedRelation, PreparedRule,
    PreparedSource, Slot,
};
use ergodis_rel_frontend::lower::BodyPolicy;
use ergodis_rel_frontend::{Limits, Workspace};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

fn temporary_directory(label: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    std::env::temp_dir().join(format!(
        "ergodis-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

#[test]
fn export_covers_positive_recursive_and_materialized_strata_without_replacing_files() {
    let source = b"def edge = {(1, 2); (2, 3)}\n\
                       def path(x, y) = edge(x, y) or exists(z: edge(x, z) and path(z, y))\n\
                       def dom = {1; 2; 3}\n\
                       def blocked = {2}\n\
                       def visible(x) = dom(x) and not blocked(x)\n\
                       def tally(n) = n = count[x: visible(x)]\n";
    let directory = temporary_directory("layer-export");
    fs::create_dir(&directory).expect("fresh export directory");

    let mut workspace = Workspace::new(Limits::default()).expect("workspace");
    let mut parsed = workspace.parse(source).expect("parse");
    parsed.admit().expect("admit");
    parsed.lower_with(BodyPolicy::Nary).expect("lower");
    let (result, stages) = evaluate_benchmark(
        workspace.rir(),
        source,
        &[],
        EvaluateOptions::default(),
        &directory,
        true,
    )
    .expect("checked benchmark evaluation");
    verify_records(&result).expect("stratified records");
    assert!(stages.export_complete, "{:?}", stages.export_refusal);
    assert!(stages.export_refusal.is_none());
    assert!(stages.export_error.is_none());
    assert!(stages.layers.len() >= 3, "{:?}", stages.layers);
    assert_eq!(stages.layers.len(), result.reports.len());

    let first_layer = fs::read_to_string(directory.join("layer-000.dl"))
        .expect("positive recursive layer source");
    let has_recursive_rule = first_layer.lines().any(|line| {
        let Some((head, body)) = line.split_once(" :- ") else {
            return false;
        };
        let Some(relation) = head.split_once('(').map(|(name, _)| name) else {
            return false;
        };
        body.contains(&format!("{relation}("))
    });
    assert!(
        has_recursive_rule,
        "transitive-closure rule missing from layer 0"
    );

    for (layer, report) in stages.layers.iter().zip(&result.reports) {
        assert_eq!(layer.layer, report.layer);
        let source_path = directory.join(format!("layer-{:03}.dl", layer.layer));
        let program = fs::read_to_string(source_path).expect("layer source");
        assert!(
            !program.contains(" not "),
            "prepared layer must be positive"
        );
        assert_eq!(
            program
                .lines()
                .filter(|line| line.starts_with(".output "))
                .count(),
            report.relations as usize,
        );
        assert!(directory
            .join(format!("layer-{:03}/expected.tsv", layer.layer))
            .is_file());
    }
    let tally = result
        .readout
        .relations
        .iter()
        .enumerate()
        .find(|(_, relation)| relation.source == "tally")
        .map(|(id, _)| id)
        .expect("aggregate relation");
    assert!(result.closure[tally]
        .chunks_exact(1)
        .any(|row| { result.readout.values[row[0] as usize].text == "2" }));

    let positive_directory = temporary_directory("positive-seed-rule");
    fs::create_dir(&positive_directory).expect("positive export directory");
    let relations = [
        PreparedRelation {
            name: "p",
            arity: 1,
            input: false,
        },
        PreparedRelation {
            name: "q",
            arity: 1,
            input: true,
        },
    ];
    let p_values = [1u32];
    let q_values = [2u32];
    let p_slots = [Slot::Variable(0)];
    let q_slots = [Slot::Variable(0)];
    let body = [PreparedAtom {
        relation: 1,
        slots: &q_slots,
    }];
    let rules = [PreparedRule {
        head: PreparedAtom {
            relation: 0,
            slots: &p_slots,
        },
        body: &body,
        variables: 1,
    }];
    let facts: [&[u32]; 2] = [&p_values, &q_values];
    let prepared = PreparedSource {
        domain: 3,
        relations: &relations,
        rules: &rules,
        facts: &facts,
    };
    write_prepared_layer(&positive_directory, 0, &prepared)
        .expect("export fact-plus-rule relation");
    let positive_source = fs::read_to_string(positive_directory.join("layer-000.dl"))
        .expect("positive prepared source");
    assert!(positive_source.lines().any(|line| line == ".input r0"));
    assert!(positive_source.lines().any(|line| line == ".output r0"));
    assert!(positive_source
        .lines()
        .any(|line| line == "r0(v0) :- r1(v0)."));
    assert_eq!(
        fs::read(positive_directory.join("layer-000/facts/r0.facts")).expect("seed fact file"),
        b"1\n"
    );

    let layer_directory = temporary_directory("expected-create-new");
    fs::create_dir_all(layer_directory.join("layer-009")).expect("layer output directory");
    let relations = [PreparedRelation {
        name: "seed",
        arity: 1,
        input: true,
    }];
    let checked = [vec![7u32]];
    write_layer_expected(&layer_directory, 9, &relations, &checked)
        .expect("first expected closure write");
    let expected_path = layer_directory.join("layer-009/expected.tsv");
    let original = fs::read(&expected_path).expect("written expected closure");
    assert!(matches!(
        write_layer_expected(&layer_directory, 9, &relations, &checked),
        Err(LayerExportError::Io(error)) if error.kind() == std::io::ErrorKind::AlreadyExists
    ));
    assert_eq!(fs::read(&expected_path).expect("preserved file"), original);

    fs::remove_dir_all(directory).expect("remove export directory");
    fs::remove_dir_all(positive_directory).expect("remove positive export directory");
    fs::remove_dir_all(layer_directory).expect("remove expected directory");
}
