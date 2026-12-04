use super::*;

#[test]
fn q27_semilinear_ratio_and_transversal_counts_match_gf27() {
    let catalog = BalancedTransversalCatalog::q27();
    assert_eq!(catalog.ratio_fibers[0].kappa, 2);
    assert_eq!(catalog.ratio_fibers[0].frobenius_orbit, [2, 0, 0]);
    assert_eq!(catalog.ratio_fibers[0].orbit_len, 1);
    assert_eq!(catalog.ratio_fibers[1].kappa, 18);
    assert_eq!(catalog.ratio_fibers[1].frobenius_orbit, [18, 23, 26]);
    assert_eq!(catalog.ratio_fibers[1].orbit_len, 3);
    assert_eq!(catalog.mappings(0).unwrap().len(), 530);
    assert_eq!(catalog.mappings(1).unwrap().len(), 530);
    assert!(catalog.mappings(2).is_none());
}

#[test]
fn every_mapping_replays_products_and_distinctness() {
    let field = TernaryExtensionField::new(Q).unwrap();
    let catalog = BalancedTransversalCatalog::q27();
    for mapping in &catalog.mappings {
        assert!(!has_duplicate(mapping.rows));
        assert!(!has_duplicate(mapping.columns));
        assert_eq!(
            field.multiply(
                field.multiply(mapping.rows[0], mapping.rows[1]),
                mapping.rows[2]
            ),
            1
        );
        assert_eq!(
            field.multiply(
                field.multiply(mapping.columns[0], mapping.columns[1]),
                mapping.columns[2]
            ),
            mapping.kappa
        );
        for index in 0..3 {
            assert_eq!(
                mapping.columns[index],
                field.multiply(mapping.ratios[index], mapping.rows[index])
            );
        }
    }
}

#[test]
fn pair_multiplicities_match_the_semilinear_representatives() {
    let catalog = BalancedTransversalCatalog::q27();
    assert_eq!(catalog.pairs.len(), 1_058);
    assert_eq!(
        catalog
            .pairs
            .iter()
            .filter(|pair| pair.multiplicity == 1)
            .count(),
        1_056
    );
    assert_eq!(
        catalog
            .pairs
            .iter()
            .filter(|pair| pair.multiplicity == 2)
            .count(),
        2
    );
    assert_eq!(catalog.storage_bytes(), 34_052);
}

#[test]
fn witt_indices_are_exactly_the_nonmultiples_of_three() {
    assert_eq!(WITT_INDEPENDENT_EXPONENTS_Q27.len(), 17);
    assert_eq!(
        WITT_INDEPENDENT_EXPONENTS_Q27.as_slice(),
        &(1u8..=25)
            .filter(|value| value % 3 != 0)
            .collect::<Vec<_>>()
    );
}

#[test]
fn cell_avoidance_filter_matches_direct_three_evaluation_gate() {
    let field = TernaryExtensionField::new(Q).unwrap();
    let catalog = BalancedTransversalCatalog::q27();
    let mut a_by_x = [0u8; 27];
    for (x, value) in a_by_x.iter_mut().enumerate() {
        *value = field.add(field.pow(x as u8, 2), 1);
    }
    let mut output = [0u16; 530];
    for ratio_case in 0..2 {
        let mappings = catalog.mappings(ratio_case).unwrap();
        let count = catalog
            .cell_avoiding_indices(ratio_case, &a_by_x, &mut output)
            .unwrap();
        let expected = mappings
            .iter()
            .enumerate()
            .filter_map(|(mapping_index, mapping)| {
                (0..3)
                    .all(|index| {
                        let row = mapping.rows[index];
                        let x = field.pow(row, 3);
                        let forbidden = field.multiply(field.add(mapping.ratios[index], 2), row);
                        a_by_x[x as usize] != forbidden
                    })
                    .then_some(mapping_index as u16)
            })
            .collect::<Vec<_>>();
        assert_eq!(&output[..count], expected);
    }
    assert!(catalog
        .cell_avoiding_indices(2, &a_by_x, &mut output)
        .is_none());
}

#[test]
fn witt4_lookup_covers_two_semilinear_cases_and_replays_formula() {
    let field = TernaryExtensionField::new(Q).unwrap();
    let catalog = BalancedTransversalCatalog::q27();
    let mut nonzero_weights = 0usize;
    for ratio_case in 0..2 {
        let fiber = catalog.ratio_fibers()[ratio_case];
        for t in 0..Q {
            for u in 0..Q {
                let expected = witt4_theta(&field, fiber.kappa, u, t);
                let actual = catalog.witt4_weight(ratio_case, u, t).unwrap();
                assert_eq!(actual, expected);
                nonzero_weights += usize::from(actual != 0);

                let fourth_sum = std::iter::once(2)
                    .chain(fiber.roots)
                    .map(|slope| {
                        let linear = field.add(t, field.multiply(2, field.multiply(slope, u)));
                        field.pow(linear, 4)
                    })
                    .fold(0, |sum, value| field.add(sum, value));
                assert_eq!(
                    fourth_sum,
                    field.add(
                        field.pow(t, 4),
                        field.multiply(fiber.kappa, field.pow(u, 4))
                    )
                );
            }
        }
    }
    assert!(nonzero_weights > 0);
    assert!(catalog.witt4_weight(2, 0, 0).is_none());
    assert!(catalog.witt4_weight(0, Q, 0).is_none());
    assert!(catalog.witt4_weight(0, 0, Q).is_none());
}

