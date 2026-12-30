//! Bounded include/exclude optimality proofs for resource-choice schedules.
//!
//! Each branch partitions one original option into inclusion and exclusion.
//! Inclusion consumes its resources and removes the whole demand; exclusion
//! removes only that option. Exact integer Lagrangian bounds close the leaves.
//! An incomplete producer result carries no optimality authority.

use crate::scheduler_bound::{BoundChoice, DUAL_DENOMINATOR, MAX_DUAL_MULTIPLIER_SUM};

const DEMANDS: usize = 64;
const RESOURCES: usize = 8;
const BRANCH: u8 = 1;
const LEAF: u8 = 2;
const INFEASIBLE: u8 = 3;

/// A refusal at the source, proof or workspace boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartitionError {
    /// The source exceeds 64 demands, 64 options per demand or 8 resources.
    SourceLimit,
    /// A source option has the wrong resource width or a demand is empty.
    MalformedSource,
    /// The proof belongs to another ordered source instance.
    SourceMismatch,
    /// The assignment is repeated, unknown or exceeds a source capacity.
    InvalidAssignment,
    /// The tree, branch choice or exhaustive child coverage is invalid.
    InvalidPartition,
    /// A leaf price vector is invalid or its integer bound does not close.
    InvalidLeaf,
    /// A declared workspace, depth or proof byte limit is exceeded.
    Limit,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Load([u32; RESOURCES]);
const _: () = assert!(size_of::<Load>() == 32 && align_of::<Load>() == 4);

/// An admitted source with stable original demand and option identifiers.
pub struct PartitionSource {
    loads: Vec<Load>,
    offsets: [u16; DEMANDS],
    counts: [u8; DEMANDS],
    capacities: [u32; RESOURCES],
    demands: usize,
    width: usize,
    fingerprint: [u8; 32],
}

impl PartitionSource {
    /// Compile once, outside the producer and checker loops.
    pub fn new(capacities: &[u32], families: &[Vec<Vec<u32>>]) -> Result<Self, PartitionError> {
        if capacities.len() > RESOURCES || families.len() > DEMANDS {
            return Err(PartitionError::SourceLimit);
        }
        for options in families {
            if options.len() > 64 {
                return Err(PartitionError::SourceLimit);
            }
            if options.is_empty()
                || options
                    .iter()
                    .any(|option| option.len() != capacities.len())
            {
                return Err(PartitionError::MalformedSource);
            }
        }
        let mut result = Self {
            loads: Vec::with_capacity(families.iter().map(Vec::len).sum()),
            offsets: [0; DEMANDS],
            counts: [0; DEMANDS],
            capacities: [0; RESOURCES],
            demands: families.len(),
            width: capacities.len(),
            fingerprint: [0; 32],
        };
        let mut hash = blake3::Hasher::new();
        hash.update(b"resource-choice-partition-v1");
        hash.update(&(capacities.len() as u32).to_le_bytes());
        hash.update(&(families.len() as u32).to_le_bytes());
        for (r, &capacity) in capacities.iter().enumerate() {
            result.capacities[r] = capacity;
            hash.update(&capacity.to_le_bytes());
        }
        for (d, options) in families.iter().enumerate() {
            if options.len() > 64 {
                return Err(PartitionError::SourceLimit);
            }
            if options.is_empty() {
                return Err(PartitionError::MalformedSource);
            }
            result.offsets[d] = result.loads.len() as u16;
            result.counts[d] = options.len() as u8;
            hash.update(&(options.len() as u32).to_le_bytes());
            for option in options {
                if option.len() != capacities.len() {
                    return Err(PartitionError::MalformedSource);
                }
                let mut load = Load::default();
                for (r, &value) in option.iter().enumerate() {
                    load.0[r] = value;
                    hash.update(&value.to_le_bytes());
                }
                result.loads.push(load);
            }
        }
        result.fingerprint = *hash.finalize().as_bytes();
        Ok(result)
    }

    /// Ordered source identity, including all capacities and load values.
    pub fn fingerprint(&self) -> [u8; 32] {
        self.fingerprint
    }

