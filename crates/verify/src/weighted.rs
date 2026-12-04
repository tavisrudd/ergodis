//! Independent support and closure checking for detached weighted results.
//!
//! The checker decodes canonical source bytes, builds no producer plan, and
//! searches rule bodies over the claim's weighted rows and frozen source rows.

use ergodis_contract::datalog::Slot;
use ergodis_contract::rule_contract::Error as ContractError;
use ergodis_contract::weighted::{
    self, Addend, AdmittedWeighted, AdmittedWeightedRule, PreparedWeightedSource, RelationKind,
    TypedValue, WeightedEnvelope,
};
use thiserror::Error;

const MAX_MATCHES: u64 = 50_000_000;
const MAX_INDEX_BYTES: usize = 512 * 1024 * 1024;

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum CheckError {
    #[error("weighted contract rejected input: {0}")]
    Contract(#[from] ContractError),
    #[error("weighted envelope does not bind these bytes")]
    Binding,
    #[error("result includes rows for a frozen structural relation")]
    StructuralRows,
    #[error("claimed row has no finite source-rooted support")]
    Unsupported,
    #[error("a source fact or rule match is omitted or more expensive than the claim")]
    NotClosed,
    #[error("candidate cost overflows the finite u32 range")]
    Overflow,
    #[error("checker match budget exhausted")]
    Budget,
}

/// A checker-issued record. It names the exact source, result, and checker
/// source identity; it is not a portable proof of execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerificationRecord {
    pub source_id: [u8; 32],
    pub result_id: [u8; 32],
    pub checker_id: crate::ContentId,
}

/// A checked weighted result and the record binding it to its admitted source.
///
/// Only this checker constructs an outcome. Its result and record are owned,
/// so changing the caller's source or result bytes cannot change the outcome.
/// Both are exposed through shared references to preserve their binding.
///
/// ```compile_fail
/// use ergodis_verify::weighted::VerifiedWeighted;
/// fn replace_result(checked: &mut VerifiedWeighted) {
///     checked.result().costs.clear();
/// }
/// ```
///
/// ```compile_fail
/// use ergodis_verify::weighted::VerifiedWeighted;
/// fn replace_record(checked: &mut VerifiedWeighted) {
///     checked.record().source_id[0] ^= 1;
/// }
/// ```
///
/// ```compile_fail
/// use ergodis_verify::weighted::VerifiedWeighted;
/// fn forge() -> VerifiedWeighted {
///     VerifiedWeighted::default()
/// }
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct VerifiedWeighted {
    result: weighted::WeightedResult,
    record: VerificationRecord,
}

impl VerifiedWeighted {
    /// The canonical result whose finite support and closure were established.
    pub fn result(&self) -> &weighted::WeightedResult {
        &self.result
    }

    /// The source, result and checker identities for this checked result.
    pub fn record(&self) -> &VerificationRecord {
        &self.record
    }
}

struct Claim<'a> {
    result: &'a weighted::WeightedResult,
    tuple_offsets: [usize; 65],
    row_offsets: [usize; 65],
    marked: Vec<bool>,
}

impl<'a> Claim<'a> {
    fn new(
        source: &AdmittedWeighted,
        result: &'a weighted::WeightedResult,
    ) -> Result<Self, CheckError> {
        if result.relation_counts.len() != source.relations.len() {
            return Err(CheckError::Contract(ContractError::Source));
        }
        let mut tuple_offsets = [0usize; 65];
        let mut row_offsets = [0usize; 65];
        let (mut to, mut ro) = (0usize, 0usize);
        for (i, rel) in source.relations.iter().enumerate() {
            tuple_offsets[i] = to;
            row_offsets[i] = ro;
            let n = result.relation_counts[i] as usize;
            if rel.kind == RelationKind::Structural && n != 0 {
                return Err(CheckError::StructuralRows);
            }
            to += n * usize::from(rel.key_arity);
            ro += n;
        }
        tuple_offsets[source.relations.len()] = to;
        row_offsets[source.relations.len()] = ro;
        Ok(Self {
            result,
            tuple_offsets,
            row_offsets,
            marked: vec![false; ro],
        })
    }

    fn row_count(&self, r: usize) -> usize {
        self.result.relation_counts[r] as usize
    }
    fn key(&self, source: &AdmittedWeighted, r: usize, row: usize) -> &[u32] {
        let ar = usize::from(source.relations[r].key_arity);
        let start = self.tuple_offsets[r] + row * ar;
        &self.result.tuples[start..start + ar]
    }
    fn cost(&self, r: usize, row: usize) -> u32 {
        self.result.costs[self.row_offsets[r] + row]
    }

