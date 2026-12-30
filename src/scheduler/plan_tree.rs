//! The tree of partial plans that a layered search keeps, and the largest plan
//! that ends in each of its layers.

use super::room::{refused, Held};
use super::{ScheduleState, SchedulerError, NONE};
use crate::scheduler_dominance::grow_within;

/// One choice of a partial plan. Options are numbered demand by demand, so the
/// option tells its demand.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(super) struct PlanNode {
    /// The node of the choice before this one, or [`NONE`].
    pub(super) parent: u32,
    pub(super) option: u32,
}

const _: () = assert!(std::mem::size_of::<PlanNode>() == 8);
const _: () = assert!(std::mem::align_of::<PlanNode>() == 4);

/// The largest partial plan that ends in a layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct LayerPlan {
    /// The plan's last node, the first of those with as many choices.
    pub(super) node: u32,
    /// How many choices the search counted in its state, apart from the nodes.
    pub(super) counted: u32,
}

/// The largest plan of each finished layer that added a node. When memory for
/// all of them is refused, or there is one layer, only the largest of them is kept,
/// which needs none.
#[derive(Debug, Default)]
pub(super) struct LayerPlans {
    each: Vec<LayerPlan>,
    /// Whether `each` has room for every layer.
    listed: bool,
    largest: Option<LayerPlan>,
}

impl LayerPlans {
    /// Starts a search of `layers` layers. Returns false when the memory for all of
    /// their plans is refused.
    pub(super) fn begin(&mut self, layers: usize) -> bool {
        self.each.clear();
        self.largest = None;
        // The one plan of a single layer is the largest.
        self.listed = layers > 1 && grow_within(&mut self.each, layers, layers);
        self.listed || layers <= 1
    }

    /// Adds the largest plan of the next layer.
    pub(super) fn add(&mut self, plan: LayerPlan) {
        if (self.largest).is_none_or(|largest| plan.counted > largest.counted) {
            self.largest = Some(plan);
        }
        if self.listed {
            self.each.push(plan);
        }
    }

    /// Every plan that is kept; one can come twice.
    fn all(&mut self) -> impl Iterator<Item = &mut LayerPlan> {
        self.each.iter_mut().chain(&mut self.largest)
    }

    /// The plans in the order of the layers, or the largest alone.
    pub(super) fn as_slice(&self) -> &[LayerPlan] {
        match self.listed {
            true => &self.each,
            false => self.largest.as_slice(),
        }
    }
}

/// The partial plans of the finished layers of a search.
#[derive(Clone, Copy)]
pub(super) struct FinishedPlans<'a> {
    pub(super) nodes: &'a [PlanNode],
    pub(super) layers: &'a [LayerPlan],
}

impl FinishedPlans<'static> {
    /// Those of a search that finished no layer.
    pub(super) const NONE: Self = Self {
        nodes: &[],
        layers: &[],
    };
}

/// The options of the plan that ends in the node `end`, from the last to the
/// first.
pub(super) fn chain(nodes: &[PlanNode], end: u32) -> impl Iterator<Item = u32> + '_ {
    let mut cursor = end;
    std::iter::from_fn(move || {
        let node = (cursor != NONE).then(|| &nodes[cursor as usize])?;
        cursor = node.parent;
        Some(node.option)
    })
}

/// The nodes of a search, each after its parent, and its [`LayerPlans`].
#[derive(Debug, Default)]
pub(super) struct PlanTree {
    pub(super) nodes: Vec<PlanNode>,
    plans: LayerPlans,
    /// How many nodes there may be before the dead ones are dropped.
    drop_at: usize,
    /// One bit for each node: whether it is live.
    live: Vec<u64>,
    /// How many nodes before each word of `live` are live.
    before: Vec<u32>,
}

/// Nodes from which on dead ones are dropped, 8 MiB of them. A small search never
/// gets there.
const FIRST_DROP: usize = 1 << 20;
/// Most nodes, so that no node has the index [`NONE`].
const MOST_NODES: usize = NONE as usize;
/// Bits in a word of the marks.
const WORD: usize = u64::BITS as usize;

