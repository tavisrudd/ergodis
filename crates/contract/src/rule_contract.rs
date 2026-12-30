//! Finite relational rule admission and source-bound certificates.
//!
//! Rules have one or two ordered factors. Variables range over the declared
//! finite domain; repeated variables enforce equality. Facts combine by the
//! carrier's alternative. All scalar slots, including extensional relations and
//! the unit, count toward the scalar convergence bound N; the admitted round
//! budget is the tighter `min(N, M + 1)`, with M the number of distinct
//! grounded product outputs. Verification, in `ergodis_verify::grounded`,
//! reconstructs grounding from the source and replays over the declared
//! carrier.
//!
//! Two carriers are admitted: bounded nonnegative min-plus and Boolean
//! reachability. Both are ordered inflationary algebras, so the same scalar
//! and rule-output convergence bounds apply; the Lean module
//! `WeightedRules.OrderedConvergence` proves those bounds once for every such
//! carrier. Carrier values travel as `u32` in their wire encoding: a min-plus
//! cost with `u32::MAX` as infinity, or `0`/`1` for a Boolean.

use crate::composition_graph::{self, ProductRule};
use crate::support;
use crate::weight::{Boolean, BoundedMinPlus, TransitionWeight};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use thiserror::Error;

/// The schema of a wire program in the grounded language, which `ground`
/// requires. The demand-driven Datalog language has its own,
/// `datalog::DATALOG_SCHEMA`, and each admission refuses the other's.
pub const SCHEMA: &str = "finite-min-plus-rules.v1";
pub const CERTIFICATE_SCHEMA: &str = "finite-min-plus-certificate.v1";
pub const BOOLEAN_CERTIFICATE_SCHEMA: &str = "finite-boolean-certificate.v1";
pub const MAX_BYTES: usize = 1_048_576;
pub const MAX_SCALARS: usize = 4096;
pub const MAX_PRODUCTS: usize = 65_536;
pub const MAX_WORK: usize = 16_777_216;
/// The most relations and rules of a source, however it is admitted.
pub const MAX_RELATIONS: usize = 32;
pub const MAX_RULES: usize = 128;
/// Maximum encoded length of a relation, variable, or identifier name.
pub const MAX_IDENTIFIER_BYTES: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Relation {
    pub name: String,
    pub arity: u8,
    pub input: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Term {
    Variable(String),
    Constant(u32),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Atom {
    pub relation: String,
    pub terms: Vec<Term>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub head: Atom,
    pub body: Vec<Atom>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Fact {
    pub relation: String,
    pub tuple: Vec<u32>,
    pub cost: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub schema: String,
    /// The carrier declaration: "bounded-min-plus-u32" or "boolean", each
    /// with stability zero. Fact values use that carrier's wire encoding.
    pub semiring: String,
    pub stability: u32,
    pub domain: u32,
    pub relations: Vec<Relation>,
    pub facts: Vec<Fact>,
    pub rules: Vec<Rule>,
    /// Permutations of all scalar coordinates, including the unit. Every
    /// permutation is checked against inputs and the grounded rule multiset.
    pub symmetries: Vec<Vec<u32>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Certificate {
    pub schema: String,
    pub source_id: [u8; 32],
    pub scalar_count: u32,
    /// The producer's claimed from-zero convergence bound. The verifier admits
    /// it only up to the grounding's `round_bound` = `min(N, M + 1)`, then
    /// replays from zero with exactly this many rule scans; a claim below the
    /// true convergence round leaves a nonzero delta and is refused.
    pub rounds: u32,
    pub values: Vec<u32>,
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("Datalog budget refusal: {0:?}")]
    DatalogBudget(crate::datalog::BudgetRefusal),
    #[error("Datalog source refusal: {0:?}")]
    DatalogSource(crate::datalog::SourceRefusal),
    #[error("Datalog binding refusal: {0:?}")]
    DatalogBinding(crate::datalog::BindingRefusal),
    #[error("unsupported rule or certificate schema/algebra")]
    Schema,
    #[error("invalid finite rule source")]
    Source,
    #[error("rule source exceeds the admitted byte, grounding or work budget")]
    Budget,
    #[error("invalid rule syntax")]
    Syntax,
    #[error("declared permutation is not a symmetry of the grounded equations")]
    Symmetry,
    #[error("certified values are not invariant under a declared symmetry")]
    Invariance,
    #[error("certificate source identity or scalar count mismatch")]
    Binding,
    #[error("certificate replay failed: {0}")]
    Replay(#[from] composition_graph::Error),
    #[error("support certificate rejected")]
    Support,
    #[error("derivation certificate rejected: {0:?}")]
    Derivation(crate::derivation::Rejection),
    #[error("ranked certificate rejected: {0:?}")]
    Ranked(crate::ranked::Rejection),
    #[error("value is not a canonical encoding of the declared carrier")]
    Encoding,
    /// The fact is derivable, but its least cost is `u32::MAX` or more, which
    /// the min-plus carrier cannot tell from an absent fact.
    #[error("the cost of {relation}({}) is above {}, the largest cost allowed", arguments(.tuple), u32::MAX - 1)]
    CostLimit { relation: String, tuple: Vec<u32> },
}

fn arguments(tuple: &[u32]) -> String {
    let values: Vec<String> = tuple.iter().map(u32::to_string).collect();
    values.join(",")
}

impl Error {
    /// The refusal for a derived cost that reaches `u32::MAX` at a scalar slot
    /// of `program`, in the slot order of `Grounded`.
    pub fn cost_limit(program: &Program, slot: u32) -> Self {
        let mut code = slot;
        for relation in &program.relations {
            let count = program.domain.pow(relation.arity.into());
            if code < count {
                let mut tuple = vec![0; relation.arity.into()];
                for value in tuple.iter_mut().rev() {
                    *value = code % program.domain;
                    code /= program.domain;
                }
                return Self::CostLimit {
                    relation: relation.name.clone(),
                    tuple,
                };
            }
            code -= count;
        }
        // No rule derives the unit slot, and no slot follows it.
        Self::Source
    }
}

/// The admitted scalar carriers. Each is an ordered inflationary idempotent
/// semiring; the declaration string is part of the hashed source identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carrier {
    /// Costs in `0..u32::MAX` with `u32::MAX` as infinity; min and saturating add.
    BoundedMinPlus,
    /// Reachability: `0` is false and `1` is true; or and and.
    Boolean,
}

impl Carrier {
    pub fn from_declaration(name: &str) -> Option<Self> {
        match name {
            "bounded-min-plus-u32" => Some(Self::BoundedMinPlus),
            "boolean" => Some(Self::Boolean),
            _ => None,
        }
    }
    pub const fn declaration(self) -> &'static str {
        match self {
            Self::BoundedMinPlus => "bounded-min-plus-u32",
            Self::Boolean => "boolean",
        }
    }
    pub const fn certificate_schema(self) -> &'static str {
        match self {
            Self::BoundedMinPlus => CERTIFICATE_SCHEMA,
            Self::Boolean => BOOLEAN_CERTIFICATE_SCHEMA,
        }
    }
    pub const fn support_schema(self) -> &'static str {
        match self {
            Self::BoundedMinPlus => support::SUPPORT_SCHEMA,
            Self::Boolean => support::BOOLEAN_SUPPORT_SCHEMA,
        }
    }
    /// Wire encoding of the additive zero, the value of an absent fact.
    pub const fn zero(self) -> u32 {
        match self {
            Self::BoundedMinPlus => u32::MAX,
            Self::Boolean => 0,
        }
    }
    /// Wire encoding of the multiplicative unit.
    pub const fn one(self) -> u32 {
        match self {
            Self::BoundedMinPlus => 0,
            Self::Boolean => 1,
        }
    }
    /// Whether a wire value is a canonical encoding of a carrier element.
    pub const fn canonical(self, value: u32) -> bool {
        match self {
            Self::BoundedMinPlus => true,
            Self::Boolean => value <= 1,
        }
    }
    /// The alternative of two canonical wire values.
    pub fn plus(self, a: u32, b: u32) -> u32 {
        match self {
            Self::BoundedMinPlus => a.min(b),
            Self::Boolean => a.max(b),
        }
    }
}

