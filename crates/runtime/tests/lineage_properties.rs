//! Generated-catalogue properties for the fork-depth lineage readout.
//!
//! `lineage_queries.rs` drives one fixed real-record fixture — a complete binary
//! fork tree of a single root — against a Python oracle. These properties
//! generate catalogues instead: multiple roots, so unreachable runs really occur;
//! fork boundaries anywhere inside the parent run, not only at its latest update;
//! and run identities whose sorted order deliberately differs from their creation
//! order, which is what the readout's index mapping and its `n²` value offset
//! have to get right.

use ergodis_contract::SearchMode;
use ergodis_runtime::lineage::LineageReadout;
use ergodis_runtime::run_record::{ContentRef, ReferenceKind, RunId, RunRecord, RunSpec};
use proptest::prelude::*;
use std::collections::VecDeque;
use uuid::Uuid;

/// Distinct, deliberately unsorted leading identity bytes, so that for every run
/// count the readout's sorted order differs from the creation order.
const SCRAMBLE: [u8; 16] = [
    200, 10, 150, 90, 240, 30, 120, 60, 180, 5, 210, 45, 135, 75, 225, 15,
];

/// A valid UUIDv7 run identity whose ordering is a permutation of the seed, so
/// the readout's sorted run order is not the order the records were created in.
fn run_id(seed: u8) -> RunId {
    let mut bytes = [seed; 16];
    bytes[0] = 1;
    bytes[1] = SCRAMBLE[usize::from(seed) % SCRAMBLE.len()];
    bytes[6] = 0x70 | (seed & 0x0f);
    bytes[8] = 0x80 | (seed & 0x3f);
    RunId::new(Uuid::from_bytes(bytes)).unwrap()
}

fn reference(kind: ReferenceKind, payload: &[u8]) -> ContentRef {
    ContentRef::new(kind, "json", payload).unwrap()
}

fn spec() -> RunSpec {
    RunSpec::new(
        SearchMode::ProofGenerating,
        reference(ReferenceKind::Model, b"model"),
        reference(ReferenceKind::Query, b"query"),
        reference(ReferenceKind::Representation, b"representation"),
        reference(ReferenceKind::Semantics, b"semantics"),
        vec![],
    )
    .unwrap()
}

/// One generated catalogue, with the fork edges and run order it should imply.
struct Catalogue {
    records: Vec<RunRecord>,
    /// Fork edges as (parent seed, child seed); each run has at most one.
    edges: Vec<(u8, u8)>,
    /// Run seeds in the order `LineageReadout` reports them, which is sorted by
    /// run identity.
    order: Vec<u8>,
}

impl Catalogue {
    fn position(&self, seed: u8) -> usize {
        self.order.iter().position(|&s| s == seed).unwrap()
    }
}

/// Per run: where it forks from, if anywhere, and how many updates it carries.
type Plan = Vec<(Option<(prop::sample::Index, prop::sample::Index)>, usize)>;

/// Two to eight runs; each is a fresh root or a fork from an arbitrary boundary
/// of an earlier run, and carries up to four chained updates.
fn plan() -> impl Strategy<Value = Plan> {
    proptest::collection::vec(
        (
            proptest::option::weighted(
                0.85,
                (any::<prop::sample::Index>(), any::<prop::sample::Index>()),
            ),
            0usize..5,
        ),
        2..9,
    )
}

fn build(plan: &Plan) -> Catalogue {
    let spec = spec();
    let mut per_run: Vec<Vec<RunRecord>> = Vec::new();
    let mut records = Vec::new();
    let mut edges = Vec::new();
    for (index, (parent, updates)) in plan.iter().enumerate() {
        let seed = index as u8;
        let state = reference(ReferenceKind::SourceState, &[seed, 0]);
        // The first run has no earlier run to fork from, so it is always a root.
        let first = match parent.filter(|_| index > 0) {
            None => RunRecord::start(run_id(seed), &spec, state, None, vec![]).unwrap(),
            Some((which, boundary)) => {
                let source = which.index(index);
                let run = &per_run[source];
                let at = &run[boundary.index(run.len())];
                edges.push((source as u8, seed));
                RunRecord::fork(run_id(seed), at, &spec, state, None, vec![]).unwrap()
            }
        };
        let mut chain = vec![first];
        for step in 0..*updates {
            let next = RunRecord::update(
                chain.last().unwrap(),
                reference(ReferenceKind::SourceState, &[seed, step as u8 + 1]),
                reference(ReferenceKind::Event, &[seed, step as u8]),
                None,
                vec![],
            )
            .unwrap();
            chain.push(next);
        }
        records.extend(chain.iter().cloned());
        per_run.push(chain);
    }
    let mut order: Vec<u8> = (0..plan.len() as u8).collect();
    order.sort_by_key(|&seed| run_id(seed));
    Catalogue {
        records,
        edges,
        order,
    }
}

