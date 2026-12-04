//! Exact finite ordered-resource algebras and Pareto composition.

use crate::observational::FrozenObservation;
use thiserror::Error;

/// Finite ordered commutative monoid with compact elements `0..element_count`.
///
/// Call [`validate_finite_ordered_monoid`] at an adapter or trust boundary
/// before relying on the algebraic laws for contextual compilation.
pub trait FiniteOrderedMonoid {
    fn element_count(&self) -> u32;
    fn identity(&self) -> u32;
    fn combine(&self, left: u32, right: u32) -> u32;
    fn leq(&self, left: u32, right: u32) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrderedMonoidCertificate {
    pub elements: u32,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum OrderedResourceError {
    #[error("an ordered monoid needs at least one element")]
    Empty,
    #[error("ordered-monoid element {element} is out of range")]
    Element { element: u32 },
    #[error("element {element} violates the identity law")]
    Identity { element: u32 },
    #[error("elements {left} and {right} violate commutativity")]
    Commutative { left: u32, right: u32 },
    #[error("elements {first}, {second}, and {third} violate associativity")]
    Associative { first: u32, second: u32, third: u32 },
    #[error("the order is not reflexive at element {element}")]
    Reflexive { element: u32 },
    #[error("distinct elements {left} and {right} violate antisymmetry")]
    Antisymmetric { left: u32, right: u32 },
    #[error("elements {first}, {second}, and {third} violate transitivity")]
    Transitive { first: u32, second: u32, third: u32 },
    #[error("order monotonicity fails for {left} <= {right} after adding {addend}")]
    Monotone { left: u32, right: u32, addend: u32 },
    #[error("extensivity fails for elements {left} and {right}")]
    Extensive { left: u32, right: u32 },
    #[error("a resource-space dimension or product exceeds compact storage")]
    Overflow,
    #[error("resource vector has the wrong dimension or exceeds its cap")]
    ResourceShape,
    #[error("Pareto workspace needs capacity {required}, but has {capacity}")]
    WorkspaceCapacity { required: usize, capacity: usize },
}

/// Exhaustively certify the laws needed by the finite ordered-monoid theorem.
pub fn validate_finite_ordered_monoid<M: FiniteOrderedMonoid>(
    monoid: &M,
) -> Result<OrderedMonoidCertificate, OrderedResourceError> {
    let count = monoid.element_count();
    if count == 0 {
        return Err(OrderedResourceError::Empty);
    }
    let identity = monoid.identity();
    validate_element(count, identity)?;
    for left in 0..count {
        if !monoid.leq(left, left) {
            return Err(OrderedResourceError::Reflexive { element: left });
        }
        let identity_left = monoid.combine(identity, left);
        let left_identity = monoid.combine(left, identity);
        validate_element(count, identity_left)?;
        validate_element(count, left_identity)?;
        if identity_left != left || left_identity != left {
            return Err(OrderedResourceError::Identity { element: left });
        }
        for right in 0..count {
            let sum = monoid.combine(left, right);
            validate_element(count, sum)?;
            let reverse_sum = monoid.combine(right, left);
            validate_element(count, reverse_sum)?;
            if sum != reverse_sum {
                return Err(OrderedResourceError::Commutative { left, right });
            }
            if left != right && monoid.leq(left, right) && monoid.leq(right, left) {
                return Err(OrderedResourceError::Antisymmetric { left, right });
            }
            if !monoid.leq(left, sum) {
                return Err(OrderedResourceError::Extensive { left, right });
            }
            for third in 0..count {
                let sum_third = monoid.combine(sum, third);
                let right_third = monoid.combine(right, third);
                validate_element(count, sum_third)?;
                validate_element(count, right_third)?;
                let left_right_third = monoid.combine(left, right_third);
                validate_element(count, left_right_third)?;
                if sum_third != left_right_third {
                    return Err(OrderedResourceError::Associative {
                        first: left,
                        second: right,
                        third,
                    });
                }
                let left_third = monoid.combine(left, third);
                validate_element(count, left_third)?;
                if monoid.leq(left, right) && !monoid.leq(left_third, right_third) {
                    return Err(OrderedResourceError::Monotone {
                        left,
                        right,
                        addend: third,
                    });
                }
                if monoid.leq(left, right) && monoid.leq(right, third) && !monoid.leq(left, third) {
                    return Err(OrderedResourceError::Transitive {
                        first: left,
                        second: right,
                        third,
                    });
                }
            }
        }
    }
    Ok(OrderedMonoidCertificate { elements: count })
}

fn validate_element(count: u32, element: u32) -> Result<(), OrderedResourceError> {
    if element >= count {
        return Err(OrderedResourceError::Element { element });
    }
    Ok(())
}

/// Coordinatewise ordered resource vectors with capped additive composition.
#[derive(Clone, Debug)]
pub struct CappedAdditiveMonoid {
    caps: Box<[u16]>,
    strides: Box<[u32]>,
    element_count: u32,
    boolean_dimensions: bool,
}

impl CappedAdditiveMonoid {
    pub fn new(caps: impl Into<Box<[u16]>>) -> Result<Self, OrderedResourceError> {
        let caps = caps.into();
        let mut strides = Vec::with_capacity(caps.len());
        let mut count = 1_u32;
        for &cap in caps.iter() {
            strides.push(count);
            count = count
                .checked_mul(u32::from(cap) + 1)
                .ok_or(OrderedResourceError::Overflow)?;
        }
        Ok(Self {
            boolean_dimensions: caps.iter().all(|&cap| cap == 1),
            caps,
            strides: strides.into_boxed_slice(),
            element_count: count,
        })
    }

    pub fn caps(&self) -> &[u16] {
        &self.caps
    }

    /// Constant-time certificate for this proof-by-construction monoid.
    ///
    /// Generic adapters need [`validate_finite_ordered_monoid`], whose
    /// exhaustive cubic audit is intended only for small opaque algebras.
    pub fn certificate(&self) -> OrderedMonoidCertificate {
        OrderedMonoidCertificate {
            elements: self.element_count,
        }
    }

    pub fn encode(&self, resources: &[u16]) -> Result<u32, OrderedResourceError> {
        if resources.len() != self.caps.len()
            || resources
                .iter()
                .zip(self.caps.iter())
                .any(|(&value, &cap)| value > cap)
        {
            return Err(OrderedResourceError::ResourceShape);
        }
        Ok(resources
            .iter()
            .zip(self.strides.iter())
            .map(|(&value, &stride)| u32::from(value) * stride)
            .sum())
    }

    pub fn decode(&self, element: u32) -> Result<Box<[u16]>, OrderedResourceError> {
        validate_element(self.element_count, element)?;
        Ok(self
            .caps
            .iter()
            .zip(self.strides.iter())
            .map(|(&cap, &stride)| ((element / stride) % (u32::from(cap) + 1)) as u16)
            .collect())
    }
}

impl FiniteOrderedMonoid for CappedAdditiveMonoid {
    #[inline]
    fn element_count(&self) -> u32 {
        self.element_count
    }

    #[inline]
    fn identity(&self) -> u32 {
        0
    }

    #[inline]
    fn combine(&self, left: u32, right: u32) -> u32 {
        debug_assert!(left < self.element_count && right < self.element_count);
        if self.boolean_dimensions {
            return left | right;
        }
        let mut result = 0_u32;
        for (&cap, &stride) in self.caps.iter().zip(self.strides.iter()) {
            let radix = u32::from(cap) + 1;
            let left_value = (left / stride) % radix;
            let right_value = (right / stride) % radix;
            let value = left_value.saturating_add(right_value).min(u32::from(cap));
            result += value * stride;
        }
        result
    }

    #[inline]
    fn leq(&self, left: u32, right: u32) -> bool {
        debug_assert!(left < self.element_count && right < self.element_count);
        if self.boolean_dimensions {
            return left & !right == 0;
        }
        self.caps
            .iter()
            .zip(self.strides.iter())
            .all(|(&cap, &stride)| {
                let radix = u32::from(cap) + 1;
                (left / stride) % radix <= (right / stride) % radix
            })
    }
}

/// Canonical antichain representing an upward-closed set of feasible costs.
/// Resources are stored in increasing order. Operations require every input
/// resource to fit the supplied monoid, even when the other front is empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParetoFront {
    elements: Box<[u32]>,
}

/// Dense observation IDs for a batch of canonical resource fronts.
///
/// Equal fronts share one stored payload. Construction sorts indices once and
/// moves each payload into its unique slot, so it does not retain a duplicate
/// hash-table key for every potentially large front.
#[derive(Clone, Debug)]
pub struct ParetoObservationTable {
    observations: Box<[u32]>,
    fronts: Box<[ParetoFront]>,
}

/// Distinct Pareto payloads after moving state observation IDs elsewhere.
#[derive(Clone, Debug)]
pub struct ParetoResponseDictionary {
    fronts: Box<[ParetoFront]>,
}

/// Reusable, allocation-free scratch space for Pareto choice and composition.
///
/// Size once from the maximum input-front sum or product on the hot path.
/// Operations return an error rather than growing the buffer.
#[derive(Clone, Debug)]
pub struct ParetoWorkspace {
    elements: Vec<u32>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParetoWitness {
    pub resource: u32,
    pub witness: u32,
}

const _: () = assert!(std::mem::size_of::<ParetoWitness>() == 8);
const _: () = assert!(std::mem::align_of::<ParetoWitness>() == 4);

/// Canonical resource antichain retaining one concrete witness per point.
/// Entries are stored in increasing resource order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WitnessedParetoFront {
    entries: Box<[ParetoWitness]>,
}

impl WitnessedParetoFront {
    pub fn new<M: FiniteOrderedMonoid>(
        monoid: &M,
        candidates: impl IntoIterator<Item = ParetoWitness>,
    ) -> Result<Self, OrderedResourceError> {
        let candidates = candidates.into_iter();
        let capacity = candidates.size_hint().1.unwrap_or(candidates.size_hint().0);
        let mut entries = Vec::with_capacity(capacity);
        for candidate in candidates {
            validate_element(monoid.element_count(), candidate.resource)?;
            insert_witnessed(monoid, &mut entries, candidate);
        }
        entries.sort_unstable_by_key(|entry| entry.resource);
        Ok(Self {
            entries: entries.into_boxed_slice(),
        })
    }

