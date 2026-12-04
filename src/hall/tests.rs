use super::*;
use crate::field::Prime;

#[test]
fn density_comparison_does_not_overflow() {
    for edge_count in [usize::MAX, usize::MAX / 32 + 1] {
        let result =
            std::panic::catch_unwind(|| resolve_hall_layout(1, 1, edge_count, HallLayout::Auto));
        assert!(result.is_ok(), "edge count multiplication must not panic");
        assert_eq!(result.unwrap(), HallLayout::Dense);
    }
    assert_eq!(
        resolve_hall_layout(1, 32, 0, HallLayout::Auto),
        HallLayout::Sparse
    );
    assert_eq!(
        resolve_hall_layout(1, 32, 1, HallLayout::Auto),
        HallLayout::Dense
    );
    assert_eq!(
        resolve_hall_layout(1, 33, 1, HallLayout::Auto),
        HallLayout::Sparse
    );
}

#[test]
fn impossible_sparse_view_refuses_before_size_overflow() {
    assert!(matches!(
        SparseHallView::new(u32::MAX, 0, &[], &[]),
        Err(HallError::InvalidOffsets | HallError::Overflow)
    ));
}

#[cfg(target_pointer_width = "32")]
#[test]
fn owned_offset_overflow_is_refused_before_reading_edges() {
    let edges = std::iter::once_with(|| -> (u32, u32) {
        panic!("offset count must be refused before reading edges")
    });
    assert!(matches!(
        SparseHallGraph::new(u32::MAX, 0, edges),
        Err(HallError::Overflow)
    ));
}

type Point = [u8; 2];

fn collinear<const Q: u8>(left: Point, middle: Point, right: Point) -> bool {
    let dx_left = Prime::<Q>::sub(middle[0], left[0]);
    let dy_left = Prime::<Q>::sub(middle[1], left[1]);
    let dx_right = Prime::<Q>::sub(right[0], left[0]);
    let dy_right = Prime::<Q>::sub(right[1], left[1]);
    Prime::<Q>::mul(dx_left, dy_right) == Prime::<Q>::mul(dy_left, dx_right)
}

fn projective_charge_edges<const Q: u8>(
    causal: Point,
    old_labels: &[Point],
    fibres: &[&[(Point, bool)]],
) -> Vec<(u32, u32)> {
    let mut edges = Vec::new();
    for (defect, attacks) in fibres.iter().enumerate() {
        for (label, &old_label) in old_labels.iter().enumerate() {
            if attacks.iter().any(|&(reply, secant_deleted)| {
                old_label == reply || (secant_deleted && collinear::<Q>(causal, reply, old_label))
            }) {
                edges.push((defect as u32, label as u32));
            }
        }
    }
    edges
}

fn brute_cardinality(graph: &DenseHallGraph) -> u32 {
    let base = graph.right_count as u64 + 1;
    let assignments = base.pow(graph.left_count);
    let mut best = 0_u32;
    for mut code in 0..assignments {
        let mut used = 0_u64;
        let mut count = 0_u32;
        for left in 0..graph.left_count {
            let choice = (code % base) as u32;
            code /= base;
            if choice < graph.right_count
                && graph.contains(left, choice)
                && used & (1_u64 << choice) == 0
            {
                used |= 1_u64 << choice;
                count += 1;
            } else if choice < graph.right_count {
                count = 0;
                break;
            }
        }
        best = best.max(count);
    }
    best
}

fn next_u32(state: &mut u64) -> u32 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1);
    (*state >> 32) as u32
}

/// Generated bipartite instance at a requested per-mille density, kept in
/// both layouts plus the caller-owned CSR slices the private API uses.
struct ParityInstance {
    left: u32,
    right: u32,
    dense: DenseHallGraph,
    sparse: SparseHallGraph,
    offsets: Vec<u32>,
    neighbors: Vec<u32>,
    edges: Vec<(u32, u32)>,
}

