//! A trace-following check of a derivation certificate: sparse support
//! witnesses checked without grounding.
//!
//! The certificate record, its premise layout and its refusals are
//! `ergodis_contract::derivation`. Checking is one pass over the derivations,
//! unifying each rule body against its premises and recomputing the head,
//! followed by one closed-world pass that joins every rule body over the final
//! relations and requires every head to be present. The first pass establishes
//! that every listed tuple is derivable (soundness); the second that the
//! listed relations are locally fixed, hence contain the least model, which
//! with soundness makes them equal to it. Neither pass consults the producer's
//! indexes or work order.
//!
//! The derivation checker follows the certificate's supplied trace, while the
//! ranked checker searches for support. They share source admission, relation
//! stores, and support-side unification helpers, but use separate completeness
//! implementations.
//!
//! Both passes run on the direct-addressed store of `datalog_store`: a
//! membership array over each relation's tuple universe and CSR join indexes
//! built by counting sort, rebuilt here from the certificate alone. There is
//! no hashing on any per-tuple path.

use crate::datalog_record::{self, Source, Verified};
use crate::datalog_store::{checker_direct_limit, JoinIndexes, RelationStore, Rows, DIRECT_LIMIT};
use ergodis_contract::datalog::{self, Admitted, AtomRef, Slot};
use ergodis_contract::derivation::{
    premise_stride, DerivationCertificate, Rejection, DERIVATION_SCHEMA,
};

/// The final relations: each relation's tuples concatenated in fact order
/// followed by derivation order.
pub type Relations = Vec<Vec<u32>>;

/// A present program fact that no certificate names.
const ABSENT: u32 = u32::MAX;

/// Bind an atom's slots against a tuple, extending `bindings` (`u32::MAX` is
/// unbound). Returns false on a constant or equality mismatch.
pub(crate) fn unify(slots: &[Slot], tuple: &[u32], bindings: &mut [u32]) -> bool {
    for (slot, &value) in slots.iter().zip(tuple) {
        match *slot {
            Slot::Constant(constant) => {
                if constant != value {
                    return false;
                }
            }
            Slot::Variable(variable) => {
                let bound = &mut bindings[usize::from(variable)];
                if *bound == u32::MAX {
                    *bound = value;
                } else if *bound != value {
                    return false;
                }
            }
        }
    }
    true
}

pub(crate) fn head_tuple(slots: &[Slot], bindings: &[u32], out: &mut Vec<u32>) {
    out.clear();
    for slot in slots {
        out.push(match *slot {
            Slot::Constant(constant) => constant,
            Slot::Variable(variable) => bindings[usize::from(variable)],
        });
    }
}

/// Whether the head an atom's slots and the bindings derive is `tuple`,
/// without materializing it. Slice equality on a tuple of at most four `u32`
/// values calls out to `memcmp`, which costs more than the comparison.
pub(crate) fn head_matches(slots: &[Slot], bindings: &[u32], tuple: &[u32]) -> bool {
    slots.len() == tuple.len()
        && slots.iter().zip(tuple).all(|(slot, &value)| match *slot {
            Slot::Constant(constant) => constant == value,
            Slot::Variable(variable) => bindings[usize::from(variable)] == value,
        })
}

/// The packed key of the head an atom's slots and the bindings derive, again
/// without materializing the tuple.
pub(crate) fn head_key(domain: u32, slots: &[Slot], bindings: &[u32]) -> u64 {
    slots.iter().fold(0u64, |key, slot| {
        key * u64::from(domain)
            + u64::from(match *slot {
                Slot::Constant(constant) => constant,
                Slot::Variable(variable) => bindings[usize::from(variable)],
            })
    })
}