    pub fn entries(&self) -> &[ParetoWitness] {
        &self.entries
    }

    pub fn resources(&self) -> impl ExactSizeIterator<Item = u32> + '_ {
        self.entries.iter().map(|entry| entry.resource)
    }

    #[inline]
    fn validate_resources<M: FiniteOrderedMonoid>(
        &self,
        monoid: &M,
    ) -> Result<(), OrderedResourceError> {
        // Private storage is sorted, so the largest resource bounds the domain.
        if let Some(entry) = self.entries.last() {
            validate_element(monoid.element_count(), entry.resource)?;
        }
        Ok(())
    }

    pub fn choice<M: FiniteOrderedMonoid>(
        &self,
        monoid: &M,
        other: &Self,
    ) -> Result<Self, OrderedResourceError> {
        self.validate_resources(monoid)?;
        other.validate_resources(monoid)?;
        let mut entries = Vec::with_capacity(self.entries.len() + other.entries.len());
        for &candidate in self.entries.iter().chain(other.entries.iter()) {
            insert_witnessed(monoid, &mut entries, candidate);
        }
        entries.sort_unstable_by_key(|entry| entry.resource);
        Ok(Self {
            entries: entries.into_boxed_slice(),
        })
    }
}

fn validate_objective_front<M: FiniteOrderedMonoid>(
    monoid: &M,
    front: &WitnessedParetoFront,
) -> Result<(), FrozenParetoError> {
    let count = monoid.element_count();
    for entry in &front.entries {
        validate_element(count, entry.resource)?;
    }
    if front
        .entries
        .windows(2)
        .any(|pair| pair[0].resource >= pair[1].resource)
    {
        return Err(FrozenParetoError::ObjectiveFront);
    }
    for (left_index, left) in front.entries.iter().enumerate() {
        for right in &front.entries[left_index + 1..] {
            if monoid.leq(left.resource, right.resource)
                || monoid.leq(right.resource, left.resource)
            {
                return Err(FrozenParetoError::ObjectiveFront);
            }
        }
    }
    Ok(())
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ParetoWitnessError<E> {
    #[error(transparent)]
    Resource(#[from] OrderedResourceError),
    #[error("witness composition failed: {0}")]
    Witness(E),
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FrozenParetoError {
    #[error(transparent)]
    Resource(#[from] OrderedResourceError),
    #[error("the frozen quotient and edge-front table have different generator counts")]
    EdgeFrontCount,
    #[error("the frozen quotient and transition-front table have different transition counts")]
    TransitionFrontCount,
    #[error("the frozen quotient output has no supplied Pareto interpretation")]
    Output,
    #[error("a supplied Pareto objective front is not canonical for its bound ordered monoid")]
    ObjectiveFront,
    #[error("the frozen quotient DAG is malformed or not forward-topological")]
    Artifact,
}

/// Pre-sized, allocation-free workspace for witness-preserving composition.
#[derive(Clone, Debug)]
pub struct WitnessedParetoWorkspace {
    entries: Vec<ParetoWitness>,
    slabs: Vec<Vec<ParetoWitness>>,
    slab_spans: Vec<Vec<FrontSpan>>,
    planned_slabs: Vec<u32>,
    live_slabs: Vec<u32>,
    planning_live: Vec<u32>,
    free_slabs: Vec<u32>,
    retained_entries: Vec<ParetoWitness>,
    retained_spans: Vec<FrontSpan>,
    sort_capacity_hints: Vec<usize>,
    sort_live_classes: Vec<usize>,
    sort_live_entries: Vec<usize>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct FrontSpan {
    start: u32,
    len: u32,
}

const _: () = assert!(std::mem::size_of::<FrontSpan>() == 8);
const _: () = assert!(std::mem::align_of::<FrontSpan>() == 4);

const NO_SLAB: u32 = u32::MAX;

impl WitnessedParetoWorkspace {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            entries: Vec::with_capacity(capacity),
            slabs: Vec::new(),
            slab_spans: Vec::new(),
            planned_slabs: Vec::new(),
            live_slabs: Vec::new(),
            planning_live: Vec::new(),
            free_slabs: Vec::new(),
            retained_entries: Vec::new(),
            retained_spans: Vec::new(),
            sort_capacity_hints: Vec::new(),
            sort_live_classes: Vec::new(),
            sort_live_entries: Vec::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.entries.capacity()
    }

    fn prepare_frozen(
        &mut self,
        query: &FrozenParetoQueryPlan<'_, '_>,
    ) -> Result<(), FrozenParetoError> {
        let sort_count = query.plan.frozen.sort_count();
        self.planned_slabs.resize(sort_count, NO_SLAB);
        self.planned_slabs.fill(NO_SLAB);
        self.live_slabs.resize(sort_count, NO_SLAB);
        self.live_slabs.fill(NO_SLAB);
        self.planning_live.resize(sort_count, NO_SLAB);
        self.planning_live.fill(NO_SLAB);
        self.sort_capacity_hints.resize(sort_count, 0);
        self.sort_live_classes.resize(sort_count, 0);
        self.sort_live_classes.fill(0);
        self.sort_live_entries.resize(sort_count, 0);
        self.sort_live_entries.fill(0);
        self.retained_spans
            .resize(query.entry_classes.len(), FrontSpan::default());
        self.retained_spans.fill(FrontSpan::default());
        self.retained_entries.clear();

        self.free_slabs.clear();
        self.free_slabs.reserve(sort_count);
        debug_assert_eq!(self.slabs.len(), self.slab_spans.len());
        for (index, slab) in self.slabs.iter_mut().enumerate() {
            slab.clear();
            self.slab_spans[index].clear();
            self.free_slabs
                .push(u32::try_from(index).map_err(|_| OrderedResourceError::Overflow)?);
        }

        for sort in (0..sort_count).rev() {
            if query.reachable_offsets[sort] != query.reachable_offsets[sort + 1] {
                let required = self.sort_capacity_hints[sort];
                let fitting = self
                    .free_slabs
                    .iter()
                    .enumerate()
                    .filter(|&(_, &id)| self.slabs[id as usize].capacity() >= required)
                    .min_by_key(|&(_, &id)| self.slabs[id as usize].capacity())
                    .map(|(position, _)| position);
                let fallback = self
                    .free_slabs
                    .iter()
                    .enumerate()
                    .max_by_key(|&(_, &id)| self.slabs[id as usize].capacity())
                    .map(|(position, _)| position);
                let slab = if let Some(position) = fitting.or(fallback) {
                    self.free_slabs.swap_remove(position)
                } else {
                    let id = u32::try_from(self.slabs.len())
                        .map_err(|_| OrderedResourceError::Overflow)?;
                    self.slabs.push(Vec::new());
                    self.slab_spans.push(Vec::new());
                    id
                };
                self.slabs[slab as usize].reserve(required);
                self.slab_spans[slab as usize]
                    .reserve(query.reachable_offsets[sort + 1] - query.reachable_offsets[sort]);
                self.slab_spans[slab as usize].clear();
                self.planned_slabs[sort] = slab;
                self.planning_live[sort] = slab;
            }
            for &target in
                &query.release_targets[query.release_offsets[sort]..query.release_offsets[sort + 1]]
            {
                let slot = &mut self.planning_live[target as usize];
                if *slot != NO_SLAB {
                    self.free_slabs.push(*slot);
                    *slot = NO_SLAB;
                }
            }
        }
        Ok(())
    }

    pub fn compose<'a, M, E>(
        &'a mut self,
        monoid: &M,
        left: &WitnessedParetoFront,
        right: &WitnessedParetoFront,
        mut compose_witness: impl FnMut(u32, u32) -> Result<u32, E>,
    ) -> Result<&'a [ParetoWitness], ParetoWitnessError<E>>
    where
        M: FiniteOrderedMonoid,
    {
        left.validate_resources(monoid)?;
        right.validate_resources(monoid)?;
        let required = left
            .entries
            .len()
            .checked_mul(right.entries.len())
            .ok_or(OrderedResourceError::Overflow)?;
        let capacity = self.entries.capacity();
        if required > capacity {
            return Err(OrderedResourceError::WorkspaceCapacity { required, capacity }.into());
        }
        self.entries.clear();
        for &left_entry in &left.entries {
            for &right_entry in &right.entries {
                let resource = monoid.combine(left_entry.resource, right_entry.resource);
                validate_element(monoid.element_count(), resource)?;
                if self
                    .entries
                    .iter()
                    .any(|entry| monoid.leq(entry.resource, resource))
                {
                    continue;
                }
                let witness = compose_witness(left_entry.witness, right_entry.witness)
                    .map_err(ParetoWitnessError::Witness)?;
                self.entries
                    .retain(|entry| !monoid.leq(resource, entry.resource));
                self.entries.push(ParetoWitness { resource, witness });
            }
        }
        self.entries.sort_unstable_by_key(|entry| entry.resource);
        Ok(&self.entries)
    }
}

/// Evaluate a forward-topological frozen feasibility quotient over a
/// witness-bearing Pareto algebra without recompiling the quotient.
///
/// `edge_fronts[g]` interprets generator `g`, while `output_fronts[o]`
/// interprets observation `o`. All topology is taken from the frozen artifact.
/// The caller owns the pre-sized composition workspace, so the evaluator never
/// grows scratch storage in its class/generator loops.
pub struct FrozenParetoPlan<'a> {
    pub(crate) frozen: &'a FrozenObservation,
    pub(crate) offsets: Box<[usize]>,
    pub(crate) outgoing: Box<[u32]>,
    generator_targets: Box<[u32]>,
    pub(crate) transition_sort_offsets: Box<[usize]>,
}

/// Immutable objective tables checked once against one exact ordered monoid
/// and one frozen generator table.
pub struct ValidatedParetoObjective<'plan, 'frozen, 'objective, M> {
    plan: &'plan FrozenParetoPlan<'frozen>,
    monoid: &'objective M,
    output_fronts: &'objective [WitnessedParetoFront],
    edge_fronts: &'objective [WitnessedParetoFront],
}

/// Immutable class-local transition objective checked once against one plan.
///
/// This is the exact state-dependent-cost analogue of
/// [`ValidatedParetoObjective`]. The adapter must include every distinction
/// affecting a transition front in the observations used to build the frozen
/// quotient.
pub struct ValidatedTransitionParetoObjective<'plan, 'frozen, 'objective, M> {
    plan: &'plan FrozenParetoPlan<'frozen>,
    monoid: &'objective M,
    output_fronts: &'objective [WitnessedParetoFront],
    transition_fronts: &'objective [WitnessedParetoFront],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrozenParetoEvaluationMetrics {
    pub reachable_classes: usize,
    pub peak_live_classes: usize,
    pub peak_live_entries: usize,
    pub retained_entries: usize,
}

