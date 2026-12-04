//! Exact subset-sum feasibility with selected-item witness readout.
//!
//! A packed bitmap is efficient when the signed sum range is narrow. Two sorted
//! half-sum lists avoid dependence on that range when the item count is small.
//! Compilation chooses the representation once and proves its memory bounds.
//! Both evaluators use caller-owned storage and iterative traversal.
//!
//! This is an existence readout. The exact multiset-counting API remains in
//! [`crate::bounded_subset_sum`].

use crate::bounded_subset_sum::BoundedSubsetSumError as Error;

pub const MAX_FEASIBILITY_BITMAP_WORDS: usize = 4_194_304;
pub const MAX_FEASIBILITY_HALF_SUMS: usize = 16_777_216;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubsetSumMethod {
    Automatic,
    Bitmap,
    MeetInTheMiddle,
}

#[derive(Clone, Copy, Debug)]
pub struct SubsetSumFeasibilityBounds {
    pub maximum_items: usize,
    pub maximum_bitmap_words: usize,
    pub maximum_half_sums: usize,
}

impl Default for SubsetSumFeasibilityBounds {
    fn default() -> Self {
        Self {
            maximum_items: 4_096,
            maximum_bitmap_words: MAX_FEASIBILITY_BITMAP_WORDS,
            maximum_half_sums: 1_048_576,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SubsetSumFeasibilityPlan {
    weights: Box<[i64]>,
    target: i64,
    normalized_weights: Option<Box<[i64]>>,
    normalized_target: i64,
    target_divisible: bool,
    minimum_sum: i64,
    maximum_sum: i64,
    method: SubsetSumMethod,
    bitmap_words: usize,
    last_word_mask: u64,
    half_items: usize,
    left_sums: usize,
    right_sums: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct HalfSum {
    sum: i64,
    mask: u64,
}

const _: () = assert!(std::mem::size_of::<HalfSum>() == 16);
const _: () = assert!(std::mem::align_of::<HalfSum>() == 8);

#[derive(Debug)]
pub struct SubsetSumFeasibilityWorkspace {
    rows: Box<[u64]>,
    left: Box<[HalfSum]>,
    right: Box<[HalfSum]>,
    scratch: Box<[HalfSum]>,
    work_items: u64,
}

impl SubsetSumFeasibilityWorkspace {
    /// Word updates or generated half-sum records plus merge comparisons.
    pub fn work_items(&self) -> u64 {
        self.work_items
    }
}

impl SubsetSumFeasibilityPlan {
    pub fn compile(
        weights: &[i64],
        target: i64,
        bounds: SubsetSumFeasibilityBounds,
        requested: SubsetSumMethod,
    ) -> Result<Self, Error> {
        if bounds.maximum_items == 0
            || bounds.maximum_items > 4_096
            || bounds.maximum_bitmap_words > MAX_FEASIBILITY_BITMAP_WORDS
            || bounds.maximum_half_sums > MAX_FEASIBILITY_HALF_SUMS
        {
            return Err(Error::InvalidBounds);
        }
        if weights.is_empty() || weights.len() > bounds.maximum_items {
            return Err(Error::InvalidWeights);
        }
        let (normalized_weights, normalized_target, target_divisible) =
            crate::bounded_subset_sum::normalize_subset(weights, target);
        let scaled_weights = normalized_weights.as_deref().unwrap_or(weights);
        let mut minimum = 0_i128;
        let mut maximum = 0_i128;
        for &weight in scaled_weights {
            if weight < 0 {
                minimum += i128::from(weight);
            } else {
                maximum += i128::from(weight);
            }
        }
        let minimum_sum = i64::try_from(minimum).map_err(|_| Error::SumRange)?;
        let maximum_sum = i64::try_from(maximum).map_err(|_| Error::SumRange)?;
        let width = maximum - minimum + 1;
        let words = usize::try_from((width + 63) / 64).unwrap_or(usize::MAX);
        let bitmap_allowed = words
            .checked_mul(weights.len() + 1)
            .is_some_and(|total| total <= bounds.maximum_bitmap_words);
        let half_items = weights.len() / 2;
        let left_sums = 1_usize.checked_shl(half_items as u32).unwrap_or(usize::MAX);
        let right_sums = 1_usize
            .checked_shl((weights.len() - half_items) as u32)
            .unwrap_or(usize::MAX);
        let halves_allowed = weights.len() <= 64
            && left_sums <= bounds.maximum_half_sums
            && right_sums <= bounds.maximum_half_sums;
        // Keep the original automatic choice whenever it admitted the input,
        // because the two methods can return different valid witnesses.
        let original_method =
            if requested == SubsetSumMethod::Automatic && normalized_weights.is_some() {
                let original_min: i128 = weights
                    .iter()
                    .filter(|&&w| w < 0)
                    .map(|&w| i128::from(w))
                    .sum();
                let original_max: i128 = weights
                    .iter()
                    .filter(|&&w| w > 0)
                    .map(|&w| i128::from(w))
                    .sum();
                let original_words =
                    usize::try_from((original_max - original_min + 64) / 64).unwrap_or(usize::MAX);
                let original_bitmap = original_words
                    .checked_mul(weights.len() + 1)
                    .is_some_and(|total| total <= bounds.maximum_bitmap_words);
                if i64::try_from(original_min).is_err() || i64::try_from(original_max).is_err() {
                    None
                } else if original_bitmap
                    && (!halves_allowed
                        || original_words * weights.len() <= 4 * (left_sums + right_sums))
                {
                    Some(SubsetSumMethod::Bitmap)
                } else if halves_allowed {
                    Some(SubsetSumMethod::MeetInTheMiddle)
                } else {
                    None
                }
            } else {
                None
            };
        let method = match requested {
            SubsetSumMethod::Automatic if original_method.is_some() => original_method.unwrap(),
            SubsetSumMethod::Automatic
                if bitmap_allowed
                    && (!halves_allowed
                        || words * weights.len() <= 4 * (left_sums + right_sums)) =>
            {
                SubsetSumMethod::Bitmap
            }
            SubsetSumMethod::Automatic if halves_allowed => SubsetSumMethod::MeetInTheMiddle,
            SubsetSumMethod::Bitmap if bitmap_allowed => SubsetSumMethod::Bitmap,
            SubsetSumMethod::MeetInTheMiddle if halves_allowed => SubsetSumMethod::MeetInTheMiddle,
            _ => return Err(Error::WorkLimit),
        };
        let remainder = (width % 64) as u32;
        Ok(Self {
            weights: weights.into(),
            target,
            normalized_weights,
            normalized_target,
            target_divisible,
            minimum_sum,
            maximum_sum,
            method,
            bitmap_words: if method == SubsetSumMethod::Bitmap {
                words
            } else {
                0
            },
            last_word_mask: if remainder == 0 {
                u64::MAX
            } else {
                (1_u64 << remainder) - 1
            },
            half_items,
            left_sums: if method == SubsetSumMethod::MeetInTheMiddle {
                left_sums
            } else {
                0
            },
            right_sums: if method == SubsetSumMethod::MeetInTheMiddle {
                right_sums
            } else {
                0
            },
        })
    }

    pub fn method(&self) -> SubsetSumMethod {
        self.method
    }

    pub fn witness_words(&self) -> usize {
        self.weights.len().div_ceil(64)
    }

    pub fn workspace(&self) -> SubsetSumFeasibilityWorkspace {
        let half_capacity = self.left_sums.max(self.right_sums);
        SubsetSumFeasibilityWorkspace {
            rows: vec![0; self.bitmap_words * (self.weights.len() + 1)].into_boxed_slice(),
            left: vec![HalfSum::default(); half_capacity].into_boxed_slice(),
            right: vec![HalfSum::default(); half_capacity].into_boxed_slice(),
            scratch: vec![HalfSum::default(); half_capacity].into_boxed_slice(),
            work_items: 0,
        }
    }

    pub fn work_bound(&self) -> u64 {
        match self.method {
            SubsetSumMethod::Bitmap => (self.bitmap_words * self.weights.len()) as u64,
            SubsetSumMethod::MeetInTheMiddle => 3 * (self.left_sums + self.right_sums) as u64,
            SubsetSumMethod::Automatic => unreachable!("compilation selects a method"),
        }
    }

    pub fn solve_into(
        &self,
        workspace: &mut SubsetSumFeasibilityWorkspace,
        witness: &mut [u64],
    ) -> Result<bool, Error> {
        if witness.len() != self.witness_words() {
            return Err(Error::WitnessShape);
        }
        let half_capacity = self.left_sums.max(self.right_sums);
        if workspace.rows.len() != self.bitmap_words * (self.weights.len() + 1)
            || workspace.left.len() != half_capacity
            || workspace.right.len() != half_capacity
            || workspace.scratch.len() != half_capacity
        {
            return Err(Error::WorkspaceShape);
        }
        witness.fill(0);
        workspace.work_items = 0;
        if !self.target_divisible
            || self.normalized_target < self.minimum_sum
            || self.normalized_target > self.maximum_sum
        {
            return Ok(false);
        }
        if self.method == SubsetSumMethod::Bitmap && self.target == 0 {
            return Ok(true);
        }
        match self.method {
            SubsetSumMethod::Bitmap => Ok(self.solve_bitmap(workspace, witness)),
            SubsetSumMethod::MeetInTheMiddle => Ok(self.solve_halves(workspace, witness)),
            SubsetSumMethod::Automatic => unreachable!("compilation selects a method"),
        }
    }

    /// Checks a feasible selected-item certificate against the original weights.
    /// No compiled reachability row or half-sum list is consulted.
    pub fn verify_witness(&self, witness: &[u64]) -> Result<(), Error> {
        if witness.len() != self.witness_words()
            || !self.weights.len().is_multiple_of(64)
                && witness
                    .last()
                    .is_some_and(|&word| word >> (self.weights.len() % 64) != 0)
        {
            return Err(Error::InvalidCertificate);
        }
        let mut sum = 0_i128;
        for (item, &weight) in self.weights.iter().enumerate() {
            if witness[item / 64] >> (item % 64) & 1 != 0 {
                sum += i128::from(weight);
            }
        }
        if sum == i128::from(self.target) {
            Ok(())
        } else {
            Err(Error::InvalidCertificate)
        }
    }

    fn solve_bitmap(
        &self,
        workspace: &mut SubsetSumFeasibilityWorkspace,
        witness: &mut [u64],
    ) -> bool {
        let words = self.bitmap_words;
        let weights = self.normalized_weights.as_deref().unwrap_or(&self.weights);
        let mut index =
            (i128::from(self.normalized_target) - i128::from(self.minimum_sum)) as usize;
        let mut prefix = 0;
        workspace.rows[..words].fill(0);
        let zero = (-(i128::from(self.minimum_sum))) as usize;
        workspace.rows[zero / 64] = 1_u64 << (zero % 64);
        for (item, &weight) in weights.iter().enumerate() {
            let offset = weight.unsigned_abs() / 64;
            let bits = (weight.unsigned_abs() % 64) as u32;
            let (before, after) = workspace.rows.split_at_mut((item + 1) * words);
            let previous = &before[item * words..(item + 1) * words];
            let next = &mut after[..words];
            match (weight >= 0, bits == 0) {
                (true, true) => shift_row::<true, true>(previous, next, offset as usize, bits),
                (true, false) => shift_row::<true, false>(previous, next, offset as usize, bits),
                (false, true) => shift_row::<false, true>(previous, next, offset as usize, bits),
                (false, false) => shift_row::<false, false>(previous, next, offset as usize, bits),
            }
            next[words - 1] &= self.last_word_mask;
            prefix = item + 1;
            if next[index / 64] >> (index % 64) & 1 != 0 {
                break;
            }
        }
        workspace.work_items = (words * prefix) as u64;
        if workspace.rows[prefix * words + index / 64] >> (index % 64) & 1 == 0 {
            return false;
        }
        for item in (0..prefix).rev() {
            let previous = &workspace.rows[item * words..(item + 1) * words];
            if previous[index / 64] >> (index % 64) & 1 == 0 {
                index = (index as i128 - i128::from(weights[item])) as usize;
                witness[item / 64] |= 1_u64 << (item % 64);
            }
        }
        true
    }

    fn solve_halves(
        &self,
        workspace: &mut SubsetSumFeasibilityWorkspace,
        witness: &mut [u64],
    ) -> bool {
        let weights = self.normalized_weights.as_deref().unwrap_or(&self.weights);
        half_sums(
            &weights[..self.half_items],
            0,
            &mut workspace.left,
            &mut workspace.scratch,
        );
        half_sums(
            &weights[self.half_items..],
            self.half_items,
            &mut workspace.right,
            &mut workspace.scratch,
        );
        let mut left = 0;
        let mut right = self.right_sums;
        workspace.work_items = 2 * (self.left_sums + self.right_sums) as u64 - 4;
        while left < self.left_sums && right != 0 {
            let a = workspace.left[left];
            let b = workspace.right[right - 1];
            let sum = a.sum + b.sum;
            if sum < self.normalized_target {
                left += 1;
            } else if sum > self.normalized_target {
                right -= 1;
            } else {
                witness[0] = a.mask | b.mask;
                workspace.work_items += (left + self.right_sums - right + 1) as u64;
                return true;
            }
        }
        workspace.work_items += (left + self.right_sums - right) as u64;
        false
    }
}

#[inline(always)]
fn shift_row<const LEFT: bool, const ALIGNED: bool>(
    previous: &[u64],
    next: &mut [u64],
    offset: usize,
    bits: u32,
) {
    let words = previous.len();
    for word in 0..words {
        let mut shifted = 0;
        if LEFT {
            if word >= offset {
                shifted = previous[word - offset] << bits;
                if !ALIGNED && word > offset {
                    shifted |= previous[word - offset - 1] >> (64 - bits);
                }
            }
        } else if word + offset < words {
            shifted = previous[word + offset] >> bits;
            if !ALIGNED && word + offset + 1 < words {
                shifted |= previous[word + offset + 1] << (64 - bits);
            }
        }
        next[word] = previous[word] | shifted;
    }
}

fn half_sums(
    weights: &[i64],
    base: usize,
    sums: &mut Box<[HalfSum]>,
    scratch: &mut Box<[HalfSum]>,
) {
    sums[0] = HalfSum::default();
    let mut count = 1;
    for (item, &weight) in weights.iter().enumerate() {
        merge_half_sums(
            &sums[..count],
            &mut scratch[..2 * count],
            weight,
            1_u64 << (base + item),
        );
        std::mem::swap(sums, scratch);
        count *= 2;
    }
}

#[inline(never)]
fn merge_half_sums(source: &[HalfSum], output: &mut [HalfSum], weight: i64, bit: u64) {
    let mut plain = 0;
    let mut shifted = 0;
    for slot in output {
        if plain < source.len()
            && (shifted == source.len() || source[plain].sum <= source[shifted].sum + weight)
        {
            *slot = source[plain];
            plain += 1;
        } else {
            *slot = HalfSum {
                sum: source[shifted].sum + weight,
                mask: source[shifted].mask | bit,
            };
            shifted += 1;
        }
    }
}

#[cfg(test)]
mod tests;