/// A carrier element together with its `u32` wire encoding.
pub trait WireValue: TransitionWeight {
    const CARRIER: Carrier;
    /// Decode a wire value; `None` for a noncanonical encoding.
    fn from_wire(value: u32) -> Option<Self>;
    fn to_wire(self) -> u32;
}

impl WireValue for BoundedMinPlus {
    const CARRIER: Carrier = Carrier::BoundedMinPlus;
    fn from_wire(value: u32) -> Option<Self> {
        Some(Self(value))
    }
    fn to_wire(self) -> u32 {
        self.0
    }
}

impl WireValue for Boolean {
    const CARRIER: Carrier = Carrier::Boolean;
    fn from_wire(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self(false)),
            1 => Some(Self(true)),
            _ => None,
        }
    }
    fn to_wire(self) -> u32 {
        u32::from(self.0)
    }
}

/// Check that claimed values are invariant under every declared symmetry.
///
/// `ground` has already established that each declared permutation is an
/// automorphism of the grounded equation system: it fixes the input vector and
/// the multiset of ordered products. The least solution of a system is then
/// invariant under that automorphism, so a claim that is not is refused before
/// any replay. This is the executable counterpart of the symmetry-invariance
/// statement in the Lean module `WeightedRules.Contract`. The check costs
/// `O(symmetries x scalars)` and consumes declarations the source identity
/// already binds; it is not used to quotient or accelerate anything.
pub fn check_invariance(symmetries: &[Vec<u32>], values: &[u32]) -> Result<(), Error> {
    for permutation in symmetries {
        if permutation.len() != values.len() {
            return Err(Error::Symmetry);
        }
        if permutation
            .iter()
            .enumerate()
            .any(|(i, &image)| values.get(image as usize) != Some(&values[i]))
        {
            return Err(Error::Invariance);
        }
    }
    Ok(())
}

