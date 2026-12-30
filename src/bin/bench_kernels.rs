#[path = "../../examples/driver_support/rss.rs"]
mod rss;
use rss::peak_rss_kib;

#[path = "../../examples/driver_support/rng.rs"]
mod rng;
use rng::next_u32;

/// Print one record, or return the error of a standard output that takes none.
macro_rules! print_record {
    ($($record:tt)*) => {
        super::write_line(format_args!($($record)*))?
    };
}

use std::convert::Infallible;
use std::hint::black_box;
use std::time::Instant;

use ergodis::defect::{
    analyze_fixed_maximal_set, canonical_maximal_prefix_search, signed_flip_reachability,
    AugmentResult, Gf27DefectCatalog, MaximalPointAugmentor, SearchPruning,
};
use ergodis::field::SmallField;
use ergodis::projective::{
    BinaryLaneProjectiveLinearActionPack, BinaryProjectiveLinearActionPack,
    BinarySparseProjectiveLinearActionPack, ProjectiveIndex, ProjectiveLinearActionPack,
    ProjectivePlane,
};
use ergodis::root_execution::{reduce_roots, RootKernel, RootOrdinal};
use ergodis::{
    azure_lrc_12_2_2_counted, ceph_xor_repair_family, ceph_xor_repair_supports,
    ceph_xor_repair_supports_compressed, certify_rank_one_transfer_by_generators_field,
    compile_binary_rank_one, compile_binary_target_subspace,
    compile_verified_explicit_binary_support, confinement_by_generators_field,
    enumerate_integer_moments, gpu_checkpoint_mds_recovery, gpu_checkpoint_mds_same_rack_recovery,
    minimum_node_span_repair, resolve_hall_layout, schedule_repair_dag, solve_hall,
    solve_hall_graph, solve_hall_sparse, ternary_orbit_syndrome_meet_in_middle,
    ternary_orbit_syndrome_meet_in_middle_count_split,
    ternary_orbit_syndrome_meet_in_middle_unreserved, ternary_orbit_syndrome_search,
    ternary_orbit_syndrome_search_correlated, BinarySupportCandidate, CephXorLayer,
    CompiledBinaryLinearCode, CompositionTower, ContextStrategy, DenseHallGraph, DenseSelector,
    ExplicitBinarySupportProblem, FieldElement, FinitePermutationAction, Gf4,
    GpuCheckpointCapacities, HallGraph, HallLayout, HallWorkspace, IntegerMomentProblem,
    IntegerMomentWorkspace, Matrix, OrbitOption, Prime, PrimePolynomialRecurrence,
    PrimeQuadraticCharacter, QcLdpcCode, RankOneProbeCache, RepairTask, SparseHallView,
    SparseSelector, TowerLevel, VerifiedExplicitBinarySupportProblem, WeightedRepairProblem,
    WeightedRepairWorkspace, WeightedSchedulerBackend,
};

fn advance_lcg(state: u64, mut delta: u64) -> u64 {
    let mut accumulated_multiplier = 1u64;
    let mut accumulated_increment = 0u64;
    let mut multiplier = 6_364_136_223_846_793_005u64;
    let mut increment = 1u64;
    while delta != 0 {
        if delta & 1 != 0 {
            accumulated_multiplier = accumulated_multiplier.wrapping_mul(multiplier);
            accumulated_increment = accumulated_increment
                .wrapping_mul(multiplier)
                .wrapping_add(increment);
        }
        increment = multiplier.wrapping_add(1).wrapping_mul(increment);
        multiplier = multiplier.wrapping_mul(multiplier);
        delta >>= 1;
    }
    accumulated_multiplier
        .wrapping_mul(state)
        .wrapping_add(accumulated_increment)
}

fn linear_span_spec(variant: &str) -> Option<(&str, usize, usize, u64)> {
    let mut fields = variant.split(':');
    if fields.next()? != "linear-span" {
        return None;
    }
    let backend = fields.next()?;
    let rank = fields.next()?.parse().ok()?;
    let coordinates = fields.next()?.parse().ok()?;
    let seed = fields.next()?.parse().ok()?;
    fields
        .next()
        .is_none()
        .then_some((backend, rank, coordinates, seed))
}

fn linear_span_fixture(
    rank: usize,
    coordinates: usize,
    seed: u64,
) -> anyhow::Result<(CompiledBinaryLinearCode, Vec<u64>, usize)> {
    anyhow::ensure!(
        (1..=63).contains(&rank) && coordinates >= rank && coordinates <= usize::from(u16::MAX),
        "linear-span takes a rank of 1 to 63 and from rank to {} coordinates",
        u16::MAX
    );
    let mut state = seed;
    let mut entries = Vec::with_capacity(rank * coordinates);
    for row in 0..rank {
        for coordinate in 0..coordinates {
            let entry = if coordinate < rank {
                u8::from(coordinate == row)
            } else {
                (next_u32(&mut state) & 1) as u8
            };
            entries.push(entry);
        }
    }
    let matrix = Matrix::new_field::<Prime<2>>(rank, coordinates, entries)?;
    let basis = matrix.canonical_row_basis::<2>()?;
    assert_eq!(basis.rows(), rank);
    let word_count = coordinates.div_ceil(64);
    let mut basis_words = vec![0_u64; rank * word_count];
    for row in 0..rank {
        for (coordinate, &entry) in basis.row(row).iter().enumerate() {
            if entry != 0 {
                basis_words[row * word_count + coordinate / 64] |= 1_u64 << (coordinate % 64);
            }
        }
    }
    Ok((
        CompiledBinaryLinearCode::compile(&matrix)?,
        basis_words,
        word_count,
    ))
}

fn binary_span_recompute(
    basis_words: &[u64],
    rank: usize,
    word_count: usize,
    current: &mut [u64],
) -> (u16, u64) {
    let candidates = (1_u64 << rank) - 1;
    let mut best = u16::MAX;
    for mask in 1..=candidates {
        current.fill(0);
        for row in 0..rank {
            if mask & (1_u64 << row) == 0 {
                continue;
            }
            let basis = &basis_words[row * word_count..(row + 1) * word_count];
            for (word, &toggle) in current.iter_mut().zip(basis) {
                *word ^= toggle;
            }
        }
        let weight = current
            .iter()
            .map(|word| word.count_ones() as u16)
            .sum::<u16>();
        best = best.min(weight);
    }
    (best, candidates)
}

fn root_execution_spec(variant: &str) -> Option<(&str, usize, u32, u64)> {
    let mut fields = variant.split(':');
    if fields.next()? != "root-execution" {
        return None;
    }
    let backend = fields.next()?;
    let roots = fields.next()?.parse().ok()?;
    let rounds = fields.next()?.parse().ok()?;
    let seed = fields.next()?.parse().ok()?;
    fields
        .next()
        .is_none()
        .then_some((backend, roots, rounds, seed))
}

struct RootExecutionBenchKernel {
    rounds: u32,
}

impl RootKernel for RootExecutionBenchKernel {
    type Root = u64;
    type Worker = u64;
    type Output = u64;

    #[inline(always)]
    fn create_worker(&self) -> Self::Worker {
        0x9e37_79b9_7f4a_7c15
    }

    #[inline(always)]
    fn evaluate(
        &self,
        worker: &mut Self::Worker,
        ordinal: RootOrdinal,
        root: &Self::Root,
    ) -> Self::Output {
        let mut value = root
            .wrapping_add(u64::from(ordinal.0))
            .wrapping_add(*worker);
        for _ in 0..self.rounds {
            value ^= value >> 30;
            value = value.wrapping_mul(0xbf58_476d_1ce4_e5b9);
            value ^= value >> 27;
            value = value.wrapping_mul(0x94d0_49bb_1331_11eb);
        }
        *worker = worker.rotate_left(7) ^ value;
        value
    }
}

fn direct_root_execution(kernel: &RootExecutionBenchKernel, roots: &[u64]) -> u64 {
    let mut worker = kernel.create_worker();
    let mut aggregate = 0_u64;
    for (ordinal, root) in roots.iter().enumerate() {
        aggregate ^= kernel.evaluate(&mut worker, RootOrdinal(ordinal as u32), root);
    }
    aggregate
}

/// Target size of a complete q=27 maximal set, mirrored here so the benchmark
/// does not need the module constant.
const GF27_BENCH_TARGET_SIZE: usize = 54;

/// `defect:<stage>` selects one stage of the GF(27) defect pipeline.
fn defect_spec(variant: &str) -> Option<(&str, usize)> {
    let mut fields = variant.split(':');
    if fields.next()? != "defect" {
        return None;
    }
    let stage = fields.next()?;
    // `defect:<stage>` or `defect:<stage>:<budget>`; the budget only reaches the
    // flip-reachability stages, where it is the correction budget under test.
    let budget = match fields.next() {
        Some(value) => value.parse().ok()?,
        None => 19,
    };
    fields.next().is_none().then_some((stage, budget))
}

/// Seat points until the set has exactly `depth` members, the same deterministic
/// walk the criterion benchmark uses.
fn seeded_maximal_state(plane: &ProjectivePlane, depth: usize) -> MaximalPointAugmentor {
    let mut state = MaximalPointAugmentor::new(plane);
    let mut candidate = 0;
    while usize::from(state.summary().selected_count()) != depth {
        if state.push(plane, candidate) == AugmentResult::Added {
            candidate += 37;
            candidate %= plane.points().len();
        } else {
            candidate += 1;
            candidate %= plane.points().len();
        }
    }
    state
}

fn seeded_maximal_points(plane: &ProjectivePlane, depth: usize) -> Vec<u16> {
    let mut state = MaximalPointAugmentor::new(plane);
    let mut points = Vec::with_capacity(depth);
    let mut candidate = 0;
    while points.len() != depth {
        if state.push(plane, candidate) == AugmentResult::Added {
            points.push(candidate as u16);
            candidate += 37;
            candidate %= plane.points().len();
        } else {
            candidate += 1;
            candidate %= plane.points().len();
        }
    }
    points
}

fn hall_spec(variant: &str) -> Option<(&str, u32, u32, u32, usize, u64)> {
    let mut fields = variant.split(':');
    if fields.next()? != "hall" {
        return None;
    }
    let backend = fields.next()?;
    let left = fields.next()?.parse().ok()?;
    let right = fields.next()?.parse().ok()?;
    let density_per_mille = fields.next()?.parse().ok()?;
    let graphs = fields.next()?.parse().ok()?;
    let seed = fields.next()?.parse().ok()?;
    fields
        .next()
        .is_none()
        .then_some((backend, left, right, density_per_mille, graphs, seed))
}

fn integer_moment_spec(variant: &str) -> Option<(&str, IntegerMomentProblem)> {
    let mut fields = variant.split(':');
    if fields.next()? != "integer-moment" {
        return None;
    }
    let backend = fields.next()?;
    let problem = IntegerMomentProblem {
        degree: fields.next()?.parse().ok()?,
        sum: fields.next()?.parse().ok()?,
        square_sum: fields.next()?.parse().ok()?,
        minimum: fields.next()?.parse().ok()?,
        maximum: fields.next()?.parse().ok()?,
    };
    fields.next().is_none().then_some((backend, problem))
}

fn hash_integer_moment_solution(values: &[i32]) -> u64 {
    values.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &value| {
        (hash ^ value as u32 as u64).wrapping_mul(0x100_0000_01b3)
    })
}

