//! Finite weighted rule compilation and certificate production.
//!
//! A prepared program retains its admitted source and grounding. Evaluation is
//! sparse synchronous polynomial iteration; the separate verifier re-grounds the
//! source and uses semi-naive replay. A least cost that reaches `u32::MAX` is
//! refused, so an infinite cost in a result means that the fact has no derivation.
//!
//! The solve kernel is the bounded min-plus kernel for every admitted carrier.
//! A Boolean source is evaluated on its lift, `true ↦ 0` and `false ↦ infinity`,
//! which is a semiring homomorphism, so the kernel valuation stays in
//! `{0, infinity}` and decodes exactly at every round; the Lean theorem
//! `WeightedRules.boolLift_iterate` states this. Certificates carry the
//! carrier's wire encoding, and the verifier replays them over the carrier
//! itself.

pub mod certify;
pub mod demand;
pub mod fact_text;
pub mod family;
pub mod ordered;
pub mod weighted;
pub mod weighted_route;

/// Whether this build runs work on more than one thread when asked to: the
/// `parallel` feature. Without it a thread count above one is accepted and the
/// work runs on the calling thread.
pub const PARALLEL: bool = cfg!(feature = "parallel");

pub use demand::{Demand, DemandWorkspace};
pub use weighted::{WeightedPlan, WeightedWorkspace};

mod provider_descriptor;
pub use provider_descriptor::descriptor as provider_descriptor;
/// Compatibility namespace for the historical finite-rules module.
///
/// The C ABI entry points now live in `ergodis-rules-module` so this evaluator
/// crate can be linked by multiple independent providers without duplicate
/// global symbols. The descriptor accessor remains available here.
pub mod provider;

mod frontier;
mod pages;
#[cfg(feature = "parallel")]
mod workers;

#[cfg(feature = "instrument")]
pub use pages::reservations;

use ergodis_contract::rule_contract::{
    self, Atom, Carrier, Certificate, Error, Fact, Grounded, Program, Relation, Rule, Term,
    WireValue,
};
use ergodis_contract::support::{self, SupportCertificate};
use ergodis_contract::weight::{Boolean, BoundedMinPlus, Stability, TransitionWeight};
use ergodis_verify::grounded;
use frontier::Users;
use std::ops::Range;
use std::sync::Arc;

/// The laws the producer's own loop depends on, checked at compile time.
///
/// `WeightedRulePlan::propagate` is the plain synchronous Kleene step with a frontier:
/// it caps rounds at `min(N, M + 1)`, which is the uniformly 0-stable bound,
/// and it visits only products with an improved factor, which is sound only
/// because `zero * x = x * zero = zero` makes an unimproved product's
/// contribution absorbable. Both conditions are declared by the carrier.
const fn kernel_laws<W: TransitionWeight>() {
    assert!(
        matches!(W::PROPERTIES.stability, Stability::Uniform(0)) && W::PROPERTIES.idempotent,
        "the producer's round bound and rule frontier are the uniformly 0-stable \
         idempotent argument",
    );
}

#[derive(Clone, Debug)]
pub struct WeightedRulePlan {
    source: Program,
    graph: Grounded,
    /// The grounded inputs lifted into the min-plus kernel encoding.
    kernel: Vec<u32>,
    users: Arc<Users>,
    /// Whether an input has a finite cost of at least `LARGE`.
    large_input: bool,
    /// A range of slots that holds the output of every product. Evaluation
    /// leaves every other slot at its input.
    outputs: Range<usize>,
}

/// The least cost that can take part in a sum of two that reaches `u32::MAX`.
const LARGE: u32 = 1 << 31;

fn has_large(costs: &[u32]) -> bool {
    costs.iter().fold(false, |large, cost| {
        large | (LARGE..u32::MAX).contains(cost)
    })
}

/// Lift a wire value of the carrier into the min-plus kernel encoding.
fn lift(carrier: Carrier, value: u32) -> u32 {
    match carrier {
        Carrier::BoundedMinPlus => value,
        Carrier::Boolean => {
            if value == 0 {
                u32::MAX
            } else {
                0
            }
        }
    }
}

/// Decode a min-plus kernel value into the carrier's wire encoding.
fn unlift(carrier: Carrier, value: u32) -> u32 {
    match carrier {
        Carrier::BoundedMinPlus => value,
        Carrier::Boolean => u32::from(value != u32::MAX),
    }
}

