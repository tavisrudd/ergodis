#[test]
fn trapping_set_refuses_impossible_sizes_before_allocating() {
    let code = super::QcLdpcCode::new(1, 1, 1, vec![Some(0)]).unwrap();
    for maximum_odd_checks in [1, 0] {
        for size in [usize::MAX, 2] {
            let result =
                std::panic::catch_unwind(|| code.search_trapping_set(size, maximum_odd_checks, 1));
            assert!(result.is_ok(), "impossible size {size} must not panic");
            let (answer, events) = ergodis_test_alloc::measure_allocations(|| {
                let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
                code.search_trapping_set(size, maximum_odd_checks, 1)
            });
            let answer = answer.unwrap();
            assert!(answer.answer.is_none());
            assert_eq!(answer.candidates_examined, 0);
            assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
        }
    }
}

use super::*;
use crate::field::Prime;

#[test]
fn ceph_parser_preserves_compact_coordinate_identity_at_boundary() {
    let pattern = format!("{}c", "D".repeat(usize::from(u8::MAX)));
    let layers = parse_ceph_xor_layers(usize::from(u8::MAX) + 1, &[pattern]).unwrap();
    assert_eq!(layers[0].parity, u8::MAX);
    assert_eq!(layers[0].data.last(), Some(&(u8::MAX - 1)));
    assert!(!layers[0].data.contains(&layers[0].parity));
    let oversized = format!("{}c", "D".repeat(usize::from(u8::MAX) + 1));
    assert_eq!(
        parse_ceph_xor_layers(usize::from(u8::MAX) + 2, &[oversized]),
        Err(ApplicationError::Shape)
    );
}

#[test]
fn gpu_checkpoint_batch_preserves_compact_helper_identity_at_boundary() {
    for size in [usize::from(u16::MAX) + 1, usize::from(u16::MAX) + 2] {
        let mut shards = vec![0; size];
        shards[0] = 2;
        shards[size - 1] = 1;
        let result = gpu_checkpoint_mds_same_rack_recovery(
            1,
            &shards,
            &[0, 0, 1],
            &[0],
            &[2],
            GpuCheckpointCapacities {
                nodes: &[0, 1, 0],
                same_rack: 0,
                cross_rack: 1,
            },
        );
        if size == usize::from(u16::MAX) + 1 {
            let answer = result.unwrap().unwrap();
            assert_eq!(answer.helper_shard(0, 0), Some(u16::MAX));
            assert_eq!(&*answer.node_loads, &[0, 1, 0]);
            assert_eq!(answer.cross_rack_load, 1);
            assert_eq!(shards[usize::from(answer.helper_shard(0, 0).unwrap())], 1);
        } else {
            assert!(matches!(result, Err(ApplicationError::Shape)));
        }
    }
}

#[test]
fn ceph_documented_layers_recover_through_recursive_xor_paths() {
    let layers = parse_ceph_xor_layers(
        8,
        &["_cDD_cDD".into(), "cDDD____".into(), "____cDDD".into()],
    )
    .unwrap();
    let answer = ceph_xor_repair_supports(8, &layers, 2, &[2], 10_000).unwrap();
    assert_eq!(&*answer.supports, &[Box::from([1, 3])]);
    let compressed = ceph_xor_repair_supports_compressed(8, &layers, 2, &[2], 10_000).unwrap();
    assert_eq!(compressed.support_count, 1);
    assert_eq!(compressed.first_support.as_deref(), Some([1, 3].as_slice()));

    let mut family = ceph_xor_repair_family(8, &layers, 2, &[2], 10_000).unwrap();
    let reliability = family.reliability_polynomial().unwrap();
    assert_eq!(
        &*reliability.success_counts_by_available,
        [0u32, 0, 1, 5, 10, 10, 5, 1].map(BigUint::from).as_slice()
    );
    assert_eq!(reliability.evaluate_uniform(0.5), Some(0.25));

    let aggregated = family
        .aggregate_for_scheduler(&[0, 0, 0, 1, 0, 0, 0, 0], &[3, 3], 3, 10_000)
        .unwrap();
    assert_eq!(
        aggregated.representative_support(&[1, 1]),
        Some([1, 3].as_slice())
    );
    let schedule = aggregated.problem.solve_adaptive().unwrap();
    assert_eq!(schedule.repaired_count(), 3);
    assert_eq!(&*schedule.total_loads, &[3, 3]);
}

fn diamond_layers(levels: usize) -> Vec<CephXorLayer> {
    let common = levels;
    let mut layers = Vec::with_capacity(2 * levels);
    for level in 0..levels {
        let previous = if level == 0 { common } else { level - 1 };
        for branch in 0..2 {
            layers.push(CephXorLayer {
                parity: level as u8,
                data: Box::new([previous as u8, (levels + 1 + 2 * level + branch) as u8]),
            });
        }
    }
    layers
}

#[test]
fn compressed_ceph_family_counts_diamond_fanout_without_enumeration() {
    for levels in 1..=12 {
        let layers = diamond_layers(levels);
        let answer = ceph_xor_repair_supports_compressed(
            3 * levels + 1,
            &layers,
            levels - 1,
            &(0..levels).collect::<Vec<_>>(),
            1 << 20,
        )
        .unwrap();
        assert_eq!(answer.support_count, 1u64 << levels);
        assert_eq!(answer.first_support.as_ref().unwrap().len(), levels + 1);
    }
}

