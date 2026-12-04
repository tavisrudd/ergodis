use super::*;

#[test]
fn interns_commutative_terms_and_enforces_degree() {
    let mut dag = FeatureDag::new(2, 2, 16).unwrap();
    let x = dag.input(0).unwrap();
    let y = dag.input(1).unwrap();
    let xy = dag.mul(x, y).unwrap();
    assert_eq!(xy, dag.mul(y, x).unwrap());
    assert_eq!(dag.node(xy).unwrap().degree, 2);
    assert_eq!(dag.mul(xy, x), Err(FeatureDagError::DegreeExceeded));
}

#[test]
fn evaluates_residues_and_norms_without_rebuilding() {
    let mut dag = FeatureDag::new(2, 2, 16).unwrap();
    let x = dag.input(0).unwrap();
    let y = dag.input(1).unwrap();
    let residue = dag.modulo(x, 7).unwrap();
    let gaussian = dag.gaussian_norm(x, y).unwrap();
    let eisenstein = dag.eisenstein_norm(x, y).unwrap();
    let mut workspace = dag.workspace();
    dag.evaluate(&[-2, 3], &mut workspace).unwrap();
    assert_eq!(workspace.value(residue), Some(5));
    assert_eq!(workspace.value(gaussian), Some(13));
    assert_eq!(workspace.value(eisenstein), Some(19));
}

#[test]
fn rejects_stale_workspace_and_checked_overflow() {
    let mut dag = FeatureDag::new(1, 2, 8).unwrap();
    let x = dag.input(0).unwrap();
    let mut workspace = dag.workspace();
    let _square = dag.mul(x, x).unwrap();
    assert_eq!(
        dag.evaluate(&[2], &mut workspace),
        Err(FeatureDagError::WorkspaceWidth)
    );
    workspace = dag.workspace();
    assert_eq!(
        dag.evaluate(&[i64::MAX], &mut workspace),
        Err(FeatureDagError::ArithmeticOverflow)
    );
}

#[test]
fn prepared_row_evaluation_allocates_nothing() {
    let mut dag = FeatureDag::new(2, 2, 16).unwrap();
    let x = dag.input(0).unwrap();
    let y = dag.input(1).unwrap();
    let _residue = dag.modulo(x, 7).unwrap();
    let _norm = dag.eisenstein_norm(x, y).unwrap();
    let mut workspace = dag.workspace();
    let (result, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        dag.evaluate(&[11, -4], &mut workspace).map(|_| ())
    });
    result.unwrap();
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn runtime_expansion_builds_raw_degree_two_bank() {
    let mut dag = FeatureDag::new(2, 2, 128).unwrap();
    let candidates = dag
        .expand_raw_degree_two(RawFeatureExpansion {
            moduli: &[3, 7],
            include_gaussian_norms: true,
            include_eisenstein_norms: true,
            ..RawFeatureExpansion::default()
        })
        .unwrap();
    assert!(candidates.len() > 20);
    assert!(dag
        .nodes()
        .iter()
        .any(|node| matches!(node.op, FeatureOp::Mod { modulus: 7, .. })));
    assert!(dag
        .nodes()
        .iter()
        .any(|node| matches!(node.op, FeatureOp::EisensteinNorm { .. })));
    assert!(dag.nodes().iter().all(|node| node.degree <= 2));
}

#[test]
fn runtime_expansion_respects_selected_input_scope() {
    let mut dag = FeatureDag::new(4, 2, 128).unwrap();
    let candidates = dag
        .expand_raw_degree_two(RawFeatureExpansion {
            input_indices: Some(&[3, 1, 3]),
            ..RawFeatureExpansion::default()
        })
        .unwrap();
    let scopes = FeatureScopeBank::compile(&dag, dag.len()).unwrap();
    assert!(candidates.iter().all(|&candidate| {
        let mask = scopes.scope_mask(candidate).unwrap()[0];
        mask != 0 && mask & !0b1010 == 0
    }));
    assert_eq!(
        dag.expand_raw_degree_two(RawFeatureExpansion {
            input_indices: Some(&[4]),
            ..RawFeatureExpansion::default()
        }),
        Err(FeatureDagError::InputOutOfRange)
    );
}

