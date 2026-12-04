//! Separate relational min-plus evaluator for admitted weighted sources.
//!
//! Tuple keys have stable relation-local row ids and costs live in a parallel
//! column. Strict improvements enqueue the existing row id again, so every
//! changed weighted body position is eventually revisited.

use crate::pages::Pages;
use ergodis_contract::datalog::{AtomRef, Slot};
use ergodis_contract::rule_contract::Error;
use ergodis_contract::weighted::{self, AdmittedWeighted, RelationKind, WeightedResult};

const NONE: u32 = u32::MAX;
const MASKS: usize = 16;

#[derive(Clone, Copy, Debug)]
struct IndexShape {
    mask: u8,
    heads: usize,
    links: usize,
}

#[derive(Clone, Debug)]
pub struct WeightedPlan {
    source: AdmittedWeighted,
    row_capacity: u32,
    work_limit: u64,
    hash_slots: u32,
    tuple_offsets: Vec<usize>,
    tuple_strides: Vec<usize>,
    weighted_offsets: Vec<u32>,
    total_rows: u32,
    indexes: Vec<IndexShape>,
    index_lookup: Vec<[u16; MASKS]>,
    relation_indexes: Vec<Vec<u16>>,
    events_by_relation: Vec<Vec<(u16, u8)>>,
    binding_id: [u8; 32],
}

#[derive(Debug)]
pub struct WeightedWorkspace {
    tuples: Pages<u32>,
    costs: Pages<u32>,
    counts: Vec<u32>,
    hashes: Pages<u32>,
    links: Pages<u32>,
    buckets: Pages<u32>,
    queue: Pages<u32>,
    scheduled: Pages<u32>,
    queue_head: usize,
    queue_len: usize,
    binding_id: [u8; 32],
}

#[derive(Clone, Copy)]
#[repr(C, align(64))]
struct JoinFrame {
    links: usize,
    next: u32,
    row: u32,
    started: u32,
    bindings: [u32; 8],
}
const _: () =
    assert!(std::mem::size_of::<JoinFrame>() == 64 && std::mem::align_of::<JoinFrame>() == 64);

#[inline(always)]
fn join_order(body_len: usize, fixed_pos: u32) -> [usize; 4] {
    let mut order = [0usize; 4];
    if (fixed_pos as usize) < body_len {
        let fixed = fixed_pos as usize;
        order[0] = fixed;
        let mut cursor = 1usize;
        for pos in 0..body_len {
            if pos != fixed {
                order[cursor] = pos;
                cursor += 1;
            }
        }
    } else {
        for (slot, pos) in order.iter_mut().take(body_len).enumerate() {
            *pos = slot;
        }
    }
    order
}

impl WeightedPlan {
    /// The admitted source, for cold opt-in result encoding and certification.
    pub fn source(&self) -> &AdmittedWeighted {
        &self.source
    }