#[test]
fn compressed_ceph_closure_is_allocation_free_after_setup() {
    let levels = 12;
    let layers = diamond_layers(levels);
    let unavailable = (0..levels).collect::<Vec<_>>();
    let (answer, events) = ergodis_test_alloc::measure_allocations(|| {
        ceph_xor_repair_supports_compressed(
            3 * levels + 1,
            &layers,
            levels - 1,
            &unavailable,
            1 << 20,
        )
        .unwrap()
    });
    assert_eq!(answer.support_count, 1u64 << levels);
    assert!(!answer.zdd_storage_grew);
    assert_eq!(events, Default::default());
}

#[test]
fn compressed_ceph_reports_a_cold_retry_when_the_node_hint_is_too_small() {
    let layers = parse_ceph_xor_layers(
        8,
        &["_cDD_cDD".into(), "cDDD____".into(), "____cDDD".into()],
    )
    .unwrap();
    let mut unavailable = [false; 256];
    unavailable[2] = true;
    let (attempt, events) = ergodis_test_alloc::measure_allocations(|| {
        ceph_xor_repair_family_with(8, &layers, 2, &unavailable, 10_000, 8, 64)
    });
    assert!(matches!(attempt, Err(CephBuildError::Capacity)));
    assert_eq!(events, Default::default());
    let answer = ceph_xor_repair_supports_compressed(8, &layers, 2, &[2], 10_000).unwrap();
    assert_eq!(answer.support_count, 1);
    assert!(!answer.zdd_storage_grew);
}

#[test]
fn compressed_ceph_matches_explicit_closure_on_seeded_small_layers() {
    let mut state = 0x4f1b_c3d8_a927_650eu64;
    for _ in 0..128 {
        let mut layers = Vec::with_capacity(6);
        for _ in 0..6 {
            let mut coordinates = [0u8; 3];
            for index in 0..3 {
                loop {
                    state = state
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1_442_695_040_888_963_407);
                    let candidate = (state >> 61) as u8;
                    if !coordinates[..index].contains(&candidate) {
                        coordinates[index] = candidate;
                        break;
                    }
                }
            }
            layers.push(CephXorLayer {
                parity: coordinates[0],
                data: Box::new([coordinates[1], coordinates[2]]),
            });
        }
        let target = (state as usize >> 8) & 7;
        let explicit = ceph_xor_repair_supports(8, &layers, target, &[target], 1 << 24).unwrap();
        let compressed =
            ceph_xor_repair_supports_compressed(8, &layers, target, &[target], 1 << 20).unwrap();
        assert_eq!(compressed.support_count as usize, explicit.supports.len());
        if let Some(first) = &compressed.first_support {
            assert!(explicit.supports.iter().any(|support| support == first));
        } else {
            assert!(explicit.supports.is_empty());
        }

        let mut family = ceph_xor_repair_family(8, &layers, target, &[target], 1 << 20).unwrap();
        let reliability = family.reliability_polynomial().unwrap();
        let eligible = (0..8)
            .filter(|&coordinate| coordinate != target)
            .collect::<Vec<_>>();
        let mut expected = vec![0u32; eligible.len() + 1];
        for mask in 0u16..1u16 << eligible.len() {
            let available = eligible
                .iter()
                .enumerate()
                .filter(|&(index, _)| mask & (1 << index) != 0)
                .map(|(_, &coordinate)| coordinate as u8)
                .collect::<Vec<_>>();
            if explicit.supports.iter().any(|support| {
                support
                    .iter()
                    .all(|coordinate| available.contains(coordinate))
            }) {
                expected[mask.count_ones() as usize] += 1;
            }
        }
        assert_eq!(
            &*reliability.success_counts_by_available,
            expected.into_iter().map(BigUint::from).collect::<Vec<_>>()
        );

        let resource_map = [0u8, 1, 2, 0, 1, 2, 0, 1];
        let mut expected_loads = explicit
            .supports
            .iter()
            .map(|support| {
                let mut loads = [0u32; 3];
                for &coordinate in support.iter() {
                    loads[resource_map[coordinate as usize] as usize] += 1;
                }
                loads
            })
            .collect::<Vec<_>>();
        expected_loads.sort_unstable();
        expected_loads.dedup();
        let all_loads = expected_loads.clone();
        expected_loads.retain(|right| {
            !all_loads
                .iter()
                .any(|left| left != right && left.iter().zip(right.iter()).all(|(a, b)| a <= b))
        });
        let aggregated = family
            .aggregate_for_scheduler(&resource_map, &[8, 8, 8], 1, 1 << 20)
            .unwrap();
        assert_eq!(
            aggregated
                .options
                .iter()
                .map(|option| option.loads.as_ref())
                .collect::<Vec<_>>(),
            expected_loads
                .iter()
                .map(<[u32; 3]>::as_slice)
                .collect::<Vec<_>>()
        );
        for option in &aggregated.options {
            assert!(explicit.supports.contains(&option.representative_support));
            let mut loads = [0u32; 3];
            for &coordinate in option.representative_support.iter() {
                loads[resource_map[coordinate as usize] as usize] += 1;
            }
            assert_eq!(loads.as_slice(), option.loads.as_ref());
        }
    }
}