#[test]
fn conflict_expansion_generates_only_separating_differences() {
    let mut dag = FeatureDag::new(3, 2, 64).unwrap();
    let positive = [3_i64, 3, 5];
    let false_positive = [3_i64, 4, 8];
    let candidates = dag
        .expand_conflict_differences(
            &positive,
            &false_positive,
            ConflictFeatureExpansion {
                input_indices: None,
                moduli: &[3, 2, 2],
                maximum_candidates: 8,
            },
        )
        .unwrap();
    assert!(!candidates.is_empty());
    let mut workspace = dag.workspace();
    let positive_values = dag.evaluate(&positive, &mut workspace).unwrap().to_vec();
    let negative_values = dag
        .evaluate(&false_positive, &mut workspace)
        .unwrap()
        .to_vec();
    assert!(candidates.iter().all(|candidate| {
        positive_values[candidate.index()] == 0 && negative_values[candidate.index()] != 0
    }));
}

#[test]
fn conflict_expansion_preflights_its_candidate_bound() {
    let mut dag = FeatureDag::new(3, 2, 64).unwrap();
    let before = dag.len();
    assert_eq!(
        dag.expand_conflict_differences(
            &[3, 3, 5],
            &[3, 4, 8],
            ConflictFeatureExpansion {
                input_indices: None,
                moduli: &[2, 3],
                maximum_candidates: 1,
            },
        ),
        Err(FeatureDagError::CandidateLimit)
    );
    assert_eq!(dag.len(), before);
}

#[test]
fn scope_bank_tracks_transitive_dependencies_compactly() {
    let mut dag = FeatureDag::new(70, 2, 128).unwrap();
    let x = dag.input(1).unwrap();
    let y = dag.input(65).unwrap();
    let constant = dag.constant(7).unwrap();
    let sum = dag.add(x, y).unwrap();
    let shifted = dag.sub(sum, constant).unwrap();
    let bank = FeatureScopeBank::compile(&dag, dag.len() * 2).unwrap();
    assert_eq!(bank.input_count(), 70);
    assert_eq!(bank.features(), dag.len());
    assert_eq!(bank.scope_mask(constant), Some(&[0, 0][..]));
    assert_eq!(
        bank.scope_mask(shifted),
        Some(&[1_u64 << 1, 1_u64 << 1][..])
    );
    assert_eq!(bank.scope_size(shifted), Some(2));
}

#[test]
fn observed_support_projection_and_downstream_pareto_are_exact() {
    let mut dag = FeatureDag::new(2, 2, 16).unwrap();
    let left = dag.input(0).unwrap();
    let right = dag.input(1).unwrap();
    let sum = dag.add(left, right).unwrap();
    let product = dag.mul(left, right).unwrap();
    let rows = [0, 0, 1, 0, 0, 1, 1, 1];
    let supports = ObservedFeatureSupportBank::compile(
        &dag,
        &rows,
        Some(&[0b0111]),
        ObservedFeatureSupportBounds {
            maximum_rows: 4,
            maximum_cells: 12,
            maximum_values_per_feature: 4,
            maximum_total_values: 8,
        },
    )
    .unwrap();
    assert_eq!(supports.selected_rows(), 3);
    assert_eq!(supports.support(left), Some(&[0, 1][..]));
    assert_eq!(supports.support(sum), Some(&[0, 1][..]));
    assert_eq!(supports.support(product), Some(&[0][..]));
    assert!(matches!(
        ObservedFeatureSupportBank::compile(
            &dag,
            &rows,
            Some(&[1_u64 << 4]),
            ObservedFeatureSupportBounds {
                maximum_rows: 4,
                maximum_cells: 12,
                maximum_values_per_feature: 4,
                maximum_total_values: 8,
            },
        ),
        Err(ObservedFeatureSupportError::ReachabilityTail)
    ));

    let scopes = FeatureScopeBank::compile(&dag, dag.len()).unwrap();
    let frontier = supports
        .pareto_frontier(
            &dag,
            &scopes,
            &[left, right, sum, product],
            &[0, 1, 5, 5],
            4,
        )
        .unwrap();
    assert_eq!(
        frontier
            .iter()
            .map(|score| score.feature)
            .collect::<Vec<_>>(),
        vec![right, product]
    );
}

