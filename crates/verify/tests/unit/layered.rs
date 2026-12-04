use super::*;
use ergodis_contract::datalog::{prepared_identity, PreparedRelation};
use ergodis_contract::layered::{Domain, Layer, Origin, Root, RowsRef};
use ergodis_contract::ranked::{RankedCompactError, Rejection, RANKED_ROUND_BLOCKS_SCHEMA};

use crate::ranked_fixtures as fixtures;

fn fixture<T>(run: impl FnOnce(&Statement<'_>, &Witnesses<'_>, &fixtures::FactModel) -> T) -> T {
    let model = fixtures::fact_model(4, &[2], &[1, 0, 1]);
    fixtures::with_fact_source(4, &[2], &[1, 0, 1], |source| {
        let roots: Vec<_> = source
            .relations
            .iter()
            .zip(source.facts)
            .map(|(relation, &tuples)| Root {
                arity: relation.arity,
                tuples,
            })
            .collect();
        let origins: Vec<_> = (0..roots.len())
            .map(|index| Origin::Root(index as u32))
            .collect();
        let layers = [Layer {
            relations: source.relations,
            rules: source.rules,
            origins: &origins,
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
                roots: &roots,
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
        let facts: Vec<_> = statement.roots.iter().map(|root| root.tuples).collect();
        let source = statement.layers[0].prepare(4, &facts);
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
                        cause: if bytes == 0 {
                            refusal(BudgetBound::WorkspaceBytes, Some(0), 4 * size_of::<i64>())
                        } else {
                            Cause::Ranked(Rejection::Codec(expected))
                        }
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
            origins: &[],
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
                cause: Cause::Shape
            })
        );
        let no_relations = [Layer {
            relations: &[],
            ..statement.layers[0]
        }];
        assert_eq!(
            check(
                &Statement {
                    layers: &no_relations,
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
    });
}

#[test]
fn source_admission_refusal_survives_the_layered_boundary() {
    fixture(|statement, witnesses, _| {
        let relations = [
            PreparedRelation {
                name: "",
                ..statement.layers[0].relations[0]
            },
            statement.layers[0].relations[1],
        ];
        let layers = [Layer {
            relations: &relations,
            ..statement.layers[0]
        }];
        let facts: Vec<_> = statement.roots.iter().map(|root| root.tuples).collect();
        let source = layers[0].prepare(4, &facts);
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
            + relation_bytes(checked.relations());
        let bytes = bytes + statement.layers.len() * size_of::<Relations>();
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

fn two_layers<T>(run: impl FnOnce(&Statement<'_>, &Witnesses<'_>) -> T) -> T {
    fixture(|statement, witnesses, _| {
        let second = fixtures::fact_model(4, &[], &[2, 0, 1]);
        let roots = [
            statement.roots[0],
            statement.roots[1],
            Root {
                arity: 1,
                tuples: &[],
            },
        ];
        let origins = [
            Origin::Root(2),
            Origin::Copy(RowsRef::LayerClosure {
                layer: 0,
                relation: 0,
            }),
        ];
        let layers = [
            statement.layers[0],
            Layer {
                origins: &origins,
                ..statement.layers[0]
            },
        ];
        run(
            &Statement {
                roots: &roots,
                layers: &layers,
                ..*statement
            },
            &Witnesses {
                round_blocks: &[witnesses.round_blocks[0], &second.blocks],
            },
        )
    })
}

fn input_case(
    values: &[TypedValue],
    roots: &[Root<'_>],
    origins: &[Origin<'_>],
    facts: &[&[u32]],
) -> Result<CheckedChain, LayeredRejection> {
    use ergodis_contract::ranked::{
        encode_ranked_round_blocks, RankedRunsCertificate, RankedRunsRelation, RANKED_RUNS_SCHEMA,
    };
    let names = ["a", "b", "c", "d"];
    let relations: Vec<_> = names[..origins.len()]
        .iter()
        .map(|name| PreparedRelation {
            name,
            arity: 1,
            input: true,
        })
        .collect();
    let layers = [Layer {
        relations: &relations,
        rules: &[],
        origins,
    }];
    let admitted =
        datalog::admit_prepared(&layers[0].prepare(values.len().max(1) as u32, facts)).unwrap();
    let certificate = RankedRunsCertificate {
        schema: RANKED_RUNS_SCHEMA.into(),
        source_id: admitted.source_id(),
        relations: vec![
            RankedRunsRelation {
                tuples: vec![],
                runs: vec![]
            };
            origins.len()
        ],
    };
    let proof = encode_ranked_round_blocks(&certificate, &admitted).unwrap();
    check(
        &Statement {
            values,
            roots,
            layers: &layers,
        },
        &Witnesses {
            round_blocks: &[&proof],
        },
        limits(usize::MAX),
    )
}

#[test]
fn roots_and_checked_copies_feed_two_real_layer_proofs() {
    two_layers(|statement, witnesses| {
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
            assert_eq!(checked.relations(), &vec![vec![0, 1, 2], vec![0, 1, 2]]);
            assert_eq!(checked.values(), statement.values);
        }
        let origins = [
            Origin::Root(2),
            Origin::Domain(Domain::Columns(&[(
                RowsRef::LayerClosure {
                    layer: 0,
                    relation: 0,
                },
                0,
            )])),
        ];
        let layers = [
            statement.layers[0],
            Layer {
                origins: &origins,
                ..statement.layers[1]
            },
        ];
        assert_eq!(
            check(
                &Statement {
                    layers: &layers,
                    ..*statement
                },
                witnesses,
                limits(usize::MAX)
            )
            .unwrap()
            .relations(),
            &vec![vec![0, 1, 2], vec![0, 1, 2]]
        );
    });
}

#[test]
fn copies_reject_unavailable_references_and_incompatible_targets() {
    two_layers(|statement, witnesses| {
        for reference in [
            RowsRef::Root(3),
            RowsRef::LayerClosure {
                layer: 1,
                relation: 0,
            },
            RowsRef::LayerClosure {
                layer: 2,
                relation: 0,
            },
            RowsRef::LayerClosure {
                layer: 0,
                relation: 2,
            },
        ] {
            let origins = [Origin::Root(2), Origin::Copy(reference)];
            let layers = [
                statement.layers[0],
                Layer {
                    origins: &origins,
                    ..statement.layers[1]
                },
            ];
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
                    index: 1,
                    cause: Cause::Shape
                })
            );
        }
        for target in [
            PreparedRelation {
                arity: 2,
                ..statement.layers[1].relations[1]
            },
            PreparedRelation {
                input: false,
                ..statement.layers[1].relations[1]
            },
        ] {
            let relations = [statement.layers[1].relations[0], target];
            let layers = [
                statement.layers[0],
                Layer {
                    relations: &relations,
                    ..statement.layers[1]
                },
            ];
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
                    index: 1,
                    cause: Cause::Shape
                })
            );
        }
    });
}