/// Decode a list of wire values, rejecting any noncanonical encoding.
pub fn decode_values<W: WireValue>(values: &[u32]) -> Result<Vec<W>, Error> {
    values
        .iter()
        .map(|&value| W::from_wire(value).ok_or(Error::Encoding))
        .collect()
}

/// The serialization state that re-hashes a source differing only in its facts
/// without re-serializing the rest of the program: the SHA-256 midstate after
/// the schema name and every byte up to the start of the `facts` array, plus
/// the bytes that follow it.
///
/// This is a producer-side shortcut, not a second definition of the identity.
/// `ground` remains the definition, and the verifier recomputes it from the
/// source it is handed, so a stream that disagreed would produce a certificate
/// that fails to verify rather than one that is wrongly accepted.
#[derive(Clone)]
struct FactStream {
    prefix: Sha256,
    prefix_len: usize,
    suffix: Arc<[u8]>,
}

impl std::fmt::Debug for FactStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FactStream")
            .field("prefix_len", &self.prefix_len)
            .field("suffix_len", &self.suffix.len())
            .finish()
    }
}

const FACTS_FIELD: &[u8] = b",\"facts\":";

impl FactStream {
    /// Split `encoded`, the canonical serialization of `program`, around its
    /// facts array. Returns `None` if the serializer did not produce the
    /// expected field layout, in which case the caller re-hashes in full.
    fn new(program: &Program, encoded: &[u8]) -> Option<Self> {
        let facts = serde_json::to_vec(&program.facts).ok()?;
        let marker = encoded
            .windows(FACTS_FIELD.len())
            .position(|window| window == FACTS_FIELD)?;
        let start = marker + FACTS_FIELD.len();
        let end = start.checked_add(facts.len())?;
        if encoded.get(start..end)? != facts.as_slice() {
            return None;
        }
        let mut prefix = Sha256::new();
        prefix.update(SCHEMA.as_bytes());
        prefix.update(&encoded[..start]);
        Some(Self {
            prefix,
            prefix_len: start,
            suffix: encoded[end..].into(),
        })
    }