#[derive(Debug)]
#[repr(C, align(64))]
pub struct Workspace {
    current: Vec<u32>,
    next: Vec<u32>,
    active: Vec<u32>,
    changed: Vec<u32>,
    work: Vec<u32>,
    marks: Vec<u32>,
    source_id: Option<[u8; 32]>,
    certified_rounds: u32,
}
const _: () = assert!(
    std::mem::align_of::<Workspace>() == 64
        && matches!(std::mem::size_of::<Workspace>(), 128 | 192)
);

impl Clone for Workspace {
    fn clone(&self) -> Self {
        fn copy_capacity(values: &Vec<u32>) -> Vec<u32> {
            let mut copy = Vec::with_capacity(values.capacity());
            copy.extend_from_slice(values);
            copy
        }
        Self {
            current: copy_capacity(&self.current),
            next: copy_capacity(&self.next),
            active: copy_capacity(&self.active),
            changed: copy_capacity(&self.changed),
            work: copy_capacity(&self.work),
            marks: copy_capacity(&self.marks),
            source_id: self.source_id,
            certified_rounds: self.certified_rounds,
        }
    }
}

/// Work counts include the final scan establishing fixedness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Evaluation {
    pub rounds: u32,
    pub product_checks: u64,
}

impl WeightedRulePlan {
    pub fn new(source: Program) -> Result<Self, Error> {
        // Every admitted carrier is evaluated on the min-plus kernel.
        const { kernel_laws::<BoundedMinPlus>() };
        const { kernel_laws::<Boolean>() };
        let graph = rule_contract::ground(&source)?;
        Ok(Self::from_ground(source, graph))
    }

    /// The plan of a source and its own grounding.
    pub(crate) fn from_ground(source: Program, graph: Grounded) -> Self {
        let users = Arc::new(Users::new(graph.inputs().len(), graph.products()));
        let kernel = Self::lifted(&graph);
        let outputs = graph.products().iter().map(|rule| rule.output as usize);
        let outputs = outputs.clone().min().unwrap_or(0)..outputs.max().map_or(0, |last| last + 1);
        Self {
            large_input: has_large(&kernel),
            outputs,
            source,
            graph,
            kernel,
            users,
        }
    }

    fn lifted(graph: &Grounded) -> Vec<u32> {
        let carrier = graph.carrier();
        graph
            .inputs()
            .iter()
            .map(|&value| lift(carrier, value))
            .collect()
    }

    /// The carrier the admitted source declared.
    pub fn carrier(&self) -> Carrier {
        self.graph.carrier()
    }

    /// The universal from-zero convergence bound `min(N, M + 1)` of this
    /// grounding. It is the producer's loop bound and the largest `rounds` a
    /// certificate for this source may claim.
    pub const fn round_bound(&self) -> u32 {
        self.graph.round_bound()
    }

    /// The completed valuation in the carrier's wire encoding. The workspace
    /// must be bound to this exact admitted source.
    pub fn wire_values(&self, workspace: &Workspace) -> Result<Vec<u32>, Error> {
        if workspace.source_id != Some(self.graph.source_id()) {
            return Err(Error::Binding);
        }
        let carrier = self.carrier();
        Ok(workspace
            .current
            .iter()
            .map(|&value| unlift(carrier, value))
            .collect())
    }

    pub fn workspace(&self) -> Workspace {
        // A full unused cache line at each allocation's end separates mutable
        // payloads even when independently owned workers' buffers are adjacent.
        fn words(length: usize, fill: u32) -> Vec<u32> {
            let mut words = Vec::with_capacity(length + 16);
            words.resize(length, fill);
            words
        }
        Workspace {
            current: words(self.graph.inputs().len(), u32::MAX),
            next: words(self.graph.inputs().len(), u32::MAX),
            active: Vec::with_capacity(self.graph.inputs().len() + 16),
            changed: Vec::with_capacity(self.graph.inputs().len() + 16),
            work: Vec::with_capacity(self.graph.products().len() + 16),
            marks: words(self.graph.products().len(), 0),
            source_id: None,
            certified_rounds: 0,
        }
    }

    /// Reset and evaluate into preallocated worker-owned storage. This loop has
    /// no allocation, recursion, serialization or shared mutable state.
    /// A derivable fact whose least cost is `u32::MAX` or more is refused with
    /// `Error::CostLimit`, and the workspace then holds no readable result.
    pub fn evaluate_into(&self, workspace: &mut Workspace) -> Result<Evaluation, Error> {
        let count = self.graph.inputs().len();
        if !self.workspace_shape(workspace) {
            return Err(Error::Source);
        }
        workspace.source_id = None;
        workspace.current.copy_from_slice(&self.kernel);
        workspace.reset_frontier();
        for input in 0..count {
            if workspace.current[input] != u32::MAX {
                workspace.active.push(input as u32);
            }
        }
        let result = self.propagate(workspace)?;
        self.check_cost_limit(workspace)?;
        workspace.source_id = Some(self.graph.source_id());
        workspace.certified_rounds = result.rounds;
        Ok(result)
    }