/// Minimum fork-edge distance from one origin, over run seeds.
fn breadth_first(runs: usize, edges: &[(u8, u8)], origin: u8) -> Vec<Option<u32>> {
    let mut depth = vec![None; runs];
    depth[usize::from(origin)] = Some(0);
    let mut frontier = VecDeque::from([origin]);
    while let Some(run) = frontier.pop_front() {
        let reached = depth[usize::from(run)].unwrap();
        for &(from, to) in edges {
            if from == run && depth[usize::from(to)].is_none() {
                depth[usize::from(to)] = Some(reached + 1);
                frontier.push_back(to);
            }
        }
    }
    depth
}

/// The readout's depths, keyed back to the run seed they belong to.
fn depths_by_seed(
    catalogue: &Catalogue,
    readout: &ergodis_runtime::lineage::Readout,
) -> Vec<Option<u32>> {
    (0..catalogue.order.len())
        .map(|seed| readout.depths[catalogue.position(seed as u8)].forks)
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 96, ..ProptestConfig::default() })]

    /// Every reported depth is the minimum number of fork edges from the origin,
    /// and exactly the runs no fork path reaches report `None`. The readout's run
    /// order is the sorted run identity order, not the creation order.
    #[test]
    fn fork_depth_matches_breadth_first_search(
        plan in plan(),
        origin in any::<prop::sample::Index>(),
    ) {
        let catalogue = build(&plan);
        let runs = plan.len();
        let origin = origin.index(runs) as u8;
        let query = LineageReadout::new(&catalogue.records, run_id(origin), 8).unwrap();
        let readout = query.readout();

        prop_assert_eq!(readout.depths.len(), runs);
        for (position, seed) in catalogue.order.iter().enumerate() {
            prop_assert_eq!(&readout.depths[position].run, &run_id(*seed).to_string());
        }
        prop_assert_eq!(
            depths_by_seed(&catalogue, &readout),
            breadth_first(runs, &catalogue.edges, origin)
        );
        query.verify_readout(&readout).unwrap();
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    /// Adding an origin and then removing it again restores the depths exactly,
    /// and the retained query's revision counter advances by one per accepted
    /// call and not at all for a rejected one.
    #[test]
    fn origin_toggle_round_trips_and_consumes_exactly_two_revisions(
        plan in plan(),
        origin in any::<prop::sample::Index>(),
        other in any::<prop::sample::Index>(),
    ) {
        let catalogue = build(&plan);
        let runs = plan.len();
        let origin = origin.index(runs) as u8;
        // Any run but the origin still has infinity in its depth input slot.
        let toggled = {
            let choices: Vec<u8> = (0..runs as u8).filter(|&seed| seed != origin).collect();
            choices[other.index(choices.len())]
        };
        let mut query = LineageReadout::new(&catalogue.records, run_id(origin), 8).unwrap();
        let before = query.readout();
        prop_assert_eq!(query.sequence(), 0);

        // Rejected calls: a stale expected sequence, and a run outside the
        // catalogue. Neither consumes a revision.
        prop_assert!(query.set_origin(7, run_id(toggled), true).is_err());
        prop_assert!(query.set_origin(query.sequence(), run_id(200), true).is_err());
        prop_assert_eq!(query.sequence(), 0);
        prop_assert_eq!(&query.readout().depths, &before.depths);

        let added = query.set_origin(query.sequence(), run_id(toggled), true).unwrap();
        prop_assert_eq!(query.sequence(), 1);
        // Adding an origin only ever improves depths, and zeroes the one added.
        let gained = depths_by_seed(&catalogue, &added);
        let base = depths_by_seed(&catalogue, &before);
        prop_assert_eq!(gained[usize::from(toggled)], Some(0));
        for (now, then) in gained.iter().zip(&base) {
            if let Some(then) = then {
                prop_assert!(now.is_some_and(|now| now <= *then));
            }
        }

        let restored = query.set_origin(query.sequence(), run_id(toggled), false).unwrap();
        prop_assert_eq!(query.sequence(), 2);
        prop_assert_eq!(&restored.depths, &before.depths);
        query.verify_readout(&restored).unwrap();
    }
}
