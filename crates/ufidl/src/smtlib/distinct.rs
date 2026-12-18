//! Decides a check whose integer variables range over small intervals and
//! whose unary functions are unknown, by a depth-first search over the
//! variables and the functions' table cells.
//!
//! Each variable and cell of [`Setup::distinct`] holds a mask of the
//! values still possible. After each decision, propagation narrows the
//! masks to a fixpoint on a trail: one-of domains narrow cells, cliques
//! clear a member's value from the others, and every other conjunct fails
//! when false. Propagation is incremental: an application is attached to
//! its cell, on the trail, once its argument is known; its one-of is
//! narrowed then and again only after a variable's mask changes; and only
//! slots newly fixed clear their value from the cliques reading them.
//!
//! An equality between two chains of injective functions is also refuted
//! while the chains' values are unknown. The key set K is the one clique of
//! domain variables; a function is injective on K when it has an
//! application on every key, each with a one-of over keys, all in one
//! clique, so it permutes the keys' values. Two such applications of one
//! function at distinct key values then differ, and so do the chains above
//! them.
//!
//! Decisions take the variables the conjuncts read, smallest mask first,
//! then the other variables, then the unknown cells the conjuncts read,
//! innermost first; values ascending. Once every conjunct holds, each
//! clique's remaining cells are completed by a matching and the rest take
//! their least value. The model is checked before it is returned. The
//! kernel never answers `unsat`: a search that ends without a model, or
//! passes its node cap, refuses.

use super::finite::{cell_of, Cell, Class, FiniteRefusal, OpKind, Setup, Shape, Truth, Work};
use super::finite::{NONE, NO_CELL};
use crate::contract::{Atom, CheckResult, CheckStats, FormulaSize, ModelCertificate, RefinementVc};
use crate::solver::SolveLimits;
use crate::verify::check_model;

/// Most nodes the search tries before it refuses.
const MAX_NODES: u32 = 1 << 12;
/// Nodes between deadline checks, from the first; a power of two.
const DEADLINE_NODES: u32 = 64;
/// Values a mask holds.
const VALUES: usize = 64;

/// A decision: its slot, the trail length before it, and the values still
/// to try.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Frame {
    untried: u64,
    slot: u32,
    trail: u32,
}
const _: () = assert!(size_of::<Frame>() == 16 && align_of::<Frame>() == 8);

/// A slot's mask before a narrowing.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
struct Saved {
    old: u64,
    slot: u32,
    _pad: u32,
}
const _: () = assert!(size_of::<Saved>() == 16 && align_of::<Saved>() == 8);

/// Decide `vc` by the search, or refuse it with the reason. The answer's
/// statistics count the nodes tried as `branches_explored`.
#[inline(never)]
pub(super) fn decide(
    vc: &RefinementVc,
    limits: SolveLimits,
    size: FormulaSize,
) -> Result<CheckResult, FiniteRefusal> {
    let (k, shape) = Setup::distinct(vc, size, limits.max_learned_bytes)?;
    let room = limits.max_learned_bytes.saturating_sub(k.charged);
    let mut search = Search::new(&k, &shape, room)?;
    let mut stats = CheckStats::default();
    match search.run(&mut stats, limits.deadline)? {
        false => Ok(CheckResult::BudgetExceeded { stats }),
        true => answer(vc, search.work.val.clone(), stats),
    }
}

/// The model `values`, once it satisfies `vc`.
fn answer(
    vc: &RefinementVc,
    values: Vec<i64>,
    stats: CheckStats,
) -> Result<CheckResult, FiniteRefusal> {
    let model = ModelCertificate::narrow(values);
    check_model(vc, &model).map_err(|_| FiniteRefusal::ModelRejected)?;
    Ok(CheckResult::Invalid { model, stats })
}