#[test]
fn domains_are_exact_unary_inputs_with_distinct_symbol_ids() {
    let values = [
        TypedValue::Other,
        TypedValue::Other,
        TypedValue::Integer(7),
        TypedValue::Other,
    ];
    let roots = [
        Root {
            arity: 2,
            tuples: &[3, 1, 0, 3, 3, 1],
        },
        Root {
            arity: 1,
            tuples: &[],
        },
    ];
    let origins = [
        Origin::Domain(Domain::Singleton(3)),
        Origin::Domain(Domain::Dictionary),
        Origin::Domain(Domain::Columns(&[
            (RowsRef::Root(0), 0),
            (RowsRef::Root(0), 1),
        ])),
        Origin::Domain(Domain::Columns(&[(RowsRef::Root(1), 0)])),
    ];
    let checked = input_case(
        &values,
        &roots,
        &origins,
        &[&[3], &[0, 1, 2, 3], &[0, 1, 3], &[]],
    )
    .unwrap();
    assert_eq!(
        checked.relations(),
        &vec![vec![3], vec![0, 1, 2, 3], vec![0, 1, 3], vec![]]
    );
    assert_eq!(checked.values(), &values);
    for (domain, cause) in [
        (Domain::Singleton(4), Cause::Value),
        (Domain::Columns(&[(RowsRef::Root(0), 2)]), Cause::Shape),
        (Domain::Columns(&[(RowsRef::Root(2), 0)]), Cause::Shape),
        (
            Domain::Columns(&[(
                RowsRef::LayerClosure {
                    layer: 0,
                    relation: 0,
                },
                0,
            )]),
            Cause::Shape,
        ),
    ] {
        assert_eq!(
            input_case(&values, &roots, &[Origin::Domain(domain)], &[&[]]).unwrap_err(),
            LayeredRejection { index: 0, cause }
        );
    }
}

