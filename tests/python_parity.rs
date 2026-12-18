use ergodis::allocation_io::select;
use ergodis::balanced::{
    BalancedCarrierCoefficients, BalancedTerminalRejection, BalancedTransversalCatalog,
    HighFiberSpec,
};
use ergodis::selection_dense::from_bytes;
use ergodis::{
    certify_rank_one_transfer_by_generators, compile_binary_rank_one,
    compile_binary_target_subspace, compile_integer_affine_constraints,
    compile_ternary_affine_constraints, confinement_by_generators, confinement_by_generators_field,
    confinement_by_syndrome, maximum_parallel_repairs, ternary_orbit_syndrome_search,
    CompositionTable, ConfinementSector, ContextExecution, ContextStrategy, CostTable,
    GeneratedSpanTable, Gf4, IntegerAffineCompilation, Matrix, OrbitOption, Prime,
    RankBoundedContextCache, RankOneProbeCache, TernaryAffineCompilation, WeightedRepairProblem,
};
use ergodis_contract::capacity_selection::NO_OPTION;
use ergodis_verify::capacity_selection::check as check_selection;
use serde::Deserialize;
use serde_json::json;

use crate::selection_support::Case as SelectionCase;

#[derive(Deserialize)]
struct Fixture {
    schema: String,
    capacity_selections: Vec<CapacitySelectionCase>,
    balanced_terminal_cases: Vec<BalancedTerminalCase>,
    cases: Vec<Case>,
    compositions: Vec<CompositionCase>,
    confinements: Vec<ConfinementCase>,
    contextual_state: ContextualStateCase,
    gf4_transfers: Vec<Gf4TransferCase>,
    gf4_target_subspaces: Vec<Gf4TargetSubspaceCase>,
    target_towers: Vec<TargetTowerCase>,
    orbits: Vec<OrbitCase>,
    weighted_schedulers: Vec<WeightedSchedulerCase>,
    unit_schedulers: Vec<UnitSchedulerCase>,
}

#[derive(Deserialize)]
struct CapacitySelectionCase {
    priority: u32,
    offsets: Vec<u32>,
    loads: Vec<u32>,
    scores: Vec<i64>,
    maximum: u32,
    expected: Vec<CapacitySelectionExpected>,
}

/// The reference answer at one budget; `None` in the witness is no option.
#[derive(Deserialize)]
struct CapacitySelectionExpected {
    score: Vec<i64>,
    load: u64,
    witness: Vec<Option<u32>>,
}

#[derive(Deserialize)]
struct ContextualStateCase {
    basis: Vec<u8>,
    basis_rows: usize,
    block_count: usize,
    rank_one_cost: u32,
    certificates: Vec<CertificateFixture>,
    projective: ProjectiveFixture,
    rank_bounded: RankBoundedFixture,
}

#[derive(Deserialize)]
struct CertificateFixture {
    radius: u32,
    transfers: bool,
    sector: Option<String>,
    cost: Option<u32>,
}

#[derive(Deserialize)]
struct ProjectiveFixture {
    first_cost: u32,
    first_lines: u64,
    first_scalar_probes: u64,
    second_cost: u32,
    second_hits: u64,
    auto_executions: Vec<String>,
    estimated_cache_bytes: u64,
}

#[derive(Deserialize)]
struct RankBoundedFixture {
    direct_cost: u32,
    first_cost: u32,
    first_subspaces: u64,
    first_candidates: u64,
    second_cost: u32,
    second_hits: u64,
    auto_executions: Vec<String>,
    estimated_cache_bytes: u64,
}

#[derive(Deserialize)]
struct TargetTowerCase {
    ordinary: Vec<u32>,
    target: Vec<u32>,
    ordinary_level_one: Vec<(u32, Vec<u8>)>,
    target_level_one: Vec<(u32, Vec<u8>)>,
    ordinary_level_two: Vec<(u32, Vec<u8>)>,
    target_level_two: Vec<(u32, Vec<u8>)>,
}

#[derive(Deserialize)]
struct Gf4TargetSubspaceCase {
    columns: Vec<u8>,
    targets: Vec<usize>,
    normalization: MatrixFixture,
    functional_basis: Vec<u8>,
    ordinary: Vec<MatrixCostFixture>,
    target_normalized: Vec<MatrixCostFixture>,
    target_union_cost: u32,
    inner_dual_distance: u32,
    zero_cost: u32,
    nonzero_cost: u32,
    gamma: u32,
    winning_labels: Vec<Vec<u8>>,
}

#[derive(Deserialize, PartialEq, Eq, Debug)]
struct MatrixCostFixture {
    label: Vec<u8>,
    cost: u32,
    coefficients: Vec<u8>,
}