    /// Compile the bounded row stores and event queue for one admitted source.
    pub fn new(
        source: AdmittedWeighted,
        row_capacity: u32,
        work_limit: u64,
    ) -> Result<Self, Error> {
        if row_capacity == 0
            || work_limit == 0
            || source.domain == 0
            || source.domain > ergodis_contract::weighted::MAX_WEIGHTED_DOMAIN
        {
            return Err(Error::Budget);
        }
        let mut tuple_offsets = Vec::with_capacity(source.relations.len());
        let mut tuple_strides = Vec::with_capacity(source.relations.len());
        let mut weighted_offsets = Vec::with_capacity(source.relations.len());
        let mut tuple_len = 0usize;
        let mut total_rows = 0u32;
        for relation in &source.relations {
            let stride = usize::from(relation.key_arity);
            if stride == 0 || stride > 4 {
                return Err(Error::Source);
            }
            tuple_offsets.push(tuple_len);
            tuple_strides.push(stride);
            tuple_len = tuple_len
                .checked_add(
                    (row_capacity as usize)
                        .checked_mul(stride)
                        .ok_or(Error::Budget)?,
                )
                .ok_or(Error::Budget)?;
            weighted_offsets.push(total_rows);
            total_rows = total_rows.checked_add(row_capacity).ok_or(Error::Budget)?;
        }
        for rule in &source.rules {
            if rule.body.is_empty()
                || rule.body.len() > 4
                || rule.head.relation as usize >= source.relations.len()
                || source.relations[rule.head.relation as usize].kind != RelationKind::Weighted
                || rule.head.slots.len()
                    != usize::from(source.relations[rule.head.relation as usize].key_arity)
            {
                return Err(Error::Source);
            }
            if rule.variables > 8 {
                return Err(Error::Source);
            }
            for atom in std::iter::once(&rule.head).chain(rule.body.iter()) {
                if atom.relation as usize >= source.relations.len()
                    || atom.slots.len()
                        != usize::from(source.relations[atom.relation as usize].key_arity)
                {
                    return Err(Error::Source);
                }
                for slot in &atom.slots {
                    match *slot {
                        Slot::Constant(value) if value >= source.domain => {
                            return Err(Error::Source)
                        }
                        Slot::Variable(variable) if variable >= rule.variables || variable >= 8 => {
                            return Err(Error::Source)
                        }
                        _ => (),
                    }
                }
            }
        }
        let hash_slots = next_power_two(row_capacity.checked_mul(2).ok_or(Error::Budget)?)?;
        let mut index_lookup = vec![[u16::MAX; MASKS]; source.relations.len()];
        let mut relation_indexes = vec![Vec::new(); source.relations.len()];
        for rule in &source.rules {
            let body_len = rule.body.len();
            // Compile indexes for each event-first join order (`event_pos < body_len`
            // for weighted atoms, plus `NONE` for structural-only initial seeding).
            for event_pos in 0..=body_len {
                let fixed_pos = if event_pos < body_len {
                    if !weighted_kind(&source, &rule.body[event_pos]) {
                        continue;
                    }
                    event_pos as u32
                } else {
                    NONE
                };
                let order = join_order(body_len, fixed_pos);
                let mut vars = [false; 8];
                for &pos in &order[..body_len] {
                    let atom = &rule.body[pos];
                    if fixed_pos != pos as u32 {
                        let rel = atom.relation as usize;
                        let mut exact_mask = 0u8;
                        for (col, slot) in atom.slots.iter().enumerate() {
                            if matches!(*slot, Slot::Constant(_))
                                || matches!(*slot, Slot::Variable(v) if vars[v as usize])
                            {
                                exact_mask |= 1 << col;
                            }
                        }
                        add_index(
                            rel,
                            exact_mask as usize,
                            &mut index_lookup,
                            &mut relation_indexes,
                        )?;
                    }
                    mark_vars(atom, &mut vars);
                }
            }
        }
        for (relation, meta) in source.relations.iter().enumerate() {
            let full = (1usize << meta.key_arity) - 1;
            add_index(relation, full, &mut index_lookup, &mut relation_indexes)?;
        }
        let mut events_by_relation = vec![Vec::new(); source.relations.len()];
        for (rule_id, rule) in source.rules.iter().enumerate() {
            for (pos, atom) in rule.body.iter().enumerate() {
                if weighted_kind(&source, atom) {
                    events_by_relation[atom.relation as usize].push((
                        u16::try_from(rule_id).map_err(|_| Error::Budget)?,
                        pos as u8,
                    ));
                }
            }
        }
        let index_count = relation_indexes.iter().map(Vec::len).sum::<usize>();
        let mut indexes = vec![
            IndexShape {
                mask: 0,
                heads: 0,
                links: 0
            };
            index_count
        ];
        let mut head_base = 0usize;
        let mut link_base = 0usize;
        for (rel, masks) in relation_indexes.iter().enumerate() {
            for &index_id in masks {
                let mask = index_lookup[rel]
                    .iter()
                    .position(|&x| x == index_id)
                    .ok_or(Error::Source)? as u8;
                indexes[index_id as usize] = IndexShape {
                    mask,
                    heads: head_base,
                    links: link_base,
                };
                head_base = head_base
                    .checked_add(hash_slots as usize)
                    .ok_or(Error::Budget)?;
                link_base = link_base
                    .checked_add(row_capacity as usize)
                    .ok_or(Error::Budget)?;
            }
        }
        if source.tuples.len() != source.relations.len()
            || source.costs.len() != source.relations.len()
        {
            return Err(Error::Source);
        }
        for (i, relation) in source.relations.iter().enumerate() {
            let expected = source.tuples[i]
                .len()
                .is_multiple_of(usize::from(relation.key_arity));
            if !expected || (relation.kind == RelationKind::Weighted) != source.costs[i].is_some() {
                return Err(Error::Source);
            }
            if source.tuples[i].iter().any(|&value| value >= source.domain) {
                return Err(Error::Source);
            }
            if let Some(costs) = &source.costs[i] {
                if costs.len() != source.tuples[i].len() / usize::from(relation.key_arity)
                    || costs.contains(&u32::MAX)
                {
                    return Err(Error::Source);
                }
            }
        }
        // Bind source identity and compiled workspace geometry once, before
        // evaluation. Fixed-width chaining keeps this allocation-free.
        let mut binding = [0; 56];
        binding[..32].copy_from_slice(&source.source_id);
        binding[32..36].copy_from_slice(&row_capacity.to_le_bytes());
        binding[36..44].copy_from_slice(&(index_count as u64).to_le_bytes());
        binding[44..52].copy_from_slice(&(tuple_strides.len() as u64).to_le_bytes());
        let mut binding_id = weighted::weighted_identity(&binding[..52]);
        for (&offset, &stride) in tuple_offsets.iter().zip(&tuple_strides) {
            binding[..32].copy_from_slice(&binding_id);
            binding[32..40].copy_from_slice(&(offset as u64).to_le_bytes());
            binding[40..48].copy_from_slice(&(stride as u64).to_le_bytes());
            binding_id = weighted::weighted_identity(&binding[..48]);
        }
        Ok(Self {
            source,
            row_capacity,
            work_limit,
            hash_slots,
            tuple_offsets,
            tuple_strides,
            weighted_offsets,
            total_rows,
            indexes,
            index_lookup,
            relation_indexes,
            events_by_relation,
            binding_id,
        })
    }

