use super::*;

#[cfg(feature = "large-css")]
#[test]
fn large_compiler_refuses_column_weights_above_the_byte_limit() {
    let mut data = vec![0; 256 * 257];
    for row in 0..256 {
        data[row * 257 + row] = 1;
        data[row * 257 + 256] = 1;
    }
    let physical = Matrix::new::<2>(256, 257, data).unwrap();
    let logical = Matrix::new::<2>(1, 257, vec![1; 257]).unwrap();
    let result =
        std::panic::catch_unwind(|| CompiledLargeCssDistance::compile(&physical, &logical));
    assert!(
        result.is_ok(),
        "an unsupported column weight must not panic"
    );
    assert!(matches!(
        result.unwrap(),
        Err(CssDistanceError::TooManyColumnChecks)
    ));

    let mut boundary = vec![0; 255 * 256];
    for row in 0..255 {
        boundary[row * 256 + row] = 1;
        boundary[row * 256 + 255] = 1;
    }
    let physical = Matrix::new::<2>(255, 256, boundary).unwrap();
    let logical = Matrix::new::<2>(1, 256, vec![1; 256]).unwrap();
    let structure =
        compile_wide_structure::<LARGE_SUPPORT_WORDS, LARGE_SYNDROME_WORDS, 1>(&physical, &logical)
            .unwrap();
    assert_eq!(structure.maximum_column_check_weight, 255);
}

#[test]
fn css_anchor_orbits_verify_predicate_and_transversal() {
    let physical = Matrix::new::<2>(1, 4, vec![1, 1, 1, 1]).unwrap();
    let logical = Matrix::new::<2>(1, 4, vec![1, 0, 1, 0]).unwrap();
    let certificate =
        verify_css_anchor_transversal(&physical, &logical, vec![1, 2, 3, 0], &[2]).unwrap();
    assert_eq!(certificate.anchors(), &[2]);
    assert_eq!(certificate.partition().representatives(), &[0]);
    assert_eq!(certificate.minimum_orbit_size(), 4);
    assert_eq!(certificate.maximum_orbit_size(), 4);

    assert!(matches!(
        verify_css_anchor_transversal(&physical, &logical, vec![1, 0, 3, 2], &[0]),
        Err(CssAnchorOrbitError::NotTransversal)
    ));
    assert!(verify_css_anchor_transversal(&physical, &logical, vec![1, 0, 3, 2], &[0, 2]).is_ok());
}

#[test]
fn css_anchor_orbits_reject_non_symmetries_and_non_permutations() {
    let physical = Matrix::new::<2>(1, 4, vec![1, 1, 1, 1]).unwrap();
    let asymmetric_logical = Matrix::new::<2>(1, 4, vec![1, 1, 0, 0]).unwrap();
    assert!(matches!(
        verify_css_anchor_transversal(&physical, &asymmetric_logical, vec![1, 2, 3, 0], &[0]),
        Err(CssAnchorOrbitError::NotAutomorphism)
    ));
    let logical = Matrix::new::<2>(1, 4, vec![1, 0, 1, 0]).unwrap();
    assert!(matches!(
        verify_css_anchor_transversal(&physical, &logical, vec![0, 0, 2, 3], &[0, 2, 3]),
        Err(CssAnchorOrbitError::Orbit(
            OrbitCompileError::NotPermutation { .. }
        ))
    ));
}

#[test]
fn css_coordinate_equivalence_checks_physical_and_observable_row_spaces() {
    let source_physical = Matrix::new::<2>(
        2,
        4,
        vec![
            1, 1, 0, 0, //
            0, 0, 1, 1,
        ],
    )
    .unwrap();
    let source_logical = Matrix::new::<2>(1, 4, vec![1, 0, 1, 0]).unwrap();
    let target_physical = Matrix::new::<2>(
        3,
        4,
        vec![
            0, 0, 1, 1, //
            1, 1, 0, 0, //
            0, 0, 1, 1,
        ],
    )
    .unwrap();
    let target_logical = Matrix::new::<2>(1, 4, vec![1, 0, 1, 0]).unwrap();
    let certificate = verify_css_coordinate_equivalence(
        &source_physical,
        &source_logical,
        &target_physical,
        &target_logical,
        vec![2, 3, 0, 1],
    )
    .unwrap();
    assert_eq!(certificate.coordinate_count(), 4);
    assert_eq!(certificate.physical_rank(), 2);
    assert_eq!(certificate.observable_rank(), 3);

    let incompatible_logical = Matrix::new::<2>(1, 4, vec![1, 0, 0, 0]).unwrap();
    assert!(matches!(
        verify_css_coordinate_equivalence(
            &source_physical,
            &source_logical,
            &target_physical,
            &incompatible_logical,
            vec![2, 3, 0, 1],
        ),
        Err(CssCoordinateEquivalenceError::NotEquivalent)
    ));
    assert!(matches!(
        verify_css_coordinate_equivalence(
            &source_physical,
            &source_logical,
            &target_physical,
            &target_logical,
            vec![0, 0, 2, 3],
        ),
        Err(CssCoordinateEquivalenceError::Orbit(
            OrbitCompileError::NotPermutation { .. }
        ))
    ));
}

#[test]
fn css_semantic_digest_quotients_row_presentation_only() {
    let physical = Matrix::new::<2>(
        2,
        4,
        vec![
            1, 1, 0, 0, //
            0, 0, 1, 1,
        ],
    )
    .unwrap();
    let redundant = Matrix::new::<2>(
        3,
        4,
        vec![
            0, 0, 1, 1, //
            1, 1, 0, 0, //
            0, 0, 1, 1,
        ],
    )
    .unwrap();
    let logical = Matrix::new::<2>(1, 4, vec![1, 0, 1, 0]).unwrap();
    assert_eq!(
        css_search_semantics_blake3(&physical, &logical).unwrap(),
        css_search_semantics_blake3(&redundant, &logical).unwrap()
    );
    let incompatible = Matrix::new::<2>(1, 4, vec![1, 0, 0, 0]).unwrap();
    assert_ne!(
        css_search_semantics_blake3(&physical, &logical).unwrap(),
        css_search_semantics_blake3(&physical, &incompatible).unwrap()
    );
}

fn subset_xors(keys: &[u128], size: usize) -> Vec<u128> {
    let mut output = Vec::new();
    for mask in 0_usize..1_usize << keys.len() {
        if mask.count_ones() as usize == size {
            output.push(
                keys.iter()
                    .enumerate()
                    .filter(|(index, _)| mask & (1_usize << index) != 0)
                    .fold(0, |value, (_, &key)| value ^ key),
            );
        }
    }
    output.sort_unstable();
    output.dedup();
    output
}