    /// The source identity of the same program with `facts` in place of its own.
    fn identity(&self, facts: &[Fact]) -> Result<[u8; 32], Error> {
        let encoded = serde_json::to_vec(facts).map_err(|_| Error::Source)?;
        if self.prefix_len + encoded.len() + self.suffix.len() > MAX_BYTES {
            return Err(Error::Budget);
        }
        let mut hash = self.prefix.clone();
        hash.update(&encoded);
        hash.update(&self.suffix);
        Ok(hash.finalize().into())
    }
}

/// Admitted deterministic lowering. Slot order is relation declaration order,
/// lexicographic tuples (last coordinate fastest), followed by the scalar unit.
/// Inputs are held in the carrier's wire encoding.
#[derive(Clone, Debug)]
pub struct Grounded {
    carrier: Carrier,
    inputs: Vec<u32>,
    /// Shared so that re-grounding a source differing only in its facts keeps
    /// the same products without copying them.
    products: Arc<[ProductRule]>,
    source_id: [u8; 32],
    round_bound: u32,
    stream: Option<FactStream>,
}

impl Grounded {
    pub const fn carrier(&self) -> Carrier {
        self.carrier
    }
    pub fn inputs(&self) -> &[u32] {
        &self.inputs
    }
    pub fn products(&self) -> &[ProductRule] {
        &self.products
    }
    pub const fn source_id(&self) -> [u8; 32] {
        self.source_id
    }
    /// The universal from-zero convergence bound of this grounding,
    /// `min(N, M + 1)`: N scalar slots including the unit, M distinct product
    /// outputs. Both bounds are proved for every ordered inflationary carrier
    /// in the Lean module `WeightedRules.OrderedConvergence`
    /// (`rule_output_fixed`, `fixed_after_outputs`); the scalar bound is
    /// `WeightedRules.Convergence`. It depends only on the grounded equations'
    /// shape, so it stays valid for every later input vector of this
    /// grounding, warm starts included
    /// (`WeightedRules.Incremental.iterate_le_iterateFrom`).
    pub const fn round_bound(&self) -> u32 {
        self.round_bound
    }
    /// Whether two groundings hold the very same product array, which makes
    /// the ordered-equations check between them a pointer comparison.
    pub fn shares_products(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.products, &other.products)
    }

    /// Re-ground a source that differs from this one only in the facts
    /// aggregated at one scalar slot.
    ///
    /// The layout, the grounded products and the declared symmetries are
    /// unchanged, so this recomputes only the one input aggregate, the
    /// symmetries' action on the input vector, and the source identity, which
    /// is streamed from the cached prefix midstate rather than re-serializing
    /// the whole program. The caller must supply a program whose every other
    /// field is identical to the one this grounding came from; `ground`
    /// remains the definition of the identity and the verifier recomputes it
    /// from the source it is handed, so a caller that breaks that obligation
    /// produces a certificate that fails to verify.
    pub fn rebind(&self, updated: &Program, slot: u32, value: u32) -> Result<Self, Error> {
        let Some(stream) = self.stream.as_ref() else {
            return ground(updated);
        };
        if !self.carrier.canonical(value) {
            return Err(Error::Encoding);
        }
        if slot as usize >= self.inputs.len() {
            return Err(Error::Source);
        }
        let mut inputs = self.inputs.clone();
        inputs[slot as usize] = value;
        for permutation in &updated.symmetries {
            if permutation.len() != inputs.len() {
                return Err(Error::Symmetry);
            }
            let mut sorted = permutation.clone();
            sorted.sort_unstable();
            if sorted.iter().copied().ne(0..inputs.len() as u32)
                || permutation
                    .iter()
                    .enumerate()
                    .any(|(i, &image)| inputs[i] != inputs[image as usize])
            {
                return Err(Error::Symmetry);
            }
        }
        Ok(Self {
            carrier: self.carrier,
            inputs,
            products: Arc::clone(&self.products),
            source_id: stream.identity(&updated.facts)?,
            round_bound: self.round_bound,
            stream: self.stream.clone(),
        })
    }
}