#[test]
fn every_origin_and_root_has_valid_shape_and_dictionary_ids() {
    fixture(|statement, witnesses, _| {
        let extra = [Origin::Root(0), Origin::Root(1), Origin::Root(0)];
        let layers = [Layer {
            origins: &extra,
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
                cause: Cause::Shape
            })
        );
        for (root, cause) in [
            (
                Root {
                    arity: 0,
                    tuples: &[],
                },
                Cause::Shape,
            ),
            (
                Root {
                    arity: 5,
                    tuples: &[],
                },
                Cause::Shape,
            ),
            (
                Root {
                    arity: 2,
                    tuples: &[0],
                },
                Cause::Rows,
            ),
            (
                Root {
                    arity: 1,
                    tuples: &[4],
                },
                Cause::Value,
            ),
        ] {
            let roots = [root, statement.roots[1]];
            assert_eq!(
                check(
                    &Statement {
                        roots: &roots,
                        ..*statement
                    },
                    witnesses,
                    limits(usize::MAX)
                ),
                Err(LayeredRejection { index: 0, cause })
            );
        }
        let origins = [Origin::Copy(RowsRef::Root(0)), Origin::Root(1)];
        let layers = [Layer {
            origins: &origins,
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
                cause: Cause::Shape
            })
        );

        let relations = [
            PreparedRelation {
                input: true,
                ..statement.layers[0].relations[0]
            },
            statement.layers[0].relations[1],
        ];
        let layers = [Layer {
            relations: &relations,
            origins: &origins,
            ..statement.layers[0]
        }];
        assert!(matches!(
            check(
                &Statement {
                    layers: &layers,
                    ..*statement
                },
                witnesses,
                limits(usize::MAX)
            ),
            Err(LayeredRejection {
                cause: Cause::Ranked(Rejection::Admission(AdmissionRefusal::Source(
                    datalog::SourceRefusal {
                        requirement: datalog::SourceRequirement::HeadNotInput,
                        ..
                    }
                ))),
                ..
            })
        ));
        let values = [
            TypedValue::Other,
            TypedValue::Integer(7),
            TypedValue::Integer(7),
            TypedValue::Other,
        ];
        assert_eq!(
            check(
                &Statement {
                    values: &values,
                    ..*statement
                },
                witnesses,
                limits(usize::MAX)
            ),
            Err(LayeredRejection {
                index: 0,
                cause: Cause::Value
            })
        );
    });
}