#[derive(Deserialize)]
struct Gf4TransferCase {
    target_coordinate: usize,
    functional_basis: Vec<u8>,
    profiles: Vec<Gf4TransferProfile>,
}

#[derive(Deserialize)]
struct Gf4TransferProfile {
    columns: Vec<u8>,
    ordinary: Vec<Option<(u32, Vec<u8>)>>,
    target_normalized: Vec<Option<(u32, Vec<u8>)>>,
    inner_dual: (u32, Vec<u8>),
    k_p: MatrixFixture,
    d_p: MatrixFixture,
    zero_cost: u32,
    nonzero_cost: u32,
    gamma: u32,
    outer_coefficient: u8,
    block_labels: Vec<u8>,
}

#[derive(Deserialize)]
struct MatrixFixture {
    rows: usize,
    cols: usize,
    data: Vec<u8>,
}

#[derive(Deserialize)]
struct BalancedTerminalCase {
    trace: Vec<u8>,
    product: Vec<u8>,
    rows: Vec<u8>,
    columns: Vec<u8>,
    ratios: Vec<u8>,
    kappa: u8,
    high_values: Vec<u8>,
    cubic_values: Vec<u8>,
    expected_rejection: String,
}

#[derive(Deserialize)]
struct Case {
    p: u8,
    rows: usize,
    columns: usize,
    demand: usize,
    generator: Vec<u8>,
    targets: Vec<Target>,
}

#[derive(Deserialize)]
struct Target {
    data: Vec<u8>,
    cost: Option<u16>,
    support: Option<Vec<u32>>,
}

#[derive(Deserialize)]
struct CompositionCase {
    p: u8,
    inner_rows: usize,
    demand: usize,
    inner: Vec<CostFixture>,
    block_rows: usize,
    blocks: Vec<Vec<u8>>,
    outputs: Vec<CompositionOutput>,
}

#[derive(Deserialize)]
struct CostFixture {
    data: Vec<u8>,
    cost: u32,
}

#[derive(Deserialize)]
struct CompositionOutput {
    data: Vec<u8>,
    cost: u32,
    local_labels: Vec<Vec<u8>>,
}

#[derive(Deserialize)]
struct ConfinementCase {
    p: u8,
    label_rows: usize,
    demand: usize,
    block_count: usize,
    target_block: usize,
    inner_dual_distance: u32,
    inner: Vec<CostFixture>,
    target: Vec<CostFixture>,
    functional_rows: usize,
    functional_basis: Vec<u8>,
    syndrome_rows: usize,
    constraint_blocks: Vec<Vec<u8>>,
    expected: ConfinementExpected,
}

#[derive(Deserialize)]
struct ConfinementExpected {
    cost: u32,
    sector: String,
    functional_coefficients: Option<Vec<u8>>,
    generator_labels: Vec<Vec<u8>>,
    syndrome_labels: Vec<Vec<u8>>,
}

#[derive(Deserialize)]
struct OrbitCase {
    families: Vec<Vec<OrbitOptionFixture>>,
    target_residue: Vec<u8>,
    target_totals: Vec<i32>,
    expected: OrbitExpected,
}

#[derive(Deserialize)]
struct OrbitOptionFixture {
    label: u32,
    residue: Vec<u8>,
    totals: Vec<i32>,
}

#[derive(Deserialize)]
struct OrbitExpected {
    choices: Option<Vec<u32>>,
    states_examined: u64,
    bound_prunes: u64,
    residue_prunes: u64,
    memo_prunes: u64,
}

#[derive(Deserialize)]
struct WeightedSchedulerCase {
    capacities: Vec<u32>,
    families: Vec<Vec<Vec<u32>>>,
    expected: WeightedSchedulerExpected,
}

#[derive(Deserialize)]
struct WeightedSchedulerExpected {
    assignment: Vec<(u32, Vec<u32>)>,
    unmatched_demands: Vec<u32>,
    total_loads: Vec<u64>,
    transitions_examined: u64,
    peak_pareto_states: u32,
}

#[derive(Deserialize)]
struct UnitSchedulerCase {
    capacities: Vec<u32>,
    families: Vec<Vec<Vec<u32>>>,
    expected: UnitSchedulerExpected,
}

#[derive(Deserialize)]
struct UnitSchedulerExpected {
    assignment: Vec<(u32, Vec<u32>)>,
    unmatched_demands: Vec<u32>,
    states_examined: u64,
    capacity_cut: CapacityCutExpected,
}

