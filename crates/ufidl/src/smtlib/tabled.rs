//! Decides a check whose functions are given by tables of ground entries and
//! whose free variables range over finite one-of-constants domains, by
//! evaluating the assertions in every case. Setup and evaluation are in
//! [`super::finite`]; the cases are enumerated without allocating, and a
//! case in which every conjunct holds is a model.
//!
//! When every case falsifies a conjunct, the refutation is a CDCL(T)
//! certificate in the search's own form. For each case, theory lemmas
//! (`Farkas` combinations with congruence steps) and `Trichotomy` splits
//! let unit propagation derive the case's false conjunct from the case's
//! domain items, and a learned clause excludes the case; the domain
//! disjunctions then conflict. An atom is made false by a lemma with the atom
//! as a premise, and true by a lemma with its negation as a premise, or, for
//! an equality, by a trichotomy split whose two strict sides are refuted.

use super::finite::{
    cell_of, literal, row_of, Class, FiniteRefusal, OpKind, Setup, Truth, Work, NONE,
};
use crate::cdcl::lemma_bytes;
use crate::cnf::{encode_vc, lit_not, AtomTable, Lit};
use crate::contract::{
    Atom, CheckResult, CheckStats, CongruenceStep, FarkasTerm, FormulaSize, ModelCertificate,
    RefinementVc, SplitKind, TheoryLemma, UnsatProof,
};
use crate::rat::ExactRat;
use crate::solver::SolveLimits;
use std::collections::HashSet;

/// Cases between deadline checks; a power of two.
const DEADLINE_CASES: u32 = 64;

/// Decide `vc` by enumeration, or refuse it with the reason. The answer's
/// statistics count the cases evaluated as `branches_explored` and the
/// certificate's congruence steps as `congruence_steps`.
#[inline(never)]
pub(super) fn decide(
    vc: &RefinementVc,
    limits: SolveLimits,
    size: FormulaSize,
) -> Result<CheckResult, FiniteRefusal> {
    let kernel = Setup::new(vc, size, limits.max_learned_bytes)?;
    let mut work = Work::new(&kernel);
    let mut stats = CheckStats::default();
    match kernel.enumerate(&mut work, &mut stats, limits.deadline) {
        Outcome::Refuted => {
            // The certificate is charged against what the workspace leaves.
            let room = limits.max_learned_bytes.saturating_sub(kernel.charged);
            let proof = Proof::new(&kernel, &mut work, room, limits.deadline);
            match proof.build(&mut stats) {
                Ok(proof) => Ok(CheckResult::Valid { proof, stats }),
                Err(Halt::Deadline) => Ok(CheckResult::BudgetExceeded { stats }),
                Err(Halt::Refused(r)) => Err(r),
            }
        }
        Outcome::Model => Ok(CheckResult::Invalid {
            model: ModelCertificate {
                values: work.val.clone(),
            },
            stats,
        }),
        Outcome::Deadline => Ok(CheckResult::BudgetExceeded { stats }),
        Outcome::Refused(r) => Err(r),
    }
}

enum Outcome {
    Refuted,
    Model,
    Deadline,
    Refused(FiniteRefusal),
}

impl Setup<'_> {
    /// Evaluate the cases in order until one has no false conjunct.
    fn enumerate(
        &self,
        work: &mut Work,
        stats: &mut CheckStats,
        deadline: Option<std::time::Instant>,
    ) -> Outcome {
        work.digits.fill(0);
        for case in 0..self.cases {
            if case % DEADLINE_CASES == 0 && passed(deadline) {
                return Outcome::Deadline;
            }
            stats.branches_explored = case + 1;
            self.evaluate(work);
            let mut found = NONE;
            let mut open = false;
            for (c, &(start, end)) in self.checks.iter().enumerate() {
                match self.run(work, start, end) {
                    Truth::False => {
                        found = c as u32;
                        break;
                    }
                    Truth::Unknown => open = true,
                    Truth::True => {}
                }
            }
            work.refuting[case as usize] = found;
            if found == NONE {
                // Terms nothing determines hold 0; a conjunct reading one
                // is open, and so is a computed term reading one.
                let computed = self.steps.iter().all(|s| work.known[s.term as usize]);
                if !open && computed {
                    return Outcome::Model;
                }
                let flags = work.flags;
                return Outcome::Refused(if flags.overflow {
                    FiniteRefusal::Overflow
                } else if flags.outside {
                    FiniteRefusal::OutsideTable
                } else {
                    FiniteRefusal::Undetermined
                });
            }
            self.advance(work);
        }
        Outcome::Refuted
    }

    /// Move to the next case: the last domain changes fastest.
    fn advance(&self, work: &mut Work) {
        for (d, dom) in self.domains.iter().enumerate().rev() {
            work.digits[d] += 1;
            if work.digits[d] < dom.len {
                return;
            }
            work.digits[d] = 0;
        }
    }
}

