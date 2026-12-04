use super::*;

const SECOND_REPRESENTATIVES: [usize; 3] = [1, 11, 46];
const THIRD_REPRESENTATIVES: [&[usize]; 3] = [
    &[2, 6, 7, 11, 15, 36, 40, 46, 52],
    &[1, 3, 12, 18, 21, 23, 26, 27, 33, 46, 49, 55],
    &[1, 4, 11, 13, 20, 47, 51],
];

fn next_permutation(permutation: &mut [u8; 8]) -> bool {
    let Some(pivot) = (0..permutation.len() - 1)
        .rev()
        .find(|&index| permutation[index] < permutation[index + 1])
    else {
        return false;
    };
    let successor = (pivot + 1..permutation.len())
        .rev()
        .find(|&index| permutation[pivot] < permutation[index])
        .unwrap();
    permutation.swap(pivot, successor);
    permutation[pivot + 1..].reverse();
    true
}

fn permuted_triple_index(triples: &[[u8; 3]], index: usize, permutation: &[u8; 8]) -> usize {
    let mut image = triples[index].map(|point| permutation[point as usize]);
    image.sort_unstable();
    triples.iter().position(|&triple| triple == image).unwrap()
}

fn direct_answer(n: usize, e: u64, x: usize, triple: [u8; 3]) -> bool {
    let [a, b, c] = triple.map(usize::from);
    let known_edge = |left: usize, right: usize| {
        if left == 0 || right == 0 {
            0_u32
        } else {
            let (low, high) = (left.min(right) - 1, left.max(right) - 1);
            let mut index = 0_usize;
            for row in 0..n - 1 {
                for column in row + 1..n - 1 {
                    if row == low && column == high {
                        return ((e >> index) & 1) as u32;
                    }
                    index += 1;
                }
            }
            unreachable!()
        }
    };
    let attachment = |point: usize| {
        if point == 0 {
            0_u32
        } else {
            ((x >> (point - 1)) & 1) as u32
        }
    };
    let degrees = [
        attachment(a) ^ attachment(b) ^ attachment(c),
        attachment(a) ^ known_edge(a, b) ^ known_edge(a, c),
        attachment(b) ^ known_edge(a, b) ^ known_edge(b, c),
        attachment(c) ^ known_edge(a, c) ^ known_edge(b, c),
    ];
    degrees.iter().all(|&degree| degree == degrees[0])
}

fn direct_separates(problem: &AlignmentAttachment, selected: u64) -> bool {
    let n = problem.point_count() as usize;
    let edge_count = (n - 1) * (n - 2) / 2;
    for e in 0..1_u64 << edge_count {
        for x in 0..1_usize << (n - 1) {
            for y in x + 1..1_usize << (n - 1) {
                let distinguished = problem
                    .triples()
                    .iter()
                    .enumerate()
                    .any(|(index, &triple)| {
                        selected & (1_u64 << index) != 0
                            && direct_answer(n, e, x, triple) != direct_answer(n, e, y, triple)
                    });
                if !distinguished {
                    return false;
                }
            }
        }
    }
    true
}

fn family(problem: &AlignmentAttachment, triples: &[[u8; 3]]) -> u64 {
    triples.iter().fold(0_u64, |mask, triple| {
        let index = problem
            .triples()
            .iter()
            .position(|candidate| candidate == triple)
            .unwrap();
        mask | (1_u64 << index)
    })
}