#[derive(Deserialize)]
struct CapacityCutExpected {
    resources: Vec<u32>,
    forced_demands: Vec<u32>,
    capacity: u64,
    repair_upper_bound: u32,
}

fn check<const P: u8>(case: &Case) {
    let generator = Matrix::new::<P>(case.rows, case.columns, case.generator.clone()).unwrap();
    let table = GeneratedSpanTable::build::<P>(&generator).unwrap();
    for target in &case.targets {
        let matrix = Matrix::new::<P>(case.rows, case.demand, target.data.clone()).unwrap();
        let answer = table.query::<P>(&matrix).unwrap();
        assert_eq!(answer.as_ref().map(|value| value.cost), target.cost);
        if let (Some(answer), Some(expected)) = (answer, &target.support) {
            assert_eq!(&*answer.support, expected);
        }
    }
}

fn check_composition<const P: u8>(case: &CompositionCase) {
    let inner = CostTable::from_entries::<P>(
        case.inner_rows,
        case.demand,
        case.inner.iter().map(|entry| {
            (
                Matrix::new::<P>(case.inner_rows, case.demand, entry.data.clone()).unwrap(),
                entry.cost,
            )
        }),
    )
    .unwrap();
    let blocks: Vec<_> = case
        .blocks
        .iter()
        .map(|data| Matrix::new::<P>(case.block_rows, case.inner_rows, data.clone()).unwrap())
        .collect();
    let table = CompositionTable::compose::<P>(&blocks, &inner).unwrap();
    assert_eq!(table.len(), case.outputs.len());
    for expected in &case.outputs {
        let label = Matrix::new::<P>(case.block_rows, case.demand, expected.data.clone()).unwrap();
        let answer = table.answer::<P>(&label).unwrap().unwrap();
        assert_eq!(answer.cost, expected.cost);
        assert_eq!(answer.local_labels.len(), expected.local_labels.len());
        for (actual, expected) in answer.local_labels.iter().zip(&expected.local_labels) {
            assert_eq!(actual.as_slice(), expected);
        }
    }
}

fn table<const P: u8>(rows: usize, cols: usize, entries: &[CostFixture]) -> CostTable {
    CostTable::from_entries::<P>(
        rows,
        cols,
        entries.iter().map(|entry| {
            (
                Matrix::new::<P>(rows, cols, entry.data.clone()).unwrap(),
                entry.cost,
            )
        }),
    )
    .unwrap()
}

fn check_confinement<const P: u8>(case: &ConfinementCase) {
    let inner = table::<P>(case.label_rows, case.demand, &case.inner);
    let target = table::<P>(case.label_rows, case.demand, &case.target);
    let basis = Matrix::new::<P>(
        case.functional_rows,
        case.block_count * case.label_rows,
        case.functional_basis.clone(),
    )
    .unwrap();
    let constraints: Vec<_> = case
        .constraint_blocks
        .iter()
        .map(|data| Matrix::new::<P>(case.syndrome_rows, case.label_rows, data.clone()).unwrap())
        .collect();
    let generated = confinement_by_generators::<P>(
        &basis,
        case.block_count,
        &inner,
        &target,
        case.target_block,
        case.inner_dual_distance,
    )
    .unwrap();
    let syndrome = confinement_by_syndrome::<P>(
        &constraints,
        &inner,
        &target,
        case.target_block,
        case.inner_dual_distance,
    )
    .unwrap();
    let expected_sector = match case.expected.sector.as_str() {
        "zero" => ConfinementSector::Zero,
        "nonzero" => ConfinementSector::Nonzero,
        other => panic!("unknown sector {other}"),
    };
    assert_eq!(generated.cost, case.expected.cost);
    assert_eq!(syndrome.cost, case.expected.cost);
    assert_eq!(generated.sector, expected_sector);
    assert_eq!(syndrome.sector, expected_sector);
    assert_eq!(
        generated
            .functional_coefficients
            .as_ref()
            .map(|matrix| matrix.as_slice()),
        case.expected.functional_coefficients.as_deref(),
    );
    for (actual, expected) in generated
        .block_labels
        .iter()
        .zip(&case.expected.generator_labels)
    {
        assert_eq!(actual.as_slice(), expected);
    }
    for (actual, expected) in syndrome
        .block_labels
        .iter()
        .zip(&case.expected.syndrome_labels)
    {
        assert_eq!(actual.as_slice(), expected);
    }
}