#[test]
fn full_value_quotient_uses_costed_exact_columns() {
    let mut dag = FeatureDag::new(2, 2, 16).unwrap();
    let left = dag.input(0).unwrap();
    let right = dag.input(1).unwrap();
    let zero = dag.constant(0).unwrap();
    let shifted = dag.add(left, zero).unwrap();
    let square = dag.mul(left, left).unwrap();
    let candidates = [left, right, zero, shifted, square];
    let bounds = FeatureValueQuotientBounds {
        maximum_rows: 3,
        maximum_cells: 15,
        maximum_candidates: 5,
    };
    let quotient =
        FeatureValueQuotient::compile(&dag, &[0, 7, 1, 8], None, &candidates, bounds).unwrap();
    assert_eq!(quotient.selected_rows(), 2);
    assert_eq!(quotient.representatives(), &[left, right, zero]);
    assert_eq!(quotient.representative(shifted), Some(left));
    assert_eq!(quotient.representative(square), Some(left));

    let heldout =
        FeatureValueQuotient::compile(&dag, &[0, 7, 1, 8, 2, 9], None, &candidates, bounds)
            .unwrap();
    assert_eq!(heldout.representative(shifted), Some(left));
    assert_eq!(heldout.representative(square), Some(square));
}

#[test]
fn exact_simplifier_preserves_every_source_node() {
    let mut source = FeatureDag::new(2, 2, 64).unwrap();
    let left = source.input(0).unwrap();
    let right = source.input(1).unwrap();
    let zero = source.constant(0).unwrap();
    let one = source.constant(1).unwrap();
    let shifted = source.add(left, zero).unwrap();
    let scaled = source.mul(shifted, one).unwrap();
    source.mul(scaled, zero).unwrap();
    source.sub(right, right).unwrap();
    let absolute = source.abs(right).unwrap();
    source.abs(absolute).unwrap();
    let reduced = source.modulo(left, 5).unwrap();
    source.modulo(reduced, 5).unwrap();
    source.gaussian_norm(left, zero).unwrap();
    source.eisenstein_norm(right, right).unwrap();
    let source_len = source.len();

    let simplification = source.simplify(64).unwrap();
    assert_eq!((source_len, simplification.dag().len()), (14, 8));
    assert_eq!(simplification.source_to_simplified().len(), source_len);
    for left_value in -2..=2 {
        for right_value in -2..=2 {
            let inputs = [left_value, right_value];
            let mut source_workspace = source.workspace();
            let mut simplified_workspace = simplification.dag().workspace();
            let source_values = source.evaluate(&inputs, &mut source_workspace).unwrap();
            let simplified_values = simplification
                .dag()
                .evaluate(&inputs, &mut simplified_workspace)
                .unwrap();
            for (source_id, &simplified_id) in
                simplification.source_to_simplified().iter().enumerate()
            {
                assert_eq!(
                    source_values[source_id],
                    simplified_values[simplified_id.index()]
                );
            }
        }
    }
}

#[test]
fn snapshot_round_trip_preserves_ids_and_values() {
    let mut dag = FeatureDag::new(2, 2, 128).unwrap();
    dag.expand_raw_degree_two(RawFeatureExpansion {
        moduli: &[5],
        include_eisenstein_norms: true,
        ..RawFeatureExpansion::default()
    })
    .unwrap();
    let encoded = serde_json::to_vec(&dag.snapshot()).unwrap();
    let snapshot: FeatureDagSnapshot = serde_json::from_slice(&encoded).unwrap();
    let restored = FeatureDag::from_snapshot(&snapshot, 128).unwrap();
    assert_eq!(restored.nodes(), dag.nodes());
    let mut left = dag.workspace();
    let mut right = restored.workspace();
    assert_eq!(
        dag.evaluate(&[-9, 4], &mut left).unwrap(),
        restored.evaluate(&[-9, 4], &mut right).unwrap()
    );
}

