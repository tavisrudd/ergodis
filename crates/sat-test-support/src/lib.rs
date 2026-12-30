//! A plain reader of CNF fixtures, and signed renaming and source-clause transport for replays.
use ergodis_sat::outcome::ParseError;
use std::fmt::Write;

/// Visit each clause of a fixture as written, with its duplicate literals and tautologies, and
/// return the header's variables and clauses.
///
/// Test expectations read their fixtures with this reader, so they do not depend on the
/// scanner under test. It has no limits; `consume` runs before a later error is found.
pub fn scan_dimacs_clauses<E: From<ParseError>>(
    input: &[u8],
    mut consume: impl FnMut(&mut [i32]) -> Result<(), E>,
) -> Result<(u32, u32), E> {
    let malformed = || ParseError::Malformed { dimensions: None };
    let text = std::str::from_utf8(input).map_err(|_| malformed())?;
    let mut tokens = text
        .lines()
        .filter(|line| !line.starts_with('c'))
        .flat_map(str::split_ascii_whitespace);
    if (tokens.next(), tokens.next()) != (Some("p"), Some("cnf")) {
        return Err(malformed().into());
    }
    let mut count = || tokens.next().and_then(|token| token.parse::<u32>().ok());
    let (variables, clauses) = count().zip(count()).ok_or_else(malformed)?;
    let mut clause = Vec::new();
    let mut read = 0;
    for token in tokens {
        let literal: i32 = token.parse().map_err(|_| malformed())?;
        if literal.unsigned_abs() > variables {
            return Err(malformed().into());
        }
        if literal != 0 {
            clause.push(literal);
            continue;
        }
        consume(&mut clause)?;
        clause.clear();
        read += 1;
    }
    if !clause.is_empty() || read != clauses {
        return Err(malformed().into());
    }
    Ok((variables, clauses))
}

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
    pub fn encode_source(&self, source: &[u8]) -> Result<Vec<u8>, ParseError> {
        let mut clauses = Vec::new();
        let dimensions = scan_dimacs_clauses::<ParseError>(source, |raw| {
            clauses.push(raw.to_vec());
            Ok(())
        })?;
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