/// The search's state: a slot per domain variable, then one per cell.
struct Search<'k, 'a> {
    k: &'k Setup<'a>,
    shape: &'k Shape,
    work: Work,
    mask: Vec<u64>,
    /// The node in which each slot was last saved on the trail.
    saved_in: Vec<u32>,
    trail: Vec<Saved>,
    frames: Vec<Frame>,
    node: u32,
    /// Application terms in evaluation order, so arguments come first.
    apps: Vec<u32>,
    /// Domains of the variables the conjuncts read, then of the others.
    order: Vec<u32>,
    read_domains: usize,
    /// Per function: injective on the key set.
    injective: Vec<bool>,
    /// The domains of the key set.
    keys: Vec<u32>,
    /// Checks that are equalities of two applications of one injective
    /// function: check, left, right.
    chains: Vec<(u32, u32, u32)>,
    /// The members' slots of the clique being completed.
    slots: Vec<u32>,
    /// Per term: a variable's slot, an attached application's cell, or
    /// [`NONE`]; the next application attached to the same cell.
    slot_of: Vec<u32>,
    next_reader: Vec<u32>,
    /// Per slot: its variable, or the last application attached to it.
    first_reader: Vec<u32>,
    /// Slots fixed whose value is still to be cleared from their cliques.
    fixed: Vec<u32>,
    /// Counts the changes to variables' masks; per application the count
    /// its one-of was last narrowed at, and whether the one-of reads other
    /// terms, so that it is narrowed every pass. Were the count to wrap
    /// round to a stale value (far past the node cap's reach), a one-of
    /// would only be narrowed again, at no loss of exactness.
    version: u32,
    narrowed_at: Vec<u32>,
    every_pass: Vec<bool>,
}

/// The single value of `mask`, if it holds one.
fn single(mask: u64) -> Option<i64> {
    (mask.count_ones() == 1).then(|| i64::from(mask.trailing_zeros()))
}

/// The mask of value `v`, empty outside `[0, 64)`.
fn bit(v: i64) -> u64 {
    if (0..VALUES as i64).contains(&v) {
        1 << v
    } else {
        0
    }
}

impl<'k, 'a> Search<'k, 'a> {
    /// Size the search's workspace, refusing when it would pass `room`
    /// bytes.
    fn new(k: &'k Setup<'a>, shape: &'k Shape, room: u64) -> Result<Self, FiniteRefusal> {
        let n = k.class.len();
        let (domains, cells) = (k.domains.len(), k.cells.len());
        let slots = domains + cells;
        let apps = (0..n).filter(|&t| k.class[t] == Class::App).count();
        let functions = k.tables.len() as u64;
        // Per slot a mask, a stamp, a frame, a reader and a queue entry; the
        // trail saves each slot at most once per node on a branch, which
        // decides each slot at most once, with the root and the
        // completion, and attaches each application once; per term the
        // order, the clique slots, the key index, the slot, the next
        // reader and the narrowing count, and its flag; per application
        // its list and queue entries; one more frame and queue entry; per
        // function the injectivity flags.
        let per_slot = 8 + 4 + 4 + 4 + size_of::<Frame>() + (slots + 2) * size_of::<Saved>();
        let per_app = 4 + 4 + size_of::<Saved>();
        let bytes = slots as u64 * per_slot as u64
            + n as u64 * (6 * 4 + 1)
            + apps as u64 * per_app as u64
            + (size_of::<Frame>() + 4) as u64
            + functions * 16;
        if bytes > room {
            return Err(FiniteRefusal::Memory);
        }
        // Every value of `[0, fresh]`, with `fresh` at most 63.
        let full = u64::MAX >> (63 - shape.fresh);
        let mut mask = Vec::with_capacity(slots);
        for d in &k.domains {
            let items = &k.values[d.start as usize..(d.start + d.len) as usize];
            mask.push(items.iter().fold(0, |m, &(v, _)| m | bit(v)));
        }
        let work = Work::new(k);
        for cell in &work.cell_values {
            // A fixed entry is the cell's one value.
            match (cell.known, bit(cell.value)) {
                (false, _) => mask.push(full),
                (true, 0) => return Err(FiniteRefusal::DomainSize),
                (true, b) => mask.push(b),
            }
        }
        let read = |d: &u32| shape.cone[k.domains[*d as usize].var as usize] != NONE;
        let mut order: Vec<u32> = (0..domains as u32).collect();
        order.sort_by_key(|d| !read(d));
        let read_domains = order.iter().filter(|d| read(d)).count();
        let mut s = Search {
            k,
            shape,
            work,
            mask,
            saved_in: vec![NONE; slots],
            trail: Vec::with_capacity((slots + 2) * slots + apps),
            frames: Vec::with_capacity(slots + 1),
            node: 0,
            apps: k
                .steps
                .iter()
                .map(|s| s.term)
                .filter(|&t| k.class[t as usize] == Class::App)
                .collect(),
            order,
            read_domains,
            injective: vec![false; k.tables.len()],
            keys: Vec::new(),
            chains: Vec::new(),
            slots: Vec::with_capacity(n),
            slot_of: vec![NONE; n],
            next_reader: vec![NONE; n],
            first_reader: vec![NONE; slots],
            fixed: Vec::with_capacity(slots + apps + 1),
            version: 0,
            narrowed_at: vec![NONE; n],
            every_pass: vec![false; n],
        };
        for (d, dom) in k.domains.iter().enumerate() {
            (s.slot_of[dom.var as usize], s.first_reader[d]) = (d as u32, dom.var);
        }
        for t in 0..n {
            let (start, len) = shape.oneof[t];
            let terms = &shape.oneof_terms[start as usize..(start + len) as usize];
            s.every_pass[t] = terms.iter().any(|&u| s.domain(u).is_none());
        }
        s.fixed
            .extend((0..slots as u32).filter(|&x| s.mask[x as usize].count_ones() == 1));
        s.find_injective();
        Ok(s)
    }