/// `min(N, M + 1)` for a grounding with N scalar slots and the given products.
fn round_bound(scalar_count: usize, products: &[ProductRule]) -> u32 {
    let outputs = products
        .iter()
        .map(|r| r.output)
        .collect::<BTreeSet<_>>()
        .len();
    scalar_count.min(outputs + 1) as u32
}

fn identifier(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_IDENTIFIER_BYTES
        && name.as_bytes()[0].is_ascii_alphabetic()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

pub fn decode_program(bytes: &[u8]) -> Result<Program, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Budget);
    }
    serde_json::from_slice(bytes).map_err(|_| Error::Source)
}

pub fn decode_certificate(bytes: &[u8]) -> Result<Certificate, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Budget);
    }
    serde_json::from_slice(bytes).map_err(|_| Error::Source)
}

fn atom_index(
    atom: &Atom,
    layout: &Layout<'_>,
    domain: u32,
    bindings: &BTreeMap<&str, u32>,
) -> Result<u32, Error> {
    let &(offset, arity, _) = layout.get(atom.relation.as_str()).ok_or(Error::Source)?;
    if atom.terms.len() != arity as usize {
        return Err(Error::Source);
    }
    let mut tuple = 0usize;
    for term in &atom.terms {
        let value = match term {
            Term::Constant(c) => *c,
            Term::Variable(v) => *bindings.get(v.as_str()).ok_or(Error::Source)?,
        };
        if value >= domain {
            return Err(Error::Source);
        }
        tuple = tuple * domain as usize + value as usize;
    }
    Ok((offset + tuple) as u32)
}

/// The sizes up to which a source is admitted.
pub(crate) struct Bounds {
    pub(crate) domain: u32,
    pub(crate) scalars: usize,
    pub(crate) facts: usize,
    pub(crate) products: usize,
}

/// The bounds of `ground`, which lists the products.
const LISTED: Bounds = Bounds {
    domain: 32,
    scalars: MAX_SCALARS,
    facts: MAX_PRODUCTS,
    products: MAX_PRODUCTS,
};

/// The first slot of each relation, its arity, and whether it is an input.
pub(crate) type Layout<'a> = BTreeMap<&'a str, (usize, u8, bool)>;

/// Admit the declarations of a source and place its relations. Returns the
/// carrier, the layout and the number of slots without the unit.
pub(crate) fn place_relations<'a>(
    program: &'a Program,
    bounds: &Bounds,
) -> Result<(Carrier, Layout<'a>, usize), Error> {
    let carrier = Carrier::from_declaration(&program.semiring).ok_or(Error::Schema)?;
    if program.schema != SCHEMA || program.stability != 0 {
        return Err(Error::Schema);
    }
    if program.domain == 0
        || program.domain > bounds.domain
        || program.relations.is_empty()
        || program.relations.len() > MAX_RELATIONS
        || program.rules.len() > MAX_RULES
        || program.facts.len() > bounds.facts
        || program.symmetries.len() > 8
    {
        return Err(Error::Budget);
    }
    let mut layout = Layout::new();
    let mut scalar_count = 0usize;
    for relation in &program.relations {
        if !identifier(&relation.name) || relation.arity > 3 {
            return Err(Error::Source);
        }
        if layout
            .insert(
                relation.name.as_str(),
                (scalar_count, relation.arity, relation.input),
            )
            .is_some()
        {
            return Err(Error::Source);
        }
        scalar_count += (program.domain as usize).pow(relation.arity.into());
        if scalar_count >= bounds.scalars {
            return Err(Error::Budget);
        }
    }
    Ok((carrier, layout, scalar_count))
}

