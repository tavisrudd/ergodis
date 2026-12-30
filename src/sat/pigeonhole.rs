//! Refutations of formulas in which more clauses than colours compete, such as pigeonhole and
//! clique formulas, whatever the numbers, signs and order of their variables and clauses.
//!
//! Two literals *exclude* each other when the formula has the clause that forbids both.
//!
//! **The rule.** Choose `q` clauses of the formula, and give each of their literals one of `k`
//! colours. If every two of these literals that have the same colour exclude each other, and `q > k`,
//! then the formula is unsatisfiable.
//!
//! *Proof.* Suppose that an assignment satisfies the formula. In each colour at most one literal is
//! true, because of two true ones the clause that forbids both would be false. So at most `k` of the
//! chosen literals are true. But each of the `q` chosen clauses needs a true literal of its own.
//!
//! "Two literals" are two places in the chosen clauses. A literal that has one colour in two places
//! would need a clause of two literals that forbids it twice, which does not exist: such a clause is
//! stored with one literal. A literal and its negation would need a tautology, which is not stored.
//! [`verify`] therefore refuses both cases without a test of their own.

use super::coloring::Limits;
use super::{within, StructuredSatError};
use ergodis_sat::budget::Budget;
use ergodis_sat::cnf::{literal_index, ClauseView, Cnf, MAX_CLAUSE_WIDTH};
use ergodis_sat::outcome::{Dimensions, Refusal, Resource};
use ergodis_sat::plan::append_fixed;
use std::cmp::Reverse;

/// The most clauses that are compared with each other. A start that more clauses fit is given up.
const MAX_FITTING: usize = 1 << 13;
/// The widest clause, in words of one bit for each literal.
const MAX_COLOR_WORDS: usize = MAX_CLAUSE_WIDTH.div_ceil(64);
/// Reading an entry and its mark counts as one unit of work, and one more for each of these pieces
/// of the tables of marks, up to `MAX_TOUCH`. It is a rough measure of how often the mark is not in
/// the processor's caches.
const CACHED_BYTES: usize = 1 << 18;
const MAX_TOUCH: usize = 16;
const NONE: u32 = u32::MAX;

/// More clauses than colours, and why no two literals of one colour are true together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Certificate {
    /// The number of clauses in the formula.
    pub clauses: u32,
    /// The ordinals of the chosen clauses, ascending.
    pub chosen: Box<[u32]>,
    /// The colour of each literal of the chosen clauses in turn, numbered from 0 as they appear.
    pub colors: Box<[u32]>,
    /// For each colour in turn, and each of its literals after the first, the ordinals of the
    /// clauses that forbid it together with each earlier literal of the colour.
    pub exclusions: Box<[u32]>,
}

/// Check a certificate against the formula by the rule of this module.
///
/// It shares only the parsed formula with [`certify`]. Its work is bounded by the size of the
/// certificate, because each step reads another entry of it.
pub fn verify(input: &Cnf<'_>, certificate: &Certificate) -> Result<(), StructuredSatError> {
    (input.dimensions().clauses == certificate.clauses)
        .then(|| follows(input.view(), certificate))
        .flatten()
        .ok_or(StructuredSatError::Certificate)
}

/// `Some` when the rule applies.
fn follows(clauses: ClauseView<'_>, certificate: &Certificate) -> Option<()> {
    let chosen = &certificate.chosen;
    if !chosen.is_sorted_by(|a, b| a < b) {
        return None;
    }
    let mut colors = certificate.colors.iter();
    let mut members: Vec<Vec<i32>> = Vec::new();
    for &ordinal in chosen {
        // There is no such clause for a tautology, which must not pass for an empty clause.
        let literals = clauses.normalized(ordinal as usize)?;
        if literals.is_empty() {
            return None;
        }
        for &literal in literals {
            let color = *colors.next()? as usize;
            if color == members.len() {
                members.push(Vec::new());
            }
            members.get_mut(color)?.push(literal);
        }
    }
    let pairs = members.iter().map(|literals| literals.len() as u64);
    let pairs: u64 = pairs.map(|count| count * (count - 1) / 2).sum();
    if colors.next().is_some()
        || chosen.len() <= members.len()
        || pairs != certificate.exclusions.len() as u64
    {
        return None;
    }
    #[cfg(test)]
    let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
    let mut exclusions = certificate.exclusions.iter();
    for literals in &members {
        for (i, &later) in literals.iter().enumerate() {
            for &earlier in &literals[..i] {
                let ordinal = *exclusions.next()? as usize;
                let forbidden = clauses.normalized(ordinal)?;
                if forbidden != [-earlier, -later] && forbidden != [-later, -earlier] {
                    return None;
                }
            }
        }
    }
    Some(())
}

