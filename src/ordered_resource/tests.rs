use super::*;

#[test]
fn front_operations_refuse_resources_outside_the_supplied_monoid() {
    let large = CappedAdditiveMonoid::new([2]).unwrap();
    let small = CappedAdditiveMonoid::new([1]).unwrap();
    let invalid = ParetoFront::new(&large, [2]).unwrap();
    let identity = ParetoFront::identity(&small).unwrap();
    let empty = ParetoFront::new(&small, []).unwrap();
    for valid in [&identity, &empty] {
        for (left, right) in [(&invalid, valid), (valid, &invalid)] {
            let result = std::panic::catch_unwind(|| left.compose(&small, right));
            assert!(result.is_ok(), "invalid fronts must not reach arithmetic");
            assert_eq!(
                result.unwrap(),
                Err(OrderedResourceError::Element { element: 2 })
            );
            assert_eq!(
                left.choice(&small, right),
                Err(OrderedResourceError::Element { element: 2 })
            );
        }
    }
    assert_eq!(
        invalid.admits(&small, 0),
        Err(OrderedResourceError::Element { element: 2 })
    );

    let invalid = WitnessedParetoFront::new(
        &large,
        [ParetoWitness {
            resource: 2,
            witness: 7,
        }],
    )
    .unwrap();
    let identity = WitnessedParetoFront::new(
        &small,
        [ParetoWitness {
            resource: 0,
            witness: 0,
        }],
    )
    .unwrap();
    for (left, right) in [(&invalid, &identity), (&identity, &invalid)] {
        assert_eq!(
            left.choice(&small, right),
            Err(OrderedResourceError::Element { element: 2 })
        );
    }
}

#[test]
fn workspace_operations_refuse_invalid_fronts_before_mutation() {
    let large = CappedAdditiveMonoid::new([2]).unwrap();
    let small = CappedAdditiveMonoid::new([1]).unwrap();
    let invalid = ParetoFront::new(&large, [2]).unwrap();
    let identity = ParetoFront::identity(&small).unwrap();
    let mut workspace = ParetoWorkspace::with_capacity(2);
    workspace.elements.push(1);
    for (left, right) in [(&invalid, &identity), (&identity, &invalid)] {
        assert_eq!(
            workspace.compose(&small, left, right),
            Err(OrderedResourceError::Element { element: 2 })
        );
        assert_eq!(workspace.elements, [1]);
        assert_eq!(
            workspace.choice(&small, left, right),
            Err(OrderedResourceError::Element { element: 2 })
        );
        assert_eq!(workspace.elements, [1]);
    }

    let invalid = WitnessedParetoFront::new(
        &large,
        [ParetoWitness {
            resource: 2,
            witness: 7,
        }],
    )
    .unwrap();
    let identity = WitnessedParetoFront::new(
        &small,
        [ParetoWitness {
            resource: 0,
            witness: 0,
        }],
    )
    .unwrap();
    let mut workspace = WitnessedParetoWorkspace::with_capacity(2);
    let sentinel = ParetoWitness {
        resource: 1,
        witness: 9,
    };
    workspace.entries.push(sentinel);
    for (left, right) in [(&invalid, &identity), (&identity, &invalid)] {
        let result = workspace.compose(&small, left, right, |_, _| -> Result<u32, ()> {
            panic!("invalid input must not call the witness composer")
        });
        assert_eq!(
            result,
            Err(ParetoWitnessError::Resource(
                OrderedResourceError::Element { element: 2 }
            ))
        );
        assert_eq!(workspace.entries, [sentinel]);
    }
}

#[test]
fn capped_resources_validate_and_compose_exact_fronts() {
    let monoid = CappedAdditiveMonoid::new([2, 2]).unwrap();
    assert_eq!(
        validate_finite_ordered_monoid(&monoid).unwrap(),
        OrderedMonoidCertificate { elements: 9 }
    );
    let a = ParetoFront::new(
        &monoid,
        [
            monoid.encode(&[1, 0]).unwrap(),
            monoid.encode(&[0, 1]).unwrap(),
        ],
    )
    .unwrap();
    let composed = a.compose(&monoid, &a).unwrap();
    let decoded: Vec<_> = composed
        .elements()
        .iter()
        .map(|&element| monoid.decode(element).unwrap())
        .collect();
    assert_eq!(
        decoded,
        vec![
            vec![2, 0].into_boxed_slice(),
            vec![1, 1].into_boxed_slice(),
            vec![0, 2].into_boxed_slice(),
        ]
    );
    assert!(composed
        .admits(&monoid, monoid.encode(&[2, 1]).unwrap())
        .unwrap());
    assert!(!composed
        .admits(&monoid, monoid.encode(&[0, 1]).unwrap())
        .unwrap());
    assert_eq!(
        composed.admits(&monoid, monoid.element_count()),
        Err(OrderedResourceError::Element {
            element: monoid.element_count()
        })
    );
}

