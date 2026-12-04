use super::*;
use crate::sat::binary_phase::{build_binary_phase_incidence, propagate_binary_phases};

pub(super) struct Phases {
    signs: Vec<i8>,
    binary: Vec<[i32; 2]>,
    arcs: Vec<[i32; 2]>,
    offsets: Vec<u32>,
    queue: Vec<u32>,
    component: Vec<u32>,
    counts: Vec<[u32; 2]>,
    choices: Vec<u8>,
}
impl Phases {
    pub fn new(source: &Source) -> Self {
        let n = source.n();
        Self {
            signs: vec![0; n],
            binary: Vec::with_capacity(source.binary),
            arcs: Vec::with_capacity(2 * source.binary),
            offsets: vec![0; n + 1],
            queue: Vec::with_capacity(n),
            component: vec![0; n],
            counts: vec![[0; 2]; n],
            choices: vec![3; n],
        }
    }
    pub fn run(&mut self, source: &Source) -> Result<(), StructuredSatError> {
        #[cfg(test)]
        let _guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        self.signs.fill(0);
        self.binary.clear();
        self.component.fill(0);
        self.counts.fill([0; 2]);
        self.choices.fill(3);
        for id in 0..source.clauses as usize {
            let c = source.row(id);
            if c.len() == 2 {
                self.binary.push([c[0], c[1]]);
            } else {
                for &v in c {
                    let slot = &mut self.signs[v.unsigned_abs() as usize];
                    if *slot != 0 && *slot != v.signum() as i8 {
                        return Err(StructuredSatError::Encoding);
                    }
                    *slot = v.signum() as i8;
                }
            }
        }
        build_binary_phase_incidence(&self.binary, &mut self.arcs, &mut self.offsets)?;
        self.queue.clear();
        for v in 1..source.n() {
            if self.signs[v] != 0 {
                self.queue.push(v as u32);
            }
        }
        propagate_binary_phases(&mut self.signs, &self.arcs, &self.offsets, &mut self.queue)?;
        let mut components = 0;
        for v in 1..source.n() {
            if self.signs[v] != 0 || self.offsets[v] == self.offsets[v + 1] {
                continue;
            }
            components += 1;
            self.signs[v] = 1;
            self.queue.clear();
            self.queue.push(v as u32);
            propagate_binary_phases(&mut self.signs, &self.arcs, &self.offsets, &mut self.queue)?;
            for &atom in &self.queue {
                self.component[atom as usize] = components;
            }
        }
        for &[a, b] in &self.binary {
            let selected = usize::from(self.signs[a.unsigned_abs() as usize] == a.signum() as i8);
            self.counts[a.unsigned_abs() as usize][selected] += 1;
            self.counts[b.unsigned_abs() as usize][selected] += 1;
        }
        for v in 1..source.n() {
            let component = self.component[v] as usize;
            if component != 0 {
                if self.counts[v][1] != 1 {
                    self.choices[component] &= !1;
                }
                if self.counts[v][0] != 1 {
                    self.choices[component] &= !2;
                }
            }
        }
        for v in 1..source.n() {
            let component = self.component[v] as usize;
            if component == 0 {
                continue;
            }
            match self.choices[component] {
                1 => {}
                2 => self.signs[v] = -self.signs[v],
                _ => return Err(StructuredSatError::Encoding),
            }
        }
        Ok(())
    }
    pub fn certificate(&self, source: &Source) -> Result<Certificate, StructuredSatError> {
        let mut domains = Vec::with_capacity(source.clauses as usize);
        for id in 0..source.clauses as usize {
            let row = source.row(id);
            if row
                .iter()
                .all(|&v| self.signs[v.unsigned_abs() as usize] == v.signum() as i8)
            {
                domains.push(id as u32);
            }
        }
        domains.sort_unstable_by_key(|&id| source.row(id as usize)[0].unsigned_abs());
        let colors = domains
            .iter()
            .map(|&id| source.row(id as usize).len() as u32)
            .max()
            .ok_or(StructuredSatError::Encoding)?;
        let mut owner = vec![NONE; source.n()];
        for (vertex, &id) in domains.iter().enumerate() {
            for &lit in source.row(id as usize) {
                let slot = &mut owner[lit.unsigned_abs() as usize];
                if *slot != NONE {
                    return Err(StructuredSatError::Encoding);
                }
                *slot = vertex as u32;
            }
        }
        let mut atoms = Vec::with_capacity(source.variables as usize);
        for (v, &vertex) in owner.iter().enumerate().skip(1) {
            if vertex != NONE {
                atoms.push(Atom {
                    selected_literal: v as i32 * self.signs[v] as i32,
                    vertex,
                    color: 0,
                });
            }
        }
        Ok(Certificate {
            variables: source.variables,
            clauses: source.clauses,
            colors,
            domains,
            atoms,
            clique: Vec::new(),
        })
    }
}
