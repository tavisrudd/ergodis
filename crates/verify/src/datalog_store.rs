//! Direct-addressed relation stores and join indexes for the Datalog
//! certificate checkers.
//!
//! The checkers of `derivation.rs` and `ranked.rs` rebuild, independently of
//! the producer, the representations the demand-driven evaluator uses: a
//! membership array over each relation's tuple universe, contiguous row
//! storage, a rank column indexed by row, and CSR join indexes built by
//! counting sort. Nothing here reads a producer index, work order or witness
//! column; the only inputs are the admitted source and the certificate.
//!
//! Direct addressing costs four bytes per universe entry, so a relation whose
//! `domain^arity` — or a join index whose `domain^popcount(mask)` — exceeds
//! [`DIRECT_LIMIT`] falls back to a sorted key array searched by
//! `partition_point`, never to a hash map. Both representations answer the
//! same queries with the same results; only their memory and constant factor
//! differ.
//!
//! Absent is zero and a stored row is `row + 1`, rather than a `u32::MAX`
//! sentinel, so the membership array is allocated through `alloc_zeroed` and
//! its pages are committed by the operating system only where tuples land.
//! Filling 256 MiB with a sentinel would cost that write traffic and that
//! resident memory even for a relation holding a handful of tuples.
//!
//! A direct relation carries a presence bitmap beside that array, one bit per
//! universe entry. Every membership question that does not need the row — the
//! whole closed-world pass — reads the bitmap, whose working set is a
//! thirty-second of the row array's: 2 MiB rather than 64 MiB for a binary
//! relation over a 4096-element domain. Only a probe that must return the row
//! reads the row array.

use ergodis_contract::datalog::{Admitted, AtomRef, Slot, MAX_ARITY};

/// Largest direct-addressed array a checker allocates, in `u32` entries.
/// At 2^26 entries a membership array or a CSR offset array is 256 MiB for
/// one relation; above it the sorted fallback costs twelve bytes per stored
/// tuple instead of four bytes per universe entry.
pub const DIRECT_LIMIT: u64 = 1 << 26;