#[derive(Clone, Copy)]
struct TableMonoid {
    count: u32,
    identity: u32,
    combine: &'static [u32],
    order: &'static [bool],
}

impl FiniteOrderedMonoid for TableMonoid {
    fn element_count(&self) -> u32 {
        self.count
    }

    fn identity(&self) -> u32 {
        self.identity
    }

    fn combine(&self, left: u32, right: u32) -> u32 {
        self.combine[(left * self.count + right) as usize]
    }

    fn leq(&self, left: u32, right: u32) -> bool {
        self.order[(left * self.count + right) as usize]
    }
}

#[test]
fn validator_rejects_out_of_range_outputs_before_reusing_them() {
    let bad = TableMonoid {
        count: 2,
        identity: 0,
        combine: &[0, 1, 1, 2],
        order: &[true, true, false, true],
    };
    assert_eq!(
        validate_finite_ordered_monoid(&bad),
        Err(OrderedResourceError::Element { element: 2 })
    );
}

#[test]
fn pareto_choice_and_composition_obey_semiring_laws() {
    let monoid = CappedAdditiveMonoid::new([2, 2]).unwrap();
    let front = |points: &[[u16; 2]]| {
        ParetoFront::new(
            &monoid,
            points.iter().map(|point| monoid.encode(point).unwrap()),
        )
        .unwrap()
    };
    let a = front(&[[1, 0], [0, 1]]);
    let b = front(&[[2, 0], [0, 1]]);
    let c = front(&[[0, 2], [1, 0]]);
    let empty = ParetoFront::new(&monoid, []).unwrap();
    let one = ParetoFront::identity(&monoid).unwrap();

    assert_eq!(a.choice(&monoid, &a).unwrap(), a);
    assert_eq!(
        a.choice(&monoid, &b).unwrap(),
        b.choice(&monoid, &a).unwrap()
    );
    assert_eq!(a.compose(&monoid, &one).unwrap(), a);
    assert_eq!(a.compose(&monoid, &empty).unwrap(), empty);
    assert_eq!(
        a.compose(&monoid, &b)
            .unwrap()
            .compose(&monoid, &c)
            .unwrap(),
        a.compose(&monoid, &b.compose(&monoid, &c).unwrap())
            .unwrap()
    );
    assert_eq!(
        a.compose(&monoid, &b.choice(&monoid, &c).unwrap()).unwrap(),
        a.compose(&monoid, &b)
            .unwrap()
            .choice(&monoid, &a.compose(&monoid, &c).unwrap())
            .unwrap()
    );
}

#[test]
fn pareto_observations_deduplicate_payloads_without_losing_state_order() {
    let monoid = CappedAdditiveMonoid::new([2, 2]).unwrap();
    let front = |points: &[[u16; 2]]| {
        ParetoFront::new(
            &monoid,
            points.iter().map(|point| monoid.encode(point).unwrap()),
        )
        .unwrap()
    };
    let a = front(&[[1, 0], [0, 1]]);
    let b = front(&[[2, 0], [0, 2]]);
    let table = ParetoObservationTable::new([a.clone(), b.clone(), a]).unwrap();

    assert_eq!(table.fronts().len(), 2);
    assert_eq!(table.observations()[0], table.observations()[2]);
    assert_ne!(table.observations()[0], table.observations()[1]);
    assert_eq!(
        table.front(table.observations()[1]).unwrap().elements(),
        b.elements()
    );
}