    /// Cold certificate readout always performs a fresh completed evaluation.
    pub fn certificate(&self, workspace: &mut Workspace) -> Result<Certificate, Error> {
        self.evaluate_into(workspace)?;
        self.current_certificate(workspace)
    }

    /// Serialize an already completed valuation without evaluating again. A
    /// workspace is bound to the exact admitted source that produced it.
    pub fn current_certificate(&self, workspace: &Workspace) -> Result<Certificate, Error> {
        let values = self.wire_values(workspace)?;
        Ok(Certificate {
            schema: self.carrier().certificate_schema().to_owned(),
            source_id: self.graph.source_id(),
            scalar_count: self.graph.inputs().len() as u32,
            rounds: workspace.certified_rounds,
            values,
        })
    }

    pub fn verify(&self, certificate: &Certificate) -> Result<(), Error> {
        grounded::verify(&self.source, certificate).map(|_| ())
    }

    fn derive_support<W: WireValue>(&self, values: &[u32]) -> Result<(Vec<u32>, Vec<u32>), Error> {
        const { kernel_laws::<W>() };
        let inputs = rule_contract::decode_values::<W>(self.graph.inputs())?;
        let values = rule_contract::decode_values::<W>(values)?;
        support::derive(&inputs, self.graph.products(), &values).ok_or(Error::Support)
    }

    /// Serialize a completed valuation with its derivation ranks and rule
    /// witnesses. The derivation is a cold pass over the products; it neither
    /// re-evaluates nor touches the solve loop. Checking this certificate does
    /// not replay the iteration.
    pub fn support_certificate(&self, workspace: &Workspace) -> Result<SupportCertificate, Error> {
        let values = self.wire_values(workspace)?;
        let (ranks, witnesses) = match self.carrier() {
            Carrier::BoundedMinPlus => self.derive_support::<BoundedMinPlus>(&values)?,
            Carrier::Boolean => self.derive_support::<Boolean>(&values)?,
        };
        Ok(SupportCertificate {
            schema: self.carrier().support_schema().to_owned(),
            source_id: self.graph.source_id(),
            scalar_count: self.graph.inputs().len() as u32,
            values,
            ranks,
            witnesses,
        })
    }

    pub fn verify_support(&self, certificate: &SupportCertificate) -> Result<(), Error> {
        grounded::verify_support(&self.source, certificate)
    }

    /// Admit a raw scalar program: `inputs` in coordinate order with the
    /// multiplicative unit last (its input must be zero), and products as
    /// `(output, left, right)` triples. The program is expressed as a source
    /// over one unary relation with constant-only rules, so that every other
    /// path (identity, certificates, the C ABI) applies unchanged. Products
    /// may use the unit only as their right factor; the grounded products are
    /// required to equal the requested triples in order.
    pub fn from_scalars(inputs: &[u32], products: &[(u32, u32, u32)]) -> Result<Self, Error> {
        let n = inputs.len();
        if !(2..=rule_contract::MAX_SCALARS).contains(&n) || inputs[n - 1] != 0 {
            return Err(Error::Source);
        }
        let unit = (n - 1) as u32;
        let scalar = |value: u32| Atom {
            relation: "s".to_owned(),
            terms: vec![Term::Constant(value)],
        };
        let mut rules = Vec::with_capacity(products.len());
        for &(output, left, right) in products {
            if output >= unit || left >= unit || right > unit {
                return Err(Error::Source);
            }
            let mut body = vec![scalar(left)];
            if right != unit {
                body.push(scalar(right));
            }
            rules.push(Rule {
                head: scalar(output),
                body,
            });
        }
        let facts = inputs[..n - 1]
            .iter()
            .enumerate()
            .filter(|&(_, &cost)| cost != u32::MAX)
            .map(|(i, &cost)| Fact {
                relation: "s".to_owned(),
                tuple: vec![i as u32],
                cost,
            })
            .collect();
        let plan = Self::new(Program {
            schema: rule_contract::SCHEMA.to_owned(),
            semiring: "bounded-min-plus-u32".to_owned(),
            stability: 0,
            domain: unit,
            relations: vec![Relation {
                name: "s".to_owned(),
                arity: 1,
                input: false,
            }],
            facts,
            rules,
            symmetries: Vec::new(),
        })?;
        let grounded = plan
            .graph
            .products()
            .iter()
            .map(|p| (p.output, p.left, p.right));
        if plan.graph.inputs() != inputs || !grounded.eq(products.iter().copied()) {
            return Err(Error::Source);
        }
        Ok(plan)
    }