fn flat_integer_moment_enumeration(
    problem: IntegerMomentProblem,
    values: &mut [i32],
    next_value: &mut [i64],
    prefix_sum: &mut [i64],
    prefix_square_sum: &mut [i64],
) -> (u64, u64) {
    let degree = problem.degree as usize;
    prefix_sum[0] = 0;
    prefix_square_sum[0] = 0;
    next_value[0] = i64::from(problem.minimum);
    let mut depth = 0_usize;
    let mut solutions = 0_u64;
    let mut checksum = 0_u64;
    loop {
        if depth == degree {
            if prefix_sum[depth] == problem.sum && prefix_square_sum[depth] == problem.square_sum {
                solutions += 1;
                checksum = checksum.wrapping_add(hash_integer_moment_solution(&values[..degree]));
            }
            depth -= 1;
            continue;
        }
        let value = next_value[depth];
        if value > i64::from(problem.maximum) {
            if depth == 0 {
                break;
            }
            depth -= 1;
            continue;
        }
        // The cursor can advance past the inclusive i32 endpoint.
        next_value[depth] = value + 1;
        values[depth] = value as i32;
        prefix_sum[depth + 1] = prefix_sum[depth] + value;
        prefix_square_sum[depth + 1] = prefix_square_sum[depth] + value * value;
        depth += 1;
        if depth < degree {
            next_value[depth] = value;
        }
    }
    (solutions, checksum)
}

fn character_sum_spec(variant: &str) -> Option<(&str, u32, usize, u64)> {
    let mut fields = variant.split(':');
    if fields.next()? != "character-sum" {
        return None;
    }
    let backend = fields.next()?;
    let modulus = fields.next()?.parse().ok()?;
    let degree = fields.next()?.parse().ok()?;
    let seed = fields.next()?.parse().ok()?;
    fields
        .next()
        .is_none()
        .then_some((backend, modulus, degree, seed))
}

fn projective_action_spec(variant: &str) -> Option<(&str, usize)> {
    let mut fields = variant.split(':');
    if fields.next()? != "projective-action" {
        return None;
    }
    let backend = fields.next()?;
    let points = fields.next()?.parse().ok()?;
    fields.next().is_none().then_some((backend, points))
}

fn dense_projective_generators(field: &SmallField, dimension: usize) -> Vec<u8> {
    let mut generators = Vec::with_capacity(3 * dimension * dimension);
    let mut state = 0xC985_10A6_7A11_5EED_u64;
    for _ in 0..3 {
        let mut lower = vec![0_u8; dimension * dimension];
        let mut upper = vec![0_u8; dimension * dimension];
        for row in 0..dimension {
            lower[row * dimension + row] = 1;
            upper[row * dimension + row] = 1;
            for column in 0..row {
                lower[row * dimension + column] =
                    (next_u32(&mut state) % u32::from(field.order())) as u8;
                upper[column * dimension + row] =
                    (next_u32(&mut state) % u32::from(field.order())) as u8;
            }
        }
        for row in 0..dimension {
            for column in 0..dimension {
                let mut value = 0_u8;
                for middle in 0..dimension {
                    value = field.add(
                        value,
                        field.mul(
                            lower[row * dimension + middle],
                            upper[middle * dimension + column],
                        ),
                    );
                }
                generators.push(value);
            }
        }
    }
    generators
}

fn sparse_projective_generators(dimension: usize) -> Vec<u8> {
    let matrix_len = dimension * dimension;
    let mut generators = vec![0_u8; 3 * matrix_len];
    for row in 0..dimension {
        for column in 0..=row {
            if column & !row == 0 {
                generators[row * dimension + column] = 1;
            }
        }
        generators[matrix_len + row * dimension + row] = (row + 1) as u8;
        generators[2 * matrix_len + row * dimension + (dimension - 1 - row)] = 1;
    }
    generators
}

fn selector_spec(variant: &str) -> Option<(&str, usize)> {
    let mut fields = variant.split(':');
    if fields.next()? != "selector" {
        return None;
    }
    let backend = fields.next()?;
    let terms = fields.next()?.parse().ok()?;
    fields.next().is_none().then_some((backend, terms))
}

fn prime_arithmetic_spec(variant: &str) -> Option<&str> {
    let mut fields = variant.split(':');
    if fields.next()? != "prime-arithmetic" {
        return None;
    }
    let backend = fields.next()?;
    fields.next().is_none().then_some(backend)
}

fn semantic_anchor_spec(variant: &str) -> Option<(&str, u32, u32)> {
    let mut fields = variant.split(':');
    if fields.next()? != "semantic-anchor" {
        return None;
    }
    let backend = fields.next()?;
    let block_size = fields.next()?.parse().ok()?;
    let blocks = fields.next()?.parse().ok()?;
    fields
        .next()
        .is_none()
        .then_some((backend, block_size, blocks))
}

struct BlockRotation {
    block_size: u32,
    blocks: u32,
}

impl FinitePermutationAction for BlockRotation {
    type Error = Infallible;

    fn point_count(&self) -> u32 {
        self.block_size * self.blocks
    }

    fn generator_count(&self) -> u32 {
        1
    }

    fn apply(&self, _generator: u32, point: u32) -> Result<u32, Self::Error> {
        let block = point / self.block_size;
        let offset = point % self.block_size;
        Ok(block * self.block_size + (offset + 1) % self.block_size)
    }
}

fn semantic_anchor_fixture(
    block_size: u32,
    blocks: u32,
) -> anyhow::Result<VerifiedExplicitBinarySupportProblem> {
    anyhow::ensure!(
        block_size >= 3 && blocks > 0 && block_size.checked_mul(blocks).is_some_and(|n| n <= 64),
        "semantic-anchor takes blocks of at least 3 points and at least one block, \
         with at most 64 points in all"
    );
    let mut candidates = Vec::with_capacity((block_size * blocks * 2) as usize);
    for block in 0..blocks {
        let base = block * block_size;
        for offset in 0..block_size {
            let point = base + offset;
            let next = base + (offset + 1) % block_size;
            candidates.push(BinarySupportCandidate::new(
                1_u64 << point,
                100 + u64::from(block),
            ));
            candidates.push(BinarySupportCandidate::new(
                (1_u64 << point) | (1_u64 << next),
                10 + u64::from(block),
            ));
        }
    }
    let action = BlockRotation { block_size, blocks };
    let problem = ExplicitBinarySupportProblem::new(action.point_count(), candidates)?;
    Ok(compile_verified_explicit_binary_support(&action, problem)?)
}

fn all_anchor_minimum(
    verified: &VerifiedExplicitBinarySupportProblem,
) -> Option<BinarySupportCandidate> {
    let mut best = None;
    for anchor in 0..verified.problem().point_count() {
        let anchor_bit = 1_u64 << anchor;
        let local = verified
            .problem()
            .candidates()
            .iter()
            .copied()
            .filter(|candidate| candidate.support() & anchor_bit != 0)
            .min_by_key(|candidate| (candidate.cost(), candidate.support()));
        if let Some(candidate) = local {
            if best.is_none_or(|current: BinarySupportCandidate| {
                (candidate.cost(), candidate.support()) < (current.cost(), current.support())
            }) {
                best = Some(candidate);
            }
        }
    }
    best
}

struct HallBenchFixture {
    dense: DenseHallGraph,
    adjacency: Vec<Vec<u32>>,
    offsets: Vec<u32>,
    neighbors: Vec<u32>,
    auto: Option<HallGraph>,
    auto_layout: HallLayout,
}

/// Build only the layout the requested backend consumes, so a backend's
/// measurement boundary contains no other backend's compilation cost.
fn hall_fixtures(
    backend: &str,
    left: u32,
    right: u32,
    density_per_mille: u32,
    graph_count: usize,
    seed: u64,
) -> anyhow::Result<Vec<HallBenchFixture>> {
    anyhow::ensure!(
        left > 0 && left <= right && density_per_mille <= 1_000,
        "hall takes 0 < left <= right and a density of at most 1000 per mille"
    );
    let mut state = seed;
    (0..graph_count)
        .map(|_| {
            let mut edges = Vec::new();
            let mut adjacency = vec![Vec::new(); left as usize];
            for source in 0..left {
                for target in 0..right {
                    let include =
                        target == source || next_u32(&mut state) % 1_000 < density_per_mille;
                    if include {
                        edges.push((source, target));
                        adjacency[source as usize].push(target);
                    }
                }
            }
            let mut offsets = Vec::new();
            let mut neighbors = Vec::new();
            if backend == "csr" {
                offsets.reserve(left as usize + 1);
                neighbors.reserve(edges.len());
                offsets.push(0);
                for row in &adjacency {
                    neighbors.extend_from_slice(row);
                    offsets.push(neighbors.len() as u32);
                }
            }
            let auto = if backend == "auto" {
                Some(HallGraph::compile(
                    left,
                    right,
                    edges.iter().copied(),
                    HallLayout::Auto,
                )?)
            } else {
                None
            };
            let auto_layout = auto.as_ref().map_or(
                resolve_hall_layout(left, right, edges.len(), HallLayout::Auto),
                HallGraph::layout,
            );
            Ok(HallBenchFixture {
                dense: DenseHallGraph::new(left, right, edges)?,
                adjacency,
                offsets,
                neighbors,
                auto,
                auto_layout,
            })
        })
        .collect()
}

struct AdjacencyHallWorkspace {
    left_match: Vec<u32>,
    right_match: Vec<u32>,
    left_seen: Vec<u32>,
    right_seen: Vec<u32>,
    parent_right: Vec<u32>,
    queue: Vec<u32>,
    epoch: u32,
}

impl AdjacencyHallWorkspace {
    fn new(left: u32, right: u32) -> Self {
        Self {
            left_match: vec![u32::MAX; left as usize],
            right_match: vec![u32::MAX; right as usize],
            left_seen: vec![0; left as usize],
            right_seen: vec![0; right as usize],
            parent_right: vec![u32::MAX; right as usize],
            queue: vec![0; left as usize],
            epoch: 0,
        }
    }

    fn solve(&mut self, adjacency: &[Vec<u32>]) -> u32 {
        self.left_match.fill(u32::MAX);
        self.right_match.fill(u32::MAX);
        let mut cardinality = 0_u32;
        for root in 0..adjacency.len() as u32 {
            self.epoch = self.epoch.wrapping_add(1);
            if self.epoch == 0 {
                self.left_seen.fill(0);
                self.right_seen.fill(0);
                self.epoch = 1;
            }
            let epoch = self.epoch;
            self.left_seen[root as usize] = epoch;
            self.queue[0] = root;
            let mut head = 0_usize;
            let mut tail = 1_usize;
            let mut augmented = false;
            while head < tail && !augmented {
                let left = self.queue[head];
                head += 1;
                for &right in &adjacency[left as usize] {
                    if self.left_match[left as usize] == right
                        || self.right_seen[right as usize] == epoch
                    {
                        continue;
                    }
                    self.right_seen[right as usize] = epoch;
                    self.parent_right[right as usize] = left;
                    let next_left = self.right_match[right as usize];
                    if next_left == u32::MAX {
                        let mut cursor = right;
                        loop {
                            let path_left = self.parent_right[cursor as usize];
                            let previous = self.left_match[path_left as usize];
                            self.left_match[path_left as usize] = cursor;
                            self.right_match[cursor as usize] = path_left;
                            if previous == u32::MAX {
                                break;
                            }
                            cursor = previous;
                        }
                        augmented = true;
                        break;
                    }
                    if self.left_seen[next_left as usize] != epoch {
                        self.left_seen[next_left as usize] = epoch;
                        self.queue[tail] = next_left;
                        tail += 1;
                    }
                }
            }
            cardinality += u32::from(augmented);
        }
        cardinality
    }
}