#[test]
fn pre_sized_workspace_reuses_storage_and_rejects_growth() {
    let monoid = CappedAdditiveMonoid::new([2, 2]).unwrap();
    let front = |points: &[[u16; 2]]| {
        ParetoFront::new(
            &monoid,
            points.iter().map(|point| monoid.encode(point).unwrap()),
        )
        .unwrap()
    };
    let a = front(&[[1, 0], [0, 1]]);
    let mut workspace = ParetoWorkspace::with_capacity(4);
    let first = workspace.compose(&monoid, &a, &a).unwrap();
    let storage = first.as_ptr();
    assert_eq!(first, a.compose(&monoid, &a).unwrap().elements());
    let second = workspace.choice(&monoid, &a, &a).unwrap();
    assert_eq!(second.as_ptr(), storage);
    assert_eq!(second, a.elements());

    let mut undersized = ParetoWorkspace::with_capacity(3);
    assert_eq!(
        undersized.compose(&monoid, &a, &a),
        Err(OrderedResourceError::WorkspaceCapacity {
            required: 4,
            capacity: 3
        })
    );
}

#[test]
fn all_small_resource_subsets_and_pairs_match_brute_force() {
    let monoid = CappedAdditiveMonoid::new([1, 1]).unwrap();
    let canonical = |candidates: &[u32]| {
        let mut expected: Vec<_> = candidates
            .iter()
            .copied()
            .filter(|&candidate| {
                !candidates
                    .iter()
                    .copied()
                    .any(|other| other != candidate && monoid.leq(other, candidate))
            })
            .collect();
        expected.sort_unstable();
        expected.dedup();
        expected
    };
    let mut fronts = Vec::with_capacity(16);
    let mut subsets = Vec::with_capacity(16);
    for mask in 0_u32..16 {
        let subset: Vec<_> = (0_u32..4)
            .filter(|&element| mask & (1 << element) != 0)
            .collect();
        let front = ParetoFront::new(&monoid, subset.iter().copied()).unwrap();
        assert_eq!(front.elements(), canonical(&subset));
        subsets.push(subset);
        fronts.push(front);
    }
    for left in 0..fronts.len() {
        for right in 0..fronts.len() {
            let choice_candidates: Vec<_> = subsets[left]
                .iter()
                .chain(subsets[right].iter())
                .copied()
                .collect();
            assert_eq!(
                fronts[left]
                    .choice(&monoid, &fronts[right])
                    .unwrap()
                    .elements(),
                canonical(&choice_candidates)
            );

            let mut compose_candidates =
                Vec::with_capacity(subsets[left].len() * subsets[right].len());
            for &left_element in &subsets[left] {
                for &right_element in &subsets[right] {
                    compose_candidates.push(monoid.combine(left_element, right_element));
                }
            }
            assert_eq!(
                fronts[left]
                    .compose(&monoid, &fronts[right])
                    .unwrap()
                    .elements(),
                canonical(&compose_candidates)
            );
        }
    }
}

#[test]
fn witnessed_fronts_compose_without_allocating_or_losing_replay_ids() {
    let monoid = CappedAdditiveMonoid::new([2, 2]).unwrap();
    let left = WitnessedParetoFront::new(
        &monoid,
        [
            ParetoWitness {
                resource: monoid.encode(&[1, 0]).unwrap(),
                witness: 10,
            },
            ParetoWitness {
                resource: monoid.encode(&[0, 1]).unwrap(),
                witness: 20,
            },
        ],
    )
    .unwrap();
    let mut workspace = WitnessedParetoWorkspace::with_capacity(4);
    let storage = workspace.entries.as_ptr();
    let composed = workspace
        .compose(&monoid, &left, &left, |a, b| Ok::<_, ()>(a * 10 + b))
        .unwrap();
    assert_eq!(composed.as_ptr(), storage);
    assert_eq!(
        composed,
        &[
            ParetoWitness {
                resource: monoid.encode(&[2, 0]).unwrap(),
                witness: 110,
            },
            ParetoWitness {
                resource: monoid.encode(&[1, 1]).unwrap(),
                witness: 120,
            },
            ParetoWitness {
                resource: monoid.encode(&[0, 2]).unwrap(),
                witness: 220,
            },
        ]
    );
}

#[test]
fn boolean_resources_use_bitset_union_and_constant_time_certificate() {
    let monoid = CappedAdditiveMonoid::new([1; 16]).unwrap();
    assert_eq!(
        monoid.certificate(),
        OrderedMonoidCertificate { elements: 1 << 16 }
    );
    let left = monoid
        .encode(&[1, 0, 1, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0])
        .unwrap();
    let right = monoid
        .encode(&[0, 1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0])
        .unwrap();
    assert_eq!(monoid.combine(left, right), left | right);
    assert!(monoid.leq(left, left | right));
    assert!(!monoid.leq(left | right, left));
}