    fn find(&self, source: &AdmittedWeighted, relation: usize, key: &[u32]) -> Option<usize> {
        let n = self.row_count(relation);
        let mut lo = 0usize;
        let mut hi = n;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.key(source, relation, mid).cmp(key) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(mid),
            }
        }
        None
    }

    fn body_rows<'b>(
        &'b self,
        source: &'b AdmittedWeighted,
        relation: usize,
        row: usize,
    ) -> &'b [u32] {
        if source.relations[relation].kind == RelationKind::Weighted {
            self.key(source, relation, row)
        } else {
            let ar = usize::from(source.relations[relation].key_arity);
            let start = row * ar;
            &source.tuples[relation][start..start + ar]
        }
    }

    fn body_cost(&self, source: &AdmittedWeighted, relation: usize, row: usize) -> Option<u32> {
        (source.relations[relation].kind == RelationKind::Weighted)
            .then(|| self.cost(relation, row))
    }
}

struct JoinIndex {
    mask: u8,
    entries: Vec<(u64, u32)>,
}

struct JoinIndexes {
    indexes: Vec<JoinIndex>,
    plans: Vec<Vec<JoinPlan>>,
}

#[derive(Clone, Copy)]
struct ScanSpec {
    rule_index: usize,
    config: usize,
    fixed_row: Option<usize>,
    supported: bool,
}

struct JoinPlan {
    order: Vec<usize>,
    indexes: Vec<usize>,
}

impl JoinIndexes {
    fn build(source: &AdmittedWeighted, claim: &Claim<'_>) -> Result<Self, CheckError> {
        let mut rule_orders = Vec::with_capacity(source.rules.len());
        let mut needed = vec![false; source.relations.len() * 16];
        for rule in &source.rules {
            let n = rule.body.len();
            let mut orders = Vec::with_capacity(n + 1);
            orders.push((0..n).collect::<Vec<_>>());
            for fixed in 0..n {
                let mut order = Vec::with_capacity(n);
                order.push(fixed);
                order.extend((0..n).filter(|&i| i != fixed));
                orders.push(order);
            }
            for order in &orders {
                let mut bound = [false; 8];
                for &atom_index in order {
                    let atom = &rule.body[atom_index];
                    let mut mask = 0u8;
                    for (col, slot) in atom.slots.iter().enumerate() {
                        if matches!(*slot, Slot::Constant(_))
                            || matches!(*slot, Slot::Variable(v) if bound[v as usize])
                        {
                            mask |= 1 << col;
                        }
                    }
                    needed[atom.relation as usize * 16 + usize::from(mask)] = true;
                    for slot in &atom.slots {
                        if let Slot::Variable(v) = *slot {
                            bound[v as usize] = true;
                        }
                    }
                }
            }
            rule_orders.push(orders);
        }
        let index_count = needed.iter().filter(|&&x| x).count();
        let mut rows_total = 0usize;
        for relation in 0..source.relations.len() {
            let rows = if source.relations[relation].kind == RelationKind::Weighted {
                claim.row_count(relation)
            } else {
                source.tuples[relation].len() / usize::from(source.relations[relation].key_arity)
            };
            let masks = (0..16).filter(|&m| needed[relation * 16 + m]).count();
            rows_total = rows_total
                .checked_add(rows.checked_mul(masks).ok_or(CheckError::Budget)?)
                .ok_or(CheckError::Budget)?;
        }
        let bytes = rows_total
            .checked_mul(std::mem::size_of::<(u64, u32)>())
            .ok_or(CheckError::Budget)?;
        if bytes > MAX_INDEX_BYTES {
            return Err(CheckError::Budget);
        }
        let mut indexes = Vec::with_capacity(index_count);
        let mut by_relation_mask = vec![usize::MAX; source.relations.len() * 16];
        for relation in 0..source.relations.len() {
            let ar = usize::from(source.relations[relation].key_arity);
            let row_count = if source.relations[relation].kind == RelationKind::Weighted {
                claim.row_count(relation)
            } else {
                source.tuples[relation].len() / ar
            };
            for mask in 0..16 {
                let slot = relation * 16 + mask;
                if !needed[slot] {
                    continue;
                }
                let mut entries = Vec::new();
                entries
                    .try_reserve_exact(row_count)
                    .map_err(|_| CheckError::Budget)?;
                for row in 0..row_count {
                    entries.push((
                        pack_mask(source, claim, relation, row, mask as u8),
                        row as u32,
                    ));
                }
                entries.sort_unstable();
                by_relation_mask[slot] = indexes.len();
                indexes.push(JoinIndex {
                    mask: mask as u8,
                    entries,
                });
            }
        }
        let mut plans = Vec::with_capacity(source.rules.len());
        for (rule, orders) in source.rules.iter().zip(rule_orders) {
            let mut rule_plans = Vec::with_capacity(orders.len());
            for order in orders {
                let mut bound = [false; 8];
                let mut ids = Vec::with_capacity(order.len());
                for &atom_index in &order {
                    let atom = &rule.body[atom_index];
                    let mut mask = 0u8;
                    for (col, slot) in atom.slots.iter().enumerate() {
                        if matches!(*slot, Slot::Constant(_))
                            || matches!(*slot, Slot::Variable(v) if bound[v as usize])
                        {
                            mask |= 1 << col;
                        }
                    }
                    ids.push(by_relation_mask[atom.relation as usize * 16 + usize::from(mask)]);
                    for slot in &atom.slots {
                        if let Slot::Variable(v) = *slot {
                            bound[v as usize] = true;
                        }
                    }
                }
                rule_plans.push(JoinPlan {
                    order,
                    indexes: ids,
                });
            }
            plans.push(rule_plans);
        }
        Ok(Self { indexes, plans })
    }

