use super::*;

#[test]
fn incompatible_plane_is_refused_without_panicking() {
    let small = ProjectivePlane::ternary(9).unwrap();
    let large = ProjectivePlane::ternary(27).unwrap();
    let mut state = MaximalPointAugmentor::new(&small);
    let before = format!("{state:?}");
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| state.push(&large, 756)));
    assert!(
        result.is_ok(),
        "a different plane must be refused before indexing"
    );
    assert_eq!(result.unwrap(), AugmentResult::InvalidPoint);
    assert_eq!(state.summary().selected_count(), 0);
    assert_eq!(format!("{state:?}"), before);
    assert_eq!(state.push(&small, 0), AugmentResult::Added);
    let before = format!("{state:?}");
    assert_eq!(state.push(&large, 1), AugmentResult::InvalidPoint);
    assert_eq!(format!("{state:?}"), before);
}

#[test]
fn incompatible_plane_pop_leaves_selection_and_degrees_unchanged() {
    let small = ProjectivePlane::ternary(9).unwrap();
    let large = ProjectivePlane::ternary(27).unwrap();
    let mut state = MaximalPointAugmentor::new(&small);
    assert_eq!(state.push(&small, 0), AugmentResult::Added);
    let before = format!("{state:?}");
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| state.pop(&large, 0)));
    assert!(
        result.is_ok(),
        "a different plane must be refused before indexing"
    );
    assert_eq!(result.unwrap(), Err(FixedMaximalError::InvalidPlane));
    assert_eq!(format!("{state:?}"), before);
    state.pop(&small, 0).unwrap();
    assert_eq!(state.summary().selected_count(), 0);
}

/// The per-degree elementary scan the collapsed implementation replaced:
/// one fold per degree, retained as the differential reference.
fn signed_flip_reachability_elementary(
    degrees: impl IntoIterator<Item = u8>,
    budget: usize,
) -> [u64; 20] {
    let mut reachable = [0u64; 20];
    reachable[0] = 1u64 << 32;
    for degree in degrees {
        let Some((direction, cost)) = flip_direction_cost(degree) else {
            continue;
        };
        let cost = usize::from(cost);
        if cost > budget {
            continue;
        }
        for used in (cost..=budget).rev() {
            let shifted = if direction > 0 {
                reachable[used - cost] << 1
            } else {
                reachable[used - cost] >> 1
            };
            reachable[used] |= shifted;
        }
    }
    reachable
}

/// The per-bound mask construction the scanned implementation replaced,
/// retained as the differential reference.
fn build_threshold_masks_per_bound(targets: &[DegreeTarget]) -> ThresholdMasks {
    let mut offsets = [0; DEGREE_BINS];
    let mut limits = [0; DEGREE_BINS];
    let mut lower = Vec::new();
    let mut upper = Vec::new();
    for degree in 0..DEGREE_BINS {
        offsets[degree] = lower.len() as u32;
        let maximum = targets
            .iter()
            .map(|target| target.tails[degree])
            .max()
            .unwrap_or(0);
        limits[degree] = maximum + 1;
        for bound in 0..=maximum + 1 {
            let mut lower_words = [0u64; TARGET_WORDS];
            let mut upper_words = [0u64; TARGET_WORDS];
            for (target_index, target) in targets.iter().enumerate() {
                let value = target.tails[degree];
                if value >= bound {
                    lower_words[target_index >> 6] |= 1u64 << (target_index & 63);
                }
                if value <= bound {
                    upper_words[target_index >> 6] |= 1u64 << (target_index & 63);
                }
            }
            lower.extend_from_slice(&lower_words);
            upper.extend_from_slice(&upper_words);
        }
    }
    ThresholdMasks {
        offsets,
        limits,
        lower: lower.into_boxed_slice(),
        upper: upper.into_boxed_slice(),
    }
}

/// Seat points until the set has exactly `depth` members.
fn seated_state(
    plane: &ProjectivePlane,
    depth: usize,
) -> Result<MaximalPointAugmentor, FixedMaximalError> {
    let mut state = MaximalPointAugmentor::new(plane);
    state.validate_plane(plane)?;
    let mut candidate = 0;
    while usize::from(state.summary().selected_count()) != depth {
        if state.push_unchecked(plane, candidate) == AugmentResult::Added {
            candidate += 37;
            candidate %= plane.points().len();
        } else {
            candidate += 1;
            candidate %= plane.points().len();
        }
    }
    Ok(state)
}

