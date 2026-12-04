use ergodis::observational::{
    compile_layered_observational, compile_observational_with_policy, CertificatePolicy,
    FinitePresentation, GeneratorSpec, LayeredGeneratorSpec,
};
use ergodis::{
    compile_alignment_attachment, compile_binary_commutant,
    compile_verified_explicit_binary_support, search_alignment_attachment,
    AlignmentSearchWorkspace, BinarySupportCandidate, CanonicalContextBasis,
    CompiledBinaryLinearCode, CompiledCssDistance, CostTable, CyclicOrbitLocks, DenseSelector,
    ExplicitBinarySupportProblem, FinitePermutationAction, Gf4, Matrix, PackedBinaryAction,
    PackedBinaryLinearMap, Prime, PrimePolynomialRecurrence, PrimeQuadraticCharacter,
    RankBoundedContextCache, RankOneProbeCache, ResidualHittingWorkspace, SparseSelector,
};
use std::convert::Infallible;

use crate::test_alloc;

struct AllocationHalfTurn;

impl FinitePermutationAction for AllocationHalfTurn {
    type Error = Infallible;

    fn point_count(&self) -> u32 {
        30
    }

    fn generator_count(&self) -> u32 {
        1
    }

    fn apply(&self, _generator: u32, point: u32) -> Result<u32, Self::Error> {
        Ok((point + 15) % 30)
    }
}

#[cfg(feature = "control-plane")]
use ergodis::{
    search_alignment_attachment_controlled, AlignmentBranchFeatures, AlignmentError,
    AlignmentSearchControl, AlignmentSearchPoint,
};

fn tracked_allocations<T>(operation: impl FnOnce() -> T) -> (T, usize) {
    let (result, events) = test_alloc::measure_current_thread_allocations(operation);
    let allocator_events = events
        .allocations
        .checked_add(events.reallocations)
        .expect("allocation-event count overflow");
    (result, allocator_events as usize)
}

#[test]
fn cyclic_orbit_lock_census_allocates_nothing_after_compilation() {
    let locks = CyclicOrbitLocks::compile(&AllocationHalfTurn).unwrap();
    let mut counts = [0_u32; 30];
    let (checksum, allocations) = tracked_allocations(|| {
        let mut checksum = 0_u64;
        for _ in 0..1_000 {
            assert!(locks.write_locked_counts(&mut counts));
            checksum += u64::from(locks.locked_at_shift(15).unwrap());
        }
        checksum
    });
    assert_eq!(checksum, 30_000);
    assert_eq!(allocations, 0);
}

#[test]
fn binary_linear_weight_scan_allocates_nothing_after_compilation() {
    let generator = Matrix::new::<2>(
        3,
        8,
        vec![
            1, 1, 1, 1, 0, 0, 0, 0, //
            0, 0, 1, 1, 1, 1, 0, 0, //
            0, 0, 0, 0, 1, 1, 1, 1,
        ],
    )
    .unwrap();
    let compiled = CompiledBinaryLinearCode::compile(&generator).unwrap();
    let mut workspace = compiled.workspace();
    let (summary, allocations) =
        tracked_allocations(|| compiled.minimum_nonzero_weight_scan(&mut workspace));
    assert_eq!(summary.weight, Some(4));
    assert_eq!(summary.candidates, 7);
    assert_eq!(allocations, 0);
}

#[test]
fn binary_linear_brouwer_zimmermann_allocates_nothing_after_compilation() {
    let rank = 24;
    let coordinates = rank * 2;
    let mut entries = vec![0_u8; rank * coordinates];
    for row in 0..rank {
        entries[row * coordinates + row] = 1;
        entries[row * coordinates + rank + row] = 1;
    }
    let generator = Matrix::new::<2>(rank, coordinates, entries).unwrap();
    let compiled = CompiledBinaryLinearCode::compile(&generator).unwrap();
    let mut workspace = compiled.workspace();
    let (summary, allocations) =
        tracked_allocations(|| compiled.minimum_nonzero_weight_auto_scan(&mut workspace));
    assert_eq!(summary.weight, Some(2));
    assert_eq!(summary.candidates, 48);
    assert_eq!(allocations, 0);
}