    pub fn workspace(&self) -> Result<WeightedWorkspace, Error> {
        let tuple_len = self
            .tuple_offsets
            .last()
            .copied()
            .unwrap_or(0)
            .checked_add(
                self.tuple_strides
                    .last()
                    .copied()
                    .unwrap_or(0)
                    .checked_mul(self.row_capacity as usize)
                    .ok_or(Error::Budget)?,
            )
            .ok_or(Error::Budget)?;
        let hash_len = self
            .indexes
            .len()
            .checked_mul(self.hash_slots as usize)
            .ok_or(Error::Budget)?;
        let link_len = self
            .indexes
            .len()
            .checked_mul(self.row_capacity as usize)
            .ok_or(Error::Budget)?;
        let words = tuple_len
            .checked_add(
                (self.total_rows as usize)
                    .checked_mul(3)
                    .ok_or(Error::Budget)?,
            )
            .and_then(|n| n.checked_add(self.source.relations.len()))
            .and_then(|n| n.checked_add(hash_len))
            .and_then(|n| n.checked_add(link_len.checked_mul(2)?))
            .ok_or(Error::Budget)?;
        let bytes = u64::try_from(words)
            .map_err(|_| Error::Budget)?
            .checked_mul(4)
            .ok_or(Error::Budget)?;
        #[cfg(unix)]
        let workspace_limit = 1u64 << 34;
        #[cfg(not(unix))]
        let workspace_limit = 1u64 << 30;
        if bytes > workspace_limit {
            return Err(Error::Budget);
        }
        Ok(WeightedWorkspace {
            tuples: Pages::zeroed(tuple_len)?,
            costs: Pages::zeroed(self.total_rows as usize)?,
            counts: vec![0; self.source.relations.len()],
            hashes: Pages::zeroed(hash_len)?,
            links: Pages::zeroed(link_len)?,
            buckets: Pages::zeroed(link_len)?,
            queue: Pages::zeroed(self.total_rows as usize)?,
            scheduled: Pages::zeroed(self.total_rows as usize)?,
            queue_head: 0,
            queue_len: 0,
            binding_id: self.binding_id,
        })
    }