    /// The domain of term `t`, if it is a domain variable.
    fn domain(&self, t: u32) -> Option<u32> {
        match self.k.class[t as usize] {
            Class::Domain(d) => Some(d),
            _ => None,
        }
    }

    /// The key set, the functions injective on it, and the checks the
    /// injectivity walk applies to.
    fn find_injective(&mut self) {
        let (k, shape) = (self.k, self.shape);
        let (n, group) = (k.class.len(), &shape.group);
        let mut candidates = shape.groups.iter().filter(|&&(start, len)| {
            shape.members[start as usize..(start + len) as usize]
                .iter()
                .all(|&t| self.domain(t).is_some())
        });
        let (Some(&(start, len)), None) = (candidates.next(), candidates.next()) else {
            return;
        };
        if len as usize > VALUES {
            return;
        }
        let keys = &shape.members[start as usize..(start + len) as usize];
        let mut index = vec![NONE; n];
        for (i, &t) in keys.iter().enumerate() {
            index[t as usize] = i as u32;
        }
        let all = u64::MAX >> (VALUES as u32 - len);
        // Per function: the keys with an application, and its clique.
        let mut covered = vec![0u64; k.tables.len()];
        let mut clique = vec![NONE; k.tables.len()];
        let mut sound = vec![true; k.tables.len()];
        for &t in &self.apps {
            let x = k.app_args(t)[0];
            let (i, f) = (index[x as usize], k.func[t as usize] as usize);
            if i == NONE {
                continue;
            }
            let (start, len) = shape.oneof[t as usize];
            let terms = &shape.oneof_terms[start as usize..(start + len) as usize];
            let g = group[t as usize];
            sound[f] &= len > 0
                && terms.iter().all(|&u| index[u as usize] != NONE)
                && g != NONE
                && (clique[f] == NONE || clique[f] == g);
            clique[f] = g;
            covered[f] |= 1 << i;
        }
        for f in 0..k.tables.len() {
            self.injective[f] = sound[f] && covered[f] == all;
        }
        self.keys = keys.iter().filter_map(|&t| self.domain(t)).collect();
        for (c, &(start, end)) in k.checks.iter().enumerate() {
            let op = k.ops[end as usize];
            if start != end || op.kind != OpKind::Atom {
                continue;
            }
            if let Atom::Eq { lhs, rhs } = k.atoms[op.arg as usize] {
                if self.same_injective(lhs, rhs) {
                    self.chains.push((c as u32, lhs, rhs));
                }
            }
        }
    }

    /// Whether `a` and `b` are applications of one injective function.
    fn same_injective(&self, a: u32, b: u32) -> bool {
        let k = self.k;
        let f = k.func[a as usize];
        k.class[a as usize] == Class::App
            && k.class[b as usize] == Class::App
            && f == k.func[b as usize]
            && self.injective[f as usize]
    }