fn parity_instance(left: u32, right: u32, density_per_mille: u32, seed: u64) -> ParityInstance {
    let mut state = seed;
    let mut edges = Vec::new();
    let mut offsets = vec![0_u32];
    let mut neighbors = Vec::new();
    for source in 0..left {
        for target in 0..right {
            if next_u32(&mut state) % 1_000 < density_per_mille {
                edges.push((source, target));
                neighbors.push(target);
            }
        }
        offsets.push(neighbors.len() as u32);
    }
    ParityInstance {
        left,
        right,
        dense: DenseHallGraph::new(left, right, edges.iter().copied()).unwrap(),
        sparse: SparseHallGraph::new(left, right, edges.iter().copied()).unwrap(),
        offsets,
        neighbors,
        edges,
    }
}

fn snapshot(result: &HallResult<'_>) -> (HallOutcome, u32, Vec<u32>, Vec<u32>) {
    let deficient_left = (0..result.left_count)
        .filter(|&left| result.deficient_left_contains(left))
        .collect();
    let deficient_right = (0..result.right_count)
        .filter(|&right| result.deficient_right_contains(right))
        .collect();
    (
        result.outcome(),
        result.cardinality(),
        deficient_left,
        deficient_right,
    )
}

#[test]
fn sparse_and_dense_agree_on_generated_instances_across_densities_and_sizes() {
    let mut workspace = HallWorkspace::new(96, 192).unwrap();
    let mut seed = 0x5eed_0000_0000_0001_u64;
    for &(left, right) in &[(8_u32, 8_u32), (24, 32), (64, 64), (48, 192), (96, 96)] {
        for &density in &[5_u32, 10, 20, 31, 50, 125, 250, 500, 900] {
            for trial in 0..4 {
                seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
                let instance = parity_instance(left, right, density, seed ^ trial);

                let dense = solve_hall(&instance.dense, &mut workspace).unwrap();
                let dense_snapshot = snapshot(&dense);
                verify_hall_result(&instance.dense, &dense).unwrap();

                let view = SparseHallView::new(
                    instance.left,
                    instance.right,
                    &instance.offsets,
                    &instance.neighbors,
                )
                .unwrap();
                let sparse = solve_hall_sparse(view, &mut workspace).unwrap();
                let sparse_snapshot = snapshot(&sparse);
                let sparse_lists = (
                    workspace.deficient_left_indices().to_vec(),
                    workspace.deficient_right_indices().to_vec(),
                );

                let owned = solve_hall_sparse(instance.sparse.view(), &mut workspace).unwrap();
                let owned_snapshot = snapshot(&owned);

                let auto = HallGraph::compile(
                    instance.left,
                    instance.right,
                    instance.edges.iter().copied(),
                    HallLayout::Auto,
                )
                .unwrap();
                let auto_result = solve_hall_graph(&auto, &mut workspace).unwrap();
                let auto_snapshot = snapshot(&auto_result);
                verify_hall_graph_result(&auto, &auto_result).unwrap();

                let label = format!("{left}x{right}@{density} trial {trial}");
                assert_eq!(dense_snapshot, sparse_snapshot, "borrowed CSR: {label}");
                assert_eq!(dense_snapshot, owned_snapshot, "owned CSR: {label}");
                assert_eq!(dense_snapshot, auto_snapshot, "auto layout: {label}");
                assert_eq!(sparse_lists.0, dense_snapshot.2, "left list: {label}");
                assert_eq!(sparse_lists.1, dense_snapshot.3, "right list: {label}");
                assert_eq!(
                    auto.layout(),
                    resolve_hall_layout(left, right, instance.edges.len(), HallLayout::Auto),
                    "selector: {label}"
                );
            }
        }
    }
}

#[test]
fn the_automatic_selector_follows_the_traffic_crossover() {
    // The neutral point is one neighbour per thirty-two right vertices;
    // below it the CSR pool wins, at and above it the bitmap does.
    assert_eq!(
        resolve_hall_layout(64, 640, 64 * 19, HallLayout::Auto),
        HallLayout::Sparse
    );
    assert_eq!(
        resolve_hall_layout(64, 640, 64 * 20, HallLayout::Auto),
        HallLayout::Dense,
        "an exact tie at one neighbour per thirty-two goes to the bitmap"
    );
    assert_eq!(
        resolve_hall_layout(64, 640, 64 * 21, HallLayout::Auto),
        HallLayout::Dense
    );
    assert_eq!(
        resolve_hall_layout(64, 640, 0, HallLayout::Dense),
        HallLayout::Dense
    );
    assert_eq!(
        resolve_hall_layout(64, 640, 64 * 640, HallLayout::Sparse),
        HallLayout::Sparse
    );
}

