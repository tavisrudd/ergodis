//! Exact attachment separation for aligned-design queries.
//!
//! A selected triple separates every attachment over every known two-graph
//! exactly when, for each nontrivial attachment cut, the constraint graph on
//! cut edges is non-bipartite.  Compilation materializes the bounded graph
//! incidences once; verification and search use packed masks only.

use thiserror::Error;

const STEERING_FLAG_STRIDE: u64 = 4096;

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
pub enum AlignmentError {
    #[error("alignment attachment controls require 5 through 8 points")]
    Shape,
    #[error("the selected family uses a triple outside the compiled domain")]
    Family,
    #[error("the requested cut is outside the compiled domain")]
    Cut,
    #[error(
        "fractional query weights must match the triple domain and be finite nonnegative values with a finite total"
    )]
    Weights,
    #[error("search symmetry requires its configured triple domain and fixed family")]
    Symmetry,
    #[error("the search budget exceeds the supported triple count")]
    Budget,
    #[error("the pre-sized search table is full")]
    Workspace,
    #[error("an arithmetic counter overflowed")]
    Overflow,
    #[error("the optional search controller rejected a safe-point operation")]
    Control,
}

#[derive(Debug)]
pub struct AlignmentAttachment {
    point_count: u8,
    triples: Box<[[u8; 3]]>,
    cut_edge_counts: Box<[u8]>,
    cut_triple_masks: Box<[u64]>,
    cut_pairs: Box<[u8]>,
    cut_clause_lookups: Box<[CutClauseLookup]>,
    clause_lookup_pool: Box<[u64]>,
}

#[derive(Debug)]
struct CutClauseLookup {
    low_vertices: u8,
    high_vertices: u8,
    low_offset: u32,
    high_offset: u32,
    cross_offset: u32,
    cross_masks: [u64; 8],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlignmentFractionalContext {
    pub cut: usize,
    pub clause: u64,
    pub weight: f64,
}

impl AlignmentAttachment {
    pub fn point_count(&self) -> u32 {
        u32::from(self.point_count)
    }

    pub fn triples(&self) -> &[[u8; 3]] {
        &self.triples
    }

    pub fn cut_count(&self) -> usize {
        self.cut_edge_counts.len()
    }

    pub fn separates(&self, selected: u64) -> Result<bool, AlignmentError> {
        if selected >> self.triples.len() != 0 {
            return Err(AlignmentError::Family);
        }
        Ok(self
            .violation_summary(selected, self.all_cut_mask(), self.triples.len() as u32)
            .0
            .is_none())
    }

    /// Decide one compiled cut.  This is useful for monotone residualization:
    /// a cut separated by an already-fixed family stays separated by every
    /// extension and its constraint subsystem can be omitted.
    pub fn separates_cut(&self, selected: u64, cut: usize) -> Result<bool, AlignmentError> {
        if selected >> self.triples.len() != 0 {
            return Err(AlignmentError::Family);
        }
        if cut >= self.cut_count() {
            return Err(AlignmentError::Cut);
        }
        Ok(self.violation_for_cut(cut, selected).is_none())
    }

    /// Bytes required by the exact cutwise parity-closure signature.
    pub fn closure_signature_len(&self) -> usize {
        self.cut_edge_counts
            .iter()
            .map(|&count| count as usize)
            .sum()
    }

    /// Write the exact absorbing/parity closure of a partial family.
    ///
    /// A separated cut is filled with `0xff`. Otherwise each cut-edge vertex
    /// receives its component's least vertex in the low nibble and its parity
    /// from that root in bit four. The caller owns the fixed-size output and
    /// the kernel allocates nothing.
    pub fn write_closure_signature(
        &self,
        selected: u64,
        output: &mut [u8],
    ) -> Result<usize, AlignmentError> {
        if selected >> self.triples.len() != 0 {
            return Err(AlignmentError::Family);
        }
        let required = self.closure_signature_len();
        if output.len() < required {
            return Err(AlignmentError::Workspace);
        }
        let mut offset = 0_usize;
        for cut in 0..self.cut_count() {
            let edge_count = self.cut_edge_counts[cut] as usize;
            let block = &mut output[offset..offset + edge_count];
            offset += edge_count;
            let mut adjacency = [0_u16; 16];
            let mut bits = selected & self.cut_triple_masks[cut];
            while bits != 0 {
                let triple = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let (left, right) = self.pair(cut, triple);
                adjacency[left as usize] |= 1_u16 << right;
                adjacency[right as usize] |= 1_u16 << left;
            }
            let mut queue = [0_u8; 16];
            let mut colored = 0_u16;
            let mut color_one = 0_u16;
            let mut separated = false;
            for root in 0..edge_count {
                let root_bit = 1_u16 << root;
                if colored & root_bit != 0 {
                    continue;
                }
                colored |= root_bit;
                let mut component = root_bit;
                queue[0] = root as u8;
                let mut head = 0_usize;
                let mut tail = 1_usize;
                while head < tail {
                    let vertex = queue[head];
                    head += 1;
                    let vertex_bit = 1_u16 << vertex;
                    let neighbors = adjacency[vertex as usize];
                    let same_color = if color_one & vertex_bit == 0 {
                        colored & !color_one
                    } else {
                        color_one
                    };
                    if neighbors & same_color != 0 {
                        separated = true;
                        break;
                    }
                    let mut fresh = neighbors & !colored;
                    colored |= fresh;
                    component |= fresh;
                    if color_one & vertex_bit == 0 {
                        color_one |= fresh;
                    }
                    while fresh != 0 {
                        let neighbor = fresh.trailing_zeros() as u8;
                        fresh &= fresh - 1;
                        queue[tail] = neighbor;
                        tail += 1;
                    }
                }
                if separated {
                    break;
                }
                let mut vertices = component;
                while vertices != 0 {
                    let vertex = vertices.trailing_zeros() as usize;
                    vertices &= vertices - 1;
                    block[vertex] = root as u8 | (((color_one >> vertex) as u8 & 1) << 4);
                }
            }
            if separated {
                block.fill(u8::MAX);
            }
        }
        Ok(required)
    }

    /// Separate the most violated fractional context inequality.
    ///
    /// For one cut, minimizing the weight of a same-colour clause is weighted
    /// MaxCut on its cut-edge rook graph.  Complementary colourings agree, so
    /// vertex zero is fixed.  Gray-code enumeration flips one vertex at a time;
    /// every vertex has exactly `point_count - 2` incident triple constraints.
    /// The bounded kernel uses fixed stack storage and allocates nothing.
    pub fn minimum_fractional_context(
        &self,
        weights: &[f64],
    ) -> Result<AlignmentFractionalContext, AlignmentError> {
        let mut context = [AlignmentFractionalContext {
            cut: 0,
            clause: 0,
            weight: f64::INFINITY,
        }];
        self.fractional_contexts(weights, &mut context)?;
        Ok(context[0])
    }