    fn plan(&self, rule_index: usize, config: usize) -> &JoinPlan {
        &self.plans[rule_index][config]
    }

    fn index(&self, plan: &JoinPlan, depth: usize) -> &JoinIndex {
        &self.indexes[plan.indexes[depth]]
    }
}

fn pack_mask(
    source: &AdmittedWeighted,
    claim: &Claim<'_>,
    relation: usize,
    row: usize,
    mask: u8,
) -> u64 {
    let tuple = claim.body_rows(source, relation, row);
    let mut key = 0u64;
    for (column, &value) in tuple.iter().enumerate() {
        if mask & (1 << column) != 0 {
            key = key * u64::from(source.domain) + u64::from(value);
        }
    }
    key
}

/// Admit a typed prepared source and check its canonical weighted result.
///
/// Admission computes the same source identity as canonical source bytes.
/// The result is decoded once, checked for finite source-rooted support and
/// closure, then retained with its verification record. No detached envelope
/// is needed because the caller supplies the authoritative prepared source.
/// Existing contract, support, closure, overflow and budget refusals apply.
pub fn check(
    source: &PreparedWeightedSource<'_>,
    result_bytes: &[u8],
) -> Result<VerifiedWeighted, CheckError> {
    let source = weighted::admit_weighted_prepared(source)?;
    let result = weighted::decode_weighted_result_for_source(result_bytes, &source)?;
    let result_id = weighted::weighted_result_identity(result_bytes);
    let record = check_admitted(source, &result, result_id)?;
    Ok(VerifiedWeighted { result, record })
}

/// Re-admit canonical bytes, check binding, establish finite support, and
/// independently establish closure over every fact and every source match.
pub fn verify(
    source_bytes: &[u8],
    result_bytes: &[u8],
    envelope_bytes: &[u8],
) -> Result<VerificationRecord, CheckError> {
    let source = weighted::decode_weighted_prepared(source_bytes)?;
    let envelope = weighted::decode_weighted_envelope(envelope_bytes)?;
    let result = weighted::decode_weighted_result_for_source(result_bytes, &source)?;
    let source_id = weighted::weighted_identity(source_bytes);
    let result_id = weighted::weighted_result_identity(result_bytes);
    if envelope
        != (WeightedEnvelope {
            source_id,
            result_id,
        })
        || source.source_id != source_id
    {
        return Err(CheckError::Binding);
    }
    check_admitted(source, &result, result_id)
}