/// Entry-specific topology compiled once and reused across objective families.
pub struct FrozenParetoQueryPlan<'plan, 'frozen> {
    plan: &'plan FrozenParetoPlan<'frozen>,
    entry_classes: Box<[u32]>,
    single_sort: Option<usize>,
    selected_counts: Box<[usize]>,
    selected_indices: Box<[usize]>,
    reachable_offsets: Box<[usize]>,
    reachable_class_ids: Box<[u32]>,
    target_offsets: Box<[usize]>,
    target_locals: Box<[u32]>,
    release_offsets: Box<[usize]>,
    release_targets: Box<[u32]>,
    reachable_classes: usize,
}

impl<'a> FrozenParetoPlan<'a> {
    pub fn new(frozen: &'a FrozenObservation) -> Result<Self, FrozenParetoError> {
        let sort_count = frozen.sort_count();
        let mut offsets = vec![0_usize; sort_count + 1];
        let mut generator_targets = vec![0_u32; frozen.generator_count()];
        for (generator, target_slot) in generator_targets.iter_mut().enumerate() {
            let spec = frozen
                .generator_spec(generator as u32)
                .ok_or(FrozenParetoError::Artifact)?;
            if spec.source_sort as usize >= sort_count
                || spec.target_sort as usize >= sort_count
                || spec.source_sort >= spec.target_sort
            {
                return Err(FrozenParetoError::Artifact);
            }
            offsets[spec.source_sort as usize + 1] += 1;
            *target_slot = spec.target_sort;
        }
        for sort in 0..sort_count {
            offsets[sort + 1] += offsets[sort];
        }
        let mut cursor = offsets[..sort_count].to_vec();
        let mut outgoing = vec![0_u32; frozen.generator_count()];
        for generator in 0..frozen.generator_count() {
            let source = frozen
                .generator_spec(generator as u32)
                .ok_or(FrozenParetoError::Artifact)?
                .source_sort as usize;
            outgoing[cursor[source]] = generator as u32;
            cursor[source] += 1;
        }
        let mut transition_sort_offsets = vec![0_usize; sort_count + 1];
        let mut transition_count = 0_usize;
        for sort in 0..sort_count {
            let range = frozen
                .class_range(sort as u32)
                .ok_or(FrozenParetoError::Artifact)?;
            let degree = offsets[sort + 1] - offsets[sort];
            transition_count = transition_count
                .checked_add(
                    (range.len as usize)
                        .checked_mul(degree)
                        .ok_or(FrozenParetoError::Artifact)?,
                )
                .ok_or(FrozenParetoError::Artifact)?;
            transition_sort_offsets[sort + 1] = transition_count;
        }
        Ok(Self {
            frozen,
            offsets: offsets.into_boxed_slice(),
            outgoing: outgoing.into_boxed_slice(),
            generator_targets: generator_targets.into_boxed_slice(),
            transition_sort_offsets: transition_sort_offsets.into_boxed_slice(),
        })
    }

    /// Number of class-local transition fronts accepted by this plan.
    pub fn transition_front_count(&self) -> usize {
        *self.transition_sort_offsets.last().unwrap_or(&0)
    }

    /// Contiguous objective-table range for all outgoing transitions of one
    /// quotient class, in [`Self::outgoing_generators`] order.
    pub fn transition_front_range(&self, class: u32) -> Option<std::ops::Range<usize>> {
        let sort = self.sort_for_class(class)?;
        let range = self.frozen.class_range(sort as u32)?;
        let degree = self.offsets[sort + 1] - self.offsets[sort];
        let start = self.transition_sort_offsets[sort]
            .checked_add(((class - range.start) as usize).checked_mul(degree)?)?;
        Some(start..start.checked_add(degree)?)
    }

    /// Generator IDs corresponding to a class transition-front range.
    pub fn outgoing_generators(&self, sort: u32) -> Option<&[u32]> {
        let sort = sort as usize;
        Some(&self.outgoing[*self.offsets.get(sort)?..*self.offsets.get(sort + 1)?])
    }

    /// Stable index of the objective front for `(class, generator)`.
    pub fn transition_front_index(&self, class: u32, generator: u32) -> Option<usize> {
        let sort = self.sort_for_class(class)?;
        let outgoing = &self.outgoing[self.offsets[sort]..self.offsets[sort + 1]];
        let local = outgoing
            .iter()
            .position(|&candidate| candidate == generator)?;
        self.transition_front_range(class)?.start.checked_add(local)
    }