fn jin_fu_outer_dual_basis() -> Matrix {
    // Jin--Fu, Example 5.7: the [43,36,5] GF(4) cyclic code generated by
    // x^7 + a*x^5 + x^4 + x^3 + a^2*x^2 + 1.
    let polynomial = [1, 0, 3, 1, 1, 2, 0, 1];
    let mut rows = vec![vec![0u8; 43]; 36];
    for (shift, row) in rows.iter_mut().enumerate() {
        row[shift..shift + polynomial.len()].copy_from_slice(&polynomial);
    }

    let mut pivots = Vec::with_capacity(36);
    let mut pivot_row = 0usize;
    for column in 0..43 {
        let Some(found) = (pivot_row..36).find(|&row| rows[row][column] != 0) else {
            continue;
        };
        rows.swap(pivot_row, found);
        let inverse = FieldElement::<Gf4>::new(rows[pivot_row][column])
            .unwrap()
            .inverse()
            .unwrap();
        for entry in &mut rows[pivot_row][column..] {
            *entry = (inverse * FieldElement::<Gf4>::new(*entry).unwrap()).value();
        }
        let normalized = rows[pivot_row].clone();
        for (row_index, row) in rows.iter_mut().enumerate() {
            if row_index == pivot_row || row[column] == 0 {
                continue;
            }
            let factor = row[column];
            for (entry, &pivot_entry) in row[column..].iter_mut().zip(&normalized[column..]) {
                let entry_element = FieldElement::<Gf4>::new(*entry).unwrap();
                let factor_element = FieldElement::<Gf4>::new(factor).unwrap();
                let pivot_element = FieldElement::<Gf4>::new(pivot_entry).unwrap();
                *entry = (entry_element - factor_element * pivot_element).value();
            }
        }
        pivots.push(column);
        pivot_row += 1;
    }
    assert_eq!(pivots.len(), 36);

    let mut data = Vec::with_capacity(7 * 43);
    for free in (0..43).filter(|column| !pivots.contains(column)) {
        let mut vector = vec![0u8; 43];
        vector[free] = 1;
        for (row, &pivot) in pivots.iter().enumerate() {
            vector[pivot] = rows[row][free];
        }
        data.extend(vector);
    }
    Matrix::new_field::<Gf4>(7, 43, data).unwrap()
}

fn gf4_hamming_dual_basis(dimension: usize) -> anyhow::Result<Matrix> {
    anyhow::ensure!(
        (3..=15).contains(&dimension),
        "jin-fu-hamming takes a dimension of 3 to 15"
    );
    let column_count = (4usize.pow(dimension as u32) - 1) / 3;
    let mut rows = vec![Vec::with_capacity(column_count); dimension];
    for pivot in 0..dimension {
        let suffixes = 4usize.pow((dimension - pivot - 1) as u32);
        for mut suffix in 0..suffixes {
            for (row, entries) in rows.iter_mut().enumerate() {
                let entry = if row < pivot {
                    0
                } else if row == pivot {
                    1
                } else {
                    let digit = suffix & 3;
                    suffix >>= 2;
                    digit as u8
                };
                entries.push(entry);
            }
        }
    }
    let data: Vec<u8> = rows.into_iter().flatten().collect();
    Ok(Matrix::new_field::<Gf4>(dimension, column_count, data)?)
}

fn jin_fu_hamming_spec(variant: &str) -> Option<(&str, usize)> {
    let mut fields = variant.split(':');
    if fields.next()? != "jin-fu-hamming" {
        return None;
    }
    let backend = fields.next()?;
    let dimension = fields.next()?.parse().ok()?;
    fields.next().is_none().then_some((backend, dimension))
}

fn application_spec(variant: &str) -> Option<(&str, Vec<usize>)> {
    let mut fields = variant.split(':');
    if fields.next()? != "application" {
        return None;
    }
    let application = fields.next()?;
    if fields.next()? != "rust" {
        return None;
    }
    let parameters = fields
        .map(|field| field.parse().ok())
        .collect::<Option<Vec<_>>>()?;
    Some((application, parameters))
}

fn vector_repair_fixture(
    nodes: usize,
    subpacketization: usize,
) -> anyhow::Result<(Matrix, Vec<u16>, Matrix)> {
    let ambient = 8;
    let coordinates = nodes * subpacketization;
    let mut data = vec![0u8; ambient * coordinates];
    let mut owners = Vec::with_capacity(coordinates);
    for node in 0..nodes {
        let kind = node & 3;
        for symbol in 0..subpacketization {
            let coordinate = node * subpacketization + symbol;
            let row = 2 * kind + (symbol & 1);
            data[row * coordinates + coordinate] = 1;
            owners.push(node as u16);
        }
    }
    let mut target_data = vec![0u8; ambient * ambient];
    for diagonal in 0..ambient {
        target_data[diagonal * ambient + diagonal] = 1;
    }
    Ok((
        Matrix::new::<2>(ambient, coordinates, data)?,
        owners,
        Matrix::new::<2>(ambient, ambient, target_data)?,
    ))
}

fn repair_dag_fixture(width: usize, layers: usize) -> anyhow::Result<Vec<RepairTask>> {
    anyhow::ensure!(
        width > 0 && layers > 0 && width.checked_mul(layers).is_some_and(|tasks| tasks <= 63),
        "rdag takes a positive width and layer count with at most 63 tasks in all"
    );
    let mut tasks = Vec::with_capacity(width * layers);
    for layer in 0..layers {
        let predecessors = if layer == 0 {
            0
        } else {
            ((1u64 << width) - 1) << ((layer - 1) * width)
        };
        for task in 0..width {
            let mut loads = vec![0u16; width];
            loads[(task + layer) % width] = 1;
            tasks.push(RepairTask {
                predecessors,
                loads: loads.into_boxed_slice(),
            });
        }
    }
    Ok(tasks)
}

fn ceph_fanout_fixture(
    levels: usize,
    branches: usize,
) -> anyhow::Result<(usize, Vec<CephXorLayer>, Vec<usize>)> {
    anyhow::ensure!(
        levels > 0
            && branches > 1
            && (branches + 1)
                .checked_mul(levels)
                .is_some_and(|coordinates| coordinates < 256),
        "the ceph applications take a positive level count and at least 2 branches, \
         with fewer than 256 coordinates in all"
    );
    let common = levels;
    let mut layers = Vec::with_capacity(branches * levels);
    for level in 0..levels {
        let previous = if level == 0 { common } else { level - 1 };
        for branch in 0..branches {
            layers.push(CephXorLayer {
                parity: level as u8,
                data: Box::new([
                    previous as u8,
                    (levels + 1 + branches * level + branch) as u8,
                ]),
            });
        }
    }
    Ok(((branches + 1) * levels + 1, layers, (0..levels).collect()))
}

fn transfer_tower_spec(variant: &str) -> Option<(&str, usize, usize)> {
    let mut fields = variant.split(':');
    if fields.next()? != "transfer-tower" {
        return None;
    }
    let backend = fields.next()?;
    if backend != "rust" && backend != "rust-stream" {
        return None;
    }
    let depth = fields.next()?.parse().ok()?;
    let fanout = fields.next()?.parse().ok()?;
    fields.next().is_none().then_some((backend, depth, fanout))
}

fn scheduler_problem(small: bool) -> WeightedRepairProblem {
    let (resource_count, capacity, demand_count) = if small { (4, 2, 80) } else { (6, 3, 11) };
    scheduler_problem_with(resource_count, capacity, demand_count, 4, 0xA17E_5EED)
        .expect("the fixed scheduler instances are valid")
}

fn scheduler_problem_with(
    resource_count: usize,
    capacity: u32,
    demand_count: usize,
    option_count: usize,
    seed: u64,
) -> anyhow::Result<WeightedRepairProblem> {
    anyhow::ensure!(
        resource_count >= 2,
        "scheduler-grid needs at least 2 resources"
    );
    let capacities = vec![capacity; resource_count];
    let mut state = seed;
    let families: Vec<Vec<Vec<u32>>> = (0..demand_count)
        .map(|_| {
            (0..option_count)
                .map(|_| {
                    let mut loads = vec![0u32; resource_count];
                    let first = next_u32(&mut state) as usize % capacities.len();
                    let mut second = next_u32(&mut state) as usize % capacities.len();
                    if second == first {
                        second = (second + 1) % capacities.len();
                    }
                    loads[first] = 1;
                    loads[second] = 1;
                    loads
                })
                .collect()
        })
        .collect();
    Ok(WeightedRepairProblem::from_families(
        &capacities,
        &families,
    )?)
}

fn scheduler_grid_spec(variant: &str) -> Option<(&str, usize, u32, usize, usize, u64)> {
    let mut fields = variant.split(':');
    if fields.next()? != "scheduler-grid" {
        return None;
    }
    let backend = fields.next()?;
    let resources = fields.next()?.parse().ok()?;
    let capacity = fields.next()?.parse().ok()?;
    let demands = fields.next()?.parse().ok()?;
    let options = fields.next()?.parse().ok()?;
    let seed = fields.next()?.parse().ok()?;
    fields
        .next()
        .is_none()
        .then_some((backend, resources, capacity, demands, options, seed))
}

