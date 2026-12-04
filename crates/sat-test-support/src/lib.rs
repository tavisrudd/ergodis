//! Deterministic signed renaming and source-clause transport for CNF replays.
use std::fmt::Write;

pub struct Presentation {
    names: Vec<i32>,
    order: Vec<usize>,
    ordinals: Vec<u32>,
}
impl Presentation {
    /// Seed zero reverses every variable ID and flips even source variables.
    pub fn new(
        variables: usize,
        clauses: usize,
        seed: u64,
        mut random: impl FnMut() -> u64,
    ) -> Self {
        let mut names: Vec<_> = (1..=variables as i32).collect();
        for i in (1..names.len()).rev() {
            let j = random() as usize % (i + 1);
            names.swap(i, j);
        }
        if seed == 0 {
            names = (1..=variables as i32).rev().collect();
        }
        for (v, name) in names.iter_mut().enumerate() {
            let flipped = if seed == 0 {
                (v + 1) % 2 == 0
            } else {
                random() & 1 != 0
            };
            if flipped {
                *name = -*name;
            }
        }
        let mut order: Vec<_> = (0..clauses).collect();
        for i in (1..order.len()).rev() {
            let j = random() as usize % (i + 1);
            order.swap(i, j);
        }
        let mut ordinals = vec![0; clauses];
        for (new, &old) in order.iter().enumerate() {
            ordinals[old] = new as u32;
        }
        Self {
            names,
            order,
            ordinals,
        }
    }
    pub fn literal(&self, literal: i32) -> i32 {
        self.names[literal.unsigned_abs() as usize - 1] * literal.signum()
    }
    pub fn ordinal(&self, ordinal: u32) -> u32 {
        self.ordinals[ordinal as usize]
    }
    /// Rename raw fixture clauses without discarding duplicate occurrences or tautologies.
    pub fn encode_source(
        &self,
        source: &[u8],
    ) -> Result<Vec<u8>, ergodis_sat::outcome::ParseError> {
        let mut clauses = Vec::new();
        let dimensions = ergodis_sat::cnf::scan_dimacs_clauses::<ergodis_sat::outcome::ParseError>(
            source,
            |raw| {
                clauses.push(raw.to_vec());
                Ok(())
            },
        )?;
        assert_eq!(
            dimensions,
            (self.names.len() as u32, self.order.len() as u32)
        );
        Ok(self.encode(clauses.iter().map(Vec::as_slice)))
    }
    pub fn encode<'a>(&self, clauses: impl Iterator<Item = &'a [i32]>) -> Vec<u8> {
        let clauses: Vec<_> = clauses.collect();
        assert_eq!(clauses.len(), self.order.len());
        let mut encoded = format!("p cnf {} {}\n", self.names.len(), clauses.len());
        for &id in &self.order {
            for &literal in clauses[id].iter().rev() {
                write!(encoded, "{} ", self.literal(literal)).unwrap();
            }
            encoded.push_str("0\n");
        }
        encoded.into_bytes()
    }
}

#[cfg(test)]
mod tests;
