use super::*;
use crate::datalog_store::SHIFTED_KEYS;

use crate::ranked_fixtures as fixtures;
pub(super) use ergodis_test_alloc::HotLoopAllocationGuard as SourceInsertionGuard;

#[test]
fn compact_source_facts_bind_declared_slots_without_shifts_or_allocations() {
    for (domain, size) in [(65_537, 512), (16, 2)] {
        let model = fixtures::fact_model(
            domain,
            &(0..size).collect::<Vec<_>>(),
            &(size..2 * size).collect::<Vec<_>>(),
        );
        let expected = check_admitted_bounded(&model.admitted, &model.ordinary, 65_536).unwrap();
        for blocks in [false, true] {
            SHIFTED_KEYS.with(|count| count.set(0));
            let (_, events) = ergodis_test_alloc::measure_allocations(|| {
                for _ in 0..4 {
                    let actual = if blocks {
                        check_round_blocks_admitted_bounded(&model.admitted, &model.blocks, 65_536)
                    } else {
                        check_runs_admitted_bounded(&model.admitted, &model.runs, 65_536)
                    };
                    assert_eq!(actual.unwrap(), expected);
                }
            });
            assert_eq!(SHIFTED_KEYS.with(std::cell::Cell::get), 0);
            assert_eq!(events.allocations + events.reallocations, 0);
        }
    }
}

#[test]
fn compact_sparse_models_match_ordinary_rows_refusals_and_record_replay() {
    use proptest::{
        collection::btree_set,
        strategy::{Strategy, ValueTree},
        test_runner::TestRunner,
    };
    let strategy = (btree_set(0u32..2048, 0..80), btree_set(0u32..2048, 0..80));
    let mut runner = TestRunner::deterministic();
    for _ in 0..128 {
        let (facts, seed) = strategy.new_tree(&mut runner).unwrap().current();
        let model = fixtures::fact_model(
            65_537,
            &facts.into_iter().rev().collect::<Vec<_>>(),
            &seed.into_iter().collect::<Vec<_>>(),
        );
        let expected = check_admitted_bounded(&model.admitted, &model.ordinary, 65_536).unwrap();
        assert_eq!(
            check_runs_admitted_bounded(&model.admitted, &model.runs, 65_536).unwrap(),
            expected
        );
        assert_eq!(
            check_round_blocks_admitted_bounded(&model.admitted, &model.blocks, 65_536).unwrap(),
            expected
        );
        let source = Source::Prepared(&model.prepared);
        let runs = check_runs_recorded(source, &model.runs, 65_536).unwrap();
        let blocks = check_round_blocks_recorded(source, &model.blocks, 65_536).unwrap();
        assert_eq!(runs.relations(), &expected);
        assert_eq!(blocks.relations(), &expected);
        assert_eq!(
            datalog_record::replay_ranked_runs(source, &model.runs, runs.record(), 65_536)
                .unwrap()
                .record(),
            runs.record()
        );
        assert_eq!(
            datalog_record::replay_round_blocks(source, &model.blocks, blocks.record(), 65_536)
                .unwrap()
                .record(),
            blocks.record()
        );
        if let Some(fact) = model
            .admitted
            .facts()
            .iter()
            .find(|fact| fact.relation == 0)
        {
            let tuple = model.admitted.tuple(fact).to_vec();
            let mut ordinary = model.ordinary;
            let mut runs = model.runs;
            ordinary.relations[0].tuples = tuple.clone();
            ordinary.relations[0].ranks = vec![1];
            runs.relations[0].tuples = tuple;
            runs.relations[0].runs = vec![ergodis_contract::ranked::RankRun { rank: 1, count: 1 }];
            let blocks =
                ergodis_contract::ranked::encode_ranked_round_blocks(&runs, &model.admitted)
                    .unwrap();
            let expected = check_admitted_bounded(&model.admitted, &ordinary, 65_536).unwrap_err();
            assert_eq!(expected, Rejection::Duplicate(0, 0));
            assert_eq!(
                check_runs_admitted_bounded(&model.admitted, &runs, 65_536).unwrap_err(),
                expected
            );
            assert_eq!(
                check_round_blocks_admitted_bounded(&model.admitted, &blocks, 65_536).unwrap_err(),
                expected
            );
            assert_eq!(
                check_runs_recorded(source, &runs, 65_536).unwrap_err(),
                expected
            );
            assert_eq!(
                check_round_blocks_recorded(source, &blocks, 65_536).unwrap_err(),
                expected
            );
        }
    }
}
