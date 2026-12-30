//! Rust-native exact recovery kernels.
//!
//! The crate is organized around compact state representations and replayable
//! arena witnesses.  It intentionally does not mirror the Python module tree.

// `is_multiple_of` is newer than the crate's Rust 1.87 MSRV. Keep the
// equivalent remainder form until the MSRV advances.
#![allow(clippy::manual_is_multiple_of)]

pub mod admission;
pub mod alignment;
pub mod allocation_io;
pub mod allocation_surface;
pub mod applications;
mod arena;
/// Allocation-free arithmetic kernels: 2-adic autocorrelation lifting,
/// subgroup membership over `Z / 2^k`, and fixed-width `XOR` sumsets, over the
/// word-packed membership bitmap they share with `bounded_subset_sum`.
pub mod arithmetic;
pub mod automata;
pub mod balanced;
pub mod binary_kernel_search;
pub mod binary_margin_lift;
pub mod bitset;
pub mod bounded_subset_sum;
pub mod bp_osd;
pub mod character_sum;
pub mod commutant;
pub mod composition;
pub mod composition_dense;
pub mod composition_io;
pub mod composition_shape;
pub mod confinement;
pub mod contextual;
pub mod continuation;
pub mod css_distance;
pub mod cyclic_action;
pub mod defect;
mod document;
pub mod family_substitution;
pub mod fibre;
pub mod field;
mod field_dispatch;
pub mod finite_lowering;
pub mod frozen_shortest_path;
pub mod group_action;
pub mod group_aggregation;
pub mod group_histogram;
pub mod hall;
pub mod incidence;
pub mod integer_moments;
pub mod interface;
pub mod linear_code;
pub mod matrix;
pub mod observable_admission;
pub mod observational;
pub mod orbit;
pub mod orbit_compile;
pub mod ordered_resource;
pub mod packed_ternary;
pub mod parametric_certificate;
pub mod phasor_moments;
pub mod precedence_surface;
mod precedence_witness;
pub mod prime_polynomial;
pub mod projective;
pub mod provenance;
pub mod reduction_language;
pub use ergodis_residual_hitting as residual_hitting;
pub mod root_execution;
pub mod rpc;
#[cfg(feature = "rules")]
pub mod rule_io;
pub mod sat;
pub mod scheduler;
pub mod scheduler_bound;
pub mod scheduler_dense;
pub mod scheduler_dominance;
pub mod scheduler_partition;
pub mod selector;
pub mod semantic_symmetry;
pub mod semantic_theorems;
mod slice_ops;
/// Dense SMT certificates; needs the SMT solver crate that `cli` brings in.
#[cfg(feature = "cli")]
pub mod smt_dense;
pub mod span;
pub mod structured_integer_set;
pub mod subset_dense;
pub mod subset_sum_feasibility;
pub mod theorem_search;
pub mod transfer;
pub mod witness;
mod zdd;