// Both public entries reach this kernel only after admission and result
// decoding. Owning the admission here keeps it private to this single check.
fn check_admitted(
    source: AdmittedWeighted,
    result: &weighted::WeightedResult,
    result_id: [u8; 32],
) -> Result<VerificationRecord, CheckError> {
    let source_id = source.source_id;
    let mut claim = Claim::new(&source, result)?;
    let indexes = JoinIndexes::build(&source, &claim)?;
    let mut event_counts = vec![0usize; source.relations.len()];
    for rule in &source.rules {
        for atom in &rule.body {
            event_counts[atom.relation as usize] += 1;
        }
    }
    let mut event_uses: Vec<Vec<(usize, usize)>> = event_counts
        .iter()
        .map(|&count| Vec::with_capacity(count))
        .collect();
    for (rule_index, rule) in source.rules.iter().enumerate() {
        for (body_position, atom) in rule.body.iter().enumerate() {
            event_uses[atom.relation as usize].push((rule_index, body_position));
        }
    }

    // Input facts are the only initial support roots. The queue contains each
    // marked result row once, so recursive chains do not rescan earlier rows.
    let row_count = claim.marked.len();
    let mut queue = Vec::new();
    queue
        .try_reserve_exact(row_count)
        .map_err(|_| CheckError::Budget)?;
    let mut pending_flags = vec![false; row_count];
    let mut pending_rows = Vec::new();
    pending_rows
        .try_reserve_exact(row_count)
        .map_err(|_| CheckError::Budget)?;
    let mut row_relation = vec![0u8; row_count];
    for (relation, rel) in source.relations.iter().enumerate() {
        if rel.kind == RelationKind::Weighted {
            for slot in row_relation
                .iter_mut()
                .take(claim.row_offsets[relation + 1])
                .skip(claim.row_offsets[relation])
            {
                *slot = relation as u8;
            }
        }
    }
    for (r, rel) in source.relations.iter().enumerate() {
        if rel.kind != RelationKind::Weighted {
            continue;
        }
        let tuples = &source.tuples[r];
        let ar = usize::from(rel.key_arity);
        let costs = source.costs[r]
            .as_ref()
            .expect("weighted admission has costs");
        for (j, &cost) in costs.iter().enumerate() {
            let key = &tuples[j * ar..(j + 1) * ar];
            if let Some(i) = claim.find(&source, r, key) {
                if claim.cost(r, i) == cost {
                    let mark = claim.row_offsets[r] + i;
                    if !claim.marked[mark] {
                        claim.marked[mark] = true;
                        queue.push(mark);
                    }
                }
            }
        }
    }

    let mut work = 0u64;
    // Source-only rules have no weighted event to trigger them.
    for (rule_index, rule) in source.rules.iter().enumerate() {
        if rule
            .body
            .iter()
            .any(|atom| source.relations[atom.relation as usize].kind == RelationKind::Weighted)
        {
            continue;
        }
        enumerate_matches(
            &source,
            &claim,
            &indexes,
            rule,
            ScanSpec {
                rule_index,
                config: 0,
                fixed_row: None,
                supported: true,
            },
            &mut work,
            |tuples, costs| {
                let (head, head_len, cost) = candidate(&source, rule, tuples, costs)?;
                let relation = rule.head.relation as usize;
                if let Some(row) = claim.find(&source, relation, &head[..head_len]) {
                    let mark = claim.row_offsets[relation] + row;
                    if claim.cost(relation, row) == cost
                        && !claim.marked[mark]
                        && !pending_flags[mark]
                    {
                        pending_flags[mark] = true;
                        pending_rows.push(mark);
                    }
                }
                Ok(())
            },
        )?;
    }
    for mark in pending_rows.drain(..) {
        pending_flags[mark] = false;
        claim.marked[mark] = true;
        queue.push(mark);
    }
    let mut queue_head = 0usize;
    while queue_head < queue.len() {
        let event = queue[queue_head];
        queue_head += 1;
        let event_relation = usize::from(row_relation[event]);
        let event_row = event - claim.row_offsets[event_relation];
        for &(rule_index, body_position) in &event_uses[event_relation] {
            let rule = &source.rules[rule_index];
            let config = body_position + 1;
            enumerate_matches(
                &source,
                &claim,
                &indexes,
                rule,
                ScanSpec {
                    rule_index,
                    config,
                    fixed_row: Some(event_row),
                    supported: true,
                },
                &mut work,
                |tuples, costs| {
                    let (head, head_len, cost) = candidate(&source, rule, tuples, costs)?;
                    let relation = rule.head.relation as usize;
                    if let Some(row) = claim.find(&source, relation, &head[..head_len]) {
                        let mark = claim.row_offsets[relation] + row;
                        if claim.cost(relation, row) == cost
                            && !claim.marked[mark]
                            && !pending_flags[mark]
                        {
                            pending_flags[mark] = true;
                            pending_rows.push(mark);
                        }
                    }
                    Ok(())
                },
            )?;
        }
        for pending in pending_rows.drain(..) {
            pending_flags[pending] = false;
            claim.marked[pending] = true;
            queue.push(pending);
        }
    }
    if claim.marked.iter().any(|&x| !x) {
        return Err(CheckError::Unsupported);
    }

    // Facts and every final rule match must be bounded below by the listed
    // head value. Compute candidate sums before head comparison to make even
    // dominated overflowing matches an explicit refusal.
    for (r, rel) in source.relations.iter().enumerate() {
        if rel.kind != RelationKind::Weighted {
            continue;
        }
        let tuples = &source.tuples[r];
        let ar = usize::from(rel.key_arity);
        let costs = source.costs[r]
            .as_ref()
            .expect("weighted admission has costs");
        for (j, &cost) in costs.iter().enumerate() {
            let key = &tuples[j * ar..(j + 1) * ar];
            if claim
                .find(&source, r, key)
                .is_none_or(|i| claim.cost(r, i) > cost)
            {
                return Err(CheckError::NotClosed);
            }
        }
    }
    for (rule_index, rule) in source.rules.iter().enumerate() {
        enumerate_matches(
            &source,
            &claim,
            &indexes,
            rule,
            ScanSpec {
                rule_index,
                config: 0,
                fixed_row: None,
                supported: false,
            },
            &mut work,
            |tuples, costs| {
                let (head, head_len, candidate) = candidate(&source, rule, tuples, costs)?;
                let hr = rule.head.relation as usize;
                if claim
                    .find(&source, hr, &head[..head_len])
                    .is_none_or(|row| claim.cost(hr, row) > candidate)
                {
                    return Err(CheckError::NotClosed);
                }
                Ok(())
            },
        )?;
    }
    Ok(VerificationRecord {
        source_id,
        result_id,
        checker_id: crate::implementation_identity(),
    })
}