fn first_drop() -> usize {
    #[cfg(test)]
    return tests::first_drop();
    #[cfg(not(test))]
    FIRST_DROP
}

#[inline(always)]
fn most_nodes() -> usize {
    #[cfg(test)]
    return tests::most_nodes();
    #[cfg(not(test))]
    MOST_NODES
}

/// Adds a node to those of a [`PlanTree`] and returns its index.
#[inline(always)]
pub(super) fn add_node(nodes: &mut Vec<PlanNode>, node: PlanNode) -> Result<u32, SchedulerError> {
    let index = nodes.len();
    if index >= most_nodes() {
        return Err(SchedulerError::TooLarge);
    }
    nodes.push(node);
    Ok(index as u32)
}

impl PlanTree {
    /// Empties the tree for a search of `layers` layers, which `deletes` states or
    /// keeps them all, and with them all nodes. An error says that the memory for the
    /// plans of all layers was refused: the search can go on, but a stop may leave a
    /// smaller plan.
    // Out of line, so that it takes no registers from the search's loops.
    #[inline(never)]
    pub(super) fn begin(&mut self, layers: usize, deletes: bool) -> Result<(), SchedulerError> {
        self.nodes.clear();
        self.drop_at = match deletes {
            true => first_drop(),
            false => usize::MAX,
        };
        match self.plans.begin(layers) {
            true => Ok(()),
            false => Err(refused(0)),
        }
    }

    /// Adds the memory of the tree to `held`, with the marks of all nodes for which there
    /// is room, whether or not they are made yet: a bit for each, and a number for each
    /// word of them. The marks count as empty, as they are made anew each time.
    pub(super) fn count_in(&mut self, held: Held) -> Held {
        if held.freeing {
            (self.live, self.before) = Default::default();
        }
        let words = self.nodes.capacity().div_ceil(WORD);
        let marks = words * (size_of::<u64>() + size_of::<u32>());
        let list = self.plans.each.capacity() * size_of::<LayerPlan>();
        held.with(&mut self.nodes).with_bytes((marks + list) as u64)
    }

    /// Makes room for `more` nodes, which `held` counts. Up to a little more than the
    /// number at which dead nodes are dropped, there is no need for twice the room.
    pub(super) fn grow(&mut self, held: &mut Held, more: usize) -> Result<(), SchedulerError> {
        let most = self.drop_at.saturating_add(self.drop_at / 8);
        held.grow(&mut self.nodes, more, most)
    }