#[test]
fn aligned_attachment_verification_allocates_nothing() {
    let problem = compile_alignment_attachment(8).unwrap();
    let selected = [
        0_u32, 1, 2, 3, 5, 7, 8, 11, 13, 14, 20, 22, 23, 28, 29, 30, 51,
    ]
    .into_iter()
    .fold(0_u64, |mask, index| mask | (1_u64 << index));
    let (separates, allocations) = tracked_allocations(|| problem.separates(selected).unwrap());
    assert!(separates);
    assert_eq!(allocations, 0);

    let mut signature = vec![0_u8; problem.closure_signature_len()];
    let (_, signature_allocations) = tracked_allocations(|| {
        problem
            .write_closure_signature(selected, &mut signature)
            .unwrap()
    });
    assert_eq!(signature_allocations, 0);
}

#[test]
fn aligned_attachment_search_allocates_nothing_after_workspace_construction() {
    let problem = compile_alignment_attachment(5).unwrap();
    let mut workspace = AlignmentSearchWorkspace::new(9, 1 << 18).unwrap();
    let (result, allocations) =
        tracked_allocations(|| search_alignment_attachment(&problem, 9, &mut workspace).unwrap());
    assert!(result.0.is_some());
    assert_eq!(allocations, 0);
}

#[cfg(feature = "control-plane")]
struct IdleSearchControl;

#[cfg(feature = "control-plane")]
impl AlignmentSearchControl for IdleSearchControl {
    fn steering_pending(&self) -> bool {
        false
    }

    fn safe_point(&mut self, _point: AlignmentSearchPoint) -> Result<(), AlignmentError> {
        Ok(())
    }

    fn heartbeat(&mut self, _point: AlignmentSearchPoint) -> Result<(), AlignmentError> {
        Ok(())
    }

    fn ordering_active(&self, _root_candidate: Option<u32>, _root_orbit: Option<u32>) -> bool {
        false
    }

    fn score_branch(&mut self, _features: AlignmentBranchFeatures) -> Result<i64, AlignmentError> {
        Ok(0)
    }
}

#[cfg(feature = "control-plane")]
#[test]
fn controlled_alignment_search_allocates_nothing_after_setup() {
    let problem = compile_alignment_attachment(5).unwrap();
    let mut workspace = AlignmentSearchWorkspace::new(9, 1 << 18).unwrap();
    let mut control = IdleSearchControl;
    let (_, allocations) = tracked_allocations(|| {
        search_alignment_attachment_controlled(&problem, 9, 1, &mut workspace, 4096, &mut control)
            .unwrap()
    });
    assert_eq!(allocations, 0);
}

#[test]
fn residual_hitting_solve_write_and_replay_allocate_nothing_after_setup() {
    let clauses = [0b0011_u64, 0b0101, 0b1010, 0b1100];
    let mut workspace = ResidualHittingWorkspace::new(1);
    let (answer, solve_allocations) =
        tracked_allocations(|| workspace.is_hittable(&clauses, 0b1111, 1).unwrap());
    assert!(!answer);
    assert_eq!(solve_allocations, 0);

    let (records, write_allocations) = tracked_allocations(|| {
        workspace
            .write_refutation(&clauses, 0b1111, 1, 4, &mut std::io::sink())
            .unwrap()
    });
    assert_eq!(records, Some(4));
    assert_eq!(write_allocations, 0);

    let mut proof = Vec::new();
    workspace
        .write_refutation(&clauses, 0b1111, 1, 4, &mut proof)
        .unwrap();
    let (verified, replay_allocations) = tracked_allocations(|| {
        ergodis::residual_hitting::verify_residual_hitting_refutation(
            &clauses,
            0b1111,
            1,
            &mut &proof[..],
        )
        .unwrap()
    });
    assert_eq!(verified, 4);
    assert_eq!(replay_allocations, 0);
}