fn heterogeneous_scheduler_problem_with(
    resource_count: usize,
    capacity: u32,
    demand_count: usize,
) -> anyhow::Result<WeightedRepairProblem> {
    let capacities = vec![capacity; resource_count];
    let families = (0..demand_count)
        .map(|demand| {
            (0..resource_count)
                .map(|resource| {
                    let mut loads = vec![0u32; resource_count];
                    loads[resource] = 1 + u32::from((demand + resource) % 3 == 0);
                    loads
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    Ok(WeightedRepairProblem::from_families(
        &capacities,
        &families,
    )?)
}

fn heterogeneous_scheduler_grid_spec(variant: &str) -> Option<(&str, usize, u32, usize)> {
    let mut fields = variant.split(':');
    if fields.next()? != "scheduler-heterogeneous-grid" {
        return None;
    }
    let backend = fields.next()?;
    let resources = fields.next()?.parse().ok()?;
    let capacity = fields.next()?.parse().ok()?;
    let demands = fields.next()?.parse().ok()?;
    fields
        .next()
        .is_none()
        .then_some((backend, resources, capacity, demands))
}

fn graded_scheduler_problem_with(
    resource_count: usize,
    capacity: u32,
    demand_count: usize,
    option_count: usize,
    seed: u64,
    certified: bool,
) -> anyhow::Result<WeightedRepairProblem> {
    anyhow::ensure!(
        resource_count >= 4,
        "scheduler-graded-grid needs at least 4 resources"
    );
    let capacities = vec![capacity; resource_count];
    let weights: Vec<u32> = (0..resource_count)
        .map(|resource| if resource % 2 == 0 { 1 } else { 2 })
        .collect();
    let even: Vec<usize> = (0..resource_count).step_by(2).collect();
    let odd: Vec<usize> = (1..resource_count).step_by(2).collect();
    let mut state = seed;
    let families: Vec<Vec<Vec<u32>>> = (0..demand_count)
        .map(|_| {
            (0..option_count)
                .map(|option| {
                    let mut loads = vec![0u32; resource_count];
                    match option % 4 {
                        0 => loads[even[next_u32(&mut state) as usize % even.len()]] = 4,
                        1 => loads[odd[next_u32(&mut state) as usize % odd.len()]] = 2,
                        2 => {
                            let first = next_u32(&mut state) as usize % even.len();
                            let mut second = next_u32(&mut state) as usize % even.len();
                            if second == first {
                                second = (second + 1) % even.len();
                            }
                            loads[even[first]] = 2;
                            loads[even[second]] = 2;
                        }
                        _ => {
                            loads[even[next_u32(&mut state) as usize % even.len()]] = 2;
                            loads[odd[next_u32(&mut state) as usize % odd.len()]] = 1;
                        }
                    }
                    loads
                })
                .collect()
        })
        .collect();
    Ok(if certified {
        WeightedRepairProblem::from_families_with_positive_grading(
            &capacities,
            &families,
            &weights,
        )?
    } else {
        WeightedRepairProblem::from_families(&capacities, &families)?
    })
}

fn graded_scheduler_problem_streaming_4(
    capacity: u32,
    demand_count: usize,
    option_count: usize,
    seed: u64,
) -> anyhow::Result<WeightedRepairProblem> {
    let remainder_calls = [0u64, 1, 2, 4];
    let calls_per_family =
        u64::try_from(option_count / 4).unwrap() * 6 + remainder_calls[option_count % 4];
    let even = [0usize, 2];
    let odd = [1usize, 3];
    let families = (0..demand_count).map(|demand| {
        let offset = u64::try_from(demand).unwrap() * calls_per_family;
        let mut state = advance_lcg(seed, offset);
        (0..option_count).map(move |option| {
            let mut loads = [0u32; 4];
            match option % 4 {
                0 => loads[even[next_u32(&mut state) as usize % even.len()]] = 4,
                1 => loads[odd[next_u32(&mut state) as usize % odd.len()]] = 2,
                2 => {
                    let first = next_u32(&mut state) as usize % even.len();
                    let mut second = next_u32(&mut state) as usize % even.len();
                    if second == first {
                        second = (second + 1) % even.len();
                    }
                    loads[even[first]] = 2;
                    loads[even[second]] = 2;
                }
                _ => {
                    loads[even[next_u32(&mut state) as usize % even.len()]] = 2;
                    loads[odd[next_u32(&mut state) as usize % odd.len()]] = 1;
                }
            }
            loads
        })
    });
    Ok(
        WeightedRepairProblem::from_family_iterators_with_positive_grading(
            &[capacity; 4],
            families,
            &[1, 2, 1, 2],
        )?,
    )
}

fn graded_scheduler_grid_spec(variant: &str) -> Option<(&str, usize, u32, usize, usize, u64)> {
    let mut fields = variant.split(':');
    if fields.next()? != "scheduler-graded-grid" {
        return None;
    }
    let backend = fields.next()?;
    let resources = fields.next()?.parse().ok()?;
    let capacity = fields.next()?.parse().ok()?;
    let demands = fields.next()?.parse().ok()?;
    let options = fields.next()?.parse().ok()?;
    let seed = fields.next()?.parse().ok()?;
    fields
        .next()
        .is_none()
        .then_some((backend, resources, capacity, demands, options, seed))
}

fn orbit_problem() -> (Vec<Vec<OrbitOption>>, Vec<u8>) {
    orbit_problem_with(&[3; 10], 12, 0xA17E_0B17)
}

fn orbit_grid_spec(variant: &str) -> Option<(usize, usize, usize, u64)> {
    let mut fields = variant.split(':');
    if fields.next()? != "orbit-grid" || fields.next()? != "rust" {
        return None;
    }
    let families = fields.next()?.parse().ok()?;
    let options = fields.next()?.parse().ok()?;
    let width = fields.next()?.parse().ok()?;
    let seed = fields.next()?.parse().ok()?;
    fields
        .next()
        .is_none()
        .then_some((families, options, width, seed))
}

fn orbit_problem_with(
    family_sizes: &[usize],
    width: usize,
    seed: u64,
) -> (Vec<Vec<OrbitOption>>, Vec<u8>) {
    let mut state = seed;
    let mut label = 0u32;
    let families = family_sizes
        .iter()
        .map(|&family_size| {
            (0..family_size)
                .map(|_| {
                    let option = OrbitOption {
                        label,
                        residue: (0..width)
                            .map(|_| (next_u32(&mut state) % 3) as u8)
                            .collect::<Vec<_>>()
                            .into_boxed_slice(),
                        totals: Box::new([]),
                    };
                    label += 1;
                    option
                })
                .collect()
        })
        .collect();
    let target = (0..width)
        .map(|_| (next_u32(&mut state) % 3) as u8)
        .collect();
    (families, target)
}

#[derive(Debug, clap::Args)]
pub(super) struct Args {
    /// Kernel and workload variant.
    variant: String,
    /// Number of workload repetitions.
    repetitions: u32,
}

pub(super) fn run(args: Args) -> anyhow::Result<()> {
    let variant = args.variant;
    let repetitions = args.repetitions;
    check_backend(&variant)?;

    let started = Instant::now();
    let mut work = 0u64;
    let mut peak_states = 0u64;
    let mut checksum = 0u64;
    if let Some((backend, points)) = projective_action_spec(&variant) {
        let field = SmallField::new(2, 6).unwrap();
        let dimension = 5usize;
        let matrices = if matches!(
            backend,
            "binary-flat-sparse-fixture" | "binary-sparse" | "binary-lane"
        ) {
            sparse_projective_generators(dimension)
        } else {
            dense_projective_generators(&field, dimension)
        };
        let index = ProjectiveIndex::new(&field, (dimension - 1) as u8).unwrap();
        anyhow::ensure!(
            points <= index.point_count() as usize,
            "projective-action takes at most {} points",
            index.point_count()
        );
        let elapsed_ns = match backend {
            "legacy" => {
                let nested: Vec<Vec<Vec<u8>>> = matrices
                    .chunks_exact(dimension * dimension)
                    .map(|matrix| matrix.chunks_exact(dimension).map(<[u8]>::to_vec).collect())
                    .collect();
                let mut point = vec![0_u8; dimension];
                let mut image = vec![0_u8; dimension];
                let started = Instant::now();
                for _ in 0..repetitions {
                    for point_index in 0..points as u64 {
                        index.point(point_index, &mut point).unwrap();
                        for generator in &nested {
                            for (row, output) in image.iter_mut().enumerate() {
                                let mut value = 0_u8;
                                for (column, &coordinate) in point.iter().enumerate() {
                                    let coefficient = generator[row][column];
                                    if coefficient != 0 && coordinate != 0 {
                                        value =
                                            field.add(value, field.mul(coefficient, coordinate));
                                    }
                                }
                                *output = value;
                            }
                            let successor = index.index(&image).unwrap();
                            checksum = checksum.rotate_left(7) ^ successor;
                            work += 1;
                        }
                    }
                }
                started.elapsed().as_nanos()
            }
            "flat" => {
                let matrix_len = dimension * dimension;
                let matrix_records = std::array::from_fn(|generator| {
                    Matrix::new_with_field(
                        &field,
                        dimension,
                        dimension,
                        matrices[generator * matrix_len..(generator + 1) * matrix_len].to_vec(),
                    )
                    .unwrap()
                });
                let pack = ProjectiveLinearActionPack::<3>::new(
                    &field,
                    (dimension - 1) as u8,
                    matrix_records,
                )
                .unwrap();
                let mut workspace = pack.workspace();
                let mut runner = pack.runner(&mut workspace).unwrap();
                let started = Instant::now();
                for _ in 0..repetitions {
                    for point_index in 0..points as u64 {
                        for successor in runner.successors(point_index).unwrap() {
                            checksum = checksum.rotate_left(7) ^ successor;
                            work += 1;
                        }
                    }
                }
                started.elapsed().as_nanos()
            }
            "binary-flat" | "binary-flat-sparse-fixture" => {
                let matrix_len = dimension * dimension;
                let matrix_records = std::array::from_fn(|generator| {
                    Matrix::new_with_field(
                        &field,
                        dimension,
                        dimension,
                        matrices[generator * matrix_len..(generator + 1) * matrix_len].to_vec(),
                    )
                    .unwrap()
                });
                let pack = BinaryProjectiveLinearActionPack::<6, 3>::new(
                    &field,
                    (dimension - 1) as u8,
                    matrix_records,
                )
                .unwrap();
                let mut workspace = pack.workspace();
                let mut runner = pack.runner(&mut workspace).unwrap();
                let started = Instant::now();
                for _ in 0..repetitions {
                    for point_index in 0..points as u64 {
                        for successor in runner.successors(point_index).unwrap() {
                            checksum = checksum.rotate_left(7) ^ successor;
                            work += 1;
                        }
                    }
                }
                started.elapsed().as_nanos()
            }
            "binary-sparse" => {
                let matrix_len = dimension * dimension;
                let matrix_records = std::array::from_fn(|generator| {
                    Matrix::new_with_field(
                        &field,
                        dimension,
                        dimension,
                        matrices[generator * matrix_len..(generator + 1) * matrix_len].to_vec(),
                    )
                    .unwrap()
                });
                let pack = BinarySparseProjectiveLinearActionPack::<6, 3>::new(
                    &field,
                    (dimension - 1) as u8,
                    matrix_records,
                )
                .unwrap();
                let mut workspace = pack.workspace();
                let mut runner = pack.runner(&mut workspace).unwrap();
                let started = Instant::now();
                for _ in 0..repetitions {
                    for point_index in 0..points as u64 {
                        for successor in runner.successors(point_index).unwrap() {
                            checksum = checksum.rotate_left(7) ^ successor;
                            work += 1;
                        }
                    }
                }
                started.elapsed().as_nanos()
            }
            "binary-lane" => {
                let matrix_len = dimension * dimension;
                let matrix_records = std::array::from_fn(|generator| {
                    Matrix::new_with_field(
                        &field,
                        dimension,
                        dimension,
                        matrices[generator * matrix_len..(generator + 1) * matrix_len].to_vec(),
                    )
                    .unwrap()
                });
                let pack = BinaryLaneProjectiveLinearActionPack::<6, 5, 3>::new(
                    &field,
                    (dimension - 1) as u8,
                    matrix_records,
                )
                .unwrap();
                let mut workspace = pack.workspace();
                let mut runner = pack.runner(&mut workspace).unwrap();
                let started = Instant::now();
                for _ in 0..repetitions {
                    for point_index in 0..points as u64 {
                        for successor in runner.successors(point_index).unwrap() {
                            checksum = checksum.rotate_left(7) ^ successor;
                            work += 1;
                        }
                    }
                }
                started.elapsed().as_nanos()
            }
            _ => anyhow::bail!(unknown_variant(&variant)),
        };
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((backend, rank, coordinates, seed)) = linear_span_spec(&variant) {
        let (compiled, basis_words, word_count) = linear_span_fixture(rank, coordinates, seed)?;
        let mut workspace = compiled.workspace();
        let mut current = vec![0_u64; word_count];
        for _ in 0..repetitions {
            let (weight, candidates) = match backend {
                "gray" => {
                    let summary = compiled.minimum_nonzero_weight_gray_scan(&mut workspace);
                    (
                        summary.weight.expect("positive-rank fixture has a word"),
                        summary.candidates,
                    )
                }
                "bz" => {
                    let summary =
                        compiled.minimum_nonzero_weight_brouwer_zimmermann_scan(&mut workspace);
                    (
                        summary.weight.expect("positive-rank fixture has a word"),
                        summary.candidates,
                    )
                }
                "auto" => {
                    let summary = compiled.minimum_nonzero_weight_auto_scan(&mut workspace);
                    (
                        summary.weight.expect("positive-rank fixture has a word"),
                        summary.candidates,
                    )
                }
                "recompute" => binary_span_recompute(&basis_words, rank, word_count, &mut current),
                _ => anyhow::bail!(unknown_variant(&variant)),
            };
            work += candidates;
            checksum = checksum.wrapping_add(u64::from(weight));
            black_box((weight, candidates));
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((backend, root_count, rounds, seed)) = root_execution_spec(&variant) {
        in_range(&variant, root_count <= 1 << 26)?;
        let roots = (0..root_count)
            .scan(seed, |state, _| {
                *state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                Some(*state)
            })
            .collect::<Vec<_>>();
        let kernel = RootExecutionBenchKernel { rounds };
        for _ in 0..repetitions {
            let aggregate = match backend {
                "direct" => direct_root_execution(&kernel, &roots),
                "generic" => {
                    reduce_roots(&kernel, &roots, 1, || 0_u64, |left, right| left ^ right)?
                }
                _ => anyhow::bail!(unknown_variant(&variant)),
            };
            work = work.wrapping_add(root_count as u64 * u64::from(rounds));
            checksum ^= aggregate;
            black_box(aggregate);
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((backend, problem)) = integer_moment_spec(&variant) {
        in_range(&variant, (1..=4096).contains(&problem.degree))?;
        let degree = problem.degree as usize;
        let mut workspace = IntegerMomentWorkspace::new(problem.degree)?;
        let mut values = vec![0_i32; degree];
        let mut next_value = vec![0_i64; degree];
        let mut prefix_sum = vec![0_i64; degree + 1];
        let mut prefix_square_sum = vec![0_i64; degree + 1];
        for _ in 0..repetitions {
            let mut solution_checksum = 0_u64;
            let solutions = match backend {
                "envelope" => {
                    enumerate_integer_moments(problem, &mut workspace, |solution| {
                        solution_checksum =
                            solution_checksum.wrapping_add(hash_integer_moment_solution(solution));
                    })?
                    .solutions
                }
                "flat" => {
                    let (solutions, checksum) = flat_integer_moment_enumeration(
                        problem,
                        &mut values,
                        &mut next_value,
                        &mut prefix_sum,
                        &mut prefix_square_sum,
                    );
                    solution_checksum = checksum;
                    solutions
                }
                _ => anyhow::bail!(unknown_variant(&variant)),
            };
            work += 1;
            checksum = checksum
                .wrapping_add(solutions)
                .wrapping_add(solution_checksum);
            black_box((solutions, solution_checksum));
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((backend, modulus, degree, seed)) = character_sum_spec(&variant) {
        in_range(&variant, degree <= 4096)?;
        let character = PrimeQuadraticCharacter::new(modulus)?;
        let mut state = seed;
        let coefficients = (0..=degree)
            .map(|_| next_u32(&mut state) % modulus)
            .collect::<Vec<_>>();
        let mut recurrence = PrimePolynomialRecurrence::compile(modulus, &coefficients)?;
        for _ in 0..repetitions {
            let census = match backend {
                "horner" => character.polynomial_census_reduced(&coefficients)?,
                "recurrence" => character.polynomial_census_recurrence(&mut recurrence)?,
                _ => anyhow::bail!(unknown_variant(&variant)),
            };
            work += u64::from(modulus);
            checksum = checksum
                .wrapping_add(u64::from(census.positive()))
                .wrapping_add(u64::from(census.negative()) << 21)
                .wrapping_add(u64::from(census.zero()) << 42);
            black_box(census);
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some(backend) = prime_arithmetic_spec(&variant) {
        let mut state = 0xC103_0000_0000_0017_u64;
        let mut operands = [0_u8; 4096];
        for operand in &mut operands {
            *operand = (next_u32(&mut state) % 7) as u8;
        }
        if backend == "gf7" {
            let operands = black_box(&operands);
            let mut value = black_box(1_u8);
            for _ in 0..repetitions {
                for &operand in operands {
                    value = ((u16::from(value) * 3 + u16::from(operand)) % 7) as u8;
                }
                checksum = checksum.wrapping_mul(17).wrapping_add(u64::from(value));
            }
            black_box(value);
        } else {
            let zero = FieldElement::<Prime<7>>::new(0).unwrap();
            let multiplier = FieldElement::<Prime<7>>::new(3).unwrap();
            let mut typed_operands = [zero; 4096];
            for (typed, &raw) in typed_operands.iter_mut().zip(&operands) {
                *typed = FieldElement::new(raw).unwrap();
            }
            let operands = black_box(&typed_operands);
            let mut value = black_box(FieldElement::<Prime<7>>::new(1).unwrap());
            for _ in 0..repetitions {
                for &operand in operands {
                    value = value * multiplier + operand;
                }
                checksum = checksum
                    .wrapping_mul(17)
                    .wrapping_add(u64::from(value.value()));
            }
            black_box(value);
        }
        work = u64::from(repetitions) * operands.len() as u64;
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((backend, term_count)) = selector_spec(&variant) {
        const SLOTS: usize = 5_usize.pow(5);
        anyhow::ensure!(
            term_count > 0 && term_count <= SLOTS,
            "selector takes 1 to {SLOTS} terms"
        );
        let mut dense_coefficients = vec![0_u8; SLOTS];
        let mut sparse_terms = Vec::with_capacity(term_count);
        for term in 0..term_count {
            let index = term * SLOTS / term_count;
            let coefficient = (term % 6 + 1) as u8;
            dense_coefficients[index] = coefficient;
            sparse_terms.push((index as u64, coefficient));
        }
        let dense = DenseSelector::<Prime<7>>::new([4; 5], dense_coefficients).unwrap();
        let sparse = SparseSelector::<Prime<7>>::new([4; 5], sparse_terms).unwrap();
        let mut dense_workspace = dense.workspace();
        let mut sparse_workspace = sparse.workspace();
        let expected = dense.select_nonzero(&mut dense_workspace).unwrap();
        assert_eq!(
            expected,
            sparse.select_nonzero(&mut sparse_workspace).unwrap()
        );
        for _ in 0..repetitions {
            let answer = match backend {
                "dense" => dense.select_nonzero(&mut dense_workspace)?,
                "sparse" => sparse.select_nonzero(&mut sparse_workspace)?,
                _ => anyhow::bail!(unknown_variant(&variant)),
            };
            work += answer.partial_tests;
            let assignment_hash = answer
                .assignment
                .iter()
                .fold(0x9e37_79b9_7f4a_7c15_u64, |hash, &value| {
                    hash.rotate_left(5) ^ u64::from(value)
                });
            checksum = checksum
                .wrapping_add(assignment_hash)
                .wrapping_add(answer.partial_tests);
            black_box(answer);
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((backend, block_size, blocks)) = semantic_anchor_spec(&variant) {
        let verified = semantic_anchor_fixture(block_size, blocks)?;
        for _ in 0..repetitions {
            let candidate = match backend {
                "all" => all_anchor_minimum(&verified).unwrap(),
                "orbit" => verified.anchored_minimum().unwrap().candidate(),
                _ => anyhow::bail!(unknown_variant(&variant)),
            };
            work += 1;
            checksum = checksum
                .wrapping_add(candidate.cost())
                .wrapping_add(candidate.support().rotate_left(17));
            black_box(candidate);
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            verified.cover().subproblem_count(),
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((backend, left, right, density, graph_count, seed)) = hall_spec(&variant) {
        let fixtures = hall_fixtures(backend, left, right, density, graph_count, seed)?;
        let mut dense_workspace = HallWorkspace::new(left, right)?;
        let mut adjacency_workspace = AdjacencyHallWorkspace::new(left, right);
        // CSR validation is a compile-boundary cost, not a per-decision one, so
        // the views are built once exactly as a real caller would.
        let views: Vec<SparseHallView<'_>> = if backend == "csr" {
            fixtures
                .iter()
                .map(|fixture| {
                    SparseHallView::new(left, right, &fixture.offsets, &fixture.neighbors)
                })
                .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };
        for _ in 0..repetitions {
            for (index, fixture) in fixtures.iter().enumerate() {
                let cardinality = match backend {
                    "bitmap" => solve_hall(&fixture.dense, &mut dense_workspace)
                        .unwrap()
                        .cardinality(),
                    "adjacency" => adjacency_workspace.solve(&fixture.adjacency),
                    "csr" => solve_hall_sparse(views[index], &mut dense_workspace)
                        .unwrap()
                        .cardinality(),
                    "auto" => {
                        solve_hall_graph(fixture.auto.as_ref().unwrap(), &mut dense_workspace)
                            .unwrap()
                            .cardinality()
                    }
                    _ => anyhow::bail!(unknown_variant(&variant)),
                };
                assert_eq!(cardinality, left);
                work += 1;
                checksum = checksum.wrapping_add(u64::from(cardinality));
                peak_states = peak_states.max(match fixture.auto_layout {
                    HallLayout::Sparse => 1,
                    _ => 0,
                });
                black_box(cardinality);
            }
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((stage, budget)) = defect_spec(&variant) {
        in_range(&variant, budget <= 19)?;
        let plane = ProjectivePlane::ternary(27).unwrap();
        match stage {
            // The correction-budget diagnostic: the signed-flip reachability
            // question at one budget, over the real line-degree vector of a
            // seated plane and over each of its 757 pencils.  The budget is the
            // parameter that decides how much work the scan performs, and the
            // analysis pipeline only reaches the scan when the correction budget
            // is nonnegative, which no constructible 54-point set achieves, so
            // this is the only workload that exercises it at a chosen budget.
            "flip-scalar" => {
                let state = seeded_maximal_state(&plane, 32);
                let degrees = state.line_degrees().to_vec();
                for _ in 0..repetitions {
                    let reachable = signed_flip_reachability(degrees.iter().copied(), budget);
                    work += degrees.len() as u64;
                    checksum = checksum.wrapping_add(reachable[budget]);
                    black_box(reachable);
                }
            }
            "flip-pencils" => {
                let state = seeded_maximal_state(&plane, 32);
                let degrees = state.line_degrees().to_vec();
                let pencils: Vec<Vec<u8>> = (0..plane.points().len())
                    .map(|index| {
                        plane
                            .incident(index)
                            .unwrap()
                            .iter()
                            .map(|&line| degrees[line as usize])
                            .collect()
                    })
                    .collect();
                for _ in 0..repetitions {
                    for pencil in &pencils {
                        let reachable = signed_flip_reachability(pencil.iter().copied(), budget);
                        work += pencil.len() as u64;
                        checksum = checksum.wrapping_add(reachable[budget]);
                        black_box(reachable);
                    }
                }
            }
            "catalog" => {
                for _ in 0..repetitions {
                    let catalog = Gf27DefectCatalog::new();
                    work += catalog.degree_target_count() as u64;
                    peak_states = peak_states.max(catalog.pair_count() as u64);
                    checksum = checksum
                        .wrapping_add(catalog.degree_target_count() as u64)
                        .wrapping_add(catalog.centered_spectrum_count() as u64);
                    black_box(&catalog);
                }
            }
            "analysis" => {
                // The real terminal workload: one complete 54-point maximal set,
                // whose analysis runs the signed-flip scan once over all 757 line
                // degrees and once per pencil.
                let state = seeded_maximal_state(&plane, GF27_BENCH_TARGET_SIZE);
                for _ in 0..repetitions {
                    let analysis = analyze_fixed_maximal_set(&plane, &state).unwrap();
                    work += 1 + plane.points().len() as u64;
                    checksum = checksum
                        .wrapping_add(u64::from(analysis.local_infeasible_points))
                        .wrapping_add(u64::from(analysis.local_cost_lower_bound))
                        .wrapping_add(u64::from(analysis.scalar_correction_feasible))
                        .wrapping_add(u64::from(analysis.baseline_defect))
                        .wrapping_add(analysis.correction_budget as u64)
                        .wrapping_add(u64::from(analysis.baseline_internal_lines))
                        .wrapping_add(analysis.required_internal_delta as u64);
                    black_box(analysis);
                }
            }
            "search" => {
                let catalog = Gf27DefectCatalog::new();
                let forced = seeded_maximal_points(&plane, 30);
                for _ in 0..repetitions {
                    let result = canonical_maximal_prefix_search(
                        &plane,
                        &catalog,
                        &forced,
                        32,
                        u64::MAX,
                        SearchPruning::DefectCatalog,
                    )
                    .unwrap();
                    work += result.stats.nodes;
                    peak_states = peak_states.max(result.stats.terminal_prefixes);
                    checksum = checksum
                        .wrapping_add(result.stats.terminal_prefixes)
                        .wrapping_add(result.stats.defect_catalog_prunes);
                    black_box(result);
                }
            }
            _ => anyhow::bail!(unknown_variant(&variant)),
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((application, parameters)) = application_spec(&variant) {
        for _ in 0..repetitions {
            match (application, parameters.as_slice()) {
                ("ceph", parameters @ &[levels, ..]) if parameters.len() <= 2 => {
                    let branches = parameters.get(1).copied().unwrap_or(2);
                    let (coordinates, layers, unavailable) = ceph_fanout_fixture(levels, branches)?;
                    let answer = ceph_xor_repair_supports(
                        coordinates,
                        &layers,
                        levels - 1,
                        &unavailable,
                        1 << 34,
                    )?;
                    anyhow::ensure!(
                        Some(answer.supports.len()) == branches.checked_pow(levels as u32),
                        "ceph finds one support for each path through the fan-out"
                    );
                    work += answer.combinations_examined;
                    peak_states = peak_states.max(answer.supports.len() as u64);
                    checksum += answer.supports.len() as u64;
                    black_box(answer);
                }
                ("ceph-zdd", parameters @ &[levels, ..]) if parameters.len() <= 2 => {
                    let branches = parameters.get(1).copied().unwrap_or(2);
                    let (coordinates, layers, unavailable) = ceph_fanout_fixture(levels, branches)?;
                    let answer = ceph_xor_repair_supports_compressed(
                        coordinates,
                        &layers,
                        levels - 1,
                        &unavailable,
                        1 << 24,
                    )?;
                    anyhow::ensure!(
                        Some(answer.support_count) == (branches as u64).checked_pow(levels as u32),
                        "ceph-zdd finds one support for each path through the fan-out"
                    );
                    work += answer.zdd_operations;
                    anyhow::ensure!(!answer.zdd_storage_grew, "ZDD storage grew after setup");
                    peak_states = peak_states.max(u64::from(answer.zdd_nodes));
                    checksum += answer.support_count;
                    black_box(answer);
                }
                ("ceph-reliability", parameters @ &[levels, ..]) if parameters.len() <= 2 => {
                    let branches = parameters.get(1).copied().unwrap_or(2);
                    let (coordinates, layers, unavailable) = ceph_fanout_fixture(levels, branches)?;
                    let mut family = ceph_xor_repair_family(
                        coordinates,
                        &layers,
                        levels - 1,
                        &unavailable,
                        1 << 24,
                    )?;
                    let polynomial = family.reliability_polynomial()?;
                    anyhow::ensure!(
                        polynomial.variable_count() == coordinates - unavailable.len(),
                        "the reliability polynomial has one variable per available coordinate"
                    );
                    work += polynomial.success_counts_by_available.len() as u64;
                    peak_states =
                        peak_states.max(polynomial.success_counts_by_available.len() as u64);
                    checksum += polynomial.variable_count() as u64;
                    black_box(polynomial);
                }
                ("ceph-aggregate", &[levels, branches, demands]) => {
                    let (coordinates, layers, unavailable) = ceph_fanout_fixture(levels, branches)?;
                    let family = ceph_xor_repair_family(
                        coordinates,
                        &layers,
                        levels - 1,
                        &unavailable,
                        1 << 24,
                    )?;
                    let mut resources = vec![0u8; coordinates];
                    resources[levels] = branches as u8;
                    for level in 0..levels {
                        for branch in 0..branches {
                            resources[levels + 1 + branches * level + branch] = branch as u8;
                        }
                    }
                    let leaf_capacity = levels.saturating_mul(demands).div_ceil(branches) as u32;
                    let mut capacities = vec![leaf_capacity; branches];
                    capacities.push(demands as u32);
                    let aggregated = family.aggregate_for_scheduler(
                        &resources,
                        &capacities,
                        demands,
                        1 << 24,
                    )?;
                    peak_states = peak_states.max(aggregated.options.len() as u64);
                    let answer = aggregated.problem.solve_adaptive()?;
                    anyhow::ensure!(
                        answer.repaired_count() == demands,
                        "ceph-aggregate repairs every demand"
                    );
                    work += answer.transitions_examined;
                    checksum += answer.repaired_count() as u64;
                    black_box((aggregated, answer));
                }
                ("azure", &[demands, capacity]) => {
                    let capacities = black_box([capacity as u32; 9]);
                    let answer = azure_lrc_12_2_2_counted(&capacities, black_box(demands));
                    work += answer.totals_checked;
                    checksum += answer.repaired_count;
                    black_box(answer);
                }
                ("rdag", &[width, layers]) => {
                    let tasks = repair_dag_fixture(width, layers)?;
                    let answer = schedule_repair_dag(&vec![1u16; width], &tasks, 1 << 28)?;
                    anyhow::ensure!(
                        usize::from(answer.slots) == layers,
                        "rdag schedules one layer per slot"
                    );
                    work += answer.states_examined;
                    checksum += u64::from(answer.slots);
                    black_box(answer);
                }
                ("qc", parameters @ &[lift, size, ..]) if parameters.len() <= 3 => {
                    let maximum_odd_checks = parameters.get(2).copied().unwrap_or(0);
                    let code =
                        QcLdpcCode::new(2, 2, lift, vec![Some(0), Some(0), Some(0), Some(1)])?;
                    let answer = code.search_trapping_set(size, maximum_odd_checks, 1 << 32)?;
                    work += answer.candidates_examined;
                    checksum += answer.answer.is_some() as u64;
                    black_box(answer);
                }
                ("vector", &[nodes, subpacketization]) => {
                    let (generator, owners, target) =
                        vector_repair_fixture(nodes, subpacketization)?;
                    let answer = minimum_node_span_repair::<Prime<2>>(
                        &generator,
                        &owners,
                        &target,
                        1 << 16,
                    )?
                    .ok_or_else(|| anyhow::anyhow!("the vector fixture has no repair"))?;
                    anyhow::ensure!(answer.node_cost == 4, "the vector repair costs 4 nodes");
                    work += answer.transitions;
                    peak_states = peak_states.max(answer.generated_spans as u64);
                    checksum += u64::from(answer.node_cost);
                    black_box(answer);
                }
                ("gpu", &[shards, data_shards, failures]) => {
                    let shard_nodes: Vec<_> = (0..shards).map(|node| node as u16).collect();
                    let node_racks: Vec<_> = (0..shards).map(|node| (node / 8) as u16).collect();
                    let failed_shards: Vec<_> = (0..failures).collect();
                    let replacement_nodes: Vec<_> = (0..failures).map(|node| node as u16).collect();
                    let mut capacities = vec![failures as u32; shards + 2];
                    capacities[shards] = (data_shards * failures) as u32;
                    capacities[shards + 1] = (data_shards * failures) as u32;
                    let problem = gpu_checkpoint_mds_recovery(
                        data_shards,
                        &shard_nodes,
                        &node_racks,
                        &failed_shards,
                        &replacement_nodes,
                        &capacities,
                        1 << 24,
                    )?;
                    let answer = problem.solve_adaptive()?;
                    anyhow::ensure!(
                        answer.repaired_count() == failures,
                        "gpu repairs every failure"
                    );
                    work += answer.transitions_examined;
                    peak_states = peak_states.max(answer.peak_pareto_states as u64);
                    checksum += answer.repaired_count() as u64;
                    black_box(answer);
                }
                ("gpu-compiled", &[shards, data_shards, failures]) => {
                    let shard_nodes: Vec<_> = (0..shards).map(|node| node as u16).collect();
                    let node_racks: Vec<_> = (0..shards).map(|node| (node / 8) as u16).collect();
                    let failed_shards: Vec<_> = (0..failures).collect();
                    let replacement_nodes = vec![0u16; failures];
                    let node_capacities = vec![failures as u32; shards];
                    let answer = gpu_checkpoint_mds_same_rack_recovery(
                        data_shards,
                        &shard_nodes,
                        &node_racks,
                        &failed_shards,
                        &replacement_nodes,
                        GpuCheckpointCapacities {
                            nodes: &node_capacities,
                            same_rack: (data_shards * failures) as u32,
                            cross_rack: (data_shards * failures) as u32,
                        },
                    )?
                    .ok_or_else(|| anyhow::anyhow!("the gpu-compiled fixture has no recovery"))?;
                    anyhow::ensure!(
                        answer.failure_count as usize == failures
                            && answer.data_shards as usize == data_shards
                            && answer.helper_shards.len() == failures * data_shards,
                        "the gpu-compiled recovery reads each failure's data shards"
                    );
                    work += answer.assignments;
                    checksum += u64::from(answer.failure_count);
                    black_box(answer);
                }
                _ => anyhow::bail!(unknown_variant(&variant)),
            }
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((backend, dimension)) = jin_fu_hamming_spec(&variant) {
        let functional_dual_basis = gf4_hamming_dual_basis(dimension)?;
        let block_count = functional_dual_basis.cols();
        let profile = compile_binary_rank_one::<Gf4>(&[1, 2, 3], 0, 16).unwrap();
        let inner_dual = profile.inner_dual().unwrap();
        let (ordinary, target) = profile.cost_tables::<Gf4>().unwrap();
        let expected_nonzero = 4u32.pow((dimension - 1) as u32) - 1;
        let mut warm_cache =
            RankOneProbeCache::<Gf4>::new(&ordinary, &target, block_count, 0, inner_dual.cost)
                .unwrap();
        for _ in 0..repetitions {
            match backend {
                "rust" => {
                    let answer = confinement_by_generators_field::<Gf4>(
                        &functional_dual_basis,
                        block_count,
                        &ordinary,
                        &target,
                        0,
                        inner_dual.cost,
                    )
                    .unwrap();
                    anyhow::ensure!(
                        answer.cost == 5,
                        "jin-fu-hamming did not find the expected costs"
                    );
                    anyhow::ensure!(
                        answer.nonzero_cost == Some(expected_nonzero),
                        "jin-fu-hamming did not find the expected costs"
                    );
                    work += answer.transitions;
                    checksum += u64::from(answer.cost);
                    black_box(answer);
                }
                "certificate" => {
                    let answer = certify_rank_one_transfer_by_generators_field::<Gf4>(
                        &functional_dual_basis,
                        block_count,
                        &ordinary,
                        &target,
                        0,
                        inner_dual.cost,
                        4,
                    )
                    .unwrap();
                    anyhow::ensure!(
                        answer.transfers_completely,
                        "jin-fu-hamming transfer is incomplete"
                    );
                    work += answer.candidates_examined;
                    checksum += 5;
                    black_box(answer);
                }
                "cache-cold" => {
                    let mut cache = RankOneProbeCache::<Gf4>::new(
                        &ordinary,
                        &target,
                        block_count,
                        0,
                        inner_dual.cost,
                    )
                    .unwrap();
                    let answer = cache.context_cost_cached(&functional_dual_basis).unwrap();
                    anyhow::ensure!(
                        answer.cost == 5,
                        "jin-fu-hamming did not find the expected costs"
                    );
                    work += answer.work.outer_vectors;
                    peak_states = peak_states.max(cache.cached_probe_count() as u64);
                    checksum += u64::from(answer.cost);
                    black_box(answer);
                }
                "cache-warm" => {
                    let answer = warm_cache
                        .context_cost_cached(&functional_dual_basis)
                        .unwrap();
                    anyhow::ensure!(
                        answer.cost == 5,
                        "jin-fu-hamming did not find the expected costs"
                    );
                    work += answer.work.outer_vectors;
                    peak_states = peak_states.max(warm_cache.cached_probe_count() as u64);
                    checksum += u64::from(answer.cost);
                    black_box(answer);
                }
                "auto-one" | "auto-zero-budget" => {
                    let mut cache = RankOneProbeCache::<Gf4>::new(
                        &ordinary,
                        &target,
                        block_count,
                        0,
                        inner_dual.cost,
                    )
                    .unwrap();
                    let answer = cache
                        .context_cost_planned(
                            &functional_dual_basis,
                            ContextStrategy::Auto {
                                expected_queries: 1,
                                memory_budget_bytes: if backend == "auto-one" {
                                    usize::MAX
                                } else {
                                    0
                                },
                            },
                        )
                        .unwrap();
                    anyhow::ensure!(
                        answer.result.cost == 5,
                        "jin-fu-hamming did not find the expected costs"
                    );
                    work += answer
                        .result
                        .work
                        .outer_vectors
                        .max(answer.result.work.generator_candidates);
                    peak_states = peak_states.max(cache.cached_probe_count() as u64);
                    checksum += u64::from(answer.result.cost);
                    black_box(answer);
                }
                _ => anyhow::bail!(unknown_variant(&variant)),
            }
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if JIN_FU_VARIANTS.contains(&variant.as_str()) {
        let functional_dual_basis = jin_fu_outer_dual_basis();
        let profile = compile_binary_rank_one::<Gf4>(&[1, 2, 3], 0, 16).unwrap();
        let inner_dual = profile.inner_dual().unwrap();
        let (ordinary, target) = profile.cost_tables::<Gf4>().unwrap();
        let mut warm_cache =
            RankOneProbeCache::<Gf4>::new(&ordinary, &target, 43, 0, inner_dual.cost).unwrap();
        for _ in 0..repetitions {
            match variant.as_str() {
                "jin-fu:rust" => {
                    let answer = confinement_by_generators_field::<Gf4>(
                        &functional_dual_basis,
                        43,
                        &ordinary,
                        &target,
                        0,
                        inner_dual.cost,
                    )
                    .unwrap();
                    assert_eq!(answer.cost, 5);
                    assert_eq!(answer.nonzero_cost, Some(26));
                    work += answer.transitions;
                    checksum += u64::from(answer.cost);
                    black_box(answer);
                }
                "jin-fu:certificate" => {
                    let answer = certify_rank_one_transfer_by_generators_field::<Gf4>(
                        &functional_dual_basis,
                        43,
                        &ordinary,
                        &target,
                        0,
                        inner_dual.cost,
                        4,
                    )
                    .unwrap();
                    assert!(answer.transfers_completely);
                    work += answer.candidates_examined;
                    checksum += 5;
                    black_box(answer);
                }
                "jin-fu:cache-cold" => {
                    let mut cache =
                        RankOneProbeCache::<Gf4>::new(&ordinary, &target, 43, 0, inner_dual.cost)
                            .unwrap();
                    let answer = cache.context_cost_cached(&functional_dual_basis).unwrap();
                    assert_eq!(answer.cost, 5);
                    work += answer.work.outer_vectors;
                    peak_states = peak_states.max(cache.cached_probe_count() as u64);
                    checksum += u64::from(answer.cost);
                    black_box(answer);
                }
                "jin-fu:cache-warm" => {
                    let answer = warm_cache
                        .context_cost_cached(&functional_dual_basis)
                        .unwrap();
                    assert_eq!(answer.cost, 5);
                    work += answer.work.outer_vectors;
                    peak_states = peak_states.max(warm_cache.cached_probe_count() as u64);
                    checksum += u64::from(answer.cost);
                    black_box(answer);
                }
                "jin-fu:auto-one" | "jin-fu:auto-zero-budget" => {
                    let mut cache =
                        RankOneProbeCache::<Gf4>::new(&ordinary, &target, 43, 0, inner_dual.cost)
                            .unwrap();
                    let answer = cache
                        .context_cost_planned(
                            &functional_dual_basis,
                            ContextStrategy::Auto {
                                expected_queries: 1,
                                memory_budget_bytes: if variant == "jin-fu:auto-one" {
                                    usize::MAX
                                } else {
                                    0
                                },
                            },
                        )
                        .unwrap();
                    assert_eq!(answer.result.cost, 5);
                    work += answer
                        .result
                        .work
                        .outer_vectors
                        .max(answer.result.work.generator_candidates);
                    peak_states = peak_states.max(cache.cached_probe_count() as u64);
                    checksum += u64::from(answer.result.cost);
                    black_box(answer);
                }
                _ => anyhow::bail!(unknown_variant(&variant)),
            }
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((backend, depth, fanout)) = transfer_tower_spec(&variant) {
        in_range(
            &variant,
            (1..=16).contains(&depth) && (1..=16).contains(&fanout),
        )?;
        let normalization = Matrix::new::<2>(2, 2, vec![1, 0, 0, 1])?;
        let profile =
            compile_binary_target_subspace::<Gf4>(&[1, 2, 1, 2], &[0, 1], &normalization, 256, 16)?;
        let (ordinary, target) = profile.cost_tables::<Gf4>()?;
        let levels = (0..depth)
            .map(|_| TowerLevel {
                outer_blocks: (0..fanout)
                    .map(|_| Matrix::new_field::<Gf4>(1, 1, vec![1]).unwrap())
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
                target_block: 0,
            })
            .collect::<Vec<_>>();
        let tower = CompositionTower::compile_field::<Gf4>(&ordinary, &target, &levels)?;
        let label = Matrix::new_field::<Gf4>(1, 2, vec![0, 0])?;
        for _ in 0..repetitions {
            if backend == "rust-stream" {
                let mut visited = 0u64;
                let mut replay_checksum = 0u64;
                let answer = tower
                    .replay_target_witness_field::<Gf4>(&label, 1 << 30, |visit| {
                        visited += 1;
                        replay_checksum = replay_checksum
                            .wrapping_mul(0x9E37_79B1)
                            .wrapping_add(u64::from(visit.cost))
                            .wrapping_add(visit.level_from_base as u64)
                            .wrapping_add(visit.child_count as u64)
                            .wrapping_add(u64::from(visit.target_normalized))
                            .wrapping_add(
                                visit
                                    .label_data
                                    .iter()
                                    .fold(0u64, |sum, &entry| sum + u64::from(entry)),
                            );
                    })?
                    .ok_or_else(|| anyhow::anyhow!("transfer-tower found no witness"))?;
                assert_eq!(visited, answer.witness_nodes);
                work += visited;
                peak_states = peak_states.max(visited);
                checksum = checksum.wrapping_add(replay_checksum);
                black_box(answer);
            } else {
                let answer = tower
                    .answer_target_field::<Gf4>(&label, 1 << 30)?
                    .ok_or_else(|| anyhow::anyhow!("transfer-tower found no answer"))?;
                work += answer.witness_nodes;
                peak_states = peak_states.max(answer.witness_nodes);
                checksum = checksum.wrapping_add(u64::from(answer.cost));
                black_box(answer);
            }
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((family_count, option_count, width, seed)) = orbit_grid_spec(&variant) {
        in_range(
            &variant,
            family_count <= 16384 && (1..=64).contains(&option_count) && (1..=64).contains(&width),
        )?;
        let family_sizes = vec![option_count; family_count];
        let (families, target) = orbit_problem_with(&family_sizes, width, seed);
        for _ in 0..repetitions {
            let answer = ternary_orbit_syndrome_search(&families, &target, &[])?;
            work += answer.states_examined;
            peak_states = peak_states
                .max(answer.correlated_suffix_states)
                .max(u64::from(answer.memo_states));
            checksum = checksum.wrapping_add(answer.feasible() as u64);
            black_box(answer);
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((backend, resources, capacity, demands)) =
        heterogeneous_scheduler_grid_spec(&variant)
    {
        in_range(
            &variant,
            (2..=64).contains(&resources) && capacity <= 65535 && demands <= 10000,
        )?;
        let problem = heterogeneous_scheduler_problem_with(resources, capacity, demands)?;
        let planner_dense = problem.recommended_backend() == WeightedSchedulerBackend::DenseLattice;
        #[cfg(feature = "parallel")]
        let parallel_pool = backend.strip_prefix("parallel-").map(|threads| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads.parse::<usize>().expect("invalid thread count"))
                .build()
                .unwrap()
        });
        for _ in 0..repetitions {
            let answer = if backend == "adaptive" {
                problem.solve_adaptive()?
            } else if backend.starts_with("parallel-") {
                #[cfg(feature = "parallel")]
                {
                    parallel_pool
                        .as_ref()
                        .expect("parallel pool was compiled")
                        .install(|| problem.solve_adaptive_parallel())?
                }
                #[cfg(not(feature = "parallel"))]
                anyhow::bail!("this variant needs a build with the parallel feature")
            } else {
                anyhow::bail!(unknown_variant(&variant))
            };
            work += answer.transitions_examined;
            peak_states = peak_states.max(u64::from(answer.peak_pareto_states));
            checksum = checksum.wrapping_add(answer.repaired_count() as u64);
            black_box(answer);
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum},\"planner_dense\":{planner_dense}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((backend, resources, capacity, demands, options, seed)) =
        graded_scheduler_grid_spec(&variant)
    {
        in_range(
            &variant,
            (4..=64).contains(&resources)
                && capacity <= 65535
                && demands <= 10000
                && (1..=64).contains(&options),
        )?;
        let certified = backend.starts_with("graded-");
        let streaming = backend.starts_with("graded-stream");
        let problem = if streaming {
            anyhow::ensure!(
                resources == 4,
                "the streaming backends of scheduler-graded-grid take exactly 4 resources"
            );
            graded_scheduler_problem_streaming_4(capacity, demands, options, seed)?
        } else {
            graded_scheduler_problem_with(resources, capacity, demands, options, seed, certified)?
        };
        let planner_dense = problem.recommended_backend() == WeightedSchedulerBackend::DenseLattice;
        let mut workspace = WeightedRepairWorkspace::new();
        #[cfg(feature = "parallel")]
        let parallel_pool = backend
            .strip_prefix("graded-parallel-")
            .or_else(|| backend.strip_prefix("graded-stream-parallel-"))
            .map(|threads| {
                rayon::ThreadPoolBuilder::new()
                    .num_threads(threads.parse::<usize>().expect("invalid thread count"))
                    .build()
                    .unwrap()
            });
        for _ in 0..repetitions {
            let answer = match backend {
                "flat" | "graded-flat" => problem.solve()?,
                "dense" | "graded-dense" => problem.solve_dense_lattice()?,
                "adaptive" | "graded-adaptive" => problem.solve_adaptive()?,
                "graded-stream" => problem.solve_adaptive_with_workspace(&mut workspace)?,
                "graded-dense-workspace" => {
                    problem.solve_dense_lattice_with_workspace(&mut workspace)?
                }
                "graded-adaptive-workspace" => {
                    problem.solve_adaptive_with_workspace(&mut workspace)?
                }
                backend
                    if backend.starts_with("graded-parallel-")
                        || backend.starts_with("graded-stream-parallel-") =>
                {
                    #[cfg(feature = "parallel")]
                    {
                        parallel_pool
                            .as_ref()
                            .expect("parallel pool was compiled")
                            .install(|| {
                                problem.solve_adaptive_parallel_with_workspace(&mut workspace)
                            })?
                    }
                    #[cfg(not(feature = "parallel"))]
                    anyhow::bail!("this variant needs a build with the parallel feature")
                }
                _ => anyhow::bail!(unknown_variant(&variant)),
            };
            work += answer.transitions_examined;
            peak_states = peak_states.max(u64::from(answer.peak_pareto_states));
            checksum = checksum.wrapping_add(answer.repaired_count() as u64);
            black_box(answer);
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum},\"planner_dense\":{planner_dense},\"graded\":{certified}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if let Some((backend, resources, capacity, demands, options, seed)) =
        scheduler_grid_spec(&variant)
    {
        in_range(
            &variant,
            (2..=64).contains(&resources)
                && capacity <= 65535
                && demands <= 10000
                && (1..=64).contains(&options),
        )?;
        let problem = scheduler_problem_with(resources, capacity, demands, options, seed)?;
        let planner_dense = problem.recommended_backend() == WeightedSchedulerBackend::DenseLattice;
        let mut workspace = WeightedRepairWorkspace::new();
        #[cfg(feature = "parallel")]
        let parallel_pool = backend.strip_prefix("parallel-workspace-").map(|threads| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads.parse::<usize>().expect("invalid thread count"))
                .build()
                .unwrap()
        });
        for _ in 0..repetitions {
            let answer = match backend {
                "flat" => problem.solve()?,
                "flat-workspace" => problem.solve_sparse_with_workspace(&mut workspace)?,
                "dense" => problem.solve_dense_lattice()?,
                "adaptive" => problem.solve_adaptive()?,
                backend if backend.starts_with("parallel-workspace-") => {
                    #[cfg(feature = "parallel")]
                    {
                        parallel_pool
                            .as_ref()
                            .expect("parallel pool was compiled")
                            .install(|| {
                                problem.solve_sparse_parallel_with_workspace(&mut workspace)
                            })?
                    }
                    #[cfg(not(feature = "parallel"))]
                    anyhow::bail!("this variant needs a build with the parallel feature")
                }
                _ => anyhow::bail!(unknown_variant(&variant)),
            };
            work += answer.transitions_examined;
            peak_states = peak_states.max(u64::from(answer.peak_pareto_states));
            checksum = checksum.wrapping_add(answer.repaired_count() as u64);
            black_box(answer);
        }
        let elapsed_ns = started.elapsed().as_nanos();
        print_record!(
            "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum},\"planner_dense\":{planner_dense}}}",
            peak_rss_kib()
        );
        return Ok(());
    }
    if SCHEDULER_VARIANTS.contains(&variant.as_str()) {
        let small = variant.ends_with("-small");
        let problem = scheduler_problem(small);
        for _ in 0..repetitions {
            let answer = if variant.starts_with("scheduler-flat") {
                problem.solve().unwrap()
            } else if variant.starts_with("scheduler-dense-unpacked") {
                problem.solve_dense_lattice_unpacked().unwrap()
            } else if variant.starts_with("scheduler-dense-wide") {
                problem.solve_dense_lattice_wide().unwrap()
            } else if variant.starts_with("scheduler-dense") {
                problem.solve_dense_lattice().unwrap()
            } else {
                problem.solve_mixed_radix().unwrap()
            };
            work += answer.transitions_examined;
            peak_states = peak_states.max(u64::from(answer.peak_pareto_states));
            checksum = checksum.wrapping_add(answer.repaired_count() as u64);
            black_box(answer);
        }
    } else if ORBIT_VARIANTS.contains(&variant.as_str()) {
        let (families, target) = if variant.starts_with("orbit-split") {
            orbit_problem_with(&[2, 2, 2, 2, 2, 2, 64], 12, 0xA17E_5A17)
        } else {
            orbit_problem()
        };
        for _ in 0..repetitions {
            if variant.starts_with("orbit-meet") || variant.starts_with("orbit-split") {
                let answer = if variant == "orbit-meet" || variant == "orbit-split-balanced" {
                    ternary_orbit_syndrome_meet_in_middle(&families, &target, &[]).unwrap()
                } else if variant == "orbit-split-count" {
                    ternary_orbit_syndrome_meet_in_middle_count_split(&families, &target, &[])
                        .unwrap()
                } else {
                    ternary_orbit_syndrome_meet_in_middle_unreserved(&families, &target, &[])
                        .unwrap()
                };
                work += answer.left_assignments + answer.right_assignments;
                peak_states = peak_states.max(u64::from(answer.unique_right_states));
                checksum = checksum.wrapping_add(answer.feasible() as u64);
                black_box(answer);
                continue;
            }
            let answer = if variant == "orbit-coordinate" {
                ternary_orbit_syndrome_search(&families, &target, &[]).unwrap()
            } else {
                ternary_orbit_syndrome_search_correlated(&families, &target, &[], 100_000).unwrap()
            };
            work += answer.states_examined;
            peak_states = peak_states
                .max(answer.correlated_suffix_states)
                .max(u64::from(answer.memo_states));
            checksum = checksum.wrapping_add(answer.feasible() as u64);
            black_box(answer);
        }
    } else {
        anyhow::bail!(unknown_variant(&variant))
    }
    let elapsed_ns = started.elapsed().as_nanos();
    print_record!(
        "{{\"variant\":\"{variant}\",\"repetitions\":{repetitions},\"elapsed_ns\":{elapsed_ns},\"work\":{work},\"peak_states\":{peak_states},\"peak_rss_kib\":{},\"checksum\":{checksum}}}",
        peak_rss_kib()
    );
    Ok(())
}

/// The fixed-instance scheduler variants.
const SCHEDULER_VARIANTS: [&str; 8] = [
    "scheduler-flat",
    "scheduler-mixed",
    "scheduler-dense",
    "scheduler-dense-unpacked",
    "scheduler-dense-wide",
    "scheduler-flat-small",
    "scheduler-mixed-small",
    "scheduler-dense-small",
];
/// The fixed-instance orbit-syndrome variants.
const ORBIT_VARIANTS: [&str; 6] = [
    "orbit-coordinate",
    "orbit-correlated",
    "orbit-meet",
    "orbit-meet-unreserved",
    "orbit-split-count",
    "orbit-split-balanced",
];
/// The fixed-instance Jin-Fu transfer variants.
const JIN_FU_VARIANTS: [&str; 6] = [
    "jin-fu:rust",
    "jin-fu:certificate",
    "jin-fu:cache-cold",
    "jin-fu:cache-warm",
    "jin-fu:auto-one",
    "jin-fu:auto-zero-budget",
];

/// Every variant named in full.
fn named_variants() -> impl Iterator<Item = &'static str> {
    SCHEDULER_VARIANTS
        .into_iter()
        .chain(ORBIT_VARIANTS)
        .chain(JIN_FU_VARIANTS)
}

/// A family of variants written `<name>:<backend>:<parameters>`.
struct Family {
    name: &'static str,
    /// The backends the family runs. A backend ending in `<threads>` takes a
    /// positive thread count in its place.
    backends: &'static [&'static str],
    /// The fields after the backend, empty when there are none.
    parameters: &'static str,
    /// The ranges of the parameters that the family checks before it builds
    /// its fixtures, empty when it states none.
    ranges: &'static str,
}

impl Family {
    fn accepts(&self, backend: &str) -> bool {
        self.backends
            .iter()
            .any(|known| match known.strip_suffix("<threads>") {
                Some(prefix) => backend
                    .strip_prefix(prefix)
                    .and_then(|threads| threads.parse::<usize>().ok())
                    .is_some_and(|threads| threads > 0),
                None => *known == backend,
            })
    }

    fn form(&self) -> String {
        match self.parameters {
            "" => format!("{}:<backend>", self.name),
            parameters => format!("{}:<backend>:{parameters}", self.name),
        }
    }
}

/// The families of variants with parameters. Each backend listed here has
/// its own workload in [`run`].
const FAMILIES: [Family; 17] = [
    Family {
        name: "application",
        backends: &[
            "ceph",
            "ceph-zdd",
            "ceph-reliability",
            "ceph-aggregate",
            "azure",
            "rdag",
            "qc",
            "vector",
            "gpu",
            "gpu-compiled",
        ],
        parameters: "rust:<parameters>",
        ranges: "",
    },
    Family {
        name: "character-sum",
        backends: &["horner", "recurrence"],
        parameters: "<modulus>:<degree>:<seed>",
        ranges: "a degree of at most 4096",
    },
    Family {
        name: "defect",
        backends: &[
            "flip-scalar",
            "flip-pencils",
            "catalog",
            "analysis",
            "search",
        ],
        parameters: "[<budget>]",
        ranges: "a budget of at most 19",
    },
    Family {
        name: "hall",
        backends: &["bitmap", "adjacency", "csr", "auto"],
        parameters: "<left>:<right>:<density-per-mille>:<graphs>:<seed>",
        ranges: "",
    },
    Family {
        name: "integer-moment",
        backends: &["envelope", "flat"],
        parameters: "<degree>:<sum>:<square-sum>:<minimum>:<maximum>",
        ranges: "a degree of 1 to 4096",
    },
    Family {
        name: "jin-fu-hamming",
        backends: &[
            "rust",
            "certificate",
            "cache-cold",
            "cache-warm",
            "auto-one",
            "auto-zero-budget",
        ],
        parameters: "<dimension>",
        ranges: "",
    },
    Family {
        name: "linear-span",
        backends: &["gray", "bz", "auto", "recompute"],
        parameters: "<rank>:<coordinates>:<seed>",
        ranges: "",
    },
    Family {
        name: "orbit-grid",
        backends: &["rust"],
        parameters: "<families>:<options>:<width>:<seed>",
        ranges: "at most 16384 families, 1 to 64 options and a width of 1 to 64",
    },
    Family {
        name: "prime-arithmetic",
        backends: &["gf7", "gf7-typed"],
        parameters: "",
        ranges: "",
    },
    Family {
        name: "projective-action",
        backends: &[
            "legacy",
            "flat",
            "binary-flat",
            "binary-flat-sparse-fixture",
            "binary-sparse",
            "binary-lane",
        ],
        parameters: "<points>",
        ranges: "",
    },
    Family {
        name: "root-execution",
        backends: &["direct", "generic"],
        parameters: "<roots>:<rounds>:<seed>",
        ranges: "at most 67108864 roots",
    },
    Family {
        name: "scheduler-graded-grid",
        backends: &[
            "flat",
            "graded-flat",
            "dense",
            "graded-dense",
            "adaptive",
            "graded-adaptive",
            "graded-stream",
            "graded-dense-workspace",
            "graded-adaptive-workspace",
            "graded-parallel-<threads>",
            "graded-stream-parallel-<threads>",
        ],
        parameters: "<resources>:<capacity>:<demands>:<options>:<seed>",
        ranges: "4 to 64 resources, a capacity of at most 65535, at most 10000 demands and 1 to 64 options",
    },
    Family {
        name: "scheduler-grid",
        backends: &[
            "flat",
            "flat-workspace",
            "dense",
            "adaptive",
            "parallel-workspace-<threads>",
        ],
        parameters: "<resources>:<capacity>:<demands>:<options>:<seed>",
        ranges: "2 to 64 resources, a capacity of at most 65535, at most 10000 demands and 1 to 64 options",
    },
    Family {
        name: "scheduler-heterogeneous-grid",
        backends: &["adaptive", "parallel-<threads>"],
        parameters: "<resources>:<capacity>:<demands>",
        ranges: "2 to 64 resources, a capacity of at most 65535 and at most 10000 demands",
    },
    Family {
        name: "selector",
        backends: &["dense", "sparse"],
        parameters: "<terms>",
        ranges: "",
    },
    Family {
        name: "semantic-anchor",
        backends: &["all", "orbit"],
        parameters: "<block-size>:<blocks>",
        ranges: "",
    },
    Family {
        name: "transfer-tower",
        backends: &["rust", "rust-stream"],
        parameters: "<depth>:<fanout>",
        ranges: "a depth of 1 to 16 and a fanout of 1 to 16",
    },
];

/// The family a variant names in its first field, if it has parameters.
fn family_of(variant: &str) -> Option<&'static Family> {
    let name = variant.split(':').next()?;
    FAMILIES.iter().find(|family| family.name == name)
}

/// Refuse a variant of a family with parameters whose backend that family
/// does not run, before any of its fixtures is built.
fn check_backend(variant: &str) -> anyhow::Result<()> {
    let Some(family) = family_of(variant) else {
        return Ok(());
    };
    let backend = variant.split(':').nth(1).unwrap_or("");
    anyhow::ensure!(
        family.accepts(backend),
        "unknown backend `{backend}` for `{}`; its backends are {}",
        family.name,
        family.backends.join(", ")
    );
    Ok(())
}

/// Refuse a variant of a family with parameters unless `holds`, which says
/// that its parameters are within the family's stated ranges.
fn in_range(variant: &str, holds: bool) -> anyhow::Result<()> {
    let family = family_of(variant).expect("a variant with parameters names its family");
    anyhow::ensure!(
        holds,
        "benchmark variant `{variant}` is out of range; {} takes {}",
        family.name,
        family.ranges
    );
    Ok(())
}

/// The error of a variant that no workload has.
fn unknown_variant(variant: &str) -> String {
    if let Some(family) = family_of(variant) {
        return format!(
            "malformed benchmark variant `{variant}`; write {}",
            family.form()
        );
    }
    let named: Vec<&str> = named_variants().collect();
    let families: Vec<&str> = FAMILIES.iter().map(|family| family.name).collect();
    format!(
        "unknown benchmark variant `{variant}`; the variants are {}, and those that start \
         with {} followed by `:` and their parameters",
        named.join(", "),
        families.join(", ")
    )
}

#[cfg(test)]
#[path = "bench_kernels/tests.rs"]
mod tests;