    pub fn source(&self) -> &Program {
        &self.source
    }

    pub fn source_id(&self) -> [u8; 32] {
        self.graph.source_id()
    }

    /// Locate a declared relation tuple in the scalar coordinate system.
    pub fn fact_slot(&self, relation: &str, tuple: &[u32]) -> Result<u32, Error> {
        let mut offset = 0u32;
        for declared in &self.source.relations {
            if declared.name == relation {
                if tuple.len() != usize::from(declared.arity)
                    || tuple.iter().any(|&x| x >= self.source.domain)
                {
                    return Err(Error::Source);
                }
                let mut coordinate = 0;
                for &value in tuple {
                    coordinate = coordinate * self.source.domain + value;
                }
                return Ok(offset + coordinate);
            }
            offset += self.source.domain.pow(u32::from(declared.arity));
        }
        Err(Error::Source)
    }

    pub fn input(&self, slot: u32) -> Option<u32> {
        self.graph.inputs().get(slot as usize).copied()
    }

    /// Replace the aggregate fact at a tuple. Duplicate facts at this tuple
    /// are normalized to one replacement; the carrier's zero (infinity, or
    /// `0` for a Boolean source) removes every such fact. Source admission
    /// rechecks symmetry declarations. Geometry is unchanged.
    ///
    /// Only the facts change, so the grounding is rebound rather than rebuilt:
    /// the products, the compiled user index and the lifted kernel of every
    /// other slot are retained, the symmetry declarations are rechecked against
    /// the input vector alone, and the source identity is streamed from the
    /// cached prefix midstate instead of re-serializing and re-hashing the
    /// whole program. The identity is the one `ground` defines, byte for byte.
    pub fn with_fact(&self, relation: &str, tuple: &[u32], value: u32) -> Result<Self, Error> {
        let slot = self.fact_slot(relation, tuple)?;
        let mut source = self.source.clone();
        source
            .facts
            .retain(|f| f.relation != relation || f.tuple != tuple);
        if value != self.carrier().zero() {
            source.facts.push(rule_contract::Fact {
                relation: relation.to_owned(),
                tuple: tuple.to_vec(),
                cost: value,
            });
        }
        // Removing every fact at the tuple leaves the carrier's zero there;
        // a single remaining fact aggregates to its own cost.
        let graph = self.graph.rebind(&source, slot, value)?;
        let mut kernel = self.kernel.clone();
        kernel[slot as usize] = lift(graph.carrier(), value);
        Ok(Self {
            large_input: has_large(&kernel),
            outputs: self.outputs.clone(),
            source,
            graph,
            kernel,
            users: Arc::clone(&self.users),
        })
    }

    /// Recompute for an admitted source with the same ordered equations.
    /// Improvements propagate from held values; any worsening restarts at zero.
    /// No allocation occurs here unless the update is refused with
    /// `Error::CostLimit`. On failure the workspace loses its binding;
    /// transactional callers retain a separate candidate workspace.
    pub fn update_into(
        &self,
        updated: &Self,
        workspace: &mut Workspace,
    ) -> Result<Evaluation, Error> {
        if workspace.source_id != Some(self.graph.source_id()) {
            return Err(Error::Binding);
        }
        let same_equations = self.graph.shares_products(&updated.graph)
            || self.graph.products() == updated.graph.products();
        if self.graph.inputs().len() != updated.graph.inputs().len()
            || !same_equations
            || !updated.workspace_shape(workspace)
        {
            return Err(Error::Source);
        }
        if self
            .kernel
            .iter()
            .zip(&updated.kernel)
            .any(|(old, new)| new > old)
        {
            return updated.evaluate_into(workspace);
        }
        workspace.source_id = None;
        workspace.reset_frontier();
        for (slot, &input) in updated.kernel.iter().enumerate() {
            if input < workspace.current[slot] {
                workspace.current[slot] = input;
                workspace.active.push(slot as u32);
            }
        }
        let result = updated.propagate(workspace)?;
        updated.check_cost_limit(workspace)?;
        workspace.source_id = Some(updated.graph.source_id());
        // Incremental rounds start from a held solution, so the sweep count
        // here is not a from-zero bound. The certificate claims the grounding's
        // universal bound `min(N, M + 1)` instead, which the verifier admits
        // and discharges by its own from-zero replay.
        workspace.certified_rounds = updated.graph.round_bound();
        Ok(result)
    }

