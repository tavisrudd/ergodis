//! Weighted power sums and multipoint evaluation by subproduct trees.
//!
//! Points are split into blocks whose size is the power of two at or above
//! the number of terms, so a short prefix never builds a deep tree. Each
//! block builds the products `P_v = prod (1 - x_i z)` over the dyadic ranges
//! of its points. Weighted power sums `sum_i w_i x_i^k` are the series
//! `N / P_root`, where the numerators `N_v = N_left P_right + N_right P_left`
//! are summed up the tree. Evaluating a polynomial at the points is the
//! transpose of that map: one middle product with `1 / P_root` at the root,
//! then middle products by the sibling products down the tree. Neither
//! direction divides by differences of points, so repeated and zero points
//! are allowed.

use crate::ntt::{Multiplier, NttPrime};
use crate::series::{inverse, InverseBuffers};

/// Presized storage for one block of a subproduct tree.
#[derive(Clone, Debug)]
pub(crate) struct TreeStorage {
    /// log2 of the largest block.
    max_depth: u32,
    /// Level `l` holds one polynomial of up to `2^l + 1` coefficients per
    /// node, at stride `2^l + 1`, from offset `level_offsets[l]`.
    products: Box<[u64]>,
    level_offsets: Box<[usize]>,
    /// Two levels of numerators or evaluation duals, at stride `2^l`.
    upper: Box<[u64]>,
    lower: Box<[u64]>,
    /// The second product of each node's numerator, and each block's
    /// contribution to the power sums.
    scratch: Box<[u64]>,
    /// `1 / P_root` to the number of terms requested.
    root_inverse: Box<[u64]>,
}

impl TreeStorage {
    /// Storage for blocks of up to `block` points, a power of two, and up to
    /// `terms` terms.
    pub(crate) fn new(block: usize, terms: usize) -> Self {
        debug_assert!(block.is_power_of_two());
        let max_depth = block.trailing_zeros();
        let mut level_offsets = vec![0usize; max_depth as usize + 2].into_boxed_slice();
        for level in 0..=max_depth as usize {
            let nodes = block >> level;
            level_offsets[level + 1] = level_offsets[level] + nodes * ((1 << level) + 1);
        }
        let total = level_offsets[max_depth as usize + 1];
        Self {
            max_depth,
            products: vec![0u64; total].into_boxed_slice(),
            level_offsets,
            upper: vec![0u64; block].into_boxed_slice(),
            lower: vec![0u64; block].into_boxed_slice(),
            scratch: vec![0u64; terms.max(block)].into_boxed_slice(),
            root_inverse: vec![0u64; terms].into_boxed_slice(),
        }
    }

    /// The depth of the blocks used for `terms` terms.
    fn depth_for(&self, terms: usize) -> u32 {
        terms
            .max(1)
            .next_power_of_two()
            .trailing_zeros()
            .min(self.max_depth)
    }
}

/// Write `sum_i weights[i] * points[i]^k` into `out[k]` for every `k`.
pub(crate) fn power_sums(
    prime: &NttPrime,
    multiplier: &mut Multiplier,
    inverse_buffers: &mut InverseBuffers,
    tree: &mut TreeStorage,
    points: &[u64],
    weights: &[u64],
    out: &mut [u64],
) {
    #[cfg(test)]
    let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    let field = *prime.field();
    let terms = out.len();
    out.fill(0);
    if terms == 0 {
        return;
    }
    let depth = tree.depth_for(terms);
    let block = 1 << depth;
    for (block_points, block_weights) in points.chunks(block).zip(weights.chunks(block)) {
        let count = block_points.len();
        build(prime, multiplier, tree, depth, block_points);
        tree.upper[..count].copy_from_slice(block_weights);
        let mut size = 1;
        for level in 0..depth as usize {
            let nodes = count.div_ceil(size);
            for parent in 0..nodes.div_ceil(2) {
                let left = 2 * parent;
                let right = left + 1;
                let left_len = size.min(count - left * size);
                let left_numerator = &tree.upper[left * size..left * size + left_len];
                let parent_out = &mut tree.lower[2 * parent * size..];
                if right >= nodes {
                    parent_out[..left_len].copy_from_slice(left_numerator);
                    continue;
                }
                let right_len = size.min(count - right * size);
                let right_numerator = &tree.upper[right * size..right * size + right_len];
                let parent_len = left_len + right_len;
                let left_product = node(&tree.products, &tree.level_offsets, level, left, left_len);
                let right_product =
                    node(&tree.products, &tree.level_offsets, level, right, right_len);
                multiplier.multiply(
                    prime,
                    left_numerator,
                    right_product,
                    &mut parent_out[..parent_len],
                );
                let second = &mut tree.scratch[..parent_len];
                multiplier.multiply(prime, right_numerator, left_product, second);
                for (slot, &term) in parent_out[..parent_len].iter_mut().zip(second.iter()) {
                    *slot = field.add(*slot, term);
                }
            }
            core::mem::swap(&mut tree.upper, &mut tree.lower);
            size *= 2;
        }
        let root = node(
            &tree.products,
            &tree.level_offsets,
            depth as usize,
            0,
            count,
        );
        let root_inverse = &mut tree.root_inverse[..terms];
        inverse(prime, multiplier, inverse_buffers, root, root_inverse);
        let contribution = &mut tree.scratch[..terms];
        multiplier.multiply(prime, &tree.upper[..count], root_inverse, contribution);
        for (slot, &term) in out.iter_mut().zip(contribution.iter()) {
            *slot = field.add(*slot, term);
        }
    }
}