    #[inline(always)]
    fn initialize(&self, state: &mut State) {
        for (d, mask) in state.allowed.iter_mut().enumerate() {
            *mask = if d >= self.demands {
                0
            } else if self.counts[d] == 64 {
                u64::MAX
            } else {
                (1_u64 << self.counts[d]) - 1
            };
        }
        state.capacity = self.capacities;
        state.fixed = 0;
        state.depth = 0;
        state.infeasible = 0;
    }

    fn assignment(&self, choices: &[BoundChoice]) -> Result<u32, PartitionError> {
        let mut seen = 0_u64;
        let mut totals = [0_u64; RESOURCES];
        for choice in choices {
            let d = choice.demand as usize;
            let o = choice.option as usize;
            if d >= self.demands || o >= self.counts[d] as usize || seen & (1 << d) != 0 {
                return Err(PartitionError::InvalidAssignment);
            }
            seen |= 1 << d;
            let load = &self.loads[self.offsets[d] as usize + o].0;
            for r in 0..RESOURCES {
                totals[r] += u64::from(load[r]);
            }
        }
        if (0..RESOURCES).any(|r| totals[r] > u64::from(self.capacities[r])) {
            return Err(PartitionError::InvalidAssignment);
        }
        Ok(choices.len() as u32)
    }
}

/// A proof record. Kind 1 branches, kind 2 has prices, kind 3 is infeasible.
/// Root side is 0; include and exclude children have sides 1 and 2.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PartitionNode {
    /// Earlier parent index; the root uses `u32::MAX`.
    pub parent: u32,
    /// Original demand split by a branch.
    pub demand: u16,
    /// Original option split by a branch.
    pub option: u16,
    /// Branch, priced leaf or infeasible leaf discriminator.
    pub kind: u8,
    /// Root, inclusion or exclusion discriminator.
    pub side: u8,
    /// Reserved bytes must be zero.
    pub reserved: [u8; 22],
}
const _: () = assert!(size_of::<PartitionNode>() == 32 && align_of::<PartitionNode>() == 4);

#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct State {
    allowed: [u64; DEMANDS],
    capacity: [u32; RESOURCES],
    fixed: u16,
    depth: u16,
    infeasible: u8,
    padding: [u8; 27],
}
impl Default for State {
    fn default() -> Self {
        Self {
            allowed: [0; DEMANDS],
            capacity: [0; RESOURCES],
            fixed: 0,
            depth: 0,
            infeasible: 0,
            padding: [0; 27],
        }
    }
}
const _: () = assert!(size_of::<State>() == 576 && align_of::<State>() == 64);

/// Explicit producer and checker resource envelopes.
#[derive(Clone, Copy, Debug)]
pub struct PartitionLimits {
    /// Maximum emitted records, including both children of every branch.
    pub nodes: u32,
    /// Maximum number of choices along a root-to-leaf path.
    pub depth: u16,
    /// Maximum workspace bytes, including proof and checker child flags.
    pub bytes: u64,
    /// Maximum fitting passes per visited node.
    pub fitting_passes: u32,
}

/// A borrowing proof view; serialization belongs outside the hot loops.
pub struct PartitionCertificate<'a> {
    /// Identity of the original source.
    pub source: [u8; 32],
    /// Complete tree records in parent-before-child order.
    pub nodes: &'a [PartitionNode],
    /// One fixed-width price vector per record; unused coordinates are zero.
    pub prices: &'a [[i64; RESOURCES]],
    /// Feasible original assignment establishing the matching lower bound.
    pub assignment: &'a [BoundChoice],
}

/// Presized contiguous producer and checker storage.
pub struct PartitionWorkspace {
    states: Vec<State>,
    nodes: Vec<PartitionNode>,
    prices: Vec<[i64; RESOURCES]>,
    children: Vec<u8>,
    limits: PartitionLimits,
    used: usize,
    complete: bool,
    source: [u8; 32],
}