#[test]
fn collapsed_witt4_gate_matches_both_q27_coefficient_formulas() {
    let field = TernaryExtensionField::new(Q).unwrap();
    let catalog = BalancedTransversalCatalog::q27();
    assert_eq!(catalog.witt4_coefficient_weights, [[0, 2], [7, 26]]);
    for a5 in 0..Q {
        for a6 in 0..Q {
            for a7 in 0..Q {
                for a8 in 0..Q {
                    let a5_r = field.pow(a5, 9);
                    let delta = field.add(
                        field.multiply(field.pow(a6, 9), field.pow(a8, 9)),
                        field.multiply(2, field.pow(a7, 18)),
                    );
                    assert_eq!(
                        catalog.witt4_coefficient_gate(0, [a5, a6, a7, a8]),
                        Some(field.multiply(2, delta))
                    );
                    assert_eq!(
                        catalog.witt4_coefficient_gate(1, [a5, a6, a7, a8]),
                        Some(field.add(field.multiply(7, a5_r), field.multiply(26, delta)))
                    );
                }
            }
        }
    }
    assert!(catalog.witt4_coefficient_gate(2, [0; 4]).is_none());
    assert!(catalog.witt4_coefficient_gate(0, [0, 0, 0, Q]).is_none());
}

#[test]
fn frobenius_transport_expands_and_closes_the_three_cycle() {
    let catalog = BalancedTransversalCatalog::q27();
    let mapping = catalog.mappings(1).unwrap()[0];
    let image_one = catalog.frobenius_image(mapping, 1);
    let image_two = catalog.frobenius_image(mapping, 2);
    assert_ne!(image_one.kappa, mapping.kappa);
    assert_ne!(image_two.kappa, mapping.kappa);
    assert_ne!(image_one.kappa, image_two.kappa);
    let mut kappas = [mapping.kappa, image_one.kappa, image_two.kappa];
    kappas.sort_unstable();
    assert_eq!(kappas, [18, 23, 26]);
    assert_eq!(catalog.frobenius_image(mapping, 3), mapping);
    assert_eq!(catalog.frobenius_image(mapping, 255), mapping);
}

#[test]
fn fixed_ratio_fiber_quotients_to_eleven_fixed_and_173_three_cycles() {
    let catalog = BalancedTransversalCatalog::q27();
    assert_eq!(catalog.work_items(0).unwrap().len(), 184);
    assert_eq!(catalog.work_items(1).unwrap().len(), 530);
    assert!(catalog.work_items(2).is_none());

    let mappings = catalog.mappings(0).unwrap();
    let fixed = mappings
        .iter()
        .filter(|&&mapping| {
            mapping_key(mapping) == mapping_key(catalog.frobenius_image(mapping, 1))
        })
        .count();
    assert_eq!(fixed, 11);

    let representative_keys = catalog
        .work_items(0)
        .unwrap()
        .iter()
        .map(|item| mapping_key(mappings[item.mapping_index as usize]))
        .collect::<std::collections::BTreeSet<_>>();
    for &mapping in mappings {
        let canonical = [
            mapping_key(mapping),
            mapping_key(catalog.frobenius_image(mapping, 1)),
            mapping_key(catalog.frobenius_image(mapping, 2)),
        ]
        .into_iter()
        .min()
        .unwrap();
        assert!(representative_keys.contains(&canonical));
    }
}

#[test]
fn representative_cell_filter_is_an_exact_subscan() {
    let catalog = BalancedTransversalCatalog::q27();
    let a_by_x = std::array::from_fn(|index| ((index * index + 1) % 27) as u8);
    let mut full = [0u16; 530];
    let mut reduced = [0u16; 530];
    for ratio_case in 0..2 {
        let full_count = catalog
            .cell_avoiding_indices(ratio_case, &a_by_x, &mut full)
            .unwrap();
        let reduced_count = catalog
            .cell_avoiding_representatives(ratio_case, &a_by_x, &mut reduced)
            .unwrap();
        let full_set = full[..full_count]
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        assert!(reduced[..reduced_count]
            .iter()
            .all(|index| full_set.contains(index)));
        assert!(reduced_count <= catalog.work_items(ratio_case).unwrap().len());
    }
}