#[cfg(test)]
std::thread_local! {
    pub(crate) static SHIFTED_KEYS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Keep a caller's representation preference within the checker's own array
/// ceiling. This is a memory-safety budget, not a tunable policy preference.
pub(crate) const fn clamp_direct_limit(requested: u64) -> u64 {
    if requested < DIRECT_LIMIT {
        requested
    } else {
        DIRECT_LIMIT
    }
}

/// Whole-check ceiling for direct membership cells, bitmaps and join offsets.
/// Tuple rows and sorted indexes remain proportional to the declared tuples.
const DIRECT_BYTES: u64 = 512 << 20;

/// Choose the largest direct-addressing threshold `<= requested` whose worst-case
/// direct membership and non-empty proper-mask join-offset footprint fits in
/// `budget`. Stepping down through the candidate thresholds (rather than
/// collapsing straight to zero) keeps small 1-column join indexes direct even
/// when wider 2-column or 3-column relations exceed the budget.
pub(crate) fn checker_direct_limit(admitted: &Admitted, requested: u64) -> u64 {
    direct_limit_with_budget(admitted, requested, DIRECT_BYTES)
}

fn direct_cost_at_limit(admitted: &Admitted, limit: u64) -> Option<u64> {
    let mut total = 0u64;
    for relation in admitted.relations() {
        if relation.universe <= limit {
            let bytes = relation
                .universe
                .checked_mul(4)?
                .checked_add(relation.universe.div_ceil(64).checked_mul(8)?)?;
            total = total.checked_add(bytes)?;
        }
        let full_mask = (1u8 << relation.arity) - 1;
        // `mask == 0` scans `0..count` directly without materializing an index.
        for mask in 1..full_mask {
            let space = u64::from(admitted.domain())
                .checked_pow(mask.count_ones())
                .unwrap_or(u64::MAX);
            if space <= limit {
                let bytes = space.checked_add(1)?.checked_mul(4)?;
                total = total.checked_add(bytes)?;
            }
        }
    }
    Some(total)
}

fn direct_limit_with_budget(admitted: &Admitted, requested: u64, budget: u64) -> u64 {
    let limit = clamp_direct_limit(requested);
    if direct_cost_at_limit(admitted, limit).is_some_and(|cost| cost <= budget) {
        return limit;
    }
    // Candidate thresholds are the distinct `domain^k <= limit` (for k = 1..=MAX_ARITY).
    let mut best = 0u64;
    let domain = u64::from(admitted.domain());
    let mut power = 1u64;
    for _ in 0..MAX_ARITY {
        let Some(next) = power.checked_mul(domain) else {
            break;
        };
        power = next;
        if power <= limit
            && direct_cost_at_limit(admitted, power).is_some_and(|cost| cost <= budget)
        {
            best = best.max(power);
        }
    }
    best
}

/// Number of column masks per relation; a mask has one bit per column.
const MASKS: usize = 1 << MAX_ARITY;

/// Packed tuple key to row of one relation.
#[derive(Debug)]
enum Keys {
    /// One `cells` entry per universe key, holding `row + 1`, or zero when
    /// absent, and one `present` bit per universe key beside it.
    Direct { cells: Vec<u32>, present: Vec<u64> },
    /// The declared candidate keys in ascending order with a parallel slot
    /// array holding `row + 1`, or zero when absent. There is no separate
    /// bitmap: the binary search that finds the slot has already touched the
    /// only line a bitmap would save.
    Sorted { keys: Vec<u64>, slots: Vec<u32> },
}

impl Keys {
    fn new(universe: u64, candidates: &mut Vec<u64>, direct_limit: u64) -> Self {
        if universe <= direct_limit {
            return Keys::Direct {
                cells: vec![0u32; universe as usize],
                present: vec![0u64; universe.div_ceil(64) as usize],
            };
        }
        let mut keys = std::mem::take(candidates);
        keys.sort_unstable();
        keys.dedup();
        let slots = vec![0u32; keys.len()];
        Keys::Sorted { keys, slots }
    }

    /// Whether the key is bound, reading the presence bitmap alone where there
    /// is one.
    fn contains(&self, key: u64) -> bool {
        match self {
            Keys::Direct { present, .. } => present
                .get((key >> 6) as usize)
                .is_some_and(|word| word >> (key & 63) & 1 != 0),
            Keys::Sorted { .. } => self.get(key).is_some(),
        }
    }

    fn get(&self, key: u64) -> Option<u32> {
        let cell = match self {
            Keys::Direct { cells, .. } => cells.get(key as usize).copied(),
            Keys::Sorted { keys, slots } => {
                let position = keys.partition_point(|&k| k < key);
                match keys.get(position) {
                    Some(&found) if found == key => slots.get(position).copied(),
                    _ => None,
                }
            }
        };
        match cell {
            Some(0) | None => None,
            Some(row) => Some(row - 1),
        }
    }

    /// Bind `key` to `row`, returning false when the key is already bound.
    /// A key outside a direct array's universe cannot occur — every tuple
    /// value is below the domain — and reports "already bound", so a caller
    /// that reaches it rejects rather than writes out of range.
    fn insert(&mut self, key: u64, row: u32) -> bool {
        match self {
            Keys::Direct { cells, present } => {
                let bit = 1u64 << (key & 63);
                let Some(word) = present.get_mut((key >> 6) as usize) else {
                    return false;
                };
                if *word & bit != 0 {
                    return false;
                }
                let Some(cell) = cells.get_mut(key as usize) else {
                    return false;
                };
                *cell = row + 1;
                *word |= bit;
                true
            }
            Keys::Sorted { keys, slots } => {
                let position = keys.partition_point(|&k| k < key);
                if keys.get(position) != Some(&key) {
                    #[cfg(test)]
                    SHIFTED_KEYS.with(|count| count.set(count.get() + keys.len() - position));
                    // Undeclared key: the checkers declare every key they can
                    // insert, so this splice is unreachable from them. It
                    // keeps the store total, and is exercised directly.
                    keys.insert(position, key);
                    slots.insert(position, 0);
                }
                let cell = &mut slots[position];
                if *cell != 0 {
                    return false;
                }
                *cell = row + 1;
                true
            }
        }
    }
}

/// The relations a certificate establishes: contiguous rows per relation, a
/// membership array mapping a packed tuple key to its row, and the arities
/// needed to slice a row.
#[derive(Debug)]
pub(crate) struct RelationStore {
    domain: u32,
    arity: Vec<u8>,
    rows: Vec<Vec<u32>>,
    keys: Vec<Keys>,
}

impl RelationStore {
    /// An empty store for the admitted relations. `candidates[r]` is the set
    /// of keys relation `r` can ever hold; it is consumed only when the
    /// relation falls back to the sorted representation.
    pub(crate) fn new(admitted: &Admitted, candidates: &mut [Vec<u64>], direct_limit: u64) -> Self {
        let keys = admitted
            .relations()
            .iter()
            .zip(candidates.iter_mut())
            .map(|(relation, candidates)| Keys::new(relation.universe, candidates, direct_limit))
            .collect();
        Self {
            domain: admitted.domain(),
            arity: admitted.relations().iter().map(|r| r.arity).collect(),
            rows: vec![Vec::new(); admitted.relations().len()],
            keys,
        }
    }

    pub(crate) fn domain(&self) -> u32 {
        self.domain
    }

    pub(crate) fn arity(&self, relation: u32) -> usize {
        usize::from(self.arity[relation as usize])
    }

    /// Every column of the relation.
    pub(crate) fn full_mask(&self, relation: u32) -> u8 {
        (1u8 << self.arity(relation)) - 1
    }

    /// Rows currently stored for the relation.
    pub(crate) fn count(&self, relation: u32) -> u32 {
        (self.rows[relation as usize].len() / self.arity(relation)) as u32
    }

    pub(crate) fn tuple(&self, relation: u32, row: u32) -> &[u32] {
        let arity = self.arity(relation);
        let start = row as usize * arity;
        &self.rows[relation as usize][start..start + arity]
    }

    /// The mixed-radix key of a tuple, as `Admitted::pack` defines it.
    pub(crate) fn pack(&self, tuple: &[u32]) -> u64 {
        tuple.iter().fold(0u64, |key, &value| {
            key * u64::from(self.domain) + u64::from(value)
        })
    }

    pub(crate) fn row_of(&self, relation: u32, key: u64) -> Option<u32> {
        self.keys[relation as usize].get(key)
    }

    /// Whether the relation holds the key. Prefer this to `row_of(..).is_some()`
    /// wherever the row is not wanted: it reads the presence bitmap, which is a
    /// thirty-second of the row array.
    pub(crate) fn contains(&self, relation: u32, key: u64) -> bool {
        self.keys[relation as usize].contains(key)
    }

    /// Append the tuple, returning false when the relation already holds it.
    pub(crate) fn insert(&mut self, relation: u32, tuple: &[u32]) -> bool {
        let key = self.pack(tuple);
        let row = self.count(relation);
        if !self.keys[relation as usize].insert(key, row) {
            return false;
        }
        self.rows[relation as usize].extend_from_slice(tuple);
        true
    }

    /// Reserve storage for `rows` further tuples of the relation.
    pub(crate) fn reserve(&mut self, relation: u32, rows: usize) {
        let arity = self.arity(relation);
        self.rows[relation as usize].reserve(rows * arity);
    }

    pub(crate) fn into_rows(self) -> Vec<Vec<u32>> {
        self.rows
    }
}

/// The rows a probe yields: an index bucket, or the single row of an atom
/// whose columns are all bound, answered from the membership array.
///
/// `Copy`, so a nested join over three or four atoms can keep one of these per
/// level in a presized frame array without allocating or cloning.
#[derive(Clone, Copy)]
pub(crate) enum Rows<'a> {
    Slice(&'a [u32]),
    One(Option<u32>),
    All(u32),
}

impl Rows<'_> {
    pub(crate) fn len(&self) -> usize {
        match self {
            Rows::Slice(rows) => rows.len(),
            Rows::One(row) => usize::from(row.is_some()),
            Rows::All(count) => *count as usize,
        }
    }

    /// The row at `index`, or `None` past the end. A cursor over this is what a
    /// nested join's frame holds instead of an iterator, which would borrow.
    pub(crate) fn at(&self, index: usize) -> Option<u32> {
        match self {
            Rows::Slice(rows) => rows.get(index).copied(),
            Rows::One(row) => {
                if index == 0 {
                    *row
                } else {
                    None
                }
            }
            Rows::All(count) => {
                if index < *count as usize {
                    Some(index as u32)
                } else {
                    None
                }
            }
        }
    }

    /// Every row, for a caller that wants them all at once rather than through
    /// a cursor. The nested joins use [`Rows::at`] instead, because an iterator
    /// borrows and a frame array of them cannot.
    #[cfg(test)]
    pub(crate) fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        let (slice, one, range) = match self {
            Rows::Slice(rows) => (*rows, None, 0..0),
            Rows::One(row) => (&[][..], *row, 0..0),
            Rows::All(count) => (&[][..], None, 0..*count),
        };
        slice.iter().copied().chain(one).chain(range)
    }
}