    pub fn validate_objective<'plan, 'objective, M: FiniteOrderedMonoid>(
        &'plan self,
        monoid: &'objective M,
        output_fronts: &'objective [WitnessedParetoFront],
        edge_fronts: &'objective [WitnessedParetoFront],
    ) -> Result<ValidatedParetoObjective<'plan, 'a, 'objective, M>, FrozenParetoError> {
        if edge_fronts.len() != self.frozen.generator_count() {
            return Err(FrozenParetoError::EdgeFrontCount);
        }
        for sort in 0..self.frozen.sort_count() {
            let range = self
                .frozen
                .class_range(sort as u32)
                .ok_or(FrozenParetoError::Artifact)?;
            for class in range.start..range.start + range.len {
                let output = self
                    .frozen
                    .output(class)
                    .ok_or(FrozenParetoError::Artifact)? as usize;
                if output >= output_fronts.len() {
                    return Err(FrozenParetoError::Output);
                }
            }
        }
        for front in output_fronts.iter().chain(edge_fronts) {
            validate_objective_front(monoid, front)?;
        }
        Ok(ValidatedParetoObjective {
            plan: self,
            monoid,
            output_fronts,
            edge_fronts,
        })
    }

    /// Validate one edge front per quotient-class transition.
    ///
    /// Use [`Self::transition_front_index`] to populate the stable flat table.
    pub fn validate_transition_objective<'plan, 'objective, M: FiniteOrderedMonoid>(
        &'plan self,
        monoid: &'objective M,
        output_fronts: &'objective [WitnessedParetoFront],
        transition_fronts: &'objective [WitnessedParetoFront],
    ) -> Result<ValidatedTransitionParetoObjective<'plan, 'a, 'objective, M>, FrozenParetoError>
    {
        if transition_fronts.len() != self.transition_front_count() {
            return Err(FrozenParetoError::TransitionFrontCount);
        }
        for sort in 0..self.frozen.sort_count() {
            let range = self
                .frozen
                .class_range(sort as u32)
                .ok_or(FrozenParetoError::Artifact)?;
            for class in range.start..range.start + range.len {
                let output = self
                    .frozen
                    .output(class)
                    .ok_or(FrozenParetoError::Artifact)? as usize;
                if output >= output_fronts.len() {
                    return Err(FrozenParetoError::Output);
                }
            }
        }
        for front in output_fronts.iter().chain(transition_fronts) {
            validate_objective_front(monoid, front)?;
        }
        Ok(ValidatedTransitionParetoObjective {
            plan: self,
            monoid,
            output_fronts,
            transition_fronts,
        })
    }

    pub fn evaluate<M: FiniteOrderedMonoid>(
        &self,
        monoid: &M,
        output_fronts: &[WitnessedParetoFront],
        edge_fronts: &[WitnessedParetoFront],
        workspace: &mut WitnessedParetoWorkspace,
        mut compose_witness: impl FnMut(u32, u32, u32) -> u32,
    ) -> Result<Vec<Option<WitnessedParetoFront>>, FrozenParetoError> {
        if edge_fronts.len() != self.frozen.generator_count() {
            return Err(FrozenParetoError::EdgeFrontCount);
        }
        let mut fronts: Vec<Option<WitnessedParetoFront>> =
            vec![None; self.frozen.storage().classes];
        let capacity = workspace.capacity();
        let accumulator = &mut workspace.entries;
        for sort in (0..self.frozen.sort_count()).rev() {
            let range = self
                .frozen
                .class_range(sort as u32)
                .ok_or(FrozenParetoError::Artifact)?;
            for class in range.start..range.start + range.len {
                let output = self
                    .frozen
                    .output(class)
                    .ok_or(FrozenParetoError::Artifact)? as usize;
                let output_front = output_fronts.get(output).ok_or(FrozenParetoError::Output)?;
                if output_front.entries.len() > capacity {
                    return Err(OrderedResourceError::WorkspaceCapacity {
                        required: output_front.entries.len(),
                        capacity,
                    }
                    .into());
                }
                for entry in &output_front.entries {
                    validate_element(monoid.element_count(), entry.resource)?;
                }
                accumulator.clear();
                accumulator.extend_from_slice(&output_front.entries);
                for &generator in &self.outgoing[self.offsets[sort]..self.offsets[sort + 1]] {
                    let target =
                        self.frozen
                            .transition(generator, class)
                            .ok_or(FrozenParetoError::Artifact)? as usize;
                    let child = fronts
                        .get(target)
                        .and_then(Option::as_ref)
                        .ok_or(FrozenParetoError::Artifact)?;
                    for &edge in &edge_fronts[generator as usize].entries {
                        validate_element(monoid.element_count(), edge.resource)?;
                        for &suffix in &child.entries {
                            let resource = monoid.combine(edge.resource, suffix.resource);
                            validate_element(monoid.element_count(), resource)?;
                            insert_witnessed_bounded(
                                monoid,
                                accumulator,
                                capacity,
                                resource,
                                || compose_witness(generator, edge.witness, suffix.witness),
                            )?;
                        }
                    }
                }
                accumulator.sort_unstable_by_key(|entry| entry.resource);
                fronts[class as usize] = Some(WitnessedParetoFront {
                    entries: Box::from(accumulator.as_slice()),
                });
            }
        }
        Ok(fronts)
    }

    /// Compile entry-specific reachability and reclamation topology once.
    pub fn query<'plan>(
        &'plan self,
        entry_classes: &[u32],
    ) -> Result<FrozenParetoQueryPlan<'plan, 'a>, FrozenParetoError> {
        let sort_count = self.frozen.sort_count();
        let single_sort = if let [class] = entry_classes {
            Some(
                self.sort_for_class(*class)
                    .ok_or(FrozenParetoError::Artifact)?,
            )
        } else {
            None
        };
        let mut selected_counts = Vec::new();
        let mut selected_indices = Vec::new();
        if single_sort.is_none() {
            selected_counts.resize(sort_count + 1, 0_usize);
            let mut selected_sorts = Vec::with_capacity(entry_classes.len());
            for &class in entry_classes {
                let sort = self
                    .sort_for_class(class)
                    .ok_or(FrozenParetoError::Artifact)?;
                selected_sorts.push(sort);
                selected_counts[sort + 1] += 1;
            }
            for sort in 0..sort_count {
                selected_counts[sort + 1] += selected_counts[sort];
            }
            let mut selected_cursor = selected_counts[..sort_count].to_vec();
            selected_indices.resize(entry_classes.len(), 0_usize);
            for (index, &sort) in selected_sorts.iter().enumerate() {
                selected_indices[selected_cursor[sort]] = index;
                selected_cursor[sort] += 1;
            }
        }
        let mut last_reachable_source = vec![None; sort_count];

        let class_count = self.frozen.storage().classes;
        let mut reachable = vec![0_u64; class_count.div_ceil(64)];
        let mut reachable_classes = 0_usize;
        for &class in entry_classes {
            let word = &mut reachable[class as usize / 64];
            let mask = 1_u64 << (class as usize % 64);
            if *word & mask == 0 {
                *word |= mask;
                reachable_classes += 1;
            }
        }
        for sort in 0..sort_count {
            let range = self
                .frozen
                .class_range(sort as u32)
                .ok_or(FrozenParetoError::Artifact)?;
            for class in range.start..range.start + range.len {
                if reachable[class as usize / 64] & (1_u64 << (class as usize % 64)) == 0 {
                    continue;
                }
                for &generator in &self.outgoing[self.offsets[sort]..self.offsets[sort + 1]] {
                    let target_sort = self.generator_targets[generator as usize] as usize;
                    let slot = &mut last_reachable_source[target_sort];
                    *slot = Some(slot.map_or(sort, |old: usize| old.min(sort)));
                    let target =
                        self.frozen
                            .transition(generator, class)
                            .ok_or(FrozenParetoError::Artifact)? as usize;
                    let word = reachable
                        .get_mut(target / 64)
                        .ok_or(FrozenParetoError::Artifact)?;
                    let mask = 1_u64 << (target % 64);
                    if *word & mask == 0 {
                        *word |= mask;
                        reachable_classes += 1;
                    }
                }
            }
        }
        let mut release_offsets = vec![0_usize; sort_count + 1];
        for (target, source) in last_reachable_source.iter().enumerate() {
            release_offsets[source.unwrap_or(target) + 1] += 1;
        }
        for sort in 0..sort_count {
            release_offsets[sort + 1] += release_offsets[sort];
        }
        let mut release_cursor = release_offsets[..sort_count].to_vec();
        let mut release_targets = vec![0_u32; sort_count];
        for (target, source) in last_reachable_source.iter().enumerate() {
            let release_sort = source.unwrap_or(target);
            release_targets[release_cursor[release_sort]] = target as u32;
            release_cursor[release_sort] += 1;
        }

        let mut reachable_offsets = vec![0_usize; sort_count + 1];
        let mut reachable_class_ids = Vec::with_capacity(reachable_classes);
        for sort in 0..sort_count {
            let range = self
                .frozen
                .class_range(sort as u32)
                .ok_or(FrozenParetoError::Artifact)?;
            for class in range.start..range.start + range.len {
                if reachable[class as usize / 64] & (1_u64 << (class as usize % 64)) != 0 {
                    reachable_class_ids.push(class);
                }
            }
            reachable_offsets[sort + 1] = reachable_class_ids.len();
        }
        let mut target_offsets = Vec::with_capacity(reachable_classes + 1);
        let mut target_locals = Vec::new();
        target_offsets.push(0);
        for sort in 0..sort_count {
            for &class in &reachable_class_ids[reachable_offsets[sort]..reachable_offsets[sort + 1]]
            {
                for &generator in &self.outgoing[self.offsets[sort]..self.offsets[sort + 1]] {
                    let target = self
                        .frozen
                        .transition(generator, class)
                        .ok_or(FrozenParetoError::Artifact)?;
                    let target_sort = self.generator_targets[generator as usize] as usize;
                    let target_classes = &reachable_class_ids
                        [reachable_offsets[target_sort]..reachable_offsets[target_sort + 1]];
                    let target_local = target_classes
                        .binary_search(&target)
                        .map_err(|_| FrozenParetoError::Artifact)?;
                    target_locals.push(target_local as u32);
                }
                target_offsets.push(target_locals.len());
            }
        }

        Ok(FrozenParetoQueryPlan {
            plan: self,
            entry_classes: entry_classes.into(),
            single_sort,
            selected_counts: selected_counts.into_boxed_slice(),
            selected_indices: selected_indices.into_boxed_slice(),
            reachable_offsets: reachable_offsets.into_boxed_slice(),
            reachable_class_ids: reachable_class_ids.into_boxed_slice(),
            target_offsets: target_offsets.into_boxed_slice(),
            target_locals: target_locals.into_boxed_slice(),
            release_offsets: release_offsets.into_boxed_slice(),
            release_targets: release_targets.into_boxed_slice(),
            reachable_classes,
        })
    }

    /// Evaluate selected quotient classes with one-shot topology preparation.
    pub fn evaluate_entries<M: FiniteOrderedMonoid>(
        &self,
        entry_classes: &[u32],
        monoid: &M,
        output_fronts: &[WitnessedParetoFront],
        edge_fronts: &[WitnessedParetoFront],
        workspace: &mut WitnessedParetoWorkspace,
        compose_witness: impl FnMut(u32, u32, u32) -> u32,
    ) -> Result<(Vec<WitnessedParetoFront>, FrozenParetoEvaluationMetrics), FrozenParetoError> {
        self.query(entry_classes)?.evaluate(
            monoid,
            output_fronts,
            edge_fronts,
            workspace,
            compose_witness,
        )
    }

    fn sort_for_class(&self, class: u32) -> Option<usize> {
        let mut low = 0_usize;
        let mut high = self.frozen.sort_count();
        while low < high {
            let middle = low + (high - low) / 2;
            let range = self.frozen.class_range(middle as u32)?;
            if class < range.start {
                high = middle;
            } else if class >= range.start + range.len {
                low = middle + 1;
            } else {
                return Some(middle);
            }
        }
        None
    }
}