#[test]
fn cell_avoidance_is_equivariant_under_joint_frobenius_transport() {
    let catalog = BalancedTransversalCatalog::q27();
    let a_by_x = std::array::from_fn(|index| ((index * index + 1) % 27) as u8);
    for ratio_case in 0..2 {
        for &mapping in catalog.mappings(ratio_case).unwrap() {
            let allowed = (0..3).all(|index| {
                a_by_x[mapping.row_cubes[index] as usize] != mapping.forbidden_a[index]
            });
            for power in 1..=2 {
                let image = catalog.frobenius_image(mapping, power);
                let image_a = catalog.frobenius_carrier_evaluations(&a_by_x, power);
                let image_allowed = (0..3).all(|index| {
                    image_a[image.row_cubes[index] as usize] != image.forbidden_a[index]
                });
                assert_eq!(image_allowed, allowed);
            }
        }
    }
}

#[test]
fn weighted_work_queue_covers_every_normalized_mapping_once() {
    let catalog = BalancedTransversalCatalog::q27();
    let work = catalog.all_work_items();
    assert_eq!(work.len(), 714);
    assert_eq!(
        work.iter()
            .map(|item| usize::from(item.orbit_size))
            .sum::<usize>(),
        2_120
    );
    assert_eq!(work.iter().filter(|item| item.orbit_size == 1).count(), 11);
    assert_eq!(work.iter().filter(|item| item.orbit_size == 3).count(), 703);
    assert_eq!(work.iter().filter(|item| item.ratio_case == 0).count(), 184);
    assert_eq!(work.iter().filter(|item| item.ratio_case == 1).count(), 530);
}

#[test]
fn high_fiber_ledger_accepts_exact_overlap_and_rejects_overfill() {
    let spec = HighFiberSpec::new([1, 2, 3, 4, 5, 6, 7, 8, 9], 0b111).unwrap();
    assert_eq!(spec.cubic_count(), 3);
    let mut rows = Vec::with_capacity(26);
    rows.extend([[1, 2], [1, 3], [2, 3], [4, 5], [4, 6], [5, 6], [7, 8]]);
    rows.extend([1, 2, 3, 4, 4, 5, 5, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 9, 9].map(|root| [root, 10]));
    let mut ledger = HighFiberLedger::default();
    for &roots in &rows {
        assert!(ledger.try_push(&spec, roots));
    }
    assert_eq!(ledger.rows_done(), 26);
    assert!(ledger.is_complete(&spec));
    assert_eq!((ledger.zero_rows(), ledger.double_rows()), (0, 7));
    assert_eq!(ledger.carrier_nullity_upper_bound(&spec), Some(1));

    let mut overfill = HighFiberLedger::default();
    for _ in 0..3 {
        assert!(overfill.try_push(&spec, [1, 10]));
    }
    let snapshot = overfill;
    assert!(!overfill.try_push(&spec, [1, 11]));
    assert_eq!(overfill, snapshot);
    assert!(HighFiberSpec::new([1; 9], 0).is_none());
    assert!(HighFiberSpec::new([1, 2, 3, 4, 5, 6, 7, 8, 27], 0).is_none());

    for shift in 0..rows.len() {
        let mut permuted = HighFiberLedger::default();
        for offset in 0..rows.len() {
            assert!(permuted.try_push(&spec, rows[(shift + offset) % rows.len()]));
        }
        assert!(permuted.is_complete(&spec));
    }
    let mut reversed = HighFiberLedger::default();
    for &roots in rows.iter().rev() {
        assert!(reversed.try_push(&spec, roots));
    }
    assert!(reversed.is_complete(&spec));

    let spec_two_cubic = HighFiberSpec::new([1, 2, 3, 4, 5, 6, 7, 8, 9], 0b11).unwrap();
    let mut rows_two_cubic = rows.clone();
    let single_one = rows_two_cubic
        .iter()
        .position(|&roots| roots == [1, 10])
        .unwrap();
    rows_two_cubic[single_one] = [1, 3];
    let mut ledger_two_cubic = HighFiberLedger::default();
    for roots in rows_two_cubic {
        assert!(ledger_two_cubic.try_push(&spec_two_cubic, roots));
    }
    assert!(ledger_two_cubic.is_complete(&spec_two_cubic));
    assert_eq!(ledger_two_cubic.double_rows(), 8);
    assert_eq!(
        ledger_two_cubic.carrier_nullity_upper_bound(&spec_two_cubic),
        Some(0)
    );
}