#[test]
fn published_attachment_witnesses_pass_the_exact_cut_quotient() {
    let p5 = compile_alignment_attachment(5).unwrap();
    let g5 = family(
        &p5,
        &[
            [0, 1, 2],
            [0, 1, 3],
            [0, 1, 4],
            [0, 2, 3],
            [0, 2, 4],
            [0, 3, 4],
            [1, 2, 3],
            [1, 2, 4],
            [1, 3, 4],
        ],
    );
    assert!(p5.separates(g5).unwrap());

    let p8 = compile_alignment_attachment(8).unwrap();
    let g8 = family(
        &p8,
        &[
            [0, 1, 2],
            [0, 1, 4],
            [0, 1, 5],
            [0, 2, 4],
            [0, 2, 5],
            [0, 4, 5],
            [1, 2, 3],
            [1, 2, 5],
            [1, 2, 6],
            [1, 2, 7],
            [1, 3, 6],
            [1, 3, 7],
            [1, 4, 5],
            [1, 6, 7],
            [2, 3, 6],
            [2, 3, 7],
            [2, 5, 6],
        ],
    );
    assert_eq!(g8.count_ones(), 17);
    assert_eq!(p8.clause_lookup_pool.len(), 226_368);
    assert!(p8.separates(g8).unwrap());
    assert!(!p8.separates(g8 & !(1_u64 << g8.trailing_zeros())).unwrap());
}

#[test]
fn iterative_search_reproves_g5() {
    let problem = compile_alignment_attachment(5).unwrap();
    let mut workspace = AlignmentSearchWorkspace::new(9, 1 << 18).unwrap();
    let (below, _) = search_alignment_attachment(&problem, 8, &mut workspace).unwrap();
    assert!(below.is_none());
    let (exact, _) = search_alignment_attachment(&problem, 9, &mut workspace).unwrap();
    let exact = exact.unwrap();
    assert_eq!(exact.count_ones(), 9);
    assert!(problem.separates(exact).unwrap());
}

#[test]
#[cfg(feature = "control-plane")]
fn controlled_ordering_preserves_the_exact_answer() {
    struct PackingOrder {
        pulses: u64,
    }
    impl AlignmentSearchControl for PackingOrder {
        fn steering_pending(&self) -> bool {
            false
        }

        fn safe_point(&mut self, _point: AlignmentSearchPoint) -> Result<(), AlignmentError> {
            Ok(())
        }

        fn heartbeat(&mut self, _point: AlignmentSearchPoint) -> Result<(), AlignmentError> {
            self.pulses += 1;
            Ok(())
        }

        fn ordering_active(&self, _root_candidate: Option<u32>, _root_orbit: Option<u32>) -> bool {
            true
        }

        fn score_branch(
            &mut self,
            features: AlignmentBranchFeatures,
        ) -> Result<i64, AlignmentError> {
            Ok(i64::from(features.child_packing))
        }
    }

    let problem = compile_alignment_attachment(5).unwrap();
    let mut workspace = AlignmentSearchWorkspace::new(9, 1 << 18).unwrap();
    let mut control = PackingOrder { pulses: 0 };
    let (answer, _) =
        search_alignment_attachment_controlled(&problem, 9, 1, &mut workspace, 1, &mut control)
            .unwrap();
    assert!(control.pulses > 0);
    assert_eq!(answer.unwrap().count_ones(), 9);
    assert!(problem.separates(answer.unwrap()).unwrap());
}

#[test]
fn workspace_refuses_budgets_above_the_supported_triple_count() {
    assert!(matches!(
        AlignmentSearchWorkspace::new(57, 16),
        Err(AlignmentError::Budget)
    ));
    assert!(matches!(
        AlignmentSearchWorkspace::new(u32::MAX, 16),
        Err(AlignmentError::Budget)
    ));
    let workspace = AlignmentSearchWorkspace::new(56, 16).unwrap();
    assert_eq!(workspace.frames.len(), 57);
    #[cfg(feature = "control-plane")]
    {
        assert_eq!(workspace.control_order.len(), 57);
        assert_eq!(workspace.control_order_len.len(), 57);
        assert_eq!(workspace.control_order_cursor.len(), 57);
    }
}