/// The keys each relation can be asked to hold, which the sorted fallback
/// representation needs before the first insert, and the number of tuples the
/// certificate lists for it.
///
/// The walk stops at the first position whose rule index, tuple slice or
/// tuple values are anomalous, without reporting it: `check_bounded` reaches
/// the same position and rejects there, so it inserts nothing at or beyond it
/// and no key is missed.
fn declared(
    admitted: &Admitted,
    certificate: &DerivationCertificate,
    direct_limit: u64,
) -> (Vec<Vec<u64>>, Vec<usize>) {
    let sorted: Vec<bool> = admitted
        .relations()
        .iter()
        .map(|relation| relation.universe > direct_limit)
        .collect();
    let mut keys = vec![Vec::new(); admitted.relations().len()];
    let mut counts = vec![0usize; admitted.relations().len()];
    for fact in admitted.facts() {
        counts[fact.relation as usize] += 1;
        if sorted[fact.relation as usize] {
            keys[fact.relation as usize].push(admitted.pack(admitted.tuple(fact)));
        }
    }
    let mut cursor = 0usize;
    for &index in &certificate.rules {
        let Some(rule) = admitted.rules().get(index as usize) else {
            break;
        };
        let arity = rule.head.slots.len();
        let Some(listed) = certificate.tuples.get(cursor..cursor + arity) else {
            break;
        };
        cursor += arity;
        if listed.iter().any(|&value| value >= admitted.domain()) {
            break;
        }
        let head = rule.head.relation as usize;
        counts[head] += 1;
        if sorted[head] {
            keys[head].push(admitted.pack(listed));
        }
    }
    (keys, counts)
}

/// Check a derivation certificate against a wire program or canonical prepared
/// encoding and return the final relations it establishes. This checker
/// re-admits the producer's source and shares admission, stores, and
/// support-side unification helpers with the ranked checker. The certificate's
/// identity must be the source's own.
pub fn check(
    source: Source<'_>,
    certificate: &DerivationCertificate,
) -> Result<Relations, Rejection> {
    check_bounded(source, certificate, DIRECT_LIMIT)
}

/// `check` with an explicit direct-addressing budget, in array entries per
/// relation and per join index. A relation whose tuple universe or an index
/// whose key space exceeds it is held in the sorted representation instead;
/// the verdict and the returned relations are the same either way.
pub fn check_bounded(
    source: Source<'_>,
    certificate: &DerivationCertificate,
    direct_limit: u64,
) -> Result<Relations, Rejection> {
    let admitted = source.admit()?;
    check_admitted_bounded(&admitted, certificate, direct_limit)
}

/// Check either source form and issue a verification record on success. The
/// source is admitted here, so the record's source identity is this checker's own;
/// a rejection issues no record.
pub fn check_recorded(
    source: Source<'_>,
    certificate: &DerivationCertificate,
    direct_limit: u64,
) -> Result<Verified, Rejection> {
    let admitted = source.admit()?;
    let relations = check_admitted_bounded(&admitted, certificate, direct_limit)?;
    Ok(Verified::issue(
        &source,
        admitted.source_id(),
        DERIVATION_SCHEMA,
        datalog_record::derivation_digest(certificate),
        relations,
    ))
}

/// `check` against a source already admitted: the in-process fast path, for a
/// producer that holds its own admitted form and checks its own certificate.
/// It issues no verification record, because it admits nothing.
///
/// The check itself is the same: this function reads nothing but the admitted
/// source and the certificate, and the two `Source` forms above add admission.
/// The source here is the caller's admitted object, not one this crate admitted,
/// so the binding it checks is only as
/// independent as that object. A party that did not produce the source checks
/// through `check`.
pub fn check_admitted(
    admitted: &Admitted,
    certificate: &DerivationCertificate,
) -> Result<Relations, Rejection> {
    check_admitted_bounded(admitted, certificate, DIRECT_LIMIT)
}