/// Enumerate matches with fixed iterative frames and source-owned indexes.
/// The budget counts indexed candidates, not the unfiltered Cartesian product.
fn enumerate_matches<F>(
    source: &AdmittedWeighted,
    claim: &Claim<'_>,
    indexes: &JoinIndexes,
    rule: &AdmittedWeightedRule,
    spec: ScanSpec,
    work: &mut u64,
    mut visit: F,
) -> Result<(), CheckError>
where
    F: FnMut(&[&[u32]; 4], &[Option<u32>; 4]) -> Result<(), CheckError>,
{
    let n = rule.body.len();
    let plan = indexes.plan(spec.rule_index, spec.config);
    let mut bindings = [[u32::MAX; 8]; 5];
    let mut cursor = [0usize; 4];
    let mut end = [0usize; 4];
    let mut selected = [0u32; 4];
    let mut depth;
    if let Some(row) = spec.fixed_row {
        charge_work(work)?;
        let body_atom = plan.order[0];
        let atom = &rule.body[body_atom];
        let relation = atom.relation as usize;
        let tuple = claim.body_rows(source, relation, row);
        if spec.supported
            && source.relations[relation].kind == RelationKind::Weighted
            && !claim.marked[claim.row_offsets[relation] + row]
        {
            return Ok(());
        }
        if !unify(&atom.slots, tuple, &mut bindings[1]) {
            return Ok(());
        }
        selected[body_atom] = row as u32;
        if n == 1 {
            let mut tuples: [&[u32]; 4] = [&[]; 4];
            let mut costs = [None; 4];
            tuples[body_atom] = tuple;
            costs[body_atom] = claim.body_cost(source, relation, row);
            visit(&tuples, &costs)?;
            return Ok(());
        }
        depth = 1;
        set_range(
            source,
            indexes.index(plan, depth),
            &rule.body[plan.order[depth]],
            &bindings[depth],
            &mut cursor[depth],
            &mut end[depth],
        );
    } else {
        depth = 0;
        set_range(
            source,
            indexes.index(plan, 0),
            &rule.body[plan.order[0]],
            &bindings[0],
            &mut cursor[0],
            &mut end[0],
        );
    }
    loop {
        if cursor[depth] == end[depth] {
            if depth == usize::from(spec.fixed_row.is_some()) {
                break;
            }
            depth -= 1;
            continue;
        }
        charge_work(work)?;
        let index = indexes.index(plan, depth);
        let row = index.entries[cursor[depth]].1 as usize;
        cursor[depth] += 1;
        let body_atom = plan.order[depth];
        let atom = &rule.body[body_atom];
        let relation = atom.relation as usize;
        let tuple = claim.body_rows(source, relation, row);
        if spec.supported
            && source.relations[relation].kind == RelationKind::Weighted
            && !claim.marked[claim.row_offsets[relation] + row]
        {
            continue;
        }
        let mut next_bindings = bindings[depth];
        if !unify(&atom.slots, tuple, &mut next_bindings) {
            continue;
        }
        selected[body_atom] = row as u32;
        bindings[depth + 1] = next_bindings;
        if depth + 1 == n {
            let mut tuples: [&[u32]; 4] = [&[]; 4];
            let mut costs = [None; 4];
            for (i, body_atom) in rule.body.iter().enumerate() {
                let r = body_atom.relation as usize;
                tuples[i] = claim.body_rows(source, r, selected[i] as usize);
                costs[i] = claim.body_cost(source, r, selected[i] as usize);
            }
            visit(&tuples, &costs)?;
        } else {
            depth += 1;
            set_range(
                source,
                indexes.index(plan, depth),
                &rule.body[plan.order[depth]],
                &bindings[depth],
                &mut cursor[depth],
                &mut end[depth],
            );
        }
    }
    Ok(())
}