fn passed(deadline: Option<std::time::Instant>) -> bool {
    deadline.is_some_and(|d| std::time::Instant::now() >= d)
}

/// Which bound of a term's value a Farkas row gives: `t <= v` or `t >= v`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Upper,
    Lower,
}

/// A theory lemma under construction.
#[derive(Default)]
struct Lemma {
    premises: Vec<Atom>,
    congruences: Vec<CongruenceStep>,
    terms: Vec<FarkasTerm>,
}

/// Why building a refutation stopped.
enum Halt {
    /// Refused, with the memory reason when the certificate would pass the
    /// budget: the search may still fit what remains.
    Refused(FiniteRefusal),
    /// The deadline passed.
    Deadline,
}

impl From<FiniteRefusal> for Halt {
    fn from(r: FiniteRefusal) -> Self {
        Halt::Refused(r)
    }
}

/// Builds the refutation, case by case.
struct Proof<'k, 'a> {
    k: &'k Setup<'a>,
    work: &'k mut Work,
    lemmas: Vec<TheoryLemma>,
    splits: Vec<SplitKind>,
    split_seen: HashSet<(u32, u32)>,
    /// The case in which each term's equalities and conditions were last
    /// established.
    done: Vec<u32>,
    case: u32,
    pending: Vec<u32>,
    bounds: Vec<(u32, Side, i64)>,
    /// Operations of a false conjunct still to refute.
    todo: Vec<u32>,
    /// The buffers each lemma is built in.
    lemma: Lemma,
    /// Estimated bytes of the certificate so far, and the most it may take.
    bytes: u64,
    room: u64,
    deadline: Option<std::time::Instant>,
    steps: u32,
}

impl<'k, 'a> Proof<'k, 'a> {
    fn new(
        k: &'k Setup<'a>,
        work: &'k mut Work,
        room: u64,
        deadline: Option<std::time::Instant>,
    ) -> Self {
        Self {
            k,
            work,
            lemmas: Vec::new(),
            splits: Vec::new(),
            split_seen: HashSet::new(),
            done: vec![NONE; k.class.len()],
            case: 0,
            pending: Vec::new(),
            bounds: Vec::new(),
            todo: Vec::new(),
            lemma: Lemma::default(),
            bytes: 0,
            room,
            deadline,
            steps: 0,
        }
    }

    /// Charge `bytes` more to the certificate.
    fn charge(&mut self, bytes: usize) -> Result<(), Halt> {
        self.bytes += bytes as u64;
        if self.bytes > self.room {
            return Err(Halt::Refused(FiniteRefusal::Memory));
        }
        Ok(())
    }

