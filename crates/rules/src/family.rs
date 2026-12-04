//! Post-model extraction of bounded complete minimal base-fact supports.
use ergodis_contract::{
    datalog::Admitted,
    family::{self, Certificate, Error, Node, Set},
};
use ergodis_verify::derivation::Matches;

/// All pools are reserved before entering the iterative fixed-point pass.
pub struct Workspace {
    nodes: Vec<Node>,
    ids: Vec<u32>,
    next: Vec<u32>,
    node_round: Vec<u32>,
    heads: Vec<u32>,
    prev_changed: Vec<u32>,
    curr_changed: Vec<u32>,
    node_limit: usize,
    id_limit: usize,
    products: u64,
    rounds: u32,
    choices: Box<[[u32; family::MAX_FAMILY]; 4]>,
    old: Box<[u32; family::MAX_FAMILY]>,
}
impl Workspace {
    pub fn new(tuples: usize) -> Result<Self, Error> {
        if tuples > family::MAX_NODES {
            return Err(Error::Bound);
        }
        let node_limit = tuples
            .max(1)
            .saturating_mul(family::MAX_FAMILY)
            .saturating_mul(2)
            .min(family::MAX_NODES);
        let id_limit = node_limit
            .saturating_mul(family::MAX_WIDTH)
            .min(family::MAX_IDS);
        Ok(Self {
            nodes: Vec::with_capacity(node_limit),
            ids: Vec::with_capacity(id_limit),
            next: Vec::with_capacity(node_limit),
            node_round: Vec::with_capacity(node_limit),
            heads: vec![0; tuples],
            prev_changed: vec![0; tuples],
            curr_changed: vec![0; tuples],
            node_limit,
            id_limit,
            products: 0,
            rounds: 0,
            choices: Box::new([[0; family::MAX_FAMILY]; 4]),
            old: Box::new([0; family::MAX_FAMILY]),
        })
    }

    /// Number of semi-naive rounds executed by the most recent [`Workspace::derive`].
    pub fn rounds(&self) -> u32 {
        self.rounds
    }

    /// Bytes reserved by the workspace's presized pools.
    pub fn reserved_bytes(&self) -> usize {
        self.nodes.capacity() * size_of::<Node>()
            + self.ids.capacity() * size_of::<u32>()
            + self.next.capacity() * size_of::<u32>()
            + self.node_round.capacity() * size_of::<u32>()
            + (self.heads.capacity() + self.prev_changed.capacity() + self.curr_changed.capacity())
                * size_of::<u32>()
            + size_of::<[[u32; family::MAX_FAMILY]; 4]>()
            + size_of::<[u32; family::MAX_FAMILY]>()
    }