#[test]
fn symmetry_quotiented_attachment_search_allocates_nothing_in_the_hot_loop() {
    let problem = compile_alignment_attachment(5).unwrap();
    let mut workspace = AlignmentSearchWorkspace::new(9, 1 << 18).unwrap();
    assert_eq!(workspace.set_point_stabilizer(&problem, 1).unwrap(), 12);
    let (result, allocations) =
        tracked_allocations(|| search_alignment_attachment(&problem, 9, &mut workspace).unwrap());
    assert!(result.0.is_some());
    assert_eq!(allocations, 0);
}

#[test]
fn compact_seen_attachment_search_allocates_nothing_in_the_hot_loop() {
    let problem = compile_alignment_attachment(5).unwrap();
    let mut workspace = AlignmentSearchWorkspace::new(9, 1 << 18).unwrap();
    workspace.enable_compact_seen(&problem, 1).unwrap();
    let (result, allocations) =
        tracked_allocations(|| search_alignment_attachment(&problem, 9, &mut workspace).unwrap());
    assert!(result.0.is_some());
    assert_eq!(allocations, 0);
}

#[test]
fn aligned_fractional_separation_allocates_nothing() {
    let problem = compile_alignment_attachment(8).unwrap();
    let weights = (0..problem.triples().len())
        .map(|index| ((17 * index + 3) % 31) as f64 / 37.0)
        .collect::<Vec<_>>();
    let (context, allocations) =
        tracked_allocations(|| problem.minimum_fractional_context(&weights).unwrap());
    assert!(context.weight.is_finite());
    assert_eq!(allocations, 0);
}

struct ThreeCycle;

impl FinitePermutationAction for ThreeCycle {
    type Error = Infallible;

    fn point_count(&self) -> u32 {
        3
    }

    fn generator_count(&self) -> u32 {
        1
    }

    fn apply(&self, _generator: u32, point: u32) -> Result<u32, Self::Error> {
        Ok((point + 1) % 3)
    }
}

#[test]
fn verified_semantic_symmetry_evaluation_allocates_nothing() {
    let candidates = vec![
        BinarySupportCandidate::new(0b001, 7),
        BinarySupportCandidate::new(0b010, 7),
        BinarySupportCandidate::new(0b100, 7),
        BinarySupportCandidate::new(0b011, 9),
        BinarySupportCandidate::new(0b110, 9),
        BinarySupportCandidate::new(0b101, 9),
    ];
    let problem = ExplicitBinarySupportProblem::new(3, candidates).unwrap();
    let verified = compile_verified_explicit_binary_support(&ThreeCycle, problem).unwrap();

    let (answer, allocations) = tracked_allocations(|| verified.anchored_minimum());
    assert_eq!(answer.unwrap().candidate().cost(), 7);
    assert_eq!(allocations, 0);

    let subproblem = verified.cover().subproblems().next().unwrap();
    let result = verified.backend_result(subproblem, 0).unwrap();
    let (_, boundary_allocations) = tracked_allocations(|| {
        verified
            .write_anchored_lp(subproblem, &mut std::io::sink())
            .unwrap();
        verified.verify_backend_result(result).unwrap();
        verified.verify_complete_backend_results(&[result]).unwrap();
    });
    assert_eq!(boundary_allocations, 0);
}

#[test]
fn bounded_commutant_scan_allocation_count_is_candidate_independent() {
    let generator = PackedBinaryLinearMap::new(3, vec![0b010, 0b011, 0b100]).unwrap();
    let action = PackedBinaryAction::new(3, vec![generator]).unwrap();
    let commutant = compile_binary_commutant(&action).unwrap();

    let (short, short_allocations) =
        tracked_allocations(|| commutant.search_extension_field(&[3], 1).unwrap());
    let (full, full_allocations) =
        tracked_allocations(|| commutant.search_extension_field(&[3], 8).unwrap());
    assert!(short.field.is_none());
    assert!(full.field.is_none());
    assert!(full.combinations_examined > short.combinations_examined);
    assert_eq!(full_allocations, short_allocations);
}