#[test]
fn collapsed_flip_scan_matches_the_elementary_scan_on_the_real_plane() {
    let plane = ProjectivePlane::ternary(27).unwrap();
    for seated in [0usize, 1, 8, 32, 54] {
        let state = seated_state(&plane, seated).unwrap();
        let degrees = state.line_degrees();
        assert_eq!(degrees.len(), GF27_LINE_COUNT);
        for budget in 0..20 {
            assert_eq!(
                signed_flip_reachability(degrees.iter().copied(), budget),
                signed_flip_reachability_elementary(degrees.iter().copied(), budget),
                "seated {seated} budget {budget}"
            );
        }
    }
}

#[test]
fn collapsed_flip_scan_matches_on_every_pencil_of_the_real_plane() {
    let plane = ProjectivePlane::ternary(27).unwrap();
    let state = seated_state(&plane, 24).unwrap();
    let degrees = state.line_degrees();
    for point in 0..plane.points().len() {
        let pencil = plane.incident(point).unwrap();
        assert_eq!(pencil.len(), 28);
        for budget in [0usize, 1, 5, 12, 19] {
            let collapsed =
                signed_flip_reachability(pencil.iter().map(|&line| degrees[line as usize]), budget);
            let elementary = signed_flip_reachability_elementary(
                pencil.iter().map(|&line| degrees[line as usize]),
                budget,
            );
            assert_eq!(collapsed, elementary, "point {point} budget {budget}");
        }
    }
}

#[test]
fn collapsed_flip_scan_matches_on_hostile_multisets() {
    let mut state = 2026u64;
    let mut next = move || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    for _ in 0..2_000 {
        let length = (next() % 300) as usize;
        let degrees: Vec<u8> = (0..length).map(|_| (next() % 10) as u8).collect();
        for budget in 0..20 {
            assert_eq!(
                signed_flip_reachability(degrees.iter().copied(), budget),
                signed_flip_reachability_elementary(degrees.iter().copied(), budget),
                "degrees {degrees:?} budget {budget}"
            );
        }
    }
}

#[test]
fn threshold_masks_match_the_per_bound_construction() {
    let catalog = Gf27DefectCatalog::new();
    let scanned = build_threshold_masks(&catalog.degree_targets);
    let per_bound = build_threshold_masks_per_bound(&catalog.degree_targets);
    assert_eq!(scanned.offsets, per_bound.offsets);
    assert_eq!(scanned.limits, per_bound.limits);
    assert_eq!(&scanned.lower[..], &per_bound.lower[..]);
    assert_eq!(&scanned.upper[..], &per_bound.upper[..]);
    assert_eq!(scanned.offsets, catalog.mask_offsets);
    assert_eq!(scanned.limits, catalog.mask_limits);
    assert_eq!(&scanned.lower[..], &catalog.lower_masks[..]);
    assert_eq!(&scanned.upper[..], &catalog.upper_masks[..]);
}

#[test]
fn gf27_catalog_matches_independent_python_counts() {
    let catalog = Gf27DefectCatalog::new();
    assert_eq!(catalog.pair_count(), 3_435);
    assert_eq!(catalog.degree_target_count(), 1_013);
    assert_eq!(catalog.centered_spectrum_count(), 1_496);
}

#[test]
fn projective_pencil_updates_and_rollback_are_exact() {
    let plane = ProjectivePlane::ternary(27).unwrap();
    let mut state = MaximalPointAugmentor::new(&plane);
    let points = [0, 1, 27, 83, 271, 756];
    for (depth, &point) in points.iter().enumerate() {
        assert_eq!(state.push(&plane, point), AugmentResult::Added);
        assert_eq!(state.summary().selected_count(), (depth + 1) as u8);
        assert_eq!(
            state
                .line_degrees()
                .iter()
                .map(|&x| usize::from(x))
                .sum::<usize>(),
            (depth + 1) * 28
        );
    }
    assert_eq!(
        state.push(&plane, points[0]),
        AugmentResult::AlreadySelected
    );
    for (depth, &point) in points.iter().enumerate().rev() {
        state.pop(&plane, point).unwrap();
        assert_eq!(state.summary().selected_count(), depth as u8);
    }
    assert!(state.line_degrees().iter().all(|&degree| degree == 0));
    assert_eq!(state.summary().counts()[0], 757);
}

#[test]
fn arithmetic_filter_is_sound_at_root() {
    let plane = ProjectivePlane::ternary(27).unwrap();
    let state = MaximalPointAugmentor::new(&plane);
    let catalog = Gf27DefectCatalog::new();
    assert_eq!(
        catalog.compatible_degree_targets(state.summary()),
        catalog.degree_target_count()
    );
}