    #[inline(always)]
    fn support(&self, reference: u32) -> &[u32] {
        let node = &self.nodes[(reference - 1) as usize];
        &self.ids[node.start as usize..(node.start + node.length) as usize]
    }
    #[inline(always)]
    fn insert(
        &mut self,
        head: u32,
        rule: u32,
        premises: [u32; 4],
        support: &[u32],
        round: u32,
    ) -> Result<bool, Error> {
        let mut count = 0;
        let mut reference = self.heads[head as usize];
        while reference != 0 {
            if count == self.old.len() {
                return Err(Error::Bound);
            }
            self.old[count] = reference;
            count += 1;
            reference = self.next[(reference - 1) as usize];
        }
        if family::absorbed(
            &support,
            self.old[..count].iter().map(|&r| self.support(r)),
            |a, b| family::subset(a, b),
        ) {
            return Ok(false);
        }
        if self.nodes.len() == self.node_limit || self.ids.len() + support.len() > self.id_limit {
            return Err(Error::Bound);
        }
        let mut first = 0;
        let mut kept = 0;
        for i in 0..count {
            let reference = self.old[i];
            if !family::subset(support, self.support(reference)) {
                self.next[(reference - 1) as usize] = first;
                first = reference;
                kept += 1;
            }
        }
        if kept == family::MAX_FAMILY {
            return Err(Error::Bound);
        }
        let start = self.ids.len() as u32;
        for &id in support {
            self.ids.push(id);
        }
        self.nodes.push(Node {
            head,
            rule,
            premises,
            start,
            length: support.len() as u32,
        });
        self.next.push(first);
        self.node_round.push(round);
        self.heads[head as usize] = self.nodes.len() as u32;
        self.curr_changed[head as usize] = round;
        Ok(true)
    }
    /// Repeated execution uses only presized pools. Proof nodes that a smaller
    /// support supersedes remain available to earlier derivations' descendants.
    pub fn derive(&mut self, admitted: &Admitted, matches: &Matches<'_>) -> Result<u64, Error> {
        if matches.count() != self.heads.len()
            || admitted.fact_count() as usize != admitted.facts().len()
        {
            return Err(Error::Binding);
        }
        self.nodes.clear();
        self.ids.clear();
        self.next.clear();
        self.node_round.clear();
        self.heads.fill(0);
        self.prev_changed.fill(0);
        self.curr_changed.fill(0);
        self.products = 0;
        self.rounds = 0;
        let mut round = 1u32;
        for fact in admitted.facts() {
            let head = matches
                .locate(fact.relation, admitted.tuple(fact))
                .ok_or(Error::Incomplete)?;
            self.insert(
                head,
                family::BASE,
                [fact.index + 1, 0, 0, 0],
                &[fact.index + 1],
                round,
            )?;
        }
        std::mem::swap(&mut self.prev_changed, &mut self.curr_changed);
        loop {
            let prev_round = round;
            round += 1;
            self.rounds += 1;
            let mut changed = false;
            let mut failure = None;
            matches
                .visit(|rule, head, tuples| {
                    let result = (|| {
                        let body = admitted.rules()[rule as usize].body.len();
                        let mut any_new = false;
                        for &tuple in &tuples[..body] {
                            any_new |= self.prev_changed[tuple as usize] == prev_round;
                        }
                        if !any_new {
                            return Ok(());
                        }
                        // Partition each premise's active supports into new
                        // (`node_round == prev_round`) at `[0..new_counts[i]]`
                        // and older (`node_round < prev_round`) at
                        // `[new_counts[i]..counts[i]]`. Supports inserted
                        // earlier in this round (`node_round == round`) are
                        // deferred to the next round.
                        let mut counts = [0usize; 4];
                        let mut new_counts = [0usize; 4];
                        for i in 0..body {
                            let mut reference = self.heads[tuples[i] as usize];
                            while reference != 0 {
                                let born = self.node_round[(reference - 1) as usize];
                                if born <= prev_round {
                                    if counts[i] == family::MAX_FAMILY {
                                        return Err(Error::Bound);
                                    }
                                    let idx = counts[i];
                                    self.choices[i][idx] = reference;
                                    counts[i] += 1;
                                    if born == prev_round {
                                        self.choices[i].swap(idx, new_counts[i]);
                                        new_counts[i] += 1;
                                    }
                                }
                                reference = self.next[(reference - 1) as usize];
                            }
                            if counts[i] == 0 {
                                return Ok(());
                            }
                        }
                        // Semi-naive decomposition: `pivot` is the first body
                        // position using a support born in `prev_round`.
                        for pivot in 0..body {
                            if new_counts[pivot] == 0 {
                                continue;
                            }
                            let mut starts = [0usize; 4];
                            let mut ends = [0usize; 4];
                            let mut empty = false;
                            for i in 0..body {
                                if i < pivot {
                                    starts[i] = new_counts[i];
                                    ends[i] = counts[i];
                                } else if i == pivot {
                                    starts[i] = 0;
                                    ends[i] = new_counts[i];
                                } else {
                                    starts[i] = 0;
                                    ends[i] = counts[i];
                                }
                                empty |= starts[i] == ends[i];
                            }
                            if empty {
                                continue;
                            }
                            let mut cursor = starts;
                            loop {
                                self.products += 1;
                                if self.products > family::MAX_PRODUCTS {
                                    return Err(Error::Bound);
                                }
                                let mut set = Set::default();
                                let mut premises = [0; 4];
                                for i in 0..body {
                                    premises[i] = self.choices[i][cursor[i]];
                                    set.extend(self.support(premises[i]))?;
                                }
                                changed |=
                                    self.insert(head, rule, premises, set.as_slice(), round)?;
                                let mut i = body;
                                loop {
                                    if i == 0 {
                                        break;
                                    }
                                    i -= 1;
                                    cursor[i] += 1;
                                    if cursor[i] < ends[i] {
                                        break;
                                    }
                                    cursor[i] = starts[i];
                                    if i == 0 {
                                        break;
                                    }
                                }
                                if i == 0 && cursor[0] == starts[0] {
                                    break;
                                }
                            }
                        }
                        Ok(())
                    })();
                    if let Err(error) = result {
                        failure = Some(error);
                        true
                    } else {
                        false
                    }
                })
                .map_err(|_| Error::Incomplete)?;
            if let Some(error) = failure {
                return Err(error);
            }
            if !changed {
                break;
            }
            std::mem::swap(&mut self.prev_changed, &mut self.curr_changed);
        }
        Ok(self.products)
    }
    /// Cold readout; the iterative pass has already completed.
    pub fn certificate(&self, source_id: [u8; 32]) -> Certificate {
        let mut members = Vec::with_capacity(self.nodes.len());
        for &head in &self.heads {
            let mut reference = head;
            while reference != 0 {
                members.push(reference);
                reference = self.next[(reference - 1) as usize];
            }
        }
        members.sort_unstable_by(|&a, &b| {
            self.nodes[(a - 1) as usize]
                .head
                .cmp(&self.nodes[(b - 1) as usize].head)
                .then_with(|| self.support(a).cmp(self.support(b)))
        });
        Certificate {
            schema: family::SCHEMA.to_owned(),
            source_id,
            nodes: self.nodes.clone(),
            ids: self.ids.clone(),
            members,
        }
    }
}
