//! Certificates as pseudo-Boolean proofs in VeriPB's format, version 3.0.
//!
//! The proofs use only the steps of the kernel form, which the formally verified checker CakePB
//! reads together with the DIMACS file. A clause is the constraint that the sum of its literals is
//! at least 1, and has its place in the file, from 1, as its number. Each later constraint gets the
//! next free number, also the assumption inside a subproof.

use super::pigeonhole;
use super::xor::{ParityCertificate, ParityRow, ParityWitness};
use std::io::{self, Write};

/// The widest parity constraint of a certificate.
const MAX_WIDTH: usize = 8;

/// Write `certificate` as a proof about the formula that it was made for.
///
/// The text is written piece by piece, so its size takes no memory; `out` should be buffered.
///
/// # Panics
///
/// May panic for a certificate that [`verify_parity`](super::xor::verify_parity) refuses.
pub fn write_parity(certificate: &ParityCertificate, out: &mut impl Write) -> io::Result<()> {
    let mut proof = Proof::start(out, certificate.clauses)?;
    let conclusion = match &certificate.witness {
        ParityWitness::Sat { assignment } => {
            let value = |id: u32| assignment[id as usize / 64] >> (id % 64) & 1 == 1;
            writeln!(proof.out, "output NONE ;")?;
            write!(proof.out, "conclusion SAT :")?;
            for id in 0..certificate.variables {
                let sign = if value(id) { "" } else { "~" };
                write!(proof.out, " {sign}x{}", id + 1)?;
            }
            return proof.end();
        }
        ParityWitness::Unsat { rows, clause_ids } => proof.refute(rows, clause_ids)?,
    };
    proof.refuted(conclusion)
}

/// Write `certificate` as a proof about the formula that it was made for, like [`write_parity`].
///
/// # Panics
///
/// May panic for a certificate that [`pigeonhole::verify`] refuses.
pub fn write_clique(certificate: &pigeonhole::Certificate, out: &mut impl Write) -> io::Result<()> {
    let mut sizes = Vec::new();
    for &color in &certificate.colors {
        if color as usize == sizes.len() {
            sizes.push(0);
        }
        sizes[color as usize] += 1;
    }
    let mut proof = Proof::start(out, certificate.clauses)?;
    let mut exclusions = certificate.exclusions.iter().map(|id| u64::from(id + 1));
    let mut terms: Vec<_> = certificate
        .chosen
        .iter()
        .map(|id| u64::from(id + 1))
        .collect();
    // "At most one of the first `n` literals of the colour" gives the same for `n + 1`.
    for size in sizes.into_iter().filter(|&size| size > 1) {
        write!(proof.out, "pol")?;
        for n in 1..size {
            if n > 2 {
                write!(proof.out, " {} *", n - 1)?;
            }
            proof.add(exclusions.by_ref().take(n), n == 1)?;
            if n > 1 {
                write!(proof.out, " {n} d")?;
            }
        }
        writeln!(proof.out, " ;")?;
        terms.push(proof.next());
    }
    // Each chosen clause has a true literal, but there are fewer colours than clauses.
    write!(proof.out, "pol")?;
    proof.add(terms.into_iter(), true)?;
    writeln!(proof.out, " ;")?;
    let conclusion = proof.next();
    proof.refuted(conclusion)
}

struct Proof<'a, W: Write> {
    out: &'a mut W,
    /// The number of the latest constraint.
    last: u64,
    /// How many helper bits `y1`, `y2` and so on are defined.
    helpers: u32,
}

impl<'a, W: Write> Proof<'a, W> {
    fn start(out: &'a mut W, clauses: u32) -> io::Result<Self> {
        writeln!(out, "pseudo-Boolean proof version 3.0\nf {clauses} ;")?;
        Ok(Self {
            out,
            last: clauses.into(),
            helpers: 0,
        })
    }

    /// End with the contradiction that has this number.
    fn refuted(self, number: u64) -> io::Result<()> {
        write!(self.out, "output NONE ;\nconclusion UNSAT : {number}")?;
        self.end()
    }

    fn end(self) -> io::Result<()> {
        writeln!(self.out, " ;\nend pseudo-Boolean proof ;")
    }

    /// Count a new constraint.
    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// Add constraints to the sum of a `pol` line, or start it with the first of them.
    fn add(&mut self, constraints: impl Iterator<Item = u64>, start: bool) -> io::Result<()> {
        for (i, constraint) in constraints.enumerate() {
            let add = if start && i == 0 { "" } else { " +" };
            write!(self.out, " {constraint}{add}")?;
        }
        Ok(())
    }

