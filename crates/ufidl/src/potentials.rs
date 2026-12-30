//! Integer potentials of a difference graph, or a negative cycle.
//!
//! An edge `from -> to` of weight `w` stands for `d[to] <= d[from] + w`.
//! Each pass orders the nodes that a negative reduced-cost edge can reach,
//! by a depth-first search over those edges, and relaxes them in that order
//! (Goldberg and Radzik). A graph whose edges are all negative and form no
//! cycle, such as a chain of strict inequalities in any order, settles in
//! one pass and its check; other graphs may need more. A back edge of the
//! search closes a cycle of negative reduced costs, which is a cycle of
//! negative weight. Each relaxation also records the edge that lowered a
//! node; a cycle of those edges has negative weight too, and catches cycles
//! whose reduced costs are not all negative. The search stops after the
//! passes it is given, or when a sum leaves 64 bits, with neither answer.
//!
//! Buffers are sized before solving; adding an edge beyond the capacity is
//! refused, and solving allocates nothing.

const NO_EDGE: u32 = u32::MAX;
const ON_STACK: u8 = 1;
const DONE: u8 = 2;

/// One edge and the bound that asserts it.
#[repr(C)]
#[derive(Clone, Copy)]
struct Edge {
    weight: i64,
    from: u32,
    to: u32,
    bound: u32,
    _pad: u32,
}
const _: () = assert!(size_of::<Edge>() == 24 && align_of::<Edge>() == 8);

/// A node of the depth-first search and its next edge.
#[repr(C)]
#[derive(Clone, Copy)]
struct Frame {
    node: u32,
    /// Next position in the node's adjacency.
    pos: u32,
    /// Edge the search entered the node by, or `u32::MAX` at a root.
    via: u32,
}
const _: () = assert!(size_of::<Frame>() == 12 && align_of::<Frame>() == 4);

/// What [`Potentials::solve`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Solved {
    /// [`Potentials::dist`] satisfies every edge.
    Feasible,
    /// [`Potentials::cycle`] holds the bounds of a cycle of negative weight.
    Cycle,
    /// Neither within the pass limit or 64-bit sums.
    GaveUp,
}

pub(crate) struct Potentials {
    edges: Vec<Edge>,
    /// Edges by source: `adj[head[u]..head[u + 1]]`.
    head: Vec<u32>,
    adj: Vec<u32>,
    dist: Vec<i64>,
    mark: Vec<u8>,
    stack: Vec<Frame>,
    /// Nodes in depth-first postorder.
    order: Vec<u32>,
    cycle: Vec<u32>,
    /// The edge that last lowered each node, or [`NO_EDGE`].
    parent: Vec<u32>,
    /// The walk over parent edges that last reached each node, or 0.
    walk: Vec<u32>,
}

impl Potentials {
    /// Room for `nodes` nodes and `edges` edges.
    pub(crate) fn with_capacity(nodes: usize, edges: usize) -> Self {
        Self {
            edges: Vec::with_capacity(edges),
            head: vec![0; nodes + 1],
            adj: vec![0; edges],
            dist: vec![0; nodes],
            mark: vec![0; nodes],
            stack: Vec::with_capacity(nodes),
            order: Vec::with_capacity(nodes),
            cycle: Vec::with_capacity(nodes),
            parent: vec![NO_EDGE; nodes],
            walk: vec![0; nodes],
        }
    }

    /// Bytes [`Potentials::with_capacity`] reserves for `nodes` nodes and
    /// `edges` edges.
    pub(crate) fn bytes_for(nodes: usize, edges: usize) -> usize {
        edges * (size_of::<Edge>() + size_of::<u32>())
            + (nodes + 1) * size_of::<u32>()
            + nodes * (size_of::<i64>() + 1 + size_of::<Frame>() + 4 * size_of::<u32>())
    }

