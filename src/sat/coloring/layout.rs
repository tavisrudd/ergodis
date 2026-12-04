use super::*;
use crate::sat::binary_phase::{build_binary_phase_incidence, propagate_binary_phases};

/// Presized source-map verification scratch. No orientation choices are made here.
pub(super) struct Layout {
    pub graph: DirectColoringGraph,
    pub colors: Vec<u32>,
    pub work: u64,
    pub workspace: usize,
    signs: Vec<i8>,
    owners: Vec<u32>,
    owned: Vec<bool>,
    domains: Vec<bool>,
    conflicts: Vec<[i32; 2]>,
    arcs: Vec<[i32; 2]>,
    offsets: Vec<u32>,
    queue: Vec<u32>,
    phases: Vec<i8>,
    owner_seen: Vec<u32>,
    vertex_seen: Vec<bool>,
    class_seen: Vec<bool>,
    domain_colors: Vec<u64>,
    edge_colors: Vec<u64>,
}
impl Layout {
    pub fn new(
        source: &Source,
        c: &Certificate,
        limits: Limits,
    ) -> Result<Self, StructuredSatError> {
        let (v, k, n) = (c.domains.len(), c.colors as usize, source.n());
        if c.variables != source.variables
            || c.clauses != source.clauses
            || v == 0
            || v >= n
            || v > source.clauses as usize
            || k == 0
            || k > 1024
            || c.atoms.len() >= n
        {
            return Err(StructuredSatError::Certificate);
        }
        let words = v.div_ceil(64);
        let cw = k.div_ceil(64);
        let edges = v.checked_mul(v - 1).ok_or(StructuredSatError::Capacity)? / 2;
        let edge_words = edges.checked_mul(cw).ok_or(StructuredSatError::Capacity)?;
        let bytes = (n as u128) * 96
            + (source.cnf.stats().normalized_literals as u128) * 24
            + (source.clauses as u128 + 1) * 24
            + (edge_words as u128 + (v * words + v * cw) as u128) * 8;
        let work = source
            .work
            .saturating_add((edge_words as u64).saturating_mul(8))
            .saturating_add(
                (v as u64)
                    .saturating_mul(v as u64)
                    .saturating_mul((words as u64 + 1) * 8),
            );
        if edge_words > (64 << 20) / 8
            || bytes > limits.workspace_bytes.min(128 << 20) as u128
            || work > limits.work.min(1 << 27)
        {
            return Err(StructuredSatError::Capacity);
        }
        Ok(Self {
            graph: DirectColoringGraph {
                variables: source.variables,
                clauses: source.clauses,
                vertices: v,
                colors: k,
                words,
                adjacency: vec![0; v * words].into_boxed_slice(),
            },
            colors: vec![NONE; n],
            work,
            workspace: bytes as usize,
            signs: vec![0; n],
            owners: vec![NONE; n],
            owned: vec![false; n],
            domains: vec![false; source.clauses as usize],
            conflicts: Vec::with_capacity(source.binary),
            arcs: Vec::with_capacity(2 * source.binary),
            offsets: vec![0; n + 1],
            queue: Vec::with_capacity(n),
            phases: vec![0; n],
            owner_seen: vec![0; v],
            vertex_seen: vec![false; v],
            class_seen: vec![false; n],
            domain_colors: vec![0; v * cw],
            edge_colors: vec![0; edge_words],
        })
    }
    pub fn run<const VERIFY: bool>(
        &mut self,
        source: &Source,
        c: &Certificate,
    ) -> Result<(), StructuredSatError> {
        #[cfg(test)]
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        self.signs.fill(0);
        self.owners.fill(NONE);
        self.owned.fill(false);
        self.domains.fill(false);
        self.conflicts.clear();
        self.phases.fill(0);
        self.colors.fill(NONE);
        self.owner_seen.fill(0);
        self.vertex_seen.fill(false);
        self.class_seen.fill(false);
        self.domain_colors.fill(0);
        self.edge_colors.fill(0);
        self.graph.adjacency.fill(0);
        let (v, k) = (self.graph.vertices, self.graph.colors);
        let mut previous = 0;
        for a in &c.atoms {
            let id = a.selected_literal.unsigned_abs() as usize;
            if id <= previous || id >= source.n() || a.vertex as usize >= v || a.color as usize >= k
            {
                return Err(StructuredSatError::Certificate);
            }
            previous = id;
            self.signs[id] = a.selected_literal.signum() as i8;
            self.owners[id] = a.vertex;
        }
        let (mut maximum, mut last_min) = (0, 0);
        for (vertex, &ordinal) in c.domains.iter().enumerate() {
            if ordinal >= source.clauses || self.domains[ordinal as usize] {
                return Err(StructuredSatError::Certificate);
            }
            self.domains[ordinal as usize] = true;
            let row = source.row(ordinal as usize);
            let minimum = row[0].unsigned_abs();
            if minimum <= last_min {
                return Err(StructuredSatError::Certificate);
            }
            last_min = minimum;
            maximum = maximum.max(row.len());
            for &literal in row {
                let id = literal.unsigned_abs() as usize;
                if self.owned[id]
                    || self.owners[id] != vertex as u32
                    || self.signs[id] != literal.signum() as i8
                {
                    return Err(StructuredSatError::Certificate);
                }
                self.owned[id] = true;
            }
        }
        if maximum != k
            || c.atoms
                .iter()
                .any(|a| !self.owned[a.selected_literal.unsigned_abs() as usize])
        {
            return Err(StructuredSatError::Certificate);
        }
        for ordinal in 0..source.clauses as usize {
            let row = source.row(ordinal);
            if self.domains[ordinal] {
                continue;
            }
            if row.len() != 2 {
                return Err(StructuredSatError::Encoding);
            }
            let (a, b) = (
                row[0].unsigned_abs() as usize,
                row[1].unsigned_abs() as usize,
            );
            if !self.owned[a]
                || !self.owned[b]
                || self.owners[a] == self.owners[b]
                || self.signs[a] != -row[0].signum() as i8
                || self.signs[b] != -row[1].signum() as i8
            {
                return Err(StructuredSatError::Encoding);
            }
            self.conflicts.push([row[0], row[1]]);
        }
        self.conflicts.sort_unstable();
        if self.conflicts.windows(2).any(|p| p[0] == p[1]) {
            return Err(StructuredSatError::Encoding);
        }
        build_binary_phase_incidence(&self.conflicts, &mut self.arcs, &mut self.offsets)?;
        let mut classes = 0u32;
        for id in 1..source.n() {
            if !self.owned[id] || self.phases[id] != 0 {
                continue;
            }
            self.phases[id] = self.signs[id];
            self.queue.clear();
            self.queue.push(id as u32);
            propagate_binary_phases(&mut self.phases, &self.arcs, &self.offsets, &mut self.queue)?;
            classes += 1;
            for &atom in &self.queue {
                let atom = atom as usize;
                let owner = self.owners[atom] as usize;
                if self.owner_seen[owner] == classes {
                    return Err(StructuredSatError::Encoding);
                }
                self.owner_seen[owner] = classes;
                self.colors[atom] = classes - 1;
            }
        }
        let mut components = 0;
        for start in 0..v {
            if self.vertex_seen[start] {
                continue;
            }
            components += 1;
            self.vertex_seen[start] = true;
            self.queue.clear();
            self.queue.push(start as u32);
            let (mut head, mut local_classes, mut widest) = (0, 0, 0);
            while head < self.queue.len() {
                let vertex = self.queue[head] as usize;
                head += 1;
                let row = source.row(c.domains[vertex] as usize);
                widest = widest.max(row.len());
                for &lit in row {
                    let id = lit.unsigned_abs() as usize;
                    let color = self.colors[id] as usize;
                    if !self.class_seen[color] {
                        self.class_seen[color] = true;
                        local_classes += 1;
                    }
                    for arc in &self.arcs[self.offsets[id] as usize..self.offsets[id + 1] as usize]
                    {
                        let other = self.owners[arc[1].unsigned_abs() as usize] as usize;
                        if !self.vertex_seen[other] {
                            self.vertex_seen[other] = true;
                            self.queue.push(other as u32);
                        }
                    }
                }
            }
            if widest != local_classes || local_classes > k {
                return Err(StructuredSatError::Encoding);
            }
        }
        if components != 1 || classes as usize != k {
            return Err(StructuredSatError::Encoding);
        }
        if VERIFY
            && c.atoms
                .iter()
                .any(|a| a.color != self.colors[a.selected_literal.unsigned_abs() as usize])
        {
            return Err(StructuredSatError::Certificate);
        }
        let cw = k.div_ceil(64);
        for a in &c.atoms {
            let color = self.colors[a.selected_literal.unsigned_abs() as usize] as usize;
            self.domain_colors[a.vertex as usize * cw + color / 64] |= 1u64 << (color % 64);
        }
        for &[a, b] in &self.conflicts {
            let (a, b) = (a.unsigned_abs() as usize, b.unsigned_abs() as usize);
            let (left, right) = (self.owners[a] as usize, self.owners[b] as usize);
            let (low, high) = (left.min(right), left.max(right));
            let color = self.colors[a] as usize;
            let index = crate::sat::triangular_pair_index(v, low, high) * cw + color / 64;
            self.edge_colors[index] |= 1u64 << (color % 64);
        }
        for low in 0..v {
            for high in low + 1..v {
                let edge = crate::sat::triangular_pair_index(v, low, high) * cw;
                let mut complete = true;
                for word in 0..cw {
                    let shared =
                        self.domain_colors[low * cw + word] & self.domain_colors[high * cw + word];
                    complete &= self.edge_colors[edge + word] & shared == shared;
                }
                if complete {
                    self.graph.adjacency[low * self.graph.words + high / 64] |= 1u64 << (high % 64);
                    self.graph.adjacency[high * self.graph.words + low / 64] |= 1u64 << (low % 64);
                }
            }
        }
        Ok(())
    }
}