#[test]
fn repeated_entry_into_both_backends_allocates_nothing_after_warm_up() {
    let instance = parity_instance(48, 96, 40, 0x00c1_0540_0000_0001);
    let deficient = parity_instance(48, 24, 30, 0x00c1_0540_0000_0002);
    let mut workspace = HallWorkspace::new(48, 96).unwrap();
    let view = SparseHallView::new(48, 96, &instance.offsets, &instance.neighbors).unwrap();
    let deficient_view =
        SparseHallView::new(48, 24, &deficient.offsets, &deficient.neighbors).unwrap();

    // Warm up outside the measurement so any lazy one-time setup is paid.
    for _ in 0..8 {
        solve_hall(&instance.dense, &mut workspace).unwrap();
        solve_hall_sparse(view, &mut workspace).unwrap();
        solve_hall(&deficient.dense, &mut workspace).unwrap();
        solve_hall_sparse(deficient_view, &mut workspace).unwrap();
    }

    let (checksum, events) = ergodis_test_alloc::measure_allocations(|| {
        let mut checksum = 0_u64;
        for _ in 0..64 {
            checksum += u64::from(
                solve_hall(&instance.dense, &mut workspace)
                    .unwrap()
                    .cardinality(),
            );
            checksum += u64::from(
                solve_hall_sparse(view, &mut workspace)
                    .unwrap()
                    .cardinality(),
            );
            checksum += u64::from(
                solve_hall(&deficient.dense, &mut workspace)
                    .unwrap()
                    .deficiency(),
            );
            checksum += u64::from(
                solve_hall_sparse(deficient_view, &mut workspace)
                    .unwrap()
                    .deficiency(),
            );
        }
        checksum
    });
    assert!(checksum > 0);
    assert_eq!(events, Default::default());
}

#[test]
fn imported_matching_fixtures_reproduce_exactly() {
    // Ported verbatim from the predecessor implementation's own tests so
    // this kernel stays pinned to that implementation's recorded answers.
    let mut workspace = HallWorkspace::new(4, 4).unwrap();

    let offsets = [0_u32, 2, 3, 4];
    let neighbors = [0_u32, 1, 1, 2];
    let view = SparseHallView::new(3, 3, &offsets, &neighbors).unwrap();
    let result = solve_hall_sparse(view, &mut workspace).unwrap();
    assert_eq!(result.outcome(), HallOutcome::Saturated);
    let matching = workspace.matching().to_vec();
    assert!(matching.iter().all(|&right| right != NONE));
    assert_eq!(
        matching
            .iter()
            .copied()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        3
    );

    let offsets = [0_u32, 1, 2, 4, 5];
    let neighbors = [0_u32, 0, 0, 1, 2];
    let view = SparseHallView::new(4, 3, &offsets, &neighbors).unwrap();
    let result = solve_hall_sparse(view, &mut workspace).unwrap();
    assert_eq!(
        result.outcome(),
        HallOutcome::Deficient {
            left_size: 2,
            neighborhood_size: 1,
        }
    );
    assert_eq!(workspace.deficient_left_indices(), &[0, 1]);
    assert_eq!(workspace.deficient_right_indices(), &[0]);

    // The private `hall-certify` replay case.
    let offsets = [0_u32, 1, 2, 3];
    let neighbors = [0_u32, 0, 1];
    let view = SparseHallView::new(3, 2, &offsets, &neighbors).unwrap();
    let result = solve_hall_sparse(view, &mut workspace).unwrap();
    assert_eq!(
        result.outcome(),
        HallOutcome::Deficient {
            left_size: 2,
            neighborhood_size: 1,
        }
    );
    assert_eq!(workspace.deficient_left_indices(), &[0, 1]);
    assert_eq!(workspace.deficient_right_indices(), &[0]);

    assert_eq!(
        SparseHallView::new(1, 1, &[0, 1], &[1]).unwrap_err(),
        HallError::InvalidEndpoint
    );
    assert_eq!(
        SparseHallView::new(1, 2, &[0, 2], &[1]).unwrap_err(),
        HallError::InvalidOffsets
    );
}