    /// Evaluate to closure. Result flattening is deliberately outside the event loop.
    pub fn evaluate(&self, workspace: &mut WeightedWorkspace) -> Result<WeightedResult, Error> {
        self.derive(workspace)?;
        self.readout(workspace)
    }

    fn derive(&self, workspace: &mut WeightedWorkspace) -> Result<(), Error> {
        if workspace.binding_id != self.binding_id {
            return Err(Error::Binding);
        }
        self.reset(workspace);
        for relation in 0..self.source.relations.len() {
            let stride = self.tuple_strides[relation];
            let facts = &self.source.tuples[relation];
            for (n, tuple) in facts.chunks_exact(stride).enumerate() {
                let cost = self.source.costs[relation].as_ref().map_or(0, |cs| cs[n]);
                self.relax(workspace, relation as u32, tuple, cost)?;
            }
        }
        let mut work = 0u64;
        // Structural-only rules have no weighted event capable of starting them.
        for (rule_id, rule) in self.source.rules.iter().enumerate() {
            if !rule
                .body
                .iter()
                .any(|a| self.source.relations[a.relation as usize].kind == RelationKind::Weighted)
            {
                self.run_rule(workspace, rule_id, NONE, NONE, &mut work)?;
            }
        }
        while workspace.queue_len != 0 {
            let row_id = self.dequeue(workspace);
            let relation = (row_id / self.row_capacity) as usize;
            let local = row_id % self.row_capacity;
            for &(rule_id, pos) in &self.events_by_relation[relation] {
                self.run_rule(workspace, rule_id as usize, pos as u32, local, &mut work)?;
            }
        }
        Ok(())
    }

    fn reset(&self, w: &mut WeightedWorkspace) {
        for (relation, indexes) in self.relation_indexes.iter().enumerate() {
            let old_count = w.counts[relation];
            let row_base = self.weighted_offsets[relation] as usize;
            for row in 0..old_count {
                w.scheduled[row_base + row as usize] = 0;
            }
            for &id in indexes {
                let shape = self.indexes[id as usize];
                for row in 0..old_count {
                    let bucket = w.buckets[shape.links + row as usize] as usize;
                    w.hashes[shape.heads + bucket] = 0;
                }
            }
        }
        w.counts.fill(0);
        w.queue_head = 0;
        w.queue_len = 0;
    }

    fn enqueue(&self, w: &mut WeightedWorkspace, row: u32) {
        let i = row as usize;
        if w.scheduled[i] == 0 {
            let tail = (w.queue_head + w.queue_len) % w.queue.len();
            w.queue[tail] = row;
            w.queue_len += 1;
            w.scheduled[i] = 1;
        }
    }

    fn dequeue(&self, w: &mut WeightedWorkspace) -> u32 {
        let row = w.queue[w.queue_head];
        w.queue_head = (w.queue_head + 1) % w.queue.len();
        w.queue_len -= 1;
        w.scheduled[row as usize] = 0;
        row
    }