impl FrozenParetoQueryPlan<'_, '_> {
    /// Evaluate only the prepared classes while reclaiming every sort slab at
    /// its exact last reachable predecessor.
    pub fn evaluate<M: FiniteOrderedMonoid>(
        &self,
        monoid: &M,
        output_fronts: &[WitnessedParetoFront],
        edge_fronts: &[WitnessedParetoFront],
        workspace: &mut WitnessedParetoWorkspace,
        compose_witness: impl FnMut(u32, u32, u32) -> u32,
    ) -> Result<(Vec<WitnessedParetoFront>, FrozenParetoEvaluationMetrics), FrozenParetoError> {
        self.evaluate_legacy_impl::<false, M>(
            monoid,
            output_fronts,
            edge_fronts,
            workspace,
            compose_witness,
        )
    }

    /// Evaluate a once-validated objective without repeating resource range
    /// and canonicality checks in the class/generator loops.
    pub fn evaluate_validated<M: FiniteOrderedMonoid>(
        &self,
        objective: &ValidatedParetoObjective<'_, '_, '_, M>,
        workspace: &mut WitnessedParetoWorkspace,
        compose_witness: impl FnMut(u32, u32, u32) -> u32,
    ) -> Result<(Vec<WitnessedParetoFront>, FrozenParetoEvaluationMetrics), FrozenParetoError> {
        if !std::ptr::eq(self.plan, objective.plan) {
            return Err(FrozenParetoError::Artifact);
        }
        self.evaluate_legacy_impl::<true, M>(
            objective.monoid,
            objective.output_fronts,
            objective.edge_fronts,
            workspace,
            compose_witness,
        )
    }

    /// Evaluate class-local transition fronts after checking them in this call.
    pub fn evaluate_transitions<M: FiniteOrderedMonoid>(
        &self,
        monoid: &M,
        output_fronts: &[WitnessedParetoFront],
        transition_fronts: &[WitnessedParetoFront],
        workspace: &mut WitnessedParetoWorkspace,
        compose_witness: impl FnMut(u32, u32, u32) -> u32,
    ) -> Result<(Vec<WitnessedParetoFront>, FrozenParetoEvaluationMetrics), FrozenParetoError> {
        self.evaluate_impl::<false, true, M>(
            monoid,
            output_fronts,
            transition_fronts,
            workspace,
            compose_witness,
        )
    }

    /// Evaluate a once-validated class-local transition objective.
    pub fn evaluate_transitions_validated<M: FiniteOrderedMonoid>(
        &self,
        objective: &ValidatedTransitionParetoObjective<'_, '_, '_, M>,
        workspace: &mut WitnessedParetoWorkspace,
        compose_witness: impl FnMut(u32, u32, u32) -> u32,
    ) -> Result<(Vec<WitnessedParetoFront>, FrozenParetoEvaluationMetrics), FrozenParetoError> {
        if !std::ptr::eq(self.plan, objective.plan) {
            return Err(FrozenParetoError::Artifact);
        }
        self.evaluate_impl::<true, true, M>(
            objective.monoid,
            objective.output_fronts,
            objective.transition_fronts,
            workspace,
            compose_witness,
        )
    }