fn brute_force(physical: &Matrix, logical: &Matrix, maximum: u16) -> Option<u16> {
    let n = physical.cols();
    (1usize..1usize << n)
        .filter_map(|support| {
            let weight = support.count_ones() as u16;
            if weight > maximum {
                return None;
            }
            let physical_zero = (0..physical.rows()).all(|row| {
                (0..n)
                    .filter(|&column| support & (1usize << column) != 0)
                    .map(|column| physical.row(row)[column])
                    .fold(0, |left, right| left ^ right)
                    == 0
            });
            let logical_nonzero = (0..logical.rows()).any(|row| {
                (0..n)
                    .filter(|&column| support & (1usize << column) != 0)
                    .map(|column| logical.row(row)[column])
                    .fold(0, |left, right| left ^ right)
                    != 0
            });
            (physical_zero && logical_nonzero).then_some(weight)
        })
        .min()
}

#[test]
fn connected_search_matches_all_small_binary_problems() {
    for physical_bits in 0u16..1 << 8 {
        let physical_data = (0..8)
            .map(|bit| ((physical_bits >> bit) & 1) as u8)
            .collect::<Vec<_>>();
        let physical = Matrix::new::<2>(2, 4, physical_data).unwrap();
        for logical_bits in 1u8..1 << 4 {
            let logical = Matrix::new::<2>(
                1,
                4,
                (0..4)
                    .map(|bit| (logical_bits >> bit) & 1)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            let compiled = CompiledCssDistance::compile(&physical, &logical).unwrap();
            let result = compiled.search_bounded(&[0, 1, 2, 3], 4).unwrap();
            let expected = brute_force(&physical, &logical, 4);
            assert_eq!(result.distance, expected);
            let wide = CompiledWideCssDistance::compile(&physical, &logical).unwrap();
            let driven = wide
                .search_bounded_syndrome_driven(&[0, 1, 2, 3], 4)
                .unwrap();
            assert_eq!(driven.distance, expected);
        }
    }
}

#[test]
fn verified_orbit_anchor_finds_planted_minimum_at_every_position() {
    let coordinates = 8;
    let physical = Matrix::new::<2>(1, coordinates, vec![1; coordinates]).unwrap();
    let logical = Matrix::new::<2>(
        1,
        coordinates,
        (0..coordinates)
            .map(|index| (index & 1) as u8)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let cycle = (0..coordinates)
        .map(|index| ((index + 1) % coordinates) as u32)
        .collect::<Box<[_]>>();
    let compiled = CompiledCssDistance::compile(&physical, &logical).unwrap();
    let reference = compiled
        .search_bounded(&(0..coordinates as u16).collect::<Vec<_>>(), 2)
        .unwrap();
    assert_eq!(reference.distance, Some(2));
    for anchor in 0..coordinates as u16 {
        let certificate =
            verify_css_anchor_transversal(&physical, &logical, cycle.clone(), &[anchor]).unwrap();
        assert_eq!(certificate.anchors(), &[anchor]);
        let answer = compiled.search_bounded(&[anchor], 2).unwrap();
        assert_eq!(answer.distance, reference.distance);
        assert!(answer.witness.contains(&anchor));
    }
}

#[test]
fn syndrome_and_budget_are_not_a_complete_transposition_key() {
    let physical = Matrix::new::<2>(1, 3, vec![1, 1, 1]).unwrap();
    let logical = Matrix::new::<2>(1, 3, vec![0, 1, 0]).unwrap();
    let compiled = CompiledWideCssDistance::compile(&physical, &logical).unwrap();

    let left_support = PackedSupport::singleton(0);
    let right_support = PackedSupport::singleton(1);
    let syndrome = compiled.columns[0].syndrome;
    assert_eq!(syndrome, compiled.columns[1].syndrome);

    let left_options =
        compiled.syndrome_branch_options(syndrome, left_support, PackedSupport::default());
    let right_options =
        compiled.syndrome_branch_options(syndrome, right_support, PackedSupport::default());
    assert_ne!(left_options, right_options);

    let common_completion = compiled.columns[2];
    let mut completed_syndrome = syndrome;
    completed_syndrome.toggle(common_completion.syndrome);
    assert!(completed_syndrome.is_zero());
    let left_logical = compiled.columns[0].logical ^ common_completion.logical;
    let right_logical = compiled.columns[1].logical ^ common_completion.logical;
    let mut left_completed = left_support;
    left_completed.insert(2);
    let mut right_completed = right_support;
    right_completed.insert(2);
    assert!(!compiled.logical_is_nonzero(left_completed, left_logical));
    assert!(compiled.logical_is_nonzero(right_completed, right_logical));
}

#[cfg(feature = "parallel")]
#[test]
fn randomized_small_serial_parallel_and_sharded_searches_match_brute_force() {
    fn next(seed: &mut u64) -> u64 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        *seed
    }

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(3)
        .build()
        .unwrap();
    let mut seed = 0xc985_1027_5eed_u64;
    for case in 0..64 {
        let coordinates = 5 + case % 4;
        let physical_rows = 1 + (next(&mut seed) as usize % 4);
        let logical_rows = 1 + (next(&mut seed) as usize % 3);
        let physical = Matrix::new::<2>(
            physical_rows,
            coordinates,
            (0..physical_rows * coordinates)
                .map(|_| (next(&mut seed) >> 63) as u8)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let mut logical_data = (0..logical_rows * coordinates)
            .map(|_| (next(&mut seed) >> 63) as u8)
            .collect::<Vec<_>>();
        for row in 0..logical_rows {
            if logical_data[row * coordinates..(row + 1) * coordinates]
                .iter()
                .all(|&entry| entry == 0)
            {
                logical_data[row * coordinates + row % coordinates] = 1;
            }
        }
        let logical = Matrix::new::<2>(logical_rows, coordinates, logical_data).unwrap();
        let anchors = (0..coordinates as u16).collect::<Vec<_>>();
        let expected = brute_force(&physical, &logical, coordinates as u16);
        let compact = CompiledCssDistance::compile(&physical, &logical).unwrap();
        let wide = CompiledWideCssDistance::compile(&physical, &logical).unwrap();
        assert_eq!(
            compact
                .search_bounded(&anchors, coordinates as u16)
                .unwrap()
                .distance,
            expected
        );
        assert_eq!(
            wide.search_bounded_syndrome_driven(&anchors, coordinates as u16)
                .unwrap()
                .distance,
            expected
        );
        let compact_parallel = pool
            .install(|| compact.search_bounded_parallel_pulsed(&anchors, coordinates as u16, 0))
            .unwrap();
        let wide_parallel = pool
            .install(|| {
                wide.search_bounded_syndrome_parallel_pulsed(&anchors, coordinates as u16, 0)
            })
            .unwrap();
        assert_eq!(compact_parallel.distance, expected);
        assert_eq!(wide_parallel.distance, expected);

        let compact_shards = (0..3)
            .filter_map(|index| {
                pool.install(|| {
                    compact.search_bounded_parallel_pulsed_shard(
                        &anchors,
                        coordinates as u16,
                        0,
                        CssSearchShard::new(index, 3).unwrap(),
                    )
                })
                .unwrap()
                .distance
            })
            .min();
        let wide_shards = (0..3)
            .filter_map(|index| {
                pool.install(|| {
                    wide.search_bounded_syndrome_parallel_pulsed_shard(
                        &anchors,
                        coordinates as u16,
                        0,
                        CssSearchShard::new(index, 3).unwrap(),
                    )
                })
                .unwrap()
                .distance
            })
            .min();
        assert_eq!(compact_shards, expected);
        assert_eq!(wide_shards, expected);
    }
}

#[test]
fn bounded_search_reports_a_replayable_witness() {
    let physical = Matrix::new::<2>(2, 5, vec![1, 1, 0, 0, 0, 0, 1, 1, 1, 0]).unwrap();
    let logical = Matrix::new::<2>(1, 5, vec![1, 0, 1, 0, 1]).unwrap();
    let compiled = CompiledCssDistance::compile(&physical, &logical).unwrap();
    let answer = compiled.search_bounded(&[0, 1, 2, 3, 4], 5).unwrap();
    assert_eq!(answer.distance, Some(1));
    assert_eq!(&*answer.witness, &[4]);
}

#[cfg(feature = "parallel")]
#[test]
fn available_packing_is_sound_for_all_small_residual_restrictions() {
    for source in 0u32..512 {
        let physical = Matrix::new::<2>(
            3,
            3,
            (0..9)
                .map(|i| ((source >> i) & 1) as u8)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        let logical = Matrix::new::<2>(1, 3, vec![1, 0, 0]).unwrap();
        let compiled = CompiledWideCssDistance::compile(&physical, &logical).unwrap();
        let tables = compiled.compile_available_packing();
        for allowed in 0u32..8 {
            let mut forbidden = PackedSupport::default();
            for i in 0..3 {
                if allowed & (1 << i) == 0 {
                    forbidden.insert(i);
                }
            }
            for bits in 0u64..(1 << compiled.check_count) {
                let syndrome = PackedSyndrome {
                    words: [bits, 0, 0],
                };
                for budget in 0u16..=3 {
                    let reject = compiled.available_syndrome_packing_exceeds::<false>(
                        syndrome,
                        PackedSupport::default(),
                        forbidden,
                        budget,
                        None,
                    );
                    assert_eq!(
                        reject,
                        compiled.available_syndrome_packing_exceeds::<true>(
                            syndrome,
                            PackedSupport::default(),
                            forbidden,
                            budget,
                            Some(&tables)
                        )
                    );
                    if !reject {
                        continue;
                    }
                    let exists = (0u32..8).any(|chosen| {
                        if chosen & !allowed != 0 || chosen.count_ones() > u32::from(budget) {
                            return false;
                        }
                        let mut value = PackedSyndrome::<3>::default();
                        for i in 0..3 {
                            if chosen & (1 << i) != 0 {
                                value.toggle(compiled.columns[i].syndrome);
                            }
                        }
                        value == syndrome
                    });
                    assert!(!exists, "packing rejected an exact completion");
                }
            }
        }
    }
}

#[test]
fn syndrome_driven_incumbent_closes_strictly_smaller_weights() {
    let physical = Matrix::new::<2>(1, 2, vec![1, 1]).unwrap();
    let logical = Matrix::new::<2>(1, 2, vec![1, 0]).unwrap();
    let compiled = CompiledWideCssDistance::compile(&physical, &logical).unwrap();
    let answer = compiled
        .certify_incumbent_syndrome_driven(&[0, 1], &[0, 1])
        .unwrap();
    assert_eq!(answer.distance, Some(2));
    assert_eq!(&*answer.witness, &[0, 1]);
    assert_eq!(answer.searched_maximum_weight, 0);
    assert!(matches!(
        compiled.certify_incumbent_syndrome_driven(&[0, 1], &[0]),
        Err(CssDistanceError::IncumbentPhysicalSyndrome)
    ));
}

#[cfg(feature = "parallel")]
#[test]
fn compiled_packing_matches_scan_with_large_neighborhood_fallback() {
    let physical = Matrix::new::<2>(
        3,
        12,
        vec![
            1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 1, 0, 0, 1,
            1, 0, 0, 1, 1, 0, 0,
        ],
    )
    .unwrap();
    let logical = Matrix::new::<2>(1, 12, vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    let compiled = CompiledWideCssDistance::compile(&physical, &logical).unwrap();
    let tables = compiled.compile_available_packing();
    assert!(tables.checks.iter().any(|r| r.table_offset == u32::MAX));
    assert!(tables.checks.iter().any(|r| r.table_offset != u32::MAX));
    for allowed in 0u32..4096 {
        let mut forbidden = PackedSupport::default();
        for i in 0..12 {
            if allowed & (1 << i) == 0 {
                forbidden.insert(i);
            }
        }
        for bits in 0u64..8 {
            let syndrome = PackedSyndrome {
                words: [bits, 0, 0],
            };
            for budget in 0..=3 {
                assert_eq!(
                    compiled.available_syndrome_packing_exceeds::<false>(
                        syndrome,
                        PackedSupport::default(),
                        forbidden,
                        budget,
                        None
                    ),
                    compiled.available_syndrome_packing_exceeds::<true>(
                        syndrome,
                        PackedSupport::default(),
                        forbidden,
                        budget,
                        Some(&tables)
                    ),
                );
            }
        }
    }
}

#[test]
fn arbitrary_rowspace_functional_certifies_kernel_parity() {
    let physical = Matrix::new::<2>(
        3,
        5,
        vec![
            1, 1, 0, 0, 0, // first two rows sum to all ones
            0, 0, 1, 1, 1, // while the sum of all three does not
            1, 0, 1, 0, 0,
        ],
    )
    .unwrap();
    let logical = Matrix::new::<2>(1, 5, vec![1, 0, 0, 0, 0]).unwrap();
    let compiled = CompiledWideCssDistance::compile(&physical, &logical).unwrap();
    assert!(compiled.kernel_weights_even());
    assert!(!compiled.completion_lower_bound_exceeds(compiled.columns[0].syndrome, 0));

    for support in 0_u64..1 << 5 {
        let mut syndrome = PackedSyndrome::<3>::default();
        for coordinate in 0..5 {
            if support & (1_u64 << coordinate) != 0 {
                syndrome.toggle(compiled.columns[coordinate].syndrome);
            }
        }
        assert_eq!(
            packed_dot_parity(syndrome, compiled.kernel_parity_functional),
            support.count_ones() & 1
        );
    }
}

#[allow(clippy::manual_div_ceil)] // Keep the oracle structurally distinct from production.
fn reference_completion_lower_bound_exceeds<
    const SUPPORT_WORDS: usize,
    const CHECK_WORDS: usize,
    const LOGICAL_WORDS: usize,
>(
    compiled: &CompiledWideCssDistanceImpl<SUPPORT_WORDS, CHECK_WORDS, LOGICAL_WORDS>,
    syndrome: PackedSyndrome<CHECK_WORDS>,
    budget: u16,
) -> bool
where
    PackedSyndrome<CHECK_WORDS>: WideSyndrome,
{
    let syndrome_weight = syndrome.weight();
    let required_parity = packed_dot_parity(syndrome, compiled.kernel_parity_functional);
    let parity_mismatch =
        compiled.kernel_weights_even && ((u32::from(budget) ^ required_parity) & 1 != 0);
    let permitted = if parity_mismatch {
        budget.checked_sub(1).map_or(u32::MAX, u32::from)
    } else {
        u32::from(budget)
    };
    let degree = u32::from(compiled.maximum_column_check_weight);
    if degree == 0 {
        return syndrome_weight != 0 && budget != u16::MAX;
    }
    let degree_bound = (syndrome_weight + degree - 1) / degree;
    if degree_bound > permitted {
        return true;
    }
    if degree_bound.saturating_add(SYNDROME_PACKING_ADMISSION_MARGIN) <= permitted {
        return false;
    }

    let mut residual = syndrome;
    let mut packed = 0_u32;
    for word in 0..CHECK_WORDS {
        while residual.words[word] != 0 {
            let bit = residual.words[word].trailing_zeros() as usize;
            packed += 1;
            if packed > permitted {
                return true;
            }
            residual.difference_assign(compiled.check_conflicts[64 * word + bit].syndrome);
        }
    }
    false
}

#[test]
fn completion_lower_bound_matches_reference_and_exact_oracle() {
    let physical = Matrix::new::<2>(
        3,
        5,
        vec![
            1, 1, 0, 0, 0, //
            0, 0, 1, 1, 1, //
            1, 0, 1, 0, 0,
        ],
    )
    .unwrap();
    let logical = Matrix::new::<2>(1, 5, vec![1, 0, 0, 0, 0]).unwrap();
    let original = CompiledWideCssDistance::compile(&physical, &logical).unwrap();

    for kernel_weights_even in [false, true] {
        for functional in [0_u64, 1, 5] {
            for degree in 0..=3 {
                let mut compiled = original.clone();
                compiled.kernel_weights_even = kernel_weights_even;
                compiled.kernel_parity_functional = PackedSyndrome {
                    words: [functional, 0, 0],
                };
                compiled.maximum_column_check_weight = degree;
                for mask in 0_u64..8 {
                    let syndrome = PackedSyndrome {
                        words: [mask, 0, 0],
                    };
                    for budget in [0, 1, 2, 3, 4, u16::MAX] {
                        assert_eq!(
                            compiled.completion_lower_bound_exceeds(syndrome, budget),
                            reference_completion_lower_bound_exceeds(
                                &compiled, syndrome, budget,
                            ),
                            "even={kernel_weights_even} functional={functional} degree={degree} mask={mask} budget={budget}",
                        );
                    }
                }
            }
        }
    }

    let mut minimum_completion = [u16::MAX; 8];
    for support in 0_u64..1 << original.columns.len() {
        let mut syndrome = PackedSyndrome::<3>::default();
        for coordinate in 0..original.columns.len() {
            if support & (1_u64 << coordinate) != 0 {
                syndrome.toggle(original.columns[coordinate].syndrome);
            }
        }
        let weight = support.count_ones() as u16;
        let slot = &mut minimum_completion[syndrome.words[0] as usize];
        *slot = (*slot).min(weight);
    }
    for (mask, &minimum) in minimum_completion.iter().enumerate() {
        let syndrome = PackedSyndrome {
            words: [mask as u64, 0, 0],
        };
        for budget in 0..=5 {
            if original.completion_lower_bound_exceeds(syndrome, budget) {
                assert!(
                    minimum > budget,
                    "mask={mask} budget={budget} minimum={minimum}"
                );
            }
        }
    }
}

#[test]
fn multiplicity_capping_preserves_all_retained_completion_keys() {
    let keys = [1_u128, 1, 1, 1, 2, 2, 4];
    let columns = keys
        .iter()
        .map(|&key| PackedColumn::<3> {
            syndrome: PackedSyndrome {
                words: [key as u64, 0, 0],
            },
            logical: 0,
        })
        .collect::<Vec<_>>();
    let (unique, capped_three) = prepare_completion_keys(&columns, wide_syndrome_key, 3);
    assert_eq!(unique, vec![1, 2, 4]);
    assert_eq!(capped_three, vec![1, 1, 1, 2, 2, 4]);

    let expected = (1..=4)
        .map(|size| subset_xors(&keys, size))
        .collect::<Vec<_>>();
    let (short, triple_bloom, _) = compile_large_completion_filters(&columns, wide_syndrome_key);
    assert_eq!(short[0].as_ref(), expected[0]);
    assert_eq!(short[1].as_ref(), expected[1]);
    for value in expected.iter().take(3).flatten() {
        assert!(triple_bloom.contains_three(*value));
    }

    let (full_short, full_triple_bloom, four_bloom) =
        compile_completion_filters(&columns, wide_syndrome_key);
    assert_eq!(full_short[0].as_ref(), expected[0]);
    assert_eq!(full_short[1].as_ref(), expected[1]);
    for value in expected.iter().take(3).flatten() {
        assert!(full_triple_bloom.contains_three(*value));
    }
    for &value in &expected[3] {
        assert!(four_bloom.contains_one(value));
    }
}

#[test]
fn saturated_triple_filter_is_replaced_by_universal_filter() {
    let columns = (0_u64..846)
        .map(|key| PackedColumn::<3> {
            syndrome: PackedSyndrome { words: [key, 0, 0] },
            logical: 0,
        })
        .collect::<Vec<_>>();
    let (short, triple_bloom, _) = compile_large_completion_filters(&columns, wide_syndrome_key);
    assert_eq!(short[0].len(), columns.len());
    assert_eq!(triple_bloom.words.as_ref(), &[u64::MAX]);
    assert_eq!(triple_bloom.bit_mask, 63);
}

#[test]
fn adaptive_high_load_bloom_uses_matching_single_hash() {
    for item_count in [27_000_000, 60_000_000] {
        let mut bloom = CompletionBloom::new_adaptive(item_count);
        assert!(bloom.uses_one_hash());
        for key in [0_u128, 1, u128::MAX, 0x1234_5678_9abc_def0] {
            bloom.insert_one(key);
            assert!(bloom.contains_three(key));
        }
    }
    assert!(!CompletionBloom::new_adaptive(10_000_000).uses_one_hash());
}

fn artifact_problem() -> (Matrix, Matrix) {
    (
        Matrix::new::<2>(2, 5, vec![1, 1, 0, 0, 0, 0, 1, 1, 1, 0]).unwrap(),
        Matrix::new::<2>(1, 5, vec![1, 0, 1, 0, 1]).unwrap(),
    )
}

#[test]
fn compiled_artifact_round_trips_exact_search() {
    let (physical, logical) = artifact_problem();
    let compiled = CompiledCssDistance::compile(&physical, &logical).unwrap();
    let mut artifact = Vec::new();
    compiled.write_artifact(&mut artifact).unwrap();
    let loaded = CompiledCssDistance::read_artifact(&physical, &logical, &*artifact).unwrap();
    assert_eq!(
        loaded.search_bounded(&[0, 1, 2, 3, 4], 5).unwrap(),
        compiled.search_bounded(&[0, 1, 2, 3, 4], 5).unwrap()
    );
}

#[test]
fn compiled_artifact_rejects_another_source() {
    let (physical, logical) = artifact_problem();
    let compiled = CompiledCssDistance::compile(&physical, &logical).unwrap();
    let mut artifact = Vec::new();
    compiled.write_artifact(&mut artifact).unwrap();
    let other_logical = Matrix::new::<2>(1, 5, vec![0, 0, 1, 0, 1]).unwrap();
    assert!(matches!(
        CompiledCssDistance::read_artifact(&physical, &other_logical, &*artifact),
        Err(CssDistanceArtifactError::SourceMismatch)
    ));
}

#[test]
fn compiled_artifact_rejects_corruption_and_trailing_bytes() {
    let (physical, logical) = artifact_problem();
    let compiled = CompiledCssDistance::compile(&physical, &logical).unwrap();
    let mut artifact = Vec::new();
    compiled.write_artifact(&mut artifact).unwrap();
    let middle = artifact.len() / 2;
    artifact[middle] ^= 1;
    assert!(CompiledCssDistance::read_artifact(&physical, &logical, &*artifact).is_err());

    let mut artifact = Vec::new();
    compiled.write_artifact(&mut artifact).unwrap();
    artifact.push(0);
    assert!(matches!(
        CompiledCssDistance::read_artifact(&physical, &logical, &*artifact),
        Err(CssDistanceArtifactError::TrailingBytes)
    ));
}

#[test]
fn wide_compiler_separates_presented_connectivity_from_syndrome_rank() {
    let columns = 288;
    let rows = 144;
    let mut physical_data = vec![0u8; rows * columns];
    for row in 0..rows {
        let pattern = row & 1;
        physical_data[row * columns + pattern] = 1;
        physical_data[row * columns + 2 + pattern] = 1;
    }
    let physical = Matrix::new::<2>(rows, columns, physical_data).unwrap();
    let mut logical_data = vec![0u8; columns];
    logical_data[0] = 1;
    let logical = Matrix::new::<2>(1, columns, logical_data).unwrap();
    assert_eq!(independent_row_indices(&physical).len(), 2);
    let compiled =
        compile_wide_structure::<WIDE_SUPPORT_WORDS, WIDE_SYNDROME_WORDS, 1>(&physical, &logical)
            .unwrap();
    assert_eq!(compiled.columns.len(), 288);
    assert_eq!(compiled.check_count, 2);
    assert_eq!(compiled.maximum_column_check_weight, 1);
    assert!(!compiled.kernel_weights_even);
    assert_eq!(
        compiled.columns.len() * std::mem::size_of::<PackedColumn<WIDE_SYNDROME_WORDS>>()
            + compiled.neighbors.len() * std::mem::size_of::<PackedSupport<WIDE_SUPPORT_WORDS>>(),
        columns
            * (std::mem::size_of::<PackedColumn<WIDE_SYNDROME_WORDS>>()
                + std::mem::size_of::<PackedSupport<WIDE_SUPPORT_WORDS>>())
    );
}

#[test]
fn static_check_order_prefers_fewer_conflicts() {
    let physical = Matrix::new::<2>(3, 2, vec![1, 1, 1, 0, 0, 1]).unwrap();
    let mut basis = vec![0, 1, 2];
    sort_basis_by_conflict_degree(&physical, &mut basis, None);
    assert_eq!(basis, [1, 2, 0]);
}

#[test]
fn seeded_check_presentations_preserve_search_and_artifact_replay() {
    let physical = Matrix::new::<2>(3, 4, vec![1, 1, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1]).unwrap();
    let logical = Matrix::new::<2>(1, 4, vec![1, 0, 1, 0]).unwrap();
    let baseline = CompiledWideCssDistance::compile(&physical, &logical).unwrap();
    let (seed, seeded) = (0_u64..64)
        .find_map(|seed| {
            let compiled = CompiledWideCssDistance::compile_with_check_presentation_seed(
                &physical, &logical, seed,
            )
            .unwrap();
            (compiled.columns != baseline.columns).then_some((seed, compiled))
        })
        .expect("a dependent presentation admits another basis ordering");

    for maximum_weight in 1..=4 {
        let seeded_result = seeded
            .search_bounded_syndrome_driven(&[0, 1, 2, 3], maximum_weight)
            .unwrap();
        let baseline_result = baseline
            .search_bounded_syndrome_driven(&[0, 1, 2, 3], maximum_weight)
            .unwrap();
        assert_eq!(
            seeded_result.distance, baseline_result.distance,
            "seeded and default presentations must decide the same optimum",
        );
        assert_eq!(
            seeded_result.searched_maximum_weight,
            baseline_result.searched_maximum_weight
        );
    }
    assert_eq!(seeded.check_presentation_seed(), Some(seed));

    let mut artifact = Vec::new();
    seeded.write_artifact(&mut artifact).unwrap();
    let loaded = CompiledWideCssDistance::read_artifact(&physical, &logical, &*artifact).unwrap();
    assert_eq!(loaded.check_presentation_seed(), Some(seed));
    assert_eq!(loaded.columns, seeded.columns);

    let mut malformed = artifact;
    let presentation_offset = 8 + 2 + 32 + 2 + 2 + 4;
    malformed[presentation_offset] = 2;
    let payload_end = malformed.len() - 32;
    let checksum = blake3::hash(&malformed[8..payload_end]);
    malformed[payload_end..].copy_from_slice(checksum.as_bytes());
    assert!(matches!(
        CompiledWideCssDistance::read_artifact(&physical, &logical, &*malformed),
        Err(CssDistanceArtifactError::Shape)
    ));
}

#[test]
fn wide_compiler_reaches_the_official_bb288_shape() {
    let ell = 12;
    let m = 12;
    let block = ell * m;
    let mut data = vec![0u8; block * 2 * block];
    for row_r in 0..ell {
        for row_s in 0..m {
            let row = row_r * m + row_s;
            let coordinates = [
                ((row_r + 3) % ell) * m + row_s,
                row_r * m + (row_s + 2) % m,
                row_r * m + (row_s + 7) % m,
                block + row_r * m + (row_s + 3) % m,
                block + ((row_r + 1) % ell) * m + row_s,
                block + ((row_r + 2) % ell) * m + row_s,
            ];
            for coordinate in coordinates {
                data[row * 2 * block + coordinate] ^= 1;
            }
        }
    }
    let physical = Matrix::new::<2>(block, 2 * block, data).unwrap();
    let logical = Matrix::new::<2>(1, 2 * block, vec![0; 2 * block]).unwrap();
    let compiled =
        compile_wide_structure::<WIDE_SUPPORT_WORDS, WIDE_SYNDROME_WORDS, 1>(&physical, &logical)
            .unwrap();
    assert_eq!(compiled.columns.len(), 288);
    assert_eq!(compiled.check_count, 138);
}

#[test]
fn extra_wide_compiler_reaches_the_official_bb360_shape() {
    let columns = 360;
    let rows = 180;
    let mut physical_data = vec![0u8; rows * columns];
    for row in 0..rows {
        physical_data[row * columns + row] = 1;
        physical_data[row * columns + (row + 1) % rows] = 1;
        physical_data[row * columns + rows + row] = 1;
    }
    let physical = Matrix::new::<2>(rows, columns, physical_data).unwrap();
    let mut logical_data = vec![0u8; columns];
    logical_data[0] = 1;
    let logical = Matrix::new::<2>(1, columns, logical_data).unwrap();
    let compiled = CompiledExtraWideCssDistance::compile(&physical, &logical).unwrap();
    assert_eq!(compiled.coordinate_count(), columns);
    assert_eq!(compiled.check_count(), rows);
}

#[cfg(feature = "large-css")]
#[test]
fn large_compiler_reaches_the_official_bb756_shape() {
    let ell = 21;
    let m = 18;
    let block = ell * m;
    let columns = 2 * block;
    let mut data = vec![0u8; block * columns];
    for x in 0..ell {
        for y in 0..m {
            let row = x * m + y;
            let coordinates = [
                ((x + 3) % ell) * m + y,
                x * m + (y + 10) % m,
                x * m + (y + 17) % m,
                block + x * m + (y + 5) % m,
                block + ((x + 3) % ell) * m + y,
                block + ((x + 19) % ell) * m + y,
            ];
            for coordinate in coordinates {
                data[row * columns + coordinate] ^= 1;
            }
        }
    }
    let physical = Matrix::new::<2>(block, columns, data).unwrap();
    let logical = Matrix::new::<2>(1, columns, vec![0; columns]).unwrap();
    let compiled =
        compile_wide_structure::<LARGE_SUPPORT_WORDS, LARGE_SYNDROME_WORDS, 1>(&physical, &logical)
            .unwrap();
    assert_eq!(compiled.columns.len(), 756);
    assert_eq!(compiled.check_count, 370);
    assert_eq!(compiled.maximum_column_check_weight, 3);
    assert!(compiled.kernel_weights_even);
}

#[cfg(feature = "large-css")]
#[test]
fn large_artifact_reader_accepts_width_only_version_one_artifacts() {
    let (physical, logical) = artifact_problem();
    let compiled = CompiledLargeCssDistance::compile(&physical, &logical).unwrap();
    let mut artifact = Vec::new();
    compiled.write_artifact(&mut artifact).unwrap();
    let presentation_offset = 8 + 2 + 32 + 2 + 2 + 4;
    artifact.drain(presentation_offset..presentation_offset + 9);
    artifact[8..10].copy_from_slice(&1u16.to_le_bytes());
    let payload_end = artifact.len() - 32;
    let checksum = blake3::hash(&artifact[8..payload_end]);
    artifact[payload_end..].copy_from_slice(checksum.as_bytes());

    let loaded = CompiledLargeCssDistance::read_artifact(&physical, &logical, &*artifact).unwrap();
    assert_eq!(loaded.coordinate_count(), physical.cols());
    assert_eq!(loaded.check_count(), compiled.check_count());
}

#[cfg(feature = "large-css")]
#[test]
fn colossal_artifacts_reject_the_pre_ordering_version() {
    let (physical, logical) = artifact_problem();
    let compiled = CompiledColossalCssDistance::compile(&physical, &logical).unwrap();
    let mut artifact = Vec::new();
    compiled.write_artifact(&mut artifact).unwrap();
    assert_eq!(&artifact[8..10], &COLOSSAL_ARTIFACT_VERSION.to_le_bytes());
    let presentation_offset = 8 + 2 + 32 + 2 + 2 + 4;
    artifact.drain(presentation_offset..presentation_offset + 9);
    artifact[8..10].copy_from_slice(&2_u16.to_le_bytes());
    let payload_end = artifact.len() - 32;
    let checksum = blake3::hash(&artifact[8..payload_end]);
    artifact[payload_end..].copy_from_slice(checksum.as_bytes());
    let loaded =
        CompiledColossalCssDistance::read_artifact(&physical, &logical, &*artifact).unwrap();
    assert_eq!(loaded.check_presentation_seed(), None);

    artifact[8..10].copy_from_slice(&1_u16.to_le_bytes());
    assert!(matches!(
        CompiledColossalCssDistance::read_artifact(&physical, &logical, &*artifact),
        Err(CssDistanceArtifactError::Format)
    ));
}

#[cfg(feature = "large-css")]
#[test]
fn large_compiler_reaches_the_official_bb784_shape() {
    let ell = 28;
    let m = 14;
    let block = ell * m;
    let columns = 2 * block;
    let mut data = vec![0u8; block * columns];
    for x in 0..ell {
        for y in 0..m {
            let row = x * m + y;
            let coordinates = [
                ((x + 26) % ell) * m + y,
                x * m + (y + 6) % m,
                x * m + (y + 8) % m,
                block + x * m + (y + 7) % m,
                block + ((x + 9) % ell) * m + y,
                block + ((x + 20) % ell) * m + y,
            ];
            for coordinate in coordinates {
                data[row * columns + coordinate] ^= 1;
            }
        }
    }
    let physical = Matrix::new::<2>(block, columns, data).unwrap();
    let logical = Matrix::new::<2>(1, columns, vec![0; columns]).unwrap();
    let compiled =
        compile_wide_structure::<LARGE_SUPPORT_WORDS, LARGE_SYNDROME_WORDS, 1>(&physical, &logical)
            .unwrap();
    assert_eq!(compiled.columns.len(), 784);
    assert_eq!(compiled.check_count, 380);
    assert_eq!(compiled.maximum_column_check_weight, 3);
    assert!(compiled.kernel_weights_even);
}

#[cfg(feature = "large-css")]
#[test]
fn large_search_checks_logicals_above_the_first_word() {
    let physical = Matrix::new::<2>(1, 1, vec![0]).unwrap();
    let mut logical_data = vec![0; 194];
    logical_data[193] = 1;
    let logical = Matrix::new::<2>(194, 1, logical_data).unwrap();
    let compiled = CompiledHugeCssDistance::compile(&physical, &logical).unwrap();
    let result = compiled.search_bounded_syndrome_driven(&[0], 1).unwrap();
    assert_eq!(result.distance, Some(1));
    assert_eq!(&*result.witness, &[0]);
}

#[cfg(all(feature = "large-css", feature = "parallel"))]
#[test]
fn terminal_and_prefix_predicates_match_independent_oracles() {
    let physical = Matrix::new::<2>(1, 4, vec![0; 4]).unwrap();
    let mut logical_data = vec![0; 194 * 4];
    for (row, columns) in [
        (0, &[0][..]),
        (64, &[0, 1][..]),
        (65, &[1][..]),
        (127, &[2][..]),
        (128, &[2, 3][..]),
        (129, &[0, 2][..]),
        (193, &[3][..]),
    ] {
        for &column in columns {
            logical_data[row * 4 + column] = 1;
        }
    }
    let logical = Matrix::new::<2>(194, 4, logical_data.clone()).unwrap();
    let mut compiled = CompiledHugeCssDistance::compile(&physical, &logical).unwrap();

    for mask in 0_u64..16 {
        let mut support = PackedSupport::<HUGE_SUPPORT_WORDS>::default();
        for coordinate in 0..4 {
            if mask & (1_u64 << coordinate) != 0 {
                support.insert(coordinate);
            }
        }
        let mut first_word = 0_u64;
        let mut expected_nonzero = false;
        for row in 0..194 {
            let mut value = 0_u8;
            for coordinate in 0..4 {
                if mask & (1_u64 << coordinate) != 0 {
                    value ^= logical_data[row * 4 + coordinate];
                }
            }
            if value != 0 {
                expected_nonzero = true;
                if row < 64 {
                    first_word |= 1_u64 << row;
                }
            }
        }
        assert_eq!(
            compiled.logical_is_nonzero(support, first_word),
            expected_nonzero,
            "support mask={mask}",
        );
    }

    let controlled_extra_words = [
        1, 0, 1, // coordinate 0
        1, 0, 1, // coordinate 1: cancels coordinate 0 under xor
        0, 1, 1, // coordinate 2
        1, 1, 0, // coordinate 3
    ];
    compiled.extra_logical_columns = controlled_extra_words.into();
    for mask in 0_u64..16 {
        let mut support = PackedSupport::<HUGE_SUPPORT_WORDS>::default();
        for coordinate in 0..4 {
            if mask & (1_u64 << coordinate) != 0 {
                support.insert(coordinate);
            }
        }
        let expected_nonzero = (0..3).any(|word| {
            let mut value = 0_u64;
            for coordinate in 0..4 {
                if mask & (1_u64 << coordinate) != 0 {
                    value ^= controlled_extra_words[coordinate * 3 + word];
                }
            }
            value != 0
        });
        assert_eq!(
            compiled.logical_is_nonzero(support, 0),
            expected_nonzero,
            "controlled support mask={mask}",
        );
    }

    for searched in [0, 1, 12, u16::MAX] {
        for incumbent in [0, 1, 7, u16::MAX] {
            assert_eq!(
                wide_prefix_initial_bound(searched, incumbent, true),
                searched.saturating_add(1),
            );
            assert_eq!(
                wide_prefix_initial_bound(searched, incumbent, false),
                incumbent,
            );
        }
    }
}

#[test]
fn wide_search_matches_compact_search_on_overlap_domain() {
    let (physical, logical) = artifact_problem();
    let compact = CompiledCssDistance::compile(&physical, &logical).unwrap();
    let wide = CompiledWideCssDistance::compile(&physical, &logical).unwrap();
    let anchors = [0, 1, 2, 3, 4];
    assert_eq!(
        wide.search_bounded(&anchors, 5).unwrap(),
        compact.search_bounded(&anchors, 5).unwrap()
    );
    let driven = wide.search_bounded_syndrome_driven(&anchors, 5).unwrap();
    assert_eq!(driven.distance, Some(1));
    assert_eq!(&*driven.witness, &[4]);
    let mut artifact = Vec::new();
    wide.write_artifact(&mut artifact).unwrap();
    let loaded = CompiledWideCssDistance::read_artifact(&physical, &logical, &*artifact).unwrap();
    assert!(loaded.artifact_payload_blake3().is_some());
    assert_eq!(
        loaded
            .search_bounded_syndrome_driven(&anchors, 5)
            .unwrap()
            .distance,
        driven.distance
    );
    let mut one_hash_wide = wide.clone();
    one_hash_wide.three_completion_bloom.hash_step_mask = 0;
    let mut one_hash_artifact = Vec::new();
    one_hash_wide
        .write_artifact(&mut one_hash_artifact)
        .unwrap();
    let one_hash_loaded =
        CompiledWideCssDistance::read_artifact(&physical, &logical, &*one_hash_artifact).unwrap();
    assert!(one_hash_loaded.three_completion_bloom.uses_one_hash());
    assert_eq!(
        one_hash_loaded
            .search_bounded_syndrome_driven(&anchors, 5)
            .unwrap()
            .distance,
        driven.distance
    );
    #[cfg(feature = "parallel")]
    {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(3)
            .build()
            .unwrap();
        let parallel = pool
            .install(|| wide.search_bounded_syndrome_parallel_pulsed(&anchors, 5, 1))
            .unwrap();
        assert_eq!(parallel.distance, driven.distance);
        assert_eq!(parallel.witness, driven.witness);
    }
}

#[cfg(feature = "parallel")]
#[test]
fn static_parallel_anchor_partitions_match_sequential_answers() {
    let (physical, logical) = artifact_problem();
    let compiled = CompiledCssDistance::compile(&physical, &logical).unwrap();
    let anchors = [0, 1, 2, 3, 4];
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(3)
        .build()
        .unwrap();
    let parallel = pool
        .install(|| compiled.search_bounded_parallel(&anchors, 5))
        .unwrap();
    let sequential = compiled.search_bounded(&anchors, 5).unwrap();
    assert_eq!(parallel.distance, sequential.distance);
    assert_eq!(parallel.witness, sequential.witness);

    let absent_logical = Matrix::new::<2>(1, 5, vec![0, 0, 0, 0, 0]).unwrap();
    let absent = CompiledCssDistance::compile(&physical, &absent_logical).unwrap();
    let parallel = pool
        .install(|| absent.search_bounded_parallel(&anchors, 5))
        .unwrap();
    let sequential = absent.search_bounded(&anchors, 5).unwrap();
    assert_eq!(parallel.distance, sequential.distance);
    assert_eq!(parallel.witness, sequential.witness);

    let wide_pool = rayon::ThreadPoolBuilder::new()
        .num_threads(8)
        .build()
        .unwrap();
    let root_partitioned = wide_pool
        .install(|| absent.search_bounded_parallel(&anchors, 5))
        .unwrap();
    assert_eq!(root_partitioned.distance, sequential.distance);
    assert_eq!(root_partitioned.witness, sequential.witness);
    let root_partitioned = wide_pool
        .install(|| compiled.search_bounded_parallel(&anchors, 5))
        .unwrap();
    assert_eq!(root_partitioned.distance, Some(1));
    assert_eq!(&*root_partitioned.witness, &[4]);

    assert!(matches!(
        wide_pool.install(|| compiled.search_bounded_parallel_pulsed(&anchors, 5, 3)),
        Err(CssDistanceError::InvalidPulseInterval)
    ));

    let physical = Matrix::new::<2>(1, 8, vec![1; 8]).unwrap();
    let logical = Matrix::new::<2>(1, 8, vec![1, 0, 1, 1, 1, 1, 1, 1]).unwrap();
    let pulsed = CompiledCssDistance::compile(&physical, &logical).unwrap();
    let answer = wide_pool
        .install(|| pulsed.search_bounded_parallel_pulsed(&[0], 4, 1))
        .unwrap();
    assert_eq!(answer.distance, Some(2));
    assert_eq!(&*answer.witness, &[0, 1]);
    assert!(answer.stats.bound_improvements_published >= 1);
}

#[cfg(feature = "parallel")]
#[test]
fn parallel_css_partition_loops_allocate_nothing_across_workers() {
    let physical = Matrix::new::<2>(1, 8, vec![1; 8]).unwrap();
    let logical = Matrix::new::<2>(1, 8, vec![1, 0, 1, 1, 1, 1, 1, 1]).unwrap();
    let anchors = [0, 1, 2, 3, 4, 5, 6, 7];
    let compact = CompiledCssDistance::compile(&physical, &logical).unwrap();
    let wide = CompiledWideCssDistance::compile(&physical, &logical).unwrap();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(3)
        .build()
        .unwrap();

    let ((compact_result, wide_result), events) = measure_allocations(|| {
        let measurement = ergodis_test_alloc::current_measurement();
        let compact_result = pool
            .install(|| {
                measurement.scope(|| compact.search_bounded_parallel_pulsed(&anchors, 4, 0))
            })
            .unwrap();
        let wide_result = pool
            .install(|| {
                measurement.scope(|| wide.search_bounded_syndrome_parallel_pulsed(&anchors, 4, 0))
            })
            .unwrap();
        (compact_result, wide_result)
    });
    assert_eq!(compact_result.distance, wide_result.distance);
    assert_eq!(events, Default::default());
}

#[cfg(feature = "parallel")]
#[test]
fn sharded_wide_prefix_bound_is_incumbent_independent() {
    let searched = 12;
    let expected = searched + 1;
    for incumbent in 1..=expected {
        assert_eq!(
            wide_prefix_initial_bound(searched, incumbent, true),
            expected
        );
        assert_eq!(
            wide_prefix_initial_bound(searched, incumbent, false),
            incumbent
        );
    }
}

#[cfg(feature = "parallel")]
#[test]
fn deterministic_search_shards_cover_compact_and_wide_searches() {
    assert!(CssSearchShard::new(0, 0).is_err());
    assert!(CssSearchShard::new(3, 3).is_err());
    assert!(CssSearchShard::new(0, 4097).is_err());

    let (physical, logical) = artifact_problem();
    let anchors = [0, 1, 2, 3, 4];
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(3)
        .build()
        .unwrap();
    let compact = CompiledCssDistance::compile(&physical, &logical).unwrap();
    let compact_reference = pool
        .install(|| compact.search_bounded_parallel_pulsed(&anchors, 5, 0))
        .unwrap();
    let compact_shard_best = (0..3)
        .filter_map(|index| {
            pool.install(|| {
                compact.search_bounded_parallel_pulsed_shard(
                    &anchors,
                    5,
                    0,
                    CssSearchShard::new(index, 3).unwrap(),
                )
            })
            .unwrap()
            .distance
        })
        .min();
    assert_eq!(compact_shard_best, compact_reference.distance);

    let wide = CompiledWideCssDistance::compile(&physical, &logical).unwrap();
    let wide_reference = pool
        .install(|| wide.search_bounded_syndrome_parallel_pulsed(&anchors, 5, 0))
        .unwrap();
    let wide_shard_best = (0..3)
        .filter_map(|index| {
            pool.install(|| {
                wide.search_bounded_syndrome_parallel_pulsed_shard(
                    &anchors,
                    5,
                    0,
                    CssSearchShard::new(index, 3).unwrap(),
                )
            })
            .unwrap()
            .distance
        })
        .min();
    assert_eq!(wide_shard_best, wide_reference.distance);
}

#[cfg(feature = "parallel")]
#[test]
fn cold_frontier_commitments_reconstruct_compact_and_wide_partitions() {
    fn check(per_shard: &[Box<[CssShardFrontierCommitment]>]) {
        for anchor_index in 0..per_shard[0].len() {
            let reference = &per_shard[0][anchor_index];
            let buckets = per_shard
                .iter()
                .map(|commitments| {
                    let commitment = &commitments[anchor_index];
                    assert_eq!(commitment.anchor, reference.anchor);
                    assert_eq!(commitment.frontier_branches, reference.frontier_branches);
                    assert_eq!(commitment.partition_blake3, reference.partition_blake3);
                    FrontierAccumulator {
                        count: commitment.shard_branches,
                        sum: commitment.shard_sum,
                        xor: commitment.shard_xor,
                    }
                })
                .collect::<Vec<_>>();
            let reconstructed = finish_frontier_commitment(
                reference.anchor,
                CssSearchShard::new(0, buckets.len() as u32).unwrap(),
                &buckets,
            );
            assert_eq!(reconstructed.frontier_branches, reference.frontier_branches);
            assert_eq!(reconstructed.partition_blake3, reference.partition_blake3);
        }
    }

    let (physical, logical) = artifact_problem();
    let anchors = [0, 1, 2, 3, 4];
    let compact = CompiledCssDistance::compile(&physical, &logical).unwrap();
    let compact_commitments = (0..3)
        .map(|index| {
            compact
                .shard_frontier_commitments(&anchors, 5, CssSearchShard::new(index, 3).unwrap())
                .unwrap()
        })
        .collect::<Vec<_>>();
    check(&compact_commitments);

    let wide = CompiledWideCssDistance::compile(&physical, &logical).unwrap();
    let wide_commitments = (0..3)
        .map(|index| {
            wide.shard_frontier_commitments(&anchors, 5, CssSearchShard::new(index, 3).unwrap())
                .unwrap()
        })
        .collect::<Vec<_>>();
    check(&wide_commitments);
}

#[cfg(feature = "parallel")]
#[test]
fn controller_bound_fanout_is_monotone_and_coalescence_safe() {
    let mailboxes = [BoundMailbox::new(20, -1), BoundMailbox::new(20, -1)];
    let receiver = &mailboxes[1];
    let mut broadcast_bound = 20;
    let mut pruning_bound = 20;
    let mut stats = ConnectedSearchStats::default();

    check_bound_pulse(receiver, &mut pruning_bound, &mut stats);
    assert_eq!(pruning_bound, 20);
    assert_eq!(stats.bound_pulses_observed & BOUND_PULSE_COUNT_MASK, 0);

    publish_bound(&mailboxes[0], 17);
    assert!(fan_out_published_bound(&mailboxes, &mut broadcast_bound));
    check_bound_pulse(receiver, &mut pruning_bound, &mut stats);
    assert_eq!(pruning_bound, 17);
    assert_eq!(receiver.inbound_bound.load(Ordering::Relaxed), 17);
    assert_eq!(stats.bound_pulses_observed & BOUND_PULSE_COUNT_MASK, 1);

    // Two controller fanouts may toggle the Boolean back before a worker
    // checks. Missing that notification is deliberately one-sided: the
    // worker keeps a valid looser bound and only performs extra work.
    publish_bound(&mailboxes[0], 15);
    assert!(fan_out_published_bound(&mailboxes, &mut broadcast_bound));
    publish_bound(&mailboxes[0], 13);
    assert!(fan_out_published_bound(&mailboxes, &mut broadcast_bound));
    check_bound_pulse(receiver, &mut pruning_bound, &mut stats);
    assert_eq!(pruning_bound, 17);
    assert_eq!(stats.bound_pulses_observed & BOUND_PULSE_COUNT_MASK, 1);

    // A later controller pulse exposes the newest monotone payload.
    publish_bound(&mailboxes[0], 11);
    assert!(fan_out_published_bound(&mailboxes, &mut broadcast_bound));
    check_bound_pulse(receiver, &mut pruning_bound, &mut stats);
    assert_eq!(pruning_bound, 11);
    assert_eq!(receiver.inbound_bound.load(Ordering::Relaxed), 11);
    assert_eq!(stats.bound_pulses_observed & BOUND_PULSE_COUNT_MASK, 2);
}