#[test]
fn aggregate_frontier_compresses_exponential_fanout_for_scheduling() {
    let levels = 12;
    let common = levels;
    let layers = diamond_layers(levels);
    let coordinate_count = 3 * levels + 1;
    let mut resources = vec![0u8; coordinate_count];
    resources[common] = 2;
    for level in 0..levels {
        resources[levels + 1 + 2 * level] = 0;
        resources[levels + 2 + 2 * level] = 1;
    }
    let family = ceph_xor_repair_family(
        coordinate_count,
        &layers,
        levels - 1,
        &(0..levels).collect::<Vec<_>>(),
        1 << 20,
    )
    .unwrap();
    assert_eq!(family.summary().unwrap().support_count, 1 << levels);
    let aggregated = family
        .aggregate_for_scheduler(&resources, &[levels as u32, levels as u32, 2], 2, 1 << 20)
        .unwrap();
    assert_eq!(aggregated.options.len(), levels + 1);
    assert!(aggregated.options.iter().all(|option| {
        option.loads.iter().sum::<u32>() == levels as u32 + 1
            && option.loads[2] == 1
            && option.representative_support.len() == levels + 1
    }));
    let answer = aggregated.problem.solve_adaptive().unwrap();
    assert_eq!(answer.repaired_count(), 2);
    assert_eq!(&*answer.total_loads, &[levels as u64, levels as u64, 2]);
    for choice in &answer.assignment {
        assert!(aggregated.representative_support(&choice.loads).is_some());
    }
}

#[test]
fn azure_layout_scheduler_prefers_six_fragment_local_repairs() {
    let problem = azure_lrc_12_2_2_upgrade_domains(&[6, 6, 6, 6, 6, 6, 3, 0, 0], 3).unwrap();
    let answer = problem.solve_adaptive().unwrap();
    assert_eq!(answer.repaired_count(), 3);
    assert!(answer
        .assignment
        .iter()
        .all(|choice| choice.loads.iter().sum::<u32>() == 6));
}

#[test]
fn azure_counted_feasibility_is_monotone() {
    let mut state = 0x4d59_5df4_d0f3_3173u64;
    for _ in 0..2_000 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let demand = ((state >> 32) % 120) as usize;
        let multiplicities =
            std::array::from_fn(|kind| (demand / 6) as u64 + u64::from(kind < demand % 6));
        let mut capacities = [0u32; 9];
        for capacity in &mut capacities {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            *capacity = ((state >> 32) % 100) as u32;
        }
        let mut infeasible = false;
        for served in 0..=demand as u64 {
            let feasible = azure_lrc_lower_bounds(&capacities, &multiplicities, served).is_some();
            assert!(
                !infeasible || !feasible,
                "{capacities:?}, demand {demand}, served {served}"
            );
            infeasible |= !feasible;
        }
    }
}

#[test]
fn azure_counted_threshold_matches_downward_scan() {
    let check = |capacities: [u32; 9], demand: usize| {
        let multiplicities: [u64; 6] =
            std::array::from_fn(|i| (demand / 6) as u64 + u64::from(i < demand % 6));
        let maximum = (demand as u64).min(capacities[6..].iter().map(|&c| u64::from(c)).sum());
        let (served, lower) = (0..=maximum)
            .rev()
            .find_map(|served| {
                azure_lrc_lower_bounds(&capacities, &multiplicities, served)
                    .map(|lower| (served, lower))
            })
            .unwrap();
        let mut spare = served - lower.iter().sum::<u64>();
        let selected: [u64; 6] = std::array::from_fn(|i| {
            let add = spare.min(multiplicities[i] - lower[i]);
            spare -= add;
            lower[i] + add
        });
        let local = served.min(u64::from(capacities[6]));
        let global = served - local;
        let mut local_left = local;
        let mut zero_left = global.min(u64::from(capacities[7]));
        let modes: [[u64; 3]; 6] = std::array::from_fn(|i| {
            let l = selected[i].min(local_left);
            local_left -= l;
            let g0 = (selected[i] - l).min(zero_left);
            zero_left -= g0;
            [l, g0, selected[i] - l - g0]
        });
        let loads: [u64; 9] = std::array::from_fn(|i| match i {
            0..=5 => local + 2 * global - selected[i],
            6 => local,
            7 => global.min(u64::from(capacities[7])),
            _ => global.saturating_sub(u64::from(capacities[7])),
        });
        let answer = azure_lrc_12_2_2_counted(&capacities, demand);
        assert_eq!(
            (
                answer.repaired_count,
                answer.mode_counts,
                answer.total_loads
            ),
            (served, modes, loads),
            "{capacities:?}, demand {demand}"
        );
    };
    for mask in 0..512 {
        let capacities = std::array::from_fn(|i| (mask >> i) & 1);
        for demand in 0..=12 {
            check(capacities, demand);
        }
    }
    let mut state = 0x4d59_5df4_d0f3_3173u64;
    for case in 0..200 {
        let mut capacities = [0; 9];
        for capacity in &mut capacities {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            *capacity = ((state >> 32) % 65_537) as u32;
        }
        if case % 4 == 0 {
            capacities[0] = 0;
        }
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        check(capacities, ((state >> 32) % 196_609) as usize);
    }
    check([65_536; 9], 196_608);
    let large = azure_lrc_12_2_2_counted(&[65_536; 9], 196_608);
    assert_eq!(196_608 - large.repaired_count + 1, 125_116);
    assert!(large.totals_checked <= 19);
    assert_eq!(azure_lrc_12_2_2_counted(&[100; 9], 3).totals_checked, 1);
}