    // Keep the generator-wide specialization separate from the richer
    // transition objective. This body carries no state-local indexing, so a
    // caller that does not need it executes none of its instructions.
    fn evaluate_legacy_impl<const VALIDATED: bool, M: FiniteOrderedMonoid>(
        &self,
        monoid: &M,
        output_fronts: &[WitnessedParetoFront],
        edge_fronts: &[WitnessedParetoFront],
        workspace: &mut WitnessedParetoWorkspace,
        mut compose_witness: impl FnMut(u32, u32, u32) -> u32,
    ) -> Result<(Vec<WitnessedParetoFront>, FrozenParetoEvaluationMetrics), FrozenParetoError> {
        if edge_fronts.len() != self.plan.frozen.generator_count() {
            return Err(FrozenParetoError::EdgeFrontCount);
        }
        if self.entry_classes.is_empty() {
            return Ok((Vec::new(), FrozenParetoEvaluationMetrics::default()));
        }
        workspace.prepare_frozen(self)?;
        let sort_count = self.plan.frozen.sort_count();
        let capacity = workspace.capacity();
        let WitnessedParetoWorkspace {
            entries: accumulator,
            slabs,
            planned_slabs,
            live_slabs,
            planning_live: _,
            free_slabs: _,
            slab_spans,
            retained_entries,
            retained_spans,
            sort_capacity_hints,
            sort_live_classes,
            sort_live_entries,
        } = workspace;
        let mut metrics = FrozenParetoEvaluationMetrics {
            reachable_classes: self.reachable_classes,
            ..FrozenParetoEvaluationMetrics::default()
        };
        let mut live_classes = 0_usize;
        let mut live_entries = 0_usize;

        #[cfg(test)]
        let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();

        for sort in (0..sort_count).rev() {
            let reachable_classes = &self.reachable_class_ids
                [self.reachable_offsets[sort]..self.reachable_offsets[sort + 1]];
            let slab = planned_slabs[sort];
            if !reachable_classes.is_empty() {
                if slab == NO_SLAB
                    || live_slabs.contains(&slab)
                    || !slabs[slab as usize].is_empty()
                    || !slab_spans[slab as usize].is_empty()
                {
                    return Err(FrozenParetoError::Artifact);
                }
                live_slabs[sort] = slab;
            }
            for (class_local, &class) in reachable_classes.iter().enumerate() {
                let output = self
                    .plan
                    .frozen
                    .output(class)
                    .ok_or(FrozenParetoError::Artifact)? as usize;
                let output_front = output_fronts.get(output).ok_or(FrozenParetoError::Output)?;
                if output_front.entries.len() > capacity {
                    return Err(OrderedResourceError::WorkspaceCapacity {
                        required: output_front.entries.len(),
                        capacity,
                    }
                    .into());
                }
                if !VALIDATED {
                    for entry in &output_front.entries {
                        validate_element(monoid.element_count(), entry.resource)?;
                    }
                }
                accumulator.clear();
                accumulator.extend_from_slice(&output_front.entries);
                let global_local = self.reachable_offsets[sort] + class_local;
                let target_locals = &self.target_locals
                    [self.target_offsets[global_local]..self.target_offsets[global_local + 1]];
                for (edge_local, &generator) in self.plan.outgoing
                    [self.plan.offsets[sort]..self.plan.offsets[sort + 1]]
                    .iter()
                    .enumerate()
                {
                    let target_sort = self.plan.generator_targets[generator as usize] as usize;
                    let target_local = target_locals[edge_local] as usize;
                    let target_slab = live_slabs[target_sort];
                    if target_slab == NO_SLAB {
                        return Err(FrozenParetoError::Artifact);
                    }
                    let child_span = slab_spans[target_slab as usize]
                        .get(target_local)
                        .copied()
                        .ok_or(FrozenParetoError::Artifact)?;
                    let child_start = child_span.start as usize;
                    let child_end = child_start + child_span.len as usize;
                    let child = slabs[target_slab as usize]
                        .get(child_start..child_end)
                        .ok_or(FrozenParetoError::Artifact)?;
                    for &edge in &edge_fronts[generator as usize].entries {
                        if !VALIDATED {
                            validate_element(monoid.element_count(), edge.resource)?;
                        }
                        for &suffix in child {
                            let resource = monoid.combine(edge.resource, suffix.resource);
                            if !VALIDATED {
                                validate_element(monoid.element_count(), resource)?;
                            }
                            insert_witnessed_bounded(
                                monoid,
                                accumulator,
                                capacity,
                                resource,
                                || compose_witness(generator, edge.witness, suffix.witness),
                            )?;
                        }
                    }
                }
                accumulator.sort_unstable_by_key(|entry| entry.resource);
                let current = &mut slabs[slab as usize];
                let span = make_front_span(current.len(), accumulator.len())?;
                current.extend_from_slice(accumulator);
                let spans = &mut slab_spans[slab as usize];
                debug_assert_eq!(spans.len(), class_local);
                spans.push(span);
            }

            let local_for_index = |index: usize| -> Result<usize, FrozenParetoError> {
                reachable_classes
                    .binary_search(&self.entry_classes[index])
                    .map_err(|_| FrozenParetoError::Artifact)
            };
            let mut removed_single_entries = 0_usize;
            let mut removed_single_class = 0_usize;
            match self.single_sort {
                Some(selected_sort) if selected_sort == sort => {
                    let local = local_for_index(0)?;
                    let span = slab_spans[slab as usize][local];
                    let start = span.start as usize;
                    let end = start + span.len as usize;
                    let retained = make_front_span(retained_entries.len(), span.len as usize)?;
                    retained_entries.extend_from_slice(
                        slabs[slab as usize]
                            .get(start..end)
                            .ok_or(FrozenParetoError::Artifact)?,
                    );
                    retained_spans[0] = retained;
                    metrics.retained_entries = span.len as usize;
                    removed_single_entries = span.len as usize;
                    removed_single_class = 1;
                    slab_spans[slab as usize][local].len = 0;
                }
                Some(_) => {}
                None => {
                    for &index in &self.selected_indices
                        [self.selected_counts[sort]..self.selected_counts[sort + 1]]
                    {
                        let local = local_for_index(index)?;
                        let span = slab_spans[slab as usize][local];
                        let start = span.start as usize;
                        let end = start + span.len as usize;
                        let retained = make_front_span(retained_entries.len(), span.len as usize)?;
                        retained_entries.extend_from_slice(
                            slabs[slab as usize]
                                .get(start..end)
                                .ok_or(FrozenParetoError::Artifact)?,
                        );
                        retained_spans[index] = retained;
                        metrics.retained_entries += span.len as usize;
                    }
                }
            }
            sort_live_classes[sort] = reachable_classes.len() - removed_single_class;
            sort_live_entries[sort] = if slab == NO_SLAB {
                0
            } else {
                slabs[slab as usize].len() - removed_single_entries
            };
            sort_capacity_hints[sort] = if slab == NO_SLAB {
                0
            } else {
                sort_capacity_hints[sort].max(slabs[slab as usize].len())
            };
            live_classes += sort_live_classes[sort];
            live_entries += sort_live_entries[sort];
            metrics.peak_live_classes = metrics.peak_live_classes.max(live_classes);
            metrics.peak_live_entries = metrics.peak_live_entries.max(live_entries);

            for &target in
                &self.release_targets[self.release_offsets[sort]..self.release_offsets[sort + 1]]
            {
                let target = target as usize;
                let target_slab = live_slabs[target];
                if target_slab != NO_SLAB {
                    live_classes -= sort_live_classes[target];
                    live_entries -= sort_live_entries[target];
                    slabs[target_slab as usize].clear();
                    slab_spans[target_slab as usize].clear();
                    live_slabs[target] = NO_SLAB;
                }
            }
        }

        #[cfg(test)]
        drop(_allocation_guard);

        let mut retained = Vec::with_capacity(retained_spans.len());
        for &span in retained_spans.iter() {
            let start = span.start as usize;
            let end = start + span.len as usize;
            retained.push(WitnessedParetoFront {
                entries: retained_entries
                    .get(start..end)
                    .ok_or(FrozenParetoError::Artifact)?
                    .into(),
            });
        }
        Ok((retained, metrics))
    }

