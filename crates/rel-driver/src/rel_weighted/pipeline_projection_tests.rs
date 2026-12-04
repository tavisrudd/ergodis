use super::{
    filtered_downstream_rir, predecessor_closure, project, project_for_pipeline,
    project_pair_for_pipeline, project_second_stage, TypedValue, VALUE_INT,
};
use ergodis_contract::weighted::WeightedResult;
use ergodis_rel_frontend::lower::recognize_pairs;
use ergodis_rel_frontend::{Limits, Workspace};

fn lower(source: &str) -> ergodis_rel_frontend::lower::Rir {
    let bytes = source.as_bytes();
    let mut workspace = Workspace::new(Limits::default()).expect("workspace");
    let mut parsed = workspace.parse(bytes).expect("parse");
    parsed.admit().expect("admit");
    parsed.lower().expect("lower");
    workspace.rir().clone()
}

#[test]
fn downstream_min_consumer_is_retained_for_pipeline() {
    let source = "def seed = {(1, 0)}\n\
                      def edge = {(1, 2, 1)}\n\
                      def candidate(v, c) = seed(v, c) or exists(u, a, w: dist(u, a) and edge(u, v, w) and c = a + w)\n\
                      def dist(v, d) = d = min[c: candidate(v, c)]\n\
                      def reachable(v) = exists(d: dist(v, d))\n";
    let bytes = source.as_bytes();
    let rir = lower(source);
    assert!(project(&rir, bytes).is_err());

    let projection = project_for_pipeline(&rir, bytes).expect("pipeline projection");
    let filtered = filtered_downstream_rir(&rir, &projection.pair);
    assert_eq!(filtered.relations().len(), rir.relations().len());
    assert_eq!(filtered.values(), rir.values());
    assert!(filtered.rules().iter().all(|rule| {
        ![
            projection.pair.candidate_relation,
            projection.pair.min_relation,
        ]
        .contains(&filtered.literals()[rule.head as usize].relation)
    }));
    assert!(filtered
        .facts()
        .iter()
        .all(|fact| fact.relation != projection.pair.candidate_relation
            && fact.relation != projection.pair.min_relation));
    assert!(filtered.rules().iter().any(|rule| {
        let head = filtered.literals()[rule.head as usize];
        filtered.name(head.relation) == b"reachable"
    }));
}

#[test]
fn weighted_predecessor_that_reads_min_is_still_refused() {
    let source = "def seed = {(1, 0)}\n\
                      def edge = {(1, 2, 1)}\n\
                      def candidate(v, c) = seed(v, c) or exists(u, a, w: dist(u, a) and edge(u, v, w) and c = a + w)\n\
                      def dist(v, d) = d = min[c: candidate(v, c)]\n";
    let mut source_with_predecessor = source.to_owned();
    source_with_predecessor.push_str("def prior(v, d) = dist(v, d)\n");
    let rir = lower(&source_with_predecessor);
    let pair = super::recognize(&rir)
        .expect("recognized pair")
        .expect("weighted pair");
    let prior = rir
        .relations()
        .iter()
        .enumerate()
        .position(|(relation, _)| rir.name(relation as u32) == b"prior")
        .expect("prior relation");
    let mut direct_relations = vec![false; rir.relations().len()];
    direct_relations[prior] = true;
    assert!(predecessor_closure(
        &rir,
        &pair,
        &direct_relations,
        source_with_predecessor.as_bytes(),
        false,
        true,
        None,
    )
    .is_err());
    assert!(project_for_pipeline(&rir, source_with_predecessor.as_bytes()).is_ok());
}