/// Rows of one relation grouped by the packed values of one column mask.
#[derive(Debug)]
enum JoinIndex {
    /// Counting-sorted rows with one offset per key of `domain^popcount`.
    Csr { offsets: Vec<u32>, rows: Vec<u32> },
    /// The occupied keys in ascending order, each repeated once per row.
    Sorted { keys: Vec<u64>, rows: Vec<u32> },
}

impl JoinIndex {
    fn probe(&self, key: u64) -> &[u32] {
        match self {
            JoinIndex::Csr { offsets, rows } => {
                let Some(&start) = offsets.get(key as usize) else {
                    return &[];
                };
                let end = offsets[key as usize + 1];
                &rows[start as usize..end as usize]
            }
            JoinIndex::Sorted { keys, rows } => {
                let start = keys.partition_point(|&k| k < key);
                let end = keys.partition_point(|&k| k <= key);
                &rows[start..end]
            }
        }
    }
}

/// The join indexes a checker builds, one per (relation, column mask). A mask
/// naming every column is never indexed: the membership array answers it.
#[derive(Debug)]
pub(crate) struct JoinIndexes {
    built: Vec<Option<JoinIndex>>,
    direct_limit: u64,
}

impl JoinIndexes {
    pub(crate) fn new(relations: usize, direct_limit: u64) -> Self {
        Self {
            built: (0..relations * MASKS).map(|_| None).collect(),
            direct_limit,
        }
    }