#[test]
fn azure_counted_threshold_does_not_allocate() {
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for _ in 0..100 {
            std::hint::black_box(azure_lrc_12_2_2_counted(&[65_536; 9], 196_608));
            std::hint::black_box(azure_lrc_12_2_2_counted(&[100; 9], 3));
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
}

#[test]
fn original_azure_options_preserve_alternatives_without_allocating() {
    let mut families = [[[0u32; 9]; 3]; 13];
    let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
        for (out, family) in families.iter_mut().zip(azure_lrc_12_2_2_options(13)) {
            *out = family;
        }
    });
    assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    assert_eq!(
        families[0],
        [
            [0, 1, 1, 1, 1, 1, 1, 0, 0],
            [1, 2, 2, 2, 2, 2, 0, 1, 0],
            [1, 2, 2, 2, 2, 2, 0, 0, 1],
        ]
    );
    assert_eq!(families[0], families[6]);
    assert_eq!(families[0], families[12]);
    // The raw emitter retains global alternatives even when compilation drops them.
    let compiled = azure_lrc_12_2_2_upgrade_domains(&[1, 1, 1, 1, 1, 1, 1, 0, 0], 1).unwrap();
    assert_eq!(compiled.solve().unwrap().repaired_count(), 1);
    assert_eq!(families[0].len(), 3);
}

#[test]
fn azure_counted_compiler_matches_enumerated_scheduler() {
    let mut state = 0x4d59_5df4_d0f3_3173u64;
    for _ in 0..1_000 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let demand_count = ((state >> 32) % 9) as usize;
        let mut capacities = [0u32; 9];
        for capacity in &mut capacities {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            *capacity = ((state >> 32) % 7) as u32;
        }
        let counted = azure_lrc_12_2_2_counted(&capacities, demand_count);
        let enumerated = azure_lrc_12_2_2_upgrade_domains(&capacities, demand_count)
            .unwrap()
            .solve_adaptive()
            .unwrap();
        assert_eq!(counted.repaired_count as usize, enumerated.repaired_count());
        assert!(counted
            .total_loads
            .iter()
            .zip(capacities)
            .all(|(&load, capacity)| load <= u64::from(capacity)));
        assert_eq!(
            counted.mode_counts.iter().flatten().sum::<u64>(),
            counted.repaired_count
        );
    }
}

#[test]
fn repair_dag_scheduler_respects_precedence_and_full_duplex_capacity() {
    let tasks = [
        RepairTask {
            predecessors: 0,
            loads: vec![1, 0].into_boxed_slice(),
        },
        RepairTask {
            predecessors: 0,
            loads: vec![0, 1].into_boxed_slice(),
        },
        RepairTask {
            predecessors: 0b11,
            loads: vec![1, 1].into_boxed_slice(),
        },
    ];
    let answer = schedule_repair_dag(&[1, 1], &tasks, 100).unwrap();
    assert_eq!(answer.slots, 2);
    assert_eq!(&*answer.task_batches[0], &[0, 1]);
    assert_eq!(&*answer.task_batches[1], &[2]);
}

/// Exhaustive feasible-subset BFS, independent of batch normalization.
fn schedule_repair_dag_exhaustive_reference(
    capacities: &[u16],
    tasks: &[RepairTask],
    budget: u64,
) -> Result<RepairDagAnswer, ApplicationError> {
    if tasks.len() > 63
        || tasks.iter().any(|task| {
            task.loads.len() != capacities.len()
                || task.predecessors >> tasks.len() != 0
                || task
                    .loads
                    .iter()
                    .zip(capacities)
                    .any(|(&load, &capacity)| load > capacity)
        })
    {
        return Err(ApplicationError::Shape);
    }
    let mut scratch = vec![0u32; capacities.len()];
    let complete = (1u64 << tasks.len()) - 1;
    let mut queue = VecDeque::from([0u64]);
    let mut distance = FxHashMap::default();
    let mut parent = FxHashMap::default();
    distance.insert(0u64, 0u16);
    let mut states_examined = 0u64;
    while let Some(done) = queue.pop_front() {
        states_examined += 1;
        if states_examined > budget {
            return Err(ApplicationError::Budget { budget });
        }
        if done == complete {
            let mut batches = Vec::new();
            let mut cursor = done;
            while cursor != 0 {
                let &(previous, batch) = parent.get(&cursor).ok_or(ApplicationError::Shape)?;
                batches.push(
                    (0..tasks.len())
                        .filter(|&task| batch & (1u64 << task) != 0)
                        .map(|task| task as u8)
                        .collect::<Vec<_>>()
                        .into_boxed_slice(),
                );
                cursor = previous;
            }
            batches.reverse();
            return Ok(RepairDagAnswer {
                slots: distance[&done],
                task_batches: batches.into_boxed_slice(),
                states_examined,
            });
        }
        let ready = tasks
            .iter()
            .enumerate()
            .filter(|(index, task)| done & (1u64 << index) == 0 && task.predecessors & !done == 0)
            .fold(0u64, |mask, (index, _)| mask | (1u64 << index));
        if batch_fits(capacities, tasks, ready, &mut scratch) {
            let next = done | ready;
            if !distance.contains_key(&next) {
                distance.insert(next, distance[&done] + 1);
                parent.insert(next, (done, ready));
                queue.push_back(next);
            }
            continue;
        }
        let mut batch = ready;
        while batch != 0 {
            if batch_fits(capacities, tasks, batch, &mut scratch) {
                let next = done | batch;
                if !distance.contains_key(&next) {
                    distance.insert(next, distance[&done] + 1);
                    parent.insert(next, (done, batch));
                    queue.push_back(next);
                }
            }
            batch = (batch - 1) & ready;
        }
    }
    Err(ApplicationError::Shape)
}