#[test]
fn connected_css_search_has_no_per_support_allocations() {
    let physical = Matrix::new::<2>(
        3,
        8,
        vec![
            1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 1, 0, 0, 1, 0, 1, 1, 0,
        ],
    )
    .unwrap();
    let logical = Matrix::new::<2>(1, 8, vec![1, 0, 1, 0, 1, 0, 1, 0]).unwrap();
    let compiled = CompiledCssDistance::compile(&physical, &logical).unwrap();
    let (_, shallow_allocations) = tracked_allocations(|| {
        compiled
            .search_bounded(&[0, 1, 2, 3, 4, 5, 6, 7], 3)
            .unwrap()
    });
    let (_, deep_allocations) = tracked_allocations(|| {
        compiled
            .search_bounded(&[0, 1, 2, 3, 4, 5, 6, 7], 8)
            .unwrap()
    });
    assert!(
        shallow_allocations <= 6,
        "shallow CSS search allocated {shallow_allocations} times"
    );
    assert!(
        deep_allocations <= shallow_allocations + 1,
        "CSS search allocations grew from {shallow_allocations} to {deep_allocations}"
    );
}

fn gf4_scalar_table(costs: &[u32]) -> CostTable {
    CostTable::from_entries_field::<Gf4>(
        1,
        1,
        costs.iter().enumerate().map(|(label, &cost)| {
            (
                Matrix::new_field::<Gf4>(1, 1, vec![label as u8]).unwrap(),
                cost,
            )
        }),
    )
    .unwrap()
}

fn distinguishing_chain(states: u32) -> FinitePresentation {
    let mut observations = vec![0; states as usize];
    observations[states as usize - 1] = 1;
    FinitePresentation::new(
        [states],
        observations,
        [GeneratorSpec {
            source_sort: 0,
            target_sort: 0,
            transitions: (0..states)
                .map(|state| (state + 1).min(states - 1))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        }],
    )
    .unwrap()
}

fn four_generator_fixture(states: u32) -> FinitePresentation {
    let mut observations = vec![0; states as usize];
    observations[states as usize - 1] = 1;
    let generators = (0..4_u64)
        .map(|generator| {
            let mut random = 0x9e37_79b9_7f4a_7c15_u64 ^ generator;
            let transitions = (0..states)
                .map(|_| {
                    random ^= random << 13;
                    random ^= random >> 7;
                    random ^= random << 17;
                    (random % u64::from(states)) as u32
                })
                .collect::<Vec<_>>()
                .into_boxed_slice();
            GeneratorSpec {
                source_sort: 0,
                target_sort: 0,
                transitions,
            }
        })
        .collect::<Vec<_>>();
    FinitePresentation::new([states], observations, generators).unwrap()
}

#[test]
fn observational_worklist_has_no_per_split_allocation_growth() {
    let small = distinguishing_chain(64);
    let large = distinguishing_chain(1_024);
    let (_, small_allocations) = tracked_allocations(|| {
        compile_observational_with_policy(&small, CertificatePolicy::SplitTranscript).unwrap()
    });
    let (_, large_allocations) = tracked_allocations(|| {
        compile_observational_with_policy(&large, CertificatePolicy::SplitTranscript).unwrap()
    });

    assert!(
        large_allocations <= small_allocations + 2,
        "worklist allocations grew from {small_allocations} to {large_allocations}"
    );
}

#[test]
fn observational_multiway_has_no_per_event_allocation_growth() {
    let small = four_generator_fixture(64);
    let large = four_generator_fixture(1_024);
    let (_, small_allocations) = tracked_allocations(|| {
        compile_observational_with_policy(&small, CertificatePolicy::MultiwayTranscript).unwrap()
    });
    let (_, large_allocations) = tracked_allocations(|| {
        compile_observational_with_policy(&large, CertificatePolicy::MultiwayTranscript).unwrap()
    });

    assert!(
        large_allocations <= small_allocations + 2,
        "multiway allocations grew from {small_allocations} to {large_allocations}"
    );
}

#[test]
fn layered_compiler_has_no_per_state_allocation_growth() {
    let generators = [LayeredGeneratorSpec {
        source_sort: 0,
        target_sort: 1,
    }];
    let (_, small_allocations) = tracked_allocations(|| {
        compile_layered_observational(
            &[64, 64],
            &generators,
            |_, state| state % 7,
            |_, state| state,
        )
        .unwrap()
    });
    let (_, large_allocations) = tracked_allocations(|| {
        compile_layered_observational(
            &[4_096, 4_096],
            &generators,
            |_, state| state % 7,
            |_, state| state,
        )
        .unwrap()
    });
    assert!(
        large_allocations <= small_allocations + 2,
        "layered allocations grew from {small_allocations} to {large_allocations}"
    );
}