    /// Return the lightest context inequality for as many distinct cuts as
    /// fit in `output`, sorted by weight.  One Gray scan therefore amortizes
    /// into a batch of user cuts without allocating.
    /// Weights must be nonnegative and have a finite sum over the entire triple
    /// domain. This also refuses previously accepted inputs whose total overflows
    /// even when every individual cut's weight sum is finite.
    pub fn fractional_contexts(
        &self,
        weights: &[f64],
        output: &mut [AlignmentFractionalContext],
    ) -> Result<usize, AlignmentError> {
        if weights.len() != self.triples.len()
            || weights
                .iter()
                .any(|weight| !weight.is_finite() || *weight < 0.0)
            || !weights.iter().sum::<f64>().is_finite()
        {
            return Err(AlignmentError::Weights);
        }
        if output.is_empty() {
            return Err(AlignmentError::Workspace);
        }
        let empty = AlignmentFractionalContext {
            cut: 0,
            clause: 0,
            weight: f64::INFINITY,
        };
        output.fill(empty);
        let mut written = 0_usize;
        for cut in 0..self.cut_count() {
            let edge_count = self.cut_edge_counts[cut] as usize;
            let mut incident_other = [[u8::MAX; 6]; 16];
            let mut incident_weight = [[0.0_f64; 6]; 16];
            let mut degrees = [0_u8; 16];
            let mut current = 0.0;
            for (triple, &weight) in weights.iter().enumerate() {
                let (left, right) = self.pair(cut, triple);
                if left == u8::MAX {
                    continue;
                }
                current += weight;
                for (vertex, other) in [(left, right), (right, left)] {
                    let degree = &mut degrees[vertex as usize];
                    incident_other[vertex as usize][*degree as usize] = other;
                    incident_weight[vertex as usize][*degree as usize] = weight;
                    *degree += 1;
                }
            }
            debug_assert!(degrees[..edge_count]
                .iter()
                .all(|&degree| degree == self.point_count - 2));

            let mut colors = 0_u16;
            let mut best_weight = current;
            let mut best_colors = colors;
            for step in 1_u32..(1_u32 << (edge_count - 1)) {
                let vertex = step.trailing_zeros() as usize + 1;
                let vertex_color = colors >> vertex & 1;
                for index in 0..degrees[vertex] as usize {
                    let other = incident_other[vertex][index] as usize;
                    let weight = incident_weight[vertex][index];
                    let same_colour = u64::from(vertex_color == (colors >> other & 1));
                    current += f64::from_bits(weight.to_bits() ^ (same_colour << 63));
                }
                colors ^= 1_u16 << vertex;
                if current < best_weight {
                    best_weight = current;
                    best_colors = colors;
                }
            }

            let mut clause = 0_u64;
            let mut exact_weight = 0.0;
            for (triple, &weight) in weights.iter().enumerate() {
                let (left, right) = self.pair(cut, triple);
                if left != u8::MAX && (best_colors >> left & 1) == (best_colors >> right & 1) {
                    clause |= 1_u64 << triple;
                    exact_weight += weight;
                }
            }
            let insertion =
                output[..written].partition_point(|context| context.weight <= exact_weight);
            if insertion < output.len() {
                let next_written = (written + 1).min(output.len());
                output.copy_within(insertion..next_written - 1, insertion + 1);
                output[insertion] = AlignmentFractionalContext {
                    cut,
                    clause,
                    weight: exact_weight,
                };
                written = next_written;
            }
        }
        Ok(written)
    }

    #[inline]
    fn pair(&self, cut: usize, triple: usize) -> (u8, u8) {
        let base = (cut * self.triples.len() + triple) * 2;
        (self.cut_pairs[base], self.cut_pairs[base + 1])
    }

    fn violation_for_cut(&self, cut: usize, selected: u64) -> Option<u64> {
        let edge_count = self.cut_edge_counts[cut] as usize;
        let mut adjacency = [0_u16; 16];
        let mut remaining_selected = selected & self.cut_triple_masks[cut];
        while remaining_selected != 0 {
            let triple = remaining_selected.trailing_zeros() as usize;
            remaining_selected &= remaining_selected - 1;
            let (left, right) = self.pair(cut, triple);
            debug_assert_ne!(left, u8::MAX);
            adjacency[left as usize] |= 1_u16 << right;
            adjacency[right as usize] |= 1_u16 << left;
        }
        let mut queue = [0_u8; 16];
        let mut colored = 0_u16;
        let mut color_one = 0_u16;
        for root in 0..edge_count {
            let root_bit = 1_u16 << root;
            if colored & root_bit != 0 {
                continue;
            }
            colored |= root_bit;
            queue[0] = root as u8;
            let mut head = 0_usize;
            let mut tail = 1_usize;
            while head < tail {
                let vertex = queue[head];
                head += 1;
                let vertex_bit = 1_u16 << vertex;
                let neighbors = adjacency[vertex as usize];
                let same_color = if color_one & vertex_bit == 0 {
                    colored & !color_one
                } else {
                    color_one
                };
                if neighbors & same_color != 0 {
                    return None;
                }
                let mut fresh = neighbors & !colored;
                colored |= fresh;
                if color_one & vertex_bit == 0 {
                    color_one |= fresh;
                }
                while fresh != 0 {
                    let neighbor = fresh.trailing_zeros() as u8;
                    fresh &= fresh - 1;
                    queue[tail] = neighbor;
                    tail += 1;
                }
            }
        }
        let clause = self.clause_for_coloring(cut, color_one);
        debug_assert_ne!(clause, 0, "cut={cut} selected={selected:#x}");
        Some(clause)
    }

    #[inline]
    fn clause_for_coloring(&self, cut: usize, color_one: u16) -> u64 {
        let lookup = &self.cut_clause_lookups[cut];
        let low_vertices = lookup.low_vertices as usize;
        let high_states = 1_usize << lookup.high_vertices;
        let low_colors = color_one as usize & ((1_usize << low_vertices) - 1);
        let high_colors = color_one as usize >> low_vertices;
        let mut clause = self.clause_lookup_pool[lookup.low_offset as usize + low_colors]
            | self.clause_lookup_pool[lookup.high_offset as usize + high_colors];
        for vertex in 0..low_vertices {
            let zero = self.clause_lookup_pool
                [lookup.cross_offset as usize + vertex * high_states + high_colors];
            if low_colors >> vertex & 1 == 0 {
                clause |= zero;
            } else {
                clause |= lookup.cross_masks[vertex] ^ zero;
            }
        }
        clause
    }