fn charge_work(work: &mut u64) -> Result<(), CheckError> {
    *work = work.checked_add(1).ok_or(CheckError::Budget)?;
    if *work > MAX_MATCHES {
        return Err(CheckError::Budget);
    }
    Ok(())
}

fn set_range(
    source: &AdmittedWeighted,
    index: &JoinIndex,
    atom: &ergodis_contract::datalog::AtomRef,
    bindings: &[u32; 8],
    start: &mut usize,
    end: &mut usize,
) {
    let mut key = 0u64;
    for (column, slot) in atom.slots.iter().enumerate() {
        if index.mask & (1 << column) == 0 {
            continue;
        }
        let value = match *slot {
            Slot::Constant(v) => v,
            Slot::Variable(v) => bindings[v as usize],
        };
        key = key * u64::from(source.domain) + u64::from(value);
    }
    *start = lower_bound(&index.entries, key);
    *end = upper_bound(&index.entries, key);
}

fn lower_bound(entries: &[(u64, u32)], key: u64) -> usize {
    let (mut lo, mut hi) = (0usize, entries.len());
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if entries[mid].0 < key {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}
fn upper_bound(entries: &[(u64, u32)], key: u64) -> usize {
    let (mut lo, mut hi) = (0usize, entries.len());
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if entries[mid].0 <= key {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

fn unify(slots: &[Slot], tuple: &[u32], bindings: &mut [u32; 8]) -> bool {
    for (slot, &value) in slots.iter().zip(tuple) {
        match *slot {
            Slot::Constant(c) if c != value => return false,
            Slot::Constant(_) => {}
            Slot::Variable(v) => {
                let bound = &mut bindings[v as usize];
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

fn candidate(
    source: &AdmittedWeighted,
    rule: &AdmittedWeightedRule,
    tuples: &[&[u32]; 4],
    costs: &[Option<u32>; 4],
) -> Result<([u32; 4], usize, u32), CheckError> {
    let mut bindings = [u32::MAX; 8];
    for (atom, tuple) in rule.body.iter().zip(tuples.iter()) {
        if !unify(&atom.slots, tuple, &mut bindings) {
            return Err(CheckError::Contract(ContractError::Source));
        }
    }
    let mut head = [0u32; 4];
    for (i, slot) in rule.head.slots.iter().enumerate() {
        head[i] = match *slot {
            Slot::Constant(v) => v,
            Slot::Variable(v) => bindings[v as usize],
        };
    }
    let mut sum = 0u32;
    for (i, atom) in rule.body.iter().enumerate() {
        if source.relations[atom.relation as usize].kind == RelationKind::Weighted {
            sum = sum
                .checked_add(costs[i].ok_or(CheckError::Overflow)?)
                .filter(|&x| x != u32::MAX)
                .ok_or(CheckError::Overflow)?;
        }
    }
    for addend in &rule.addends {
        let n = match *addend {
            Addend::Literal(x) => x,
            Addend::BodyField { body_atom, column } => {
                let value = tuples[body_atom as usize][column as usize];
                match source.values.get(value as usize) {
                    Some(TypedValue::Integer(x)) if *x >= 0 && *x < i64::from(u32::MAX) => {
                        *x as u32
                    }
                    _ => return Err(CheckError::Contract(ContractError::Source)),
                }
            }
        };
        sum = sum
            .checked_add(n)
            .filter(|&x| x != u32::MAX)
            .ok_or(CheckError::Overflow)?;
    }
    Ok((head, rule.head.slots.len(), sum))
}

#[cfg(test)]
#[path = "../tests/unit/weighted.rs"]
mod tests;