#[test]
fn exhaustive_four_by_four_csr_matches_brute_force_hall() {
    // The private kernel's exhaustive gate, re-run against the promoted
    // sparse path and cross-checked against the dense path on every graph.
    fn can_saturate(
        left: usize,
        left_count: usize,
        offsets: &[u32],
        neighbors: &[u32],
        used_right: u32,
    ) -> bool {
        if left == left_count {
            return true;
        }
        neighbors[offsets[left] as usize..offsets[left + 1] as usize]
            .iter()
            .any(|&right| {
                used_right & (1 << right) == 0
                    && can_saturate(
                        left + 1,
                        left_count,
                        offsets,
                        neighbors,
                        used_right | (1 << right),
                    )
            })
    }

    let mut workspace = HallWorkspace::new(4, 4).unwrap();
    for graph in 0_u32..(1 << 16) {
        let mut offsets = Vec::with_capacity(5);
        let mut neighbors = Vec::with_capacity(16);
        let mut edges = Vec::with_capacity(16);
        offsets.push(0);
        for left in 0..4_u32 {
            for right in 0..4_u32 {
                if graph & (1 << (4 * left + right)) != 0 {
                    neighbors.push(right);
                    edges.push((left, right));
                }
            }
            offsets.push(neighbors.len() as u32);
        }
        let expected = can_saturate(0, 4, &offsets, &neighbors, 0);
        let view = SparseHallView::new(4, 4, &offsets, &neighbors).unwrap();
        let sparse = solve_hall_sparse(view, &mut workspace).unwrap();
        let sparse_snapshot = snapshot(&sparse);
        let sparse_lists = (
            workspace.deficient_left_indices().to_vec(),
            workspace.deficient_right_indices().to_vec(),
        );
        assert_eq!(
            sparse_snapshot.0 == HallOutcome::Saturated,
            expected,
            "graph={graph:#x}"
        );

        let dense = DenseHallGraph::new(4, 4, edges).unwrap();
        let dense_result = solve_hall(&dense, &mut workspace).unwrap();
        assert_eq!(snapshot(&dense_result), sparse_snapshot, "graph={graph:#x}");
        verify_hall_result(&dense, &dense_result).unwrap();

        if let HallOutcome::Deficient {
            left_size,
            neighborhood_size,
        } = sparse_snapshot.0
        {
            let mut exact_neighborhood = 0_u32;
            for &left in &sparse_lists.0 {
                for &right in
                    &neighbors[offsets[left as usize] as usize..offsets[left as usize + 1] as usize]
                {
                    exact_neighborhood |= 1 << right;
                }
            }
            assert_eq!(exact_neighborhood.count_ones() as usize, neighborhood_size);
            assert_eq!(left_size, sparse_lists.0.len());
            assert!(neighborhood_size < left_size);
        }
    }
}

#[test]
fn exhaustive_small_graphs_match_brute_force_and_replay() {
    let mut workspace = HallWorkspace::new(3, 4).unwrap();
    for mask in 0_u32..1 << 12 {
        let edges = (0..3).flat_map(|left| {
            (0..4).filter_map(move |right| {
                ((mask >> (4 * left + right)) & 1 != 0).then_some((left, right))
            })
        });
        let graph = DenseHallGraph::new(3, 4, edges).unwrap();
        let expected = brute_cardinality(&graph);
        let result = solve_hall(&graph, &mut workspace).unwrap();
        assert_eq!(result.cardinality(), expected);
        verify_hall_result(&graph, &result).unwrap();
    }
}

#[test]
fn extracts_and_streams_an_exact_deficient_set_without_workspace_growth() {
    let graph = DenseHallGraph::new(4, 4, [(0, 0), (1, 0), (2, 1), (3, 2), (3, 3)]).unwrap();
    let mut workspace = HallWorkspace::new(4, 4).unwrap();
    let pointers = (
        workspace.left_match.as_ptr(),
        workspace.right_match.as_ptr(),
        workspace.queue.as_ptr(),
    );
    let mut bytes = Vec::new();
    for _ in 0..100 {
        let result = solve_hall(&graph, &mut workspace).unwrap();
        assert!(!result.is_saturated());
        assert_eq!(result.deficiency(), 1);
        assert!(result.deficient_left_contains(0));
        assert!(result.deficient_left_contains(1));
        assert!(result.deficient_right_contains(0));
        verify_hall_result(&graph, &result).unwrap();
        bytes.clear();
        result.write_certificate(&mut bytes).unwrap();
        assert_eq!(&bytes[..8], &CERTIFICATE_MAGIC);
        verify_hall_certificate(&graph, bytes.as_slice()).unwrap();
    }
    assert_eq!(workspace.left_match.as_ptr(), pointers.0);
    assert_eq!(workspace.right_match.as_ptr(), pointers.1);
    assert_eq!(workspace.queue.as_ptr(), pointers.2);
}