#[test]
fn changed_high_fiber_spec_is_refused_without_mutating_the_ledger() {
    let original = HighFiberSpec::new([1, 2, 3, 4, 5, 6, 7, 8, 9], 0).unwrap();
    let changed = HighFiberSpec::new([1, 2, 3, 4, 5, 6, 7, 8, 9], 1).unwrap();
    let mut ledger = HighFiberLedger::default();
    for _ in 0..4 {
        assert!(ledger.try_push_high_values(&original, [1, 2], 2));
    }
    let snapshot = ledger;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ledger.try_push_high_values(&changed, [0, 0], 0)
    }));
    assert!(result.is_ok(), "changed target counts must not underflow");
    assert!(!result.unwrap());
    assert_eq!(ledger, snapshot);
    assert!(!ledger.try_push(&changed, [3, 4]));
    assert_eq!(ledger, snapshot);
    assert!(ledger.try_push_high_values(&original, [3, 4], 2));
}

#[test]
fn high_fiber_entries_refuse_mutated_carriers_before_field_table_indexing() {
    let catalog = BalancedTransversalCatalog::q27();
    let admitted = BalancedCarrierCoefficients::new([Q - 1; 9], [Q - 1; 9]).unwrap();
    let fiber = catalog.high_fiber_from_carrier(&admitted, Q - 1).unwrap();
    assert!(catalog.high_fiber_matches(&admitted, fiber));
    for slot in 0..9 {
        for value in [Q, u8::MAX] {
            let mut carrier = admitted;
            carrier.trace[slot] = value;
            assert!(!catalog.high_fiber_matches(&carrier, fiber));
            assert!(catalog.high_fiber_from_carrier(&carrier, Q - 1).is_none());
            carrier = admitted;
            carrier.product[slot] = value;
            assert!(!catalog.high_fiber_matches(&carrier, fiber));
            assert!(catalog.high_fiber_from_carrier(&carrier, Q - 1).is_none());
        }
    }

    let zero = BalancedCarrierCoefficients::new([0; 9], [0; 9]).unwrap();
    assert!(catalog.high_fiber_matches(&zero, HighFiberPolynomial::new(0, [0; 9]).unwrap()));
    assert!(catalog.high_fiber_from_carrier(&zero, 0).is_none());
    assert!(catalog.high_fiber_from_carrier(&admitted, Q).is_none());
    assert!(catalog
        .high_fiber_from_carrier(&admitted, u8::MAX)
        .is_none());
}

#[test]
fn two_high_fibers_reconstruct_and_verify_the_carrier() {
    let catalog = BalancedTransversalCatalog::q27();
    let carrier = BalancedCarrierCoefficients {
        trace: [4, 7, 11, 3, 18, 9, 22, 6, 1],
        product: [8, 2, 15, 20, 5, 17, 12, 24, 10],
        _reserved: [0; 14],
    };
    let make_fiber = |value: u8| {
        let mut coefficients = carrier.product;
        for (coefficient, &trace_coefficient) in coefficients.iter_mut().zip(&carrier.trace) {
            *coefficient = catalog.add(
                *coefficient,
                catalog.multiply(2, catalog.multiply(value, trace_coefficient)),
            );
        }
        coefficients[0] = catalog.add(coefficients[0], catalog.multiply(value, value));
        HighFiberPolynomial::new(value, coefficients).unwrap()
    };
    let reconstructed = catalog
        .reconstruct_carrier_from_fibers(make_fiber(1), make_fiber(2))
        .unwrap();
    assert_eq!(reconstructed, carrier);
    for value in 1..=9 {
        assert!(catalog.high_fiber_matches(&reconstructed, make_fiber(value)));
    }
    let mut corrupted = make_fiber(7);
    corrupted.coefficients[4] = catalog.add(corrupted.coefficients[4], 1);
    assert!(!catalog.high_fiber_matches(&reconstructed, corrupted));
    assert!(catalog
        .reconstruct_carrier_from_fibers(make_fiber(3), make_fiber(3))
        .is_none());
}

#[test]
fn every_unmarked_row_has_full_pair_difference_rank() {
    let catalog = BalancedTransversalCatalog::q27();
    for omitted in 1..27 {
        assert_eq!(catalog.unmarked_pair_local_rank(omitted), Some(6));
    }
    assert_eq!(catalog.unmarked_pair_local_rank(0), None);
    assert_eq!(catalog.unmarked_pair_local_rank(27), None);
}