#[test]
fn symmetry_workspace_refuses_incompatible_searches_before_reset() {
    let small = compile_alignment_attachment(5).unwrap();
    let large = compile_alignment_attachment(6).unwrap();
    let mut workspace = AlignmentSearchWorkspace::new(6, 1024).unwrap();
    workspace.set_point_stabilizer(&small, 1).unwrap();
    workspace.seen[0] = u64::MAX;
    workspace.frames[0].selected = u64::MAX;

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        search_alignment_attachment_from(&large, 6, 1 << 10, &mut workspace)
    }));
    assert!(
        result.is_ok(),
        "incompatible symmetry geometry must not panic"
    );
    assert_eq!(result.unwrap(), Err(AlignmentError::Symmetry));
    assert_eq!(workspace.seen[0], u64::MAX);
    assert_eq!(workspace.frames[0].selected, u64::MAX);

    // The same domain still requires the family whose stabilizer was compiled.
    assert_eq!(
        search_alignment_attachment_from(&small, 6, 2, &mut workspace),
        Err(AlignmentError::Symmetry)
    );
    assert_eq!(workspace.seen[0], u64::MAX);
    assert_eq!(workspace.frames[0].selected, u64::MAX);

    // A separately compiled matching domain and an extension remain admissible.
    let matching = compile_alignment_attachment(5).unwrap();
    assert!(search_alignment_attachment_from(&matching, 6, 3, &mut workspace).is_ok());
}

#[test]
fn symmetry_workspace_refuses_compact_setup_for_another_domain() {
    let small = compile_alignment_attachment(5).unwrap();
    let large = compile_alignment_attachment(6).unwrap();
    let mut workspace = AlignmentSearchWorkspace::new(6, 1024).unwrap();
    workspace.set_point_stabilizer(&small, 1).unwrap();
    assert_eq!(
        workspace.enable_compact_seen(&large, 1 << 10),
        Err(AlignmentError::Symmetry)
    );
    assert!(workspace.compact_seen.is_empty());
    assert_eq!(workspace.seen.len(), 1024);
    assert!(workspace.enable_compact_seen(&small, 1).is_ok());
}

#[test]
fn setwise_stabilizer_canonicalizes_search_states() {
    let problem = compile_alignment_attachment(5).unwrap();
    let fixed = 1_u64;
    let mut workspace = AlignmentSearchWorkspace::new(9, 1 << 18).unwrap();
    assert_eq!(workspace.set_point_stabilizer(&problem, fixed).unwrap(), 12);
    let selected = fixed | 1_u64 << 4 | 1_u64 << 8;
    workspace.initialize_symmetry_images(selected);
    let canonical = workspace.canonical_key(selected, 0);
    let images = workspace
        .symmetry_maps
        .chunks_exact(56)
        .map(|map| {
            let mut image = 0_u64;
            let mut bits = selected;
            while bits != 0 {
                let triple = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                image |= 1_u64 << map[triple];
            }
            image
        })
        .collect::<Vec<_>>();
    for image in images {
        workspace.initialize_symmetry_images(image);
        assert_eq!(workspace.canonical_key(image, 0), canonical);
    }

    let (solution, _) = search_alignment_attachment(&problem, 9, &mut workspace).unwrap();
    assert!(problem.separates(solution.unwrap()).unwrap());
}