/// Look for more clauses than colours. `None` says nothing about the formula, not even that it has
/// no such clauses.
///
/// Only a clause whose every literal excludes some literal can be chosen. One of them is the start,
/// and each of its literals has its own colour. A literal that excludes one of the start takes its
/// colour, that of the first when it excludes several. Another clause fits when its literals have
/// one colour each, all different. Two fitting clauses are neighbours when their literals of equal colour exclude
/// each other. As many mutual neighbours as the start has literals, found greedily, complete a
/// certificate. Otherwise the next clause is the start, from the widest to the shortest.
///
/// So further exclusions can hide a certificate, when a literal takes another colour than the one
/// that it needs.
///
/// Too much work is refused as [`Resource::Work`]. The same refusal follows when nothing is found
/// and more than 8,192 clauses fitted a start, which is then given up; a higher limit does not help.
pub fn certify(input: &Cnf<'_>, limits: Limits) -> Result<Option<Certificate>, StructuredSatError> {
    let bytes = input.source().bytes().len() as u128;
    within(Resource::InputBytes, bytes, limits.source_bytes as u64)?;
    // Every fitting clause has an exclusion.
    if input.stats().normalized_widths[2] == 0 {
        return Ok(None);
    }
    let mut search = Search::new(input, limits)?;
    Ok(search.run()?.map(|start| search.certificate(start)))
}

/// Rows of different lengths, one after the other.
struct Table<T> {
    starts: Vec<u32>,
    entries: Vec<T>,
}

impl<T: Copy + Default> Table<T> {
    /// `items` gives the row and the value of each entry, and the same ones when called again.
    fn new<I: Iterator<Item = (usize, T)>>(rows: usize, items: impl Fn() -> I) -> Self {
        let mut starts = vec![0_u32; rows + 2];
        items().for_each(|(row, _)| starts[row + 2] += 1);
        for row in 2..starts.len() {
            starts[row] += starts[row - 1];
        }
        let mut entries = vec![T::default(); starts[rows + 1] as usize];
        for (row, value) in items() {
            let next = &mut starts[row + 1];
            entries[*next as usize] = value;
            *next += 1;
        }
        Self { starts, entries }
    }

    #[inline(always)]
    fn row(&self, row: usize) -> &[T] {
        &self.entries[self.starts[row] as usize..self.starts[row + 1] as usize]
    }
}

/// A literal that another one excludes, by its index, and the clause that forbids both.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Exclusion {
    literal: u32,
    clause: u32,
}
const _: () = assert!(size_of::<Exclusion>() == 8 && align_of::<Exclusion>() == 4);

impl Table<Exclusion> {
    /// The literals that each literal excludes, each once.
    fn exclusions(clauses: ClauseView<'_>, literals: usize) -> Self {
        let mut table = Self::new(literals, || {
            (0..).zip(clauses.clauses()).flat_map(|(ordinal, clause)| {
                let entry = |a: i32, b: i32| {
                    let literal = literal_index(-b) as u32;
                    let clause = ordinal;
                    (literal_index(-a), Exclusion { literal, clause })
                };
                let pair = clause.and_then(|clause| <&[i32; 2]>::try_from(clause).ok());
                let entries = pair.map(|&[a, b]| [entry(a, b), entry(b, a)]);
                entries.into_iter().flatten()
            })
        });
        // A repeated clause gives a second entry, which would be counted as another literal.
        let mut last_row = vec![NONE; literals];
        let (mut start, mut kept) = (0, 0);
        for row in 0..literals {
            let end = table.starts[row + 1] as usize;
            table.starts[row] = kept as u32;
            for i in start..end {
                let entry = table.entries[i];
                let last = &mut last_row[entry.literal as usize];
                if *last != row as u32 {
                    *last = row as u32;
                    table.entries[kept] = entry;
                    kept += 1;
                }
            }
            start = end;
        }
        table.starts[literals] = kept as u32;
        table
    }
}