    fn tuple_at<'a>(&self, w: &'a WeightedWorkspace, relation: usize, local: u32) -> &'a [u32] {
        let start = self.tuple_offsets[relation] + local as usize * self.tuple_strides[relation];
        &w.tuples[start..start + self.tuple_strides[relation]]
    }

    fn row_id(&self, relation: usize, local: u32) -> u32 {
        self.weighted_offsets[relation] + local
    }

    #[inline(always)]
    fn find(&self, w: &WeightedWorkspace, relation: usize, tuple: &[u32]) -> Option<u32> {
        let mask = (1usize << tuple.len()) - 1;
        let index_id = self.index_lookup[relation][mask];
        if index_id == u16::MAX {
            return None;
        }
        let shape = self.indexes[index_id as usize];
        let bucket = hash_key(projected_tuple(tuple, mask as u8, self.source.domain))
            & (self.hash_slots - 1);
        let mut entry = w.hashes[shape.heads + bucket as usize];
        while entry != 0 {
            let local = entry - 1;
            let stored = self.tuple_at(w, relation, local);
            let mut column = 0usize;
            let mut equal = true;
            while column < tuple.len() {
                if stored[column] != tuple[column] {
                    equal = false;
                    break;
                }
                column += 1;
            }
            if equal {
                return Some(local);
            }
            entry = w.links[shape.links + local as usize];
        }
        None
    }

    #[inline(always)]
    fn relax(
        &self,
        w: &mut WeightedWorkspace,
        relation: u32,
        tuple: &[u32],
        cost: u32,
    ) -> Result<(), Error> {
        let r = relation as usize;
        if cost == u32::MAX {
            return Err(Error::Source);
        }
        if let Some(local) = self.find(w, r, tuple) {
            let id = self.row_id(r, local) as usize;
            if cost < w.costs[id] {
                w.costs[id] = cost;
                self.enqueue(w, id as u32);
            }
            return Ok(());
        }
        let local = w.counts[r];
        if local >= self.row_capacity {
            return Err(Error::Budget);
        }
        let start = self.tuple_offsets[r] + local as usize * self.tuple_strides[r];
        for (col, &value) in tuple.iter().enumerate() {
            w.tuples[start + col] = value;
        }
        w.counts[r] += 1;
        for &index_id in &self.relation_indexes[r] {
            let shape = self.indexes[index_id as usize];
            let key = projected_tuple(tuple, shape.mask, self.source.domain);
            let bucket = hash_key(key) & (self.hash_slots - 1);
            let at = shape.heads + bucket as usize;
            w.links[shape.links + local as usize] = w.hashes[at];
            w.buckets[shape.links + local as usize] = bucket;
            w.hashes[at] = local + 1;
        }
        let id = self.row_id(r, local) as usize;
        w.costs[id] = cost;
        if self.source.relations[r].kind == RelationKind::Weighted {
            self.enqueue(w, id as u32);
        }
        Ok(())
    }

    #[inline(always)]
    fn run_rule(
        &self,
        w: &mut WeightedWorkspace,
        rule_id: usize,
        fixed_pos: u32,
        fixed_row: u32,
        work: &mut u64,
    ) -> Result<(), Error> {
        let rule = &self.source.rules[rule_id];
        let body_len = rule.body.len();
        let order = join_order(body_len, fixed_pos);
        let mut frames = [JoinFrame {
            links: 0,
            next: 0,
            row: 0,
            started: 0,
            bindings: [NONE; 8],
        }; 5];
        let mut body_rows = [0u32; 4];
        let mut depth = 0usize;
        while depth < body_len {
            let atom_pos = order[depth];
            let atom = &rule.body[atom_pos];
            let relation = atom.relation as usize;
            if frames[depth].started == 0 {
                frames[depth].started = 1;
                if fixed_pos == atom_pos as u32 {
                    frames[depth].next = if fixed_row < w.counts[relation] {
                        fixed_row + 1
                    } else {
                        0
                    };
                } else {
                    let parent = if depth == 0 {
                        [NONE; 8]
                    } else {
                        frames[depth - 1].bindings
                    };
                    let (mask, key) = query_key(atom, &parent, self.source.domain);
                    let index_id = self.index_lookup[relation][mask as usize];
                    if index_id == u16::MAX {
                        return Err(Error::Source);
                    }
                    let shape = self.indexes[index_id as usize];
                    let bucket = hash_key(key) & (self.hash_slots - 1);
                    frames[depth].links = shape.links;
                    frames[depth].next = w.hashes[shape.heads + bucket as usize];
                }
            }
            if frames[depth].next == 0 {
                if depth == 0 {
                    break;
                }
                frames[depth].started = 0;
                depth -= 1;
                continue;
            }
            let entry = frames[depth].next;
            let candidate = entry - 1;
            if fixed_pos == atom_pos as u32 {
                frames[depth].next = 0;
            } else {
                frames[depth].next = w.links[frames[depth].links + candidate as usize];
            }
            *work = work.checked_add(1).ok_or(Error::Budget)?;
            if *work > self.work_limit {
                return Err(Error::Budget);
            }
            let tuple = self.tuple_at(w, relation, candidate);
            let mut bindings = if depth == 0 {
                [NONE; 8]
            } else {
                frames[depth - 1].bindings
            };
            if !unify(atom, tuple, &mut bindings) {
                continue;
            }
            frames[depth].row = candidate;
            frames[depth].bindings = bindings;
            body_rows[atom_pos] = candidate;
            depth += 1;
            if depth < body_len {
                frames[depth].next = 0;
                frames[depth].started = 0;
            }
            if depth != body_len {
                continue;
            }
            *work = work.checked_add(1).ok_or(Error::Budget)?;
            if *work > self.work_limit {
                return Err(Error::Budget);
            }
            self.emit_match(w, rule, &body_rows, &frames[body_len - 1].bindings, work)?;
            depth -= 1;
        }
        Ok(())
    }

    fn emit_match(
        &self,
        w: &mut WeightedWorkspace,
        rule: &ergodis_contract::weighted::AdmittedWeightedRule,
        body_rows: &[u32; 4],
        bindings: &[u32; 8],
        _work: &mut u64,
    ) -> Result<(), Error> {
        let mut weighted_sum = 0u64;
        let mut body_refs: [&[u32]; 4] = [&[]; 4];
        for (i, atom) in rule.body.iter().enumerate() {
            let rel = atom.relation as usize;
            let tuple = self.tuple_at(w, rel, body_rows[i]);
            body_refs[i] = tuple;
            if self.source.relations[rel].kind == RelationKind::Weighted {
                let id = self.row_id(rel, body_rows[i]) as usize;
                weighted_sum = weighted_sum
                    .checked_add(u64::from(w.costs[id]))
                    .ok_or(Error::Source)?;
            }
        }
        let addend =
            weighted::matched_addend(rule, &self.source.values, &body_refs[..rule.body.len()])?;
        let sum = weighted_sum
            .checked_add(u64::from(addend))
            .ok_or(Error::Source)?;
        if sum >= u64::from(u32::MAX) {
            return Err(Error::Source);
        }
        let mut head = [0u32; 4];
        for (i, slot) in rule.head.slots.iter().enumerate() {
            head[i] = match *slot {
                Slot::Constant(c) => c,
                Slot::Variable(v) => bindings[v as usize],
            };
            if head[i] == NONE {
                return Err(Error::Source);
            }
        }
        self.relax(
            w,
            rule.head.relation,
            &head[..rule.head.slots.len()],
            sum as u32,
        )
    }

    fn readout(&self, w: &WeightedWorkspace) -> Result<WeightedResult, Error> {
        let mut tuple_len = 0usize;
        let mut row_len = 0usize;
        for (r, relation) in self.source.relations.iter().enumerate() {
            if relation.kind == RelationKind::Weighted {
                tuple_len = tuple_len
                    .checked_add(
                        (w.counts[r] as usize)
                            .checked_mul(self.tuple_strides[r])
                            .ok_or(Error::Budget)?,
                    )
                    .ok_or(Error::Budget)?;
                row_len = row_len
                    .checked_add(w.counts[r] as usize)
                    .ok_or(Error::Budget)?;
            }
        }
        let mut tuples = Vec::new();
        tuples
            .try_reserve_exact(tuple_len)
            .map_err(|_| Error::Budget)?;
        let mut costs = Vec::new();
        costs
            .try_reserve_exact(row_len)
            .map_err(|_| Error::Budget)?;
        let mut out = WeightedResult {
            relation_counts: vec![0; self.source.relations.len()],
            tuples,
            costs,
        };
        for r in 0..self.source.relations.len() {
            if self.source.relations[r].kind != RelationKind::Weighted {
                continue;
            }
            let mut rows = Vec::new();
            rows.try_reserve_exact(w.counts[r] as usize)
                .map_err(|_| Error::Budget)?;
            rows.extend(0..w.counts[r]);
            rows.sort_unstable_by(|&a, &b| self.tuple_at(w, r, a).cmp(self.tuple_at(w, r, b)));
            out.relation_counts[r] = rows.len() as u32;
            for local in rows {
                out.tuples.extend_from_slice(self.tuple_at(w, r, local));
                out.costs.push(w.costs[self.row_id(r, local) as usize]);
            }
        }
        Ok(out)
    }
}