#[test]
fn seed_search_reconstructs_once_and_checks_seven_families() {
    let catalog = BalancedTransversalCatalog::q27();
    let carrier = BalancedCarrierCoefficients {
        trace: [4, 7, 11, 3, 18, 9, 22, 6, 1],
        product: [8, 2, 15, 20, 5, 17, 12, 24, 10],
        _reserved: [0; 14],
    };
    let make_fiber = |value: u8| {
        let mut coefficients = carrier.product;
        for (coefficient, &trace_coefficient) in coefficients.iter_mut().zip(&carrier.trace) {
            *coefficient = catalog.add(
                *coefficient,
                catalog.multiply(2, catalog.multiply(value, trace_coefficient)),
            );
        }
        coefficients[0] = catalog.add(coefficients[0], catalog.multiply(value, value));
        HighFiberPolynomial::new(value, coefficients).unwrap()
    };
    let mut families: Vec<_> = (1..=9).map(|value| vec![make_fiber(value)]).collect();
    let mut decoy = make_fiber(1);
    decoy.coefficients[8] = catalog.add(decoy.coefficients[8], 1);
    families[0].insert(0, decoy);
    let witness = catalog
        .search_high_fiber_candidates(&families)
        .unwrap()
        .unwrap();
    assert_eq!(witness.seed_slots, [1, 2]);
    assert_eq!(witness.candidates_examined, 1);
    assert_eq!(witness.carrier, carrier);
    assert_eq!(witness.candidate_indices[0], 1);

    let mut impossible = families.clone();
    let mut corrupted = impossible[8][0];
    corrupted.coefficients[4] = catalog.add(corrupted.coefficients[4], 1);
    impossible[8] = vec![corrupted];
    assert!(catalog
        .search_high_fiber_candidates(&impossible)
        .unwrap()
        .is_none());
}

#[test]
fn eighteen_high_cells_reconstruct_the_unique_carrier() {
    let catalog = BalancedTransversalCatalog::q27();
    let mut cells = Vec::with_capacity(18);
    for x in 2..=10 {
        cells.push((x, x));
        cells.push((x, catalog.multiply(x, x)));
    }
    let solution = catalog.carrier_from_high_cells(&cells).unwrap();
    assert!(solution.consistent);
    assert_eq!(solution.rank, 18);
    let carrier = solution.carrier.unwrap();
    let mut expected_trace = [0; 9];
    expected_trace[1] = 1;
    expected_trace[2] = 1;
    let mut expected_product = [0; 9];
    expected_product[3] = 1;
    assert_eq!(carrier.trace, expected_trace);
    assert_eq!(carrier.product, expected_product);

    let partial = catalog.carrier_from_high_cells(&cells[..10]).unwrap();
    assert!(partial.consistent);
    assert!(partial.rank < 18);
    assert!(partial.carrier.is_none());

    cells.push((2, 0));
    let inconsistent = catalog.carrier_from_high_cells(&cells).unwrap();
    assert!(!inconsistent.consistent);
    assert!(inconsistent.carrier.is_none());
    assert_eq!(catalog.carrier_from_high_cells(&[(0, 1)]), None);
}

#[test]
fn transactional_cell_basis_rolls_back_by_rank() {
    let catalog = BalancedTransversalCatalog::q27();
    let mut cells = Vec::with_capacity(18);
    for x in 2..=10 {
        cells.push((x, x));
        cells.push((x, catalog.multiply(x, x)));
    }
    let mut basis = CarrierEquationBasis::default();
    for &(x, y) in &cells {
        assert_eq!(
            catalog.push_high_cell(&mut basis, x, y),
            Some(CarrierEquationPush::Independent)
        );
    }
    assert_eq!(basis.rank(), 18);
    let carrier = catalog.carrier_from_equation_basis(&basis).unwrap();
    let direct = catalog
        .carrier_from_high_cells(&cells)
        .unwrap()
        .carrier
        .unwrap();
    assert_eq!(carrier, direct);
    assert_eq!(
        catalog.push_high_cell(&mut basis, 2, 0),
        Some(CarrierEquationPush::Inconsistent)
    );
    assert_eq!(basis.rank(), 18);
    assert!(basis.pop_independent());
    assert_eq!(basis.rank(), 17);
    assert!(catalog.carrier_from_equation_basis(&basis).is_none());
    assert_eq!(
        catalog.push_high_cell(&mut basis, cells[17].0, cells[17].1),
        Some(CarrierEquationPush::Independent)
    );
    assert_eq!(catalog.carrier_from_equation_basis(&basis), Some(direct));
}