#[test]
fn all_small_capped_products_match_coordinate_arithmetic() {
    for dimensions in 0_u32..=3 {
        let cap_vectors = 3_u32.pow(dimensions);
        for mut encoded_caps in 0..cap_vectors {
            let mut caps = Vec::with_capacity(dimensions as usize);
            for _ in 0..dimensions {
                caps.push((encoded_caps % 3) as u16);
                encoded_caps /= 3;
            }
            let monoid = CappedAdditiveMonoid::new(caps.clone()).unwrap();
            assert_eq!(
                validate_finite_ordered_monoid(&monoid).unwrap(),
                monoid.certificate()
            );
            for left in 0..monoid.element_count() {
                let left_coordinates = monoid.decode(left).unwrap();
                assert_eq!(monoid.encode(&left_coordinates).unwrap(), left);
                for right in 0..monoid.element_count() {
                    let right_coordinates = monoid.decode(right).unwrap();
                    let expected: Vec<_> = left_coordinates
                        .iter()
                        .zip(right_coordinates.iter())
                        .zip(caps.iter())
                        .map(|((&a, &b), &cap)| a.saturating_add(b).min(cap))
                        .collect();
                    assert_eq!(
                        monoid.decode(monoid.combine(left, right)).unwrap().as_ref(),
                        expected
                    );
                }
            }
        }
    }
}

