use super::*;

fn snapshot(workspace: &BpOsdWorkspace) -> String {
    format!(
        "{:?} {:?}",
        (
            &workspace.bp.v2c,
            &workspace.bp.c2v,
            &workspace.bp.posterior,
            &workspace.bp.hard,
            &workspace.bp.observed
        ),
        (
            &workspace.osd.rows,
            &workspace.osd.template,
            &workspace.osd.order,
            &workspace.osd.pivot_columns,
            &workspace.osd.free_columns,
            &workspace.osd.pivot_mask,
            &workspace.osd.candidate,
            &workspace.osd.baseline,
            &workspace.osd.trial,
            workspace.osd.words
        ),
    )
}

#[test]
fn wider_code_is_refused_before_using_narrow_workspace() {
    let narrow = BinaryParityCheck::from_rows(1, [vec![0]]).unwrap();
    let wide = BinaryParityCheck::from_rows(2, [vec![0, 1]]).unwrap();
    let mut workspace =
        BpOsdWorkspace::new(&narrow, BpOsdConfig::default(), OsdMethod::Zero).unwrap();
    workspace.decode_bytes(&narrow, &[1]).unwrap();
    let before = snapshot(&workspace);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        workspace.decode_bytes(&wide, &[0]).err()
    }));
    assert!(result.is_ok(), "incompatible workspace must not panic");
    assert_eq!(result.unwrap(), Some(BpOsdError::WorkspaceGeometryMismatch));
    assert_eq!(snapshot(&workspace), before);
}

#[test]
fn each_geometry_dimension_is_checked_by_both_decode_interfaces() {
    let code = BinaryParityCheck::from_rows(2, [vec![0, 1]]).unwrap();
    let mut workspace =
        BpOsdWorkspace::new(&code, BpOsdConfig::default(), OsdMethod::Zero).unwrap();
    workspace.decode_bytes(&code, &[1]).unwrap();
    let before = snapshot(&workspace);
    let incompatible = [
        BinaryParityCheck::from_rows(3, [vec![0, 1]]).unwrap(),
        BinaryParityCheck::from_rows(2, [vec![0], vec![1]]).unwrap(),
        BinaryParityCheck::from_rows(2, [vec![0]]).unwrap(),
    ];
    for other in incompatible {
        let bytes = vec![0; other.check_count()];
        assert_eq!(
            workspace.decode_bytes(&other, &bytes).err(),
            Some(BpOsdError::WorkspaceGeometryMismatch)
        );
        let typed = vec![BinaryValue::Zero; other.check_count()];
        assert_eq!(
            workspace.decode(&other, &typed).err(),
            Some(BpOsdError::WorkspaceGeometryMismatch)
        );
        assert_eq!(snapshot(&workspace), before);
    }
    workspace.decode_bytes(&code, &[0]).unwrap();
}

#[test]
fn same_counts_do_not_admit_a_different_code() {
    let code = BinaryParityCheck::from_rows(3, [vec![0, 1], vec![2]]).unwrap();
    let different = BinaryParityCheck::from_rows(3, [vec![0], vec![1, 2]]).unwrap();
    let mut workspace = BpOsdWorkspace::new(
        &code,
        BpOsdConfig {
            maximum_iterations: 0,
            ..BpOsdConfig::default()
        },
        OsdMethod::Zero,
    )
    .unwrap();
    workspace.decode_bytes(&code, &[1, 0]).unwrap();
    let before = snapshot(&workspace);
    assert_eq!(
        workspace.decode_bytes(&different, &[1, 0]).err(),
        Some(BpOsdError::WorkspaceGeometryMismatch)
    );
    assert_eq!(
        workspace
            .decode(&different, &[BinaryValue::One, BinaryValue::Zero])
            .err(),
        Some(BpOsdError::WorkspaceGeometryMismatch)
    );
    assert_eq!(snapshot(&workspace), before);
}

#[test]
fn cloned_code_retains_workspace_binding_but_reconstruction_does_not() {
    let rows = [vec![0, 1], vec![2]];
    let code = BinaryParityCheck::from_rows(3, rows.clone()).unwrap();
    let cloned = code.clone();
    let reconstructed = BinaryParityCheck::from_rows(3, rows).unwrap();
    let mut workspace =
        BpOsdWorkspace::new(&code, BpOsdConfig::default(), OsdMethod::Zero).unwrap();
    let expected = workspace
        .decode_bytes(&code, &[1, 0])
        .unwrap()
        .candidate
        .to_vec();
    drop(code);
    assert_eq!(
        workspace.decode_bytes(&cloned, &[1, 0]).unwrap().candidate,
        expected
    );
    let before = snapshot(&workspace);
    assert_eq!(
        workspace.decode_bytes(&reconstructed, &[1, 0]).err(),
        Some(BpOsdError::WorkspaceGeometryMismatch)
    );
    assert_eq!(snapshot(&workspace), before);
}