    /// Narrow slot `s` to `mask & m`; false when that leaves no value.
    fn narrow(&mut self, s: u32, m: u64, changed: &mut bool) -> bool {
        let old = self.mask[s as usize];
        let new = old & m;
        if new == old {
            return true;
        }
        if self.saved_in[s as usize] != self.node {
            self.saved_in[s as usize] = self.node;
            self.trail.push(Saved {
                old,
                slot: s,
                _pad: 0,
            });
        }
        self.mask[s as usize] = new;
        *changed = true;
        if (s as usize) < self.k.domains.len() {
            self.version = self.version.wrapping_add(1);
        }
        if new.count_ones() == 1 {
            self.fixed.push(s);
        }
        new != 0
    }

    /// Undo the trail to length `len`, and forget the slots still queued.
    fn undo(&mut self, len: usize) {
        let slots = self.mask.len() as u32;
        for saved in self.trail.drain(len..).rev() {
            match saved.slot.checked_sub(slots) {
                // An attachment: detach the application from its cell.
                Some(t) => {
                    let cell = self.slot_of[t as usize];
                    self.first_reader[cell as usize] = saved.old as u32;
                    self.slot_of[t as usize] = NONE;
                }
                None => {
                    self.mask[saved.slot as usize] = saved.old;
                    self.saved_in[saved.slot as usize] = NONE;
                }
            }
        }
        self.fixed.clear();
    }

    /// Attach application `t` to cell slot `c`, on the trail: fail when a
    /// clique member already reads `c`, clear the values of the clique's
    /// fixed members from `c`, and queue `c` when it is fixed.
    fn attach(&mut self, t: u32, c: u32, changed: &mut bool) -> bool {
        let (shape, slots) = (self.shape, self.mask.len() as u32);
        self.trail.push(Saved {
            old: u64::from(self.first_reader[c as usize]),
            slot: slots + t,
            _pad: 0,
        });
        self.slot_of[t as usize] = c;
        self.next_reader[t as usize] = self.first_reader[c as usize];
        self.first_reader[c as usize] = t;
        if let Some(&(start, len)) = shape.groups.get(shape.group[t as usize] as usize) {
            for &m in &shape.members[start as usize..(start + len) as usize] {
                let o = self.slot_of[m as usize];
                if m != t && o == c {
                    // Two members that must differ read one cell.
                    return false;
                }
                if m != t && o != NONE {
                    if let Some(v) = single(self.mask[o as usize]) {
                        if !self.narrow(c, !bit(v), changed) {
                            return false;
                        }
                    }
                }
            }
        }
        if self.mask[c as usize].count_ones() == 1 {
            self.fixed.push(c);
        }
        true
    }

    /// Clear fixed slot `s`'s value from the other members of every clique
    /// whose member reads `s`.
    fn clear(&mut self, s: u32, changed: &mut bool) -> bool {
        let shape = self.shape;
        let v = single(self.mask[s as usize]).map_or(0, bit);
        let mut r = self.first_reader[s as usize];
        while r != NONE {
            if let Some(&(start, len)) = shape.groups.get(shape.group[r as usize] as usize) {
                for &m in &shape.members[start as usize..(start + len) as usize] {
                    let o = self.slot_of[m as usize];
                    if o != NONE && o != s && !self.narrow(o, !v, changed) {
                        return false;
                    }
                }
            }
            r = self.next_reader[r as usize];
        }
        true
    }

    /// The slot of the cell application `t` reads, if its argument is
    /// known; `Err` when the argument lies outside every table.
    fn cell_slot(&self, t: u32) -> Result<Option<u32>, ()> {
        let k = self.k;
        let w = &self.work;
        let table = k.tables[k.func[t as usize] as usize];
        match cell_of(table, k.app_args(t), &w.val, |a| w.known[a as usize]) {
            (_, false) => Ok(None),
            (Some(c), true) => Ok(Some((k.domains.len() + c) as u32)),
            (None, true) => Err(()),
        }
    }

    /// Every term's value from the masks.
    fn values(&mut self) {
        let k = self.k;
        let w = &mut self.work;
        for (d, dom) in k.domains.iter().enumerate() {
            let v = single(self.mask[d]);
            w.val[dom.var as usize] = v.unwrap_or(0);
            w.known[dom.var as usize] = v.is_some();
        }
        let first = k.domains.len();
        for (c, cell) in w.cell_values.iter_mut().enumerate() {
            *cell = match single(self.mask[first + c]) {
                Some(value) => Cell { value, known: true },
                None => NO_CELL,
            };
        }
        k.compute(&mut w.val, &mut w.known, &w.cell_values, &mut w.flags);
    }

