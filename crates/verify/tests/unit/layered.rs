use super::*;
use ergodis_contract::datalog::{
    prepared_identity, PreparedRelation, SourceObject, SourceRefusal, SourceRequirement,
};
use ergodis_contract::layered::Layer;
use ergodis_contract::ranked::{RankedCompactError, Rejection, RANKED_ROUND_BLOCKS_SCHEMA};

use crate::ranked_fixtures as fixtures;

fn fixture<T>(run: impl FnOnce(&Statement<'_>, &Witnesses<'_>, &fixtures::FactModel) -> T) -> T {
    let model = fixtures::fact_model(4, &[2], &[1, 0, 1]);
    fixtures::with_fact_source(4, &[2], &[1, 0, 1], |source| {
        let layers = [Layer {
            relations: source.relations,
            rules: source.rules,
            facts: source.facts,
        }];
        let values = [
            TypedValue::Other,
            TypedValue::Integer(7),
            TypedValue::Other,
            TypedValue::Other,
        ];
        run(
            &Statement {
                values: &values,
                layers: &layers,
            },
            &Witnesses {
                round_blocks: &[&model.blocks],
            },
            &model,
        )
    })
}

fn limits(bytes: usize) -> Limits {
    Limits {
        bytes,
        direct_limit: 65_536,
    }
}

#[test]
fn real_blocks_check_the_typed_source_with_canonical_identity() {
    fixture(|statement, witnesses, model| {
        let source = statement.layers[0].prepare(4);
        let admitted = datalog::admit_prepared(&source).unwrap();
        assert_eq!(admitted.source_id(), prepared_identity(&model.prepared));
        assert_eq!(admitted.source_id(), model.admitted.source_id());
        assert_eq!(
            ergodis_contract::ranked::encode_ranked_round_blocks(&model.runs, &admitted).unwrap(),
            model.blocks
        );
        let expected = ranked::check_admitted_bounded(&admitted, &model.ordinary, 65_536).unwrap();
        assert_eq!(expected, vec![vec![2, 0, 1], vec![0, 1]]);
        for direct_limit in [0, u64::MAX] {
            let checked = check(
                statement,
                witnesses,
                Limits {
                    direct_limit,
                    ..limits(usize::MAX)
                },
            )
            .unwrap();
            assert_eq!(checked.relations(), &expected);
            assert_eq!(checked.values(), statement.values);
        }
    });
}

#[test]
fn bad_header_and_source_keep_compact_refusal_causes() {
    fixture(|statement, _, model| {
        for (offset, expected) in [
            (0, RankedCompactError::Schema),
            (
                RANKED_ROUND_BLOCKS_SCHEMA.len() + 1,
                RankedCompactError::Binding,
            ),
        ] {
            let mut proof = model.blocks.clone();
            proof[offset] ^= 1;
            for bytes in [0, usize::MAX] {
                assert_eq!(
                    check(
                        statement,
                        &Witnesses {
                            round_blocks: &[&proof]
                        },
                        limits(bytes)
                    ),
                    Err(LayeredRejection {
                        index: 0,
                        cause: Cause::Ranked(Rejection::Codec(expected))
                    })
                );
            }
        }
        let changed = Statement {
            values: &[TypedValue::Other; 5],
            ..*statement
        };
        assert_eq!(
            check(
                &changed,
                &Witnesses {
                    round_blocks: &[&model.blocks]
                },
                limits(usize::MAX)
            ),
            Err(LayeredRejection {
                index: 0,
                cause: Cause::Ranked(Rejection::Codec(RankedCompactError::Binding))
            })
        );
    });
}