#[test]
fn frozen_pareto_plan_matches_all_tiny_local_interpretations() {
    use std::convert::Infallible;

    use crate::observational::{compile_layered_frozen_dag_audited, LayeredGeneratorSpec};

    let mut audit = Vec::new();
    let (frozen, _) = compile_layered_frozen_dag_audited(
        &[3, 2],
        &[LayeredGeneratorSpec {
            source_sort: 0,
            target_sort: 1,
        }],
        &[0],
        |sort, state| if sort == 0 { 0 } else { state + 1 },
        |_, state| if state < 2 { 0 } else { 1 },
        &mut audit,
    )
    .unwrap();
    assert_eq!(frozen.entry_class(0, 0), frozen.entry_class(0, 1));
    assert_ne!(frozen.entry_class(0, 0), frozen.entry_class(0, 2));

    let monoid = CappedAdditiveMonoid::new([1]).unwrap();
    let empty = WitnessedParetoFront::new(&monoid, []).unwrap();
    let identity = WitnessedParetoFront::new(
        &monoid,
        [ParetoWitness {
            resource: monoid.identity(),
            witness: 0,
        }],
    )
    .unwrap();
    let plan = FrozenParetoPlan::new(&frozen).unwrap();
    let selected_classes: Vec<_> = (0..3)
        .map(|state| frozen.entry_class(0, state).unwrap())
        .collect();
    let selected_query = plan.query(&selected_classes).unwrap();
    let first_transition = plan.transition_front_index(selected_classes[0], 0).unwrap();
    let second_transition = plan.transition_front_index(selected_classes[2], 0).unwrap();
    assert_ne!(first_transition, second_transition);
    assert_eq!(plan.transition_front_count(), 2);
    assert_eq!(plan.outgoing_generators(0), Some(&[0][..]));
    assert_eq!(plan.outgoing_generators(1), Some(&[][..]));
    assert_eq!(plan.outgoing_generators(2), None);
    assert_eq!(
        plan.transition_front_range(selected_classes[0]),
        Some(first_transition..first_transition + 1)
    );
    assert_eq!(
        plan.transition_front_range(selected_classes[2]),
        Some(second_transition..second_transition + 1)
    );
    assert!(plan
        .transition_front_index(frozen.class_range(1).unwrap().start, 0)
        .is_none());
    let mixed_classes = [
        selected_classes[0],
        frozen.class_range(1).unwrap().start,
        selected_classes[0],
    ];
    let mixed_query = plan.query(&mixed_classes).unwrap();
    let empty_query = plan.query(&[]).unwrap();
    assert!(matches!(
        plan.query(&[frozen.storage().classes as u32]),
        Err(FrozenParetoError::Artifact)
    ));
    for output_mask in 0_u32..8 {
        let outputs = [0, 1, 2].map(|output| {
            if output_mask & (1 << output) == 0 {
                empty.clone()
            } else {
                identity.clone()
            }
        });
        for edge_resource in 0..monoid.element_count() {
            let edges = [WitnessedParetoFront::new(
                &monoid,
                [ParetoWitness {
                    resource: edge_resource,
                    witness: 1,
                }],
            )
            .unwrap()];
            let mut workspace = WitnessedParetoWorkspace::with_capacity(2);
            let workspace_storage = workspace.entries.as_ptr();
            let (empty_selected, empty_metrics) = empty_query
                .evaluate(&monoid, &[], &edges, &mut workspace, |_, _, _| {
                    unreachable!("an empty query must not compose witnesses")
                })
                .unwrap();
            assert!(empty_selected.is_empty());
            assert_eq!(empty_metrics, FrozenParetoEvaluationMetrics::default());
            let quotient = plan
                .evaluate(
                    &monoid,
                    &outputs,
                    &edges,
                    &mut workspace,
                    |_, edge, child| edge | (child << 1),
                )
                .unwrap();
            let (selected, selected_metrics) = selected_query
                .evaluate(
                    &monoid,
                    &outputs,
                    &edges,
                    &mut workspace,
                    |_, edge, child| edge | (child << 1),
                )
                .unwrap();
            let objective = plan.validate_objective(&monoid, &outputs, &edges).unwrap();
            let (validated_selected, validated_metrics) = selected_query
                .evaluate_validated(&objective, &mut workspace, |_, edge, child| {
                    edge | (child << 1)
                })
                .unwrap();
            assert_eq!(validated_selected, selected);
            assert_eq!(validated_metrics, selected_metrics);
            let transition_edges = vec![edges[0].clone(); plan.transition_front_count()];
            let (transition_selected, transition_metrics) = selected_query
                .evaluate_transitions(
                    &monoid,
                    &outputs,
                    &transition_edges,
                    &mut workspace,
                    |_, edge, child| edge | (child << 1),
                )
                .unwrap();
            let transition_objective = plan
                .validate_transition_objective(&monoid, &outputs, &transition_edges)
                .unwrap();
            let (validated_transition_selected, validated_transition_metrics) = selected_query
                .evaluate_transitions_validated(
                    &transition_objective,
                    &mut workspace,
                    |_, edge, child| edge | (child << 1),
                )
                .unwrap();
            assert_eq!(transition_selected, selected);
            assert_eq!(transition_metrics, selected_metrics);
            assert_eq!(validated_transition_selected, transition_selected);
            assert_eq!(validated_transition_metrics, transition_metrics);
            let (mixed, _) = mixed_query
                .evaluate(
                    &monoid,
                    &outputs,
                    &edges,
                    &mut workspace,
                    |_, edge, child| edge | (child << 1),
                )
                .unwrap();
            assert_eq!(workspace.entries.as_ptr(), workspace_storage);
            assert_eq!(
                mixed[0].resources().collect::<Vec<_>>(),
                mixed[2].resources().collect::<Vec<_>>()
            );
            assert_eq!(
                mixed[1].resources().collect::<Vec<_>>(),
                quotient[mixed_classes[1] as usize]
                    .as_ref()
                    .unwrap()
                    .resources()
                    .collect::<Vec<_>>()
            );
            assert!(selected_metrics.peak_live_classes <= frozen.storage().classes);
            for state in 0..3 {
                let target = if state < 2 { 0 } else { 1 };
                let entries = workspace
                    .compose(
                        &monoid,
                        &edges[0],
                        &outputs[target as usize + 1],
                        |edge, child| Ok::<_, Infallible>(edge | (child << 1)),
                    )
                    .unwrap();
                let extension =
                    WitnessedParetoFront::new(&monoid, entries.iter().copied()).unwrap();
                let raw = outputs[0].choice(&monoid, &extension).unwrap();
                let class = frozen.entry_class(0, state).unwrap();
                assert_eq!(
                    quotient[class as usize]
                        .as_ref()
                        .unwrap()
                        .resources()
                        .collect::<Vec<_>>(),
                    raw.resources().collect::<Vec<_>>()
                );
                assert_eq!(
                    selected[state as usize].resources().collect::<Vec<_>>(),
                    raw.resources().collect::<Vec<_>>()
                );
            }
        }
    }

    let outputs = [empty.clone(), identity.clone(), identity.clone()];
    let mut transition_edges = vec![empty.clone(); plan.transition_front_count()];
    transition_edges[first_transition] = WitnessedParetoFront::new(
        &monoid,
        [ParetoWitness {
            resource: monoid.identity(),
            witness: 1,
        }],
    )
    .unwrap();
    transition_edges[second_transition] = WitnessedParetoFront::new(
        &monoid,
        [ParetoWitness {
            resource: monoid.encode(&[1]).unwrap(),
            witness: 2,
        }],
    )
    .unwrap();
    let objective = plan
        .validate_transition_objective(&monoid, &outputs, &transition_edges)
        .unwrap();
    let mut workspace = WitnessedParetoWorkspace::with_capacity(2);
    let (selected, _) = selected_query
        .evaluate_transitions_validated(&objective, &mut workspace, |_, edge, child| {
            edge | (child << 2)
        })
        .unwrap();
    assert_eq!(selected[0].resources().collect::<Vec<_>>(), [0]);
    assert_eq!(selected[1], selected[0]);
    assert_eq!(selected[2].resources().collect::<Vec<_>>(), [1]);
    assert!(matches!(
        plan.validate_transition_objective(&monoid, &outputs, &transition_edges[..1]),
        Err(FrozenParetoError::TransitionFrontCount)
    ));

    let mut workspace = WitnessedParetoWorkspace::with_capacity(2);
    assert_eq!(
        plan.evaluate(&monoid, &[empty], &[], &mut workspace, |_, _, _| 0),
        Err(FrozenParetoError::EdgeFrontCount)
    );
    let larger = CappedAdditiveMonoid::new([2]).unwrap();
    let foreign = WitnessedParetoFront::new(
        &larger,
        [ParetoWitness {
            resource: 2,
            witness: 0,
        }],
    )
    .unwrap();
    let foreign_outputs = [foreign.clone(), foreign.clone(), foreign];
    let valid_edges = [identity];
    assert!(matches!(
        selected_query.evaluate(
            &monoid,
            &foreign_outputs,
            &valid_edges,
            &mut workspace,
            |_, _, _| 0,
        ),
        Err(FrozenParetoError::Resource(OrderedResourceError::Element {
            element: 2
        }))
    ));
}