#[test]
fn contextual_cache_scans_have_constant_allocation_envelopes() {
    let inner = gf4_scalar_table(&[0, 1, 1, 2]);
    let target = gf4_scalar_table(&[1, 0, 2, 1]);
    let dual =
        Matrix::new_field::<Gf4>(3, 5, vec![0, 1, 1, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 1, 1]).unwrap();
    let mut projective = RankOneProbeCache::<Gf4>::new(&inner, &target, 5, 0, 2).unwrap();
    let (cold, cold_allocations) =
        tracked_allocations(|| projective.context_cost_cached(&dual).unwrap());
    let (warm, warm_allocations) =
        tracked_allocations(|| projective.context_cost_cached(&dual).unwrap());
    assert_eq!(cold.cost, warm.cost);
    assert_eq!(warm.work.cache_hits, warm.work.distinct_subspaces);
    assert!(
        cold_allocations <= 16,
        "projective cold scan allocated {cold_allocations} times"
    );
    assert!(
        warm_allocations <= 8,
        "projective warm scan allocated {warm_allocations} times"
    );

    let entries = (0u8..4).map(|bits| {
        let label = Matrix::new::<2>(1, 2, vec![bits & 1, (bits >> 1) & 1]).unwrap();
        let cost = label.as_slice().iter().filter(|&&value| value != 0).count() as u32;
        (label, cost)
    });
    let rank_two = CostTable::from_entries::<2>(1, 2, entries).unwrap();
    let dual = Matrix::new::<2>(3, 5, vec![0, 1, 1, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 1, 1]).unwrap();
    let mut bounded =
        RankBoundedContextCache::<Prime<2>>::new(&rank_two, &rank_two, 5, 0, 2).unwrap();
    let (cold, cold_allocations) =
        tracked_allocations(|| bounded.context_cost_cached(&dual).unwrap());
    let (warm, warm_allocations) =
        tracked_allocations(|| bounded.context_cost_cached(&dual).unwrap());
    assert_eq!(cold.cost, warm.cost);
    assert_eq!(warm.work.cache_hits, warm.work.distinct_subspaces);
    assert!(
        cold_allocations <= 24,
        "rank-bounded cold scan allocated {cold_allocations} times"
    );
    assert!(
        warm_allocations <= 10,
        "rank-bounded warm scan allocated {warm_allocations} times"
    );
}

#[test]
fn frozen_envelope_canonical_query_allocates_nothing() {
    let entries = (0u8..4).map(|bits| {
        let label = Matrix::new::<2>(1, 2, vec![bits & 1, (bits >> 1) & 1]).unwrap();
        let cost = label.as_slice().iter().filter(|&&value| value != 0).count() as u32;
        (label, cost)
    });
    let rank_two = CostTable::from_entries::<2>(1, 2, entries).unwrap();
    let mut cache =
        RankBoundedContextCache::<Prime<2>>::new(&rank_two, &rank_two, 5, 0, 2).unwrap();
    let envelope = cache.compile_frozen_full_span_envelope(4, 307).unwrap();
    let context = Matrix::new::<2>(
        4,
        5,
        vec![0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 1],
    )
    .unwrap();
    let canonical = CanonicalContextBasis::new::<Prime<2>>(&context, 5, 0).unwrap();
    let (answer, allocations) =
        tracked_allocations(|| envelope.context_cost_canonical(&canonical).unwrap());
    assert_eq!(answer.context_rank, 4);
    assert_eq!(allocations, 0);
}

#[test]
fn successive_selector_allocates_only_its_returned_assignment() {
    let selector = DenseSelector::<Prime<5>>::new([1, 1], [0, 1, 1, 0]).unwrap();
    let mut workspace = selector.workspace();
    let (answer, allocations) =
        tracked_allocations(|| selector.select_nonzero(&mut workspace).unwrap());
    assert_eq!(&*answer.assignment, &[0, 1]);
    assert!(
        allocations <= 1,
        "selector hot path allocated {allocations} times"
    );
}