#[test]
fn arithmetic_filter_accepts_every_exact_terminal_profile() {
    let catalog = Gf27DefectCatalog::new();
    for target in &catalog.degree_targets {
        let mut counts = [0; DEGREE_BINS];
        for (degree, count) in counts.iter_mut().enumerate().take(DEGREE_BINS - 1) {
            *count = target.tails[degree] - target.tails[degree + 1];
        }
        counts[DEGREE_BINS - 1] = target.tails[DEGREE_BINS - 1];
        let summary = DegreeSummary {
            counts,
            selected_count: GF27_TARGET_SIZE,
            maximum_degree: (0..DEGREE_BINS)
                .rfind(|&degree| counts[degree] != 0)
                .unwrap() as u8,
            _pad: [0; 10],
        };
        assert!(catalog.compatible_degree_targets(&summary) >= 1);
    }
}

#[test]
fn degree_cap_rejection_does_not_mutate_state() {
    let plane = ProjectivePlane::ternary(27).unwrap();
    let line = plane.incident(0).unwrap();
    let mut state = MaximalPointAugmentor::new(&plane);
    for &point in &line[..GF27_MAX_DEGREE as usize] {
        assert_eq!(state.push(&plane, point as usize), AugmentResult::Added);
    }
    let before = state.clone();
    assert_eq!(
        state.push(&plane, line[GF27_MAX_DEGREE as usize] as usize),
        AugmentResult::DegreeCap
    );
    assert_eq!(state.line_degrees, before.line_degrees);
    assert_eq!(state.selected_words, before.selected_words);
    assert_eq!(state.summary, before.summary);
}

#[test]
fn reversible_frontier_matches_full_scan_and_rollback() {
    let plane = ProjectivePlane::ternary(27).unwrap();
    let catalog = Gf27DefectCatalog::new();
    let mut frontier = Gf27TargetFrontier::new(&catalog);
    let mut state = MaximalPointAugmentor::new(&plane);
    let mut candidate = 0;
    let mut checkpoints = Vec::new();
    for depth in 0..=40 {
        let checkpoint = frontier.refine(&catalog, state.summary());
        checkpoints.push(checkpoint);
        assert_eq!(
            frontier.active_count(),
            catalog.compatible_degree_targets(state.summary())
        );
        if depth != 40 {
            loop {
                if state.push(&plane, candidate) == AugmentResult::Added {
                    candidate = (candidate + 37) % plane.points().len();
                    break;
                }
                candidate = (candidate + 1) % plane.points().len();
            }
        }
    }
    for checkpoint in checkpoints.into_iter().rev() {
        frontier.rollback(checkpoint);
    }
    assert_eq!(frontier.active_count(), catalog.degree_target_count());
}