#[test]
fn spectral_prefix_replays_newton_update_and_terminal_gate() {
    let field = TernaryExtensionField::new(Q).unwrap();
    let catalog = BalancedTransversalCatalog::q27();
    let roots = [1, 4, 7, 11];
    let mut prefix = WittSpectralPrefix::default();
    for root in roots {
        assert!(prefix.try_push(&catalog, root));
    }
    let e1 = roots.iter().fold(0, |sum, &root| field.add(sum, root));
    let e2 = (0..4)
        .flat_map(|left| ((left + 1)..4).map(move |right| (left, right)))
        .fold(0, |sum, (left, right)| {
            field.add(sum, field.multiply(roots[left], roots[right]))
        });
    let e3 = (0..4)
        .flat_map(|left| {
            ((left + 1)..4)
                .flat_map(move |middle| ((middle + 1)..4).map(move |right| (left, middle, right)))
        })
        .fold(0, |sum, (left, middle, right)| {
            field.add(
                sum,
                field.multiply(field.multiply(roots[left], roots[middle]), roots[right]),
            )
        });
    let e4 = roots
        .iter()
        .fold(1, |product, &root| field.multiply(product, root));
    assert_eq!(prefix.elementary(), [e1, e2, e3, e4]);

    let top_a = [5, 6, 7, 8];
    for ratio_case in 0..2 {
        let h2 = catalog
            .witt2_coefficient_gate(ratio_case, [top_a[2], top_a[3]])
            .unwrap();
        let h4 = catalog.witt4_coefficient_gate(ratio_case, top_a).unwrap();
        let target_e4 = catalog.multiply(2, catalog.add(h4, catalog.multiply(h2, h2)));
        for free_e3 in [0, 13, 26] {
            let terminal = WittSpectralPrefix {
                elementary: [0, h2, free_e3, target_e4],
                roots_done: 54,
                _reserved: [0; 3],
            };
            assert!(terminal.is_complete(&catalog, ratio_case, top_a));
        }
    }
}

fn first_mapping_high_spec(
    catalog: &BalancedTransversalCatalog,
    ratio_case: usize,
) -> HighFiberSpec {
    let mapping = catalog.mappings(ratio_case).unwrap()[0];
    let mut values = mapping.columns.to_vec();
    for value in 1..Q {
        if !values.contains(&value) {
            values.push(value);
            if values.len() == 9 {
                break;
            }
        }
    }
    values.sort_unstable();
    let values: [u8; 9] = values.try_into().unwrap();
    let cubic_mask = values.iter().enumerate().fold(0u16, |mask, (slot, value)| {
        mask | (u16::from(mapping.columns.contains(value)) << slot)
    });
    HighFiberSpec::new(values, cubic_mask).unwrap()
}

#[test]
fn affine_entries_refuse_mutated_carrier_families() {
    let catalog = BalancedTransversalCatalog::q27();
    let spec = first_mapping_high_spec(&catalog, 0);
    let engine = BalancedDfsEngine {
        catalog: &catalog,
        ratio_case: 0,
        mapping_index: 0,
        spec: &spec,
        limits: BalancedDfsLimits::default(),
        stats: BalancedDfsStats::default(),
        cores: Vec::new(),
        seen_carriers: FxHashSet::default(),
        witness: None,
        incomplete: false,
    };
    let mut product = [0; 9];
    product[0] = 2;
    let origin = BalancedCarrierCoefficients::new([0; 9], product).unwrap();
    let direction = BalancedCarrierCoefficients::new([0; 9], [0; 9]).unwrap();
    let point = CarrierAffineFamily {
        origin,
        direction: None,
    };
    let line = CarrierAffineFamily {
        origin,
        direction: Some(direction),
    };
    assert_eq!(catalog.carrier_affine_member(point, 0), Some(origin));
    assert!(catalog.carrier_affine_member(point, 1).is_none());
    for parameter in [0, 1, Q - 1] {
        assert_eq!(catalog.carrier_affine_member(line, parameter), Some(origin));
    }
    assert_eq!(engine.split_parameter_mask(point), (1, Vec::new()));
    assert_eq!(
        engine.split_parameter_mask(line),
        ((1u32 << Q) - 1, Vec::new())
    );
    for family in [point, line] {
        for parameter in [Q, u8::MAX] {
            assert!(catalog.carrier_affine_member(family, parameter).is_none());
        }
    }

    for slot in 0..9 {
        for value in [Q, u8::MAX] {
            let mut bad_trace = origin;
            bad_trace.trace[slot] = value;
            let mut bad_product = origin;
            bad_product.product[slot] = value;
            for carrier in [bad_trace, bad_product] {
                for family in [
                    CarrierAffineFamily {
                        origin: carrier,
                        direction: None,
                    },
                    CarrierAffineFamily {
                        origin: carrier,
                        direction: Some(direction),
                    },
                    CarrierAffineFamily {
                        origin,
                        direction: Some(carrier),
                    },
                ] {
                    for parameter in [0, 1, Q - 1] {
                        assert!(catalog.carrier_affine_member(family, parameter).is_none());
                    }
                }
            }
        }
    }
    #[cfg(debug_assertions)]
    {
        let mut malformed = line;
        malformed.direction.as_mut().unwrap().trace[0] = Q;
        assert!(std::panic::catch_unwind(|| engine.split_parameter_mask(malformed)).is_err());
    }
}