    /// Derive a contradiction from parity constraints that add up to 0 = 1.
    ///
    /// Each constraint becomes an equality: the sum of its variables is its parity plus twice its
    /// helper bits. In the sum of all equalities every variable has an even factor and the constant
    /// is odd. Half of it, rounded, is a lower and an upper bound that exclude each other.
    fn refute(&mut self, rows: &[ParityRow], clause_ids: &[u32]) -> io::Result<u64> {
        let mut bounds = [Vec::new(), Vec::new()];
        for row in rows {
            let clauses = &clause_ids[row.clause_start as usize..];
            if row.width == 0 {
                // An empty clause is a contradiction by itself.
                return Ok(u64::from(clauses[0]) + 1);
            }
            let halves = self.equality(row, clauses)?;
            bounds
                .iter_mut()
                .zip(halves)
                .for_each(|(bound, half)| bound.push(half));
        }
        write!(self.out, "pol")?;
        for bound in &bounds {
            self.add(bound.iter().copied(), true)?;
            write!(self.out, " 2 d")?;
        }
        writeln!(self.out, " + ;")?;
        Ok(self.next())
    }

    /// Derive the two halves of a constraint's equality from its clauses, in the order of the
    /// certificate: ascending by the assignment that each forbids, whose lowest bit is the first
    /// variable.
    fn equality(&mut self, row: &ParityRow, clauses: &[u32]) -> io::Result<[u64; 2]> {
        let (width, odd) = (usize::from(row.width), usize::from(row.rhs));
        let support = &row.support[..width];
        // Helper bit `step`, from 1, is true exactly when `odd + 2 * step` variables are.
        let count = (width - odd) / 2;
        let first = self.helpers + 1;
        self.helpers += count as u32;
        let helpers = first..=self.helpers;
        // For each bit, what makes it false below its number of true variables, and true from there.
        let mut definitions = [[0; 2]; MAX_WIDTH / 2];
        for (helper, definition) in helpers.clone().zip(&mut definitions) {
            let least = odd + 2 * (helper - first + 1) as usize;
            for (value, sign, bound) in [(0, "~", least), (1, "", width - least + 1)] {
                write!(self.out, "red")?;
                self.sum(support, value == 0)?;
                writeln!(
                    self.out,
                    " {bound} {sign}y{helper} >= {bound} : y{helper} -> {value} : subproof\nqed red ;"
                )?;
                // The subproof's assumption takes a number too.
                self.last += 1;
                definition[value] = self.next();
            }
        }
        let mut halves = [0; 2];
        for (half, sign, bound) in [(0, "~", odd + 2 * count), (1, "", width - odd)] {
            write!(self.out, "pbc")?;
            self.sum(support, half == 0)?;
            for helper in helpers.clone() {
                write!(self.out, " 2 {sign}y{helper}")?;
            }
            writeln!(self.out, " >= {bound} : subproof")?;
            let assumption = self.next();
            // Refute every assignment of the first variables, from all but one down to none. The
            // constraint for `depth` variables with these `values` is at `1 << depth | values`.
            let mut refuted = [0; 1 << MAX_WIDTH];
            for depth in (0..width).rev() {
                for values in 0..1_usize << depth {
                    write!(self.out, "rup")?;
                    for (i, variable) in support[..depth].iter().enumerate() {
                        let sign = if values >> i & 1 == 1 { "~" } else { "" };
                        write!(self.out, " 1 {sign}x{variable}")?;
                    }
                    let own = if depth == 0 { "" } else { " ~" };
                    write!(self.out, " >= 1 :{own}")?;
                    if depth == width - 1 {
                        // One clause gives the last variable, and then each helper bit follows.
                        let ones = values.count_ones() as usize;
                        let last = (ones + odd) % 2;
                        let forbidden = values | (1 - last) << depth;
                        // Of two assignments that differ in the lowest bit, one is forbidden.
                        write!(self.out, " {}", u64::from(clauses[forbidden / 2]) + 1)?;
                        for (step, definition) in (1..=count).zip(&definitions) {
                            let value = usize::from(ones + last >= odd + 2 * step);
                            write!(self.out, " {}", definition[value])?;
                        }
                        writeln!(self.out, " {assumption} ;")?;
                    } else {
                        let next = 2 << depth | values;
                        let (zero, one) = (refuted[next], refuted[next | 1 << depth]);
                        writeln!(self.out, " {zero} {one} ;")?;
                    }
                    refuted[1 << depth | values] = self.next();
                }
            }
            writeln!(self.out, "qed pbc : {} ;", self.last)?;
            halves[half] = self.next();
        }
        Ok(halves)
    }

    /// Write the sum of the variables, or of their negations.
    fn sum(&mut self, support: &[u32], positive: bool) -> io::Result<()> {
        let sign = if positive { "" } else { "~" };
        support
            .iter()
            .try_for_each(|variable| write!(self.out, " 1 {sign}x{variable}"))
    }
}

#[cfg(test)]
mod tests;