/// A value that holds only for the start with this stamp, so that nothing is cleared between starts.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Mark {
    stamp: u32,
    value: u32,
}
const _: () = assert!(size_of::<Mark>() == 8 && align_of::<Mark>() == 4);

/// A clause that can be chosen, because each of its literals excludes another one.
#[repr(C)]
#[derive(Clone, Copy)]
struct Rival {
    /// How many of its literals have no colour yet; with the next stamp, its place in `fitting`.
    open: Mark,
    ordinal: u32,
    width: u32,
}
const _: () = assert!(size_of::<Rival>() == 16 && align_of::<Rival>() == 4);

struct Search<'a> {
    clauses: ClauseView<'a>,
    exclusions: Table<Exclusion>,
    /// The widest first.
    rivals: Vec<Rival>,
    /// For each literal, its places in `rivals`.
    occurrences: Table<u32>,
    budget: Budget,
    /// The work of reading one entry and its mark.
    touch: u64,
    /// For each literal, the colour that it takes from the start.
    color: Vec<Mark>,
    /// The literals with a mark of this start.
    colored: Vec<u32>,
    /// The rivals that fit the start.
    fitting: Vec<u32>,
    /// For each fitting clause, the set of its colours.
    palettes: Vec<u64>,
    /// For each fitting clause, the set of its neighbours.
    neighbors: Vec<u64>,
    /// How many literals of each fitting clause exclude one of equal colour in the current one.
    excluded: Vec<u32>,
    /// The fitting clauses below their number of missing neighbours, so the best come first.
    order: Vec<u64>,
    /// The common neighbours of the clauses in `core`.
    common: Vec<u64>,
    core: Vec<u32>,
    /// Whether a start was given up because too many clauses fit it.
    crowded: bool,
}

impl<'a> Search<'a> {
    /// Admit and allocate everything that the search needs.
    fn new(input: &'a Cnf<'_>, limits: Limits) -> Result<Self, StructuredSatError> {
        let Dimensions { variables, clauses } = input.dimensions();
        let room = MAX_FITTING.min(clauses as usize);
        let stats = input.stats();
        // The certificate is not counted. It has at most two numbers for each clause of two literals
        // and one for each literal, and building it takes about as much again.
        let bytes = u128::from(variables) * 2 * (3 * 4 + 8 + 4)
            + u128::from(stats.normalized_widths[2]) * 2 * 8
            + u128::from(stats.normalized_literals) * 4
            + u128::from(clauses) * size_of::<Rival>() as u128
            + (room * (room.div_ceil(64) * 8 + MAX_COLOR_WORDS * 8 + 3 * 8)) as u128;
        within(
            Resource::WorkspaceBytes,
            bytes,
            limits.workspace_bytes as u64,
        )?;
        let (view, literals) = (input.view(), 2 * variables as usize);
        let exclusions = Table::exclusions(view, literals);
        let excludes = |&literal: &i32| !exclusions.row(literal_index(literal)).is_empty();
        let mut rivals = Vec::with_capacity(clauses as usize);
        for (ordinal, clause) in (0..).zip(view.clauses()) {
            let clause = clause.filter(|clause| !clause.is_empty() && clause.iter().all(excludes));
            rivals.extend(clause.map(|clause| Rival {
                open: Mark::default(),
                ordinal,
                width: clause.len() as u32,
            }));
        }
        rivals.sort_unstable_by_key(|rival: &Rival| (Reverse(rival.width), rival.ordinal));
        let occurrences = Table::new(literals, || {
            (0..).zip(&rivals).flat_map(|(place, rival)| {
                let clause = view.clause(rival.ordinal as usize).iter();
                clause.map(move |&literal| (literal_index(literal), place))
            })
        });
        let room = room.min(rivals.len());
        let marks = literals * size_of::<Mark>() + rivals.len() * size_of::<Rival>();
        let widest = rivals.first().map_or(0, |rival| rival.width as usize);
        Ok(Self {
            clauses: view,
            exclusions,
            occurrences,
            budget: Budget::new(limits.work),
            touch: (1 + marks / CACHED_BYTES).min(MAX_TOUCH) as u64,
            color: vec![Mark::default(); literals],
            colored: Vec::with_capacity(literals),
            fitting: Vec::with_capacity(room),
            palettes: vec![0; room * widest.div_ceil(64)],
            neighbors: vec![0; room * room.div_ceil(64)],
            excluded: vec![0; room],
            order: Vec::with_capacity(room),
            common: vec![0; room.div_ceil(64)],
            core: Vec::with_capacity(widest),
            rivals,
            crowded: false,
        })
    }