    fn all_cut_mask(&self) -> [u64; 2] {
        let low_bits = |count: usize| {
            if count >= 64 {
                u64::MAX
            } else {
                (1_u64 << count) - 1
            }
        };
        let upper = self.cut_count().saturating_sub(64);
        [low_bits(self.cut_count()), low_bits(upper)]
    }

    fn violation_summary(
        &self,
        selected: u64,
        candidates: [u64; 2],
        remaining_budget: u32,
    ) -> (Option<u64>, u32, [u64; 2]) {
        let mut best = None;
        let mut clauses = [0_u64; 127];
        let mut clause_count = 0_usize;
        let mut unresolved = [0_u64; 2];
        for word in 0..2 {
            let mut cuts = candidates[word];
            while cuts != 0 {
                let offset = cuts.trailing_zeros() as usize;
                cuts &= cuts - 1;
                let cut = 64 * word + offset;
                let Some(clause) = self.violation_for_cut(cut, selected) else {
                    continue;
                };
                unresolved[word] |= 1_u64 << offset;
                clauses[clause_count] = clause;
                clause_count += 1;
                if best.is_none_or(|prior: u64| clause.count_ones() < prior.count_ones()) {
                    best = Some(clause);
                }
            }
        }
        let mut used = 0_u64;
        let mut packing = 0_u32;
        loop {
            let mut next = None;
            for &clause in &clauses[..clause_count] {
                if clause & used == 0
                    && next.is_none_or(|prior: u64| clause.count_ones() < prior.count_ones())
                {
                    next = Some(clause);
                }
            }
            let Some(clause) = next else {
                break;
            };
            used |= clause;
            packing += 1;
        }

        let mut hit_counts = [0_u8; 56];
        for &clause in &clauses[..clause_count] {
            let mut bits = clause;
            while bits != 0 {
                let triple = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                hit_counts[triple] += 1;
            }
        }
        let mut available = if self.triples.len() == 64 {
            u64::MAX
        } else {
            (1_u64 << self.triples.len()) - 1
        } & !selected;
        let mut capacity = 0_usize;
        let mut incidence_bound = 0_u32;
        while capacity < clause_count && available != 0 {
            let mut candidates = available;
            let mut best_triple = candidates.trailing_zeros() as usize;
            while candidates != 0 {
                let triple = candidates.trailing_zeros() as usize;
                candidates &= candidates - 1;
                if hit_counts[triple] > hit_counts[best_triple] {
                    best_triple = triple;
                }
            }
            available &= !(1_u64 << best_triple);
            capacity += usize::from(hit_counts[best_triple]);
            incidence_bound += 1;
        }
        let mut bound = packing.max(incidence_bound);
        if remaining_budget <= 3
            && bound <= remaining_budget
            && !clauses_hittable(
                &clauses[..clause_count],
                ((1_u64 << self.triples.len()) - 1) & !selected,
                remaining_budget,
            )
        {
            bound = remaining_budget + 1;
        }
        (best, bound, unresolved)
    }
}

fn clauses_hittable(clauses: &[u64], available: u64, budget: u32) -> bool {
    let mut chosen = [0_u64; 4];
    let mut branches = [0_u64; 4];
    let mut entered = [false; 4];
    let mut depth = 0_usize;
    loop {
        if !entered[depth] {
            let mut best = None;
            for &clause in clauses {
                if clause & chosen[depth] == 0 {
                    let residual = clause & available;
                    debug_assert_ne!(residual, 0);
                    if best.is_none_or(|prior: u64| residual.count_ones() < prior.count_ones()) {
                        best = Some(residual);
                    }
                }
            }
            let Some(branch) = best else {
                return true;
            };
            if depth == budget as usize {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
                continue;
            }
            branches[depth] = branch;
            entered[depth] = true;
        }
        let branch = branches[depth];
        if branch == 0 {
            entered[depth] = false;
            if depth == 0 {
                return false;
            }
            depth -= 1;
            continue;
        }
        let bit = branch & branch.wrapping_neg();
        branches[depth] ^= bit;
        chosen[depth + 1] = chosen[depth] | bit;
        depth += 1;
        entered[depth] = false;
    }
}

/// Compile the exact cut-edge constraint graph for every nontrivial cut.
pub fn compile_alignment_attachment(
    point_count: u32,
) -> Result<AlignmentAttachment, AlignmentError> {
    if !(5..=8).contains(&point_count) {
        return Err(AlignmentError::Shape);
    }
    let n = point_count as usize;
    let mut triples = Vec::with_capacity(n * (n - 1) * (n - 2) / 6);
    for a in 0..n {
        for b in a + 1..n {
            for c in b + 1..n {
                triples.push([a as u8, b as u8, c as u8]);
            }
        }
    }

    let cut_count = (1_usize << (n - 1)) - 1;
    let mut cut_edge_counts = Vec::with_capacity(cut_count);
    let mut cut_triple_masks = Vec::with_capacity(cut_count);
    let mut cut_pairs = Vec::with_capacity(cut_count * triples.len() * 2);
    let mut cut_clause_lookups = Vec::with_capacity(cut_count);
    let mut clause_lookup_pool = Vec::new();
    for cut in 1..=cut_count {
        let mut edge_index = [[u8::MAX; 8]; 8];
        let mut edge_count = 0_u8;
        for (left, row) in edge_index[..n].iter_mut().enumerate() {
            for (right, cell) in row.iter_mut().enumerate().take(n).skip(left + 1) {
                if side(cut, left) != side(cut, right) {
                    *cell = edge_count;
                    edge_count += 1;
                }
            }
        }
        cut_edge_counts.push(edge_count);
        let pair_base = cut_pairs.len();
        let mut cut_triple_mask = 0_u64;
        for (triple, &[a, b, c]) in triples.iter().enumerate() {
            let (a, b, c) = (a as usize, b as usize, c as usize);
            let endpoints = if side(cut, a) == side(cut, b) && side(cut, a) != side(cut, c) {
                Some((c, a, b))
            } else if side(cut, a) == side(cut, c) && side(cut, a) != side(cut, b) {
                Some((b, a, c))
            } else if side(cut, b) == side(cut, c) && side(cut, b) != side(cut, a) {
                Some((a, b, c))
            } else {
                None
            };
            let Some((center, left, right)) = endpoints else {
                cut_pairs.extend([u8::MAX, u8::MAX]);
                continue;
            };
            cut_triple_mask |= 1_u64 << triple;
            cut_pairs.extend([
                edge_index[center.min(left)][center.max(left)],
                edge_index[center.min(right)][center.max(right)],
            ]);
        }
        cut_triple_masks.push(cut_triple_mask);

        let low_vertices = edge_count as usize / 2;
        let high_vertices = edge_count as usize - low_vertices;
        let low_offset = clause_lookup_pool.len();
        for colors in 0..1_usize << low_vertices {
            let mut clause = 0_u64;
            let mut crossing = cut_triple_mask;
            while crossing != 0 {
                let triple = crossing.trailing_zeros() as usize;
                crossing &= crossing - 1;
                let first = cut_pairs[pair_base + 2 * triple] as usize;
                let second = cut_pairs[pair_base + 2 * triple + 1] as usize;
                let (left, right) = (first.min(second), first.max(second));
                if right < low_vertices && (colors >> left & 1) == (colors >> right & 1) {
                    clause |= 1_u64 << triple;
                }
            }
            clause_lookup_pool.push(clause);
        }
        let high_offset = clause_lookup_pool.len();
        for colors in 0..1_usize << high_vertices {
            let mut clause = 0_u64;
            let mut crossing = cut_triple_mask;
            while crossing != 0 {
                let triple = crossing.trailing_zeros() as usize;
                crossing &= crossing - 1;
                let first = cut_pairs[pair_base + 2 * triple] as usize;
                let second = cut_pairs[pair_base + 2 * triple + 1] as usize;
                let (left, right) = (first.min(second), first.max(second));
                if left >= low_vertices
                    && (colors >> (left - low_vertices) & 1)
                        == (colors >> (right - low_vertices) & 1)
                {
                    clause |= 1_u64 << triple;
                }
            }
            clause_lookup_pool.push(clause);
        }
        let mut cross_edges = [[0_u64; 8]; 8];
        let mut crossing = cut_triple_mask;
        while crossing != 0 {
            let triple = crossing.trailing_zeros() as usize;
            crossing &= crossing - 1;
            let first = cut_pairs[pair_base + 2 * triple] as usize;
            let second = cut_pairs[pair_base + 2 * triple + 1] as usize;
            let (left, right) = (first.min(second), first.max(second));
            if left < low_vertices && right >= low_vertices {
                cross_edges[left][right - low_vertices] |= 1_u64 << triple;
            }
        }
        let mut cross_masks = [0_u64; 8];
        let cross_offset = clause_lookup_pool.len();
        for vertex in 0..low_vertices {
            cross_masks[vertex] = cross_edges[vertex]
                .iter()
                .copied()
                .fold(0, |mask, edges| mask | edges);
            for colors in 0..1_usize << high_vertices {
                let mut zero = 0_u64;
                for (high, &edges) in cross_edges[vertex][..high_vertices].iter().enumerate() {
                    if colors >> high & 1 == 0 {
                        zero |= edges;
                    }
                }
                clause_lookup_pool.push(zero);
            }
        }
        cut_clause_lookups.push(CutClauseLookup {
            low_vertices: low_vertices as u8,
            high_vertices: high_vertices as u8,
            low_offset: low_offset as u32,
            high_offset: high_offset as u32,
            cross_offset: cross_offset as u32,
            cross_masks,
        });
    }
    Ok(AlignmentAttachment {
        point_count: point_count as u8,
        triples: triples.into_boxed_slice(),
        cut_edge_counts: cut_edge_counts.into_boxed_slice(),
        cut_triple_masks: cut_triple_masks.into_boxed_slice(),
        cut_pairs: cut_pairs.into_boxed_slice(),
        cut_clause_lookups: cut_clause_lookups.into_boxed_slice(),
        clause_lookup_pool: clause_lookup_pool.into_boxed_slice(),
    })
}

#[inline]
fn side(cut: usize, point: usize) -> bool {
    point != 0 && cut & (1_usize << (point - 1)) != 0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AlignmentSearchMetrics {
    pub states: u64,
    pub duplicate_states: u64,
    pub infeasible_states: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct AlignmentSearchPoint {
    pub metrics: AlignmentSearchMetrics,
    pub depth: u32,
    pub selected_count: u32,
    pub unresolved_count: u32,
    pub root_done: u32,
    pub root_total: u32,
    pub root_candidate: Option<u32>,
    pub root_orbit: Option<u32>,
    pub root_states: u64,
    pub root_duplicates: u64,
    pub root_infeasible: u64,
    pub root_ordinal: u32,
    pub root_sized: bool,
    pub root_initial_unresolved: u32,
    pub root_initial_packing: u32,
    pub root_initial_branches: u32,
    pub active_root_mask: u64,
    pub completed_root_mask: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct AlignmentBranchFeatures {
    pub depth: u32,
    pub selected_count: u32,
    pub candidate: u32,
    pub branch_count: u32,
    pub unresolved_count: u32,
    pub child_unresolved_count: u32,
    pub child_packing: u32,
    pub root_candidate: Option<u32>,
    pub root_orbit: Option<u32>,
    pub root_ordinal: u32,
    pub root_total: u32,
    pub root_sized: bool,
    pub root_initial_unresolved: u32,
    pub root_initial_packing: u32,
    pub root_initial_branches: u32,
}

#[derive(Clone, Copy, Debug, Default)]
struct RootProgress {
    candidate: Option<u32>,
    orbit: Option<u32>,
    ordinal: u32,
    total: u32,
    sized: bool,
    initial_unresolved: u32,
    initial_packing: u32,
    initial_branches: u32,
    start_metrics: AlignmentSearchMetrics,
}

/// Optional coarse control for long searches. Standard searches instantiate
/// the internal loop with control disabled, so these calls are compiled out.
pub trait AlignmentSearchControl {
    fn steering_pending(&self) -> bool;
    fn safe_point(&mut self, point: AlignmentSearchPoint) -> Result<(), AlignmentError>;
    fn heartbeat(&mut self, point: AlignmentSearchPoint) -> Result<(), AlignmentError>;
    fn ordering_active(&self, root_candidate: Option<u32>, root_orbit: Option<u32>) -> bool;
    fn score_branch(&mut self, features: AlignmentBranchFeatures) -> Result<i64, AlignmentError>;
}

struct NoAlignmentControl;

impl AlignmentSearchControl for NoAlignmentControl {
    #[inline(always)]
    fn steering_pending(&self) -> bool {
        false
    }

    #[inline(always)]
    fn safe_point(&mut self, _point: AlignmentSearchPoint) -> Result<(), AlignmentError> {
        Ok(())
    }

    #[inline(always)]
    fn heartbeat(&mut self, _point: AlignmentSearchPoint) -> Result<(), AlignmentError> {
        Ok(())
    }

    #[inline(always)]
    fn ordering_active(&self, _root_candidate: Option<u32>, _root_orbit: Option<u32>) -> bool {
        false
    }

    #[inline(always)]
    fn score_branch(&mut self, _features: AlignmentBranchFeatures) -> Result<i64, AlignmentError> {
        Ok(0)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct SearchFrame {
    selected: u64,
    branch_bits: u64,
    unresolved_cuts: [u64; 2],
    entered: bool,
}

const _: () = assert!(std::mem::size_of::<SearchFrame>() == 40);
const _: () = assert!(std::mem::align_of::<SearchFrame>() == 8);

#[derive(Debug)]
pub struct AlignmentSearchWorkspace {
    frames: Box<[SearchFrame]>,
    seen: Box<[u64]>,
    compact_seen: Box<[[u8; 5]]>,
    compact_fixed: u64,
    compact_positions: [u8; 56],
    compact_prefix: [u64; 17],
    compact_binomial: Box<[[u64; 17]]>,
    symmetry_fixed: u64,
    symmetry_triple_count: u8,
    symmetry_maps: Box<[u8]>,
    symmetry_images: Box<[u64]>,
    root_orbit_representative: [u8; 56],
    #[cfg(feature = "control-plane")]
    control_order: Box<[[u8; 56]]>,
    #[cfg(feature = "control-plane")]
    control_order_len: Box<[u8]>,
    #[cfg(feature = "control-plane")]
    control_order_cursor: Box<[u8]>,
}

impl AlignmentSearchWorkspace {
    pub fn new(maximum_budget: u32, seen_capacity: usize) -> Result<Self, AlignmentError> {
        if maximum_budget > 56 {
            return Err(AlignmentError::Budget);
        }
        if maximum_budget == 0 || seen_capacity < 16 {
            return Err(AlignmentError::Workspace);
        }
        let slots = seen_capacity
            .checked_next_power_of_two()
            .ok_or(AlignmentError::Workspace)?;
        Ok(Self {
            frames: vec![SearchFrame::default(); maximum_budget as usize + 1].into_boxed_slice(),
            seen: vec![0_u64; slots].into_boxed_slice(),
            compact_seen: Box::new([]),
            compact_fixed: 0,
            compact_positions: [u8::MAX; 56],
            compact_prefix: [0; 17],
            compact_binomial: Box::new([]),
            symmetry_fixed: 0,
            symmetry_triple_count: 0,
            symmetry_maps: Box::new([]),
            symmetry_images: Box::new([]),
            root_orbit_representative: std::array::from_fn(|index| index as u8),
            #[cfg(feature = "control-plane")]
            control_order: vec![[u8::MAX; 56]; maximum_budget as usize + 1].into_boxed_slice(),
            #[cfg(feature = "control-plane")]
            control_order_len: vec![0; maximum_budget as usize + 1].into_boxed_slice(),
            #[cfg(feature = "control-plane")]
            control_order_cursor: vec![0; maximum_budget as usize + 1].into_boxed_slice(),
        })
    }

    /// Compile the setwise point stabilizer of a fixed initial family.
    ///
    /// Search then hashes the least image of every state under this group.
    /// It must use the same triple domain and contain the fixed family.
    /// Compilation may allocate; canonicalization in the search loop does not.
    pub fn set_point_stabilizer(
        &mut self,
        problem: &AlignmentAttachment,
        fixed: u64,
    ) -> Result<usize, AlignmentError> {
        if !self.compact_seen.is_empty() {
            return Err(AlignmentError::Workspace);
        }
        if fixed == 0 || fixed >> problem.triples.len() != 0 {
            return Err(AlignmentError::Family);
        }
        let mut lookup = [[[u8::MAX; 8]; 8]; 8];
        for (index, &[a, b, c]) in problem.triples.iter().enumerate() {
            lookup[a as usize][b as usize][c as usize] = index as u8;
        }
        let n = problem.point_count as usize;
        let mut permutation = [0_u8, 1, 2, 3, 4, 5, 6, 7];
        let mut maps = Vec::with_capacity(720 * problem.triples.len());
        loop {
            let mut map = [u8::MAX; 56];
            let mut fixed_image = 0_u64;
            for (index, &triple) in problem.triples.iter().enumerate() {
                let mut image = triple.map(|point| permutation[point as usize]);
                image.sort_unstable();
                let image_index = lookup[image[0] as usize][image[1] as usize][image[2] as usize];
                debug_assert_ne!(image_index, u8::MAX);
                map[index] = image_index;
                if fixed >> index & 1 != 0 {
                    fixed_image |= 1_u64 << image_index;
                }
            }
            if fixed_image == fixed {
                maps.extend_from_slice(&map);
            }
            if !next_permutation(&mut permutation[..n]) {
                break;
            }
        }
        self.symmetry_maps = maps.into_boxed_slice();
        let count = self.symmetry_maps.len() / 56;
        for candidate in 0..problem.triples.len() {
            self.root_orbit_representative[candidate] = self
                .symmetry_maps
                .chunks_exact(56)
                .map(|map| map[candidate])
                .min()
                .unwrap_or(candidate as u8);
        }
        self.symmetry_images = if count > 1 {
            vec![0_u64; count * self.frames.len()].into_boxed_slice()
        } else {
            Box::new([])
        };
        self.symmetry_fixed = fixed;
        self.symmetry_triple_count = problem.triples.len() as u8;
        Ok(count)
    }

    /// Replace the wide duplicate table by exact five-byte combinatorial keys.
    ///
    /// This is available when every searched state contains `fixed` and the
    /// configured maximum number of added triples has fewer than `2^40`
    /// possible subsets. The table is rebuilt before search; insertion remains
    /// allocation-free.
    pub fn enable_compact_seen(
        &mut self,
        problem: &AlignmentAttachment,
        fixed: u64,
    ) -> Result<usize, AlignmentError> {
        if !self.compact_seen.is_empty() {
            return Err(AlignmentError::Workspace);
        }
        if self.symmetry_triple_count != 0
            && usize::from(self.symmetry_triple_count) != problem.triples.len()
        {
            return Err(AlignmentError::Symmetry);
        }
        if fixed == 0 || fixed >> problem.triples.len() != 0 {
            return Err(AlignmentError::Family);
        }
        for map in self.symmetry_maps.chunks_exact(56) {
            let mut image = 0_u64;
            let mut bits = fixed;
            while bits != 0 {
                let triple = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                image |= 1_u64 << map[triple];
            }
            if image != fixed {
                return Err(AlignmentError::Family);
            }
        }
        let fixed_count = fixed.count_ones() as usize;
        let maximum_added = self.frames.len() - 1;
        if fixed_count > maximum_added || maximum_added - fixed_count > 16 {
            return Err(AlignmentError::Budget);
        }
        let variable_count = problem.triples.len() - fixed_count;
        let mut binomial = vec![[0_u64; 17]; variable_count + 1];
        for n in 0..=variable_count {
            binomial[n][0] = 1;
            for k in 1..=n.min(16) {
                binomial[n][k] = if k == n {
                    1
                } else {
                    binomial[n - 1][k - 1]
                        .checked_add(binomial[n - 1][k])
                        .ok_or(AlignmentError::Overflow)?
                };
            }
        }
        let mut prefix = [0_u64; 17];
        for k in 1..=maximum_added - fixed_count {
            prefix[k] = prefix[k - 1]
                .checked_add(binomial[variable_count][k - 1])
                .ok_or(AlignmentError::Overflow)?;
        }
        let total = prefix[maximum_added - fixed_count]
            .checked_add(binomial[variable_count][maximum_added - fixed_count])
            .ok_or(AlignmentError::Overflow)?;
        if total >= 1_u64 << 40 {
            return Err(AlignmentError::Workspace);
        }
        let mut positions = [u8::MAX; 56];
        let mut position = 0_u8;
        for (triple, slot) in positions.iter_mut().enumerate().take(problem.triples.len()) {
            if fixed >> triple & 1 == 0 {
                *slot = position;
                position += 1;
            }
        }
        let slots = self.seen.len();
        self.seen = Box::new([]);
        self.compact_seen = vec![[0_u8; 5]; slots].into_boxed_slice();
        self.compact_fixed = fixed;
        self.compact_positions = positions;
        self.compact_prefix = prefix;
        self.compact_binomial = binomial.into_boxed_slice();
        Ok(slots * 5)
    }

    pub fn seen_storage_bytes(&self) -> usize {
        self.seen.len() * std::mem::size_of::<u64>() + self.compact_seen.len() * 5
    }

    #[inline]
    fn canonical_key(&self, selected: u64, depth: usize) -> u64 {
        if self.symmetry_images.is_empty() {
            return selected;
        }
        let count = self.symmetry_maps.len() / 56;
        self.symmetry_images[depth * count..(depth + 1) * count]
            .iter()
            .copied()
            .min()
            .unwrap_or(selected)
    }

    fn initialize_symmetry_images(&mut self, selected: u64) {
        if self.symmetry_images.is_empty() {
            return;
        }
        let count = self.symmetry_maps.len() / 56;
        for symmetry in 0..count {
            let map = &self.symmetry_maps[symmetry * 56..(symmetry + 1) * 56];
            let mut image = 0_u64;
            let mut bits = selected;
            while bits != 0 {
                let triple = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                image |= 1_u64 << map[triple];
            }
            self.symmetry_images[symmetry] = image;
        }
    }

    fn extend_symmetry_images(&mut self, depth: usize, triple: usize) {
        if self.symmetry_images.is_empty() {
            return;
        }
        let count = self.symmetry_maps.len() / 56;
        let destination = (depth + 1) * count;
        for symmetry in 0..count {
            self.symmetry_images[destination + symmetry] = self.symmetry_images
                [depth * count + symmetry]
                | 1_u64 << self.symmetry_maps[symmetry * 56 + triple];
        }
    }

    #[inline]
    fn compact_key(&self, selected: u64) -> [u8; 5] {
        debug_assert_eq!(selected & self.compact_fixed, self.compact_fixed);
        let mut variable = selected & !self.compact_fixed;
        let cardinality = variable.count_ones() as usize;
        let mut order = 1_usize;
        let mut rank = self.compact_prefix[cardinality];
        while variable != 0 {
            let triple = variable.trailing_zeros() as usize;
            variable &= variable - 1;
            let position = self.compact_positions[triple] as usize;
            rank += self.compact_binomial[position][order];
            order += 1;
        }
        let encoded = (rank + 1).to_le_bytes();
        [encoded[0], encoded[1], encoded[2], encoded[3], encoded[4]]
    }

    fn insert_seen(&mut self, selected: u64, depth: usize) -> Result<bool, AlignmentError> {
        debug_assert_ne!(selected, 0);
        let selected = self.canonical_key(selected, depth);
        let slots = self.seen.len().max(self.compact_seen.len());
        let mask = slots - 1;
        let mut slot = (selected.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32) as usize & mask;
        if self.compact_seen.is_empty() {
            for _ in 0..slots {
                if self.seen[slot] == selected {
                    return Ok(false);
                }
                if self.seen[slot] == 0 {
                    self.seen[slot] = selected;
                    return Ok(true);
                }
                slot = (slot + 1) & mask;
            }
        } else {
            let key = self.compact_key(selected);
            for _ in 0..slots {
                if self.compact_seen[slot] == key {
                    return Ok(false);
                }
                if self.compact_seen[slot] == [0; 5] {
                    self.compact_seen[slot] = key;
                    return Ok(true);
                }
                slot = (slot + 1) & mask;
            }
        }
        Err(AlignmentError::Workspace)
    }
}

fn next_permutation(values: &mut [u8]) -> bool {
    let Some(pivot) = (0..values.len() - 1)
        .rev()
        .find(|&index| values[index] < values[index + 1])
    else {
        return false;
    };
    let successor = (pivot + 1..values.len())
        .rev()
        .find(|&index| values[pivot] < values[index])
        .expect("a permutation pivot has a successor");
    values.swap(pivot, successor);
    values[pivot + 1..].reverse();
    true
}

/// Search exactly for a separating family of at most `budget` triples.
///
/// The first triple is fixed by point-transitivity.  Each branch hits one
/// exact cut-coloring context that the current family fails to distinguish.
/// The DFS, duplicate table, and graph scans allocate nothing after workspace
/// construction.
pub fn search_alignment_attachment(
    problem: &AlignmentAttachment,
    budget: u32,
    workspace: &mut AlignmentSearchWorkspace,
) -> Result<(Option<u64>, AlignmentSearchMetrics), AlignmentError> {
    search_alignment_attachment_from(problem, budget, 1, workspace)
}

/// Search from a caller-proved symmetry representative or other fixed family.
pub fn search_alignment_attachment_from(
    problem: &AlignmentAttachment,
    budget: u32,
    initial: u64,
    workspace: &mut AlignmentSearchWorkspace,
) -> Result<(Option<u64>, AlignmentSearchMetrics), AlignmentError> {
    search_alignment_attachment_internal::<false, _>(
        problem,
        budget,
        initial,
        workspace,
        u64::MAX,
        &mut NoAlignmentControl,
    )
}

/// Search with a controller polled after each `pulse_interval` entered states.
/// Ordering controls may change branch order but never remove a branch.
#[cfg(feature = "control-plane")]
pub fn search_alignment_attachment_controlled<C: AlignmentSearchControl>(
    problem: &AlignmentAttachment,
    budget: u32,
    initial: u64,
    workspace: &mut AlignmentSearchWorkspace,
    pulse_interval: u64,
    control: &mut C,
) -> Result<(Option<u64>, AlignmentSearchMetrics), AlignmentError> {
    if pulse_interval == 0 {
        return Err(AlignmentError::Control);
    }
    search_alignment_attachment_internal::<true, _>(
        problem,
        budget,
        initial,
        workspace,
        pulse_interval,
        control,
    )
}

fn search_alignment_attachment_internal<const CONTROLLED: bool, C: AlignmentSearchControl>(
    problem: &AlignmentAttachment,
    budget: u32,
    initial: u64,
    workspace: &mut AlignmentSearchWorkspace,
    pulse_interval: u64,
    control: &mut C,
) -> Result<(Option<u64>, AlignmentSearchMetrics), AlignmentError> {
    if budget == 0
        || budget as usize > problem.triples.len()
        || budget as usize >= workspace.frames.len()
    {
        return Err(AlignmentError::Budget);
    }
    if initial == 0 || initial >> problem.triples.len() != 0 || initial.count_ones() > budget {
        return Err(AlignmentError::Family);
    }
    if workspace.symmetry_triple_count != 0
        && (usize::from(workspace.symmetry_triple_count) != problem.triples.len()
            || initial & workspace.symmetry_fixed != workspace.symmetry_fixed)
    {
        return Err(AlignmentError::Symmetry);
    }
    if !workspace.compact_seen.is_empty()
        && (initial & workspace.compact_fixed != workspace.compact_fixed)
    {
        return Err(AlignmentError::Family);
    }
    workspace.seen.fill(0);
    workspace.compact_seen.fill([0; 5]);
    workspace.frames.fill(SearchFrame::default());
    #[cfg(feature = "control-plane")]
    {
        workspace.control_order_len.fill(0);
        workspace.control_order_cursor.fill(0);
    }
    workspace.frames[0] = SearchFrame {
        selected: initial,
        unresolved_cuts: problem.all_cut_mask(),
        ..SearchFrame::default()
    };
    workspace.initialize_symmetry_images(initial);
    let mut depth = 0_usize;
    let mut metrics = AlignmentSearchMetrics::default();
    let mut next_heartbeat = pulse_interval;
    let mut next_steering_check = STEERING_FLAG_STRIDE;
    let mut next_control_event = next_heartbeat.min(next_steering_check);
    let mut root = RootProgress::default();
    let mut completed_root_mask = 0_u64;

    loop {
        if !workspace.frames[depth].entered {
            let selected = workspace.frames[depth].selected;
            if !workspace.insert_seen(selected, depth)? {
                metrics.duplicate_states = metrics
                    .duplicate_states
                    .checked_add(1)
                    .ok_or(AlignmentError::Overflow)?;
                if depth == 0 {
                    break;
                }
                if depth == 1 {
                    complete_root(&mut root, &mut completed_root_mask);
                }
                depth -= 1;
                continue;
            }
            metrics.states = metrics
                .states
                .checked_add(1)
                .ok_or(AlignmentError::Overflow)?;
            if CONTROLLED && metrics.states >= next_control_event {
                if metrics.states >= next_steering_check {
                    next_steering_check = next_steering_check.saturating_add(STEERING_FLAG_STRIDE);
                    if control.steering_pending() {
                        control.safe_point(alignment_search_point(
                            metrics,
                            depth,
                            selected,
                            workspace.frames[depth].unresolved_cuts,
                            root,
                            workspace.frames[0].branch_bits,
                            completed_root_mask,
                        ))?;
                    }
                }
                if metrics.states >= next_heartbeat {
                    control.heartbeat(alignment_search_point(
                        metrics,
                        depth,
                        selected,
                        workspace.frames[depth].unresolved_cuts,
                        root,
                        workspace.frames[0].branch_bits,
                        completed_root_mask,
                    ))?;
                    next_heartbeat = next_heartbeat.saturating_add(pulse_interval);
                }
                next_control_event = next_heartbeat.min(next_steering_check);
            }
            let (violation, packing, unresolved_cuts) = problem.violation_summary(
                selected,
                workspace.frames[depth].unresolved_cuts,
                budget - selected.count_ones(),
            );
            workspace.frames[depth].unresolved_cuts = unresolved_cuts;
            let Some(clause) = violation else {
                return Ok((Some(selected), metrics));
            };
            let branch_bits = clause & !selected;
            if depth == 1 && root.candidate.is_some() && !root.sized {
                root.sized = true;
                root.initial_unresolved =
                    unresolved_cuts.iter().map(|word| word.count_ones()).sum();
                root.initial_packing = packing;
                root.initial_branches = branch_bits.count_ones();
            }
            if selected.count_ones().saturating_add(packing) > budget || branch_bits == 0 {
                metrics.infeasible_states = metrics
                    .infeasible_states
                    .checked_add(1)
                    .ok_or(AlignmentError::Overflow)?;
                if depth == 0 {
                    break;
                }
                if depth == 1 {
                    complete_root(&mut root, &mut completed_root_mask);
                }
                depth -= 1;
                continue;
            }
            workspace.frames[depth].branch_bits = branch_bits;
            if depth == 0 {
                root.total = branch_bits.count_ones();
            }
            workspace.frames[depth].entered = true;
            #[cfg(feature = "control-plane")]
            if CONTROLLED && control.ordering_active(root.candidate, root.orbit) {
                let len = prepare_controlled_order(
                    ControlledOrderInput {
                        problem,
                        budget,
                        depth,
                        frame: workspace.frames[depth],
                        root,
                        root_orbit_representative: &workspace.root_orbit_representative,
                    },
                    control,
                    &mut workspace.control_order[depth],
                )?;
                workspace.control_order_len[depth] = len;
                workspace.control_order_cursor[depth] = 0;
            }
        }

        let branch_bits = workspace.frames[depth].branch_bits;
        if branch_bits != 0 {
            // The controlled monomorphization may replace the default bit;
            // the ordinary monomorphization compiles that branch away.
            #[allow(unused_mut)]
            let mut bit = branch_bits & branch_bits.wrapping_neg();
            #[cfg(feature = "control-plane")]
            if CONTROLLED && workspace.control_order_len[depth] != 0 {
                let cursor = &mut workspace.control_order_cursor[depth];
                while *cursor < workspace.control_order_len[depth] {
                    let candidate = workspace.control_order[depth][*cursor as usize];
                    *cursor += 1;
                    let ordered_bit = 1_u64 << candidate;
                    if branch_bits & ordered_bit != 0 {
                        bit = ordered_bit;
                        break;
                    }
                }
            }
            workspace.frames[depth].branch_bits ^= bit;
            if depth == 0 {
                root = RootProgress {
                    candidate: Some(bit.trailing_zeros()),
                    orbit: Some(
                        workspace.root_orbit_representative[bit.trailing_zeros() as usize] as u32,
                    ),
                    ordinal: root.total.saturating_sub(
                        workspace.frames[0]
                            .branch_bits
                            .count_ones()
                            .saturating_add(1),
                    ),
                    total: root.total,
                    start_metrics: metrics,
                    ..RootProgress::default()
                };
            }
            let selected = workspace.frames[depth].selected | bit;
            let unresolved_cuts = workspace.frames[depth].unresolved_cuts;
            workspace.extend_symmetry_images(depth, bit.trailing_zeros() as usize);
            depth += 1;
            workspace.frames[depth] = SearchFrame {
                selected,
                unresolved_cuts,
                ..SearchFrame::default()
            };
        } else if depth == 0 {
            break;
        } else {
            if depth == 1 {
                complete_root(&mut root, &mut completed_root_mask);
            }
            depth -= 1;
        }
    }
    Ok((None, metrics))
}

#[inline]
fn alignment_search_point(
    metrics: AlignmentSearchMetrics,
    depth: usize,
    selected: u64,
    unresolved_cuts: [u64; 2],
    root: RootProgress,
    root_remaining: u64,
    completed_root_mask: u64,
) -> AlignmentSearchPoint {
    let root_in_flight = u32::from(depth > 0);
    AlignmentSearchPoint {
        metrics,
        depth: depth as u32,
        selected_count: selected.count_ones(),
        unresolved_count: unresolved_cuts.iter().map(|word| word.count_ones()).sum(),
        root_done: root
            .total
            .saturating_sub(root_remaining.count_ones() + root_in_flight),
        root_total: root.total,
        root_candidate: root.candidate,
        root_orbit: root.orbit,
        root_states: metrics.states.saturating_sub(root.start_metrics.states),
        root_duplicates: metrics
            .duplicate_states
            .saturating_sub(root.start_metrics.duplicate_states),
        root_infeasible: metrics
            .infeasible_states
            .saturating_sub(root.start_metrics.infeasible_states),
        root_ordinal: root.ordinal,
        root_sized: root.sized,
        root_initial_unresolved: root.initial_unresolved,
        root_initial_packing: root.initial_packing,
        root_initial_branches: root.initial_branches,
        active_root_mask: root.candidate.map_or(0, |candidate| 1_u64 << candidate),
        completed_root_mask,
    }
}

#[inline]
fn complete_root(root: &mut RootProgress, completed_root_mask: &mut u64) {
    if let Some(candidate) = root.candidate.take() {
        *completed_root_mask |= 1_u64 << candidate;
    }
}

#[cfg(feature = "control-plane")]
struct ControlledOrderInput<'a> {
    problem: &'a AlignmentAttachment,
    budget: u32,
    depth: usize,
    frame: SearchFrame,
    root: RootProgress,
    root_orbit_representative: &'a [u8; 56],
}

#[cfg(feature = "control-plane")]
#[inline(never)]
fn prepare_controlled_order<C: AlignmentSearchControl>(
    input: ControlledOrderInput<'_>,
    control: &mut C,
    order: &mut [u8; 56],
) -> Result<u8, AlignmentError> {
    let ControlledOrderInput {
        problem,
        budget,
        depth,
        frame,
        root,
        root_orbit_representative,
    } = input;
    let mut candidates = frame.branch_bits;
    let mut scored = [(i64::MIN, u8::MAX); 56];
    let mut len = 0usize;
    let branch_count = candidates.count_ones();
    let unresolved_count = frame
        .unresolved_cuts
        .iter()
        .map(|word| word.count_ones())
        .sum();
    while candidates != 0 {
        let bit = candidates & candidates.wrapping_neg();
        candidates ^= bit;
        let candidate = bit.trailing_zeros();
        let root_candidate = if depth == 0 {
            Some(candidate)
        } else {
            root.candidate
        };
        let root_orbit = if depth == 0 {
            Some(root_orbit_representative[candidate as usize] as u32)
        } else {
            root.orbit
        };
        if !control.ordering_active(root_candidate, root_orbit) {
            scored[len] = (0, candidate as u8);
            len += 1;
            continue;
        }
        let selected = frame.selected | bit;
        let (child_violation, packing, child_unresolved) = problem.violation_summary(
            selected,
            frame.unresolved_cuts,
            budget - selected.count_ones(),
        );
        let child_unresolved_count = child_unresolved.iter().map(|word| word.count_ones()).sum();
        let child_branch_count = child_violation
            .map(|clause| (clause & !selected).count_ones())
            .unwrap_or(0);
        let score = control.score_branch(AlignmentBranchFeatures {
            depth: depth as u32,
            selected_count: frame.selected.count_ones(),
            candidate,
            branch_count,
            unresolved_count,
            child_unresolved_count,
            child_packing: packing,
            root_candidate,
            root_orbit,
            root_ordinal: root.ordinal,
            root_total: root.total,
            root_sized: depth == 0 || root.sized,
            root_initial_unresolved: if depth == 0 {
                child_unresolved_count
            } else {
                root.initial_unresolved
            },
            root_initial_packing: if depth == 0 {
                packing
            } else {
                root.initial_packing
            },
            root_initial_branches: if depth == 0 {
                child_branch_count
            } else {
                root.initial_branches
            },
        })?;
        scored[len] = (score, candidate as u8);
        len += 1;
    }
    scored[..len]
        .sort_unstable_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
    for (slot, &(_, candidate)) in order.iter_mut().zip(&scored[..len]) {
        *slot = candidate;
    }
    Ok(len as u8)
}

#[cfg(test)]
mod tests;
