//! Signature table for congruence closure. Applications with the same
//! function symbol and the same argument classes (or argument values) meet
//! in one hash slot, so a pass over the applications replaces a comparison
//! of every pair.

use super::UnionFind;
use crate::contract::{RefinementVc, TermDef};
use std::collections::BTreeMap;

/// Applications of a formula with their interned symbols and flat argument
/// lists, and an open-addressing table over them sized at setup.
pub(super) struct Signatures {
    /// Term of each application.
    apps: Vec<u32>,
    /// Interned function symbol of each application.
    funcs: Vec<u32>,
    /// Arguments of application `i`: `args[start[i]..start[i + 1]]`.
    args: Vec<u32>,
    start: Vec<u32>,
    /// Application held by each slot, valid when its stamp is `stamp`.
    slots: Vec<u32>,
    stamps: Vec<u32>,
    stamp: u32,
    /// Bits of the hash that choose the first probe; `slots.len() - 1`
    /// except in tests that force every key into one probe chain.
    hash_mask: usize,
}

impl Signatures {
    pub(super) fn new(vc: &RefinementVc) -> Self {
        let mut symbols = BTreeMap::new();
        let (mut apps, mut funcs, mut args, mut start) =
            (Vec::new(), Vec::new(), Vec::new(), vec![0]);
        for (i, t) in vc.terms.iter().enumerate() {
            if let TermDef::App { func, args: a, .. } = t {
                let next = symbols.len() as u32;
                apps.push(i as u32);
                funcs.push(*symbols.entry(func.as_str()).or_insert(next));
                args.extend_from_slice(a);
                start.push(args.len() as u32);
            }
        }
        // At most half full, so every probe chain ends at an empty slot.
        let n_slots = (2 * apps.len()).next_power_of_two();
        Self {
            apps,
            funcs,
            args,
            start,
            slots: vec![0; n_slots],
            stamps: vec![0; n_slots],
            stamp: 0,
            hash_mask: n_slots - 1,
        }
    }

    /// Arguments of application `i`.
    pub(super) fn args(&self, i: usize) -> &[u32] {
        &self.args[self.start[i] as usize..self.start[i + 1] as usize]
    }

    /// Empty the table.
    fn clear(&mut self) {
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.stamps.fill(0);
            self.stamp = 1;
        }
    }

    /// Insert application `i` under its symbol and the `key` of each
    /// argument, or return an application already present whose symbol,
    /// arity and argument keys all match. A hash collision only lengthens
    /// the probe; the full comparison decides a match.
    fn insert(&mut self, i: usize, mut key: impl FnMut(u32) -> i64) -> Option<usize> {
        let mut h = u64::from(self.funcs[i]).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        for &x in self.args(i) {
            h = (h ^ key(x) as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        }
        let mask = self.slots.len() - 1;
        let mut s = (h >> 32) as usize & self.hash_mask;
        while self.stamps[s] == self.stamp {
            let j = self.slots[s] as usize;
            if self.funcs[j] == self.funcs[i]
                && self.args(j).len() == self.args(i).len()
                && (0..self.args(i).len()).all(|k| key(self.args(j)[k]) == key(self.args(i)[k]))
            {
                return Some(j);
            }
            s = (s + 1) & mask;
        }
        self.stamps[s] = self.stamp;
        self.slots[s] = i as u32;
        None
    }

    /// Close `uf` under congruence: merge applications whose symbols match
    /// and whose arguments are in the same classes, calling `merged(a, b)`
    /// for each merge of application terms `a` and `b` once their arguments
    /// are already merged. Repeats passes until one merges nothing; returns
    /// the number of passes.
    pub(super) fn close<const UNDO: bool>(
        &mut self,
        uf: &mut UnionFind<UNDO>,
        mut merged: impl FnMut(u32, u32),
    ) -> u32 {
        let mut passes = 0;
        loop {
            passes += 1;
            self.clear();
            let mut changed = false;
            for i in 0..self.apps.len() {
                let Some(j) = self.insert(i, |x| i64::from(uf.find(x))) else {
                    continue;
                };
                let (a, b) = (self.apps[j], self.apps[i]);
                if uf.union(a, b) {
                    merged(a, b);
                    changed = true;
                }
            }
            if !changed {
                return passes;
            }
        }
    }

    /// The first pair of applications `(i, j)` with matching symbols and
    /// argument values but different values of their own.
    pub(super) fn inconsistent(&mut self, vals: &[i64]) -> Option<(usize, usize)> {
        self.clear();
        for i in 0..self.apps.len() {
            if let Some(j) = self.insert(i, |x| vals[x as usize]) {
                if vals[self.apps[i] as usize] != vals[self.apps[j] as usize] {
                    return Some((j, i));
                }
            }
        }
        None
    }

    /// A table whose every key starts probing at the first slot, so every
    /// lookup collides.
    #[cfg(test)]
    pub(super) fn with_one_probe_chain(vc: &RefinementVc) -> Self {
        Self {
            hash_mask: 0,
            ..Self::new(vc)
        }
    }
}

#[cfg(test)]
mod tests;