    fn evaluate_impl<
        const VALIDATED: bool,
        const TRANSITION_FRONTS: bool,
        M: FiniteOrderedMonoid,
    >(
        &self,
        monoid: &M,
        output_fronts: &[WitnessedParetoFront],
        edge_fronts: &[WitnessedParetoFront],
        workspace: &mut WitnessedParetoWorkspace,
        mut compose_witness: impl FnMut(u32, u32, u32) -> u32,
    ) -> Result<(Vec<WitnessedParetoFront>, FrozenParetoEvaluationMetrics), FrozenParetoError> {
        let expected_fronts = if TRANSITION_FRONTS {
            self.plan.transition_front_count()
        } else {
            self.plan.frozen.generator_count()
        };
        if edge_fronts.len() != expected_fronts {
            return Err(if TRANSITION_FRONTS {
                FrozenParetoError::TransitionFrontCount
            } else {
                FrozenParetoError::EdgeFrontCount
            });
        }
        if self.entry_classes.is_empty() {
            return Ok((Vec::new(), FrozenParetoEvaluationMetrics::default()));
        }
        workspace.prepare_frozen(self)?;
        let sort_count = self.plan.frozen.sort_count();
        let capacity = workspace.capacity();
        let WitnessedParetoWorkspace {
            entries: accumulator,
            slabs,
            planned_slabs,
            live_slabs,
            planning_live: _,
            free_slabs: _,
            slab_spans,
            retained_entries,
            retained_spans,
            sort_capacity_hints,
            sort_live_classes,
            sort_live_entries,
        } = workspace;
        let mut metrics = FrozenParetoEvaluationMetrics {
            reachable_classes: self.reachable_classes,
            ..FrozenParetoEvaluationMetrics::default()
        };
        let mut live_classes = 0_usize;
        let mut live_entries = 0_usize;

        #[cfg(test)]
        let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();

        for sort in (0..sort_count).rev() {
            let sort_class_start = if TRANSITION_FRONTS {
                self.plan
                    .frozen
                    .class_range(sort as u32)
                    .ok_or(FrozenParetoError::Artifact)?
                    .start
            } else {
                0
            };
            let sort_degree = self.plan.offsets[sort + 1] - self.plan.offsets[sort];
            let reachable_classes = &self.reachable_class_ids
                [self.reachable_offsets[sort]..self.reachable_offsets[sort + 1]];
            let slab = planned_slabs[sort];
            if !reachable_classes.is_empty() {
                if slab == NO_SLAB
                    || live_slabs.contains(&slab)
                    || !slabs[slab as usize].is_empty()
                    || !slab_spans[slab as usize].is_empty()
                {
                    return Err(FrozenParetoError::Artifact);
                }
                live_slabs[sort] = slab;
            }
            for (class_local, &class) in reachable_classes.iter().enumerate() {
                let transition_front_base = if TRANSITION_FRONTS {
                    self.plan.transition_sort_offsets[sort]
                        + (class - sort_class_start) as usize * sort_degree
                } else {
                    0
                };
                let output = self
                    .plan
                    .frozen
                    .output(class)
                    .ok_or(FrozenParetoError::Artifact)? as usize;
                let output_front = output_fronts.get(output).ok_or(FrozenParetoError::Output)?;
                if output_front.entries.len() > capacity {
                    return Err(OrderedResourceError::WorkspaceCapacity {
                        required: output_front.entries.len(),
                        capacity,
                    }
                    .into());
                }
                if !VALIDATED {
                    for entry in &output_front.entries {
                        validate_element(monoid.element_count(), entry.resource)?;
                    }
                }
                accumulator.clear();
                accumulator.extend_from_slice(&output_front.entries);
                let global_local = self.reachable_offsets[sort] + class_local;
                let target_locals = &self.target_locals
                    [self.target_offsets[global_local]..self.target_offsets[global_local + 1]];
                if TRANSITION_FRONTS {
                    for (edge_local, &generator) in self.plan.outgoing
                        [self.plan.offsets[sort]..self.plan.offsets[sort + 1]]
                        .iter()
                        .enumerate()
                    {
                        let target_sort = self.plan.generator_targets[generator as usize] as usize;
                        let target_local = target_locals[edge_local] as usize;
                        let target_slab = live_slabs[target_sort];
                        if target_slab == NO_SLAB {
                            return Err(FrozenParetoError::Artifact);
                        }
                        let child_span = slab_spans[target_slab as usize]
                            .get(target_local)
                            .copied()
                            .ok_or(FrozenParetoError::Artifact)?;
                        let child_start = child_span.start as usize;
                        let child_end = child_start + child_span.len as usize;
                        let child = slabs[target_slab as usize]
                            .get(child_start..child_end)
                            .ok_or(FrozenParetoError::Artifact)?;
                        for &edge in &edge_fronts[transition_front_base + edge_local].entries {
                            if !VALIDATED {
                                validate_element(monoid.element_count(), edge.resource)?;
                            }
                            for &suffix in child {
                                let resource = monoid.combine(edge.resource, suffix.resource);
                                if !VALIDATED {
                                    validate_element(monoid.element_count(), resource)?;
                                }
                                insert_witnessed_bounded(
                                    monoid,
                                    accumulator,
                                    capacity,
                                    resource,
                                    || compose_witness(generator, edge.witness, suffix.witness),
                                )?;
                            }
                        }
                    }
                } else {
                    for (edge_local, &generator) in self.plan.outgoing
                        [self.plan.offsets[sort]..self.plan.offsets[sort + 1]]
                        .iter()
                        .enumerate()
                    {
                        let target_sort = self.plan.generator_targets[generator as usize] as usize;
                        let target_local = target_locals[edge_local] as usize;
                        let target_slab = live_slabs[target_sort];
                        if target_slab == NO_SLAB {
                            return Err(FrozenParetoError::Artifact);
                        }
                        let child_span = slab_spans[target_slab as usize]
                            .get(target_local)
                            .copied()
                            .ok_or(FrozenParetoError::Artifact)?;
                        let child_start = child_span.start as usize;
                        let child_end = child_start + child_span.len as usize;
                        let child = slabs[target_slab as usize]
                            .get(child_start..child_end)
                            .ok_or(FrozenParetoError::Artifact)?;
                        for &edge in &edge_fronts[generator as usize].entries {
                            if !VALIDATED {
                                validate_element(monoid.element_count(), edge.resource)?;
                            }
                            for &suffix in child {
                                let resource = monoid.combine(edge.resource, suffix.resource);
                                if !VALIDATED {
                                    validate_element(monoid.element_count(), resource)?;
                                }
                                insert_witnessed_bounded(
                                    monoid,
                                    accumulator,
                                    capacity,
                                    resource,
                                    || compose_witness(generator, edge.witness, suffix.witness),
                                )?;
                            }
                        }
                    }
                }
                accumulator.sort_unstable_by_key(|entry| entry.resource);
                let current = &mut slabs[slab as usize];
                let span = make_front_span(current.len(), accumulator.len())?;
                current.extend_from_slice(accumulator);
                let spans = &mut slab_spans[slab as usize];
                debug_assert_eq!(spans.len(), class_local);
                spans.push(span);
            }

            let local_for_index = |index: usize| -> Result<usize, FrozenParetoError> {
                reachable_classes
                    .binary_search(&self.entry_classes[index])
                    .map_err(|_| FrozenParetoError::Artifact)
            };
            let mut removed_single_entries = 0_usize;
            let mut removed_single_class = 0_usize;
            match self.single_sort {
                Some(selected_sort) if selected_sort == sort => {
                    let local = local_for_index(0)?;
                    let span = slab_spans[slab as usize][local];
                    let start = span.start as usize;
                    let end = start + span.len as usize;
                    let retained = make_front_span(retained_entries.len(), span.len as usize)?;
                    retained_entries.extend_from_slice(
                        slabs[slab as usize]
                            .get(start..end)
                            .ok_or(FrozenParetoError::Artifact)?,
                    );
                    retained_spans[0] = retained;
                    metrics.retained_entries = span.len as usize;
                    removed_single_entries = span.len as usize;
                    removed_single_class = 1;
                    slab_spans[slab as usize][local].len = 0;
                }
                Some(_) => {}
                None => {
                    for &index in &self.selected_indices
                        [self.selected_counts[sort]..self.selected_counts[sort + 1]]
                    {
                        let local = local_for_index(index)?;
                        let span = slab_spans[slab as usize][local];
                        let start = span.start as usize;
                        let end = start + span.len as usize;
                        let retained = make_front_span(retained_entries.len(), span.len as usize)?;
                        retained_entries.extend_from_slice(
                            slabs[slab as usize]
                                .get(start..end)
                                .ok_or(FrozenParetoError::Artifact)?,
                        );
                        retained_spans[index] = retained;
                        metrics.retained_entries += span.len as usize;
                    }
                }
            }
            sort_live_classes[sort] = reachable_classes.len() - removed_single_class;
            sort_live_entries[sort] = if slab == NO_SLAB {
                0
            } else {
                slabs[slab as usize].len() - removed_single_entries
            };
            sort_capacity_hints[sort] = if slab == NO_SLAB {
                0
            } else {
                sort_capacity_hints[sort].max(slabs[slab as usize].len())
            };
            live_classes += sort_live_classes[sort];
            live_entries += sort_live_entries[sort];
            metrics.peak_live_classes = metrics.peak_live_classes.max(live_classes);
            metrics.peak_live_entries = metrics.peak_live_entries.max(live_entries);

            for &target in
                &self.release_targets[self.release_offsets[sort]..self.release_offsets[sort + 1]]
            {
                let target = target as usize;
                let target_slab = live_slabs[target];
                if target_slab != NO_SLAB {
                    live_classes -= sort_live_classes[target];
                    live_entries -= sort_live_entries[target];
                    slabs[target_slab as usize].clear();
                    slab_spans[target_slab as usize].clear();
                    live_slabs[target] = NO_SLAB;
                }
            }
        }

        #[cfg(test)]
        drop(_allocation_guard);

        let mut retained = Vec::with_capacity(retained_spans.len());
        for &span in retained_spans.iter() {
            let start = span.start as usize;
            let end = start + span.len as usize;
            retained.push(WitnessedParetoFront {
                entries: retained_entries
                    .get(start..end)
                    .ok_or(FrozenParetoError::Artifact)?
                    .into(),
            });
        }
        Ok((retained, metrics))
    }
}

pub fn evaluate_frozen_pareto_dag<M: FiniteOrderedMonoid>(
    frozen: &FrozenObservation,
    monoid: &M,
    output_fronts: &[WitnessedParetoFront],
    edge_fronts: &[WitnessedParetoFront],
    workspace: &mut WitnessedParetoWorkspace,
    compose_witness: impl FnMut(u32, u32, u32) -> u32,
) -> Result<Vec<Option<WitnessedParetoFront>>, FrozenParetoError> {
    FrozenParetoPlan::new(frozen)?.evaluate(
        monoid,
        output_fronts,
        edge_fronts,
        workspace,
        compose_witness,
    )
}

fn make_front_span(start: usize, len: usize) -> Result<FrontSpan, OrderedResourceError> {
    Ok(FrontSpan {
        start: u32::try_from(start).map_err(|_| OrderedResourceError::Overflow)?,
        len: u32::try_from(len).map_err(|_| OrderedResourceError::Overflow)?,
    })
}