    #[inline(always)]
    fn rival(&self, rival: u32) -> &'a [i32] {
        self.clauses
            .clause(self.rivals[rival as usize].ordinal as usize)
    }

    /// The start for which `core` holds as many mutual neighbours as it has literals.
    fn run(&mut self) -> Result<Option<u32>, Refusal> {
        #[cfg(test)]
        let _allocation_guard = ergodis_test_alloc::HotLoopAllocationGuard::enter();
        for start in 0..self.rivals.len() as u32 {
            let width = self.rival(start).len();
            self.budget.charge(1)?;
            if self.rivals.len() <= width {
                continue;
            }
            self.color_literals(start)?;
            self.fit_clauses(start, width.div_ceil(64))?;
            if self.fitting.len() < width {
                continue;
            }
            self.compare(start, width.div_ceil(64))?;
            if self.choose(width)? {
                return Ok(Some(start));
            }
        }
        if self.crowded {
            let limit = self.budget.limit();
            return Err(Refusal::capacity(Resource::Work, limit));
        }
        Ok(None)
    }

    const fn stamp(start: u32) -> u32 {
        2 * start + 1
    }

    fn color_literals(&mut self, start: u32) -> Result<(), Refusal> {
        let stamp = Self::stamp(start);
        self.colored.clear();
        for (value, &literal) in (0..).zip(self.rival(start)) {
            let row = self.exclusions.row(literal_index(literal));
            self.budget.charge(self.touch * row.len() as u64)?;
            for &entry in row {
                let other = entry.literal;
                let mark = &mut self.color[other as usize];
                if mark.stamp != stamp {
                    *mark = Mark { stamp, value };
                    append_fixed(&mut self.colored, &[other])?;
                }
            }
        }
        Ok(())
    }

    /// Collect the clauses whose literals have one colour each, all different, or none if they
    /// are too many.
    fn fit_clauses(&mut self, start: u32, words: usize) -> Result<(), Refusal> {
        let stamp = Self::stamp(start);
        self.fitting.clear();
        for i in 0..self.colored.len() {
            let literal = self.colored[i] as usize;
            let row = self.occurrences.row(literal);
            self.budget.charge(self.touch * (1 + row.len() as u64))?;
            for &rival in row {
                let Rival {
                    open,
                    ordinal,
                    width,
                } = &mut self.rivals[rival as usize];
                if open.stamp != stamp {
                    let value = *width;
                    *open = Mark { stamp, value };
                }
                open.value -= 1;
                if open.value != 0 || rival == start {
                    continue;
                }
                let place = self.fitting.len();
                if place == self.excluded.len() {
                    self.crowded = true;
                    self.fitting.clear();
                    return Ok(());
                }
                let clause = self.clauses.clause(*ordinal as usize);
                self.budget.charge(clause.len() as u64)?;
                let palette = &mut self.palettes[place * words..][..words];
                palette.fill(0);
                let fits = clause.iter().all(|&literal| {
                    let color = self.color[literal_index(literal)].value;
                    let (word, bit) = (&mut palette[color as usize / 64], 1 << (color % 64));
                    let new = *word & bit == 0;
                    *word |= bit;
                    new
                });
                if fits {
                    let value = place as u32;
                    append_fixed(&mut self.fitting, &[rival])?;
                    *open = Mark {
                        stamp: stamp + 1,
                        value,
                    };
                }
            }
        }
        Ok(())
    }

    /// Find the neighbours of each fitting clause, and order the clauses by their number.
    fn compare(&mut self, start: u32, words: usize) -> Result<(), Refusal> {
        let stamp = Self::stamp(start);
        let count = self.fitting.len();
        let row_words = count.div_ceil(64);
        self.order.clear();
        for place in 0..count {
            self.budget.charge((count * (1 + words)) as u64)?;
            self.excluded[..count].fill(0);
            for &literal in self.rival(self.fitting[place]) {
                let literal = literal_index(literal);
                let color = self.color[literal];
                let row = self.exclusions.row(literal);
                self.budget.charge(self.touch * row.len() as u64)?;
                for &entry in row {
                    let other = entry.literal as usize;
                    if self.color[other] != color {
                        continue;
                    }
                    let row = self.occurrences.row(other);
                    self.budget.charge(self.touch * row.len() as u64)?;
                    for &rival in row {
                        let open = self.rivals[rival as usize].open;
                        if open.stamp == stamp + 1 {
                            self.excluded[open.value as usize] += 1;
                        }
                    }
                }
            }
            let own = &self.palettes[place * words..][..words];
            let neighbors = &mut self.neighbors[place * row_words..][..row_words];
            let mut missing = count as u64;
            let palettes = self.palettes[..count * words].chunks_exact(words);
            let mut others = palettes.zip(&self.excluded);
            for word in neighbors {
                *word = 0;
                for (bit, (palette, &excluded)) in others.by_ref().take(64).enumerate() {
                    let shared = own.iter().zip(palette).map(|(a, b)| (a & b).count_ones());
                    let neighbor = shared.sum::<u32>() == excluded;
                    *word |= u64::from(neighbor) << bit;
                    missing -= u64::from(neighbor);
                }
            }
            append_fixed(&mut self.order, &[missing << 32 | place as u64])?;
        }
        self.order.sort_unstable();
        Ok(())
    }

    /// Grow `core` greedily from each fitting clause to `width` mutual neighbours.
    fn choose(&mut self, width: usize) -> Result<bool, Refusal> {
        let count = self.fitting.len();
        let words = count.div_ceil(64);
        for &first in &self.order {
            // No later clause has more neighbours.
            if count - ((first >> 32) as usize) < width - 1 {
                return Ok(false);
            }
            self.budget.charge(count as u64)?;
            self.core.clear();
            self.common[..words].fill(!0);
            for &next in std::iter::once(&first).chain(&self.order) {
                let place = next as u32 as usize;
                if self.common[place / 64] >> (place % 64) & 1 == 0 {
                    continue;
                }
                self.budget.charge(words as u64)?;
                append_fixed(&mut self.core, &[self.fitting[place]])?;
                if self.core.len() == width {
                    return Ok(true);
                }
                let neighbors = &self.neighbors[place * words..][..words];
                for (word, neighbors) in self.common.iter_mut().zip(neighbors) {
                    *word &= neighbors;
                }
            }
        }
        Ok(false)
    }

    /// The certificate of `start` with the clauses in `core`.
    fn certificate(&self, start: u32) -> Certificate {
        let mut chosen: Vec<_> = self.core.iter().copied().chain([start]).collect();
        chosen.sort_unstable_by_key(|&rival| self.rivals[rival as usize].ordinal);
        // The certificate numbers the colours as they appear.
        let mut names = vec![NONE; self.rival(start).len()];
        let mut members: Vec<Vec<usize>> = Vec::new();
        let mut colors = Vec::new();
        for &rival in &chosen {
            for (i, &literal) in self.rival(rival).iter().enumerate() {
                let literal = literal_index(literal);
                let own = rival == start;
                let color = if own {
                    i
                } else {
                    self.color[literal].value as usize
                };
                if names[color] == NONE {
                    names[color] = members.len() as u32;
                    members.push(Vec::new());
                }
                colors.push(names[color]);
                members[names[color] as usize].push(literal);
            }
        }
        let mut exclusions = Vec::new();
        // The clause that forbids each literal together with the current one; other entries are old.
        let mut forbidden = vec![NONE; self.color.len()];
        for literals in &members {
            for (i, &later) in literals.iter().enumerate() {
                for entry in self.exclusions.row(later) {
                    forbidden[entry.literal as usize] = entry.clause;
                }
                exclusions.extend(literals[..i].iter().map(|&earlier| forbidden[earlier]));
            }
        }
        let ordinals = chosen
            .iter()
            .map(|&rival| self.rivals[rival as usize].ordinal);
        Certificate {
            clauses: self.clauses.clauses().len() as u32,
            chosen: ordinals.collect(),
            colors: colors.into(),
            exclusions: exclusions.into(),
        }
    }
}

#[cfg(test)]
mod tests;