pub fn check_admitted_bounded(
    admitted: &Admitted,
    certificate: &DerivationCertificate,
    direct_limit: u64,
) -> Result<Relations, Rejection> {
    let direct_limit = checker_direct_limit(admitted, direct_limit);
    if certificate.schema != DERIVATION_SCHEMA
        || certificate.source_id != admitted.source_id()
        || certificate.fact_count != admitted.fact_count()
    {
        return Err(Rejection::Binding);
    }
    let count = certificate.rules.len();
    let (mut candidates, counts) = declared(admitted, certificate, direct_limit);
    let mut store = RelationStore::new(admitted, &mut candidates, direct_limit);
    for (relation, &rows) in counts.iter().enumerate() {
        store.reserve(relation as u32, rows);
    }
    // Present source facts as (relation, row) by source fact index.
    let mut facts = vec![(ABSENT, ABSENT); admitted.fact_count() as usize];
    for fact in admitted.facts() {
        let row = store.count(fact.relation);
        if store.insert(fact.relation, admitted.tuple(fact)) {
            facts[fact.index as usize] = (fact.relation, row);
        }
    }
    // Derived tuples in derivation order, for premise resolution by index.
    let mut derived: Vec<(u32, u32)> = Vec::with_capacity(count);
    let fact_count = certificate.fact_count as usize;
    let mut cursor = 0usize;
    // The premise block of each derivation is as wide as its own rule's body,
    // so the blocks are walked rather than indexed and the total length is
    // checked at the end, as the tuple list's already was.
    let mut premise_cursor = 0usize;
    let mut bindings = [u32::MAX; datalog::MAX_VARIABLES];
    let mut head = Vec::with_capacity(datalog::MAX_ARITY);
    for index in 0..count {
        let position = index as u32;
        let rule = admitted
            .rules()
            .get(certificate.rules[index] as usize)
            .ok_or(Rejection::Rule(position))?;
        let stride = premise_stride(rule.body.len());
        let block = certificate
            .premises
            .get(premise_cursor..premise_cursor + stride)
            .ok_or(Rejection::Coverage)?;
        premise_cursor += stride;
        bindings.fill(u32::MAX);
        for (atom, &reference) in rule.body.iter().zip(block) {
            let (relation, row) = match reference as usize {
                0 => return Err(Rejection::Premise(position)),
                r if r <= fact_count => match facts[r - 1] {
                    (ABSENT, _) => return Err(Rejection::Premise(position)),
                    present => present,
                },
                r => {
                    let i = r - fact_count - 1;
                    if i >= index {
                        return Err(Rejection::Rank(position));
                    }
                    derived[i]
                }
            };
            if relation != atom.relation
                || !unify(&atom.slots, store.tuple(relation, row), &mut bindings)
            {
                return Err(Rejection::Unification(position));
            }
        }
        // Every slot beyond the body must be the zero the stride's floor
        // reserves, so a certificate cannot smuggle a reference past the check.
        if block[rule.body.len()..].iter().any(|&slot| slot != 0) {
            return Err(Rejection::Premise(position));
        }
        head_tuple(&rule.head.slots, &bindings, &mut head);
        let head_relation = rule.head.relation;
        let arity = head.len();
        let listed = certificate
            .tuples
            .get(cursor..cursor + arity)
            .ok_or(Rejection::Coverage)?;
        cursor += arity;
        if !head_matches(&rule.head.slots, &bindings, listed) {
            return Err(Rejection::Head(position));
        }
        let row = store.count(head_relation);
        if !store.insert(head_relation, &head) {
            return Err(Rejection::Duplicate(position));
        }
        derived.push((head_relation, row));
    }
    if cursor != certificate.tuples.len() || premise_cursor != certificate.premises.len() {
        return Err(Rejection::Coverage);
    }
    drop(derived);
    let mut indexes = JoinIndexes::new(admitted.relations().len(), direct_limit);
    closed_world(admitted, &store, &mut indexes).map_err(Rejection::Incomplete)?;
    Ok(store.into_rows())
}