    /// The plans of the layers that [`Self::finish_layer`] ended.
    pub(super) fn finished(&self) -> FinishedPlans<'_> {
        FinishedPlans {
            nodes: &self.nodes,
            layers: self.plans.as_slice(),
        }
    }

    /// Ends the layer whose nodes start at `layer_start`: moves those that one of
    /// `states` holds to the front of the layer without a gap, drops the others,
    /// and notes the layer's largest plan. `states` are all the states of the
    /// search. Once there are twice as many nodes as were live the last time, those
    /// of the earlier layers that are dead are dropped too.
    ///
    /// The nodes move in place, so none may land on a node that a state still
    /// waiting holds. In the order of the states that is safe unless a state of the
    /// layer before was improved. Each new state came with a node of its own, in
    /// the order of the states, and a later improvement only gives it a later node.
    /// The states done are then no more than the nodes made before the next state's
    /// own, and every state after it holds a node made later still.
    ///
    /// An old state stands before all the new ones, wherever in the layer its node
    /// was made. Only a state that dominates it can improve it, or an option without
    /// a load, which is then its job's only option and improves all the states in
    /// their order. So where dominated states were kept, for want of room to record
    /// their deletion or of comparisons, the caller gives a buffer, `order`, with
    /// room for one number for each state. The nodes then move in their own order: a
    /// node moves to its place or forward, over nodes that are done or that nothing
    /// holds.
    #[inline(never)]
    pub(super) fn finish_layer(
        &mut self,
        states: &mut [ScheduleState],
        layer_start: usize,
        order: Option<&mut Vec<u32>>,
    ) {
        let nodes = &mut self.nodes;
        let in_layer =
            |state: &ScheduleState| state.witness != NONE && state.witness as usize >= layer_start;
        let mut next = layer_start;
        let mut largest = LayerPlan {
            node: NONE,
            counted: 0,
        };
        // A node's new index is no larger than its old one, which fits 32 bits.
        let mut keep = |state: &mut ScheduleState| {
            nodes[next] = nodes[state.witness as usize];
            state.witness = next as u32;
            if state.repairs > largest.counted {
                largest = LayerPlan {
                    node: state.witness,
                    counted: state.repairs,
                };
            }
            next += 1;
        };
        if let Some(order) = order {
            order.clear();
            for (index, state) in states.iter().enumerate() {
                if in_layer(state) {
                    order.push(index as u32);
                }
            }
            order.sort_unstable_by_key(|&index| states[index as usize].witness);
            for &index in order.iter() {
                keep(&mut states[index as usize]);
            }
        } else {
            for state in states.iter_mut() {
                if in_layer(state) {
                    keep(state);
                }
            }
        }
        nodes.truncate(next);
        if largest.node != NONE {
            self.plans.add(largest);
        }
        if self.nodes.len() >= self.drop_at {
            self.drop_dead(states);
        }
    }

    /// Drops the nodes from which neither one of `states` nor a listed plan descends.
    ///
    /// The listed plans count as live, because a stop chooses among them: without
    /// them, a search with a larger limit could end with a smaller plan.
    ///
    /// The nodes that stay keep their order, so each is still after its parent, and
    /// every choice by the order of nodes stays the same. When the memory for the
    /// marks is refused, all nodes stay.
    #[cold]
    #[inline(never)]
    fn drop_dead(&mut self, states: &mut [ScheduleState]) {
        let Self {
            nodes,
            plans,
            drop_at,
            live,
            before,
        } = self;
        let words = nodes.len().div_ceil(WORD);
        live.clear();
        before.clear();
        *drop_at = nodes.len().saturating_mul(2);
        if !grow_within(live, words, words) || !grow_within(before, words, words) {
            return;
        }
        live.resize(words, 0);
        let mark = |live: &mut [u64], node: u32| {
            if node != NONE {
                live[node as usize / WORD] |= 1 << (node as usize % WORD);
            }
        };
        for state in states.iter() {
            mark(live, state.witness);
        }
        for plan in plans.all() {
            mark(live, plan.node);
        }
        // From the last node to the first, so that a node is marked before its
        // parent is asked for.
        for word in (0..words).rev() {
            let mut below = u64::MAX;
            while live[word] & below != 0 {
                let bit = (live[word] & below).ilog2();
                below = (1 << bit) - 1;
                mark(live, nodes[word * WORD + bit as usize].parent);
            }
        }
        let mut count = 0;
        for word in live.iter() {
            before.push(count);
            count += word.count_ones();
        }
        let renamed = |node: u32| {
            if node == NONE {
                return NONE;
            }
            let (word, bit) = (node as usize / WORD, node as usize % WORD);
            before[word] + (live[word] & ((1 << bit) - 1)).count_ones()
        };
        // A node moves to its place or forward, over nodes that are done.
        let mut next = 0;
        for (word, &marks) in live.iter().enumerate() {
            let mut left = marks;
            while left != 0 {
                let node = nodes[word * WORD + left.trailing_zeros() as usize];
                nodes[next] = PlanNode {
                    parent: renamed(node.parent),
                    ..node
                };
                next += 1;
                left &= left - 1;
            }
        }
        nodes.truncate(next);
        for state in states {
            state.witness = renamed(state.witness);
        }
        for plan in plans.all() {
            plan.node = renamed(plan.node);
        }
        *drop_at = next.saturating_mul(2).max(first_drop());
        #[cfg(test)]
        tests::note_drop();
    }

    pub(super) fn shrink_to_fit(&mut self) {
        self.nodes.shrink_to_fit();
        self.plans.each.shrink_to_fit();
        self.live.shrink_to_fit();
        self.before.shrink_to_fit();
    }
}

#[cfg(test)]
pub(super) mod tests;