#[test]
fn compact_seen_keys_are_exact_and_preserve_search() {
    let problem = compile_alignment_attachment(5).unwrap();
    let mut incompatible = AlignmentSearchWorkspace::new(9, 1 << 10).unwrap();
    incompatible.set_point_stabilizer(&problem, 1).unwrap();
    assert_eq!(
        incompatible.enable_compact_seen(&problem, 3),
        Err(AlignmentError::Family)
    );
    let mut workspace = AlignmentSearchWorkspace::new(9, 1 << 18).unwrap();
    assert_eq!(workspace.enable_compact_seen(&problem, 1).unwrap(), 5 << 18);
    assert_eq!(workspace.seen_storage_bytes(), 5 << 18);
    assert_eq!(
        workspace.enable_compact_seen(&problem, 1),
        Err(AlignmentError::Workspace)
    );
    assert_eq!(
        workspace.set_point_stabilizer(&problem, 1),
        Err(AlignmentError::Workspace)
    );
    let mut keys = std::collections::HashSet::new();
    for selected in 0..1_u64 << problem.triples().len() {
        if selected & 1 != 0 && selected.count_ones() <= 9 {
            assert!(keys.insert(workspace.compact_key(selected)));
        }
    }
    assert_eq!(keys.len(), (1 << (problem.triples().len() - 1)) - 1);

    let (solution, metrics) = search_alignment_attachment(&problem, 9, &mut workspace).unwrap();
    assert!(problem.separates(solution.unwrap()).unwrap());
    let mut wide = AlignmentSearchWorkspace::new(9, 1 << 18).unwrap();
    let (_, wide_metrics) = search_alignment_attachment(&problem, 9, &mut wide).unwrap();
    assert_eq!(metrics, wide_metrics);
}

#[test]
fn cut_graph_quotient_matches_the_direct_predicate_exhaustively_at_five_points() {
    let problem = compile_alignment_attachment(5).unwrap();
    for selected in 0..1_u64 << problem.triples().len() {
        assert_eq!(
            problem.separates(selected).unwrap(),
            direct_separates(&problem, selected)
        );
    }
}

#[test]
fn residual_lower_bound_never_exceeds_exact_five_point_completion_distance() {
    let problem = compile_alignment_attachment(5).unwrap();
    let domain = 1_u64 << problem.triples().len();
    let separating = (0..domain)
        .filter(|&selected| problem.separates(selected).unwrap())
        .collect::<Vec<_>>();
    let mut quotient_values = std::collections::HashMap::new();
    let mut signature = vec![0_u8; problem.closure_signature_len()];
    for selected in 0..domain {
        let remaining = problem.triples().len() as u32 - selected.count_ones();
        let (_, bound, _) =
            problem.violation_summary(selected, problem.all_cut_mask(), remaining.min(3));
        let exact = separating
            .iter()
            .filter(|&&completion| completion & selected == selected)
            .map(|&completion| (completion ^ selected).count_ones())
            .min()
            .unwrap();
        assert!(
            bound <= exact,
            "selected={selected:#x} bound={bound} exact={exact}"
        );
        problem
            .write_closure_signature(selected, &mut signature)
            .unwrap();
        let key = (selected.count_ones(), signature.clone());
        if let Some(prior) = quotient_values.insert(key, exact) {
            assert_eq!(prior, exact, "selected={selected:#x}");
        }
    }
    assert!(quotient_values.len() < domain as usize);
}

#[test]
fn root_orbit_labels_are_invariant_under_the_compiled_stabilizer() {
    let problem = compile_alignment_attachment(8).unwrap();
    let mut workspace = AlignmentSearchWorkspace::new(12, 16).unwrap();
    assert_eq!(workspace.set_point_stabilizer(&problem, 1).unwrap(), 720);
    for map in workspace.symmetry_maps.chunks_exact(56) {
        for (candidate, &image) in map.iter().enumerate().take(problem.triples().len()) {
            assert_eq!(
                workspace.root_orbit_representative[candidate],
                workspace.root_orbit_representative[image as usize],
            );
        }
    }
}