impl PartitionWorkspace {
    /// Reserve and initialize every slot before producing or checking.
    pub fn new(limits: PartitionLimits) -> Result<Self, PartitionError> {
        let bytes = size_of::<Self>() as u64 + u64::from(limits.nodes) * (576 + 32 + 64 + 1);
        if limits.nodes == 0
            || limits.nodes > 65_535
            || limits.depth > 4_096
            || bytes > limits.bytes
            || limits.fitting_passes > 8_000
        {
            return Err(PartitionError::Limit);
        }
        let n = limits.nodes as usize;
        Ok(Self {
            states: vec![State::default(); n],
            nodes: vec![PartitionNode::default(); n],
            prices: vec![[0; RESOURCES]; n],
            children: vec![0; n],
            limits,
            used: 0,
            complete: false,
            source: [0; 32],
        })
    }

    /// Number of emitted records, including unvisited pending children.
    pub fn nodes(&self) -> usize {
        self.used
    }

    /// Borrow a complete proof. An exhausted producer exposes no certificate.
    pub fn certificate<'a>(
        &'a self,
        source: &PartitionSource,
        assignment: &'a [BoundChoice],
    ) -> Option<PartitionCertificate<'a>> {
        (self.complete && self.source == source.fingerprint).then_some(PartitionCertificate {
            source: source.fingerprint,
            nodes: &self.nodes[..self.used],
            prices: &self.prices[..self.used],
            assignment,
        })
    }
}

/// Whether the bounded producer closed every leaf.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartitionOutcome {
    /// The emitted tree proves the supplied assignment optimal.
    Complete,
    /// A node or depth envelope exhausted; no certificate is exposed.
    Exhausted,
}

#[inline(always)]
fn write_child<const INCLUDE: bool>(
    source: &PartitionSource,
    states: &mut [State],
    index: usize,
    parent_index: usize,
    demand: usize,
    option: usize,
) {
    let (parents, children) = states.split_at_mut(index);
    let parent = &parents[parent_index];
    let next = &mut children[0];
    let removed = if INCLUDE { 0 } else { !(1_u64 << option) };
    for d in 0..DEMANDS {
        next.allowed[d] = parent.allowed[d] & if d == demand { removed } else { u64::MAX };
    }
    next.depth = parent.depth + 1;
    next.fixed = parent.fixed + u16::from(INCLUDE);
    next.infeasible = parent.infeasible;
    let load = &source.loads[source.offsets[demand] as usize + option].0;
    for (r, capacity) in next.capacity.iter_mut().enumerate() {
        let consumed = if INCLUDE { load[r] } else { 0 };
        next.infeasible |= u8::from(consumed > parent.capacity[r]);
        *capacity = parent.capacity[r].saturating_sub(consumed);
    }
}

#[inline(always)]
fn integer_bound<const R: usize>(
    source: &PartitionSource,
    state: &State,
    prices: &[i64; RESOURCES],
) -> i64 {
    let mut value = 0_i64;
    for (r, &price) in prices.iter().enumerate().take(R) {
        value += i64::from(state.capacity[r]) * price;
    }
    for d in 0..source.demands {
        let mut mask = state.allowed[d];
        let mut slack = 0;
        while mask != 0 {
            let o = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let load = &source.loads[source.offsets[d] as usize + o].0;
            let mut cost = 0;
            for r in 0..R {
                cost += i64::from(load[r]) * prices[r];
            }
            slack = slack.max(DUAL_DENOMINATOR - cost);
        }
        value += slack;
    }
    value
}