fn check_orbit(case: &OrbitCase) {
    let families: Vec<_> = case
        .families
        .iter()
        .map(|family| {
            family
                .iter()
                .map(|option| OrbitOption {
                    label: option.label,
                    residue: option.residue.clone().into_boxed_slice(),
                    totals: option.totals.clone().into_boxed_slice(),
                })
                .collect()
        })
        .collect();
    let answer =
        ternary_orbit_syndrome_search(&families, &case.target_residue, &case.target_totals)
            .unwrap();
    assert_eq!(answer.choices.as_deref(), case.expected.choices.as_deref());
    assert_eq!(answer.states_examined, case.expected.states_examined);
    assert_eq!(answer.bound_prunes, case.expected.bound_prunes);
    assert_eq!(answer.residue_prunes, case.expected.residue_prunes);
    assert_eq!(answer.memo_prunes, case.expected.memo_prunes);

    match compile_ternary_affine_constraints(&families, &case.target_residue, &case.target_totals)
        .unwrap()
    {
        TernaryAffineCompilation::Feasible(compiled) => {
            let compressed = ternary_orbit_syndrome_search(
                &compiled.option_families,
                &compiled.target_residue,
                &compiled.target_totals,
            )
            .unwrap();
            assert_eq!(
                compressed.choices.as_deref(),
                case.expected.choices.as_deref()
            );
        }
        TernaryAffineCompilation::Infeasible(_) => assert!(case.expected.choices.is_none()),
    }
    match compile_integer_affine_constraints(&families, &case.target_residue, &case.target_totals)
        .unwrap()
    {
        IntegerAffineCompilation::Feasible(compiled) => {
            let compressed = ternary_orbit_syndrome_search(
                &compiled.option_families,
                &compiled.target_residue,
                &compiled.target_totals,
            )
            .unwrap();
            assert_eq!(
                compressed.choices.as_deref(),
                case.expected.choices.as_deref()
            );
        }
        IntegerAffineCompilation::Infeasible(_) => assert!(case.expected.choices.is_none()),
    }
}

fn check_weighted_scheduler(case: &WeightedSchedulerCase) {
    let answer = WeightedRepairProblem::from_families(&case.capacities, &case.families)
        .unwrap()
        .solve()
        .unwrap();
    let assignment: Vec<_> = answer
        .assignment
        .iter()
        .map(|choice| (choice.demand, choice.loads.to_vec()))
        .collect();
    assert_eq!(assignment, case.expected.assignment);
    assert_eq!(&*answer.unmatched_demands, &case.expected.unmatched_demands);
    assert_eq!(&*answer.total_loads, &case.expected.total_loads);
    assert_eq!(
        answer.transitions_examined,
        case.expected.transitions_examined
    );
    assert_eq!(answer.peak_pareto_states, case.expected.peak_pareto_states);
}

fn check_unit_scheduler(case: &UnitSchedulerCase) {
    let answer = maximum_parallel_repairs(&case.families, &case.capacities).unwrap();
    let assignment: Vec<_> = answer
        .assignment
        .iter()
        .map(|choice| (choice.demand, choice.support.to_vec()))
        .collect();
    assert_eq!(assignment, case.expected.assignment);
    assert_eq!(&*answer.unmatched_demands, &case.expected.unmatched_demands);
    assert_eq!(answer.states_examined, case.expected.states_examined);
    assert_eq!(
        &*answer.capacity_cut.resources,
        &case.expected.capacity_cut.resources
    );
    assert_eq!(
        &*answer.capacity_cut.forced_demands,
        &case.expected.capacity_cut.forced_demands
    );
    assert_eq!(
        answer.capacity_cut.capacity,
        case.expected.capacity_cut.capacity
    );
    assert_eq!(
        answer.capacity_cut.repair_upper_bound,
        case.expected.capacity_cut.repair_upper_bound
    );
}