    fn build(mut self, stats: &mut CheckStats) -> Result<UnsatProof, Halt> {
        let k = self.k;
        // The literal of each domain item, from the clause of its domain.
        let mut table = AtomTable::new();
        let mut unit = 0usize;
        let mut domain_clause = vec![usize::MAX; k.domains.len()];
        let clauses = encode_vc(k.vc, &mut table, |_, range| {
            if let Some(d) = k.domains.iter().position(|d| d.unit as usize == unit) {
                domain_clause[d] = range.end - 1;
            }
            unit += 1;
        });
        let items: Vec<&[Lit]> = domain_clause
            .iter()
            .map(|&c| clauses.get(c).map_or(&[][..], Vec::as_slice))
            .collect();
        let mut rup = Vec::new();
        self.work.digits.fill(0);
        let last = k.domains.len();
        for case in 0..k.cases {
            if case % DEADLINE_CASES == 0 && passed(self.deadline) {
                return Err(Halt::Deadline);
            }
            self.case = case;
            self.k.evaluate(self.work);
            self.refute_check(self.work.refuting[case as usize])?;
            while let Some(t) = self.pending.pop() {
                self.establish(t)?;
            }
            // Exclude the case, then each prefix whose last item it ends.
            let digits = &self.work.digits;
            let clause = |n: usize| -> Vec<Lit> {
                (0..n)
                    .map(|d| lit_not(items[d][digits[d] as usize]))
                    .collect()
            };
            let before = rup.len();
            rup.push(clause(last));
            for d in (1..last).rev() {
                if digits[d] + 1 < k.domains[d].len {
                    break;
                }
                rup.push(clause(d));
            }
            let added = rup[before..]
                .iter()
                .map(|c| size_of_val(c.as_slice()) + 2 * size_of::<Vec<Lit>>())
                .sum();
            self.charge(added)?;
            self.k.advance(self.work);
        }
        rup.push(Vec::new());
        stats.congruence_steps = self.steps;
        Ok(UnsatProof::CdclTheory {
            lemmas: self.lemmas,
            splits: self.splits,
            rup_clauses: rup,
        })
    }

    /// Refute check `c`'s conjunct, false in this case.
    fn refute_check(&mut self, c: u32) -> Result<(), Halt> {
        let k = self.k;
        let mut todo = std::mem::take(&mut self.todo);
        todo.push(k.checks[c as usize].1);
        while let Some(end) = todo.pop() {
            let op = k.ops[end as usize];
            match op.kind {
                OpKind::Atom => {
                    let atom = k.atoms[op.arg as usize].clone();
                    self.make_false(atom)?;
                }
                OpKind::And | OpKind::Or => {
                    // The children end just before each other's start.
                    let mut child = end - 1;
                    for _ in 0..op.arg {
                        let start = k.ops[child as usize].start;
                        let v = k.run(self.work, start, child);
                        if op.kind == OpKind::Or || v == Truth::False {
                            todo.push(child);
                            if op.kind == OpKind::And {
                                break;
                            }
                        }
                        child = start.wrapping_sub(1);
                    }
                }
                // A false constant needs no lemma: its clause is empty.
                OpKind::Const => {}
            }
        }
        self.todo = todo;
        Ok(())
    }

    /// Make `atom`, false in this case, false by propagation.
    fn make_false(&mut self, atom: Atom) -> Result<(), Halt> {
        let val = &self.work.val;
        match atom {
            Atom::Neq { lhs, rhs } => self.make_equal(lhs, rhs),
            Atom::Eq { lhs, rhs } => {
                let (a, b) = if val[lhs as usize] > val[rhs as usize] {
                    (lhs, rhs)
                } else {
                    (rhs, lhs)
                };
                let row = vec![(a, 1), (b, -1)];
                self.refute(atom, row, 0)
            }
            atom => {
                let (row, bound) = row_of(&atom).expect("an inequality has a row");
                self.refute(atom, row, bound)
            }
        }
    }

    /// A lemma refuting `premise`, read as `row <= bound`, from the values
    /// of the row's terms.
    fn refute(&mut self, premise: Atom, row: Vec<(u32, i64)>, bound: i64) -> Result<(), Halt> {
        let mut lemma = std::mem::take(&mut self.lemma);
        lemma.premises.clear();
        lemma.congruences.clear();
        for &(t, c) in &row {
            let side = if c > 0 { Side::Lower } else { Side::Upper };
            self.bounds
                .push((t, side, c.checked_abs().ok_or(FiniteRefusal::Overflow)?));
        }
        lemma.premises.push(premise);
        lemma.terms.push(FarkasTerm {
            terms: row,
            bound,
            multiplier: ExactRat::ONE,
        });
        self.fill(&mut lemma)?;
        self.steps = self.steps.saturating_add(lemma.congruences.len() as u32);
        // Copied out at their exact lengths, so the buffers keep their
        // capacity for the next lemma and no lemma grows a vector.
        let built = TheoryLemma {
            premises: lemma.premises.clone(),
            proof: UnsatProof::Farkas {
                congruences: lemma.congruences.clone(),
                terms: lemma.terms.drain(..).collect(),
            },
        };
        self.lemma = lemma;
        self.charge(lemma_bytes(&built))?;
        self.lemmas.push(built);
        Ok(())
    }