// Floating fitting has no proof authority: only snapped exact leaf bounds do.
#[inline]
fn fit<const R: usize>(
    source: &PartitionSource,
    state: &State,
    target: u32,
    passes: u32,
    initial: &[i64; RESOURCES],
) -> [i64; RESOURCES] {
    let mut point = [0.0; RESOURCES];
    let mut scale = [1.0; RESOURCES];
    let mut best_point = [0.0; RESOURCES];
    let mut best_prices = *initial;
    let mut best_numerator = integer_bound::<R>(source, state, initial);
    for r in 0..R {
        scale[r] = f64::from(state.capacity[r].max(1));
        point[r] = if initial[r] == 0 {
            1.0
        } else {
            initial[r] as f64 * scale[r] / DUAL_DENOMINATOR as f64
        };
    }
    let mut best_value = f64::INFINITY;
    let mut checkpoint = f64::INFINITY;
    let mut delta = 0.25;
    for pass in 0..=passes {
        let mut prices = [0.0; RESOURCES];
        let mut gradient = [0.0; RESOURCES];
        let mut value = 0.0;
        for r in 0..R {
            prices[r] = point[r] / scale[r];
            gradient[r] = f64::from(state.capacity[r]);
            value += f64::from(state.capacity[r]) * prices[r];
        }
        for d in 0..source.demands {
            let mut mask = state.allowed[d];
            let mut slack = 0.0;
            let mut active = None;
            while mask != 0 {
                let o = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let load = &source.loads[source.offsets[d] as usize + o].0;
                let mut cost = 0.0;
                for r in 0..R {
                    cost += f64::from(load[r]) * prices[r];
                }
                if 1.0 - cost > slack {
                    slack = 1.0 - cost;
                    active = Some(o);
                }
            }
            value += slack;
            if let Some(o) = active {
                let load = &source.loads[source.offsets[d] as usize + o].0;
                for r in 0..R {
                    gradient[r] -= f64::from(load[r]);
                }
            }
        }
        if value < best_value {
            best_value = value;
            let mut snapped = [0; RESOURCES];
            for r in 0..R {
                best_point[r] = point[r];
                snapped[r] = (prices[r] * DUAL_DENOMINATOR as f64 + 0.5)
                    .clamp(0.0, DUAL_DENOMINATOR as f64) as i64;
            }
            let numerator = integer_bound::<R>(source, state, &snapped);
            if numerator < best_numerator {
                best_numerator = numerator;
                best_prices = snapped;
            }
            if i64::from(state.fixed) + best_numerator / DUAL_DENOMINATOR <= i64::from(target) {
                break;
            }
        }
        let mut norm = 0.0;
        for r in 0..R {
            gradient[r] /= scale[r];
            norm += gradient[r] * gradient[r];
        }
        if norm == 0.0 {
            break;
        }
        let step = (value - best_value + delta) / norm;
        for r in 0..R {
            point[r] = (point[r] - step * gradient[r]).max(0.0);
        }
        if (pass + 1) % 50 == 0 {
            if checkpoint - best_value < delta / 4.0 {
                delta /= 2.0;
            }
            checkpoint = best_value;
            point = best_point;
        }
    }
    best_prices
}

/// Produce an upper proof for an existing feasible assignment, without
/// repeating the exact assignment search. All workspace allocation is paid
/// before entry. Node or depth exhaustion is an honest incomplete return.
pub fn produce_partition(
    source: &PartitionSource,
    assignment: &[BoundChoice],
    workspace: &mut PartitionWorkspace,
) -> Result<PartitionOutcome, PartitionError> {
    workspace.complete = false;
    workspace.source = source.fingerprint;
    let target = source.assignment(assignment)?;
    match source.width {
        0 => produce::<0>(source, target, workspace),
        1 => produce::<1>(source, target, workspace),
        2 => produce::<2>(source, target, workspace),
        3 => produce::<3>(source, target, workspace),
        4 => produce::<4>(source, target, workspace),
        5 => produce::<5>(source, target, workspace),
        6 => produce::<6>(source, target, workspace),
        7 => produce::<7>(source, target, workspace),
        _ => produce::<8>(source, target, workspace),
    }
}