#[test]
fn matching_and_deficiency_loop_allocates_nothing() {
    let graph = DenseHallGraph::new(4, 4, [(0, 0), (1, 0), (2, 1), (3, 2), (3, 3)]).unwrap();
    let mut workspace = HallWorkspace::new(4, 4).unwrap();
    let (summary, events) = ergodis_test_alloc::measure_allocations(|| {
        let result = solve_hall(&graph, &mut workspace).unwrap();
        (result.cardinality(), result.deficiency())
    });
    assert_eq!(summary, (3, 1));
    assert_eq!(events, Default::default());
}

#[test]
fn hall_q11_reply_resource_graph_repairs_the_causal_collision() {
    // Projective q=11 one-to-many witness. Right labels are the two consumed
    // certificate replies (2,9) and (7,10); the second new defect can use
    // only the latter. The causal label alone branches, while the complete
    // exchange admits the distinct resource assignment. This does not yet
    // transport the second resource to a distinct ancestral defect label.
    let graph = DenseHallGraph::new(2, 2, [(0, 0), (0, 1), (1, 1)]).unwrap();
    let mut workspace = HallWorkspace::new(2, 2).unwrap();
    let result = solve_hall(&graph, &mut workspace).unwrap();
    assert!(result.is_saturated());
    assert_eq!(result.matched_right(0), Some(0));
    assert_eq!(result.matched_right(1), Some(1));
    verify_hall_result(&graph, &result).unwrap();

    // Removing the secant-deleted (2,9) repair yields the exact two-to-one
    // causal collision and a replayable deficiency-one obstruction.
    let causal_only = DenseHallGraph::new(2, 2, [(0, 1), (1, 1)]).unwrap();
    let result = solve_hall(&causal_only, &mut workspace).unwrap();
    assert!(!result.is_saturated());
    assert_eq!(result.deficiency(), 1);
    assert!(result.deficient_left_contains(0));
    assert!(result.deficient_left_contains(1));
    assert!(result.deficient_right_contains(1));
    verify_hall_result(&causal_only, &result).unwrap();
}

#[test]
fn hall_deletion_secants_lift_reply_resources_to_distinct_old_labels() {
    let q11_labels = [[3, 7], [4, 4], [4, 10], [6, 0], [7, 0], [7, 10], [8, 9]];
    let q11_first = [([2, 9], true), ([7, 10], false)];
    let q11_second = [([7, 10], false)];
    let q11_edges = projective_charge_edges::<11>([7, 10], &q11_labels, &[&q11_first, &q11_second]);
    let q11 = DenseHallGraph::new(2, q11_labels.len() as u32, q11_edges).unwrap();
    let mut workspace = HallWorkspace::new(2, 27).unwrap();
    let result = solve_hall(&q11, &mut workspace).unwrap();
    assert!(result.is_saturated());
    assert_eq!(result.matched_right(0), Some(0)); // (3,7), on the deletion secant.
    assert_eq!(result.matched_right(1), Some(5)); // causal label (7,10).

    let q23_type_i_labels = [
        [5, 2],
        [5, 9],
        [5, 10],
        [6, 18],
        [6, 21],
        [9, 10],
        [10, 13],
        [11, 3],
        [11, 9],
        [11, 16],
        [11, 18],
        [12, 15],
        [12, 17],
        [14, 11],
        [14, 16],
        [15, 2],
        [16, 13],
        [16, 17],
        [16, 22],
        [17, 19],
        [19, 3],
        [19, 14],
        [20, 13],
        [20, 14],
        [21, 16],
        [22, 14],
        [22, 18],
    ];
    let type_i_attack = [([5, 13], true)];
    let type_i_edges =
        projective_charge_edges::<23>([12, 15], &q23_type_i_labels, &[&type_i_attack]);
    assert_eq!(type_i_edges.len(), 3);
    let type_i = DenseHallGraph::new(1, q23_type_i_labels.len() as u32, type_i_edges).unwrap();
    let result = solve_hall(&type_i, &mut workspace).unwrap();
    assert!(result.is_saturated());

    let q23_type_ii_labels = [[20, 17], [22, 20]];
    let type_ii_attack = [([8, 20], true)];
    let type_ii_edges =
        projective_charge_edges::<23>([20, 17], &q23_type_ii_labels, &[&type_ii_attack]);
    assert_eq!(type_ii_edges, [(0, 0)]);
    let type_ii = DenseHallGraph::new(1, 2, type_ii_edges).unwrap();
    let result = solve_hall(&type_ii, &mut workspace).unwrap();
    assert!(result.is_saturated());
    // Type III has the identical local state and causal move.
}