    /// Narrow the masks to a fixpoint; false when a mask empties or a
    /// conjunct is false.
    fn propagate(&mut self) -> bool {
        let shape = self.shape;
        loop {
            self.values();
            let mut changed = false;
            for i in 0..self.apps.len() {
                let t = self.apps[i];
                let mut fresh = false;
                if self.slot_of[t as usize] == NONE {
                    match self.cell_slot(t) {
                        Ok(Some(c)) if self.attach(t, c, &mut changed) => fresh = true,
                        Ok(None) => continue,
                        _ => return false,
                    }
                }
                let (start, len) = shape.oneof[t as usize];
                let current = self.narrowed_at[t as usize] == self.version;
                if len == 0 || (current && !fresh && !self.every_pass[t as usize]) {
                    continue;
                }
                self.narrowed_at[t as usize] = self.version;
                let mut m = 0;
                for &u in &shape.oneof_terms[start as usize..(start + len) as usize] {
                    m |= match self.domain(u) {
                        Some(d) => self.mask[d as usize],
                        None if self.work.known[u as usize] => bit(self.work.val[u as usize]),
                        None => u64::MAX,
                    };
                }
                if !self.narrow(self.slot_of[t as usize], m, &mut changed) {
                    return false;
                }
            }
            while let Some(s) = self.fixed.pop() {
                if !self.clear(s, &mut changed) {
                    return false;
                }
            }
            if changed {
                continue;
            }
            return self.checks_hold();
        }
    }

    /// Whether no checked conjunct is false, by evaluation or by the
    /// injectivity walk.
    fn checks_hold(&mut self) -> bool {
        let k = self.k;
        let keys = self
            .keys
            .iter()
            .fold(0, |m, &d| m | single(self.mask[d as usize]).map_or(0, bit));
        let mut chains = self.chains.iter().peekable();
        for (c, &(start, end)) in k.checks.iter().enumerate() {
            let truth = k.run(&mut self.work, start, end);
            let chain = chains.next_if(|chain| chain.0 == c as u32);
            if truth == Truth::False {
                return false;
            }
            if let (Truth::Unknown, Some(&(_, a, b))) = (truth, chain) {
                if self.distinct(a, b, keys) {
                    return false;
                }
            }
        }
        true
    }

    /// Whether chains `a` and `b` of injective functions surely differ:
    /// stepping inward while both are unknown applications of one
    /// injective function, they reach two known, distinct values of the
    /// decided keys `keys`.
    fn distinct(&self, mut a: u32, mut b: u32, keys: u64) -> bool {
        let (k, w) = (self.k, &self.work);
        loop {
            if w.known[a as usize] && w.known[b as usize] {
                let (x, y) = (w.val[a as usize], w.val[b as usize]);
                return x != y && keys & bit(x) != 0 && keys & bit(y) != 0;
            }
            if !self.same_injective(a, b) {
                return false;
            }
            (a, b) = (k.app_args(a)[0], k.app_args(b)[0]);
        }
    }

    /// The next slot to decide, or `None` when every read term is decided.
    fn pick(&self) -> Option<u32> {
        for tier in [
            &self.order[..self.read_domains],
            &self.order[self.read_domains..],
        ] {
            let open = tier
                .iter()
                .filter(|&&d| self.mask[d as usize].count_ones() > 1);
            if let Some(&d) = open.min_by_key(|&&d| self.mask[d as usize].count_ones()) {
                return Some(d);
            }
        }
        self.apps
            .iter()
            .filter(|&&t| self.shape.cone[t as usize] != NONE)
            .map(|&t| self.slot_of[t as usize])
            .find(|&s| s != NONE && self.mask[s as usize].count_ones() > 1)
    }