#[inline]
fn insert_witnessed_bounded<M: FiniteOrderedMonoid>(
    monoid: &M,
    entries: &mut Vec<ParetoWitness>,
    capacity: usize,
    resource: u32,
    make_witness: impl FnOnce() -> u32,
) -> Result<(), OrderedResourceError> {
    if let [current] = entries.as_mut_slice() {
        if monoid.leq(current.resource, resource) {
            return Ok(());
        }
        if monoid.leq(resource, current.resource) {
            *current = ParetoWitness {
                resource,
                witness: make_witness(),
            };
            return Ok(());
        }
    } else if entries
        .iter()
        .any(|entry| monoid.leq(entry.resource, resource))
    {
        return Ok(());
    } else if entries.len() > 1 {
        entries.retain(|entry| !monoid.leq(resource, entry.resource));
    }
    if entries.len() == capacity {
        return Err(OrderedResourceError::WorkspaceCapacity {
            required: capacity.saturating_add(1),
            capacity,
        });
    }
    entries.push(ParetoWitness {
        resource,
        witness: make_witness(),
    });
    Ok(())
}

#[inline]
fn insert_witnessed<M: FiniteOrderedMonoid>(
    monoid: &M,
    entries: &mut Vec<ParetoWitness>,
    candidate: ParetoWitness,
) {
    if entries
        .iter()
        .any(|entry| monoid.leq(entry.resource, candidate.resource))
    {
        return;
    }
    entries.retain(|entry| !monoid.leq(candidate.resource, entry.resource));
    entries.push(candidate);
}

impl ParetoWorkspace {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            elements: Vec::with_capacity(capacity),
        }
    }

    pub fn capacity(&self) -> usize {
        self.elements.capacity()
    }

    pub fn choice<'a, M: FiniteOrderedMonoid>(
        &'a mut self,
        monoid: &M,
        left: &ParetoFront,
        right: &ParetoFront,
    ) -> Result<&'a [u32], OrderedResourceError> {
        left.validate_resources(monoid)?;
        right.validate_resources(monoid)?;
        let required = left
            .elements
            .len()
            .checked_add(right.elements.len())
            .ok_or(OrderedResourceError::Overflow)?;
        self.prepare(required)?;
        for &candidate in left.elements.iter().chain(right.elements.iter()) {
            insert_minimal(monoid, &mut self.elements, candidate);
        }
        self.elements.sort_unstable();
        Ok(&self.elements)
    }

    pub fn compose<'a, M: FiniteOrderedMonoid>(
        &'a mut self,
        monoid: &M,
        left: &ParetoFront,
        right: &ParetoFront,
    ) -> Result<&'a [u32], OrderedResourceError> {
        left.validate_resources(monoid)?;
        right.validate_resources(monoid)?;
        let required = left
            .elements
            .len()
            .checked_mul(right.elements.len())
            .ok_or(OrderedResourceError::Overflow)?;
        self.prepare(required)?;
        for &left_element in &left.elements {
            for &right_element in &right.elements {
                let candidate = monoid.combine(left_element, right_element);
                validate_element(monoid.element_count(), candidate)?;
                insert_minimal(monoid, &mut self.elements, candidate);
            }
        }
        self.elements.sort_unstable();
        Ok(&self.elements)
    }

    fn prepare(&mut self, required: usize) -> Result<(), OrderedResourceError> {
        let capacity = self.elements.capacity();
        if required > capacity {
            return Err(OrderedResourceError::WorkspaceCapacity { required, capacity });
        }
        self.elements.clear();
        Ok(())
    }
}

impl ParetoObservationTable {
    pub fn new(
        fronts: impl IntoIterator<Item = ParetoFront>,
    ) -> Result<Self, OrderedResourceError> {
        let iterator = fronts.into_iter();
        let capacity = iterator.size_hint().1.unwrap_or(iterator.size_hint().0);
        let mut indexed = Vec::with_capacity(capacity);
        for (state, front) in iterator.enumerate() {
            indexed.push((state, front));
        }
        let state_count = indexed.len();
        if state_count > u32::MAX as usize {
            return Err(OrderedResourceError::Overflow);
        }
        indexed.sort_unstable_by(|left, right| left.1.elements.cmp(&right.1.elements));

        let mut observations = vec![0_u32; state_count];
        let mut unique = Vec::with_capacity(state_count);
        for (state, front) in indexed {
            if unique.last() != Some(&front) {
                if unique.len() == u32::MAX as usize {
                    return Err(OrderedResourceError::Overflow);
                }
                unique.push(front);
            }
            observations[state] = (unique.len() - 1) as u32;
        }
        unique.shrink_to_fit();
        Ok(Self {
            observations: observations.into_boxed_slice(),
            fronts: unique.into_boxed_slice(),
        })
    }

    pub fn observations(&self) -> &[u32] {
        &self.observations
    }

    pub fn fronts(&self) -> &[ParetoFront] {
        &self.fronts
    }

    pub fn front(&self, observation: u32) -> Option<&ParetoFront> {
        self.fronts.get(observation as usize)
    }

    pub fn into_parts(self) -> (Box<[u32]>, ParetoResponseDictionary) {
        (
            self.observations,
            ParetoResponseDictionary {
                fronts: self.fronts,
            },
        )
    }
}

impl ParetoResponseDictionary {
    pub fn fronts(&self) -> &[ParetoFront] {
        &self.fronts
    }

    pub fn front(&self, observation: u32) -> Option<&ParetoFront> {
        self.fronts.get(observation as usize)
    }
}

impl ParetoFront {
    pub fn new<M: FiniteOrderedMonoid>(
        monoid: &M,
        candidates: impl IntoIterator<Item = u32>,
    ) -> Result<Self, OrderedResourceError> {
        let candidates = candidates.into_iter();
        let mut elements = Vec::with_capacity(candidates.size_hint().0);
        for candidate in candidates {
            validate_element(monoid.element_count(), candidate)?;
            insert_minimal(monoid, &mut elements, candidate);
        }
        elements.sort_unstable();
        Ok(Self {
            elements: elements.into_boxed_slice(),
        })
    }

    pub fn identity<M: FiniteOrderedMonoid>(monoid: &M) -> Result<Self, OrderedResourceError> {
        Self::new(monoid, [monoid.identity()])
    }

    pub fn elements(&self) -> &[u32] {
        &self.elements
    }

    #[inline]
    fn validate_resources<M: FiniteOrderedMonoid>(
        &self,
        monoid: &M,
    ) -> Result<(), OrderedResourceError> {
        // Private storage is sorted, so the largest resource bounds the domain.
        if let Some(&element) = self.elements.last() {
            validate_element(monoid.element_count(), element)?;
        }
        Ok(())
    }

    pub fn choice<M: FiniteOrderedMonoid>(
        &self,
        monoid: &M,
        other: &Self,
    ) -> Result<Self, OrderedResourceError> {
        self.validate_resources(monoid)?;
        other.validate_resources(monoid)?;
        let mut elements = Vec::with_capacity(self.elements.len() + other.elements.len());
        for &candidate in self.elements.iter().chain(other.elements.iter()) {
            insert_minimal(monoid, &mut elements, candidate);
        }
        elements.sort_unstable();
        Ok(Self {
            elements: elements.into_boxed_slice(),
        })
    }

    pub fn compose<M: FiniteOrderedMonoid>(
        &self,
        monoid: &M,
        other: &Self,
    ) -> Result<Self, OrderedResourceError> {
        self.validate_resources(monoid)?;
        other.validate_resources(monoid)?;
        let capacity = self
            .elements
            .len()
            .checked_mul(other.elements.len())
            .ok_or(OrderedResourceError::Overflow)?;
        let mut elements = Vec::with_capacity(capacity);
        for &left in self.elements.iter() {
            for &right in other.elements.iter() {
                let candidate = monoid.combine(left, right);
                validate_element(monoid.element_count(), candidate)?;
                insert_minimal(monoid, &mut elements, candidate);
            }
        }
        elements.sort_unstable();
        Ok(Self {
            elements: elements.into_boxed_slice(),
        })
    }

    pub fn admits<M: FiniteOrderedMonoid>(
        &self,
        monoid: &M,
        budget: u32,
    ) -> Result<bool, OrderedResourceError> {
        validate_element(monoid.element_count(), budget)?;
        self.validate_resources(monoid)?;
        Ok(self
            .elements
            .iter()
            .any(|&element| monoid.leq(element, budget)))
    }
}

#[inline]
fn insert_minimal<M: FiniteOrderedMonoid>(monoid: &M, elements: &mut Vec<u32>, candidate: u32) {
    if elements
        .iter()
        .any(|&element| monoid.leq(element, candidate))
    {
        return;
    }
    elements.retain(|element| !monoid.leq(candidate, *element));
    elements.push(candidate);
}

#[cfg(test)]
mod tests;