#[test]
fn empty_dictionary_is_padding_only_and_never_a_value() {
    let checked = input_case(
        &[],
        &[],
        &[
            Origin::Domain(Domain::Dictionary),
            Origin::Domain(Domain::Columns(&[])),
        ],
        &[&[], &[]],
    )
    .unwrap();
    assert!(checked.values().is_empty());
    assert_eq!(
        checked.relations(),
        &vec![Vec::<u32>::new(), Vec::<u32>::new()]
    );
    assert_eq!(
        input_case(
            &[],
            &[Root {
                arity: 1,
                tuples: &[0]
            }],
            &[Origin::Root(0)],
            &[&[]]
        ),
        Err(LayeredRejection {
            index: 0,
            cause: Cause::Value
        })
    );
    assert_eq!(
        input_case(&[], &[], &[Origin::Domain(Domain::Singleton(0))], &[&[]]),
        Err(LayeredRejection {
            index: 0,
            cause: Cause::Value
        })
    );
    fixtures::with_fact_source(1, &[], &[], |source| {
        let model = fixtures::fact_model(1, &[], &[]);
        let roots = [Root {
            arity: 1,
            tuples: &[],
        }; 2];
        for head_constant in [false, true] {
            let constant = [datalog::Slot::Constant(0)];
            let head = if head_constant {
                datalog::PreparedAtom {
                    slots: &constant,
                    ..source.rules[0].head
                }
            } else {
                source.rules[0].head
            };
            let body = [if head_constant {
                source.rules[0].body[0]
            } else {
                datalog::PreparedAtom {
                    slots: &constant,
                    ..source.rules[0].body[0]
                }
            }];
            let rules = [datalog::PreparedRule {
                head,
                body: &body,
                ..source.rules[0]
            }];
            let layers = [Layer {
                relations: source.relations,
                rules: &rules,
                origins: &[Origin::Root(0), Origin::Root(1)],
            }];
            assert_eq!(
                check(
                    &Statement {
                        values: &[],
                        roots: &roots,
                        layers: &layers
                    },
                    &Witnesses {
                        round_blocks: &[&model.blocks]
                    },
                    limits(usize::MAX)
                ),
                Err(LayeredRejection {
                    index: 0,
                    cause: Cause::Value
                })
            );
        }
    });
}

#[test]
fn root_and_column_scans_allocate_nothing_after_setup() {
    fixture(|statement, _, _| {
        let mut seen = [false; 4];
        let (_, allocations) = ergodis_test_alloc::counted(|| {
            for _ in 0..32 {
                validate_roots(statement.roots, statement.values.len()).unwrap();
                mark_columns(
                    &[(RowsRef::Root(0), 0), (RowsRef::Root(1), 0)],
                    statement,
                    &[],
                    &mut seen,
                )
                .unwrap();
            }
        });
        assert_eq!(allocations, 0);
        assert_eq!(seen, [true, true, true, false]);
    });
}

fn relation_bytes(relations: &Relations) -> usize {
    relations.capacity() * size_of::<Vec<u32>>()
        + relations
            .iter()
            .map(|rows| rows.capacity() * size_of::<u32>())
            .sum::<usize>()
}

#[test]
fn predecessor_results_stay_charged_through_later_checks() {
    let first_bytes = fixture(|statement, witnesses, _| {
        relation_bytes(
            check(statement, witnesses, limits(usize::MAX))
                .unwrap()
                .relations(),
        )
    });
    two_layers(|statement, witnesses| {
        let final_rows = check(statement, witnesses, limits(usize::MAX)).unwrap();
        let peak = first_bytes
            + relation_bytes(final_rows.relations())
            + final_rows.values.capacity() * size_of::<TypedValue>()
            + statement.layers.len() * size_of::<Relations>();
        assert!(check(statement, witnesses, limits(peak)).is_ok());
        assert!(
            matches!(check(statement, witnesses, limits(peak - 1)), Err(LayeredRejection { index: 1, cause: Cause::Budget(BudgetRefusal { bound: BudgetBound::WorkspaceBytes, observed, .. }) }) if observed == peak as u64)
        );
    });
}

#[test]
fn column_bitmap_is_charged_only_while_it_is_live() {
    fixture(|statement, _, _| {
        let domain = Domain::Columns(&[(RowsRef::Root(0), 0), (RowsRef::Root(1), 0)]);
        let output_bytes = statement.values.len() * size_of::<u32>();
        let peak = output_bytes + statement.values.len() * size_of::<bool>();
        let mut bytes = Bytes {
            used: 0,
            limit: peak,
        };
        let output = domain_rows(domain, statement, &[], &mut bytes).unwrap();
        assert_eq!(output, [0, 1, 2]);
        assert_eq!(bytes.used, output.capacity() * size_of::<u32>());
        let mut bytes = Bytes {
            used: 0,
            limit: peak - 1,
        };
        assert!(
            matches!(domain_rows(domain, statement, &[], &mut bytes), Err(Cause::Budget(BudgetRefusal { bound: BudgetBound::WorkspaceBytes, observed, .. })) if observed == peak as u64)
        );
    });
}
