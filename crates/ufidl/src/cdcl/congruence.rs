//! Explanations of the equalities congruence closure derives: the literals
//! and earlier congruence steps that make each step's arguments equal.

use super::Lit;
use crate::contract::{CongruenceStep, RefinementVc, TermDef};
use std::collections::{BTreeSet, VecDeque};

const NO_LIT: Lit = Lit::MAX;

/// Why two terms were merged.
#[derive(Clone, Copy)]
enum Label {
    /// One or two true literals (an equality, or `a - b <= 0` and `b - a <= 0`).
    Lits([Lit; 2]),
    /// Congruence step `k`.
    Step(u32),
}

/// Every merge of a congruence closure, in order, as an undirected graph.
/// Merges are only recorded; adjacency is built when an explanation is
/// needed.
pub(super) struct EqualityGraph {
    n_terms: usize,
    edges: Vec<(u32, u32, Label)>,
    /// Edge of each congruence step.
    step_edges: Vec<u32>,
}

impl EqualityGraph {
    /// Room for `merges` literal merges and one congruence step per term.
    pub(super) fn new(n_terms: usize, merges: usize) -> Self {
        Self {
            n_terms,
            edges: Vec::with_capacity(merges + n_terms),
            step_edges: Vec::with_capacity(n_terms),
        }
    }

    /// Forget every merge, keeping room for `merges` literal merges and one
    /// congruence step per term.
    pub(super) fn clear(&mut self, merges: usize) {
        self.edges.clear();
        self.step_edges.clear();
        self.edges.reserve(merges + self.n_terms);
    }

    /// Forget every merge after the first `merges` and every congruence
    /// step after the first `steps`.
    pub(super) fn truncate(&mut self, merges: usize, steps: usize) {
        self.edges.truncate(merges);
        self.step_edges.truncate(steps);
    }

    fn add(&mut self, a: u32, b: u32, label: Label) {
        self.edges.push((a, b, label));
    }

    /// Record a merge of `a` and `b` justified by `lit` and, if not
    /// [`Lit::MAX`], `second`.
    pub(super) fn add_lits(&mut self, a: u32, b: u32, lit: Lit, second: Lit) {
        self.add(a, b, Label::Lits([lit, second]));
    }

    /// Record the next congruence step.
    pub(super) fn add_step(&mut self, step: &CongruenceStep) {
        self.step_edges.push(self.edges.len() as u32);
        let k = self.step_edges.len() as u32 - 1;
        self.add(step.lhs, step.rhs, Label::Step(k));
    }

    /// Edges of a path from `x` to `y` over edges before `limit`.
    fn path(&self, adjacent: &[Vec<(u32, u32)>], x: u32, y: u32, limit: u32) -> Option<Vec<u32>> {
        let mut via = vec![u32::MAX; adjacent.len()];
        via[x as usize] = limit;
        let mut queue = VecDeque::from([x]);
        while let Some(u) = queue.pop_front() {
            if u == y {
                let mut out = Vec::new();
                let mut v = y;
                while v != x {
                    let e = via[v as usize];
                    out.push(e);
                    let (a, b, _) = self.edges[e as usize];
                    v = if a == v { b } else { a };
                }
                return Some(out);
            }
            for &(w, e) in &adjacent[u as usize] {
                if e < limit && via[w as usize] == u32::MAX {
                    via[w as usize] = e;
                    queue.push_back(w);
                }
            }
        }
        None
    }

    /// The literals and steps, in derivation order, that justify `used`
    /// steps of `congruences`; `None` if an argument pair is unconnected.
    pub(super) fn explain(
        &self,
        vc: &RefinementVc,
        congruences: &[CongruenceStep],
        used: &BTreeSet<u32>,
        lits: &mut BTreeSet<Lit>,
    ) -> Option<Vec<CongruenceStep>> {
        let mut adjacent = vec![Vec::new(); self.n_terms];
        for (e, &(a, b, _)) in self.edges.iter().enumerate() {
            adjacent[a as usize].push((b, e as u32));
            adjacent[b as usize].push((a, e as u32));
        }
        let mut needed = BTreeSet::new();
        let mut work: Vec<u32> = used.iter().copied().collect();
        while let Some(k) = work.pop() {
            if !needed.insert(k) {
                continue;
            }
            let step = congruences.get(k as usize)?;
            let (TermDef::App { args: a, .. }, TermDef::App { args: b, .. }) =
                (&vc.terms[step.lhs as usize], &vc.terms[step.rhs as usize])
            else {
                return None;
            };
            for (&x, &y) in a.iter().zip(b) {
                for e in self.path(&adjacent, x, y, self.step_edges[k as usize])? {
                    match self.edges[e as usize].2 {
                        Label::Lits(ls) => lits.extend(ls.into_iter().filter(|&l| l != NO_LIT)),
                        Label::Step(j) => work.push(j),
                    }
                }
            }
        }
        Some(
            needed
                .iter()
                .map(|&k| congruences[k as usize].clone())
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests;