#[test]
fn rank_seventeen_basis_enumerates_exactly_the_mobius_parameter_line() {
    let catalog = BalancedTransversalCatalog::q27();
    let mut cells = Vec::with_capacity(18);
    for x in 2..=10 {
        cells.push((x, x));
        cells.push((x, catalog.multiply(x, x)));
    }
    let full = catalog
        .carrier_from_high_cells(&cells)
        .unwrap()
        .carrier
        .unwrap();
    let mut basis = CarrierEquationBasis::default();
    for &(x, y) in &cells[..17] {
        assert_eq!(
            catalog.push_high_cell(&mut basis, x, y),
            Some(CarrierEquationPush::Independent)
        );
    }
    assert_eq!(basis.rank(), 17);
    let family = catalog.carrier_affine_family(&basis).unwrap();
    assert!(family.direction.is_some());
    let members = (0..Q)
        .map(|parameter| catalog.carrier_affine_member(family, parameter).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(members.len(), 27);
    assert!(members.contains(&full));
    for left in 0..members.len() {
        for right in left + 1..members.len() {
            assert_ne!(members[left], members[right]);
        }
    }
    assert!(catalog.carrier_affine_member(family, Q).is_none());
}

#[test]
fn completed_exceptional_mobius_profile_leaves_at_least_eight_split_parameters() {
    let catalog = BalancedTransversalCatalog::q27();

    // H has the seven double rows as its simple roots.  The affine
    // carrier line has direction (P,Q)=(H,XH), so y=x is fixed on
    // every singleton row.  This realizes the extremal situation behind
    // the general count: seven full masks and nineteen masks that can
    // each remove at most one of the twenty-seven parameters.
    let mut h = [0u8; 9];
    h[0] = 1;
    for (degree, root) in (1..=7u8).enumerate() {
        let mut next = [0u8; 9];
        for index in 0..=degree {
            next[index + 1] = catalog.add(next[index + 1], h[index]);
            next[index] = catalog.add(
                next[index],
                catalog.multiply(2, catalog.multiply(root, h[index])),
            );
        }
        h = next;
    }

    let mut cells = Vec::with_capacity(33);
    for x in 1..Q {
        cells.push((x, x));
        if x <= 7 {
            cells.push((x, catalog.multiply(2, x)));
        }
    }
    let mut basis = CarrierEquationBasis::default();
    for &(x, y) in &cells {
        assert_ne!(
            catalog.push_high_cell(&mut basis, x, y),
            Some(CarrierEquationPush::Inconsistent)
        );
    }
    assert_eq!(basis.rank(), 17);
    let family = catalog.carrier_affine_family(&basis).unwrap();
    let direction = family.direction.unwrap();
    assert_eq!(direction.trace, h);
    assert_eq!(direction.product[0], 0);
    assert_eq!(direction.product[1..], h[..8]);

    let mut split_parameters = (1u32 << Q) - 1;
    for x in 1..Q {
        let mut row_mask = 0u32;
        for parameter in 0..Q {
            let carrier = catalog.carrier_affine_member(family, parameter).unwrap();
            let trace = catalog.evaluate_polynomial(&carrier.trace, x);
            let product = catalog.evaluate_polynomial(&carrier.product, x);
            let discriminant =
                catalog.add(catalog.multiply(trace, trace), catalog.multiply(2, product));
            if catalog.nonzero_square[discriminant as usize] {
                row_mask |= 1 << parameter;
            }
        }
        split_parameters &= row_mask;
    }
    assert!(split_parameters.count_ones() >= 8);
}

#[test]
fn terminal_replay_refuses_mutated_carriers_before_field_table_indexing() {
    let catalog = BalancedTransversalCatalog::q27();
    let spec = HighFiberSpec::new([1, 2, 3, 4, 5, 6, 7, 8, 9], 0).unwrap();
    let mut carrier = BalancedCarrierCoefficients::new([0; 9], [0; 9]).unwrap();
    carrier.trace[0] = 255;
    let result = std::panic::catch_unwind(|| catalog.check_balanced_terminal(0, 0, &spec, carrier));
    assert!(
        result.is_ok(),
        "carrier fields need admission before replay"
    );
    assert_eq!(
        result.unwrap(),
        Err(BalancedTerminalRejection::CarrierDoesNotSplit)
    );

    for slot in 0..9 {
        for value in [Q, u8::MAX] {
            let mut carrier = BalancedCarrierCoefficients::new([0; 9], [0; 9]).unwrap();
            carrier.trace[slot] = value;
            assert_eq!(
                catalog.check_balanced_terminal(0, 0, &spec, carrier),
                Err(BalancedTerminalRejection::CarrierDoesNotSplit)
            );
            carrier.trace[slot] = 0;
            carrier.product[slot] = value;
            assert_eq!(
                catalog.check_balanced_terminal(0, 0, &spec, carrier),
                Err(BalancedTerminalRejection::CarrierDoesNotSplit)
            );
        }
    }
}

#[test]
fn terminal_replay_rejects_a_nonsplit_row_before_profile_gates() {
    let catalog = BalancedTransversalCatalog::q27();
    let spec = first_mapping_high_spec(&catalog, 0);
    let mut trace = [0; 9];
    trace[1] = 1;
    trace[2] = 1;
    let mut product = [0; 9];
    product[3] = 1;
    let carrier = BalancedCarrierCoefficients {
        trace,
        product,
        _reserved: [0; 14],
    };
    assert_eq!(
        catalog.check_balanced_terminal(0, 0, &spec, carrier),
        Err(BalancedTerminalRejection::CarrierDoesNotSplit)
    );
}

#[test]
fn discriminant_square_mask_is_exactly_the_distinct_split_condition() {
    let catalog = BalancedTransversalCatalog::q27();
    let carriers = [
        BalancedCarrierCoefficients::new([1, 2, 0, 0, 0, 0, 0, 0, 0], [0, 1, 1, 0, 0, 0, 0, 0, 0])
            .unwrap(),
        BalancedCarrierCoefficients::new([0, 1, 1, 0, 0, 0, 0, 0, 0], [0, 0, 0, 1, 0, 0, 0, 0, 0])
            .unwrap(),
    ];
    for carrier in carriers {
        for x in 1..Q {
            let trace = catalog.evaluate_polynomial(&carrier.trace, x);
            let product = catalog.evaluate_polynomial(&carrier.product, x);
            let discriminant =
                catalog.add(catalog.multiply(trace, trace), catalog.multiply(2, product));
            let root_count = (0..Q)
                .filter(|&y| {
                    catalog.add(
                        catalog.add(
                            catalog.multiply(y, y),
                            catalog.multiply(2, catalog.multiply(trace, y)),
                        ),
                        product,
                    ) == 0
                })
                .count();
            assert_eq!(
                catalog.nonzero_square[discriminant as usize],
                root_count == 2
            );
        }
    }
}

#[test]
fn bounded_high_incidence_dfs_never_promotes_cutoff_to_rejection() {
    let catalog = BalancedTransversalCatalog::q27();
    let spec = first_mapping_high_spec(&catalog, 0);
    let result = catalog
        .search_high_incidence_spec(
            0,
            0,
            &spec,
            BalancedDfsLimits {
                max_nodes: 2,
                max_terminal_carriers: 0,
            },
        )
        .unwrap();
    assert_eq!(result.status, BalancedDfsStatus::Incomplete);
    assert!(result.witness.is_none());
    assert_eq!(result.stats.nodes, 2);
    assert!(result.rejection_cores.is_empty());
}

#[test]
fn nine_high_value_stream_has_exact_binomial_domain() {
    let mut values = [1, 2, 3, 4, 5, 6, 7, 8, 9];
    let mut count = 1u64;
    while next_nine_subset(&mut values) {
        count += 1;
    }
    assert_eq!(count, 3_124_550);
    assert_eq!(values, [18, 19, 20, 21, 22, 23, 24, 25, 26]);
}

#[test]
fn bounded_714_task_queue_stays_explicitly_incomplete() {
    let catalog = BalancedTransversalCatalog::q27();
    let result = catalog
        .search_balanced_work_queue(BalancedQueueLimits {
            max_tasks: 1,
            max_high_sets_per_task: 1,
            per_high_set: BalancedDfsLimits {
                max_nodes: 1,
                max_terminal_carriers: 0,
            },
        })
        .unwrap();
    assert_eq!(result.status, BalancedDfsStatus::Incomplete);
    assert_eq!(result.tasks.len(), 1);
    assert_eq!(result.tasks[0].high_sets_examined, 1);
    assert_eq!(result.tasks[0].stats.nodes, 1);
}

#[test]
fn bounded_work_batch_retains_every_checkpoint() {
    let catalog = BalancedTransversalCatalog::q27();
    let result = catalog
        .search_balanced_work_batch(BalancedQueueLimits {
            max_tasks: 8,
            max_high_sets_per_task: 1,
            per_high_set: BalancedDfsLimits {
                max_nodes: 1,
                max_terminal_carriers: 0,
            },
        })
        .unwrap();
    assert_eq!(result.status, BalancedDfsStatus::Incomplete);
    assert_eq!(result.tasks.len(), 8);
    assert!(result
        .tasks
        .iter()
        .enumerate()
        .all(|(ordinal, task)| usize::from(task.work_ordinal) == ordinal));
}

#[cfg(feature = "parallel")]
#[test]
fn parallel_work_batch_is_deterministic_across_thread_counts() {
    let catalog = BalancedTransversalCatalog::q27();
    let limits = BalancedQueueLimits {
        max_tasks: 8,
        max_high_sets_per_task: 1,
        per_high_set: BalancedDfsLimits {
            max_nodes: 1,
            max_terminal_carriers: 0,
        },
    };
    let expected = catalog.search_balanced_work_batch(limits).unwrap();
    for threads in [1, 2, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        assert_eq!(
            pool.install(|| catalog.search_balanced_work_batch_parallel(limits))
                .unwrap(),
            expected
        );
    }
}