fn produce<const R: usize>(
    source: &PartitionSource,
    target: u32,
    workspace: &mut PartitionWorkspace,
) -> Result<PartitionOutcome, PartitionError> {
    workspace.used = 1;
    source.initialize(&mut workspace.states[0]);
    workspace.nodes[0] = PartitionNode {
        parent: u32::MAX,
        ..PartitionNode::default()
    };
    workspace.prices[0] = [0; RESOURCES];
    let mut cursor = 0;
    while cursor < workspace.used {
        let state = &workspace.states[cursor];
        if state.infeasible != 0 {
            workspace.nodes[cursor].kind = INFEASIBLE;
            cursor += 1;
            continue;
        }
        let initial = if cursor == 0 {
            [0; RESOURCES]
        } else {
            workspace.prices[workspace.nodes[cursor].parent as usize]
        };
        let prices = fit::<R>(
            source,
            state,
            target,
            workspace.limits.fitting_passes,
            &initial,
        );
        workspace.prices[cursor] = prices;
        let bound = integer_bound::<R>(source, state, &prices) / DUAL_DENOMINATOR;
        if i64::from(state.fixed) + bound <= i64::from(target) {
            workspace.nodes[cursor].kind = LEAF;
            cursor += 1;
            continue;
        }
        if workspace.used + 2 > workspace.states.len() || state.depth >= workspace.limits.depth {
            return Ok(PartitionOutcome::Exhausted);
        }
        let mut choice = None;
        let mut closest = i64::MAX;
        for d in 0..source.demands {
            let mut mask = state.allowed[d];
            while mask != 0 {
                let o = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let load = &source.loads[source.offsets[d] as usize + o].0;
                let mut cost = 0;
                for r in 0..R {
                    cost += i64::from(load[r]) * prices[r];
                }
                let distance = (DUAL_DENOMINATOR - cost).abs();
                if distance < closest {
                    closest = distance;
                    choice = Some((d, o));
                }
            }
        }
        let Some((d, o)) = choice else {
            return Err(PartitionError::InvalidLeaf);
        };
        workspace.nodes[cursor].kind = BRANCH;
        workspace.nodes[cursor].demand = d as u16;
        workspace.nodes[cursor].option = o as u16;
        for side in 1..=2 {
            let index = workspace.used;
            if side == 1 {
                write_child::<true>(source, &mut workspace.states, index, cursor, d, o);
            } else {
                write_child::<false>(source, &mut workspace.states, index, cursor, d, o);
            }
            workspace.nodes[index] = PartitionNode {
                parent: cursor as u32,
                side,
                ..PartitionNode::default()
            };
            workspace.prices[index] = [0; RESOURCES];
            workspace.used += 1;
        }
        cursor += 1;
    }
    workspace.complete = true;
    Ok(PartitionOutcome::Complete)
}