    /// Make `a = b`, true in this case, true by propagation: a trichotomy
    /// split whose strict sides are refuted.
    fn make_equal(&mut self, a: u32, b: u32) -> Result<(), Halt> {
        if self.split_seen.insert((a, b)) {
            self.charge(2 * size_of::<SplitKind>())?;
            self.splits.push(SplitKind::Trichotomy { lhs: a, rhs: b });
        }
        for (x, y) in [(a, b), (b, a)] {
            let atom = Atom::DiffLe {
                lhs: x,
                rhs: y,
                bound: -1,
            };
            let (row, bound) = row_of(&atom).expect("an inequality has a row");
            self.refute(atom, row, bound)?;
        }
        Ok(())
    }

    /// Add to `lemma` the rows bounding each term in `self.bounds` by its
    /// value, scaled by its multiplier, with the premises they need.
    fn fill(&mut self, lemma: &mut Lemma) -> Result<(), Halt> {
        let k = self.k;
        while let Some((t, side, m)) = self.bounds.pop() {
            if t == 0 {
                continue;
            }
            let value = self.work.val[t as usize];
            match k.class[t as usize] {
                Class::Fixed { zero, .. } => self.fixed(lemma, t, value, zero, side, m)?,
                Class::Domain(d) => {
                    let dom = k.domains[d as usize];
                    let zero = k.values[(dom.start + self.work.digits[d as usize]) as usize].1;
                    self.fixed(lemma, t, value, zero, side, m)?;
                }
                Class::App => {
                    let e = self.entry(t);
                    if e != t {
                        let terms = match side {
                            Side::Upper => vec![(t, 1), (e, -1)],
                            Side::Lower => vec![(e, 1), (t, -1)],
                        };
                        lemma.terms.push(FarkasTerm {
                            terms,
                            bound: 0,
                            multiplier: ExactRat::from_i64(m),
                        });
                        lemma.congruences.push(CongruenceStep { lhs: t, rhs: e });
                        for (a, b) in self.argument_pairs(t, e) {
                            if a != b {
                                lemma.premises.push(Atom::Eq { lhs: a, rhs: b });
                            }
                        }
                    }
                    self.bounds.push((e, side, m));
                    self.require(t);
                }
                Class::Defined(d) => self.defined(lemma, d, t, side, m)?,
                Class::Guarded(g) => {
                    let g = k.guards[g as usize];
                    let w = &mut *self.work;
                    let d = match k.probe_value(g.cond, &w.val, &w.known, &mut w.flags) {
                        Truth::True => g.then,
                        Truth::False | Truth::Unknown => g.other,
                    };
                    self.defined(lemma, d, t, side, m)?;
                    self.require(t);
                }
                Class::Unknown => unreachable!("a refuting conjunct reads determined terms"),
            }
        }
        Ok(())
    }