#[test]
fn snapshot_rejects_duplicate_and_future_nodes() {
    let duplicate = FeatureDagSnapshot {
        version: FEATURE_DAG_SNAPSHOT_VERSION,
        input_count: 1,
        maximum_degree: 2,
        operations: vec![FeatureOp::Input { index: 0 }; 2].into_boxed_slice(),
    };
    assert!(matches!(
        FeatureDag::from_snapshot(&duplicate, 8),
        Err(FeatureDagError::NonCanonicalSnapshot)
    ));
    let future = FeatureDagSnapshot {
        version: FEATURE_DAG_SNAPSHOT_VERSION,
        input_count: 1,
        maximum_degree: 2,
        operations: vec![FeatureOp::Abs {
            source: FeatureId(1),
        }]
        .into_boxed_slice(),
    };
    assert!(matches!(
        FeatureDag::from_snapshot(&future, 8),
        Err(FeatureDagError::UnknownNode)
    ));
}

#[test]
fn zero_bank_scores_necessary_predicates_from_bitmaps() {
    let mut dag = FeatureDag::new(1, 2, 8).unwrap();
    let x = dag.input(0).unwrap();
    let bank = FeatureZeroBank::compile(
        &dag,
        &[-2, 0, 3],
        FeatureBankBounds {
            maximum_rows: 3,
            maximum_bitmap_words: 1,
        },
    )
    .unwrap();
    assert_eq!(bank.zero_mask(x), Some(&[0b010][..]));
    let census = bank.score_necessary_zero(x, &[0b010]).unwrap();
    assert_eq!(
        census,
        FeaturePredicateCensus {
            rows: 3,
            expected: 1,
            surviving: 1,
            false_negatives: 0,
        }
    );
    assert_eq!(
        bank.score_necessary_zero(x, &[1_u64 << 63]),
        Err(FeatureBankError::LabelTail)
    );
}

#[test]
fn zero_bank_scores_conjunctions_without_materializing_pairs() {
    let mut dag = FeatureDag::new(2, 2, 8).unwrap();
    let x = dag.input(0).unwrap();
    let y = dag.input(1).unwrap();
    let rows = [0_i64, 0, 0, 1, 1, 0, 1, 1];
    let bank = FeatureZeroBank::compile(
        &dag,
        &rows,
        FeatureBankBounds {
            maximum_rows: 4,
            maximum_bitmap_words: 2,
        },
    )
    .unwrap();
    let conjunction = FeatureZeroConjunction::new(y, x);
    assert_eq!(conjunction, FeatureZeroConjunction { left: x, right: y });
    assert_eq!(
        bank.score_necessary_zero(x, &[0b0001]).unwrap().surviving,
        2
    );
    let census = bank
        .score_necessary_zero_conjunction(conjunction, &[0b0001])
        .unwrap();
    assert_eq!(census.surviving, 1);
    assert_eq!(census.false_negatives, 0);
    let scopes = FeatureScopeBank::compile(&dag, 2).unwrap();
    assert_eq!(scopes.conjunction_scope_size(conjunction), Some(2));
}

#[test]
fn zero_quotient_keeps_cheapest_exact_observational_representative() {
    let mut dag = FeatureDag::new(2, 2, 16).unwrap();
    let x = dag.input(0).unwrap();
    let y = dag.input(1).unwrap();
    let absolute_x = dag.abs(x).unwrap();
    let square_x = dag.mul(x, x).unwrap();
    let rows = [-2_i64, 1, 0, 1, 3, 0, 0, 2];
    let bank = FeatureZeroBank::compile(
        &dag,
        &rows,
        FeatureBankBounds {
            maximum_rows: 4,
            maximum_bitmap_words: dag.len(),
        },
    )
    .unwrap();
    let quotient = bank
        .quotient_zero_predicates(&dag, &[square_x, y, absolute_x, x, x], 5)
        .unwrap();
    assert_eq!(quotient.input_candidates(), 4);
    assert_eq!(quotient.class_count(), 2);
    assert_eq!(quotient.eliminated(), 2);
    assert_eq!(quotient.representative(x), Some(x));
    assert_eq!(quotient.representative(absolute_x), Some(x));
    assert_eq!(quotient.representative(square_x), Some(x));
    assert_eq!(quotient.representative(y), Some(y));
}