#[test]
fn repair_dag_normalized_batches_match_exhaustive_optima() {
    let mut state = 0x9E3779B97F4A7C15u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut compared = 0u32;
    for _ in 0..400 {
        let coordinates = 1 + (next() % 3) as usize;
        let count = 1 + (next() % 10) as usize;
        let capacities = (0..coordinates)
            .map(|_| 1 + (next() % 3) as u16)
            .collect::<Vec<_>>();
        let tasks = (0..count)
            .map(|index| {
                // Predecessors are restricted to earlier tasks so the DAG
                // is acyclic and the instance is usually schedulable.
                let predecessors = if index == 0 {
                    0
                } else {
                    next() & ((1u64 << index) - 1)
                };
                let loads = (0..coordinates)
                    .map(|coordinate| (next() % u64::from(capacities[coordinate] + 1)) as u16)
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                RepairTask {
                    predecessors,
                    loads,
                }
            })
            .collect::<Vec<_>>();
        let budget = (1 + next() % 4096).max(1 << count);
        let reference =
            schedule_repair_dag_exhaustive_reference(&capacities, &tasks, budget).unwrap();
        let normalized = schedule_repair_dag(&capacities, &tasks, budget).unwrap();
        assert_eq!(normalized.slots, reference.slots);
        replay_repair_schedule(&capacities, &tasks, &normalized);
        compared += 1;
    }
    assert_eq!(compared, 400);
}

#[test]
fn repair_dag_shared_templates_match_exhaustive_optima() {
    let mut state = 0xA0761D6478BD642F_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for case in 0..2400 {
        let dimensions = 1 + (next() % 3) as usize;
        let count = 6 + (next() % 5) as usize;
        let capacities: Vec<_> = (0..dimensions).map(|_| 1 + (next() % 3) as u16).collect();
        let load_count = 2 + (next() % 2) as usize;
        let load_templates: Vec<Vec<u16>> = (0..load_count)
            .map(|_| {
                capacities
                    .iter()
                    .map(|&capacity| (next() % u64::from(capacity + 1)) as u16)
                    .collect()
            })
            .collect();
        let predecessor_count = 2 + (next() % 2) as usize;
        let predecessor_templates: Vec<_> = (0..predecessor_count).map(|_| next()).collect();
        let tasks: Vec<_> = (0..count)
            .map(|index| {
                let earlier = (1_u64 << index) - 1;
                let predecessors = match next() % 4 {
                    0 => 0,
                    1 => next() & earlier,
                    2 if index != 0 => 1_u64 << (index - 1),
                    _ => {
                        predecessor_templates[(next() % predecessor_count as u64) as usize]
                            & earlier
                    }
                };
                let loads = if index % 4 == 0 {
                    vec![0; dimensions]
                } else {
                    load_templates[(next() % load_count as u64) as usize].clone()
                };
                RepairTask {
                    predecessors,
                    loads: loads.into_boxed_slice(),
                }
            })
            .collect();
        let reference =
            schedule_repair_dag_exhaustive_reference(&capacities, &tasks, 1 << count).unwrap();
        let answer = schedule_repair_dag(&capacities, &tasks, 1 << count).unwrap();
        assert_eq!(answer.slots, reference.slots, "shared-template case {case}");
        replay_repair_schedule(&capacities, &tasks, &answer);
    }

    // Equal loads do not imply interchangeable tasks: starting task 0
    // first lets its zero-load successor chain overlap task 1.
    let tasks = [(0, 1), (0, 1), (1, 0), (4, 0)].map(|(predecessors, load)| RepairTask {
        predecessors,
        loads: vec![load].into_boxed_slice(),
    });
    let reference = schedule_repair_dag_exhaustive_reference(&[1], &tasks, 16).unwrap();
    let answer = schedule_repair_dag(&[1], &tasks, 16).unwrap();
    assert_eq!(reference.slots, 3);
    assert_eq!(answer.slots, reference.slots);
    replay_repair_schedule(&[1], &tasks, &answer);
}

fn replay_repair_schedule(capacities: &[u16], tasks: &[RepairTask], answer: &RepairDagAnswer) {
    assert_eq!(answer.task_batches.len(), usize::from(answer.slots));
    let mut done = 0_u64;
    for batch in &answer.task_batches {
        assert!(!batch.is_empty());
        let mut mask = 0;
        let mut loads = vec![0_u32; capacities.len()];
        for &task in batch {
            let index = usize::from(task);
            assert!(index < tasks.len());
            let bit = 1_u64 << index;
            assert_eq!((done | mask) & bit, 0);
            assert_eq!(tasks[index].predecessors & !done, 0);
            mask |= bit;
            for (total, &load) in loads.iter_mut().zip(tasks[index].loads.iter()) {
                *total += u32::from(load);
            }
        }
        assert!(loads
            .iter()
            .zip(capacities)
            .all(|(&load, &cap)| load <= u32::from(cap)));
        done |= mask;
    }
    assert_eq!(done, (1_u64 << tasks.len()) - 1);
}