fn unify(atom: &AtomRef, tuple: &[u32], bindings: &mut [u32; 8]) -> bool {
    for (slot, &value) in atom.slots.iter().zip(tuple) {
        match *slot {
            Slot::Constant(c) if c != value => return false,
            Slot::Variable(v) => {
                let bound = &mut bindings[v as usize];
                if *bound != NONE && *bound != value {
                    return false;
                }
                *bound = value;
            }
            _ => (),
        }
    }
    true
}

fn hash_key(key: u64) -> u32 {
    let mixed = key.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let spread = (mixed ^ (mixed >> 33)).wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    (spread >> 32) as u32
}

fn add_index(
    relation: usize,
    mask: usize,
    lookup: &mut [[u16; MASKS]],
    per_relation: &mut [Vec<u16>],
) -> Result<(), Error> {
    if lookup[relation][mask] != u16::MAX {
        return Ok(());
    }
    let id = per_relation.iter().map(Vec::len).sum::<usize>();
    let id = u16::try_from(id).map_err(|_| Error::Budget)?;
    lookup[relation][mask] = id;
    per_relation[relation].push(id);
    Ok(())
}

fn mark_vars(atom: &AtomRef, vars: &mut [bool; 8]) {
    for slot in &atom.slots {
        if let Slot::Variable(v) = *slot {
            vars[v as usize] = true;
        }
    }
}

fn weighted_kind(source: &AdmittedWeighted, atom: &AtomRef) -> bool {
    source.relations[atom.relation as usize].kind == RelationKind::Weighted
}

fn query_key(atom: &AtomRef, bindings: &[u32; 8], domain: u32) -> (u8, u64) {
    let mut mask = 0u8;
    let mut key = 0u64;
    for (column, slot) in atom.slots.iter().enumerate() {
        let value = match *slot {
            Slot::Constant(c) => Some(c),
            Slot::Variable(v) if bindings[v as usize] != NONE => Some(bindings[v as usize]),
            Slot::Variable(_) => None,
        };
        if let Some(value) = value {
            mask |= 1 << column;
            key = key * u64::from(domain) + u64::from(value);
        }
    }
    (mask, key)
}

fn projected_tuple(tuple: &[u32], mask: u8, domain: u32) -> u64 {
    let mut key = 0u64;
    for (column, &value) in tuple.iter().enumerate() {
        if mask & (1 << column) != 0 {
            key = key * u64::from(domain) + u64::from(value);
        }
    }
    key
}

fn next_power_two(value: u32) -> Result<u32, Error> {
    value.checked_next_power_of_two().ok_or(Error::Budget)
}

#[cfg(test)]
mod tests;