/// Write `polynomial(points[i])` into `out[i]` for every point.
pub(crate) fn evaluate(
    prime: &NttPrime,
    multiplier: &mut Multiplier,
    inverse_buffers: &mut InverseBuffers,
    tree: &mut TreeStorage,
    polynomial: &[u64],
    points: &[u64],
    out: &mut [u64],
) {
    #[cfg(test)]
    let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    let terms = polynomial.len();
    if terms == 0 {
        out.fill(0);
        return;
    }
    let depth = tree.depth_for(terms);
    let block = 1 << depth;
    for (block_points, block_out) in points.chunks(block).zip(out.chunks_mut(block)) {
        let count = block_points.len();
        build(prime, multiplier, tree, depth, block_points);
        let root = node(
            &tree.products,
            &tree.level_offsets,
            depth as usize,
            0,
            count,
        );
        let root_inverse = &mut tree.root_inverse[..terms];
        inverse(prime, multiplier, inverse_buffers, root, root_inverse);
        multiplier.middle_product(prime, root_inverse, polynomial, &mut tree.upper[..count]);
        let mut size = block;
        for level in (0..depth as usize).rev() {
            size /= 2;
            let nodes = count.div_ceil(size);
            for parent in 0..nodes.div_ceil(2) {
                let left = 2 * parent;
                let right = left + 1;
                let left_len = size.min(count - left * size);
                let parent_start = 2 * parent * size;
                if right >= nodes {
                    tree.lower[parent_start..parent_start + left_len]
                        .copy_from_slice(&tree.upper[parent_start..parent_start + left_len]);
                    continue;
                }
                let right_len = size.min(count - right * size);
                let parent_dual = &tree.upper[parent_start..parent_start + left_len + right_len];
                let left_product = node(&tree.products, &tree.level_offsets, level, left, left_len);
                let right_product =
                    node(&tree.products, &tree.level_offsets, level, right, right_len);
                let (left_out, right_out) = tree.lower[parent_start..].split_at_mut(left_len);
                multiplier.middle_product(prime, right_product, parent_dual, left_out);
                multiplier.middle_product(
                    prime,
                    left_product,
                    parent_dual,
                    &mut right_out[..right_len],
                );
            }
            core::mem::swap(&mut tree.upper, &mut tree.lower);
        }
        block_out.copy_from_slice(&tree.upper[..count]);
    }
}

/// The product at `index` of `level`, covering `len` points.
fn node<'a>(
    products: &'a [u64],
    level_offsets: &[usize],
    level: usize,
    index: usize,
    len: usize,
) -> &'a [u64] {
    let start = level_offsets[level] + index * ((1 << level) + 1);
    &products[start..start + len + 1]
}

/// Fill levels `0..=depth` of the tree for one block of points.
fn build(
    prime: &NttPrime,
    multiplier: &mut Multiplier,
    tree: &mut TreeStorage,
    depth: u32,
    points: &[u64],
) {
    let field = *prime.field();
    let count = points.len();
    for (leaf, &point) in tree.products[..2 * count].chunks_exact_mut(2).zip(points) {
        leaf[0] = field.one();
        leaf[1] = field.neg(point);
    }
    let mut size = 1;
    for level in 0..depth as usize {
        let nodes = count.div_ceil(size);
        let stride = size + 1;
        let parent_stride = 2 * size + 1;
        let (lower, upper) = tree.products.split_at_mut(tree.level_offsets[level + 1]);
        let lower = &lower[tree.level_offsets[level]..];
        for parent in 0..nodes.div_ceil(2) {
            let left = 2 * parent;
            let right = left + 1;
            let left_len = size.min(count - left * size);
            let left_product = &lower[left * stride..left * stride + left_len + 1];
            let out = &mut upper[parent * parent_stride..];
            if right >= nodes {
                out[..left_len + 1].copy_from_slice(left_product);
                continue;
            }
            let right_len = size.min(count - right * size);
            let right_product = &lower[right * stride..right * stride + right_len + 1];
            multiplier.multiply(
                prime,
                left_product,
                right_product,
                &mut out[..left_len + right_len + 1],
            );
        }
        size *= 2;
    }
}