#[test]
fn repair_dag_contended_and_whole_ready_schedules_replay_without_search_allocations() {
    for contended in [true, false] {
        let width = if contended { 12 } else { 21 };
        let capacities = if contended {
            vec![3; 2]
        } else {
            vec![1; width]
        };
        let mut tasks = Vec::new();
        for layer in 0..3 {
            let predecessors = if layer == 0 {
                0
            } else {
                ((1_u64 << width) - 1) << ((layer - 1) * width)
            };
            for task in 0..width {
                let mut loads = vec![0; capacities.len()];
                loads[if contended {
                    task % 2
                } else {
                    (task + layer) % width
                }] = 1;
                tasks.push(RepairTask {
                    predecessors,
                    loads: loads.into_boxed_slice(),
                });
            }
        }
        let (answer, events) = ergodis_test_alloc::measure_allocations(|| {
            schedule_repair_dag(&capacities, &tasks, 1 << 32).unwrap()
        });
        assert_eq!(answer.slots, if contended { 6 } else { 3 });
        assert_eq!(answer.states_examined, if contended { 7 } else { 4 });
        if contended {
            assert_eq!(
                answer
                    .task_batches
                    .iter()
                    .map(|batch| batch.as_ref())
                    .collect::<Vec<_>>(),
                [
                    &[6, 7, 8, 9, 10, 11][..],
                    &[0, 1, 2, 3, 4, 5],
                    &[18, 19, 20, 21, 22, 23],
                    &[12, 13, 14, 15, 16, 17],
                    &[30, 31, 32, 33, 34, 35],
                    &[24, 25, 26, 27, 28, 29],
                ]
            );
        }
        assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
        replay_repair_schedule(&capacities, &tasks, &answer);
        assert!(matches!(
            schedule_repair_dag(&capacities, &tasks, 0),
            Err(ApplicationError::Budget { budget: 0 })
        ));
    }
}

/// The repair-DAG BFS must not allocate once it is entered. The guard
/// inside `schedule_repair_dag` brackets the search only; presizing and
/// witness serialization sit outside it deliberately.
#[test]
fn repair_dag_bfs_allocates_nothing_after_entering_the_search() {
    // A width-3, 3-layer instance whose slot capacities force the subset
    // descent, so the measured region covers both successor paths and the
    // repeated `batch_fits` calls, not only the whole-ready fast path.
    let mut tasks = Vec::new();
    for layer in 0..3u32 {
        let predecessors = if layer == 0 {
            0
        } else {
            ((1u64 << 3) - 1) << ((layer - 1) * 3)
        };
        for task in 0..3usize {
            let mut loads = vec![0u16; 2];
            loads[task % 2] = 1;
            tasks.push(RepairTask {
                predecessors,
                loads: loads.into_boxed_slice(),
            });
        }
    }
    let capacities = [1u16, 1];

    // Warm up outside the measurement so first-call one-time costs cannot
    // be mistaken for loop allocations.
    let warm = schedule_repair_dag(&capacities, &tasks, 1 << 20).unwrap();
    assert!(warm.slots > 3, "instance must force the subset descent");
    // The reservation is what makes the search allocation-free, so the
    // instance must stay inside it for this test to mean anything.
    assert!(
        warm.states_examined > 1 && warm.states_examined <= REPAIR_DAG_RESERVATION_CAP,
        "states examined outside the reservation: {}",
        warm.states_examined
    );

    for _ in 0..8 {
        // `measure_allocations` rather than the current-thread helper: the
        // guard that defines the measured region is the one inside
        // `schedule_repair_dag`, which brackets the BFS alone.
        let (answer, events) = ergodis_test_alloc::measure_allocations(|| {
            schedule_repair_dag(&capacities, &tasks, 1 << 20).unwrap()
        });
        assert_eq!(answer, warm);
        assert_eq!(
            events,
            ergodis_test_alloc::AllocationEvents::default(),
            "repair DAG BFS allocated inside the search"
        );
    }
}

#[test]
fn helper_combinations_preserve_original_order_and_budget_prefixes() {
    for width in 0..=8 {
        let values: Vec<_> = (0..width).map(|index| index * 7 + 2).collect();
        for choose in 0..=width {
            // Independent subset census followed by original-ID lexicographic order.
            let mut expected: Vec<Vec<usize>> = (0u32..1 << width)
                .filter(|mask| mask.count_ones() as usize == choose)
                .map(|mask| {
                    values
                        .iter()
                        .enumerate()
                        .filter(|(index, _)| mask & (1 << index) != 0)
                        .map(|(_, &value)| value)
                        .collect()
                })
                .collect();
            expected.sort();
            for budget in 0..=expected.len() + 1 {
                let mut actual = Vec::new();
                let result = enumerate_combinations(&values, choose, &mut actual, budget as u64);
                assert_eq!(
                    actual.iter().map(|row| row.to_vec()).collect::<Vec<_>>(),
                    expected[..budget.min(expected.len())],
                );
                assert_eq!(
                    result,
                    if budget < expected.len() {
                        Err(ApplicationError::Budget {
                            budget: budget as u64,
                        })
                    } else {
                        Ok(())
                    },
                );
            }
        }
    }
}