#[test]
fn hall_bounded_q11_scout_extracts_a_projective_hall_deficit() {
    let old_labels = [[4, 9], [6, 1]];
    let first = [([6, 1], false), ([10, 10], true)];
    let second = [([3, 8], true), ([6, 1], false)];
    let edges = projective_charge_edges::<11>([6, 1], &old_labels, &[&first, &second]);
    assert_eq!(edges, [(0, 1), (1, 1)]);
    let graph = DenseHallGraph::new(2, 2, edges).unwrap();
    let mut workspace = HallWorkspace::new(2, 2).unwrap();
    let result = solve_hall(&graph, &mut workspace).unwrap();
    assert!(!result.is_saturated());
    assert_eq!(result.deficiency(), 1);
    assert!(result.deficient_left_contains(0));
    assert!(result.deficient_left_contains(1));
    assert!(result.deficient_right_contains(1));
    verify_hall_result(&graph, &result).unwrap();
}

#[test]
fn sparse_offsets_layout_respects_native_limit() {
    let first_invalid = isize::MAX as usize / std::mem::size_of::<u32>() + 1;
    assert!(check_sparse_offsets_layout(first_invalid - 1).is_ok());
    assert_eq!(
        check_sparse_offsets_layout(first_invalid),
        Err(HallError::Overflow)
    );
}

#[cfg(target_pointer_width = "32")]
#[test]
fn sparse_graph_refuses_32_bit_offset_layout_overflow() {
    assert!(matches!(
        SparseHallGraph::new((1 << 29) - 1, 0, []),
        Err(HallError::Overflow)
    ));
}

#[test]
fn sparse_graph_builds_small_offsets() {
    let graph = SparseHallGraph::new(2, 3, [(0, 2), (1, 1)]).unwrap();
    assert_eq!(&*graph.offsets, &[0, 1, 2]);
    assert_eq!(&*graph.neighbors, &[2, 1]);
}

#[test]
fn failed_augmenting_trees_preserve_matching_and_certificates() {
    let mut old = HallWorkspace::new(128, 128).unwrap();
    let mut new = HallWorkspace::new(128, 128).unwrap();
    for &(left, right) in &[(0, 0), (7, 5), (8, 8), (16, 12), (24, 32), (64, 64)] {
        for &density in &[0, 30, 125, 500, 1000] {
            for seed in 0..8u64 {
                let instance =
                    parity_instance(left, right, density, seed.wrapping_mul(0x9e37_79b9));
                let mut old_edges = 0;
                let mut new_edges = 0;
                let reference =
                    solve_dense_impl::<false, true>(&instance.dense, &mut old, &mut old_edges)
                        .unwrap();
                verify_dense(&instance.dense, &reference).unwrap();
                let mut old_certificate = Vec::new();
                reference.write_certificate(&mut old_certificate).unwrap();
                let actual =
                    solve_dense_impl::<true, true>(&instance.dense, &mut new, &mut new_edges)
                        .unwrap();
                verify_dense(&instance.dense, &actual).unwrap();
                let mut new_certificate = Vec::new();
                actual.write_certificate(&mut new_certificate).unwrap();
                assert_eq!(
                    old_certificate, new_certificate,
                    "dense {left} {right} {density} {seed}"
                );
                let sparse = instance.sparse.view();
                let reference =
                    solve_sparse_impl::<false, true>(&sparse, &mut old, &mut old_edges).unwrap();
                verify_sparse(&sparse, &reference).unwrap();
                let mut old_certificate = Vec::new();
                reference.write_certificate(&mut old_certificate).unwrap();
                let actual =
                    solve_sparse_impl::<true, true>(&sparse, &mut new, &mut new_edges).unwrap();
                verify_sparse(&sparse, &actual).unwrap();
                let mut new_certificate = Vec::new();
                actual.write_certificate(&mut new_certificate).unwrap();
                assert_eq!(
                    old_certificate, new_certificate,
                    "sparse {left} {right} {density} {seed}"
                );
            }
        }
    }
}