    fn workspace_shape(&self, workspace: &Workspace) -> bool {
        let n = self.graph.inputs().len();
        let r = self.graph.products().len();
        workspace.current.len() == n
            && workspace.next.len() == n
            && workspace.active.capacity() >= n
            && workspace.changed.capacity() >= n
            && workspace.work.capacity() >= r
            && workspace.marks.len() == r
    }

    /// Refuse a completed valuation in which addition stopped at infinity and
    /// so left a derivable fact looking absent.
    ///
    /// Two costs below `LARGE` cannot reach `u32::MAX`, so the products are read
    /// only if some finite cost is at least that large. One scan of them is
    /// then enough. If any fact is hidden, a derivation of it contains a hidden
    /// fact with no hidden fact below it. Input costs are representable, so a
    /// product derives that fact: its factors hold their exact finite costs,
    /// their sum reaches `u32::MAX`, and the output is infinite. Facts derived
    /// only through a hidden one are covered by the one found.
    ///
    /// This is out of line, like `propagate`, so that neither changes how the
    /// other is compiled.
    #[inline(never)]
    fn check_cost_limit(&self, workspace: &Workspace) -> Result<(), Error> {
        if !self.large_input && !has_large(&workspace.current[self.outputs.clone()]) {
            return Ok(());
        }
        let value = |slot: u32| workspace.current[slot as usize];
        let hidden = self.graph.products().iter().find(|rule| {
            value(rule.output) == u32::MAX
                && value(rule.left) != u32::MAX
                && value(rule.right) != u32::MAX
                && value(rule.left).saturating_add(value(rule.right)) == u32::MAX
        });
        match hidden {
            Some(rule) => Err(Error::cost_limit(&self.source, rule.output)),
            None => Ok(()),
        }
    }

    #[inline(never)]
    fn propagate(&self, workspace: &mut Workspace) -> Result<Evaluation, Error> {
        let mut product_checks = 0;
        if workspace.active.is_empty() {
            return Ok(Evaluation {
                rounds: 0,
                product_checks,
            });
        }
        for round in 1..=self.graph.round_bound() {
            workspace.work.clear();
            for &variable in &workspace.active {
                for &rule in self.users.of(variable) {
                    let mark = &mut workspace.marks[rule as usize];
                    if *mark != round {
                        *mark = round;
                        workspace.work.push(rule);
                    }
                }
            }
            product_checks += workspace.work.len() as u64;
            for &rule in &workspace.work {
                let rule = self.graph.products()[rule as usize];
                let candidate = workspace.current[rule.left as usize]
                    .saturating_add(workspace.current[rule.right as usize]);
                let output = rule.output as usize;
                if candidate < workspace.current[output] && candidate < workspace.next[output] {
                    if workspace.next[output] == u32::MAX {
                        workspace.changed.push(rule.output);
                    }
                    workspace.next[output] = candidate;
                }
            }
            if workspace.changed.is_empty() {
                return Ok(Evaluation {
                    rounds: round,
                    product_checks,
                });
            }
            workspace.active.clear();
            for &output in &workspace.changed {
                workspace.current[output as usize] = workspace.next[output as usize];
                workspace.next[output as usize] = u32::MAX;
                workspace.active.push(output);
            }
            workspace.changed.clear();
        }
        // Unreachable for an admitted source: the loop runs `min(N, M + 1)`
        // sweeps and every ordered inflationary carrier is fixed by then
        // (`WeightedRules.Convergence`, `OrderedConvergence.fixed_after_outputs`).
        // The refusal is retained so the loop has no unchecked exit.
        Err(Error::Budget)
    }
}

impl Workspace {
    /// The kernel valuation: min-plus costs, or for a Boolean source the lift
    /// with `0` for reached and `u32::MAX` for unreached. `WeightedRulePlan::wire_values`
    /// returns the carrier encoding.
    pub fn values(&self) -> &[u32] {
        &self.current
    }

    fn reset_frontier(&mut self) {
        self.next.fill(u32::MAX);
        self.active.clear();
        self.changed.clear();
        self.work.clear();
        self.marks.fill(0);
    }
}

#[cfg(test)]
mod layout_tests;