#[test]
fn gpu_checkpoint_general_budget_preserves_duplicate_demands() {
    for budget in 0..=4 {
        let result = gpu_checkpoint_mds_recovery(
            2,
            &[0, 1, 1, 2],
            &[0, 0, 1],
            &[0, 0],
            &[1, 1],
            &[8, 8, 8, 8, 8],
            budget,
        );
        if budget < 3 {
            assert_eq!(result.unwrap_err(), ApplicationError::Budget { budget });
        } else {
            let families = result.unwrap().materialize_families();
            assert_eq!(families.len(), 2);
            assert_eq!(families[0], families[1]);
            assert!(!families[0].is_empty());
        }
    }
}

#[test]
fn gpu_checkpoint_general_depth_is_bounded_at_source_width() {
    let shards = vec![0u16; usize::from(u16::MAX) + 1];
    for failed in [Vec::new(), vec![usize::from(u16::MAX)]] {
        let choose = shards.len() - failed.len();
        assert_eq!(
            gpu_checkpoint_mds_recovery(
                choose,
                &shards,
                &[0],
                &failed,
                &vec![0; failed.len()],
                &[65536, 65536, 0],
                0,
            )
            .unwrap_err(),
            ApplicationError::Budget { budget: 0 },
        );
    }
    let values: Vec<_> = (0..shards.len()).collect();
    let mut actual = Vec::new();
    enumerate_combinations(&values, values.len(), &mut actual, 1).unwrap();
    assert_eq!(actual.len(), 1);
    assert_eq!(&*actual[0], values);
    actual.clear();
    assert_eq!(
        enumerate_combinations(&values, values.len() - 1, &mut actual, 2),
        Err(ApplicationError::Budget { budget: 2 }),
    );
    assert_eq!(actual.len(), 2);
    assert_eq!(&*actual[0], &values[..values.len() - 1]);
    assert_eq!(&actual[1][..values.len() - 2], &values[..values.len() - 2],);
    assert_eq!(actual[1][values.len() - 2], usize::from(u16::MAX));
}

#[test]
fn gpu_checkpoint_recovery_accounts_for_rack_crossings() {
    let problem = gpu_checkpoint_mds_recovery(
        2,
        &[0, 1, 2, 3],
        &[0, 0, 1, 1],
        &[0],
        &[0],
        &[2, 2, 2, 2, 2, 1],
        10,
    )
    .unwrap();
    let answer = problem.solve_adaptive().unwrap();
    assert_eq!(answer.repaired_count(), 1);
    assert_eq!(answer.total_loads.last(), Some(&1));
}

