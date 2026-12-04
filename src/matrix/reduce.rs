//! Full binary row reduction over an already prepared basis.
use super::*;

// One source expansion for the packed block and tail XOR schedule.
macro_rules! xor_words {
    ($destination:expr, $source:expr) => {{
        let (blocks, tail) = $destination.as_chunks_mut::<4>();
        let (reducers, end) = $source.as_chunks::<4>();
        for (block, reducer) in blocks.iter_mut().zip(reducers) {
            for index in 0..4 {
                block[index] ^= reducer[index];
            }
        }
        for (entry, &reducer) in tail.iter_mut().zip(end) {
            *entry ^= reducer;
        }
    }};
}

impl<const LABEL_WORDS: usize, const TRACK_LABELS: bool>
    PackedBinaryReducer<LABEL_WORDS, TRACK_LABELS>
{
    /// Complete a fully reduced affine system while preserving free values.
    /// Each pivot row contains no other pivot column.
    pub(crate) fn complete_assignment(&self, variables: usize, assignment: &mut [u64]) {
        for pivot in (0..variables).rev() {
            let Some(row) = self.coefficients(pivot) else {
                continue;
            };
            let mut value = (row[variables / 64] >> (variables % 64)) & 1;
            for (&coefficients, &values) in row.iter().zip(assignment.iter()) {
                value ^= u64::from((coefficients & values).count_ones() & 1);
            }
            value ^= (assignment[pivot / 64] >> (pivot % 64)) & 1;
            assignment[pivot / 64] =
                (assignment[pivot / 64] & !(1 << (pivot % 64))) | (value << (pivot % 64));
        }
    }

    /// Clear higher pivot columns. Scans count set columns in the original
    /// echelon row; updates count the complete coefficient and label strides.
    pub(crate) fn fully_reduce(&mut self, variables: usize) -> [u64; 3] {
        let mut counts = [0; 3];
        for pivot in (0..variables).rev() {
            let Some(index) = self.pivot_to_row_for_column(pivot) else {
                continue;
            };
            // Visit the original set bits, even if a prior XOR cleared one.
            // This preserves the deterministic schedule and its work counts.
            for (out, &value) in self
                .scratch
                .iter_mut()
                .zip(&self.pivot_rows[index * self.word_count..(index + 1) * self.word_count])
            {
                // Preserve bounded word copies instead of runtime memcpy.
                *out = std::hint::black_box(value);
            }
            for word in pivot / 64..self.word_count {
                let mut bits = self.scratch[word];
                if word == pivot / 64 {
                    bits &= u64::MAX.checked_shl((pivot % 64 + 1) as u32).unwrap_or(0);
                }
                if word == variables / 64 {
                    bits &= (1_u64 << (variables % 64)) - 1;
                }
                while bits != 0 {
                    let other = word * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    counts[0] += 1;
                    if let Some(source) = self.pivot_to_row_for_column(other) {
                        xor_rows(&mut self.pivot_rows, self.word_count, index, source);
                        let stride = self.label_stride();
                        xor_rows(&mut self.row_labels, stride, index, source);
                        counts[1] += self.word_count as u64;
                        counts[2] += self.label_stride() as u64;
                    }
                }
            }
        }
        counts
    }

    pub(crate) fn coefficients(&self, column: usize) -> Option<&[u64]> {
        let index = self.pivot_to_row_for_column(column)?;
        Some(&self.pivot_rows[index * self.word_count..(index + 1) * self.word_count])
    }

    pub(crate) fn labels(&self, column: usize) -> Option<&[u64]> {
        let index = self.pivot_to_row_for_column(column)?;
        let stride = self.label_stride();
        Some(&self.row_labels[index * stride..(index + 1) * stride])
    }
}

#[inline(always)]
fn xor_rows(pool: &mut [u64], stride: usize, destination: usize, source: usize) {
    let (destination, source) = if destination < source {
        let (before, after) = pool.split_at_mut(source * stride);
        (
            &mut before[destination * stride..(destination + 1) * stride],
            &after[..stride],
        )
    } else {
        let (before, after) = pool.split_at_mut(destination * stride);
        (
            &mut after[..stride],
            &before[source * stride..(source + 1) * stride],
        )
    };
    xor_words!(destination, source);
}

#[cfg(test)]
mod tests;
