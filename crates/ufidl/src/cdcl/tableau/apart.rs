//! Values that keep unequal terms apart.
//!
//! The simplex knows no disequality, so it leaves unconstrained terms at equal
//! values, and each pair that must differ then costs the search a split. One
//! `distinct` over many free terms costs a split per pair. A pass over the
//! terms that moves each one off its neighbours' values, within its bounds,
//! often satisfies all of them at once.
//!
//! The pass only looks for a model. Its values are used when they satisfy
//! every asserted bound and every disequality, both checked here from the
//! forms, and otherwise dropped; it says nothing about the constraints when it
//! fails.

use super::{past, Tableau, DEADLINE_ROWS, NO_HI, NO_LO};
use crate::contract::MAX_BOUND_ABS;

/// Lists of items per term, in one array.
struct PerTerm<T> {
    start: Vec<u32>,
    items: Vec<T>,
}

impl<T: Copy + Default> PerTerm<T> {
    /// The items `each` gives, by term. `each` runs twice and must give the
    /// same ones.
    fn new(n_terms: usize, each: impl Fn(&mut dyn FnMut(u32, T))) -> Self {
        let mut start = vec![0u32; n_terms + 1];
        each(&mut |x, _| start[x as usize + 1] += 1);
        for x in 0..n_terms {
            start[x + 1] += start[x];
        }
        let mut next = start.clone();
        let mut items = vec![T::default(); start[n_terms] as usize];
        each(&mut |x, item| {
            items[next[x as usize] as usize] = item;
            next[x as usize] += 1;
        });
        Self { start, items }
    }

    fn of(&self, x: usize) -> &[T] {
        &self.items[self.start[x] as usize..self.start[x + 1] as usize]
    }
}

impl Tableau {
    /// Change `vals`, integer values of the terms within every asserted
    /// bound, so that they still are and the terms of each of `pairs` differ.
    /// `false`, with `vals` unchanged, when one pass does not find such
    /// values. The pass visits each term, each entry of a form and each pair
    /// a fixed number of times, and sorts each term's neighbours once.
    #[cold]
    #[inline(never)]
    pub(in super::super) fn move_apart(&self, vals: &mut [i64], pairs: &[(u32, u32)]) -> bool {
        let n = self.n_terms as usize;
        let neighbours = PerTerm::new(n, |add| {
            for &(a, b) in pairs {
                add(a, b);
                add(b, a);
            }
        });
        let slacks = &self.cols[n..];
        // The bounded forms that hold each term, with its coefficient.
        let forms = PerTerm::new(n, |add| {
            for (s, col) in slacks.iter().enumerate() {
                if col.lo != NO_LO || col.hi != NO_HI {
                    for &(x, k) in self.form(s as u32) {
                        add(x, (s as u32, k));
                    }
                }
            }
        });
        let mut out = vals.to_vec();
        let value = |s: usize| -> i128 {
            // Terms are within 64 bits, and the coefficients of an atom sum
            // within 2^62, so nothing here overflows.
            let form = self.form(s as u32).iter();
            form.map(|&(x, k)| i128::from(k) * i128::from(vals[x as usize]))
                .sum()
        };
        let mut form_vals: Vec<i128> = (0..slacks.len()).map(value).collect();
        let most = (0..n).map(|x| neighbours.of(x).len()).max();
        let mut taken = Vec::with_capacity(most.unwrap_or(0));
        for x in 1..n {
            if x % DEADLINE_ROWS == 0 && past(self.deadline) {
                return false;
            }
            let near = neighbours.of(x);
            let old = i128::from(out[x]);
            if !near.iter().any(|&y| i128::from(out[y as usize]) == old) {
                continue;
            }
            // Where `x` can go while every other term stays.
            let most = i128::from(MAX_BOUND_ABS);
            let (mut lo, mut hi) = (-most, most);
            let mut within = |a: i128, b: i128| (lo, hi) = (lo.max(a), hi.min(b));
            let col = self.cols[x];
            if col.lo != NO_LO {
                within(col.lo.into(), most);
            }
            if col.hi != NO_HI {
                within(-most, col.hi.into());
            }
            for &(s, k) in forms.of(x) {
                let (col, k) = (slacks[s as usize], i128::from(k));
                let v = form_vals[s as usize];
                // `down` and `up` are how far the form can move, and `k` is
                // its change per step of `x`.
                let down = (col.lo != NO_LO).then(|| v - i128::from(col.lo));
                let up = (col.hi != NO_HI).then(|| i128::from(col.hi) - v);
                let (fewer, more) = if k > 0 { (down, up) } else { (up, down) };
                let steps = |room: i128| room.div_euclid(k.abs());
                within(
                    fewer.map_or(-most, |room| old - steps(room)),
                    more.map_or(most, |room| old + steps(room)),
                );
            }
            taken.clear();
            taken.extend(near.iter().map(|&y| i128::from(out[y as usize])));
            taken.sort_unstable();
            // One of the first `near.len() + 1` values on a side is free.
            let free = (1..=near.len() as i128 + 1)
                .flat_map(|d| [old + d, old - d])
                .find(|v| (lo..=hi).contains(v) && taken.binary_search(v).is_err());
            let Some(new) = free else { continue };
            for &(s, k) in forms.of(x) {
                form_vals[s as usize] += i128::from(k) * (new - old);
            }
            out[x] = new as i64;
        }
        let apart = pairs
            .iter()
            .all(|&(a, b)| out[a as usize] != out[b as usize]);
        let found = apart && self.holds_bounds(&out);
        if found {
            vals.copy_from_slice(&out);
        }
        found
    }
}

#[cfg(test)]
mod tests;