fn check_gf4_transfer(case: &Gf4TransferCase) {
    let functional_basis = Matrix::new_field::<Gf4>(1, 2, case.functional_basis.clone()).unwrap();
    for expected in &case.profiles {
        let profile = compile_binary_rank_one::<Gf4>(
            &expected.columns,
            case.target_coordinate,
            1 << expected.columns.len(),
        )
        .unwrap();
        let ordinary = profile
            .ordinary()
            .iter()
            .map(|entry| {
                entry
                    .as_ref()
                    .map(|witness| (witness.cost, witness.coefficients.to_vec()))
            })
            .collect::<Vec<_>>();
        let normalized = profile
            .target_normalized()
            .iter()
            .map(|entry| {
                entry
                    .as_ref()
                    .map(|witness| (witness.cost, witness.coefficients.to_vec()))
            })
            .collect::<Vec<_>>();
        assert_eq!(ordinary, expected.ordinary);
        assert_eq!(normalized, expected.target_normalized);
        let dual = profile.inner_dual().unwrap();
        assert_eq!((dual.cost, dual.coefficients.to_vec()), expected.inner_dual);
        assert_eq!(profile.k_p().rows(), expected.k_p.rows);
        assert_eq!(profile.k_p().cols(), expected.k_p.cols);
        assert_eq!(profile.k_p().as_slice(), expected.k_p.data);
        assert_eq!(profile.d_p().rows(), expected.d_p.rows);
        assert_eq!(profile.d_p().cols(), expected.d_p.cols);
        assert_eq!(profile.d_p().as_slice(), expected.d_p.data);
        let (ordinary_table, target_table) = profile.cost_tables::<Gf4>().unwrap();
        let answer = confinement_by_generators_field::<Gf4>(
            &functional_basis,
            2,
            &ordinary_table,
            &target_table,
            0,
            dual.cost,
        )
        .unwrap();
        assert_eq!(answer.zero_cost, expected.zero_cost);
        assert_eq!(answer.nonzero_cost, Some(expected.nonzero_cost));
        assert_eq!(answer.cost, expected.gamma);
        assert_eq!(
            answer.functional_coefficients.unwrap().as_slice(),
            &[expected.outer_coefficient]
        );
        assert_eq!(
            answer
                .block_labels
                .iter()
                .map(|label| label.as_slice()[0])
                .collect::<Vec<_>>(),
            expected.block_labels
        );
    }
}

fn check_gf4_target_subspace(case: &Gf4TargetSubspaceCase) {
    let normalization = Matrix::new::<2>(
        case.normalization.rows,
        case.normalization.cols,
        case.normalization.data.clone(),
    )
    .unwrap();
    let profile = compile_binary_target_subspace::<Gf4>(
        &case.columns,
        &case.targets,
        &normalization,
        1 << (case.columns.len() * normalization.cols()),
        1 << ((case.columns.len() - case.targets.len()) * normalization.cols()),
    )
    .unwrap();
    let ordinary = profile
        .ordinary()
        .iter()
        .map(|entry| MatrixCostFixture {
            label: entry.label.as_slice().to_vec(),
            cost: entry.cost,
            coefficients: entry.coefficients.as_slice().to_vec(),
        })
        .collect::<Vec<_>>();
    let target = profile
        .target_normalized()
        .iter()
        .map(|entry| MatrixCostFixture {
            label: entry.label.as_slice().to_vec(),
            cost: entry.cost,
            coefficients: entry.coefficients.as_slice().to_vec(),
        })
        .collect::<Vec<_>>();
    assert_eq!(ordinary, case.ordinary);
    assert_eq!(target, case.target_normalized);
    assert_eq!(profile.target_union_cost(), case.target_union_cost);
    assert_eq!(profile.inner_dual().unwrap().cost, case.inner_dual_distance);
    let functional_basis = Matrix::new_field::<Gf4>(1, 2, case.functional_basis.clone()).unwrap();
    let (ordinary_table, target_table) = profile.cost_tables::<Gf4>().unwrap();
    let answer = confinement_by_generators_field::<Gf4>(
        &functional_basis,
        2,
        &ordinary_table,
        &target_table,
        0,
        case.inner_dual_distance,
    )
    .unwrap();
    assert_eq!(answer.zero_cost, case.zero_cost);
    assert_eq!(answer.nonzero_cost, Some(case.nonzero_cost));
    assert_eq!(answer.cost, case.gamma);
    assert_eq!(
        answer
            .block_labels
            .iter()
            .map(|label| label.as_slice().to_vec())
            .collect::<Vec<_>>(),
        case.winning_labels
    );
}