/// Independently reconstruct every branch from the original source and reject
/// missing or duplicated children. No fitting or assignment search is trusted.
pub fn verify_partition(
    source: &PartitionSource,
    proof: &PartitionCertificate<'_>,
    workspace: &mut PartitionWorkspace,
) -> Result<u32, PartitionError> {
    if proof.source != source.fingerprint {
        return Err(PartitionError::SourceMismatch);
    }
    let target = source.assignment(proof.assignment)?;
    let n = proof.nodes.len();
    if n == 0 || n != proof.prices.len() || n > workspace.states.len() {
        return Err(PartitionError::Limit);
    }
    for (index, node) in proof.nodes.iter().enumerate() {
        workspace.children[index] = 0;
        if node.reserved != [0; 22] {
            return Err(PartitionError::InvalidPartition);
        }
        if index == 0 {
            if node.parent != u32::MAX || node.side != 0 {
                return Err(PartitionError::InvalidPartition);
            }
            source.initialize(&mut workspace.states[0]);
        } else {
            let parent = node.parent as usize;
            if parent >= index || !(1..=2).contains(&node.side) {
                return Err(PartitionError::InvalidPartition);
            }
            let branch = &proof.nodes[parent];
            let d = branch.demand as usize;
            let o = branch.option as usize;
            if branch.kind != BRANCH
                || workspace.children[parent] & node.side != 0
                || d >= source.demands
                || o >= source.counts[d] as usize
                || workspace.states[parent].allowed[d] & (1 << o) == 0
            {
                return Err(PartitionError::InvalidPartition);
            }
            workspace.children[parent] |= node.side;
            if node.side == 1 {
                write_child::<true>(source, &mut workspace.states, index, parent, d, o);
            } else {
                write_child::<false>(source, &mut workspace.states, index, parent, d, o);
            }
        }
        let state = &workspace.states[index];
        if state.depth > workspace.limits.depth {
            return Err(PartitionError::Limit);
        }
        match node.kind {
            BRANCH => {
                let d = node.demand as usize;
                let o = node.option as usize;
                if state.infeasible != 0
                    || d >= source.demands
                    || o >= source.counts[d] as usize
                    || state.allowed[d] & (1 << o) == 0
                {
                    return Err(PartitionError::InvalidPartition);
                }
            }
            INFEASIBLE if state.infeasible != 0 => {}
            LEAF if state.infeasible == 0 => {
                let prices = &proof.prices[index];
                let mut remaining = MAX_DUAL_MULTIPLIER_SUM;
                for (r, &price) in prices.iter().enumerate() {
                    if price < 0 || price > remaining || (r >= source.width && price != 0) {
                        return Err(PartitionError::InvalidLeaf);
                    }
                    remaining -= price;
                }
                // Fixed-width exact arithmetic is separate from floating fitting.
                let upper = integer_bound::<RESOURCES>(source, state, prices) / DUAL_DENOMINATOR
                    + i64::from(state.fixed);
                if upper > i64::from(target) {
                    return Err(PartitionError::InvalidLeaf);
                }
            }
            _ => return Err(PartitionError::InvalidLeaf),
        }
    }
    for (index, node) in proof.nodes.iter().enumerate() {
        if (node.kind == BRANCH && workspace.children[index] != 3)
            || (node.kind != BRANCH && workspace.children[index] != 0)
        {
            return Err(PartitionError::InvalidPartition);
        }
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn triangle_pair() -> (PartitionSource, Vec<BoundChoice>) {
        let families = vec![
            vec![vec![1, 1, 0, 0, 0, 0]],
            vec![vec![1, 0, 1, 0, 0, 0]],
            vec![vec![0, 1, 1, 0, 0, 0]],
            vec![vec![0, 0, 0, 1, 1, 0]],
            vec![vec![0, 0, 0, 1, 0, 1]],
            vec![vec![0, 0, 0, 0, 1, 1]],
        ];
        (
            PartitionSource::new(&[1; 6], &families).unwrap(),
            vec![
                BoundChoice {
                    demand: 0,
                    option: 0,
                },
                BoundChoice {
                    demand: 3,
                    option: 0,
                },
            ],
        )
    }

    fn limits() -> PartitionLimits {
        PartitionLimits {
            nodes: 127,
            depth: 64,
            bytes: 1_000_000,
            fitting_passes: 500,
        }
    }

    #[test]
    fn real_partition_production_and_checking_allocate_nothing() {
        let (source, assignment) = triangle_pair();
        let mut producer = PartitionWorkspace::new(limits()).unwrap();
        let mut checker = PartitionWorkspace::new(limits()).unwrap();
        let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
            for _ in 0..100 {
                assert_eq!(
                    produce_partition(&source, &assignment, &mut producer),
                    Ok(PartitionOutcome::Complete)
                );
                assert!(producer.nodes() > 1);
                let proof = producer.certificate(&source, &assignment).unwrap();
                assert_eq!(verify_partition(&source, &proof, &mut checker), Ok(2));
            }
        });
        assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
    }

    #[test]
    fn frozen_integer_gaps_close_without_loop_allocations() {
        let inputs: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/scheduler-partition.json"))
                .unwrap();
        for input in inputs.as_array().unwrap() {
            let capacities: Vec<u32> = serde_json::from_value(input["capacities"].clone()).unwrap();
            let families: Vec<Vec<Vec<u32>>> =
                serde_json::from_value(input["families"].clone()).unwrap();
            let assignment: Vec<_> = input["assignment"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| BoundChoice {
                    demand: x["demand"].as_u64().unwrap() as u32,
                    option: x["option"].as_u64().unwrap() as u32,
                })
                .collect();
            let source = PartitionSource::new(&capacities, &families).unwrap();
            for fitting_passes in [50, 500] {
                let envelope = PartitionLimits {
                    nodes: 4095,
                    depth: 4096,
                    bytes: 4 * 1024 * 1024,
                    fitting_passes,
                };
                let mut producer = PartitionWorkspace::new(envelope).unwrap();
                let mut checker = PartitionWorkspace::new(envelope).unwrap();
                let (_, events) = ergodis_test_alloc::measure_current_thread_allocations(|| {
                    for _ in 0..3 {
                        assert_eq!(
                            produce_partition(&source, &assignment, &mut producer),
                            Ok(PartitionOutcome::Complete)
                        );
                        let proof = producer.certificate(&source, &assignment).unwrap();
                        assert_eq!(
                            verify_partition(&source, &proof, &mut checker).unwrap() as usize,
                            assignment.len()
                        );
                    }
                });
                assert_eq!(events, ergodis_test_alloc::AllocationEvents::default());
            }
        }
    }

    #[test]
    fn incomplete_partitions_have_no_authority() {
        let (source, assignment) = triangle_pair();
        for envelope in [
            PartitionLimits {
                nodes: 1,
                ..limits()
            },
            PartitionLimits {
                depth: 0,
                ..limits()
            },
        ] {
            let mut workspace = PartitionWorkspace::new(envelope).unwrap();
            assert_eq!(
                produce_partition(&source, &assignment, &mut workspace),
                Ok(PartitionOutcome::Exhausted)
            );
            assert!(workspace.certificate(&source, &assignment).is_none());
        }
        assert!(matches!(
            PartitionWorkspace::new(PartitionLimits {
                bytes: 1,
                ..limits()
            }),
            Err(PartitionError::Limit)
        ));
    }

    #[test]
    fn reject_forged_partitions_prices_sources_and_assignments() {
        let (source, assignment) = triangle_pair();
        let mut producer = PartitionWorkspace::new(limits()).unwrap();
        let mut checker = PartitionWorkspace::new(limits()).unwrap();
        assert_eq!(
            produce_partition(&source, &assignment, &mut producer),
            Ok(PartitionOutcome::Complete)
        );
        let original = producer.certificate(&source, &assignment).unwrap();
        let mut nodes = original.nodes.to_vec();
        let mut prices = original.prices.to_vec();
        let mut proof = PartitionCertificate {
            source: original.source,
            nodes: &nodes,
            prices: &prices,
            assignment: &assignment,
        };
        proof.nodes = &nodes[..nodes.len() - 1];
        proof.prices = &prices[..prices.len() - 1];
        assert!(verify_partition(&source, &proof, &mut checker).is_err());
        proof.nodes = &nodes;
        proof.prices = &prices;
        proof.source[0] ^= 1;
        assert_eq!(
            verify_partition(&source, &proof, &mut checker),
            Err(PartitionError::SourceMismatch)
        );
        proof.source = original.source;
        let reused = [assignment[0], assignment[0]];
        proof.assignment = &reused;
        assert_eq!(
            verify_partition(&source, &proof, &mut checker),
            Err(PartitionError::InvalidAssignment)
        );
        let infeasible = [
            assignment[0],
            BoundChoice {
                demand: 1,
                option: 0,
            },
        ];
        proof.assignment = &infeasible;
        assert_eq!(
            verify_partition(&source, &proof, &mut checker),
            Err(PartitionError::InvalidAssignment)
        );
        let check = |nodes: &[PartitionNode],
                     prices: &[[i64; RESOURCES]],
                     checker: &mut PartitionWorkspace| {
            verify_partition(
                &source,
                &PartitionCertificate {
                    source: original.source,
                    nodes,
                    prices,
                    assignment: &assignment,
                },
                checker,
            )
        };
        nodes[0].option = 64;
        assert_eq!(
            check(&nodes, &prices, &mut checker),
            Err(PartitionError::InvalidPartition)
        );
        nodes[0] = original.nodes[0];
        nodes[2].side = nodes[1].side;
        assert_eq!(
            check(&nodes, &prices, &mut checker),
            Err(PartitionError::InvalidPartition)
        );
        nodes[2] = original.nodes[2];
        let leaf = nodes.iter().position(|node| node.kind == LEAF).unwrap();
        prices[leaf][0] = -1;
        assert_eq!(
            check(&nodes, &prices, &mut checker),
            Err(PartitionError::InvalidLeaf)
        );
        prices[leaf] = [0; RESOURCES];
        assert_eq!(
            check(&nodes, &prices, &mut checker),
            Err(PartitionError::InvalidLeaf)
        );
    }
}