#[test]
fn incremental_candidates_match_original_enumeration() {
    let mut seed = 0x4d59_5df4_d0f3_3173u64;
    for case in 0..40 {
        let bits = 3 + case % 7;
        let checks = 1 + case % 4;
        let mut rows = Vec::new();
        for _ in 0..checks {
            let mut row = Vec::new();
            for bit in 0..bits {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                if seed >> 63 != 0 {
                    row.push(bit);
                }
            }
            rows.push(row);
        }
        let code = BinaryParityCheck::from_rows(bits, rows).unwrap();
        let syndrome: Vec<u8> = (0..checks).map(|i| ((case >> i) & 1) as u8).collect();
        for iterations in [0, 2] {
            let config = BpOsdConfig {
                maximum_iterations: iterations,
                ..BpOsdConfig::default()
            };
            for order in 0..=20 {
                for method in [
                    OsdMethod::Disabled,
                    OsdMethod::Zero,
                    OsdMethod::CombinationSweep { order },
                    OsdMethod::Exhaustive { order },
                ] {
                    let mut expected = BpOsdWorkspace::new(&code, config, OsdMethod::Zero).unwrap();
                    let bp_iterations = expected.bp.decode(
                        &code.graph,
                        &syndrome,
                        expected.channel_llr,
                        expected.min_sum_scale,
                        iterations,
                    );
                    if bp_iterations == 0
                        && method != OsdMethod::Disabled
                        && expected.osd.solve(
                            &code.graph,
                            &syndrome,
                            &expected.bp.posterior,
                            None,
                            None,
                        )
                    {
                        let rank = (0..checks)
                            .filter(|&row| {
                                (0..bits).any(|bit| {
                                    expected.osd.rows[row * expected.osd.words + bit / 64]
                                        & (1 << (bit % 64))
                                        != 0
                                })
                            })
                            .count();
                        expected.osd.prepare_free_columns(rank);
                        let mut best: usize =
                            expected.osd.candidate.iter().map(|&v| usize::from(v)).sum();
                        let free = expected.osd.free_columns.len();
                        let masks: Vec<usize> = match method {
                            OsdMethod::Exhaustive { order } => {
                                (1..(1usize << order.min(free))).collect()
                            }
                            OsdMethod::CombinationSweep { order } => {
                                let mut masks: Vec<usize> = (0..free).map(|i| 1 << i).collect();
                                for left in 0..order.min(free) {
                                    for right in left + 1..order.min(free) {
                                        masks.push((1 << left) | (1 << right));
                                    }
                                }
                                masks
                            }
                            _ => Vec::new(),
                        };
                        for mask in masks {
                            expected.osd.trial.copy_from_slice(&expected.osd.baseline);
                            for bit in 0..free {
                                if mask & (1 << bit) != 0 {
                                    expected.osd.apply_free_delta(rank, bit);
                                }
                            }
                            let weight: usize =
                                expected.osd.trial.iter().map(|&v| usize::from(v)).sum();
                            if weight < best {
                                best = weight;
                                expected.osd.candidate.copy_from_slice(&expected.osd.trial);
                            }
                        }
                        expected.bp.hard.copy_from_slice(&expected.osd.candidate);
                    }
                    let satisfied = expected.bp.satisfies(&code.graph, &syndrome);
                    let mut actual = BpOsdWorkspace::new(&code, config, method).unwrap();
                    let result = actual.decode_bytes(&code, &syndrome).unwrap();
                    assert_eq!(result.bp_iterations, bp_iterations);
                    assert_eq!(result.posterior, expected.bp.posterior);
                    assert_eq!(result.candidate, expected.bp.hard);
                    assert_eq!(result.syndrome_satisfied, satisfied);
                    assert_eq!(
                        result.weight,
                        expected
                            .bp
                            .hard
                            .iter()
                            .map(|&v| usize::from(v))
                            .sum::<usize>()
                    );
                }
            }
        }
    }
}

#[test]
fn exhaustive_order_twenty_preserves_first_tied_mask() {
    let mut rows = [vec![0], vec![1]];
    for bit in 2..22 {
        rows[0].push(bit);
        rows[1].push(bit);
    }
    let code = BinaryParityCheck::from_rows(22, rows).unwrap();
    let mut workspace = BpOsdWorkspace::new(
        &code,
        BpOsdConfig {
            maximum_iterations: 0,
            ..BpOsdConfig::default()
        },
        OsdMethod::Exhaustive { order: 20 },
    )
    .unwrap();
    let result = workspace.decode_bytes(&code, &[1, 1]).unwrap();
    assert_eq!(result.weight, 1);
    assert_eq!(result.candidate.iter().position(|&v| v == 1), Some(2));
}