fn check_target_tower(case: &TargetTowerCase) {
    let table = |costs: &[u32]| {
        CostTable::from_entries::<2>(
            1,
            1,
            costs
                .iter()
                .enumerate()
                .map(|(label, &cost)| (Matrix::new::<2>(1, 1, vec![label as u8]).unwrap(), cost)),
        )
        .unwrap()
    };
    let blocks = [
        Matrix::new::<2>(1, 1, vec![1]).unwrap(),
        Matrix::new::<2>(1, 1, vec![1]).unwrap(),
    ];
    let ordinary = table(&case.ordinary);
    let target = table(&case.target);
    let ordinary_one = CompositionTable::compose::<2>(&blocks, &ordinary).unwrap();
    let target_one =
        CompositionTable::compose_with_target::<2>(&blocks, &ordinary, &target, 0).unwrap();
    for label in 0..2 {
        let matrix = Matrix::new::<2>(1, 1, vec![label]).unwrap();
        let ordinary_answer = ordinary_one.answer::<2>(&matrix).unwrap().unwrap();
        let target_answer = target_one.answer::<2>(&matrix).unwrap().unwrap();
        assert_eq!(
            (
                ordinary_answer.cost,
                ordinary_answer
                    .local_labels
                    .iter()
                    .map(|label| label.as_slice()[0])
                    .collect::<Vec<_>>()
            ),
            case.ordinary_level_one[label as usize]
        );
        assert_eq!(
            (
                target_answer.cost,
                target_answer
                    .local_labels
                    .iter()
                    .map(|label| label.as_slice()[0])
                    .collect::<Vec<_>>()
            ),
            case.target_level_one[label as usize]
        );
    }
    let ordinary_table = ordinary_one.cost_table::<2>().unwrap();
    let target_table = target_one.cost_table::<2>().unwrap();
    let ordinary_two = CompositionTable::compose::<2>(&blocks, &ordinary_table).unwrap();
    let target_two =
        CompositionTable::compose_with_target::<2>(&blocks, &ordinary_table, &target_table, 0)
            .unwrap();
    for label in 0..2 {
        let matrix = Matrix::new::<2>(1, 1, vec![label]).unwrap();
        let ordinary_answer = ordinary_two.answer::<2>(&matrix).unwrap().unwrap();
        let target_answer = target_two.answer::<2>(&matrix).unwrap().unwrap();
        assert_eq!(
            (
                ordinary_answer.cost,
                ordinary_answer
                    .local_labels
                    .iter()
                    .map(|label| label.as_slice()[0])
                    .collect::<Vec<_>>()
            ),
            case.ordinary_level_two[label as usize]
        );
        assert_eq!(
            (
                target_answer.cost,
                target_answer
                    .local_labels
                    .iter()
                    .map(|label| label.as_slice()[0])
                    .collect::<Vec<_>>()
            ),
            case.target_level_two[label as usize]
        );
    }
}

fn check_balanced_terminal(case: &BalancedTerminalCase) {
    let catalog = BalancedTransversalCatalog::q27();
    let mapping = catalog.mappings(0).unwrap()[0];
    assert_eq!(case.kappa, mapping.kappa);
    assert_eq!(case.rows, mapping.rows);
    assert_eq!(case.columns, mapping.columns);
    assert_eq!(case.ratios, mapping.ratios);
    let high_values: [u8; 9] = case.high_values.clone().try_into().unwrap();
    let cubic_mask = high_values
        .iter()
        .enumerate()
        .fold(0u16, |mask, (slot, value)| {
            mask | (u16::from(case.cubic_values.contains(value)) << slot)
        });
    let spec = HighFiberSpec::new(high_values, cubic_mask).unwrap();
    let carrier = BalancedCarrierCoefficients::new(
        case.trace.clone().try_into().unwrap(),
        case.product.clone().try_into().unwrap(),
    )
    .unwrap();
    let rejection = catalog
        .check_balanced_terminal(0, 0, &spec, carrier)
        .unwrap_err();
    let name = match rejection {
        BalancedTerminalRejection::TaskIndex => "TaskIndex",
        BalancedTerminalRejection::CarrierDoesNotSplit => "CarrierDoesNotSplit",
        BalancedTerminalRejection::HighFiberProfile => "HighFiberProfile",
        BalancedTerminalRejection::MappingCellPresent => "MappingCellPresent",
        BalancedTerminalRejection::UnshiftedNorm => "UnshiftedNorm",
        BalancedTerminalRejection::ReciprocalNorm => "ReciprocalNorm",
        BalancedTerminalRejection::FourthWitt => "FourthWitt",
        BalancedTerminalRejection::TerminalRankBound => "TerminalRankBound",
        BalancedTerminalRejection::MobiusDiscriminantEmpty => "MobiusDiscriminantEmpty",
    };
    assert_eq!(name, case.expected_rejection);
}