#[test]
fn deficient_component_is_not_rescanned_after_failure() {
    let edges: Vec<_> = (0..128)
        .flat_map(|left| (0..64).map(move |right| (left, right)))
        .collect();
    let graph = DenseHallGraph::new(128, 64, edges.iter().copied()).unwrap();
    let sparse = SparseHallGraph::new(128, 64, edges).unwrap();
    let mut old = HallWorkspace::new(128, 64).unwrap();
    let mut new = HallWorkspace::new(128, 64).unwrap();
    let mut old_edges = 0;
    let mut new_edges = 0;
    let reference = solve_dense_impl::<false, true>(&graph, &mut old, &mut old_edges).unwrap();
    assert_eq!(reference.cardinality(), 64);
    let mut old_certificate = Vec::new();
    reference.write_certificate(&mut old_certificate).unwrap();
    let actual = solve_dense_impl::<true, true>(&graph, &mut new, &mut new_edges).unwrap();
    let mut new_certificate = Vec::new();
    actual.write_certificate(&mut new_certificate).unwrap();
    assert_eq!(old_certificate, new_certificate);
    assert_eq!(old_edges, 268_320);
    assert_eq!(new_edges, 10_272);
    let view = sparse.view();
    old_edges = 0;
    new_edges = 0;
    let reference = solve_sparse_impl::<false, true>(&view, &mut old, &mut old_edges).unwrap();
    let mut old_certificate = Vec::new();
    reference.write_certificate(&mut old_certificate).unwrap();
    let actual = solve_sparse_impl::<true, true>(&view, &mut new, &mut new_edges).unwrap();
    let mut new_certificate = Vec::new();
    actual.write_certificate(&mut new_certificate).unwrap();
    assert_eq!(old_certificate, new_certificate);
    assert_eq!(old_edges, 268_320);
    assert_eq!(new_edges, 10_272);
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..10 {
            assert_eq!(solve_hall(&graph, &mut new).unwrap().cardinality(), 64);
            assert_eq!(solve_hall_sparse(view, &mut new).unwrap().cardinality(), 64);
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn failed_trees_preserve_borrowed_csr_order_and_duplicate_edges() {
    let mut old = HallWorkspace::new(24, 24).unwrap();
    let mut new = HallWorkspace::new(24, 24).unwrap();
    for seed in 0..32 {
        let instance = parity_instance(24, 16, 250, seed);
        let mut offsets = vec![0u32];
        let mut neighbors = Vec::new();
        for row in instance.offsets.windows(2) {
            let values = &instance.neighbors[row[0] as usize..row[1] as usize];
            for &value in values.iter().rev() {
                neighbors.push(value);
                if value % 3 == 0 {
                    neighbors.push(value);
                }
            }
            offsets.push(neighbors.len() as u32);
        }
        let view = SparseHallView::new(24, 16, &offsets, &neighbors).unwrap();
        let reference = solve_sparse_impl::<false, false>(&view, &mut old, &mut 0).unwrap();
        verify_sparse(&view, &reference).unwrap();
        let mut expected = Vec::new();
        reference.write_certificate(&mut expected).unwrap();
        let actual = solve_sparse_impl::<true, false>(&view, &mut new, &mut 0).unwrap();
        verify_sparse(&view, &actual).unwrap();
        let mut result = Vec::new();
        actual.write_certificate(&mut result).unwrap();
        assert_eq!(expected, result, "seed {seed}");
    }
}
