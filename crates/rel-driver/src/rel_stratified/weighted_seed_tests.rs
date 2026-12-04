use super::{
    evaluate_seeded, evaluate_seeded_closure_only, evaluate_two_seeded,
    evaluate_two_seeded_closure_only, verify_records, EvaluateOptions,
};
use ergodis_contract::weighted::WeightedResult;
use ergodis_rel_frontend::{Limits, Workspace};

#[test]
fn seeded_cost_extends_dictionary_for_downstream_reachability() {
    let source = b"def anchor = {(7)}\n\
                       def reachable(v) = exists(d: dist(v, d) and anchor(v))\n\
                       def path_count(v, n) = anchor(v) and n = count[d: dist(v, d)]\n";
    let mut workspace = Workspace::new(Limits::default()).expect("workspace");
    let mut parsed = workspace.parse(source).expect("parse");
    parsed.admit().expect("admit");
    parsed.lower().expect("lower");
    let rir = workspace.rir();
    let source_dictionary_len = rir.values().len() as u32;
    let key = rir
        .values()
        .iter()
        .position(|value| value.int == 7)
        .expect("key") as u32;
    let min_relation = rir
        .relations()
        .iter()
        .enumerate()
        .find_map(|(id, _)| (rir.name(id as u32) == b"dist").then_some(id as u32))
        .expect("dist relation");
    let reachable_relation = rir
        .relations()
        .iter()
        .enumerate()
        .find_map(|(id, _)| (rir.name(id as u32) == b"reachable").then_some(id))
        .expect("reachable relation");
    let result = WeightedResult {
        relation_counts: vec![1, 0, 0],
        tuples: vec![key],
        costs: vec![987],
    };
    let closure = evaluate_seeded(
        rir,
        source,
        &[],
        EvaluateOptions::default(),
        min_relation,
        &result,
    )
    .expect("seeded evaluation");
    let cost = closure
        .readout
        .values
        .iter()
        .find(|value| value.text == "987")
        .expect("extended integer value")
        .id;
    assert!(closure
        .rows(min_relation)
        .chunks_exact(2)
        .any(|row| row == [key, cost]));
    assert!(closure.closure[reachable_relation]
        .chunks_exact(1)
        .any(|row| row == [key]));
    verify_records(&closure).expect("seeded aggregate record replay");
    assert_eq!(closure.dictionary_base, source_dictionary_len + 1);
    assert_eq!(closure.dictionary, closure.dictionary_base + 1);
    let closure_only = evaluate_seeded_closure_only(
        rir,
        source,
        &[],
        EvaluateOptions::default(),
        min_relation,
        &result,
    )
    .expect("seeded closure-only evaluation");
    assert_eq!(closure_only.closure, closure.closure);

    let malformed = WeightedResult {
        relation_counts: vec![1, 1, 0],
        tuples: vec![key],
        costs: vec![987],
    };
    assert_eq!(
        evaluate_seeded(
            rir,
            source,
            &[],
            EvaluateOptions::default(),
            min_relation,
            &malformed,
        )
        .unwrap_err(),
        super::Error::WeightedSeed
    );
}

#[test]
fn second_seed_accepts_first_seed_cost_id_and_rejects_future_id() {
    let source = b"def anchor = {(7)}\n\
                       def used(v) = exists(d: dist(v, d) and other(v, d) and anchor(v))\n";
    let mut workspace = Workspace::new(Limits::default()).expect("workspace");
    let mut parsed = workspace.parse(source).expect("parse");
    parsed.admit().expect("admit");
    parsed.lower().expect("lower");
    let rir = workspace.rir();
    let source_len = rir.values().len() as u32;
    let key = rir
        .values()
        .iter()
        .position(|value| value.int == 7)
        .expect("key") as u32;
    let relation = |name: &[u8]| {
        rir.relations()
            .iter()
            .enumerate()
            .find_map(|(id, _)| (rir.name(id as u32) == name).then_some(id as u32))
            .expect("relation")
    };
    let first_relation = relation(b"dist");
    let second_relation = relation(b"other");
    let first = WeightedResult {
        relation_counts: vec![1, 0, 0],
        tuples: vec![key],
        costs: vec![987],
    };
    let second = WeightedResult {
        relation_counts: vec![1, 0, 0],
        tuples: vec![source_len],
        costs: vec![456],
    };
    let closure = evaluate_two_seeded(
        rir,
        source,
        &[],
        EvaluateOptions::default(),
        first_relation,
        &first,
        second_relation,
        &second,
    )
    .expect("two-seed evaluation");
    assert!(closure.closure[first_relation as usize]
        .chunks_exact(2)
        .any(|row| row == [key, source_len]));
    assert!(closure.closure[second_relation as usize]
        .chunks_exact(2)
        .any(|row| row == [source_len, source_len + 1]));
    assert_eq!(closure.dictionary_base, source_len + 2);
    verify_records(&closure).expect("two-seed record replay");

    let closure_only = evaluate_two_seeded_closure_only(
        rir,
        source,
        &[],
        EvaluateOptions::default(),
        first_relation,
        &first,
        second_relation,
        &second,
    )
    .expect("two-seed closure-only evaluation");
    assert_eq!(closure_only.closure, closure.closure);
    assert_eq!(closure_only.readout, closure.readout);
    assert_eq!(closure_only.dictionary, closure.dictionary);
    assert_eq!(closure_only.dictionary_base, closure.dictionary_base);

    let malformed_second = WeightedResult {
        relation_counts: vec![1, 0, 0],
        tuples: vec![source_len + 1],
        costs: vec![456],
    };
    assert_eq!(
        evaluate_two_seeded(
            rir,
            source,
            &[],
            EvaluateOptions::default(),
            first_relation,
            &first,
            second_relation,
            &malformed_second,
        )
        .unwrap_err(),
        super::Error::WeightedSeed
    );
}