    /// Bytes reserved, which [`Potentials::bytes_for`] predicts.
    #[cfg(test)]
    fn reserved_bytes(&self) -> usize {
        self.edges.capacity() * size_of::<Edge>()
            + (self.head.capacity() + self.adj.capacity()) * size_of::<u32>()
            + self.dist.capacity() * size_of::<i64>()
            + self.mark.capacity()
            + self.stack.capacity() * size_of::<Frame>()
            + (self.order.capacity() + self.cycle.capacity()) * size_of::<u32>()
            + (self.parent.capacity() + self.walk.capacity()) * size_of::<u32>()
    }

    pub(crate) fn clear(&mut self) {
        self.edges.clear();
    }

    /// Add `d[to] <= d[from] + weight`, asserted by `bound`; `false` when
    /// the workspace has no room for it.
    #[must_use]
    pub(crate) fn push(&mut self, from: u32, to: u32, weight: i64, bound: u32) -> bool {
        if self.edges.len() == self.edges.capacity() {
            return false;
        }
        self.edges.push(Edge {
            weight,
            from,
            to,
            bound,
            _pad: 0,
        });
        true
    }

    /// The potentials after [`Solved::Feasible`].
    pub(crate) fn dist(&self) -> &[i64] {
        &self.dist
    }

    /// The bounds of the cycle after [`Solved::Cycle`], in cycle order.
    pub(crate) fn cycle(&self) -> &[u32] {
        &self.cycle
    }

    /// Room for `edges` edges in all. Allocates when the room grows, so it
    /// is called before a search, never during one.
    pub(crate) fn reserve_edges(&mut self, edges: usize) {
        if edges > self.adj.len() {
            self.edges.reserve(edges - self.edges.len());
            self.adj.resize(edges, 0);
        }
    }

    /// Potentials or a negative cycle within `max_passes` passes. A graph
    /// with a negative cycle shows one among its parent edges within as
    /// many passes as it has nodes, plus one.
    pub(crate) fn solve(&mut self, max_passes: u32) -> Solved {
        self.solve_until(max_passes, || false)
    }

    /// [`Potentials::solve`], which gives up when `stop` says so between two
    /// passes.
    pub(crate) fn solve_until(&mut self, max_passes: u32, stop: impl Fn() -> bool) -> Solved {
        self.index();
        self.dist.fill(0);
        self.parent.fill(NO_EDGE);
        for _ in 0..max_passes {
            if let Some(found) = self.order_pass() {
                return found;
            }
            if stop() {
                return Solved::GaveUp;
            }
            if !self.relax_in_order() {
                return Solved::GaveUp;
            }
            if self.parent_cycle() {
                return Solved::Cycle;
            }
        }
        Solved::GaveUp
    }

    /// Group the edges by source.
    fn index(&mut self) {
        self.head.fill(0);
        for e in &self.edges {
            self.head[e.from as usize + 1] += 1;
        }
        for u in 1..self.head.len() {
            self.head[u] += self.head[u - 1];
        }
        // `order` serves as the fill cursor; it holds one entry per node.
        self.order.clear();
        self.order
            .extend_from_slice(&self.head[..self.head.len() - 1]);
        for (i, e) in self.edges.iter().enumerate() {
            let at = &mut self.order[e.from as usize];
            self.adj[*at as usize] = i as u32;
            *at += 1;
        }
        self.order.clear();
    }

    /// `d[from] + weight - d[to]`, or `None` beyond 64 bits.
    #[inline(always)]
    fn reduced(&self, e: &Edge) -> Option<i64> {
        self.dist[e.from as usize]
            .checked_add(e.weight)?
            .checked_sub(self.dist[e.to as usize])
    }