#[test]
fn sparse_selector_allocates_only_its_returned_assignment() {
    let selector = SparseSelector::<Prime<5>>::new([1, 1], vec![(1, 1), (2, 1)]).unwrap();
    let mut workspace = selector.workspace();
    let (answer, allocations) =
        tracked_allocations(|| selector.select_nonzero(&mut workspace).unwrap());
    assert_eq!(&*answer.assignment, &[0, 1]);
    assert!(
        allocations <= 1,
        "sparse selector hot path allocated {allocations} times"
    );
}

#[test]
fn character_sum_census_allocates_nothing() {
    let character = PrimeQuadraticCharacter::new(97).unwrap();
    let coefficients = character.reduce_coefficients(&[36, -108, 105, -36]);
    let (sum, allocations) = tracked_allocations(|| {
        let mut sum = 0;
        for _ in 0..1_000 {
            sum += character
                .polynomial_census_reduced(&coefficients)
                .unwrap()
                .sum();
        }
        sum
    });
    assert_ne!(sum, 0);
    assert_eq!(allocations, 0);
}

#[test]
fn recurrence_character_sum_census_allocates_nothing_after_compilation() {
    let character = PrimeQuadraticCharacter::new(97).unwrap();
    let coefficients = character.reduce_coefficients(&[36, -108, 105, -36]);
    let mut recurrence = PrimePolynomialRecurrence::compile(97, &coefficients).unwrap();
    let expected = character.polynomial_census_reduced(&coefficients).unwrap();
    let (sum, allocations) = tracked_allocations(|| {
        let mut sum = 0;
        for _ in 0..1_000 {
            let census = character
                .polynomial_census_recurrence(&mut recurrence)
                .unwrap();
            assert_eq!(census, expected);
            sum += census.sum();
        }
        sum
    });
    assert_ne!(sum, 0);
    assert_eq!(allocations, 0);
}

#[test]
fn product_character_sum_census_allocates_nothing() {
    let character = PrimeQuadraticCharacter::new(97).unwrap();
    let left = character.reduce_coefficients(&[1, 0, 1]);
    let right = character.reduce_coefficients(&[3, -2, 4]);
    let factors = [left.as_ref(), right.as_ref()];
    let (sum, allocations) = tracked_allocations(|| {
        let mut sum = 0;
        for _ in 0..1_000 {
            sum += character
                .product_polynomial_census_range_reduced(0..97, &factors)
                .unwrap()
                .sum();
        }
        sum
    });
    assert_ne!(sum, 0);
    assert_eq!(allocations, 0);
}

#[test]
fn gf27_fixed_maximal_analysis_allocates_nothing() {
    use ergodis::defect::{analyze_fixed_maximal_set, AugmentResult, MaximalPointAugmentor};
    use ergodis::projective::ProjectivePlane;

    // The terminal workload of the defect search: one complete 54-point maximal
    // set, whose analysis runs the collapsed signed-flip scan once over all 757
    // line degrees and once per pencil.
    let plane = ProjectivePlane::ternary(27).unwrap();
    let mut state = MaximalPointAugmentor::new(&plane);
    let mut candidate = 0;
    while state.summary().selected_count() != 54 {
        if state.push(&plane, candidate) == AugmentResult::Added {
            candidate += 37;
            candidate %= plane.points().len();
        } else {
            candidate += 1;
            candidate %= plane.points().len();
        }
    }

    let (checksum, allocations) = tracked_allocations(|| {
        let mut checksum = 0_u64;
        for _ in 0..16 {
            let analysis = analyze_fixed_maximal_set(&plane, &state).unwrap();
            checksum += u64::from(analysis.baseline_defect)
                + u64::from(analysis.local_infeasible_points)
                + u64::from(analysis.local_cost_lower_bound);
        }
        checksum
    });
    assert_ne!(checksum, 0);
    assert_eq!(allocations, 0);
}