#[test]
fn counts_and_prepared_shape_are_refused_before_proof_checking() {
    fixture(|statement, witnesses, _| {
        for proofs in [&[][..], &[&[][..], &[][..]][..]] {
            assert_eq!(
                check(
                    statement,
                    &Witnesses {
                        round_blocks: proofs
                    },
                    limits(usize::MAX)
                ),
                Err(LayeredRejection {
                    index: 0,
                    cause: Cause::Shape
                })
            );
        }
        for layers in [&[][..], &[statement.layers[0], statement.layers[0]][..]] {
            assert_eq!(
                check(
                    &Statement {
                        layers,
                        ..*statement
                    },
                    witnesses,
                    limits(usize::MAX)
                ),
                Err(LayeredRejection {
                    index: 0,
                    cause: Cause::Shape
                })
            );
        }
        let layers = [Layer {
            facts: &[],
            ..statement.layers[0]
        }];
        assert_eq!(
            check(
                &Statement {
                    layers: &layers,
                    ..*statement
                },
                witnesses,
                limits(usize::MAX)
            ),
            Err(LayeredRejection {
                index: 0,
                cause: Cause::Ranked(Rejection::Admission(AdmissionRefusal::Source(
                    SourceRefusal {
                        object: SourceObject::PreparedSource,
                        requirement: SourceRequirement::FactCountMatchesRelations,
                    }
                )))
            })
        );
        let no_relations = [Layer {
            relations: &[],
            ..statement.layers[0]
        }];
        let malformed = Statement {
            layers: &no_relations,
            ..*statement
        };
        let expected = AdmissionRefusal::from(
            datalog::admit_prepared(&no_relations[0].prepare(4)).unwrap_err(),
        );
        assert_eq!(
            check(&malformed, witnesses, limits(usize::MAX)),
            Err(LayeredRejection {
                index: 0,
                cause: Cause::Ranked(Rejection::Admission(expected))
            })
        );
    });
}

#[test]
fn source_admission_refusal_survives_the_layered_boundary() {
    fixture(|statement, witnesses, _| {
        let relations = [
            PreparedRelation {
                arity: 0,
                ..statement.layers[0].relations[0]
            },
            statement.layers[0].relations[1],
        ];
        let layers = [Layer {
            relations: &relations,
            ..statement.layers[0]
        }];
        let source = layers[0].prepare(4);
        let expected = AdmissionRefusal::from(datalog::admit_prepared(&source).unwrap_err());
        assert!(matches!(expected, AdmissionRefusal::Source(_)));
        assert_eq!(
            check(
                &Statement {
                    layers: &layers,
                    ..*statement
                },
                witnesses,
                limits(usize::MAX)
            ),
            Err(LayeredRejection {
                index: 0,
                cause: Cause::Ranked(Rejection::Admission(expected))
            })
        );
    });
}

#[test]
fn byte_limit_covers_actual_retained_capacities() {
    fixture(|statement, witnesses, _| {
        let checked = check(statement, witnesses, limits(usize::MAX)).unwrap();
        let bytes = checked.values.capacity() * size_of::<TypedValue>()
            + checked.relations.capacity() * size_of::<Vec<u32>>()
            + checked
                .relations
                .iter()
                .map(|rows| rows.capacity() * size_of::<u32>())
                .sum::<usize>();
        assert!(check(statement, witnesses, limits(bytes)).is_ok());
        let refused = check(statement, witnesses, limits(bytes - 1)).unwrap_err();
        assert_eq!(refused.index, 0);
        assert!(matches!(refused.cause, Cause::Budget(BudgetRefusal {
            bound: BudgetBound::WorkspaceBytes, object: BudgetObject::Workspace,
            limit: Some(limit), observed, unit: BudgetUnit::Bytes, round: None, knob: None,
        }) if limit == (bytes - 1) as u64 && observed > limit));
    });
}

#[test]
fn byte_preflight_and_reservation_failure_are_structured() {
    let mut bytes = Bytes { used: 0, limit: 8 };
    let (refused, allocations) = ergodis_test_alloc::counted(|| bytes.reserve::<u32>(3));
    assert_eq!(allocations, 0);
    assert_eq!(
        refused,
        Err(refusal(BudgetBound::WorkspaceBytes, Some(8), 12))
    );
    assert_eq!(bytes.used, 0);
    bytes.limit = usize::MAX;
    assert_eq!(
        bytes.reserve::<u8>(usize::MAX),
        Err(refusal(
            BudgetBound::Reservation,
            Some(usize::MAX),
            usize::MAX
        ))
    );
    assert_eq!(bytes.used, 0);
    assert_eq!(
        bytes.capacity_bytes::<u128>(usize::MAX),
        Err(refusal(
            BudgetBound::WorkspaceBytes,
            Some(usize::MAX),
            usize::MAX
        ))
    );
}
