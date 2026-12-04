use super::*;
/// Presized exact completion, admitted only when its entire subset bound fits.
pub(super) struct Exact {
    candidates: Vec<u64>,
    chosen: Vec<u32>,
    depth: usize,
    target: usize,
    words: usize,
    vertices: usize,
}
impl Exact {
    pub fn new(graph: &DirectColoringGraph, limits: Limits) -> Result<Self, StructuredSatError> {
        let target = graph.colors + 1;
        let depth = target.min(graph.vertices) + 1;
        let (mut binomial, mut subsets) = (1u128, 1u128);
        if target <= graph.vertices {
            for d in 1..=target {
                binomial = binomial.saturating_mul((graph.vertices - d + 1) as u128) / (d as u128);
                subsets = subsets.saturating_add(binomial);
                if subsets > limits.work as u128 {
                    return Err(StructuredSatError::Capacity);
                }
            }
        }
        let bytes = (depth as u128) * (graph.words as u128 * 8 + 4);
        let work = subsets
            .saturating_mul(32 + 8 * graph.words as u128)
            .saturating_add(bytes);
        if work > limits.work.min(1 << 27) as u128
            || bytes > limits.workspace_bytes.min(128 << 20) as u128
        {
            return Err(StructuredSatError::Capacity);
        }
        Ok(Self {
            candidates: vec![0; depth * graph.words],
            chosen: vec![0; depth],
            depth: 0,
            target,
            words: graph.words,
            vertices: graph.vertices,
        })
    }
    pub fn run(&mut self, graph: &DirectColoringGraph) -> bool {
        #[cfg(test)]
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        self.depth = 0;
        self.candidates.fill(0);
        if self.target > self.vertices {
            return false;
        }
        for word in 0..self.words {
            self.candidates[word] = u64::MAX;
        }
        if !self.vertices.is_multiple_of(64) {
            self.candidates[self.words - 1] = (1u64 << (self.vertices % 64)) - 1;
        }
        loop {
            let base = self.depth * self.words;
            let mut count = 0;
            let mut next = NONE;
            for word in 0..self.words {
                let bits = self.candidates[base + word];
                count += bits.count_ones() as usize;
                if next == NONE && bits != 0 {
                    next = (word * 64 + bits.trailing_zeros() as usize) as u32;
                }
            }
            if next == NONE || self.depth + count < self.target {
                if self.depth == 0 {
                    return false;
                }
                self.depth -= 1;
                continue;
            }
            let vertex = next as usize;
            self.candidates[base + vertex / 64] &= !(1u64 << (vertex % 64));
            self.chosen[self.depth] = next;
            if self.depth + 1 == self.target {
                self.depth += 1;
                return true;
            }
            for word in 0..self.words {
                self.candidates[base + self.words + word] =
                    self.candidates[base + word] & graph.adjacency[vertex * self.words + word];
            }
            self.depth += 1;
        }
    }
    pub fn clique(&self) -> &[u32] {
        &self.chosen[..self.depth]
    }
}