/// The value that the facts give each slot, with the unit in the last one.
pub(crate) fn base_values(
    program: &Program,
    carrier: Carrier,
    layout: &Layout<'_>,
    unit: usize,
) -> Result<Vec<u32>, Error> {
    let mut inputs = vec![carrier.zero(); unit + 1];
    inputs[unit] = carrier.one();
    for fact in &program.facts {
        if !carrier.canonical(fact.cost) {
            return Err(Error::Encoding);
        }
        let atom = Atom {
            relation: fact.relation.clone(),
            terms: fact.tuple.iter().copied().map(Term::Constant).collect(),
        };
        let index = atom_index(&atom, layout, program.domain, &BTreeMap::new())? as usize;
        inputs[index] = carrier.plus(inputs[index], fact.cost);
    }
    Ok(inputs)
}

/// The variables of an admitted rule in the order that numbers its products,
/// and how many products it has. `listed` products come before them.
pub(crate) fn rule_variables<'a>(
    rule: &'a Rule,
    layout: &Layout<'_>,
    domain: u32,
    listed: usize,
    bounds: &Bounds,
) -> Result<(BTreeSet<&'a str>, usize), Error> {
    if rule.body.is_empty() || rule.body.len() > 2 {
        return Err(Error::Source);
    }
    if layout
        .get(rule.head.relation.as_str())
        .ok_or(Error::Source)?
        .2
    {
        return Err(Error::Source);
    }
    let mut variables = BTreeSet::new();
    for atom in &rule.body {
        for term in &atom.terms {
            if let Term::Variable(v) = term {
                if !identifier(v) {
                    return Err(Error::Source);
                }
                variables.insert(v.as_str());
            }
        }
    }
    if variables.len() > 3 {
        return Err(Error::Budget);
    }
    for term in &rule.head.terms {
        if let Term::Variable(v) = term {
            if !variables.contains(v.as_str()) {
                return Err(Error::Source);
            }
        }
    }
    let count = (domain as usize).pow(variables.len() as u32);
    if listed + count > bounds.products {
        return Err(Error::Budget);
    }
    Ok((variables, count))
}

pub fn ground(program: &Program) -> Result<Grounded, Error> {
    let (carrier, layout, slots) = place_relations(program, &LISTED)?;
    let unit = slots as u32;
    let scalar_count = slots + 1;
    let inputs = base_values(program, carrier, &layout, slots)?;
    let mut products = Vec::new();
    for rule in &program.rules {
        let (variables, count) =
            rule_variables(rule, &layout, program.domain, products.len(), &LISTED)?;
        for valuation in 0..count {
            let mut remainder = valuation;
            let mut bindings = BTreeMap::new();
            for variable in variables.iter().rev() {
                bindings.insert(*variable, (remainder % program.domain as usize) as u32);
                remainder /= program.domain as usize;
            }
            let head = atom_index(&rule.head, &layout, program.domain, &bindings)?;
            let left = atom_index(&rule.body[0], &layout, program.domain, &bindings)?;
            let right = if rule.body.len() == 2 {
                atom_index(&rule.body[1], &layout, program.domain, &bindings)?
            } else {
                unit
            };
            products.push(ProductRule::new(head, left, right));
        }
    }
    if (scalar_count + 1) * products.len() > MAX_WORK {
        return Err(Error::Budget);
    }
    let mut original: Vec<_> = products
        .iter()
        .map(|r| [r.output, r.left, r.right])
        .collect();
    original.sort_unstable();
    for permutation in &program.symmetries {
        if permutation.len() != scalar_count {
            return Err(Error::Symmetry);
        }
        let mut sorted = permutation.clone();
        sorted.sort_unstable();
        if sorted.iter().copied().ne(0..scalar_count as u32)
            || inputs
                .iter()
                .enumerate()
                .any(|(i, value)| *value != inputs[permutation[i] as usize])
        {
            return Err(Error::Symmetry);
        }
        let mut transformed: Vec<_> = products
            .iter()
            .map(|r| {
                [
                    permutation[r.output as usize],
                    permutation[r.left as usize],
                    permutation[r.right as usize],
                ]
            })
            .collect();
        transformed.sort_unstable();
        if transformed != original {
            return Err(Error::Symmetry);
        }
    }
    // Canonical field serialization of the typed source binds declaration order,
    // constants, repeated facts, rules and checked symmetry declarations.
    let encoded = encode_source(program)?;
    if encoded.len() > MAX_BYTES {
        return Err(Error::Budget);
    }
    let round_bound = round_bound(scalar_count, &products);
    let stream = FactStream::new(program, &encoded);
    Ok(Grounded {
        carrier,
        inputs,
        products: products.into(),
        source_id: identity_of(&encoded),
        round_bound,
        stream,
    })
}