#[test]
fn warm_frozen_front_evaluation_allocates_nothing_in_dag_loop() {
    use crate::observational::{compile_layered_frozen_dag_audited, LayeredGeneratorSpec};

    let mut audit = Vec::new();
    let (frozen, _) = compile_layered_frozen_dag_audited(
        &[3, 2],
        &[LayeredGeneratorSpec {
            source_sort: 0,
            target_sort: 1,
        }],
        &[0],
        |sort, state| if sort == 0 { 0 } else { state + 1 },
        |_, state| if state < 2 { 0 } else { 1 },
        &mut audit,
    )
    .unwrap();
    let plan = FrozenParetoPlan::new(&frozen).unwrap();
    let query = plan
        .query(&[
            frozen.entry_class(0, 0).unwrap(),
            frozen.entry_class(0, 2).unwrap(),
        ])
        .unwrap();
    let monoid = CappedAdditiveMonoid::new([1, 1]).unwrap();
    let outputs = [
        WitnessedParetoFront::new(
            &monoid,
            [ParetoWitness {
                resource: 0,
                witness: 0,
            }],
        )
        .unwrap(),
        WitnessedParetoFront::new(
            &monoid,
            [
                ParetoWitness {
                    resource: 1,
                    witness: 1,
                },
                ParetoWitness {
                    resource: 2,
                    witness: 2,
                },
            ],
        )
        .unwrap(),
        WitnessedParetoFront::new(
            &monoid,
            [ParetoWitness {
                resource: 3,
                witness: 4,
            }],
        )
        .unwrap(),
    ];
    let edges = [WitnessedParetoFront::new(
        &monoid,
        [ParetoWitness {
            resource: 1,
            witness: 3,
        }],
    )
    .unwrap()];
    let transition_edges = vec![edges[0].clone(); plan.transition_front_count()];
    let transition_objective = plan
        .validate_transition_objective(&monoid, &outputs, &transition_edges)
        .unwrap();
    let mut workspace = WitnessedParetoWorkspace::with_capacity(8);
    let expected = query
        .evaluate(
            &monoid,
            &outputs,
            &edges,
            &mut workspace,
            |_, edge, child| edge ^ child,
        )
        .unwrap();
    let (answer, events) = ergodis_test_alloc::measure_allocations(|| {
        query
            .evaluate::<CappedAdditiveMonoid>(
                &monoid,
                &outputs,
                &edges,
                &mut workspace,
                |_, edge, child| edge ^ child,
            )
            .unwrap()
    });
    assert_eq!(answer, expected);
    assert_eq!(events, Default::default());

    let expected = query
        .evaluate_transitions_validated(&transition_objective, &mut workspace, |_, edge, child| {
            edge ^ child
        })
        .unwrap();
    let (answer, events) = ergodis_test_alloc::measure_allocations(|| {
        query
            .evaluate_transitions_validated::<CappedAdditiveMonoid>(
                &transition_objective,
                &mut workspace,
                |_, edge, child| edge ^ child,
            )
            .unwrap()
    });
    assert_eq!(answer, expected);
    assert_eq!(events, Default::default());
}