#[test]
fn zero_bank_rejects_an_empty_observation_corpus() {
    let mut dag = FeatureDag::new(1, 1, 2).unwrap();
    dag.input(0).unwrap();
    assert_eq!(
        FeatureZeroBank::compile(
            &dag,
            &[],
            FeatureBankBounds {
                maximum_rows: 1,
                maximum_bitmap_words: 1,
            },
        )
        .map(|_| ()),
        Err(FeatureBankError::EmptyCorpus)
    );
}

#[test]
fn zero_bank_rescoring_allocates_nothing() {
    let mut dag = FeatureDag::new(2, 2, 64).unwrap();
    let candidates = dag
        .expand_raw_degree_two(RawFeatureExpansion {
            moduli: &[3],
            ..RawFeatureExpansion::default()
        })
        .unwrap();
    let rows = (0_i64..32)
        .flat_map(|left| [left, 31 - left])
        .collect::<Vec<_>>();
    let bank = FeatureZeroBank::compile(
        &dag,
        &rows,
        FeatureBankBounds {
            maximum_rows: 32,
            maximum_bitmap_words: dag.len(),
        },
    )
    .unwrap();
    let expected = [0x0000_0000_0000_ffff];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for &candidate in candidates.iter() {
            std::hint::black_box(bank.score_necessary_zero(candidate, &expected).unwrap());
        }
        for pair in candidates.windows(2) {
            let conjunction = FeatureZeroConjunction::new(pair[0], pair[1]);
            std::hint::black_box(
                bank.score_necessary_zero_conjunction(conjunction, &expected)
                    .unwrap(),
            );
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn presentation_transition_round_trips_and_rejects_forgery() {
    let mut dag = FeatureDag::new(2, 1, 8).unwrap();
    let left = dag.input(0).unwrap();
    let right = dag.input(1).unwrap();
    dag.add(left, right).unwrap();
    dag.sub(left, right).unwrap();
    let source = [2, 3, -1, 4];

    let (target, transition) = dag.derive_presentation_transition(&source, 2).unwrap();
    assert_eq!(&*target, &[2, 3, 5, -1, -1, 4, 3, -5]);
    dag.verify_presentation_transition(&source, &target, &transition)
        .unwrap();
    let encoded = serde_json::to_vec(&transition).unwrap();
    let decoded: FeaturePresentationTransition = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(decoded, transition);

    let bundle = dag.diagnostic_bundle(transition).unwrap();
    let restored = FeatureDag::restore_diagnostic_bundle(&bundle, 8, &source, &target).unwrap();
    assert_eq!(restored.snapshot(), dag.snapshot());
    let encoded = serde_json::to_vec(&bundle).unwrap();
    let decoded: DiagnosticFeatureDagBundle = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(decoded, bundle);

    let mut forged_target = target.clone();
    forged_target[7] = -4;
    assert_eq!(
        dag.verify_presentation_transition(&source, &forged_target, &transition),
        Err(FeaturePresentationTransitionError::Binding)
    );
    let mut forged_authority = transition;
    forged_authority.proof_authority = true;
    assert_eq!(
        dag.verify_presentation_transition(&source, &target, &forged_authority),
        Err(FeaturePresentationTransitionError::InvalidProofAuthority)
    );
    let mut forged_bundle = bundle;
    forged_bundle.proof_authority = true;
    assert!(matches!(
        FeatureDag::restore_diagnostic_bundle(&forged_bundle, 8, &source, &target),
        Err(DiagnosticFeatureDagBundleError::InvalidProofAuthority)
    ));
}

#[test]
fn presentation_transition_enforces_cold_resource_bounds() {
    let mut dag = FeatureDag::new(1, 1, 1).unwrap();
    dag.input(0).unwrap();
    assert_eq!(
        dag.derive_presentation_transition(&[], 0),
        Err(FeaturePresentationTransitionError::Bounds)
    );
    assert_eq!(
        dag.derive_presentation_transition(&[], MAX_FEATURE_PRESENTATION_ROWS + 1),
        Err(FeaturePresentationTransitionError::Bounds)
    );
}