    /// Order, in postorder, every node a negative reduced-cost edge reaches
    /// from a node with one. `Some(Feasible)` when there is none (`order` is
    /// then empty), `Some(Cycle)` when the search closes a cycle,
    /// `Some(GaveUp)` on overflow, `None` to relax `order`.
    fn order_pass(&mut self) -> Option<Solved> {
        self.mark.fill(0);
        self.order.clear();
        for root in 0..self.dist.len() as u32 {
            if self.mark[root as usize] != 0 {
                continue;
            }
            let (a, b) = (self.head[root as usize], self.head[root as usize + 1]);
            let mut negative = false;
            for p in a..b {
                match self.reduced(&self.edges[self.adj[p as usize] as usize]) {
                    Some(r) if r < 0 => {
                        negative = true;
                        break;
                    }
                    Some(_) => {}
                    None => return Some(Solved::GaveUp),
                }
            }
            if negative {
                if let Some(found) = self.search(root) {
                    return Some(found);
                }
            }
        }
        if self.order.is_empty() {
            Some(Solved::Feasible)
        } else {
            None
        }
    }

    /// Depth-first search from `root` over negative reduced-cost edges.
    fn search(&mut self, root: u32) -> Option<Solved> {
        self.mark[root as usize] = ON_STACK;
        self.stack.push(Frame {
            node: root,
            pos: self.head[root as usize],
            via: u32::MAX,
        });
        while let Some(top) = self.stack.last_mut() {
            let u = top.node as usize;
            if top.pos == self.head[u + 1] {
                self.mark[u] = DONE;
                self.order.push(top.node);
                self.stack.pop();
                continue;
            }
            let i = self.adj[top.pos as usize];
            top.pos += 1;
            let e = self.edges[i as usize];
            match self.reduced(&e) {
                Some(r) if r < 0 => {}
                Some(_) => continue,
                None => {
                    self.stack.clear();
                    return Some(Solved::GaveUp);
                }
            }
            match self.mark[e.to as usize] {
                0 => {
                    self.mark[e.to as usize] = ON_STACK;
                    self.stack.push(Frame {
                        node: e.to,
                        pos: self.head[e.to as usize],
                        via: i,
                    });
                }
                ON_STACK => {
                    self.close_cycle(e.to, i);
                    self.stack.clear();
                    return Some(Solved::Cycle);
                }
                _ => {}
            }
        }
        None
    }

    /// Record the cycle from the stack frame of `node` to the top, closed by
    /// edge `last`.
    fn close_cycle(&mut self, node: u32, last: u32) {
        self.cycle.clear();
        let start = self
            .stack
            .iter()
            .rposition(|f| f.node == node)
            .expect("a node marked on the stack has a frame");
        for f in &self.stack[start + 1..] {
            self.cycle.push(self.edges[f.via as usize].bound);
        }
        self.cycle.push(self.edges[last as usize].bound);
    }

    /// Relax every edge out of each ordered node, in topological order;
    /// `false` on overflow.
    fn relax_in_order(&mut self) -> bool {
        for k in (0..self.order.len()).rev() {
            let u = self.order[k] as usize;
            for p in self.head[u]..self.head[u + 1] {
                let e = self.edges[self.adj[p as usize] as usize];
                let Some(cand) = self.dist[u].checked_add(e.weight) else {
                    return false;
                };
                if cand < self.dist[e.to as usize] {
                    self.dist[e.to as usize] = cand;
                    self.parent[e.to as usize] = self.adj[p as usize];
                }
            }
        }
        true
    }

    /// Find a cycle of parent edges and record it in edge order. Each walk
    /// follows parents from a node not yet walked until it reaches a node
    /// without one or one an earlier walk reached; reaching its own path
    /// again closes a cycle.
    fn parent_cycle(&mut self) -> bool {
        self.walk.fill(0);
        for start in 0..self.dist.len() {
            let id = start as u32 + 1;
            let mut u = start;
            while self.walk[u] == 0 {
                self.walk[u] = id;
                let e = self.parent[u];
                if e == NO_EDGE {
                    break;
                }
                u = self.edges[e as usize].from as usize;
            }
            if self.walk[u] == id && self.parent[u] != NO_EDGE {
                self.cycle.clear();
                let mut v = u;
                loop {
                    let e = self.edges[self.parent[v] as usize];
                    self.cycle.push(e.bound);
                    v = e.from as usize;
                    if v == u {
                        break;
                    }
                }
                self.cycle.reverse();
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests;