#[test]
fn canonical_prefix_search_counts_combinations_without_duplicates() {
    let plane = ProjectivePlane::ternary(27).unwrap();
    let catalog = Gf27DefectCatalog::new();
    let result = canonical_maximal_prefix_search(
        &plane,
        &catalog,
        &[0, 1],
        4,
        u64::MAX,
        SearchPruning::DegreeCapOnly,
    )
    .unwrap();
    let stats = result.stats;
    assert_eq!(stats.terminal_prefixes, 755 * 754 / 2);
    assert_eq!(stats.nodes, 1 + 754 + 755 * 754 / 2);
    assert_eq!(stats.degree_cap_prunes, 0);
    assert!(!stats.node_limit_hit);
    let witness = result.first_terminal_prefix.unwrap();
    assert_eq!(witness.len(), 4);
    assert!(witness.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(witness.contains(&0));
    assert!(witness.contains(&1));
}

#[test]
fn fixed_maximal_analysis_rejects_incomplete_sets() {
    let plane = ProjectivePlane::ternary(27).unwrap();
    let state = MaximalPointAugmentor::new(&plane);
    assert_eq!(
        analyze_fixed_maximal_set(&plane, &state),
        Err(FixedMaximalError::IncompleteSet)
    );
}

#[test]
fn signed_flip_costs_are_exact_defect_differences() {
    for degree in 1..=7 {
        let (direction, cost) = flip_direction_cost(degree).unwrap();
        let internal_delta = i16::from(degree) - 3;
        let external_delta = i16::from(degree) - 1;
        let internal_cost = internal_delta * (internal_delta - 1) / 2;
        let external_cost = external_delta * (external_delta - 1) / 2;
        assert_eq!(i16::from(cost), (external_cost - internal_cost).abs());
        assert_eq!(direction > 0, external_cost < internal_cost);
    }
    assert_eq!(flip_direction_cost(0), None);
    assert_eq!(flip_direction_cost(8), None);
    assert_eq!(flip_direction_cost(9), None);
}

#[test]
fn signed_flip_dp_matches_subset_enumeration() {
    let degrees = [1, 2, 2, 3, 4, 5, 7, 8];
    let budget = 19;
    let dynamic = signed_flip_reachability(degrees, budget);
    let mut brute = [0u64; 20];
    for subset in 0u16..1u16 << degrees.len() {
        let mut cost = 0usize;
        let mut adjustment = 0i16;
        let mut valid = true;
        for (index, &degree) in degrees.iter().enumerate() {
            if subset & (1 << index) == 0 {
                continue;
            }
            let Some((direction, flip_cost)) = flip_direction_cost(degree) else {
                valid = false;
                break;
            };
            cost += usize::from(flip_cost);
            adjustment += i16::from(direction);
        }
        if valid && cost <= budget {
            brute[cost] |= 1u64 << (32 + adjustment);
        }
    }
    assert_eq!(dynamic, brute);
}

#[test]
fn tail_inequalities_match_exhaustive_interval_assignment() {
    fn assign(current: &[u8; 4], target: &[u8; 4], remaining: u8) -> bool {
        fn visit(
            current: &[u8; 4],
            target: &[u8; 4],
            remaining: u8,
            index: usize,
            used: u8,
        ) -> bool {
            if index == current.len() {
                return true;
            }
            (0..target.len()).any(|candidate| {
                let bit = 1u8 << candidate;
                used & bit == 0
                    && current[index] <= target[candidate]
                    && target[candidate] <= current[index] + remaining
                    && visit(current, target, remaining, index + 1, used | bit)
            })
        }
        visit(current, target, remaining, 0, 0)
    }

    let sorted = (0u8..4)
        .flat_map(|a| {
            (a..4).flat_map(move |b| (b..4).flat_map(move |c| (c..4).map(move |d| [a, b, c, d])))
        })
        .collect::<Vec<_>>();
    for current_values in &sorted {
        let mut current_counts = [0u16; DEGREE_BINS];
        for &degree in current_values {
            current_counts[degree as usize] += 1;
        }
        let current = histogram_tails(&current_counts);
        for target_values in &sorted {
            let mut target_counts = [0u16; DEGREE_BINS];
            for &degree in target_values {
                target_counts[degree as usize] += 1;
            }
            let target = DegreeTarget {
                tails: histogram_tails(&target_counts),
                _pad: [0; 6],
            };
            for remaining in 0..=2 {
                assert_eq!(
                    target.supports(&current, remaining as usize),
                    assign(current_values, target_values, remaining)
                );
            }
        }
    }
}

#[test]
fn normalized_frame_stabilizer_orbits_partition_remaining_points() {
    let plane = ProjectivePlane::ternary(27).unwrap();
    let frame = gf27_normalized_frame();
    assert_eq!(plane.points()[frame[0] as usize].coordinates, [0, 0, 1]);
    assert_eq!(plane.points()[frame[1] as usize].coordinates, [0, 1, 0]);
    assert_eq!(plane.points()[frame[2] as usize].coordinates, [1, 0, 0]);
    let orbits = gf27_frame_point_orbits(&plane).unwrap();
    assert_eq!(
        orbits.each_ref().map(|orbit| orbit.len()),
        [26, 26, 26, 676]
    );
    assert_eq!(orbits.each_ref().map(|orbit| orbit[0]), [730, 1, 27, 28]);
    let mut union = orbits.into_iter().flatten().collect::<Vec<_>>();
    union.extend(frame);
    union.sort_unstable();
    assert_eq!(union, (0..757).collect::<Vec<_>>());
}

/// Counter driver: preparation and readout occur once, with no operation clock.
#[test]
#[ignore]
fn maximal_prefix_counter_workload() {
    let plane = ProjectivePlane::ternary(27).unwrap();
    let catalog = Gf27DefectCatalog::new();
    let case: u8 = std::env::var("PREFIX_CASE").unwrap().parse().unwrap();
    let repetitions: usize = std::env::var("PREFIX_REPETITIONS")
        .unwrap()
        .parse()
        .unwrap();
    let (forced_depth, terminal_depth, limit) = match case / 2 {
        0 => (30, 32, u64::MAX),
        1 => (0, 54, 10_000),
        2 => (54, 54, u64::MAX),
        _ => panic!("unknown prefix case"),
    };
    let state = seated_state(&plane, forced_depth).unwrap();
    let forced = selected_points(&state);
    let pruning = if case % 2 == 0 {
        SearchPruning::DegreeCapOnly
    } else {
        SearchPruning::DefectCatalog
    };
    let mut result = None;
    for _ in 0..repetitions {
        result = Some(std::hint::black_box(
            canonical_maximal_prefix_search(
                &plane,
                &catalog,
                &forced,
                terminal_depth,
                limit,
                pruning,
            )
            .unwrap(),
        ));
    }
    println!("PREFIX_RESULT {:?}", result.unwrap());
}