/// The canonical serialization whose hash is the source identity.
pub fn encode_source(program: &Program) -> Result<Vec<u8>, Error> {
    serde_json::to_vec(program).map_err(|_| Error::Source)
}

/// The source identity of a grounded program's canonical serialization: the
/// grounded schema name followed by the encoded program, hashed. A Datalog
/// program's identity is `datalog::wire_identity`, under its own schema.
pub fn identity_of(encoded: &[u8]) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(SCHEMA.as_bytes());
    hash.update(encoded);
    hash.finalize().into()
}

pub(crate) fn is_identifier(name: &str) -> bool {
    identifier(name)
}

pub fn decode_support_certificate(bytes: &[u8]) -> Result<support::SupportCertificate, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Budget);
    }
    serde_json::from_slice(bytes).map_err(|_| Error::Source)
}

/// Parse the adapter grammar `head(x) :- left(x,y), right(y).` One or two
/// atoms are permitted in a body. Unsigned decimal arguments are constants;
/// other arguments are variable identifiers. Every rule must end with a period.
pub fn parse_rules(source: &str) -> Result<Vec<Rule>, Error> {
    if source.len() > MAX_BYTES {
        return Err(Error::Budget);
    }
    fn atom(source: &str) -> Result<Atom, Error> {
        let source = source.trim();
        let (name, arguments) = source.split_once('(').ok_or(Error::Syntax)?;
        if !identifier(name.trim()) {
            return Err(Error::Syntax);
        }
        let arguments = arguments.strip_suffix(')').ok_or(Error::Syntax)?;
        let mut terms = Vec::new();
        if !arguments.trim().is_empty() {
            for arg in arguments.split(',').map(str::trim) {
                let term = if arg.bytes().all(|b| b.is_ascii_digit()) && !arg.is_empty() {
                    Term::Constant(arg.parse().map_err(|_| Error::Syntax)?)
                } else if identifier(arg) {
                    Term::Variable(arg.to_owned())
                } else {
                    return Err(Error::Syntax);
                };
                terms.push(term);
            }
        }
        Ok(Atom {
            relation: name.trim().to_owned(),
            terms,
        })
    }
    let mut rules = Vec::new();
    let mut rest = source.trim();
    while !rest.is_empty() {
        if rules.len() == MAX_RULES {
            return Err(Error::Budget);
        }
        let (line, tail) = rest.split_once('.').ok_or(Error::Syntax)?;
        rest = tail.trim();
        let (head, body) = line.split_once(":-").ok_or(Error::Syntax)?;
        let mut atoms = Vec::new();
        let mut start = 0;
        let mut depth = 0u32;
        for (i, ch) in body.char_indices() {
            match ch {
                '(' => {
                    depth += 1;
                    if depth > 1 {
                        return Err(Error::Syntax);
                    }
                }
                ')' => {
                    depth = depth.checked_sub(1).ok_or(Error::Syntax)?;
                }
                ',' if depth == 0 => {
                    atoms.push(atom(&body[start..i])?);
                    start = i + 1;
                }
                _ => {}
            }
        }
        if depth != 0 {
            return Err(Error::Syntax);
        }
        atoms.push(atom(&body[start..])?);
        // The textual form admits what the wire format admits, and each
        // consumer applies its own bound: the grounded path refuses a body of
        // more than two atoms because a product rule is a binary product, and
        // the demand-driven path admits up to `datalog::MAX_BODY`.
        if atoms.len() > crate::datalog::MAX_BODY {
            return Err(Error::Syntax);
        }
        rules.push(Rule {
            head: atom(head)?,
            body: atoms,
        });
    }
    Ok(rules)
}