    /// The rows bounding fixed term `t` at `value`.
    fn fixed(
        &mut self,
        lemma: &mut Lemma,
        t: u32,
        value: i64,
        zero: bool,
        side: Side,
        m: i64,
    ) -> Result<(), Halt> {
        let (premise, terms, bound) = match (zero, side) {
            (true, Side::Upper) => (Atom::Eq { lhs: t, rhs: 0 }, vec![(t, 1)], 0),
            (true, Side::Lower) => (Atom::Eq { lhs: t, rhs: 0 }, vec![(t, -1)], 0),
            (false, Side::Upper) => (
                Atom::DiffLe {
                    lhs: t,
                    rhs: 0,
                    bound: value,
                },
                vec![(t, 1)],
                value,
            ),
            (false, Side::Lower) => {
                let bound = value.checked_neg().ok_or(FiniteRefusal::Overflow)?;
                (
                    Atom::DiffLe {
                        lhs: 0,
                        rhs: t,
                        bound,
                    },
                    vec![(t, -1)],
                    bound,
                )
            }
        };
        lemma.premises.push(premise);
        lemma.terms.push(FarkasTerm {
            terms,
            bound,
            multiplier: ExactRat::from_i64(m),
        });
        Ok(())
    }

    /// The row of definition `d` bounding `t` on `side`, and the bounds of
    /// the terms it reads.
    fn defined(
        &mut self,
        lemma: &mut Lemma,
        d: u32,
        t: u32,
        side: Side,
        m: i64,
    ) -> Result<(), Halt> {
        let (up, down) = &self.k.definition_rows[d as usize];
        let r = match side {
            Side::Upper => up,
            Side::Lower => down,
        };
        for &(s, c) in &r.terms {
            if s != t {
                let side = if c > 0 { Side::Lower } else { Side::Upper };
                let scaled = c
                    .checked_abs()
                    .and_then(|c| c.checked_mul(m))
                    .ok_or(FiniteRefusal::Overflow)?;
                self.bounds.push((s, side, scaled));
            }
        }
        lemma.premises.push(r.atom.clone());
        lemma.terms.push(FarkasTerm {
            terms: r.terms.clone(),
            bound: r.bound,
            multiplier: ExactRat::from_i64(m),
        });
        Ok(())
    }

    /// The table entry application `t` reads in this case.
    fn entry(&self, t: u32) -> u32 {
        let k = self.k;
        let table = k.tables[k.func[t as usize] as usize];
        match k.class[t as usize] {
            Class::Fixed { .. } => t,
            _ => cell_of(table, k.app_args(t), &self.work.val, |_| true)
                .0
                .map_or(NONE, |c| k.cells[c]),
        }
    }

    /// The argument pairs of applications `t` and `e`.
    fn argument_pairs(&self, t: u32, e: u32) -> impl Iterator<Item = (u32, u32)> + use<'a> {
        let k = self.k;
        k.app_args(t)
            .iter()
            .copied()
            .zip(k.app_args(e).iter().copied())
    }

    /// Queue `t`'s argument equalities or condition for this case.
    fn require(&mut self, t: u32) {
        if self.done[t as usize] != self.case {
            self.done[t as usize] = self.case;
            self.pending.push(t);
        }
    }

    /// Establish what term `t`'s value facts rely on: the equality of each
    /// argument with its table entry's, or the truth of its condition.
    fn establish(&mut self, t: u32) -> Result<(), Halt> {
        let k = self.k;
        match k.class[t as usize] {
            Class::App => {
                let e = self.entry(t);
                for (a, b) in self.argument_pairs(t, e) {
                    if a != b && !self.input_equal(a, b) {
                        self.make_equal(a, b)?;
                    }
                }
            }
            Class::Guarded(g) => {
                let cond = k.guards[g as usize].cond;
                let atom = &k.atoms[cond as usize];
                let w = &mut *self.work;
                let holds = k.probe_value(cond, &w.val, &w.known, &mut w.flags) == Truth::True;
                self.make_false(literal(atom, holds))?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Whether `a = b` is an input atom true in this case: a term fixed or
    /// equated to 0 by `t = 0`.
    fn input_equal(&self, a: u32, b: u32) -> bool {
        let k = self.k;
        let zero = |t: u32| match k.class[t as usize] {
            Class::Fixed { zero, .. } => zero,
            Class::Domain(d) => {
                let dom = k.domains[d as usize];
                k.values[(dom.start + self.work.digits[d as usize]) as usize].1
            }
            _ => false,
        };
        (b == 0 && zero(a)) || (a == 0 && zero(b))
    }
}

#[cfg(test)]
mod tests;