#[test]
fn three_level_orbit_split_covers_every_anchored_family() {
    let problem = compile_alignment_attachment(8).unwrap();
    let triples = problem.triples();
    let mut permutations = Vec::with_capacity(40_320);
    let mut permutation = [0, 1, 2, 3, 4, 5, 6, 7];
    loop {
        if permuted_triple_index(triples, 0, &permutation) == 0 {
            permutations.push(permutation);
        }
        if !next_permutation(&mut permutation) {
            break;
        }
    }
    assert_eq!(permutations.len(), 720);

    for second in 1..triples.len() {
        assert!(SECOND_REPRESENTATIVES.iter().any(|&representative| {
            permutations
                .iter()
                .any(|action| permuted_triple_index(triples, second, action) == representative)
        }));
    }

    for (case, &second) in SECOND_REPRESENTATIVES.iter().enumerate() {
        let stabilizer = permutations
            .iter()
            .filter(|action| permuted_triple_index(triples, second, action) == second);
        let mut stabilizer_size = 0_usize;
        let mut covered = [false; 56];
        for action in stabilizer {
            stabilizer_size += 1;
            for &representative in THIRD_REPRESENTATIVES[case] {
                covered[permuted_triple_index(triples, representative, action)] = true;
            }
        }
        assert_eq!(stabilizer_size, [48, 24, 72][case]);
        for (third, &is_covered) in covered.iter().enumerate().take(triples.len()).skip(1) {
            if third != second {
                assert!(is_covered, "second={second} third={third}");
            }
        }
    }
}

#[test]
fn fractional_separator_refuses_overflowing_weight_totals_before_output() {
    let problem = compile_alignment_attachment(5).unwrap();
    let mut weights = vec![0.0; problem.triples().len()];
    weights[0] = f64::MAX;
    weights[1] = f64::MAX;
    let sentinel = AlignmentFractionalContext {
        cut: usize::MAX,
        clause: u64::MAX,
        weight: -1.0,
    };
    let mut contexts = vec![sentinel; problem.cut_count()];
    assert_eq!(
        problem.fractional_contexts(&weights, &mut contexts),
        Err(AlignmentError::Weights)
    );
    assert!(contexts.iter().all(|context| *context == sentinel));
    assert_eq!(
        problem.minimum_fractional_context(&weights),
        Err(AlignmentError::Weights)
    );

    // A single maximum weight is finitely summable and has a zero optimum.
    weights[1] = 0.0;
    assert_eq!(
        problem.fractional_contexts(&weights, &mut contexts),
        Ok(problem.cut_count())
    );
    assert!(contexts.iter().all(|context| context.weight == 0.0));
}

#[test]
fn gray_fractional_separator_matches_exhaustive_colourings() {
    let problem = compile_alignment_attachment(5).unwrap();
    let weights = (0..problem.triples().len())
        .map(|index| ((13 * index + 5) % 23) as f64 / 29.0)
        .collect::<Vec<_>>();
    let compiled = problem.minimum_fractional_context(&weights).unwrap();
    let mut direct = f64::INFINITY;
    for cut in 0..problem.cut_count() {
        let edge_count = problem.cut_edge_counts[cut] as usize;
        for free_colors in 0_u16..1_u16 << (edge_count - 1) {
            let colors = free_colors << 1;
            let mut weight = 0.0;
            for (triple, &triple_weight) in weights.iter().enumerate() {
                let (left, right) = problem.pair(cut, triple);
                if left != u8::MAX && (colors >> left & 1) == (colors >> right & 1) {
                    weight += triple_weight;
                }
            }
            direct = direct.min(weight);
        }
    }
    assert!((compiled.weight - direct).abs() < 1e-12);
    let replay = weights
        .iter()
        .enumerate()
        .filter(|(index, _)| compiled.clause >> *index & 1 != 0)
        .map(|(_, weight)| weight)
        .sum::<f64>();
    assert!((compiled.weight - replay).abs() < 1e-12);
    let mut batch = [compiled; 8];
    assert_eq!(problem.fractional_contexts(&weights, &mut batch), Ok(8));
    assert_eq!(batch[0], compiled);
    assert!(batch
        .windows(2)
        .all(|pair| pair[0].weight <= pair[1].weight));
    assert!(batch.windows(2).all(|pair| pair[0].cut != pair[1].cut));
    assert_eq!(
        problem.minimum_fractional_context(&weights[..9]),
        Err(AlignmentError::Weights)
    );
}