#[test]
fn gpu_checkpoint_batch_returns_capacity_checked_helper_witnesses() {
    let answer = gpu_checkpoint_mds_same_rack_recovery(
        2,
        &[0, 1, 2, 3],
        &[0, 0, 1, 1],
        &[0],
        &[0],
        GpuCheckpointCapacities {
            nodes: &[1, 1, 1, 1],
            same_rack: 1,
            cross_rack: 1,
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(answer.failure_count, 1);
    assert_eq!(answer.data_shards, 2);
    assert_ne!(answer.helper_shard(0, 0), answer.helper_shard(0, 1));
    assert_eq!(answer.same_rack_load, 1);
    assert_eq!(answer.cross_rack_load, 1);
    assert!(answer
        .node_loads
        .iter()
        .zip([1, 1, 1, 1])
        .all(|(&load, capacity)| load <= capacity));
}

#[test]
fn gpu_checkpoint_batch_proves_a_cross_rack_bottleneck_infeasible() {
    assert!(gpu_checkpoint_mds_same_rack_recovery(
        2,
        &[0, 1, 2, 3],
        &[0, 0, 1, 1],
        &[0],
        &[0],
        GpuCheckpointCapacities {
            nodes: &[1, 1, 1, 1],
            same_rack: 2,
            cross_rack: 0,
        },
    )
    .unwrap()
    .is_none());
}

#[test]
fn gpu_checkpoint_batch_compiler_matches_helper_family_enumeration() {
    let shard_nodes = [0, 1, 2, 3, 4];
    let node_racks = [0, 0, 0, 1, 1];
    let failed = [0, 1];
    let replacements = [0, 0];
    for mask in 0u32..32 {
        let nodes: Vec<_> = (0..5)
            .map(|node| if mask & (1 << node) == 0 { 0 } else { 2 })
            .collect();
        for same_rack in 0..=4 {
            for cross_rack in 0..=4 {
                let compiled = gpu_checkpoint_mds_same_rack_recovery(
                    2,
                    &shard_nodes,
                    &node_racks,
                    &failed,
                    &replacements,
                    GpuCheckpointCapacities {
                        nodes: &nodes,
                        same_rack,
                        cross_rack,
                    },
                )
                .unwrap();
                let mut all_capacities = nodes.clone();
                all_capacities.extend([same_rack, cross_rack]);
                let enumerated = gpu_checkpoint_mds_recovery(
                    2,
                    &shard_nodes,
                    &node_racks,
                    &failed,
                    &replacements,
                    &all_capacities,
                    100,
                )
                .unwrap()
                .solve_adaptive()
                .unwrap();
                assert_eq!(compiled.is_some(), enumerated.repaired_count() == 2);
            }
        }
    }
}

#[test]
fn qc_normalized_search_finds_a_lifted_cycle_codeword() {
    let code = QcLdpcCode::new(2, 2, 2, vec![Some(0), Some(0), Some(0), Some(1)]).unwrap();
    let answer = code.find_trapping_set(4, 0, 10_000).unwrap().unwrap();
    assert_eq!(answer.odd_checks, 0);
    assert_eq!(answer.variables.len(), 4);
    assert_eq!(answer.cyclic_normalization_factor, 2);
}

#[test]
fn stopping_search_does_not_confuse_odd_degree_with_degree_one() {
    let code = QcLdpcCode::new(
        4,
        3,
        1,
        vec![
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            None,
            Some(0),
            None,
            Some(0),
            None,
            Some(0),
            Some(0),
        ],
    )
    .unwrap();
    assert!(code.find_trapping_set(3, 0, 100).unwrap().is_none());
    let stopping = code.find_stopping_set(3, 100).unwrap().unwrap();
    assert_eq!(&*stopping.variables, &[0, 1, 2]);
    assert_eq!(stopping.odd_checks, 1);
}

#[test]
fn degree_two_component_shortcut_matches_exhaustive_qc_codewords() {
    let lift = 3;
    let choices = [None, Some(0), Some(1), Some(2)];
    for mut packed in 0usize..4usize.pow(4) {
        let mut shifts = Vec::with_capacity(4);
        for _ in 0..4 {
            shifts.push(choices[packed & 3]);
            packed >>= 2;
        }
        let code = QcLdpcCode::new(2, 2, lift, shifts).unwrap();
        for size in 1..=2 * lift {
            let expected = (1usize..1usize << (2 * lift)).any(|mask| {
                if mask.count_ones() as usize != size {
                    return false;
                }
                let mut degrees = vec![0u16; 2 * lift];
                for variable in 0..2 * lift {
                    if mask & (1usize << variable) != 0 {
                        code.update_degrees(variable, &mut degrees, true);
                    }
                }
                degrees.iter().all(|degree| degree & 1 == 0)
            });
            assert_eq!(
                code.search_trapping_set(size, 0, 10_000)
                    .unwrap()
                    .answer
                    .is_some(),
                expected
            );
        }
    }
}

fn exhaustive_qc_exists(
    code: &QcLdpcCode,
    size: usize,
    maximum_odd_checks: usize,
    stopping: bool,
) -> bool {
    let variable_count = usize::from(code.variable_groups) * usize::from(code.lift);
    let check_count = usize::from(code.check_groups) * usize::from(code.lift);
    (1_usize..1_usize << variable_count).any(|mask| {
        if mask.count_ones() as usize != size {
            return false;
        }
        let mut degrees = vec![0_u16; check_count];
        for variable in 0..variable_count {
            if mask & (1 << variable) != 0 {
                code.update_degrees(variable, &mut degrees, true);
            }
        }
        if stopping {
            degrees.iter().all(|&degree| degree != 1)
        } else {
            degrees.iter().filter(|&&degree| degree & 1 != 0).count() <= maximum_odd_checks
        }
    })
}

#[test]
fn iterative_qc_search_matches_exhaustive_small_codes() {
    let choices = [None, Some(0), Some(1)];
    for mut packed in (0_usize..3_usize.pow(6)).step_by(17) {
        let mut shifts = Vec::with_capacity(6);
        for _ in 0..6 {
            shifts.push(choices[packed % 3]);
            packed /= 3;
        }
        let code = QcLdpcCode::new(2, 3, 2, shifts).unwrap();
        for size in 1..=4 {
            for maximum_odd_checks in 0..=2 {
                let expected = exhaustive_qc_exists(&code, size, maximum_odd_checks, false);
                let actual = code
                    .search_trapping_set(size, maximum_odd_checks, 1_000_000)
                    .unwrap();
                assert_eq!(actual.answer.is_some(), expected);
            }
            let expected_stopping =
                (1..=size).any(|weight| exhaustive_qc_exists(&code, weight, 0, true));
            assert_eq!(
                code.find_stopping_set(size, 1_000_000).unwrap().is_some(),
                expected_stopping
            );
        }
    }
}

#[test]
fn iterative_qc_search_preserves_budget_boundary() {
    let code = QcLdpcCode::new(1, 1, 2, vec![Some(0)]).unwrap();
    assert_eq!(
        code.search_trapping_set(1, 1, 0),
        Err(ApplicationError::Budget { budget: 0 })
    );
}

#[test]
fn iterative_qc_search_loop_allocates_nothing() {
    let code = QcLdpcCode::new(
        2,
        5,
        3,
        vec![
            Some(0),
            Some(1),
            Some(2),
            None,
            Some(0),
            Some(2),
            Some(0),
            None,
            Some(1),
            Some(2),
        ],
    )
    .unwrap();
    let (result, events) =
        ergodis_test_alloc::measure_allocations(|| code.search_trapping_set(4, 2, 1_000_000));
    result.unwrap();
    assert_eq!(events, Default::default());
}

#[test]
fn vector_repair_charges_all_subsymbols_from_one_node_once() {
    let generator =
        Matrix::new::<2>(3, 5, vec![1, 0, 0, 1, 0, 0, 1, 0, 1, 0, 0, 0, 1, 0, 1]).unwrap();
    let target = Matrix::new::<2>(3, 2, vec![1, 0, 0, 1, 0, 0]).unwrap();
    let answer = minimum_node_span_repair::<Prime<2>>(&generator, &[0, 0, 1, 2, 2], &target, 1_000)
        .unwrap()
        .unwrap();
    assert_eq!(answer.node_cost, 1);
    assert_eq!(&*answer.nodes, &[0]);
}