/// The columns of `atom` that its own constants and the variables `bound` marks
/// fix. A marked entry is any value other than `u32::MAX`, which is the
/// unbound sentinel the binding arrays use.
pub(crate) fn fixed_mask(atom: &AtomRef, bound: &[u32]) -> u8 {
    let mut mask = 0u8;
    for (column, slot) in atom.slots.iter().enumerate() {
        let fixed = match *slot {
            Slot::Constant(_) => true,
            Slot::Variable(variable) => bound[usize::from(variable)] != u32::MAX,
        };
        if fixed {
            mask |= 1 << column;
        }
    }
    mask
}

/// Mark every variable of `atom` as bound in `bound`.
pub(crate) fn mark_bound(atom: &AtomRef, bound: &mut [u32]) {
    for slot in &atom.slots {
        if let Slot::Variable(variable) = *slot {
            bound[usize::from(variable)] = 0;
        }
    }
}

/// The trace checker's closed-world pass: every body match of every rule over
/// the final relations must have its head present.
/// Returns the index of the first rule that is not closed.
///
/// The first body atom is scanned in full and every atom after it is probed
/// through the shared join indexes, which the caller may already have built for
/// its own search; an atom whose columns are all bound is answered by the
/// membership array instead of an index over the whole relation. The traversal
/// over a body of three or four atoms is an explicit, presized frame stack of
/// at most `MAX_BODY - 1` levels and never recursion. The head check wants
/// presence and not the row, so it reads the store's presence bitmap.
pub(crate) fn closed_world(
    admitted: &Admitted,
    store: &RelationStore,
    indexes: &mut JoinIndexes,
) -> Result<(), u32> {
    for (rule_index, rule) in admitted.rules().iter().enumerate() {
        let body = rule.body.len();
        // The mask of every atom after the first, under the variables the atoms
        // before it bind, and the indexes those masks need.
        let mut masks = [0u8; datalog::MAX_BODY];
        let mut bound = [u32::MAX; datalog::MAX_VARIABLES];
        mark_bound(&rule.body[0], &mut bound);
        let mut prune = if head_bound(&rule.head.slots, &bound) {
            0
        } else {
            NO_PRUNE
        };
        for (level, (atom, mask)) in rule.body.iter().zip(masks.iter_mut()).enumerate().skip(1) {
            *mask = fixed_mask(atom, &bound);
            indexes.build(store, atom.relation, *mask);
            mark_bound(atom, &mut bound);
            if prune == NO_PRUNE && head_bound(&rule.head.slots, &bound) {
                prune = level;
            }
        }
        // The last atom's own match is the head check itself, so a head first
        // bound there leaves nothing to prune.
        if prune + 1 >= body {
            prune = NO_PRUNE;
        }
        let indexes: &JoinIndexes = indexes;
        let unclosed = match prune {
            0 => unclosed_rule::<0>(rule, store, indexes, &masks),
            1 => unclosed_rule::<1>(rule, store, indexes, &masks),
            2 => unclosed_rule::<2>(rule, store, indexes, &masks),
            _ => unclosed_rule::<NO_PRUNE>(rule, store, indexes, &masks),
        };
        if unclosed {
            return Err(rule_index as u32);
        }
    }
    Ok(())
}

/// The pruning level of a rule with no level to prune at.
const NO_PRUNE: usize = datalog::MAX_BODY;

/// Whether every head variable is marked in `bound`.
fn head_bound(head: &[Slot], bound: &[u32]) -> bool {
    head.iter().all(|slot| match *slot {
        Slot::Constant(_) => true,
        Slot::Variable(variable) => bound[usize::from(variable)] != u32::MAX,
    })
}