fn check_contextual_state(case: &ContextualStateCase) {
    let basis = Matrix::new::<2>(case.basis_rows, case.block_count, case.basis.clone()).unwrap();
    let scalar = CostTable::from_entries::<2>(
        1,
        1,
        [
            (Matrix::new::<2>(1, 1, vec![0]).unwrap(), 0),
            (Matrix::new::<2>(1, 1, vec![1]).unwrap(), 1),
        ],
    )
    .unwrap();
    let scalar_target = CostTable::from_entries::<2>(
        1,
        1,
        [
            (Matrix::new::<2>(1, 1, vec![0]).unwrap(), 1),
            (Matrix::new::<2>(1, 1, vec![1]).unwrap(), 0),
        ],
    )
    .unwrap();
    let direct =
        confinement_by_generators::<2>(&basis, case.block_count, &scalar, &scalar_target, 0, 3)
            .unwrap();
    assert_eq!(direct.cost, case.rank_one_cost);
    for expected in &case.certificates {
        let answer = certify_rank_one_transfer_by_generators::<2>(
            &basis,
            case.block_count,
            &scalar,
            &scalar_target,
            0,
            3,
            expected.radius,
        )
        .unwrap();
        assert_eq!(answer.transfers_completely, expected.transfers);
        assert_eq!(answer.obstruction_cost, expected.cost);
        let sector = answer.obstruction_sector.map(|value| match value {
            ConfinementSector::Zero => "zero",
            ConfinementSector::Nonzero => "nonzero",
        });
        assert_eq!(sector, expected.sector.as_deref());
    }

    let mut probes =
        RankOneProbeCache::<Prime<2>>::new(&scalar, &scalar_target, case.block_count, 0, 3)
            .unwrap();
    let first = probes.context_cost_cached(&basis).unwrap();
    let second = probes.context_cost_cached(&basis).unwrap();
    assert_eq!(first.cost, case.projective.first_cost);
    assert_eq!(first.work.distinct_subspaces, case.projective.first_lines);
    assert_eq!(
        first.work.scalar_probes,
        case.projective.first_scalar_probes
    );
    assert_eq!(second.cost, case.projective.second_cost);
    assert_eq!(second.work.cache_hits, case.projective.second_hits);
    let strategies = [
        ContextStrategy::Auto {
            expected_queries: 1,
            memory_budget_bytes: usize::MAX,
        },
        ContextStrategy::Auto {
            expected_queries: 1,
            memory_budget_bytes: 0,
        },
        ContextStrategy::Auto {
            expected_queries: 1,
            memory_budget_bytes: usize::MAX,
        },
    ];
    for (strategy, expected) in strategies.into_iter().zip(&case.projective.auto_executions) {
        let mut planned =
            RankOneProbeCache::<Prime<2>>::new(&scalar, &scalar_target, case.block_count, 0, 3)
                .unwrap();
        let execution = planned.context_cost_planned(&basis, strategy).unwrap().plan;
        assert_eq!(execution_name(execution.execution), expected);
        assert_eq!(
            execution.estimated_cache_bytes,
            case.projective.estimated_cache_bytes
        );
    }

    let rank_two = CostTable::from_entries::<2>(
        1,
        2,
        (0u8..4).map(|bits| {
            let data = vec![bits & 1, (bits >> 1) & 1];
            let cost = data.iter().filter(|&&entry| entry != 0).count() as u32;
            (Matrix::new::<2>(1, 2, data).unwrap(), cost)
        }),
    )
    .unwrap();
    let direct_rank_two =
        confinement_by_generators::<2>(&basis, case.block_count, &rank_two, &rank_two, 0, 2)
            .unwrap();
    assert_eq!(direct_rank_two.cost, case.rank_bounded.direct_cost);
    let mut contexts =
        RankBoundedContextCache::<Prime<2>>::new(&rank_two, &rank_two, case.block_count, 0, 2)
            .unwrap();
    let first = contexts.context_cost_cached(&basis).unwrap();
    let second = contexts.context_cost_cached(&basis).unwrap();
    assert_eq!(first.cost, case.rank_bounded.first_cost);
    assert_eq!(
        first.work.distinct_subspaces,
        case.rank_bounded.first_subspaces
    );
    assert_eq!(
        first.work.generator_candidates,
        case.rank_bounded.first_candidates
    );
    assert_eq!(second.cost, case.rank_bounded.second_cost);
    assert_eq!(second.work.cache_hits, case.rank_bounded.second_hits);
    let strategies = [
        ContextStrategy::Auto {
            expected_queries: 1,
            memory_budget_bytes: usize::MAX,
        },
        ContextStrategy::Auto {
            expected_queries: 2,
            memory_budget_bytes: 0,
        },
        ContextStrategy::Auto {
            expected_queries: 2,
            memory_budget_bytes: usize::MAX,
        },
    ];
    for (strategy, expected) in strategies
        .into_iter()
        .zip(&case.rank_bounded.auto_executions)
    {
        let mut planned =
            RankBoundedContextCache::<Prime<2>>::new(&rank_two, &rank_two, case.block_count, 0, 2)
                .unwrap();
        let execution = planned.context_cost_planned(&basis, strategy).unwrap().plan;
        assert_eq!(execution_name(execution.execution), expected);
        assert_eq!(
            execution.estimated_cache_bytes,
            case.rank_bounded.estimated_cache_bytes
        );
    }
}