#[test]
fn second_stage_freezes_prior_costs_and_binds_them_into_source() {
    let source = "def seed_a = {(1, 0)}\n\
                      def edge_a = {(1, 2, 4); (2, 3, 2)}\n\
                      def candidate_a(v, c) = seed_a(v, c) or exists(u, a, w: dist_a(u, a) and edge_a(u, v, w) and c = a + w)\n\
                      def dist_a(v, d) = d = min[c: candidate_a(v, c)]\n\
                      def seed_b = {(1, 0)}\n\
                      def edge_b = {(1, 2, 1); (2, 3, 1)}\n\
                      def candidate_b(v, c) = seed_b(v, c) or exists(u, a, w, p: dist_b(u, a) and edge_b(u, v, w) and dist_a(v, p) and c = a + w + p)\n\
                      def dist_b(v, d) = d = min[c: candidate_b(v, c)]\n\
                      def reachable(v) = exists(d: dist_b(v, d))\n";
    let rir = lower(source);
    let pairs = recognize_pairs(&rir).expect("pairs");
    assert_eq!(pairs.len(), 2);
    let stage_a = project_pair_for_pipeline(&rir, source.as_bytes(), &pairs[0]).expect("stage A");
    let value_id = |integer: i64| {
        rir.values()
            .iter()
            .position(|value| value.kind == VALUE_INT && value.int == integer)
            .expect("source integer") as u32
    };
    let mut relation_counts = vec![0; stage_a.source.relations.len()];
    relation_counts[0] = 3;
    let prior = WeightedResult {
        relation_counts,
        tuples: vec![value_id(1), value_id(2), value_id(3)],
        costs: vec![0, 4, 6],
    };
    assert!(!rir
        .values()
        .iter()
        .any(|value| value.kind == VALUE_INT && value.int == 6));
    let stage_b = project_second_stage(
        &rir,
        source.as_bytes(),
        &pairs[1],
        pairs[0].min_relation,
        &prior,
    )
    .expect("stage B");
    assert!(stage_b.rir_relations[1..].contains(&pairs[0].min_relation));
    assert!(stage_b.source.values.contains(&TypedValue::Integer(6)));
    let mut changed = prior.clone();
    changed.costs[2] = 7;
    let changed_b = project_second_stage(
        &rir,
        source.as_bytes(),
        &pairs[1],
        pairs[0].min_relation,
        &changed,
    )
    .expect("changed stage B");
    assert_ne!(stage_b.source.source_id, changed_b.source.source_id);
    assert_ne!(stage_a.source.source_id, stage_b.source.source_id);
}

#[test]
fn second_stage_appends_novel_cost_ids_in_prior_row_order() {
    let source = "def seed_a = {(1, 0)}\n\
                      def edge_a = {(1, 2, 1); (2, 4, 9); (1, 3, 1); (3, 5, 5)}\n\
                      def candidate_a(v, c) = seed_a(v, c) or exists(u, a, w: dist_a(u, a) and edge_a(u, v, w) and c = a + w)\n\
                      def dist_a(v, d) = d = min[c: candidate_a(v, c)]\n\
                      def seed_b = {(1, 0)}\n\
                      def edge_b = {(1, 2, 1)}\n\
                      def candidate_b(v, c) = seed_b(v, c) or exists(u, a, w, p: dist_b(u, a) and edge_b(u, v, w) and dist_a(v, p) and c = a + w + p)\n\
                      def dist_b(v, d) = d = min[c: candidate_b(v, c)]\n";
    let rir = lower(source);
    let pairs = recognize_pairs(&rir).expect("pairs");
    let upstream =
        project_pair_for_pipeline(&rir, source.as_bytes(), &pairs[0]).expect("stage A projection");
    let mut relation_counts = vec![0; upstream.source.relations.len()];
    relation_counts[0] = 5;
    let value_id = |integer: i64| {
        rir.values()
            .iter()
            .position(|value| value.kind == VALUE_INT && value.int == integer)
            .expect("source integer") as u32
    };
    let mut rows = [(1, 0), (2, 1), (4, 10), (3, 1), (5, 6)]
        .map(|(key, cost)| (value_id(key), cost))
        .to_vec();
    rows.sort_unstable_by_key(|&(key, _)| key);
    let prior = WeightedResult {
        relation_counts,
        tuples: rows.iter().map(|&(key, _)| key).collect(),
        costs: rows.iter().map(|&(_, cost)| cost).collect(),
    };
    let projected = project_second_stage(
        &rir,
        source.as_bytes(),
        &pairs[1],
        pairs[0].min_relation,
        &prior,
    )
    .expect("stage B projection");
    assert_eq!(
        &projected.source.values[rir.domain() as usize..],
        &[TypedValue::Integer(10), TypedValue::Integer(6)]
    );
}