    fn slot(relation: u32, mask: u8) -> usize {
        relation as usize * MASKS + usize::from(mask)
    }

    /// Build the index of `(relation, mask)` unless it is already built, empty
    /// (`mask == 0`, answered directly by `Rows::All`), or names every column.
    pub(crate) fn build(&mut self, store: &RelationStore, relation: u32, mask: u8) {
        let slot = Self::slot(relation, mask);
        if mask == 0 || mask == store.full_mask(relation) || self.built[slot].is_some() {
            return;
        }
        let domain = u64::from(store.domain());
        // Saturating: at the arity-four ceiling, four key columns span 2^64
        // keys, and only the comparison against the direct budget is wanted.
        let space = domain.checked_pow(mask.count_ones()).unwrap_or(u64::MAX);
        let count = store.count(relation) as usize;
        let index = if space <= self.direct_limit {
            // Counting sort: bucket sizes, exclusive prefix sum, scatter, then
            // one shift so that bucket `k` is `offsets[k]..offsets[k + 1]`.
            let keys = space as usize;
            let mut offsets = vec![0u32; keys + 1];
            for row in 0..count as u32 {
                offsets[tuple_key(domain, mask, store.tuple(relation, row)) as usize] += 1;
            }
            let mut total = 0u32;
            for offset in &mut offsets {
                let size = *offset;
                *offset = total;
                total += size;
            }
            let mut rows = vec![0u32; count];
            for row in 0..count as u32 {
                let key = tuple_key(domain, mask, store.tuple(relation, row)) as usize;
                rows[offsets[key] as usize] = row;
                offsets[key] += 1;
            }
            offsets.copy_within(0..keys, 1);
            offsets[0] = 0;
            JoinIndex::Csr { offsets, rows }
        } else {
            let mut pairs: Vec<(u64, u32)> = (0..count as u32)
                .map(|row| (tuple_key(domain, mask, store.tuple(relation, row)), row))
                .collect();
            pairs.sort_unstable();
            let mut keys = Vec::with_capacity(pairs.len());
            let mut rows = Vec::with_capacity(pairs.len());
            for (key, row) in pairs {
                keys.push(key);
                rows.push(row);
            }
            JoinIndex::Sorted { keys, rows }
        };
        self.built[slot] = Some(index);
    }

    /// Rows of the atom's relation whose `mask` columns hold the values the
    /// atom's constants and the current bindings fix. A fully bound atom is
    /// answered from the membership array, so no index is consulted and the
    /// matched row is known without a second lookup.
    ///
    /// Probing a mask that was never built is a checker bug, not an empty
    /// answer: an empty answer in the closed-world pass would accept an
    /// unclosed relation set, so it panics instead.
    pub(crate) fn probe(
        &self,
        store: &RelationStore,
        atom: &AtomRef,
        mask: u8,
        bindings: &[u32],
    ) -> Rows<'_> {
        if mask == 0 {
            return Rows::All(store.count(atom.relation));
        }
        let key = atom_key(u64::from(store.domain()), atom, mask, bindings);
        if mask == store.full_mask(atom.relation) {
            return Rows::One(store.row_of(atom.relation, key));
        }
        match &self.built[Self::slot(atom.relation, mask)] {
            Some(index) => Rows::Slice(index.probe(key)),
            None => panic!(
                "join index (relation {}, mask {mask:#b}) probed before it was built",
                atom.relation
            ),
        }
    }
}

/// The packed key of a stored tuple's `mask` columns, in column order.
fn tuple_key(domain: u64, mask: u8, tuple: &[u32]) -> u64 {
    let mut key = 0u64;
    for (column, &value) in tuple.iter().enumerate() {
        if mask & (1 << column) != 0 {
            key = key * domain + u64::from(value);
        }
    }
    key
}

/// The packed key an atom's `mask` columns require, read from its constants
/// and the current bindings.
pub(crate) fn atom_key(domain: u64, atom: &AtomRef, mask: u8, bindings: &[u32]) -> u64 {
    let mut key = 0u64;
    for (column, slot) in atom.slots.iter().enumerate() {
        if mask & (1 << column) == 0 {
            continue;
        }
        key = key * domain
            + u64::from(match *slot {
                Slot::Constant(constant) => constant,
                Slot::Variable(variable) => bindings[usize::from(variable)],
            });
    }
    key
}

#[cfg(test)]
#[path = "../tests/datalog_store_tests.rs"]
mod tests;