#[cfg(feature = "control-plane")]
pub use alignment::search_alignment_attachment_controlled;
pub use alignment::{
    compile_alignment_attachment, search_alignment_attachment, search_alignment_attachment_from,
    AlignmentAttachment, AlignmentBranchFeatures, AlignmentError, AlignmentFractionalContext,
    AlignmentSearchControl, AlignmentSearchMetrics, AlignmentSearchPoint, AlignmentSearchWorkspace,
};
pub use applications::{
    azure_lrc_12_2_2_counted, azure_lrc_12_2_2_upgrade_domains, ceph_xor_repair_family,
    ceph_xor_repair_supports, ceph_xor_repair_supports_compressed, gpu_checkpoint_mds_recovery,
    gpu_checkpoint_mds_same_rack_recovery, minimum_node_span_repair, parse_ceph_xor_layers,
    schedule_repair_dag, ApplicationError, AzureLrcBatchAnswer, CephAggregatedRepairOption,
    CephAggregatedRepairProblem, CephCompressedRepairAnswer, CephCompressedRepairFamily,
    CephReliabilityPolynomial, CephRepairAnswer, CephXorLayer, GpuCheckpointBatchAnswer,
    GpuCheckpointCapacities, NodeSpanRepairAnswer, QcLdpcCode, QcSearchResult, QcTrappingSetAnswer,
    RepairDagAnswer, RepairTask,
};
pub use arithmetic::{
    autocorrelation_total_from_row_sum, lift_autocorrelation, lift_autocorrelation_slices,
    prove_binary_orbit_autocorrelation_invariant, subgroup_membership_z2k,
    synthesize_binary_orbit_autocorrelation_form, xor_sumset_256_into, xor_sumset_into,
    BinaryOrbitQuadraticForm, FixedBitmap, SubgroupError, SubgroupMembership, TwoAdicError,
    MAX_ORBIT_CLASSES, MAX_SUBGROUP_DIMENSION, MAX_SUBGROUP_GENERATORS,
};
pub use automata::{ExplicitMataDfa, ExplicitMataError};
pub use binary_kernel_search::{
    BinaryKernelSearchError, BinaryKernelSearchSummary, BinaryKernelSearchWorkspace,
    BinaryKernelTrialOptions, CompiledBinaryKernelSearch,
};
pub use binary_margin_lift::{
    binary_margin_lift_exists, construct_binary_margin_lift, decode_centered_margins,
    margin_lift_matrix_words, BinaryMarginLiftError, MarginLiftWorkspace, MarginPair,
    MAX_MARGIN_DIMENSION,
};
pub use bounded_subset_sum::{
    BoundedSubsetSumBounds, BoundedSubsetSumCertificate, BoundedSubsetSumError,
    BoundedSubsetSumPlan, BoundedSubsetSumSnapshot, BoundedSubsetSumWorkspace,
    BOUNDED_SUBSET_SUM_SNAPSHOT_VERSION, MAX_SUBSET_SUM_ITEMS, MAX_SUBSET_SUM_REACHABILITY_WORDS,
    MAX_SUBSET_SUM_TRANSITIONS, MAX_SUBSET_SUM_WIDTH,
};
pub use character_sum::{
    CharacterCensus, CharacterSumError, CyclotomicCensus, PolynomialDegeneracy,
    PrimeMultiplicativeCharacter, PrimeQuadraticCharacter, RootOfUnityCensus,
};
pub use commutant::{
    binary_commutant_workspace_upper_bound, certify_binary_extension_field,
    certify_binary_extension_field_exhaustive, compile_binary_commutant,
    compile_binary_css_logical_action, compile_binary_quotient_action,
    compile_binary_subspace_action, verify_binary_commutant, verify_binary_css_logical_action,
    verify_binary_extension_field, verify_binary_invariant_split, verify_binary_quotient_action,
    verify_binary_subspace_action, BinaryCommutant, BinaryCommutantError, BinaryExtensionField,
    BinaryExtensionFieldSearch, BinaryInvariantSplit, PackedBinaryAction, PackedBinaryLinearMap,
    PackedBinarySubspace,
};
pub use composition::{
    CompositionAnswer, CompositionError, CompositionTable, CompositionTower, CostTable,
    TowerAnswer, TowerLevel, TowerWitness,
};
pub use confinement::{
    certify_rank_one_transfer_by_generators, certify_rank_one_transfer_by_generators_field,
    confinement_by_generators, confinement_by_generators_field, confinement_by_syndrome,
    ConfinementAnswer, ConfinementError, ConfinementSector, RankOneTransferCertificate,
};
pub use contextual::{
    CanonicalContextBasis, ContextCost, ContextExecution, ContextPlan, ContextStrategy,
    ContextWork, ContextualError, FrozenRankStratifiedEnvelope, PlannedContextCost,
    RankBoundedContextCache, RankEnvelopeAnswer, RankEnvelopeStorage, RankOneProbeCache,
    RankStratifiedEnvelope,
};
pub use continuation::{
    compile_continuation_hierarchy, ContinuationHierarchy, ContinuationHierarchyError,
    ContinuationLevel,
};
pub use css_distance::{
    css_search_semantics_blake3, verify_css_anchor_transversal, verify_css_coordinate_equivalence,
    BoundedCssDistanceResult, CompiledCssDistance, CompiledExtraWideCssDistance,
    CompiledWideCssDistance, ConnectedSearchStats, CssAnchorOrbitCertificate, CssAnchorOrbitError,
    CssCoordinateEquivalenceCertificate, CssCoordinateEquivalenceError, CssDistanceArtifactError,
    CssDistanceError, CssSearchSemanticsError, CssSearchShard, CssShardFrontierCommitment,
};
#[cfg(feature = "large-css")]
pub use css_distance::{
    CompiledColossalCssDistance, CompiledHugeCssDistance, CompiledLargeCssDistance,
};
pub use cyclic_action::{CyclicOrbitLockError, CyclicOrbitLocks};
pub use fibre::{
    compile_dense_fibres, verify_dense_fibres, DenseFibreBounds, DenseFibreError, DenseFibreIndex,
    ExhaustiveFibre, FibreRepresentative,
};
pub use field::{
    BinaryElement, BinarySmallField, FieldElement, FieldError, FieldPresentation, FiniteField, Gf4,
    Prime, SmallField,
};
pub use frozen_shortest_path::{
    FrozenShortestPathError, FrozenShortestPathMetrics, FrozenShortestPathPlan,
    FrozenShortestPathResult, FrozenShortestPathWorkspace, ValidatedFrozenShortestPathObjective,
    ABSENT_SHORTEST_PATH_COST,
};
pub use group_action::{
    compile_binary_gl_rref, compile_generator_closure, compile_permutation_orbits,
    compile_permutation_orbits_with_deferred_verification, quotient_presentation_by_binary_gl_rref,
    quotient_presentation_by_orbits, verify_binary_gl_rref, verify_permutation_orbits,
    BinaryGlPresentationError, BinaryGlProbeAction, BinaryGlProbeError, BinaryGlRrefQuotient,
    BinaryRightLinearMap, ExplicitPermutationAction, ExplicitPermutationError,
    FinitePermutationAction, GeneratorClosure, GeneratorClosureWorkspace, OrbitCompileError,
    OrbitPartition, OrbitQuotientError, OrbitStorage,
};
pub use group_aggregation::{
    propose_equal_marginal_scopes, GroupAggregateOp, GroupAggregateSpec, GroupAggregationBounds,
    GroupAggregationError, GroupAggregationPlan, GroupAggregationPlanSnapshot,
    GroupAggregationProposalBounds, GroupScopeProposalBounds, GROUP_AGGREGATION_SNAPSHOT_VERSION,
    MAX_AGGREGATION_GROUPS, MAX_AGGREGATION_INPUTS, MAX_AGGREGATION_MEMBERS,
    MAX_AGGREGATION_OUTPUTS, MAX_AGGREGATION_PROPOSAL_CELLS, MAX_AGGREGATION_PROPOSAL_ROWS,
    MAX_AGGREGATION_PROPOSED_VALUES,
};
pub use group_histogram::{
    GroupHistogramBounds, GroupHistogramCertificate, GroupHistogramError, GroupHistogramPlan,
    GroupHistogramSnapshot, GroupHistogramSummary, GROUP_HISTOGRAM_SNAPSHOT_VERSION,
    MAX_GROUP_HISTOGRAM_INPUTS, MAX_GROUP_HISTOGRAM_MEMBERS, MAX_GROUP_HISTOGRAM_VALUES,
};
pub use hall::{
    resolve_hall_layout, solve_hall, solve_hall_graph, solve_hall_sparse, verify_hall_certificate,
    verify_hall_graph_result, verify_hall_result, DenseHallGraph, HallError, HallGraph, HallLayout,
    HallOutcome, HallReplayError, HallResult, HallWorkspace, SparseHallGraph, SparseHallView,
};
pub use integer_moments::{
    enumerate_integer_moments, seidel_integer_spectrum_is_type2, IntegerMomentError,
    IntegerMomentMetrics, IntegerMomentProblem, IntegerMomentWorkspace,
};
pub use interface::{
    lift_class_witnesses, present_finite_interface, present_witnessed_pareto_interface,
    FiniteInterfaceAdapter, FiniteInterfaceWitness, InterfaceCompileError, ParetoInterfaceError,
    VerifiedParetoWitnesses, WitnessedParetoPresentation,
};
pub use linear_code::{
    BinaryAffineCode, BinaryAffineCursor, BinaryLinearAlgorithm, BinaryLinearCodeError,
    BinaryLinearCodePreparation, BinaryLinearCodeWorkspace, BinaryLinearGenerator,
    BinaryLinearPreparation, BinaryLinearWeightResult, BinaryLinearWeightSummary,
    CompiledBinaryLinearCode,
};
pub use matrix::{Matrix, MatrixError};
#[doc(hidden)]
pub use orbit::ternary_orbit_syndrome_meet_in_middle_unreserved;
pub use orbit::{
    ternary_orbit_syndrome_meet_in_middle, ternary_orbit_syndrome_meet_in_middle_count_split,
    ternary_orbit_syndrome_search, ternary_orbit_syndrome_search_correlated, OrbitError,
    OrbitMeetResult, OrbitOption, OrbitSyndromeResult,
};
pub use orbit_compile::{
    compile_integer_affine_constraints, compile_ternary_affine_constraints,
    IntegerAffineCompilation, IntegerAffineProblem, IntegerLatticeObstruction,
    TernaryAffineCompilation, TernaryAffineObstruction, TernaryAffineProblem,
};
pub use ordered_resource::{
    evaluate_frozen_pareto_dag, validate_finite_ordered_monoid, CappedAdditiveMonoid,
    FiniteOrderedMonoid, FrozenParetoError, FrozenParetoEvaluationMetrics, FrozenParetoPlan,
    FrozenParetoQueryPlan, OrderedMonoidCertificate, OrderedResourceError, ParetoFront,
    ParetoObservationTable, ParetoResponseDictionary, ParetoWitness, ParetoWitnessError,
    ParetoWorkspace, ValidatedParetoObjective, ValidatedTransitionParetoObjective,
    WitnessedParetoFront, WitnessedParetoWorkspace,
};
pub use parametric_certificate::{
    verify_parametric_certificate, verify_payload, ParametricCertificate,
    ParametricCertificateError, ParametricCompositionDag, ParametricCompositionNode,
    ParametricCover, ParametricFamily, ParametricVerificationLimits, PayloadDigest,
    PayloadDigestAlgorithm, PolynomialOp, PolynomialProgram, VerifiedParametricCertificate,
};
pub use prime_polynomial::{
    reduce_prime_polynomial_function, PrimePolynomialError, PrimePolynomialRecurrence,
};
pub use residual_hitting::{
    verify_residual_hitting_refutation, ResidualHittingError, ResidualHittingWorkspace,
};
pub use scheduler::{
    maximum_parallel_repairs, CapacityCut, CountBoundReplay, ParallelRepairResult,
    PositiveGradingCertificate, RepairSupportChoice, ScheduleLimits, SchedulerError, StoppedPlan,
    WeightedParallelRepairResult, WeightedRepairProblem, WeightedRepairWorkspace,
    WeightedSchedulerBackend,
};
pub use scheduler_bound::{
    solve_certified, solve_certified_with_workspace, verify_certificate, BoundChoice, BoundError,
    BoundWorkspace, CertifiedSchedule, LagrangianDual, DUAL_DENOMINATOR,
};
pub use scheduler_dominance::{
    dominance_witness_bytes, replay_dominance_witnesses, DominanceCounters, DominanceLayout,
    DominanceMode, DominanceReplayError, DominanceWitness,
};
pub use selector::{
    CompiledSelector, CompiledSelectorWorkspace, DenseSelector, DenseSelectorWorkspace,
    SelectorAnswer, SelectorBackend, SelectorError, SelectorRunError, SelectorStep,
    SelectorStrategy, SparseSelector, SparseSelectorWorkspace,
};
pub use semantic_symmetry::{
    compile_nonempty_support_orbit_cover, compile_verified_explicit_binary_support,
    verify_explicit_binary_support_invariance, verify_nonempty_support_orbit_cover,
    AnchoredBackendResult, AnchoredBackendResultError, AnchoredBinarySupportOptimum,
    AnchoredModelWriteError, AnchoredSupportSubproblem, BinarySupportCandidate,
    ExplicitBinarySupportError, ExplicitBinarySupportProblem, ExplicitSupportSymmetryError,
    NonemptySupportOrbitCover, SemanticModelFingerprint, VerifiedExplicitBinarySupportProblem,
};
/// The proof-safety contract separating discovery from proof.
///
/// `ClaimStatus` records how much authority a fragment carries, `CompositionGate`
/// decides what a composition may claim, and `ClaimLedger` binds every emitted
/// claim to a status and a [`provenance`] sidecar node that a third party can
/// recheck in one forward scan.  The no-authority boundary runs in both
/// directions: a composition is clamped to its weakest premise, so composing
/// never manufactures a proof, and `ClaimLedger::verify` recomputes every status
/// from the sidecar alone, so a forged or mismatched sidecar fails closed
/// instead of silently conferring authority.  Raising anything above
/// `ClaimStatus::Candidate` requires an `IndependentCheck`, which only a checker
/// outside this contract can produce.
pub use semantic_theorems::{
    ClaimError, ClaimHandle, ClaimLedger, ClaimRecord, ClaimStatus, CompositionGate,
    CompositionKind, IndependentCheck, CLAIM_KIND_COMPOSITION, CLAIM_KIND_LEAF,
};
pub use span::{
    CanonicalTargetImage, GeneratedSpanTable, SpanAnswer, SpanBuildLimits, SpanError, SpanResource,
    DEFAULT_SPAN_BUILD_LIMITS,
};
pub use theorem_search::{
    assemble_sound_decision_list, drive_ranked_evolution_streaming, evolve_implications,
    evolve_implications_streaming, evolve_ranked_streaming, probe_structural_separability,
    select_quality_diversity_parents, CandidateTrial, CensusReduction, CensusReductionError,
    DecisionListConfig, DecisionListError, DecisionListRule, DiagnosticTheoremArchiveBinding,
    DiagnosticTheoremArchiveSnapshot, DiagnosticTheoremPointSnapshot, EvolutionConfig,
    EvolutionError, EvolutionResult, EvolutionRunError, EvolutionSelectionPhase, EvolutionSummary,
    FailureCore, FailureCoreAdmission, FailureCoreBank, FailureCoreKind, ImplicationScore,
    QualityDiversityError, QualityDiversitySchedule, RankedCandidateTrial, RankedEvolutionDriver,
    RankedEvolutionRunError, RankedEvolutionSummary, ReplayRowCount, SeparabilityBounds,
    SeparabilityError, SeparabilityReport, SeparatingReplayCore, SeparatingReplayCoreError,
    SeparatingReplayCoreSnapshot, SoundDecisionList, SoundTheoremArchive, SoundTheoremPoint,
    TheoremArchiveAdmission, TheoremArchiveError, DIAGNOSTIC_THEOREM_ARCHIVE_SNAPSHOT_VERSION,
    MAX_DIAGNOSTIC_THEOREM_ARCHIVE_POINTS, SEPARATING_REPLAY_CORE_SNAPSHOT_VERSION,
};
pub use transfer::{
    compile_binary_inner_dual, compile_binary_rank_one, compile_binary_target_subspace,
    BinaryRankOneProfile, BinaryTargetProfile, CoefficientWitness, MatrixCoefficientWitness,
    TransferError,
};

pub mod datalog_dense;
pub mod family_dense;

mod dense_fields;
pub mod scheduler_dominance_dense;
pub mod selection_dense;