    /// Complete every open cell an application reads: each clique's by a
    /// matching, the others by their least value; false when no matching
    /// covers a clique or the result is inconsistent.
    fn complete(&mut self) -> bool {
        let shape = self.shape;
        let mut changed = false;
        for &(start, len) in &shape.groups {
            let members = &shape.members[start as usize..(start + len) as usize];
            self.slots.clear();
            self.slots
                .extend(members.iter().map(|&m| self.slot_of[m as usize]));
            self.slots.retain(|&o| o != NONE);
            if !self.match_clique() {
                return false;
            }
            if !self.propagate() {
                return false;
            }
        }
        for i in 0..self.apps.len() {
            let s = self.slot_of[self.apps[i] as usize];
            if s != NONE {
                let m = self.mask[s as usize];
                if !self.narrow(s, m & m.wrapping_neg(), &mut changed) || !self.propagate() {
                    return false;
                }
            }
        }
        self.values();
        self.checks_hold() && self.work.known.iter().all(|&k| k)
    }

    /// Give the open slots in `self.slots` distinct values by augmenting
    /// paths over fixed arrays; false when no matching covers them.
    fn match_clique(&mut self) -> bool {
        let mut open = [0u32; VALUES];
        let mut masks = [0u64; VALUES];
        let mut count = 0;
        for &s in &self.slots {
            let m = self.mask[s as usize];
            if m.count_ones() > 1 {
                if count == VALUES {
                    return false;
                }
                (open[count], masks[count]) = (s, m);
                count += 1;
            }
        }
        // The open member holding each value, or `u8::MAX`.
        let mut mate = [u8::MAX; VALUES];
        let mut stack = [(0u8, 0u64); VALUES];
        let mut path = [0u8; VALUES];
        for root in 0..count {
            let (mut sp, mut seen) = (1, 0u64);
            stack[0] = (root as u8, masks[root]);
            let mut found = false;
            while sp > 0 && !found {
                let untried = stack[sp - 1].1;
                let next = untried & !seen;
                if next == 0 {
                    sp -= 1;
                    continue;
                }
                let v = next.trailing_zeros() as usize;
                stack[sp - 1].1 = untried & !(1 << v);
                seen |= 1 << v;
                path[sp - 1] = v as u8;
                match mate[v] {
                    u8::MAX => {
                        for i in 0..sp {
                            mate[path[i] as usize] = stack[i].0;
                        }
                        found = true;
                    }
                    holder => {
                        stack[sp] = (holder, masks[holder as usize]);
                        sp += 1;
                    }
                }
            }
            if !found {
                return false;
            }
        }
        let mut changed = false;
        for (v, &m) in mate.iter().enumerate() {
            if m != u8::MAX && !self.narrow(open[m as usize], 1 << v, &mut changed) {
                return false;
            }
        }
        true
    }

    /// Search to a model (true), or to the deadline (false); refuse when
    /// the search ends or passes its node cap.
    fn run(
        &mut self,
        stats: &mut CheckStats,
        deadline: Option<std::time::Instant>,
    ) -> Result<bool, FiniteRefusal> {
        if !self.propagate() {
            return Err(FiniteRefusal::Exhausted);
        }
        let mut nodes = 0u32;
        loop {
            match self.pick() {
                Some(slot) => self.frames.push(Frame {
                    untried: self.mask[slot as usize],
                    slot,
                    trail: self.trail.len() as u32,
                }),
                None => {
                    self.node = self.node.wrapping_add(1);
                    if self.complete() {
                        return Ok(true);
                    }
                }
            }
            // Try the next value of the innermost open decision.
            loop {
                let Some(frame) = self.frames.last().copied() else {
                    return Err(FiniteRefusal::Exhausted);
                };
                self.undo(frame.trail as usize);
                if frame.untried == 0 {
                    self.frames.pop();
                    continue;
                }
                let value = frame.untried & frame.untried.wrapping_neg();
                if let Some(top) = self.frames.last_mut() {
                    top.untried &= !value;
                }
                nodes += 1;
                stats.branches_explored = nodes;
                if nodes > MAX_NODES {
                    return Err(FiniteRefusal::Exhausted);
                }
                if nodes % DEADLINE_NODES == 1
                    && deadline.is_some_and(|d| std::time::Instant::now() >= d)
                {
                    return Ok(false);
                }
                self.node = self.node.wrapping_add(1);
                let mut changed = false;
                if self.narrow(frame.slot, value, &mut changed) && self.propagate() {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