#[test]
fn frozen_front_workspace_reuses_slabs_across_released_sorts() {
    use crate::observational::{compile_layered_frozen_dag_audited, LayeredGeneratorSpec};

    let generators = [
        LayeredGeneratorSpec {
            source_sort: 0,
            target_sort: 1,
        },
        LayeredGeneratorSpec {
            source_sort: 1,
            target_sort: 2,
        },
        LayeredGeneratorSpec {
            source_sort: 2,
            target_sort: 3,
        },
    ];
    let mut audit = Vec::new();
    let (frozen, _) = compile_layered_frozen_dag_audited(
        &[2, 2, 2, 2],
        &generators,
        &[0],
        |sort, state| sort * 2 + state,
        |_, state| state,
        &mut audit,
    )
    .unwrap();
    let plan = FrozenParetoPlan::new(&frozen).unwrap();
    let query = plan
        .query(&[
            frozen.entry_class(0, 0).unwrap(),
            frozen.entry_class(0, 1).unwrap(),
        ])
        .unwrap();
    let monoid = CappedAdditiveMonoid::new([1, 1]).unwrap();
    let outputs = (0..8)
        .map(|output| {
            WitnessedParetoFront::new(
                &monoid,
                [ParetoWitness {
                    resource: output % 4,
                    witness: output,
                }],
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    let edges = (0..3)
        .map(|generator| {
            WitnessedParetoFront::new(
                &monoid,
                [ParetoWitness {
                    resource: 0,
                    witness: generator,
                }],
            )
            .unwrap()
        })
        .collect::<Vec<_>>();
    let mut workspace = WitnessedParetoWorkspace::with_capacity(8);
    let expected = query
        .evaluate(
            &monoid,
            &outputs,
            &edges,
            &mut workspace,
            |_, edge, child| edge ^ child,
        )
        .unwrap();
    assert_eq!(workspace.slabs.len(), 2);
    let (answer, events) = ergodis_test_alloc::measure_allocations(|| {
        query
            .evaluate(
                &monoid,
                &outputs,
                &edges,
                &mut workspace,
                |_, edge, child| edge ^ child,
            )
            .unwrap()
    });
    assert_eq!(answer, expected);
    assert_eq!(events, Default::default());
    assert_eq!(workspace.slabs.len(), 2);
}

#[test]
fn validated_objective_is_bound_to_the_exact_resource_order() {
    use crate::observational::{compile_layered_frozen_dag_audited, LayeredGeneratorSpec};

    let mut audit = Vec::new();
    let (frozen, _) = compile_layered_frozen_dag_audited(
        &[1],
        &[] as &[LayeredGeneratorSpec],
        &[0],
        |_, _| 0,
        |_, _| unreachable!("the presentation has no generators"),
        &mut audit,
    )
    .unwrap();
    let plan = FrozenParetoPlan::new(&frozen).unwrap();
    let chain = CappedAdditiveMonoid::new([3]).unwrap();
    let diamond = CappedAdditiveMonoid::new([1, 1]).unwrap();
    assert_eq!(chain.element_count(), diamond.element_count());
    let incomparable = WitnessedParetoFront::new(
        &diamond,
        [
            ParetoWitness {
                resource: 1,
                witness: 10,
            },
            ParetoWitness {
                resource: 2,
                witness: 20,
            },
        ],
    )
    .unwrap();
    assert!(plan
        .validate_objective(&diamond, std::slice::from_ref(&incomparable), &[])
        .is_ok());
    assert_eq!(
        plan.validate_objective(&chain, std::slice::from_ref(&incomparable), &[])
            .err(),
        Some(FrozenParetoError::ObjectiveFront)
    );
}