/// Whether one rule has a body match over the final relations whose head is
/// absent.
///
/// **Present-head pruning.** `PRUNE` is the first body level, before the last,
/// after which every head variable is bound. A match of the atoms up to it
/// fixes the head tuple, and every completion of the deeper atoms yields that
/// same tuple; so when it is present, no completion can be unclosed and the
/// subtree is skipped, and when it is absent the deeper atoms are still joined,
/// because the rule is unclosed only if some completion exists. The level is a
/// const generic so the test is compiled per rule shape, and `NO_PRUNE` runs
/// the traversal without it.
#[inline(never)]
fn unclosed_rule<const PRUNE: usize>(
    rule: &datalog::AdmittedRule,
    store: &RelationStore,
    indexes: &JoinIndexes,
    masks: &[u8; datalog::MAX_BODY],
) -> bool {
    traverse_rule::<PRUNE>(rule, store, indexes, masks, &mut |bindings, _| {
        !store.contains(
            rule.head.relation,
            head_key(store.domain(), &rule.head.slots, bindings),
        )
    })
}

/// Shared iterative traversal. The callback returns true to stop. With
/// `NO_PRUNE`, every matching premise combination reaches the callback.
#[inline(always)]
fn traverse_rule<const PRUNE: usize>(
    rule: &datalog::AdmittedRule,
    store: &RelationStore,
    indexes: &JoinIndexes,
    masks: &[u8; datalog::MAX_BODY],
    visit: &mut impl FnMut(&[u32], &[u32; datalog::MAX_BODY]) -> bool,
) -> bool {
    let domain = store.domain();
    let body = rule.body.len();
    let first = &rule.body[0];
    let present = |bindings: &[u32]| {
        store.contains(
            rule.head.relation,
            head_key(domain, &rule.head.slots, bindings),
        )
    };
    // One frame per level beyond the first: the bindings on entry, the rows
    // the probe yielded and the cursor into them.
    let mut frame = [[u32::MAX; datalog::MAX_VARIABLES]; datalog::MAX_BODY];
    let mut rows = [Rows::One(None); datalog::MAX_BODY];
    let mut cursor = [0usize; datalog::MAX_BODY];
    let mut picked = [0; datalog::MAX_BODY];
    for row in 0..store.count(first.relation) {
        picked[0] = row;
        frame[1] = [u32::MAX; datalog::MAX_VARIABLES];
        if !unify(
            &first.slots,
            store.tuple(first.relation, row),
            &mut frame[1],
        ) {
            continue;
        }
        if body == 1 {
            if visit(&frame[1], &picked) {
                return true;
            }
            continue;
        }
        if PRUNE == 0 && present(&frame[1]) {
            continue;
        }
        let mut level = 1usize;
        rows[1] = indexes.probe(store, &rule.body[1], masks[1], &frame[1]);
        cursor[1] = 0;
        loop {
            let Some(other) = rows[level].at(cursor[level]) else {
                if level == 1 {
                    break;
                }
                level -= 1;
                continue;
            };
            cursor[level] += 1;
            picked[level] = other;
            let atom = &rule.body[level];
            let mut bindings = frame[level];
            if !unify(
                &atom.slots,
                store.tuple(atom.relation, other),
                &mut bindings,
            ) {
                continue;
            }
            if level + 1 == body {
                if visit(&bindings, &picked) {
                    return true;
                }
                continue;
            }
            if PRUNE != NO_PRUNE && level == PRUNE && present(&bindings) {
                continue;
            }
            level += 1;
            frame[level] = bindings;
            rows[level] = indexes.probe(store, &rule.body[level], masks[level], &bindings);
            cursor[level] = 0;
        }
    }
    false
}

#[cfg(test)]
#[path = "../tests/unit/derivation.rs"]
mod tests;