/// Compares the surface's answer and its checked certificate with the
/// reference at every budget up to the case's maximum.
fn check_capacity_selection(case: &CapacitySelectionCase) {
    let selection = SelectionCase {
        priority: case.priority,
        offsets: case.offsets.clone(),
        loads: case.loads.clone(),
        scores: case.scores.clone(),
    };
    let (instance, surface) = (selection.instance(), selection.surface(case.maximum));
    let (k, n) = (case.priority as usize, case.offsets.len() - 1);
    assert_eq!(case.expected.len(), case.maximum as usize + 1);
    for (budget, expected) in (0..).zip(&case.expected) {
        let witness: Vec<_> = (expected.witness.iter())
            .map(|choice| choice.unwrap_or(NO_OPTION))
            .collect();
        let (mut score, mut choices) = (vec![0; k], vec![0; n]);
        let load = surface.query(budget, &mut score, &mut choices).unwrap();
        assert_eq!(
            (score.as_slice(), u64::from(load)),
            (&*expected.score, expected.load)
        );
        assert_eq!(choices, witness);
        let bytes = selection.artifact(&surface, budget);
        let certificate = from_bytes(&bytes, &instance.source_identity(budget)).unwrap();
        let checked = check_selection(&instance, &certificate).unwrap();
        assert_eq!(checked.budget(), budget);
        assert_eq!(
            (checked.score(), checked.load()),
            (&*expected.score, expected.load)
        );
        assert_eq!(checked.witness(), witness.as_slice());
    }
    check_select_document(case);
}

/// Asks the JSON request of `case` for every budget at once and compares each
/// answer with the reference, with and without certificates.
fn check_select_document(case: &CapacitySelectionCase) {
    let k = case.priority as usize;
    let families: Vec<Vec<_>> = (case.offsets.windows(2))
        .map(|pair| {
            (pair[0] as usize..pair[1] as usize)
                .map(|o| json!({"cost": case.loads[o], "value": case.scores[o * k..(o + 1) * k]}))
                .collect()
        })
        .collect();
    let budgets: Vec<_> = (0..=case.maximum).collect();
    let request = json!({"budget": budgets, "groups": families}).to_string();
    for check in [true, false] {
        let output = select(request.as_bytes(), check).unwrap();
        assert_eq!(output.answers.len(), case.expected.len());
        for ((answer, expected), budget) in output.answers.iter().zip(&case.expected).zip(0..) {
            // A request without options states no score count and gets one.
            let width = if case.loads.is_empty() { 1 } else { k };
            assert_eq!(answer.budget, budget);
            assert_eq!(answer.values, expected.score[..width]);
            assert_eq!(u64::from(answer.cost), expected.load);
            assert_eq!(answer.choices, expected.witness);
            assert_eq!(answer.certificate_checked, check);
        }
    }
}

fn execution_name(execution: ContextExecution) -> &'static str {
    match execution {
        ContextExecution::Direct => "direct",
        ContextExecution::Cached => "cached",
    }
}

#[test]
fn generated_spans_match_python_costs_and_supports() {
    let fixture: Fixture =
        serde_json::from_str(include_str!("fixtures/python_span_cases.json")).unwrap();
    assert_eq!(fixture.schema, "ergodis-rust-v8");
    for case in &fixture.capacity_selections {
        check_capacity_selection(case);
    }
    check_contextual_state(&fixture.contextual_state);
    for case in &fixture.balanced_terminal_cases {
        check_balanced_terminal(case);
    }
    for case in &fixture.cases {
        match case.p {
            2 => check::<2>(case),
            3 => check::<3>(case),
            other => panic!("unsupported fixture prime {other}"),
        }
    }
    for case in &fixture.compositions {
        match case.p {
            2 => check_composition::<2>(case),
            3 => check_composition::<3>(case),
            other => panic!("unsupported fixture prime {other}"),
        }
    }
    for case in &fixture.confinements {
        match case.p {
            2 => check_confinement::<2>(case),
            3 => check_confinement::<3>(case),
            other => panic!("unsupported fixture prime {other}"),
        }
    }
    for case in &fixture.gf4_transfers {
        check_gf4_transfer(case);
    }
    for case in &fixture.gf4_target_subspaces {
        check_gf4_target_subspace(case);
    }
    for case in &fixture.target_towers {
        check_target_tower(case);
    }
    for case in &fixture.orbits {
        check_orbit(case);
    }
    for case in &fixture.weighted_schedulers {
        check_weighted_scheduler(case);
    }
    for case in &fixture.unit_schedulers {
        check_unit_scheduler(case);
    }
}