/// A complete model's independently rebuilt stores and unpruned join indexes.
/// Construction is cold; repeated traversals neither allocate nor grow indexes.
pub struct Matches<'a> {
    admitted: &'a Admitted,
    store: RelationStore,
    indexes: JoinIndexes,
    masks: Vec<[u8; datalog::MAX_BODY]>,
    offsets: Vec<u32>,
}
impl<'a> Matches<'a> {
    pub fn new(admitted: &'a Admitted, relations: &Relations) -> Result<Self, Rejection> {
        if relations.len() != admitted.relations().len() {
            return Err(Rejection::Coverage);
        }
        let limit = checker_direct_limit(admitted, 1 << 16);
        let mut candidates = Vec::with_capacity(relations.len());
        let mut offsets = Vec::with_capacity(relations.len() + 1);
        offsets.push(0u32);
        for (rows, relation) in relations.iter().zip(admitted.relations()) {
            let arity = usize::from(relation.arity);
            if rows.len() % arity != 0 || rows.iter().any(|&v| v >= admitted.domain()) {
                return Err(Rejection::Coverage);
            }
            candidates.push(
                rows.chunks_exact(arity)
                    .map(|tuple| admitted.pack(tuple))
                    .collect(),
            );
            offsets.push(
                offsets
                    .last()
                    .unwrap()
                    .checked_add((rows.len() / arity) as u32)
                    .ok_or(Rejection::Coverage)?,
            );
        }
        let mut store = RelationStore::new(admitted, &mut candidates, limit);
        for (r, rows) in relations.iter().enumerate() {
            let arity = usize::from(admitted.relations()[r].arity);
            store.reserve(r as u32, rows.len() / arity);
            for tuple in rows.chunks_exact(arity) {
                if !store.insert(r as u32, tuple) {
                    return Err(Rejection::Coverage);
                }
            }
        }
        let mut indexes = JoinIndexes::new(relations.len(), limit);
        let mut masks = Vec::with_capacity(admitted.rules().len());
        for rule in admitted.rules() {
            let mut bound = [u32::MAX; datalog::MAX_VARIABLES];
            let mut rule_masks = [0; datalog::MAX_BODY];
            for (level, atom) in rule.body.iter().enumerate() {
                rule_masks[level] = fixed_mask(atom, &bound);
                if level != 0 {
                    indexes.build(&store, atom.relation, rule_masks[level]);
                }
                mark_bound(atom, &mut bound);
            }
            masks.push(rule_masks);
        }
        Ok(Self {
            admitted,
            store,
            indexes,
            masks,
            offsets,
        })
    }
    pub fn count(&self) -> usize {
        *self.offsets.last().unwrap() as usize
    }
    #[inline(always)]
    pub fn locate(&self, relation: u32, tuple: &[u32]) -> Option<u32> {
        self.store
            .row_of(relation, self.admitted.pack(tuple))
            .map(|row| self.offsets[relation as usize] + row)
    }
    #[inline(always)]
    pub fn tuple(&self, id: u32) -> Option<(u32, &[u32])> {
        let relation = self
            .offsets
            .partition_point(|&start| start <= id)
            .checked_sub(1)?;
        if relation >= self.admitted.relations().len() {
            return None;
        }
        Some((
            relation as u32,
            self.store
                .tuple(relation as u32, id - self.offsets[relation]),
        ))
    }
    /// Visit every original rule match, passing global head and premise rows.
    #[inline(always)]
    pub fn visit(
        &self,
        mut visit: impl FnMut(u32, u32, &[u32; datalog::MAX_BODY]) -> bool,
    ) -> Result<(), Rejection> {
        for (index, rule) in self.admitted.rules().iter().enumerate() {
            let mut missing = false;
            let stopped = traverse_rule::<NO_PRUNE>(
                rule,
                &self.store,
                &self.indexes,
                &self.masks[index],
                &mut |bindings, rows| {
                    let Some(head) = self.store.row_of(
                        rule.head.relation,
                        head_key(self.admitted.domain(), &rule.head.slots, bindings),
                    ) else {
                        missing = true;
                        return true;
                    };
                    let mut premises = [0; datalog::MAX_BODY];
                    for (i, atom) in rule.body.iter().enumerate() {
                        premises[i] = self.offsets[atom.relation as usize] + rows[i];
                    }
                    visit(
                        index as u32,
                        self.offsets[rule.head.relation as usize] + head,
                        &premises,
                    )
                },
            );
            if missing {
                return Err(Rejection::Incomplete(index as u32));
            }
            if stopped {
                break;
            }
        }
        Ok(())
    }
}
